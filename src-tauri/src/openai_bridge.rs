//! Experimental Chat Completions adapter. No SDK credentials or headers cross this boundary.
use crate::agent_models::{redact, upstream_error_message};
use axum::{
    body::{Body, Bytes},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

pub(crate) fn url(base: &str) -> Result<String, String> {
    let normalized = crate::api::normalize_base(base)?;
    if base.trim_end_matches('/').ends_with("/chat/completions") || normalized.ends_with("/v1") {
        Ok(format!("{normalized}/chat/completions"))
    } else {
        Ok(format!("{normalized}/v1/chat/completions"))
    }
}

fn required<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Missing {k}"))
}

fn text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.into();
    }
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

// Only explicitly mapped fields are forwarded. Anthropic cache hints are local to Messages.
pub(crate) fn request(v: &Value, vision: bool) -> Result<Value, String> {
    if v.get("mcp_servers").is_some() {
        return Err("Remote MCP servers require Anthropic Messages.".into());
    }
    let mut messages = vec![];
    let system = text(&v["system"]);
    if !system.is_empty() {
        messages.push(json!({"role":"system","content":system}));
    }
    for m in v["messages"].as_array().ok_or("Missing messages")? {
        let role = required(m, "role")?;
        let content = &m["content"];
        if !matches!(role, "user" | "assistant") {
            return Err("Unsupported message role".into());
        }
        if content.is_string() {
            messages.push(json!({"role":role,"content":content}));
            continue;
        }
        let blocks = content.as_array().ok_or("Invalid content")?;
        if role == "assistant" {
            let mut msg = json!({"role":role,"content":text(content)});
            let mut calls = vec![];
            for b in blocks.iter().filter(|b| b["type"] == "tool_use") {
                calls.push(json!({"type":"function","id":required(b,"id")?,"function":{
                    "name":required(b,"name")?,"arguments":b["input"].to_string()}}));
            }
            if !calls.is_empty() {
                msg["tool_calls"] = Value::Array(calls);
            }
            messages.push(msg);
            continue;
        }
        let mut parts = vec![];
        for b in blocks {
            match b["type"].as_str() {
                Some("text") => parts.push(json!({"type":"text","text":b["text"]})),
                Some("image") => parts.push(image_part(b, vision)?),
                Some("tool_result") => {
                    let result = &b["content"];
                    let body = if let Some(s) = result.as_str() {
                        s.to_owned()
                    } else {
                        for image in result
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|x| x["type"] == "image")
                        {
                            parts.push(image_part(image, vision)?);
                        }
                        if let Some(items) = result.as_array() {
                            json!(items
                                .iter()
                                .filter(|x| x["type"] != "image")
                                .collect::<Vec<_>>())
                            .to_string()
                        } else {
                            result.to_string()
                        }
                    };
                    messages.push(json!({"role":"tool","tool_call_id":required(b,"tool_use_id")?,"content":body}));
                }
                _ => return Err("Unsupported user content block".into()),
            }
        }
        if !parts.is_empty() {
            messages.push(json!({"role":"user","content":parts}));
        }
    }
    let stream = v["stream"] == true;
    let mut out = json!({"model":required(v,"model")?,"messages":messages,"stream":stream});
    if stream {
        out["stream_options"] = json!({"include_usage":true})
    }
    for k in ["max_tokens", "temperature", "top_p"] {
        if let Some(val) = v.get(k) {
            out[k] = val.clone()
        }
    }
    if let Some(stop) = v.get("stop_sequences") {
        out["stop"] = stop.clone()
    }
    if let Some(tools) = v["tools"].as_array().filter(|t| !t.is_empty()) {
        let mut functions = vec![];
        for t in tools {
            functions.push(json!({"type":"function","function":{"name":required(t,"name")?,
                "description":t["description"].as_str().unwrap_or_default(),"parameters":t["input_schema"]}}));
        }
        out["tools"] = Value::Array(functions);
        if let Some(choice) = v.get("tool_choice") {
            out["tool_choice"] = match required(choice, "type")? {
                "auto" => json!("auto"),
                "any" => json!("required"),
                "none" => json!("none"),
                "tool" => json!({"type":"function","function":{"name":required(choice,"name")?}}),
                _ => return Err("Unsupported tool_choice".into()),
            };
        }
    }
    Ok(out)
}

fn image_part(b: &Value, vision: bool) -> Result<Value, String> {
    if !vision {
        return Err("Vision input is not declared for this model.".into());
    }
    let s = &b["source"];
    if s["type"] != "base64" {
        return Err("Only base64 images are supported.".into());
    }
    let url = format!(
        "data:{};base64,{}",
        required(s, "media_type")?,
        required(s, "data")?
    );
    Ok(json!({"type":"image_url","image_url":{"url":url}}))
}

fn reason(v: &Value) -> &'static str {
    match v.as_str() {
        Some("tool_calls") => "tool_use",
        Some("length") => "max_tokens",
        _ => "end_turn",
    }
}

fn usage(v: &Value) -> Value {
    let prompt = v["prompt_tokens"].as_u64().unwrap_or_default();
    let cached = v["prompt_tokens_details"]["cached_tokens"]
        .as_u64()
        .or_else(|| v["prompt_cache_hit_tokens"].as_u64())
        .unwrap_or_default()
        .min(prompt);
    let mut out = json!({
        "input_tokens": prompt.saturating_sub(cached),
        "output_tokens": v["completion_tokens"].as_u64().unwrap_or_default()
    });
    if cached > 0 {
        out["cache_read_input_tokens"] = json!(cached);
    }
    out
}

fn thinking(v: &Value) -> Option<&str> {
    ["reasoning_content", "reasoning"]
        .into_iter()
        .find_map(|k| v[k].as_str().filter(|s| !s.is_empty()))
}

fn message(v: &Value, model: &str) -> Value {
    json!({"id":v["id"].as_str().unwrap_or("msg_hino"),"type":"message","role":"assistant",
        "model":v["model"].as_str().unwrap_or(model),"content":[],"stop_reason":null,"stop_sequence":null,
        "usage":usage(&v["usage"])})
}

fn completion(v: &Value, model: &str) -> Result<Value, String> {
    let choice = &v["choices"][0];
    let m = &choice["message"];
    let mut parts = vec![];
    if let Some(s) = thinking(m) {
        parts.push(json!({"type":"thinking","thinking":s}));
    }
    if let Some(s) = m["content"].as_str().filter(|s| !s.is_empty()) {
        parts.push(json!({"type":"text","text":s}));
    }
    for call in m["tool_calls"].as_array().into_iter().flatten() {
        let f = &call["function"];
        let input: Value = serde_json::from_str(required(f, "arguments")?)
            .map_err(|_| "Invalid tool arguments")?;
        parts.push(json!({"type":"tool_use","id":required(call,"id")?,"name":required(f,"name")?,"input":input}));
    }
    if parts.is_empty() {
        return Err("Missing completion content".into());
    }
    let mut result = message(v, model);
    result["content"] = Value::Array(parts);
    result["stop_reason"] = json!(reason(&choice["finish_reason"]));
    Ok(result)
}

#[derive(Default)]
struct Call {
    id: String,
    name: String,
    pending: String,
    block: Option<usize>,
}
#[derive(Default)]
struct Events {
    started: bool,
    next: usize,
    current: Option<&'static str>,
    calls: BTreeMap<u64, Call>,
    finish: Option<&'static str>,
    tokens: Value,
}

fn emit(out: &mut String, value: Value) {
    let kind = value["type"].as_str().unwrap().to_owned();
    out.push_str(&format!("event: {kind}\ndata: {value}\n\n"));
}

pub(crate) fn set_tool_identity(field: &mut String, incoming: &Value) -> Result<(), String> {
    if let Some(value) = incoming.as_str().filter(|value| !value.is_empty()) {
        if field.is_empty() {
            field.push_str(value);
        } else if field != value {
            return Err("Tool identity changed mid-stream".into());
        }
    }
    Ok(())
}

impl Events {
    fn close(&mut self, out: &mut String) {
        if self.current.take().is_some() {
            emit(
                out,
                json!({"type":"content_block_stop","index":self.next-1}),
            );
        }
    }
    fn part(&mut self, out: &mut String, kind: &'static str, s: &str) {
        if self.current != Some(kind) {
            self.close(out);
            emit(
                out,
                json!({"type":"content_block_start","index":self.next,"content_block":{"type":kind,(kind):""}}),
            );
            self.next += 1;
            self.current = Some(kind);
        }
        emit(
            out,
            json!({"type":"content_block_delta","index":self.next-1,"delta":{"type":format!("{kind}_delta"),(kind):s}}),
        );
    }
    fn chunk(&mut self, v: &Value, model: &str, out: &mut String) -> Result<(), String> {
        if !v["error"].is_null() {
            return Err(v["error"]["message"]
                .as_str()
                .unwrap_or("Upstream stream error")
                .into());
        }
        if !self.started {
            emit(
                out,
                json!({"type":"message_start","message":message(v,model)}),
            );
            self.started = true;
        }
        if v["usage"].is_object() {
            self.tokens = v["usage"].clone()
        }
        let choice = &v["choices"][0];
        let d = &choice["delta"];
        if let Some(s) = thinking(d) {
            self.part(out, "thinking", s)
        }
        if let Some(s) = d["content"].as_str().filter(|s| !s.is_empty()) {
            self.part(out, "text", s)
        }
        for c in d["tool_calls"].as_array().into_iter().flatten() {
            self.close(out);
            let idx = c["index"].as_u64().ok_or("Missing tool call index")?;
            let call = self.calls.entry(idx).or_default();
            let f = &c["function"];
            set_tool_identity(&mut call.id, &c["id"])?;
            set_tool_identity(&mut call.name, &f["name"])?;
            call.pending
                .push_str(f["arguments"].as_str().unwrap_or_default());
            if call.block.is_none() && !call.id.is_empty() && !call.name.is_empty() {
                call.block = Some(self.next);
                emit(
                    out,
                    json!({"type":"content_block_start","index":self.next,"content_block":{"type":"tool_use","id":call.id,"name":call.name,"input":{}}}),
                );
                self.next += 1;
            }
            if let Some(index) = call.block {
                if !call.pending.is_empty() {
                    emit(
                        out,
                        json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":call.pending}}),
                    );
                    call.pending.clear();
                }
            }
        }
        if choice["finish_reason"].is_string() {
            self.finish = Some(reason(&choice["finish_reason"]))
        }
        Ok(())
    }
    fn end(&mut self, out: &mut String) -> Result<(), String> {
        let stop = self.finish.ok_or("Incomplete completion stream")?;
        self.close(out);
        for call in self.calls.values() {
            let index = call.block.ok_or("Incomplete tool call")?;
            emit(out, json!({"type":"content_block_stop","index":index}));
        }
        emit(
            out,
            json!({"type":"message_delta","delta":{"stop_reason":stop,"stop_sequence":null},"usage":usage(&self.tokens)}),
        );
        emit(out, json!({"type":"message_stop"}));
        Ok(())
    }
}

pub(crate) fn error(status: StatusCode, msg: &str) -> Response {
    let kind = match status.as_u16() {
        401 => "authentication_error",
        403 => "permission_error",
        429 => "rate_limit_error",
        400..=499 => "invalid_request_error",
        _ => "api_error",
    };
    (
        status,
        Json(json!({"type":"error","error":{"type":kind,"message":msg}})),
    )
        .into_response()
}

// Drop also covers the SDK disconnecting while a response is still in flight.
pub(crate) struct Delivery(pub Option<Box<dyn FnOnce() + Send>>);
impl Drop for Delivery {
    fn drop(&mut self) {
        if let Some(interrupt) = self.0.take() {
            interrupt()
        }
    }
}

struct Stream {
    upstream: reqwest::Response,
    cancel: CancellationToken,
    model: String,
    key: String,
    state: Events,
    partial: Vec<u8>,
    delivery: Delivery,
    done: bool,
}

impl Stream {
    async fn read(&mut self, out: &mut String) -> Result<(), String> {
        let chunk = self
            .upstream
            .chunk()
            .await
            .map_err(|_| "Upstream stream interrupted")?;
        if let Some(bytes) = chunk {
            self.partial.extend_from_slice(&bytes);
            let mut consumed = 0;
            while let Some(n) = self.partial[consumed..].iter().position(|b| *b == b'\n') {
                let line = &self.partial[consumed..consumed + n];
                consumed += n + 1;
                let Some(data) = line.strip_prefix(b"data:") else {
                    continue;
                };
                let data = std::str::from_utf8(data)
                    .map_err(|_| "Invalid SSE encoding")?
                    .trim();
                if data == "[DONE]" {
                    self.done = true;
                    break;
                }
                if !data.is_empty() {
                    let v =
                        serde_json::from_str(data).map_err(|_| "Invalid Chat Completions SSE")?;
                    self.state.chunk(&v, &self.model, out)?;
                }
            }
            self.partial.drain(..consumed);
            if self.partial.len() > 16 * 1024 * 1024 {
                return Err("Oversized SSE event".into());
            }
        } else {
            self.done = true
        }
        if self.done {
            self.state.end(out)?;
            self.delivery.0 = None;
        }
        Ok(())
    }
}

pub(crate) async fn response(
    mut upstream: reqwest::Response,
    stream: bool,
    model: &str,
    key: &str,
    cancel: &CancellationToken,
    mut delivery: Delivery,
) -> Response {
    let status = upstream.status();
    if !status.is_success() || !stream {
        let mut data = Vec::new();
        loop {
            let chunk = tokio::select! {biased;
                _=cancel.cancelled()=>return error(StatusCode::BAD_GATEWAY,"Cancelled"),
                result=upstream.chunk()=>result,
            };
            match chunk {
                Ok(Some(bytes)) if data.len() + bytes.len() <= 16 * 1024 * 1024 => {
                    data.extend_from_slice(&bytes)
                }
                Ok(None) => break,
                _ => return error(StatusCode::BAD_GATEWAY, "Invalid or oversized completion"),
            }
        }
        delivery.0 = None;
        let parsed = serde_json::from_slice::<Value>(&data);
        if !status.is_success() || parsed.as_ref().is_ok_and(|v| !v["error"].is_null()) {
            return error(
                if status.is_success() {
                    StatusCode::BAD_GATEWAY
                } else {
                    status
                },
                &upstream_error_message(parsed.as_ref().ok(), &data, key),
            );
        }
        let v = match parsed {
            Ok(value) => value,
            Err(e) => {
                return error(
                    StatusCode::BAD_GATEWAY,
                    &format!("Invalid Chat Completions JSON: {e}"),
                )
            }
        };
        return match completion(&v, model) {
            Ok(v) => Json(v).into_response(),
            Err(e) => error(StatusCode::BAD_GATEWAY, &redact(&e, key)),
        };
    }
    let state = Stream {
        upstream,
        cancel: cancel.clone(),
        model: model.into(),
        key: key.into(),
        state: Events::default(),
        partial: vec![],
        delivery,
        done: false,
    };
    let body = futures_util::stream::unfold(state, |mut s| async move {
        if s.done {
            return None;
        }
        let mut out = String::new();
        while out.is_empty() {
            let cancel = s.cancel.clone();
            let result = tokio::select! {biased;
                _=cancel.cancelled()=>return None,
                r=s.read(&mut out)=>r,
            };
            if let Err(e) = result {
                s.done = true;
                emit(
                    &mut out,
                    json!({"type":"error","error":{"type":"api_error","message":redact(&e,&s.key)}}),
                );
            }
        }
        Some((Ok::<_, std::convert::Infallible>(Bytes::from(out)), s))
    });
    (
        [("content-type", "text/event-stream")],
        Body::from_stream(body),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Router};
    const KEY: &str = "fake-test-secret";
    async fn upstream(payload: Value, status: StatusCode, body: Body) -> reqwest::Response {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        let body = std::sync::Arc::new(std::sync::Mutex::new(Some(body)));
        let sent = request(&payload, true).unwrap();
        let expected = sent.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(v): Json<Value>| async move {
                assert_eq!(v, expected);
                (status, body.lock().unwrap().take().unwrap())
            }),
        );
        tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .post(url(&format!("http://{addr}")).unwrap())
            .json(&sent)
            .send()
            .await
            .unwrap()
    }
    fn input() -> Value {
        json!({"model":"m","stream":true,"messages":[{"role":"user","content":"Hi"}]})
    }
    async fn body(r: Response) -> String {
        String::from_utf8(
            axum::body::to_bytes(r.into_body(), 65536)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap()
    }
    async fn sse(chunks: Vec<Value>, finish: &str) -> String {
        let mut data = String::new();
        for d in chunks {
            data += &format!("data: {}\r\n\r\n", json!({"choices":[{"delta":d}]}));
        }
        data += &format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"usage":{"prompt_tokens":5,"completion_tokens":3},"choices":[{"finish_reason":finish}]})
        );
        let pieces = data
            .as_bytes()
            .chunks(7)
            .map(|b| Ok::<_, std::io::Error>(Bytes::copy_from_slice(b)))
            .collect::<Vec<_>>();
        let r = upstream(
            input(),
            StatusCode::OK,
            Body::from_stream(futures_util::stream::iter(pieces)),
        )
        .await;
        body(response(r, true, "m", KEY, &CancellationToken::new(), Delivery(None)).await).await
    }
    #[tokio::test]
    async fn text_stream() {
        let out = sse(vec![json!({"content":"你好"})], "stop").await;
        assert!(out.contains("你好"));
        let mut tail = out.as_str();
        for key in [
            "message_start",
            "text_delta",
            "message_delta",
            "end_turn",
            "output_tokens\":3",
            "message_stop",
        ] {
            tail = tail.split_once(key).unwrap().1;
        }
    }
    #[test]
    fn tool_starts_before_arguments_and_repeated_identity_is_idempotent() {
        let mut events = Events::default();
        let mut out = String::new();
        let chunk = |call: Value| json!({"choices":[{"delta":{"tool_calls":[call]}}]});
        events
            .chunk(
                &chunk(json!({
                    "index":0,"id":"call_1","function":{"name":"Bash","arguments":""}
                })),
                "m",
                &mut out,
            )
            .unwrap();
        let start = out
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|data| serde_json::from_str::<Value>(data).unwrap())
            .find(|event| event["type"] == "content_block_start")
            .unwrap();
        assert_eq!(start["content_block"]["id"], "call_1");
        assert_eq!(start["content_block"]["name"], "Bash");
        assert!(!out.contains("input_json_delta"));

        out.clear();
        events
            .chunk(
                &chunk(json!({
                    "index":0,"id":"call_1","function":{"name":"Bash","arguments":"{}"}
                })),
                "m",
                &mut out,
            )
            .unwrap();
        assert_eq!(events.calls[&0].id, "call_1");
        assert_eq!(events.calls[&0].name, "Bash");
        assert!(out.contains("input_json_delta"));
        assert!(!out.contains("content_block_start"));
    }

    #[test]
    fn incomplete_tool_identity_ignores_repeats_and_rejects_conflicts() {
        for (first, conflict) in [
            (
                json!({"index":0,"id":"call_1"}),
                json!({"index":0,"id":"call_2"}),
            ),
            (
                json!({"index":0,"function":{"name":"Bash"}}),
                json!({"index":0,"function":{"name":"Read"}}),
            ),
        ] {
            let mut events = Events::default();
            let mut out = String::new();
            let chunk = |call: Value| json!({"choices":[{"delta":{"tool_calls":[call]}}]});
            let first_chunk = chunk(first);
            events.chunk(&first_chunk, "m", &mut out).unwrap();
            let identity = (events.calls[&0].id.clone(), events.calls[&0].name.clone());
            events.chunk(&first_chunk, "m", &mut out).unwrap();
            let call = &events.calls[&0];
            assert!(call.block.is_none());
            assert_eq!((&call.id, &call.name), (&identity.0, &identity.1));
            assert_eq!(
                events.chunk(&chunk(conflict), "m", &mut out).unwrap_err(),
                "Tool identity changed mid-stream"
            );
        }
    }

    #[tokio::test]
    async fn fragmented_parallel_tools_and_result() {
        let out=sse(vec![
            json!({"tool_calls":[{"index":0,"id":"call_a"},{"index":1,"function":{"arguments":"{}"}}]}),
            json!({"tool_calls":[{"index":0,"function":{"name":"lookup","arguments":"{"}},{"index":1,"id":"call_b","function":{"name":"read"}}]}),
            json!({"tool_calls":[{"index":0,"function":{"arguments":"}"}}]})
        ],"tool_calls").await;
        assert_eq!(out.matches("event: content_block_stop").count(), 2);
        assert_eq!(out.matches("input_json_delta").count(), 3);
        assert!(out.contains("call_b") && out.contains("lookup") && out.contains("call_a"));
        let v = json!({"model":"m","messages":[{"role":"assistant","content":[{"type":"tool_use","id":"call_a","name":"lookup","input":{}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"call_a","content":"ok"}]}]});
        let req = request(&v, false).unwrap();
        assert_eq!(
            req["messages"][1]["tool_call_id"],
            req["messages"][0]["tool_calls"][0]["id"]
        );
        let r = upstream(
            v,
            StatusCode::OK,
            Body::from(r#"{"choices":[{"message":{"content":"done"}}]}"#),
        )
        .await;
        assert!(body(
            response(
                r,
                false,
                "m",
                KEY,
                &CancellationToken::new(),
                Delivery(None)
            )
            .await
        )
        .await
        .contains("done"));
    }
    #[tokio::test]
    async fn separate_reasoning() {
        let out = sse(
            vec![
                json!({"reasoning_content":"thought"}),
                json!({"content":"answer"}),
            ],
            "stop",
        )
        .await;
        assert!(out.contains("thinking_delta") && out.contains("text_delta"));
        assert!(out
            .split_once("event: content_block_stop")
            .unwrap()
            .1
            .contains("answer"));
        assert!(!out.contains("\"text\":\"thought\""));
    }
    #[tokio::test]
    async fn sync_json() {
        let r = upstream(
            json!({"model":"m","messages":[]}),
            StatusCode::OK,
            Body::from(r#"{"choices":[{"message":{"content":"ok"},"finish_reason":"length"}]}"#),
        )
        .await;
        let v: Value = serde_json::from_str(
            &body(
                response(
                    r,
                    false,
                    "m",
                    KEY,
                    &CancellationToken::new(),
                    Delivery(None),
                )
                .await,
            )
            .await,
        )
        .unwrap();
        assert_eq!(v["stop_reason"], "max_tokens");
        assert_eq!(v["content"][0]["text"], "ok");
    }
    #[tokio::test]
    async fn upstream_errors_preserve_diagnostics_in_order() {
        for (raw, expected) in [
            (
                format!(r#"{{"error":{{"message":"nested {KEY}"}},"message":"top"}}"#),
                "nested <redacted>".into(),
            ),
            (
                format!(r#"{{"error":{{"message":""}},"message":"top {KEY}"}}"#),
                "top <redacted>".into(),
            ),
            (
                format!("plain {KEY} {}", "错误".repeat(300)),
                format!("plain <redacted> {}", "错误".repeat(300))
                    .chars()
                    .take(400)
                    .collect::<String>(),
            ),
        ] {
            let upstream = upstream(input(), StatusCode::BAD_REQUEST, Body::from(raw)).await;
            let translated = response(
                upstream,
                true,
                "m",
                KEY,
                &CancellationToken::new(),
                Delivery(None),
            )
            .await;
            assert_eq!(translated.status(), StatusCode::BAD_REQUEST);
            let output: Value = serde_json::from_str(&body(translated).await).unwrap();
            assert_eq!(output["error"]["message"], expected);
        }
    }

    #[tokio::test]
    async fn redacted_errors_and_cancel() {
        for status in [StatusCode::UNAUTHORIZED, StatusCode::TOO_MANY_REQUESTS] {
            let r = upstream(
                input(),
                status,
                Body::from(json!({"error":{"message":KEY}}).to_string()),
            )
            .await;
            let r = response(r, true, "m", KEY, &CancellationToken::new(), Delivery(None)).await;
            assert_eq!(r.status(), status);
            let data = body(r).await;
            assert!(!data.contains(KEY) && data.contains("<redacted>"));
        }
        let cancel = CancellationToken::new();
        let r = upstream(
            input(),
            StatusCode::OK,
            Body::from_stream(futures_util::stream::pending::<Result<Bytes, std::io::Error>>()),
        )
        .await;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let r = response(
            r,
            true,
            "m",
            KEY,
            &cancel,
            Delivery(Some(Box::new(move || tx.send(()).unwrap()))),
        )
        .await;
        cancel.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(2), body(r))
            .await
            .unwrap();
        rx.await.unwrap();
    }
    #[test]
    fn request_mapping_and_url() {
        for base in [
            "https://test.dev",
            "https://test.dev/v1",
            "https://test.dev/v1/chat/completions",
        ] {
            assert_eq!(url(base).unwrap(), "https://test.dev/v1/chat/completions");
        }
        let v = json!({"model":"m","system":[{"type":"text","text":"system"}],"messages":[{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"abc"}}]}],"tools":[{"name":"lookup","input_schema":{}}],"tool_choice":{"type":"any"}});
        assert!(request(&v, false).is_err());
        let mapped = request(&v, true).unwrap();
        assert_eq!(
            mapped["messages"][1]["content"][0]["image_url"]["url"],
            "data:image/png;base64,abc"
        );
        assert_eq!(mapped["tool_choice"], "required");
    }
}
