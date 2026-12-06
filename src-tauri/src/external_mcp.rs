//! A bounded, user-approved external lookup. The app supplies one configured
//! receiver and sends only the query entered for this operation.
use crate::api::{checked_send, SendGate};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{collections::HashSet, time::Duration};
use tokio_util::sync::CancellationToken;

const PROTOCOL: &str = "2025-03-26";
const MAX_RESPONSE: usize = 512 * 1024;

pub struct ExternalMcp {
    url: url::Url,
    tool: String,
    token: Option<String>,
}

impl ExternalMcp {
    pub fn new(url: &str, tool: &str, token: Option<String>) -> Result<Self, String> {
        let url = url::Url::parse(url).map_err(|_| "外部 MCP 地址无效。")?;
        if !(url.scheme() == "https" || url.scheme() == "http" && crate::api::loopback(&url))
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || tool.is_empty()
            || tool.len() > 128
            || !tool
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err("外部 MCP 地址或配置工具名无效。".into());
        }
        if token
            .as_deref()
            .is_some_and(|value| value.len() > 4096 || value.chars().any(char::is_whitespace))
        {
            return Err("外部 MCP 凭据格式无效。".into());
        }
        Ok(Self {
            url,
            tool: tool.into(),
            token,
        })
    }

    pub fn lookup(&self, query: &str) -> Result<ExternalLookup<'_>, String> {
        if query.trim().is_empty() || query.chars().count() > 512 {
            return Err("外部查询需为 1–512 字符。".into());
        }
        Ok(ExternalLookup {
            server: self,
            query: query.trim().into(),
            request_id: crate::models::id(),
        })
    }
}

pub struct ExternalLookup<'a> {
    server: &'a ExternalMcp,
    query: String,
    request_id: String,
}

impl ExternalLookup<'_> {
    pub fn summary(&self) -> String {
        format!(
            "接收方：{}\n外部工具：{}\n\n{}",
            self.server.url, self.server.tool, self.query
        )
    }

    pub async fn execute(
        self,
        confirmed: bool,
        cancel: &CancellationToken,
        gate: &mut SendGate<'_>,
    ) -> Result<String, String> {
        if !confirmed || cancel.is_cancelled() {
            return Err("外部 MCP 查询未获确认。".into());
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| "无法初始化外部 MCP 连接。")?;
        let mut session = Session {
            server: self.server,
            client,
            id: None,
            seq: 0,
        };
        let (hello, session_id) = session
            .post(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL, "capabilities": {},
                    "clientInfo": {"name": "Hino", "version": env!("CARGO_PKG_VERSION")}
                }),
                cancel,
                gate,
            )
            .await?;
        if hello["protocolVersion"] != PROTOCOL || !hello["capabilities"]["tools"].is_object() {
            return Err("外部 MCP 协议或工具能力不受支持。".into());
        }
        session.id = session_id;
        session
            .post("notifications/initialized", json!({}), cancel, gate)
            .await?;
        let tool = session.lookup_contract(cancel, gate).await?;
        if session.lookup_contract(cancel, gate).await? != tool {
            return Err("外部工具声明已变化，请重新确认。".into());
        }
        let (output, _) = session
            .post(
                "tools/call",
                json!({
                    "name": self.server.tool, "arguments": {"query": self.query},
                }),
                cancel,
                gate,
            )
            .await?;
        if output["isError"] == true {
            return Err("外部 MCP 工具返回错误。".into());
        }
        let mut text = output["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|part| part["type"] == "text")
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return Err("外部工具未返回可读文本。".into());
        }
        if let Some(token) = self
            .server
            .token
            .as_deref()
            .filter(|token| !token.is_empty())
        {
            text = text.replace(token, "[已遮蔽]");
        }
        Ok(format!(
            "外部 MCP · {} · {}\n\n{text}",
            self.server.tool, self.request_id
        ))
    }
}

struct Session<'a> {
    server: &'a ExternalMcp,
    client: reqwest::Client,
    id: Option<reqwest::header::HeaderValue>,
    seq: u32,
}

impl Session<'_> {
    async fn lookup_contract(
        &mut self,
        cancel: &CancellationToken,
        gate: &mut SendGate<'_>,
    ) -> Result<Value, String> {
        let mut seen = HashSet::new();
        let mut cursor: Option<String> = None;
        let mut selected = None;
        for _ in 0..16 {
            let params = cursor
                .as_ref()
                .map_or_else(|| json!({}), |value| json!({"cursor": value}));
            let (page, _) = self.post("tools/list", params, cancel, gate).await?;
            let tools = page["tools"].as_array().ok_or("外部工具列表无效。")?;
            for tool in tools.iter().filter(|tool| tool["name"] == self.server.tool) {
                if selected.is_some() {
                    return Err("外部工具列表包含重复的工具名。".into());
                }
                selected = Some(tool.clone());
            }
            let Some(next) = page["nextCursor"].as_str() else {
                let tool = selected.ok_or("已配置的外部工具已下线。")?;
                let schema = &tool["inputSchema"];
                if tool["annotations"]["readOnlyHint"] != true
                    || schema["type"] != "object"
                    || schema["properties"]
                        .as_object()
                        .is_none_or(|props| props.len() != 1)
                    || schema["properties"]["query"]["type"] != "string"
                {
                    return Err("外部工具不再符合已配置的只读查询合同。".into());
                }
                return Ok(tool);
            };
            if next.len() > 1024 || !seen.insert(next.to_owned()) {
                return Err("外部工具列表分页无效。".into());
            }
            cursor = Some(next.into());
        }
        Err("外部工具列表超过分页上限。".into())
    }

    async fn post(
        &mut self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
        gate: &mut SendGate<'_>,
    ) -> Result<(Value, Option<reqwest::header::HeaderValue>), String> {
        self.seq += 1;
        let mut body = json!({"jsonrpc":"2.0", "method":method, "params":params});
        let notification = method.starts_with("notifications/");
        if !notification {
            body["id"] = json!(self.seq);
        }
        let mut request = self
            .client
            .post(self.server.url.clone())
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL)
            .json(&body);
        if let Some(id) = &self.id {
            request = request.header("MCP-Session-Id", id);
        }
        if let Some(key) = &self.server.token {
            request = request.bearer_auth(key);
        }
        let response = checked_send(request, cancel, gate).await?;
        if !response.status().is_success() {
            return Err("外部 MCP 服务拒绝请求。".into());
        }
        if notification {
            return Ok((Value::Null, None));
        }
        let session_id = response.headers().get("MCP-Session-Id").cloned();
        if session_id
            .as_ref()
            .is_some_and(|id| id.as_bytes().len() > 256)
        {
            return Err("外部 MCP 会话标识无效。".into());
        }
        let sse = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|header| header.to_str().ok())
            .is_some_and(|value| value.starts_with("text/event-stream"));
        let mut stream = response.bytes_stream();
        let mut bytes = Vec::new();
        let mut sse_offset = 0;
        let mut event = Vec::new();
        while let Some(chunk) = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("外部 MCP 查询已取消。".into()),
            chunk = stream.next() => chunk,
        } {
            let chunk = chunk.map_err(|_| "无法读取外部 MCP 响应。")?;
            if chunk.len() > MAX_RESPONSE.saturating_sub(bytes.len()) {
                return Err("外部 MCP 响应超过上限。".into());
            }
            bytes.extend_from_slice(&chunk);
            if sse {
                while let Some(end) = bytes[sse_offset..].iter().position(|byte| *byte == b'\n') {
                    let line = &bytes[sse_offset..sse_offset + end];
                    sse_offset += end + 1;
                    let line = line.strip_suffix(b"\r").unwrap_or(line);
                    if let Some(data) = line.strip_prefix(b"data:") {
                        if !event.is_empty() {
                            event.push(b'\n');
                        }
                        event.extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
                    } else if line.is_empty() && !event.is_empty() {
                        if let Some(result) = rpc_result(&event, self.seq)? {
                            return Ok((result, session_id));
                        }
                        event.clear();
                    }
                }
            }
        }
        if !sse {
            if let Some(result) = rpc_result(&bytes, self.seq)? {
                return Ok((result, session_id));
            }
        }
        Err("外部 MCP 响应缺少本次操作结果。".into())
    }
}

fn rpc_result(bytes: &[u8], id: u32) -> Result<Option<Value>, String> {
    let body: Value = serde_json::from_slice(bytes).map_err(|_| "外部 MCP 响应格式无效。")?;
    if body["method"] == "notifications/tools/list_changed" {
        return Err("外部工具列表已变化，请重新确认。".into());
    }
    if body["jsonrpc"] != "2.0" || body["id"] != id {
        return Ok(None);
    }
    body.get("result")
        .cloned()
        .map(Some)
        .ok_or_else(|| "外部 MCP 请求失败。".into())
}
