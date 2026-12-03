//! Per-turn Anthropic wire boundary used by both bundled Agent transports.
use crate::{
    agent_models::RuntimeModel, api, chat::AppState, context::PreparedContext,
    dispatch::RequestDispatcher, models::WireMessage,
};
use axum::{
    body::{Body, Bytes},
    extract::{rejection::BytesRejection, DefaultBodyLimit, OriginalUri, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    Router,
};
use std::{future::Future, net::Ipv4Addr, sync::OnceLock};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

const AGENT_BODY_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Clone)]
struct Listener {
    token: String,
    incoming: mpsc::Sender<WireRequest>,
}

struct WireRequest {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
    reply: oneshot::Sender<Response>,
}

pub(crate) struct AgentEgress {
    pub(crate) url: String,
    pub(crate) token: String,
    incoming: mpsc::Receiver<WireRequest>,
    shutdown: CancellationToken,
}

impl Drop for AgentEgress {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

impl AgentEgress {
    pub(crate) async fn listen() -> Result<Self, String> {
        let socket = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| "无法启动 Agent 模型出站屏障。")?;
        let address = socket.local_addr().map_err(|_| "无法获取模型屏障地址。")?;
        let token = crate::models::id();
        let (out, incoming) = mpsc::channel(8);
        let router = Router::new()
            .fallback(receive)
            .layer(DefaultBodyLimit::max(AGENT_BODY_LIMIT))
            .with_state(Listener {
                token: token.clone(),
                incoming: out,
            });
        let shutdown = CancellationToken::new();
        let closing = shutdown.clone();
        tokio::spawn(async move {
            let _ = axum::serve(socket, router)
                .with_graceful_shutdown(closing.cancelled_owned())
                .await;
        });
        Ok(Self {
            url: format!("http://{address}"),
            token,
            incoming,
            shutdown,
        })
    }

    pub(crate) async fn run<F, Fut>(
        &mut self,
        state: &AppState,
        prepared: &PreparedContext,
        model: &RuntimeModel,
        cancel: &CancellationToken,
        mut reference: Option<(&WireMessage, &OnceLock<String>)>,
        resolve: F,
    ) -> Result<String, String>
    where
        F: FnOnce(String, CancellationToken) -> Fut,
        Fut: Future<Output = Result<reqwest::Client, String>>,
    {
        let messages = crate::agent_models::messages_url(&model.base_url)?;
        let base = messages
            .strip_suffix("/v1/messages")
            .ok_or("无效的 Agent 模型地址。")?;
        let client = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok("stopped".into()),
            result = resolve(base.into(), cancel.clone()) => result?,
        };
        while let Some(incoming) = self.incoming.recv().await {
            let WireRequest {
                method,
                uri,
                headers,
                body,
                reply,
            } = incoming;
            let allowed_payload = (crate::memory::LEGACY_MEMORY_ENABLED && !prepared.allows_remote_history())
                || body.is_empty()
                || serde_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .is_some_and(|value| value["model"].as_str().is_some_and(|wire| {
                        crate::agent_models::permits_wire_model(&model.model, wire)
                    }));
            if !allowed_payload {
                let _ = reply.send(
                    (StatusCode::BAD_REQUEST, "模型与已授权的接收方不一致。").into_response(),
                );
                continue;
            }
            // Add the reference once, to the request carrying the exact submitted
            // prompt. The original Agent prompt and later tool requests stay intact.
            let with_reference = if uri.path() == "/v1/messages" {
                reference
                    .and_then(|(message, prompt)| augment_messages(&body, prompt.get()?, message))
            } else {
                None
            };
            let body = match with_reference {
                Some(body) => {
                    reference = None;
                    body
                }
                None => body,
            };
            let recipient = format!(
                "{base}{}",
                uri.path_and_query()
                    .map_or(uri.path(), |path| path.as_str())
            );
            let mut builder = client.request(method, recipient);
            for (name, val) in &headers {
                if !matches!(
                    name.as_str(),
                    "host"
                        | "x-api-key"
                        | "authorization"
                        | "connection"
                        | "transfer-encoding"
                        | "content-length"
                        | "proxy-authorization"
                        | "upgrade"
                        | "te"
                        | "trailer"
                        | "expect"
                        | "cookie"
                        | "accept-encoding"
                ) {
                    builder = builder.header(name, val);
                }
            }
            let key = if model.api_key.is_empty() {
                crate::agent_models::KEYLESS_AGENT_PLACEHOLDER
            } else {
                &model.api_key
            };
            builder = builder.header("x-api-key", key);
            let has_body = !body.is_empty();
            if has_body {
                builder = builder.body(body.clone());
            }
            let mut audit = None;
            let upstream = api::checked_send(builder, cancel, &mut |poll| {
                RequestDispatcher::with_chat_handoff_db(state, prepared, cancel, |active, db| {
                    if !model.matches(&db.active_agent_model()?) {
                        return Err("本轮 Agent 接收方已变化。".into());
                    }
                    if audit.is_none() && has_body {
                        audit = db.record_chat_delivery(
                            prepared,
                            &active.request_id,
                            "agent_http",
                            &body,
                        )?;
                        active
                            .network_started
                            .store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    Ok(poll())
                })
            })
            .await;
            let answer = match upstream {
                Ok(response) => {
                    let status = response.status();
                    if let Some(id) = audit {
                        let ack = response
                            .headers()
                            .get("x-request-id")
                            .or_else(|| response.headers().get("request-id"))
                            .map(|header| header.as_bytes());
                        state
                            .with_db(|db| db.mark_memory_delivery(&id, "response_received", ack))?;
                    }
                    if status.is_redirection() {
                        (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({
                            "type":"error",
                            "error":{"type":"invalid_request_error","message":"模型接收方返回重定向，已停止转发。"}
                        }))).into_response()
                    } else {
                        let mut answer = Response::builder().status(status);
                        for name in ["content-type", "request-id", "x-request-id", "retry-after"] {
                            if let Some(val) = response.headers().get(name) {
                                answer = answer.header(name, val);
                            }
                        }
                        answer
                            .body(Body::from_stream(response.bytes_stream()))
                            .map_err(|_| "无法返回 Agent 模型响应。")?
                    }
                }
                Err(_) => {
                    if let Some(id) = audit {
                        state.with_db(|db| db.mark_memory_delivery(&id, "interrupted", None))?;
                    }
                    (StatusCode::BAD_GATEWAY, "模型请求已中断。").into_response()
                }
            };
            let _ = reply.send(answer);
        }
        Err("Agent 模型出站屏障已停止。".into())
    }
}

fn augment_messages(body: &[u8], prompt: &str, reference: &WireMessage) -> Option<Bytes> {
    let mut payload: serde_json::Value = serde_json::from_slice(body).ok()?;
    let messages = payload["messages"].as_array_mut()?;
    let index = messages.iter().rposition(|message| {
        if message["role"] != "user" {
            return false;
        }
        let content = &message["content"];
        content.as_str() == Some(prompt)
            || content.as_array().is_some_and(|parts| {
                !parts.iter().any(|part| part["type"] == "tool_result")
                    && parts.iter().any(|part| part["type"] == "text" && part["text"] == prompt)
            })
    })?;
    messages.insert(index, serde_json::to_value(reference).ok()?);
    Some(serde_json::to_vec(&payload).ok()?.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_request_exceeding_the_body_limit_is_rejected_before_forwarding() {
        let mut egress = AgentEgress::listen().await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = client
            .post(format!("{}/v1/messages", egress.url))
            .header("x-api-key", &egress.token)
            .body(vec![b' '; AGENT_BODY_LIMIT + 1])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["error"]["type"], "invalid_request_error");
        assert!(body["error"]["message"].as_str().unwrap().contains("16 MiB"));
        assert!(egress.incoming.try_recv().is_err());
    }
}

async fn receive(
    State(listener): State<Listener>,
    OriginalUri(uri): OriginalUri,
    method: Method,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        != Some(&listener.token)
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !matches!(
        (&method, uri.path()),
        (&Method::POST, "/v1/messages" | "/v1/messages/count_tokens")
            | (&Method::GET, "/v1/models")
    ) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let body = match body {
        Ok(bytes) => bytes,
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return (StatusCode::PAYLOAD_TOO_LARGE, axum::Json(serde_json::json!({
                "type": "error",
                "error": {
                    "type": "invalid_request_error",
                    "message": "本轮附件和对话合计超过 Hino 的 16 MiB 请求上限。请少读几页、选择更小的图片或从精简后的会话继续。"
                }
            }))).into_response();
        }
        Err(rejection) => return rejection.into_response(),
    };
    let (reply, response) = oneshot::channel();
    if listener
        .incoming
        .send(WireRequest {
            method,
            uri,
            headers,
            body,
            reply,
        })
        .await
        .is_err()
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    response
        .await
        .unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())
}
