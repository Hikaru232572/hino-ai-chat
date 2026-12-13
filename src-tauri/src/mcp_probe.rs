use super::{McpToolInfo, RuntimeMcpServer, Transport};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{process::Stdio as ProcessStdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;

const VERSION: &str = "2025-03-26";
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
pub(crate) const SYSTEM_ENV: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SystemRoot",
    "ComSpec",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "HOME",
    "APPDATA",
    "LOCALAPPDATA",
    "LANG",
    "LC_ALL",
];

fn initialize() -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":VERSION,"capabilities":{},"clientInfo":{"name":"Hino","version":"2"}
    }})
}

fn initialized() -> Value {
    json!({"jsonrpc":"2.0","method":"notifications/initialized"})
}

fn list_tools(id: u64, cursor: Option<&str>) -> Value {
    let mut request = json!({"jsonrpc":"2.0","id":id,"method":"tools/list"});
    if let Some(cursor) = cursor {
        request["params"] = json!({"cursor":cursor});
    }
    request
}

fn result(value: Value, id: u64) -> Result<Value, String> {
    if value["jsonrpc"] != "2.0" || value["id"].as_u64() != Some(id) {
        return Err(format!("Invalid MCP response to request {id}: {value}"));
    }
    match (value.get("result"), value.get("error")) {
        (Some(result), None) => Ok(result.clone()),
        _ => Err(format!("MCP request {id}: {value}")),
    }
}

fn collect_tools(value: Value, tools: &mut Vec<McpToolInfo>) -> Result<Option<String>, String> {
    let list = value["tools"]
        .as_array()
        .ok_or_else(|| format!("Invalid MCP tool list: {value}"))?;
    for tool in list.iter().take(200 - tools.len()) {
        let name = tool["name"]
            .as_str()
            .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
            .ok_or_else(|| format!("Invalid MCP tool name: {tool}"))?
            .to_owned();
        let description = match tool.get("description") {
            None | Some(Value::Null) => "",
            Some(value) => value
                .as_str()
                .ok_or_else(|| format!("Invalid MCP tool description: {value}"))?,
        }
        .to_owned();
        tools.push(McpToolInfo { name, description });
    }
    if tools.len() == 200 {
        return Ok(None);
    }
    match value.get("nextCursor") {
        None => Ok(None),
        Some(cursor) => cursor
            .as_str()
            .map(|s| Some(s.to_owned()))
            .ok_or_else(|| format!("Invalid MCP pagination cursor: {cursor}")),
    }
}

async fn body(mut response: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("MCP HTTP body: {e:?}"))?
    {
        if chunk.len() > MAX_RESPONSE - bytes.len() {
            return Err("MCP HTTP body exceeded 2 MiB.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

struct Http {
    client: reqwest::Client,
    headers: reqwest::header::HeaderMap,
    url: String,
}

impl Http {
    async fn post(&self, request: Value) -> Result<reqwest::Response, String> {
        let response = self
            .client
            .post(&self.url)
            .headers(self.headers.clone())
            .json(&request)
            .send()
            .await
            .map_err(|e| format!("MCP HTTP: {e:?}"))?;
        let status = response.status();
        if !status.is_success() {
            let bytes = body(response).await?;
            return Err(format!(
                "MCP HTTP {status}: {}",
                String::from_utf8_lossy(&bytes)
            ));
        }
        Ok(response)
    }
}

async fn parse_http(response: reqwest::Response, id: u64) -> Result<Value, String> {
    let sse = response.headers().get("content-type").is_some_and(|value| {
        value.as_bytes().split(|b| *b == b';').next() == Some(b"text/event-stream")
    });
    if sse {
        let mut total = 0;
        let bounded = response
            .bytes_stream()
            .map(move |chunk| -> Result<_, String> {
                let chunk = chunk.map_err(|e| format!("{e:?}"))?;
                total += chunk.len();
                if total > MAX_RESPONSE {
                    return Err("MCP event stream exceeded 2 MiB before the response.".into());
                }
                Ok(chunk)
            });
        let mut events = bounded.eventsource();
        while let Some(event) = events.next().await {
            let event = event.map_err(|e| format!("MCP event stream: {e:?}"))?;
            if event.data.trim().is_empty() {
                continue;
            }
            let value: Value = serde_json::from_str(&event.data)
                .map_err(|e| format!("MCP event JSON: {e}: {}", event.data))?;
            if value.get("id").is_some() {
                return result(value, id);
            }
        }
        return Err(format!("MCP event stream closed before response {id}."));
    }
    let bytes = body(response).await?;
    let value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("MCP HTTP JSON: {e}: {}", String::from_utf8_lossy(&bytes)))?;
    result(value, id)
}

async fn probe_http(server: &RuntimeMcpServer) -> Result<Vec<McpToolInfo>, String> {
    use reqwest::header::{HeaderName, HeaderValue, ACCEPT};
    let cancel = CancellationToken::new();
    let _cancel_on_drop = cancel.clone().drop_guard();
    let mut http = Http {
        client: crate::proxy::client_for_url(&server.entry.url, &cancel).await?,
        headers: Default::default(),
        url: server.entry.url.clone(),
    };
    http.headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/json, text/event-stream"),
    );
    for (key, value) in &server.secrets.headers {
        let key = HeaderName::from_bytes(key.as_bytes()).map_err(|e| e.to_string())?;
        let mut value = HeaderValue::from_str(value).map_err(|e| e.to_string())?;
        value.set_sensitive(true);
        http.headers.insert(key, value);
    }
    if server.entry.legacy_sse {
        return probe_legacy_sse(http).await;
    }
    let response = http.post(initialize()).await?;
    if let Some(session) = response.headers().get("mcp-session-id") {
        http.headers.insert("mcp-session-id", session.clone());
    }
    let init = parse_http(response, 1).await?;
    let version = init["protocolVersion"]
        .as_str()
        .ok_or_else(|| format!("MCP initialize response is missing protocolVersion: {init}"))?;
    http.headers.insert(
        "mcp-protocol-version",
        HeaderValue::from_str(version).map_err(|e| e.to_string())?,
    );
    http.post(initialized()).await?;
    let mut tools = Vec::new();
    let mut cursor = None;
    for id in 2..=201 {
        let response = http.post(list_tools(id, cursor.as_deref())).await?;
        cursor = collect_tools(parse_http(response, id).await?, &mut tools)?;
        if cursor.is_none() {
            return Ok(tools);
        }
    }
    Err("MCP tool enumeration exceeded 200 pages.".into())
}

struct Stdio {
    input: tokio::process::ChildStdin,
    output: BufReader<tokio::process::ChildStdout>,
    framed: bool,
}

async fn bounded_line(
    output: &mut (impl tokio::io::AsyncBufRead + Unpin),
) -> Result<Vec<u8>, String> {
    let mut line = Vec::new();
    loop {
        let chunk = output
            .fill_buf()
            .await
            .map_err(|e| format!("MCP stdout: {e}"))?;
        if chunk.is_empty() {
            return Ok(line);
        }
        let newline = chunk.iter().position(|&b| b == b'\n');
        let size = match newline {
            Some(index) => index + 1,
            None => chunk.len(),
        };
        if line.len() + size > MAX_RESPONSE {
            return Err("MCP stdio response exceeded 2 MiB.".into());
        }
        line.extend_from_slice(&chunk[..size]);
        output.consume(size);
        if newline.is_some() {
            return Ok(line);
        }
    }
}

impl Stdio {
    async fn send(&mut self, value: Value) -> Result<(), String> {
        let json = value.to_string();
        let wire = if self.framed {
            format!("Content-Length: {}\r\n\r\n{json}", json.len())
        } else {
            format!("{json}\n")
        };
        self.input
            .write_all(wire.as_bytes())
            .await
            .map_err(|e| format!("MCP stdin: {e}"))
    }

    async fn response(&mut self, id: u64) -> Result<Value, String> {
        loop {
            let line = bounded_line(&mut self.output).await?;
            if line.is_empty() {
                return Err(format!("MCP stdout closed before response {id}."));
            }
            let text = std::str::from_utf8(&line)
                .map_err(|e| format!("MCP stdout: {e}"))?
                .trim();
            if text.is_empty() {
                continue;
            }
            let value = if text.to_ascii_lowercase().starts_with("content-length:") {
                self.framed = true;
                let len = text["content-length:".len()..]
                    .trim()
                    .parse::<usize>()
                    .map_err(|e| format!("MCP Content-Length: {e}: {text}"))?;
                if len > MAX_RESPONSE {
                    return Err("MCP stdio response exceeded 2 MiB.".into());
                }
                loop {
                    let header = bounded_line(&mut self.output).await?;
                    if header.is_empty() {
                        return Err("MCP stdout closed before framed body.".into());
                    }
                    if header == b"\r\n" || header == b"\n" {
                        break;
                    }
                }
                let mut bytes = vec![0; len];
                self.output
                    .read_exact(&mut bytes)
                    .await
                    .map_err(|e| format!("MCP framed body: {e}"))?;
                serde_json::from_slice::<Value>(&bytes).map_err(|e| {
                    format!("MCP framed JSON: {e}: {}", String::from_utf8_lossy(&bytes))
                })?
            } else {
                serde_json::from_str(text).map_err(|e| format!("MCP stdout JSON: {e}: {text}"))?
            };
            if value.get("id").is_some() {
                return result(value, id);
            }
        }
    }

    async fn exchange(&mut self) -> Result<Vec<McpToolInfo>, String> {
        self.send(initialize()).await?;
        let init = self.response(1).await?;
        if !init["protocolVersion"].is_string() {
            return Err(format!(
                "MCP initialize response is missing protocolVersion: {init}"
            ));
        }
        self.send(initialized()).await?;
        let mut tools = Vec::new();
        let mut cursor = None;
        for id in 2..=201 {
            self.send(list_tools(id, cursor.as_deref())).await?;
            cursor = collect_tools(self.response(id).await?, &mut tools)?;
            if cursor.is_none() {
                return Ok(tools);
            }
        }
        Err("MCP tool enumeration exceeded 200 pages.".into())
    }
}

async fn stderr_tail(mut stderr: impl AsyncRead + Unpin) -> Result<Vec<u8>, String> {
    let mut tail = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let size = stderr
            .read(&mut buffer)
            .await
            .map_err(|e| format!("MCP stderr: {e}"))?;
        if size == 0 {
            return Ok(tail);
        }
        let drop = (tail.len() + size).saturating_sub(32768);
        tail.drain(..drop);
        tail.extend_from_slice(&buffer[..size]);
    }
}

async fn probe_stdio(server: &RuntimeMcpServer) -> Result<Vec<McpToolInfo>, String> {
    let mut command = Command::new(&server.entry.command);
    command
        .args(&server.entry.args)
        .env_clear()
        .envs(
            SYSTEM_ENV
                .iter()
                .filter_map(|key| std::env::var_os(key).map(|value| (*key, value))),
        )
        .envs(&server.secrets.env)
        .creation_flags(0x08000000)
        .kill_on_drop(true)
        .stdin(ProcessStdio::piped())
        .stdout(ProcessStdio::piped())
        .stderr(ProcessStdio::piped());
    if !server.entry.cwd.is_empty() {
        command.current_dir(&server.entry.cwd);
    }
    let mut child = command.spawn().map_err(|e| format!("MCP spawn: {e}"))?;
    let tree = crate::codex_jobs::ProcessTree::attach(&child)?;
    let mut io = Stdio {
        input: child.stdin.take().ok_or("MCP child has no stdin.")?,
        output: BufReader::new(child.stdout.take().ok_or("MCP child has no stdout.")?),
        framed: false,
    };
    let stderr = child.stderr.take().ok_or("MCP child has no stderr.")?;
    let exchange = async {
        let outcome = match tokio::time::timeout(Duration::from_secs(15), io.exchange()).await {
            Ok(outcome) => outcome,
            Err(error) => Err(format!("MCP stdio timeout (15 s): {error}")),
        };
        let status = child
            .try_wait()
            .map_err(|e| format!("MCP child status: {e}"));
        drop(tree);
        let cleanup = child
            .wait()
            .await
            .map_err(|e| format!("MCP child wait: {e}"));
        Ok::<_, String>((outcome, status?, cleanup?))
    };
    let (result, stderr) = tokio::join!(exchange, stderr_tail(stderr));
    let (result, before_cleanup, status) = result?;
    let stderr = stderr?;
    match (result, before_cleanup) {
        (Ok(tools), None) => Ok(tools),
        (Ok(tools), Some(status)) if status.success() => Ok(tools),
        (outcome, _) => {
            let message = match outcome {
                Err(error) => error,
                Ok(_) => "MCP child exited after enumerating tools.".into(),
            };
            Err(format!(
                "{message} ({status})\n{}",
                String::from_utf8_lossy(&stderr)
            ))
        }
    }
}

pub(super) async fn probe(server: &RuntimeMcpServer) -> Result<Vec<McpToolInfo>, String> {
    match server.entry.transport {
        Transport::Stdio => probe_stdio(server).await,
        Transport::Http => tokio::time::timeout(Duration::from_secs(15), probe_http(server))
            .await
            .map_err(|e| format!("MCP HTTP timeout (15 s): {e}"))?,
    }
}

async fn probe_legacy_sse(mut http: Http) -> Result<Vec<McpToolInfo>, String> {
    let initial = url::Url::parse(&http.url).map_err(|e| e.to_string())?;
    let response = http
        .client
        .get(initial.clone())
        .headers(http.headers.clone())
        .send()
        .await
        .map_err(|e| format!("MCP SSE: {e:?}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "MCP SSE HTTP {status}: {}",
            String::from_utf8_lossy(&body(response).await?)
        ));
    }
    let mut total = 0;
    let bounded = response
        .bytes_stream()
        .map(move |chunk| -> Result<_, String> {
            let chunk = chunk.map_err(|e| format!("{e:?}"))?;
            total += chunk.len();
            if total > MAX_RESPONSE {
                return Err("MCP SSE stream exceeded 2 MiB.".into());
            }
            Ok(chunk)
        });
    let mut events = bounded.eventsource();
    let endpoint = loop {
        let event = events
            .next()
            .await
            .ok_or("MCP SSE closed before its endpoint event.")?
            .map_err(|e| format!("MCP SSE: {e:?}"))?;
        if event.event == "endpoint" {
            break initial
                .join(&event.data)
                .map_err(|e| format!("MCP SSE endpoint: {e}"))?;
        }
    };
    if endpoint.origin() != initial.origin()
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
        || endpoint.fragment().is_some()
    {
        return Err("MCP SSE endpoint does not belong to the configured origin.".into());
    }
    http.url = endpoint.to_string();
    async fn next_reply(
        events: &mut (impl futures_util::Stream<
            Item = Result<eventsource_stream::Event, eventsource_stream::EventStreamError<String>>,
        > + Unpin),
        id: u64,
    ) -> Result<Value, String> {
        while let Some(event) = events.next().await {
            let event = event.map_err(|e| format!("MCP SSE: {e:?}"))?;
            if event.event == "message" {
                let value: Value = serde_json::from_str(&event.data)
                    .map_err(|e| format!("MCP SSE JSON: {e}: {}", event.data))?;
                if value.get("id").is_some() {
                    return result(value, id);
                }
            }
        }
        Err(format!("MCP SSE closed before response {id}."))
    }
    http.post(initialize()).await?;
    let init = next_reply(&mut events, 1).await?;
    let version = init["protocolVersion"]
        .as_str()
        .ok_or_else(|| format!("MCP initialize response is missing protocolVersion: {init}"))?;
    http.headers.insert(
        "mcp-protocol-version",
        reqwest::header::HeaderValue::from_str(version).map_err(|e| e.to_string())?,
    );
    http.post(initialized()).await?;
    let mut tools = Vec::new();
    let mut cursor = None;
    for id in 2..=201 {
        http.post(list_tools(id, cursor.as_deref())).await?;
        cursor = collect_tools(next_reply(&mut events, id).await?, &mut tools)?;
        if cursor.is_none() {
            return Ok(tools);
        }
    }
    Err("MCP tool enumeration exceeded 200 pages.".into())
}
