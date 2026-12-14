//! Lightweight, workspace-independent streaming model transport.
use crate::{
    agent_models::{
        apply_upstream_auth, messages_url, redact, upstream_error_message, RuntimeModel,
    },
    api::SendGate,
    openai_bridge,
    stream_progress::{StreamProgress, StreamTick, DEFAULT_FIRST_PROGRESS},
};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    future::{poll_fn, Future},
    task::Poll,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub struct ChatModelClient<'a> {
    model: &'a RuntimeModel,
    http: reqwest::Client,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

#[derive(Debug, Default)]
pub struct ChatTurnResponse {
    pub text: String,
    pub tool_calls: Vec<CoreToolCall>,
    pub stop_reason: String,
    pub usage: ChatUsage,
}

#[derive(Debug, Default)]
pub struct ChatUsage {
    pub input_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_creation_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

#[derive(Default)]
struct ToolParts {
    id: String,
    name: String,
    initial: Map<String, Value>,
    fragments: String,
    closed: bool,
}

impl ToolParts {
    fn finish(self) -> Result<CoreToolCall, String> {
        if self.id.is_empty() || self.name.is_empty() {
            return Err("Incomplete tool identity".into());
        }
        let input = if self.fragments.is_empty() {
            Value::Object(self.initial)
        } else {
            serde_json::from_str::<Map<String, Value>>(&self.fragments)
                .map(Value::Object)
                .map_err(|e| format!("Invalid tool arguments: {e}"))?
        };
        Ok(CoreToolCall {
            id: self.id,
            name: self.name,
            input,
        })
    }
}

impl<'a> ChatModelClient<'a> {
    pub fn new(model: &'a RuntimeModel, http: reqwest::Client) -> Self {
        Self { model, http }
    }

    fn openai(model: &RuntimeModel) -> bool {
        model.profile.endpoint_tier == "openai_experimental" && model.magpie.is_none()
    }

    pub fn url(model: &RuntimeModel) -> Result<String, String> {
        if Self::openai(model) {
            openai_bridge::url(&model.base_url)
        } else {
            messages_url(&model.base_url)
        }
    }

    pub async fn turn(
        &self,
        system: &str,
        messages: &[Value],
        tools: &[Value],
        cancel: &CancellationToken,
        on_text: &mut (dyn FnMut(&str) -> Result<(), String> + Send),
    ) -> Result<ChatTurnResponse, String> {
        let payload = self.payload(system, messages, tools)?;
        self.stream(payload, cancel, on_text, &mut |poll| Ok(poll()))
            .await
    }

    pub(crate) fn payload(
        &self,
        system: &str,
        messages: &[Value],
        tools: &[Value],
    ) -> Result<Value, String> {
        let mut payload = json!({
            "model": self.model.model, "system": system, "messages": messages,
            "stream": true, "max_tokens": 4096
        });
        if !tools.is_empty() {
            payload["tools"] = json!(tools);
        }
        if Self::openai(self.model) {
            return openai_bridge::request(&payload, self.model.profile.capabilities.vision);
        }
        if let Some(effort) = self
            .model
            .magpie
            .as_ref()
            .and_then(|binding| binding.effort.as_ref())
        {
            if effort != "none" {
                payload["thinking"] = json!({"type":"adaptive"});
                payload["output_config"] = json!({"effort":effort});
            }
        }
        Ok(payload)
    }

    pub(crate) async fn stream(
        &self,
        payload: Value,
        cancel: &CancellationToken,
        on_text: &mut (dyn FnMut(&str) -> Result<(), String> + Send),
        gate: &mut SendGate<'_>,
    ) -> Result<ChatTurnResponse, String> {
        self.stream_inner(payload, cancel, on_text, gate)
            .await
            .map_err(|error| redact(&error, &self.model.api_key))
    }

    async fn stream_inner(
        &self,
        payload: Value,
        cancel: &CancellationToken,
        on_text: &mut (dyn FnMut(&str) -> Result<(), String> + Send),
        gate: &mut SendGate<'_>,
    ) -> Result<ChatTurnResponse, String> {
        let is_openai = Self::openai(self.model);
        let mut request = self.http.post(Self::url(self.model)?).json(&payload);
        if !is_openai {
            request = request.header("anthropic-version", "2023-06-01");
        }
        let request = apply_upstream_auth(request, self.model);
        let started = Instant::now();
        // Poll the request only while the caller's current recipient and context
        // are authorized. The permit never outlives the individual poll.
        let request = async move { request.send().await };
        tokio::pin!(request);
        let sending = poll_fn(|cx| match gate(&mut || request.as_mut().poll(cx)) {
            Ok(Poll::Ready(response)) => Poll::Ready(response.map_err(|e| {
                let e = e.without_url();
                let mut error = format!("Model request failed: {e}");
                let mut cause = std::error::Error::source(&e);
                while let Some(source) = cause {
                    error.push_str(&format!(": {source}"));
                    cause = source.source();
                }
                error
            })),
            Ok(Poll::Pending) => Poll::Pending,
            Err(error) => Poll::Ready(Err(error)),
        });
        let response = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("cancelled".into()),
            result = tokio::time::timeout(DEFAULT_FIRST_PROGRESS, sending) =>
                result.map_err(|_| "Model first response timed out")??,
        };
        let status = response.status();
        if !status.is_success() {
            let body = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err("cancelled".into()),
                body = tokio::time::timeout(DEFAULT_FIRST_PROGRESS, response.bytes()) =>
                    body.map_err(|_| format!("Upstream HTTP {status}: error body timed out"))?
                        .map_err(|e| format!("Upstream HTTP {status}: {e}"))?,
            };
            return Err(format!(
                "Upstream HTTP {status}: {}",
                upstream_error_message(
                    serde_json::from_slice(&body).ok().as_ref(),
                    &body,
                    &self.model.api_key
                )
            ));
        }

        let mut progress = StreamProgress::new(started);
        let mut events = response.bytes_stream().eventsource();
        let mut clock = tokio::time::interval(Duration::from_millis(250));
        let mut response = ChatTurnResponse::default();
        let mut tools = BTreeMap::<u64, ToolParts>::new();
        let mut finished = false;
        loop {
            let event = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err("cancelled".into()),
                _ = clock.tick() => {
                    if let Some(timeout) = progress.tick(Instant::now(), StreamTick::Transport) {
                        return Err(format!("Model stream timed out: {timeout:?}"));
                    }
                    continue;
                }
                event = events.next() => event,
            };
            let Some(event) = event else { break };
            let event = event.map_err(|e| format!("Upstream SSE: {e}"))?;
            let data = event.data.trim();
            if data.is_empty() {
                continue;
            }
            if is_openai && data == "[DONE]" {
                finished = true;
                break;
            }
            let value: Value = serde_json::from_str(data)
                .map_err(|e| format!("Invalid upstream SSE JSON: {e}"))?;
            if event.event == "error" || value["type"] == "error" || !value["error"].is_null() {
                return Err(upstream_error_message(
                    Some(&value),
                    data.as_bytes(),
                    &self.model.api_key,
                ));
            }
            let mut advanced = false;
            let mut append = |text: &str| -> Result<(), String> {
                if !text.is_empty() {
                    on_text(text)?;
                    response.text.push_str(text);
                    advanced = true;
                }
                Ok(())
            };
            if is_openai {
                let choice = &value["choices"][0];
                let delta = &choice["delta"];
                if let Some(text) = delta["content"].as_str() {
                    append(text)?;
                }
                if delta["reasoning_content"]
                    .as_str()
                    .or_else(|| delta["reasoning"].as_str())
                    .is_some_and(|text| !text.is_empty())
                {
                    advanced = true;
                }
                if let Some(calls) = delta["tool_calls"].as_array() {
                    for call in calls {
                        let index = index(call)?;
                        let parts = tools.entry(index).or_default();
                        openai_bridge::set_tool_identity(&mut parts.id, &call["id"])?;
                        openai_bridge::set_tool_identity(
                            &mut parts.name,
                            &call["function"]["name"],
                        )?;
                        if let Some(args) = call["function"]["arguments"].as_str() {
                            parts.fragments.push_str(args);
                        }
                        advanced = true;
                    }
                }
                if let Some(reason) = choice["finish_reason"].as_str() {
                    response.stop_reason = reason.to_owned();
                }
                set_usage(
                    &mut response.usage,
                    &value["usage"],
                    "prompt_tokens",
                    "completion_tokens",
                );
            } else {
                match value["type"].as_str() {
                    Some("message_start") => set_usage(
                        &mut response.usage,
                        &value["message"]["usage"],
                        "input_tokens",
                        "output_tokens",
                    ),
                    Some("content_block_start") => {
                        let block = &value["content_block"];
                        match block["type"].as_str() {
                            Some("text") => append(string(block, "text")?)?,
                            Some("tool_use") => {
                                let parts = ToolParts {
                                    id: string(block, "id")?.to_owned(),
                                    name: string(block, "name")?.to_owned(),
                                    initial: block["input"]
                                        .as_object()
                                        .ok_or("Missing tool input object")?
                                        .clone(),
                                    ..Default::default()
                                };
                                if tools.insert(index(&value)?, parts).is_some() {
                                    return Err("Duplicate Anthropic tool block".into());
                                }
                                advanced = true;
                            }
                            _ => {}
                        }
                    }
                    Some("content_block_delta") => {
                        let delta = &value["delta"];
                        match delta["type"].as_str() {
                            Some("text_delta") => append(string(delta, "text")?)?,
                            Some("thinking_delta") => {
                                advanced = delta["thinking"]
                                    .as_str()
                                    .is_some_and(|text| !text.is_empty());
                            }
                            Some("input_json_delta") => {
                                let args = string(delta, "partial_json")?;
                                let parts = tools
                                    .get_mut(&index(&value)?)
                                    .filter(|parts| !parts.closed)
                                    .ok_or("Tool argument delta outside its content block")?;
                                parts.fragments.push_str(args);
                                advanced = !args.is_empty();
                            }
                            _ => {}
                        }
                    }
                    Some("content_block_stop") => {
                        if let Some(parts) = tools.get_mut(&index(&value)?) {
                            parts.closed = true;
                        }
                    }
                    Some("message_delta") => {
                        if let Some(reason) = value["delta"]["stop_reason"].as_str() {
                            response.stop_reason = reason.to_owned();
                        }
                        set_usage(
                            &mut response.usage,
                            &value["usage"],
                            "input_tokens",
                            "output_tokens",
                        );
                    }
                    Some("message_stop") => {
                        finished = true;
                        break;
                    }
                    _ => {}
                }
            }
            if advanced {
                if let Some(timeout) = progress.tick(Instant::now(), StreamTick::Progress) {
                    return Err(format!("Model stream timed out: {timeout:?}"));
                }
            }
        }
        if !finished || response.stop_reason.is_empty() {
            return Err("Incomplete model stream: missing terminal event or stop reason".into());
        }
        for parts in tools.into_values() {
            if !is_openai && !parts.closed {
                return Err("Unclosed Anthropic tool block".into());
            }
            let tool = parts.finish()?;
            if response.tool_calls.iter().any(|call| call.id == tool.id) {
                return Err("Duplicate model tool call ID".into());
            }
            response.tool_calls.push(tool);
        }
        Ok(response)
    }
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value[key]
        .as_str()
        .ok_or_else(|| format!("Missing upstream field {key}"))
}

fn index(value: &Value) -> Result<u64, String> {
    value["index"]
        .as_u64()
        .ok_or_else(|| "Missing upstream content block index".into())
}

fn set_usage(usage: &mut ChatUsage, value: &Value, input: &str, output: &str) {
    if input == "prompt_tokens" {
        if let Some(prompt) = value["prompt_tokens"].as_u64() {
            let cached = value["prompt_tokens_details"]["cached_tokens"]
                .as_u64()
                .or_else(|| value["prompt_cache_hit_tokens"].as_u64());
            if let Some(hit) = cached {
                let clamped = hit.min(prompt);
                usage.cache_read_tokens = Some(clamped);
                usage.input_tokens = Some(prompt.saturating_sub(clamped));
            } else {
                usage.input_tokens = Some(prompt);
            }
        }
    } else {
        if let Some(tokens) = value[input].as_u64() {
            usage.input_tokens = Some(tokens);
        }
        if let Some(tokens) = value["cache_read_input_tokens"].as_u64() {
            usage.cache_read_tokens = Some(tokens);
        }
        if let Some(tokens) = value["cache_creation_input_tokens"].as_u64() {
            usage.cache_creation_tokens = Some(tokens);
        }
    }
    if let Some(tokens) = value[output].as_u64() {
        usage.output_tokens = Some(tokens);
    }
}
