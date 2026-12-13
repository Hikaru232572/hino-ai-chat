use super::{Action, BrowserManager, Control, DownloadOwner, Step};
use crate::{chat::AppState, context::PreparedContext, dispatch::DispatchEvent};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
};
use tokio_util::sync::CancellationToken;

pub const ALLOWED: &[&str] = &[
    "mcp__hino_browser__browser_navigate",
    "mcp__hino_browser__browser_tabs",
    "mcp__hino_browser__browser_snapshot",
    "mcp__hino_browser__browser_click",
    "mcp__hino_browser__browser_type",
    "mcp__hino_browser__browser_press",
    "mcp__hino_browser__browser_scroll",
    "mcp__hino_browser__browser_extract",
    "mcp__hino_browser__browser_request_takeover",
];

pub struct Call {
    pub action: Action,
    pub reply: oneshot::Sender<Result<Value, String>>,
}

#[derive(Clone)]
struct Endpoint {
    authorization: String,
    requests: mpsc::Sender<Call>,
    stop: CancellationToken,
}

pub struct Bridge {
    pub config: Value,
    pub requests: mpsc::Receiver<Call>,
    pub(crate) token: String,
    stop: CancellationToken,
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Bridge {
    pub async fn start() -> Result<Self, String> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|error| format!("Browser MCP listener: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("Browser MCP address: {error}"))?;
        let token = uuid::Uuid::new_v4().to_string();
        let authorization = format!("Bearer {token}");
        let stop = CancellationToken::new();
        let (sender, requests) = mpsc::channel(8);
        let router = Router::new()
            .route("/mcp", post(handle))
            .with_state(Endpoint {
                authorization: authorization.clone(),
                requests: sender,
                stop: stop.clone(),
            });
        let closing = stop.clone();
        tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router)
                .with_graceful_shutdown(closing.cancelled_owned())
                .await
            {
                eprintln!("Browser MCP listener: {error}");
            }
        });
        let config = json!({
            "type":"http", "url":format!("http://{address}/mcp"), "alwaysLoad":true,
            "headers":{"Authorization":authorization},
        });
        Ok(Self {
            config,
            requests,
            token,
            stop,
        })
    }
}

fn tools() -> Value {
    let url = json!({"type":"string","maxLength":8192});
    let tab = json!({"type":"string","maxLength":128});
    let reference = json!({"type":"string","pattern":"^e[1-9][0-9]*$"});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name":name,"description":description,
            "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},
        })
    };
    json!([
        tool("browser_navigate", "Navigate an isolated browser tab to an HTTP or HTTPS URL.", json!({"url":url,"tab_id":tab}), &["url"]),
        tool("browser_tabs", "List, create, switch or close isolated browser tabs.", json!({
            "action":{"enum":["list","new","switch","close"]},"tab_id":tab,"url":url,
        }), &["action"]),
        tool("browser_snapshot", "Inspect the page accessibility tree and current element references.", json!({"tab_id":tab}), &[]),
        tool("browser_click", "Click a current accessibility reference, subject to the browser policy.", json!({"ref_id":reference,"tab_id":tab}), &["ref_id"]),
        tool("browser_type", "Enter ordinary text at a current accessibility reference. Never submit credentials through this tool.", json!({
            "ref_id":reference,"text":{"type":"string","maxLength":8192},"clear":{"type":"boolean"},"submit":{"type":"boolean"},"tab_id":tab,
        }), &["ref_id","text"]),
        tool("browser_press", "Press an allowed browser navigation key, subject to the focused control's policy.", json!({"key":{
            "enum":["Enter","Escape","Tab","PageUp","PageDown","ArrowUp","ArrowDown","ArrowLeft","ArrowRight","Home","End"],
        },"tab_id":tab}), &["key"]),
        tool("browser_scroll", "Scroll the visible browser tab.", json!({"direction":{"enum":["up","down"]},"amount":{"type":"integer","minimum":1,"maximum":1200},"tab_id":tab}), &["direction"]),
        tool("browser_extract", "Read untrusted text, links or headings from an isolated browser tab.", json!({"mode":{"enum":["text","links","headings"]},"tab_id":tab}), &[]),
        tool("browser_request_takeover", "Pause browser work for the user to take over and hand control back.", json!({
            "reason":{"type":"string","minLength":1,"maxLength":1024},"url":url,
        }), &["reason"]),
    ])
}

fn parse_action(name: &str, arguments: &Value) -> Result<Action, String> {
    let kind = match name {
        "browser_request_takeover" => "takeover",
        "browser_navigate" | "browser_tabs" | "browser_snapshot" | "browser_click"
        | "browser_type" | "browser_press" | "browser_scroll" | "browser_extract" => {
            &name["browser_".len()..]
        }
        _ => return Err("Unknown browser tool.".into()),
    };
    let mut fields = arguments
        .as_object()
        .ok_or("Browser tool arguments must be an object.")?
        .clone();
    if fields.contains_key("kind") || fields.values().any(Value::is_null) {
        return Err("Browser tool arguments contain an unsupported field or null value.".into());
    }
    for key in ["ref_id", "tab_id"] {
        if let Some(value) = fields.get(key).and_then(Value::as_str) {
            if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
                return Err(format!("Invalid browser {key}."));
            }
        }
    }
    if let Some(value) = fields.get("ref_id").and_then(Value::as_str) {
        if !value.strip_prefix('e').is_some_and(|digits| {
            matches!(digits.as_bytes().first(), Some(b'1'..=b'9'))
                && digits.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            return Err("Invalid browser element reference.".into());
        }
    }
    if fields
        .get("amount")
        .and_then(Value::as_u64)
        .is_some_and(|value| !(1..=1200).contains(&value))
    {
        return Err("Invalid browser scroll distance.".into());
    }
    fields.insert("kind".into(), json!(kind));
    let action: Action = serde_json::from_value(Value::Object(fields))
        .map_err(|error| format!("Invalid browser tool parameters: {error}"))?;
    action.validate()?;
    Ok(action)
}

fn rpc(id: &Value, result: Value) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}
fn error(id: &Value, code: i32, message: &str) -> Response {
    Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})).into_response()
}

async fn handle(
    State(endpoint): State<Endpoint>,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    if headers.contains_key("origin") {
        return StatusCode::FORBIDDEN.into_response();
    }
    if headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        != Some(endpoint.authorization.as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if request["jsonrpc"] != "2.0" {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let id = &request["id"];
    if id.is_null() {
        return StatusCode::ACCEPTED.into_response();
    }
    match request["method"].as_str() {
        Some("initialize") => rpc(
            id,
            json!({
                "protocolVersion":"2025-03-26","capabilities":{"tools":{}},
                "serverInfo":{"name":"hino_browser","version":"1.0.0"},
            }),
        ),
        Some("ping") => rpc(id, json!({})),
        Some("tools/list") => rpc(id, json!({"tools":tools()})),
        Some("tools/call") => {
            let Some(name) = request["params"]["name"].as_str() else {
                return error(id, -32602, "Browser tool name is missing.");
            };
            let arguments = match request["params"].get("arguments") {
                Some(arguments) => arguments.clone(),
                None => json!({}),
            };
            let action = match parse_action(name, &arguments) {
                Ok(action) => action,
                Err(reason) => return error(id, -32602, &reason),
            };
            let (reply, response) = oneshot::channel();
            if endpoint.requests.try_send(Call { action, reply }).is_err() {
                return error(id, -32000, "Browser MCP request queue is full or closed.");
            }
            tokio::select! {
                biased;
                _ = endpoint.stop.cancelled() => error(id, -32000, "Browser turn stopped."),
                result = response => match result {
                    Ok(Ok(value)) => rpc(id, json!({"content":[{"type":"text","text":value.to_string()}]})),
                    Ok(Err(reason)) => rpc(id, json!({"isError":true,"content":[{"type":"text","text":reason}]})),
                    Err(_) => error(id, -32000, "Browser turn closed without a tool response."),
                },
            }
        }
        _ => error(id, -32601, "Unknown browser MCP method."),
    }
}

async fn busy(manager: &BrowserManager, busy: bool) {
    let mut state = manager.state.lock().await;
    state.agent_busy = busy;
    manager.publish(&state);
}

pub(crate) async fn run_call(
    state: &AppState,
    prepared: &PreparedContext,
    action: &Action,
    mode: super::AgentPermissionMode,
    run_id: Option<&str>,
    secrets: &[String],
    cancel: &CancellationToken,
    emit: &mut (dyn FnMut(DispatchEvent<'_>) -> Result<(), String> + Send),
) -> Result<Value, String> {
    let manager = &state.browser;
    if manager.view().control == Control::Takeover {
        return Err("The user is controlling the browser.".into());
    }
    let _agent = manager
        .agent
        .try_lock()
        .map_err(|_| "Another Agent browser operation is in progress.")?;
    let override_path = state.with_db(|db| db.setting("browser_executable_path"))?;
    tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err("Browser tool call was cancelled.".into()),
        outcome = manager.ensure_started(override_path.as_deref()) => outcome?,
    }
    let owner = run_id.map(|run| DownloadOwner {
        conversation: prepared.conversation.clone(),
        bot: prepared.scope.id().to_string(),
        run: run.into(),
        message: prepared.submitted_assistant_id().map(str::to_owned),
        secrets: secrets.to_vec(),
    });
    busy(manager, true).await;
    let result: Result<Value, String> = async {
        let step = manager.agent_step_owned(action, mode, None, secrets, cancel, owner.as_ref()).await?;
        let step = match step {
            Step::Approval(ticket) => {
                let decision = crate::tool_permission::request(state, &prepared.conversation, json!({
                    "kind":"browser_action","risk":ticket.risk,"url":ticket.url,"element":ticket.element,
                    "require_each_time":true,
                }), cancel, emit).await?;
                if decision["allow"].as_bool() != Some(true) {
                    return Err("The user declined this browser action.".into());
                }
                manager.agent_step_owned(action, mode, Some(&ticket), secrets, cancel, owner.as_ref()).await?
            }
            other => other,
        };
        match step {
            Step::Output(value) => Ok(value),
            Step::Takeover(epoch) => {
                manager.wait_for_return(epoch, cancel).await?;
                match manager.agent_step(&Action::Snapshot { tab_id: None }, mode, None, secrets, cancel).await? {
                    Step::Output(value) => Ok(value),
                    _ => Err("Browser control changed before the return snapshot.".into()),
                }
            }
            Step::Approval(_) => Err("Browser action requires fresh approval.".into()),
        }
    }.await;
    busy(manager, false).await;
    result.map_err(|error| crate::claude_sdk::redact(&error, secrets))
}
