//! Per-turn Anthropic wire boundary used by both bundled Agent transports.
use crate::{
    agent_models::RuntimeModel, api, chat::AppState, context::PreparedContext,
    dispatch::RequestDispatcher, models::WireMessage, openai_bridge,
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
            let allowed_payload = (method == Method::GET && body.is_empty())
                || serde_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .is_some_and(|value| {
                        value["model"]
                            .as_str()
                            .is_some_and(|wire| model.permits_wire_model(wire))
                    });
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
            let bridge =
                model.profile.endpoint_tier == "openai_experimental" && model.magpie.is_none();
            let mut stream = false;
            let (mut builder, body) = if bridge {
                if uri.path() != "/v1/messages" {
                    let _ = reply.send(openai_bridge::error(
                        StatusCode::NOT_FOUND,
                        "Only Messages is supported by this bridge.",
                    ));
                    continue;
                }
                let value = serde_json::from_slice(&body).map_err(|_| "无效消息。")?;
                let vision = model.profile.capabilities.vision
                    || model.latest_verification.as_ref().is_some_and(|report| {
                        report
                            .checks
                            .iter()
                            .any(|check| check.key == "vision_input" && check.status == "verified")
                    });
                let translated = match openai_bridge::request(&value, vision) {
                    Ok(value) => value,
                    Err(e) => {
                        let _ = reply.send(openai_bridge::error(
                            StatusCode::BAD_REQUEST,
                            &crate::agent_models::redact(&e, &model.api_key),
                        ));
                        continue;
                    }
                };
                stream = translated["stream"] == true;
                let data = Bytes::from(translated.to_string());
                if data.len() > AGENT_BODY_LIMIT {
                    let _ = reply.send(openai_bridge::error(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "16 MiB request limit",
                    ));
                    continue;
                }
                (
                    client
                        .post(openai_bridge::url(&model.base_url)?)
                        .header("content-type", "application/json"),
                    data,
                )
            } else {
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
                (builder, body)
            };
            builder = crate::agent_models::apply_upstream_auth(builder, model);
            let has_body = !body.is_empty();
            if has_body {
                builder = builder.body(body.clone());
            }
            let mut audit = None;
            let mut delivery = openai_bridge::Delivery(None);
            let upstream = api::checked_send(builder, cancel, &mut |poll| {
                RequestDispatcher::with_chat_handoff_db(state, prepared, cancel, |active, db| {
                    if !model.matches(&db.conversation_agent_model(&prepared.conversation)?) {
                        return Err("本轮 Agent 接收方已变化。".into());
                    }
                    if audit.is_none() && has_body {
                        audit = db.record_chat_delivery(
                            prepared,
                            &active.request_id,
                            "agent_http",
                            &body,
                        )?;
                        if bridge {
                            if let Some(id) = audit.clone() {
                                let database = state.db.clone();
                                delivery.0 = Some(Box::new(move || {
                                    if let Ok(guard) = database.lock() {
                                        if let Ok(db) = guard.as_ref() {
                                            let _ =
                                                db.mark_memory_delivery(&id, "interrupted", None);
                                        }
                                    }
                                }));
                            }
                        }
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
                        delivery.0 = None;
                        (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({
                            "type":"error",
                            "error":{"type":"invalid_request_error","message":"模型接收方返回重定向，已停止转发。"}
                        }))).into_response()
                    } else {
                        if bridge {
                            let answer = openai_bridge::response(
                                response,
                                stream,
                                &model.model,
                                &model.api_key,
                                cancel,
                                delivery,
                            )
                            .await;
                            let _ = reply.send(answer);
                            continue;
                        }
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
                    delivery.0 = None;
                    openai_bridge::error(StatusCode::BAD_GATEWAY, "模型请求已中断。")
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
                    && parts
                        .iter()
                        .any(|part| part["type"] == "text" && part["text"] == prompt)
            })
    })?;
    messages.insert(index, serde_json::to_value(reference).ok()?);
    Some(serde_json::to_vec(&payload).ok()?.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn conversation_routing_survives_another_selection_during_forwarding() {
        use axum::{routing::post, Json};
        use std::sync::Arc;
        let entered = Arc::new(tokio::sync::Notify::new());
        let resume = Arc::new(tokio::sync::Notify::new());
        let signals = (entered.clone(), resume.clone());
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        let app = Router::new().route(
            "/v1/messages",
            post(move |Json(v): Json<serde_json::Value>| async move {
                assert_eq!(v["model"], "m1");
                signals.0.notify_one();
                signals.1.notified().await;
                "ok"
            }),
        );
        tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        let db = crate::db::Db::memory().unwrap();
        let add = |name: &str| {
            db.save_agent_model(
                serde_json::from_value(serde_json::json!({
                    "provider":"custom","name":name,"modelId":name,"baseUrl":base
                }))
                .unwrap(),
            )
            .unwrap()
            .id
        };
        let m1 = add("m1");
        let m2 = add("m2");
        let a = db.new_bot_conversation_with_agent("hino", None, None, Some("agent_task")).unwrap();
        let b = db
            .new_bot_conversation_with_agent("hino", None, Some(&m2), Some("agent_task"))
            .unwrap();
        assert!(a.model_entry_id.is_none() && b.model_entry_id.is_none());
        assert_eq!(db.conversation_agent_model(&b.id).unwrap().model, "m2");
        let model = db.conversation_agent_model(&a.id).unwrap();
        assert_eq!(model.model, "m1");
        let prepared = Arc::new(
            db.prepare_remote_chat(&a.id, crate::claude::MODEL, "test", None)
                .unwrap(),
        );
        let state = AppState::new(Ok(db));
        let cancel = CancellationToken::new();
        state
            .begin_submission("turn", &a.id, cancel.clone())
            .unwrap();
        state.register_context("turn", prepared.clone()).unwrap();
        assert!(state.set_conversation_agent_model(&a.id, &m2).is_err());
        let mut egress = AgentEgress::listen().await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let request = client
            .post(format!("{}/v1/messages", egress.url))
            .header("x-api-key", &egress.token)
            .json(&serde_json::json!({"model":"m1","messages":[]}));
        let exercise = async {
            let pending = tokio::spawn(request.send());
            entered.notified().await;
            state.set_conversation_agent_model(&b.id, &m1).unwrap();
            state.with_db(|db| db.activate_agent_model(&m2)).unwrap();
            state.set_conversation_agent_model(&b.id, &m2).unwrap();
            resume.notify_one();
            assert_eq!(pending.await.unwrap().unwrap().text().await.unwrap(), "ok");
            state
                .with_db(|db| {
                    db.activate_agent_model(&m1)?;
                    db.delete_agent_model(&m2)?;
                    assert!(db
                        .conversations()?
                        .iter()
                        .find(|c| c.id == b.id)
                        .unwrap()
                        .agent_model_id
                        .is_none());
                    assert_eq!(db.conversation_agent_model(&b.id)?.entry_id, m1);
                    Ok(())
                })
                .unwrap();
        };
        tokio::select! {
            r=egress.run(&state,&prepared,&model,&cancel,None,|_,_|async{Ok(client)})=>panic!("{r:?}"),
            r=tokio::time::timeout(std::time::Duration::from_secs(10),exercise)=>r.unwrap(),
        }
    }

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
        assert!(body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("16 MiB"));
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
