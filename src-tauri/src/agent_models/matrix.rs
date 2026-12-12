use super::*;
use crate::openai_bridge;
use axum::{
    body::{to_bytes, Body},
    response::IntoResponse,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

async fn send(model: &RuntimeModel, payload: Value, vision: bool) -> Result<String, String> {
    let bridge = model.profile.endpoint_tier == "openai_experimental";
    let url = if bridge {
        openai_bridge::url(&model.base_url)?
    } else {
        messages_url(&model.base_url)?
    };
    let cancel = CancellationToken::new();
    let client = crate::proxy::client_for_url(&url, &cancel).await?;
    let builder = if bridge {
        client
            .post(url)
            .json(&openai_bridge::request(&payload, vision)?)
    } else {
        client
            .post(url)
            .header("anthropic-version", "2023-06-01")
            .json(&payload)
    };
    let upstream = apply_upstream_auth(builder, model)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|_| "Connection failed or timed out")?;
    let response = if bridge {
        openai_bridge::response(
            upstream,
            payload["stream"] == true,
            &model.model,
            &model.api_key,
            &cancel,
            openai_bridge::Delivery(None),
        )
        .await
    } else {
        (
            upstream.status(),
            Body::from_stream(upstream.bytes_stream()),
        )
            .into_response()
    };
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .map_err(|_| "Invalid probe response")?;
    if !status.is_success() {
        let value = serde_json::from_slice::<Value>(&bytes).ok();
        let message = upstream_error_message(value.as_ref(), &bytes, &model.api_key);
        return Err(format!("HTTP {status} · {message}"));
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| "Invalid UTF-8".into())
}

fn stream_check(body: &str) -> Result<bool, String> {
    let (mut text, mut thinking, mut stop) = (false, false, false);
    for line in body.lines().filter_map(|l| l.strip_prefix("data:")) {
        let data = line.trim();
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        let v: Value = serde_json::from_str(data).map_err(|_| "Invalid Messages SSE")?;
        match v["type"].as_str() {
            Some("error") => {
                return Err(v["error"]["message"]
                    .as_str()
                    .unwrap_or("Stream error")
                    .into())
            }
            Some("content_block_delta") => {
                text |= v["delta"]["type"] == "text_delta"
                    && v["delta"]["text"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty());
                thinking |= v["delta"]["type"] == "thinking_delta";
            }
            Some("content_block_start") => thinking |= v["content_block"]["type"] == "thinking",
            Some("message_stop") => stop = true,
            _ => {}
        }
    }
    if !text || !stop {
        return Err("Missing text delta or message_stop".into());
    }
    Ok(thinking)
}

fn tool_request(model: &RuntimeModel) -> Value {
    json!({"model":model.model,"max_tokens":4096,"stream":false,
        "messages":[{"role":"user","content":"Call hino_agent_test once without arguments. Then reply with the exact code returned by the tool."}],
        "tools":[{"name":"hino_agent_test","description":"Get the test code.","input_schema":{"type":"object","properties":{},"required":[]}}],
        "tool_choice":{"type":"auto"}})
}

pub(super) async fn probe(model: &RuntimeModel) -> Result<(Value, String), String> {
    let body = send(model, tool_request(model), false).await?;
    let v: Value = serde_json::from_str(&body).map_err(|_| "Invalid tool response")?;
    let blocks = v["content"].as_array().ok_or("Missing tool response")?;
    let mut calls = blocks.iter().filter(|b| b["type"] == "tool_use");
    let id = calls
        .next()
        .filter(|b| b["name"] == "hino_agent_test" && b["input"].is_object())
        .and_then(|b| b["id"].as_str())
        .filter(|s| !s.is_empty())
        .ok_or("Missing hino_agent_test tool call")?;
    if calls.next().is_some() {
        return Err("Unexpected additional tool call".into());
    }
    Ok((v["content"].clone(), id.into()))
}

async fn reply(
    model: &RuntimeModel,
    payload: Value,
    vision: bool,
    expected: &str,
) -> Result<(), String> {
    let body = send(model, payload, vision).await?;
    let v: Value = serde_json::from_str(&body).map_err(|_| "Invalid message JSON")?;
    let blocks = v["content"].as_array().ok_or("Missing message content")?;
    if blocks.iter().any(|b| b["type"] == "tool_use") {
        return Err("Unexpected tool call".into());
    }
    if !blocks
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .any(|s| !s.trim().is_empty() && s.contains(expected))
    {
        return Err("Missing expected final answer".into());
    }
    Ok(())
}

fn check(key: &str, status: &str, message: &str, start: Instant) -> VerificationCheck {
    VerificationCheck {
        key: key.into(),
        status: status.into(),
        message: message.into(),
        latency_ms: start.elapsed().as_millis() as u64,
    }
}
fn outcome<T>(
    key: &str,
    r: &Result<T, String>,
    start: Instant,
    model: &RuntimeModel,
) -> VerificationCheck {
    match r {
        Ok(_) => check(key, "verified", "", start),
        Err(e) => {
            let lower = e.to_ascii_lowercase();
            let unsupported = key == "vision_input"
                && ["image", "vision", "multimodal", "图片", "图像", "画像"]
                    .iter()
                    .any(|s| lower.contains(s))
                && ["HTTP 400 ", "HTTP 415 ", "HTTP 422 "]
                    .iter()
                    .any(|p| e.starts_with(p));
            check(
                key,
                if unsupported { "unsupported" } else { "failed" },
                &redact(e, &model.api_key)
                    .chars()
                    .take(400)
                    .collect::<String>(),
                start,
            )
        }
    }
}

pub(crate) async fn verify(model: &RuntimeModel, vision: bool) -> AgentModelVerificationReport {
    let start = Instant::now();
    let text=send(model,json!({"model":model.model,"max_tokens":1024,"stream":true,"messages":[{"role":"user","content":"What is 7 times 8? Reply briefly."}]}),false).await.and_then(|s|stream_check(&s));
    let mut checks = vec![outcome("text_stream", &text, start, model)];
    let thinking = check(
        "thinking",
        if matches!(text, Ok(true)) {
            "verified"
        } else {
            "untested"
        },
        "",
        start,
    );
    let start = Instant::now();
    let tool = probe(model).await;
    checks.push(outcome("tool_use", &tool, start, model));
    let start = Instant::now();
    if let Ok((blocks, call)) = tool {
        let code = format!("HINO-{}", &id()[..8]);
        let mut payload = tool_request(model);
        payload["messages"].as_array_mut().unwrap().extend([
            json!({"role":"assistant","content":blocks}),
            json!({"role":"user","content":[{"type":"tool_result","tool_use_id":call,"content":code}]})
        ]);
        let result = reply(model, payload, false, &code).await;
        checks.push(outcome("tool_result", &result, start, model));
    } else {
        checks.push(check("tool_result", "untested", "", start))
    }
    let passed = checks.iter().filter(|c| c.status == "verified").count();
    checks.push(thinking);
    let start = Instant::now();
    if vision {
        let payload = json!({"model":model.model,"max_tokens":256,"messages":[{"role":"user","content":[
            {"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="}},
            {"type":"text","text":"Acknowledge receipt of this image."}]}]});
        let result = reply(model, payload, true, "").await;
        checks.push(outcome("vision_input", &result, start, model));
    } else {
        checks.push(check("vision_input", "untested", "", start))
    }
    AgentModelVerificationReport {
        sdk_version: sdk_version().into(),
        tested_at: now(),
        checks,
        overall_status: match passed {
            3 => "verified",
            0 => "failed",
            _ => "partial",
        }
        .into(),
    }
}

impl crate::db::Db {
    pub(crate) fn store_verification(
        &self,
        m: &RuntimeModel,
        v: &AgentModelVerificationReport,
    ) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(model_error)?;
        if !m.matches(&self.resolve_runtime_model(&m.entry_id)?) {
            return Err("测试期间配置已更改，请重新验证。".into());
        }
        let binding = self.agent_operation_binding(&m.entry_id)?;
        tx.execute("INSERT INTO agent_model_verifications
            (id,model_entry_id,provider,base_url,model_id,endpoint_tier,auth_mode,sdk_version,overall_status,checks_json,tested_at,binding)
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",params![id(),m.entry_id,m.provider,m.base_url,m.model,m.profile.endpoint_tier,m.profile.auth_mode,
                v.sdk_version,v.overall_status,serde_json::to_string(&v.checks).map_err(|_|"Invalid checks")?,v.tested_at,binding]).map_err(model_error)?;
        tx.execute(
            "UPDATE agent_models SET verified_at=? WHERE id=?",
            params![
                (v.overall_status == "verified").then_some(&v.tested_at),
                m.entry_id
            ],
        )
        .map_err(model_error)?;
        tx.commit().map_err(model_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        http::{HeaderMap, StatusCode},
        response::Response,
        routing::post,
        Json, Router,
    };
    async fn mock(headers: HeaderMap, Json(v): Json<Value>) -> Response {
        assert_eq!(headers["authorization"], "Bearer fake-matrix-key");
        assert!(!headers.contains_key("x-api-key"));
        let bridge = v["stream_options"].is_object() || v["tools"][0]["type"] == "function";
        if v["stream"] == true {
            return if bridge{
                "data: {\"choices\":[{\"delta\":{\"reasoning\":\"r\",\"content\":\"56\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
            }else{
                "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"56\"}}\n\ndata:    \n\ndata: {\"type\":\"message_stop\"}\n\ndata:  [DONE]  \n\n"
            }.into_response();
        }
        if v["tools"].is_null() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":{"message":"images unsupported fake-matrix-key"}})),
            )
                .into_response();
        }
        if v["messages"].as_array().unwrap().len() == 1 {
            if bridge {
                return Json(json!({"choices":[{"message":{"tool_calls":[{"id":"abc","function":{"name":"hino_agent_test","arguments":"{}"}}]}}]})).into_response();
            }
            return Json(json!({"content":[{"type":"tool_use","name":"hino_agent_test","id":"abc","input":{}}]})).into_response();
        }
        let m = &v["messages"][2];
        if bridge {
            assert_eq!(m["tool_call_id"], "abc");
            Json(json!({"choices":[{"message":{"content":m["content"]}}]})).into_response()
        } else {
            assert_eq!(m["content"][0]["tool_use_id"], "abc");
            Json(json!({"content":[{"type":"text","text":m["content"][0]["content"]}]}))
                .into_response()
        }
    }
    #[tokio::test]
    async fn matrix_roundtrip_and_snapshot() {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        let app = Router::new()
            .route("/v1/chat/completions", post(mock))
            .route("/v1/messages", post(mock));
        tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        let db = crate::db::Db::memory().unwrap();
        for tier in ["custom_gateway", "openai_experimental"] {
            let mut input:AgentModelInput=serde_json::from_value(json!({"name":"Probe","provider":"custom","modelId":"m","baseUrl":base,
                "apiKey":"fake-matrix-key","authMode":"bearer","endpointTier":tier,"capabilities":{"imageGen":true}})).unwrap();
            let entry = db.save_agent_model(input.clone()).unwrap();
            let model = db.resolve_runtime_model(&entry.id).unwrap();
            let report = verify(&model, true).await;
            assert_eq!(report.overall_status, "verified", "{report:?}");
            assert_eq!(
                report.checks[3].status,
                if tier == "custom_gateway" {
                    "untested"
                } else {
                    "verified"
                }
            );
            assert_eq!(report.checks[4].status, "unsupported");
            assert!(!report.checks[4].message.contains("fake-matrix-key"));
            db.store_verification(&model, &report).unwrap();
            let saved = db.agent_models().unwrap().pop().unwrap();
            assert!(
                saved.verified
                    && saved.profile.capabilities.image_gen
                    && !saved.profile.capabilities.vision
            );
            assert_eq!(
                saved.latest_verification.unwrap().sdk_version,
                sdk_version()
            );
            let mut failed = report.clone();
            failed.overall_status = "partial".into();
            failed.checks[2].status = "failed".into();
            failed.tested_at = now();
            db.store_verification(&model, &failed).unwrap();
            let rechecked = db.agent_models().unwrap().pop().unwrap();
            assert!(!rechecked.verified);
            assert_eq!(
                rechecked.latest_verification.unwrap().overall_status,
                "partial"
            );
            input.id = Some(entry.id);
            input.api_key = Some("changed".into());
            let saved = db.save_agent_model(input).unwrap();
            assert!(!saved.verified && saved.latest_verification.is_none());
            assert!(db.store_verification(&model, &report).is_err());
        }
    }
}
