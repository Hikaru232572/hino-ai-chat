use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{collections::HashMap, net::IpAddr, time::Duration};
use tokio::{
    net::TcpStream,
    sync::{broadcast, mpsc, oneshot, watch},
};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
    MaybeTlsStream, WebSocketStream,
};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

pub fn validate_endpoint(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|error| format!("CDP endpoint: {error}"))?;
    let loopback = match url.host() {
        Some(Host::Ipv4(addr)) => IpAddr::V4(addr).is_loopback() && addr.octets() == [127, 0, 0, 1],
        Some(Host::Ipv6(addr)) => addr.is_loopback(),
        _ => false,
    };
    if url.scheme() != "ws"
        || !loopback
        || url.port().is_none()
        || url.username() != ""
        || url.password().is_some()
        || url.fragment().is_some()
        || !url.path().starts_with("/devtools/")
    {
        return Err("CDP requires a local ws://127.0.0.1 or ws://[::1] DevTools endpoint.".into());
    }
    Ok(url)
}

#[derive(Clone, Debug)]
pub(crate) struct Event {
    pub method: String,
    pub session: Option<String>,
    pub params: Value,
}

type Reply = oneshot::Sender<Result<Value, String>>;
struct Request {
    method: &'static str,
    session: Option<String>,
    params: Value,
    reply: Reply,
}

pub(crate) struct Cdp {
    commands: mpsc::Sender<Request>,
    pub events: broadcast::Sender<Event>,
    pub failure: watch::Receiver<Option<String>>,
    stop: CancellationToken,
}

impl Drop for Cdp {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Cdp {
    pub async fn connect(endpoint: &str) -> Result<Self, String> {
        let url = validate_endpoint(endpoint)?;
        let cfg = WebSocketConfig::default()
            .max_message_size(Some(12 * 1024 * 1024))
            .max_frame_size(Some(12 * 1024 * 1024));
        let (socket, _) = tokio::time::timeout(
            COMMAND_TIMEOUT,
            connect_async_with_config(url.as_str(), Some(cfg), false),
        )
        .await
        .map_err(|error| format!("CDP handshake: {error}"))?
        .map_err(|error| format!("CDP WebSocket: {error}"))?;
        let (commands, rx) = mpsc::channel(32);
        let (events, _) = broadcast::channel(128);
        let (failed, failure) = watch::channel(None);
        let stop = CancellationToken::new();
        let actor_stop = stop.clone();
        let actor_events = events.clone();
        tokio::spawn(async move {
            if let Err(error) = drive(socket, rx, actor_events, actor_stop).await {
                failed.send_replace(Some(error));
            }
        });
        Ok(Self {
            commands,
            events,
            failure,
            stop,
        })
    }

    pub async fn call(
        &self,
        method: &'static str,
        session: Option<&str>,
        params: Value,
    ) -> Result<Value, String> {
        let (reply, response) = oneshot::channel();
        let run = async {
            self.commands
                .send(Request {
                    method,
                    session: session.map(str::to_owned),
                    params,
                    reply,
                })
                .await
                .map_err(|_| self.disconnected())?;
            response.await.map_err(|_| self.disconnected())?
        };
        tokio::time::timeout(COMMAND_TIMEOUT, run)
            .await
            .map_err(|error| format!("CDP {method}: {error}"))?
    }

    fn disconnected(&self) -> String {
        match self.failure.borrow().as_ref() {
            Some(error) => error.clone(),
            None => "CDP connection closed before the response.".into(),
        }
    }
}

fn wire(id: u64, method: &str, session: Option<&str>, params: Value) -> Message {
    let mut value = json!({"id":id,"method":method,"params":params});
    if let Some(session) = session {
        value["sessionId"] = json!(session);
    }
    Message::Text(value.to_string().into())
}

async fn drive(
    mut socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    mut commands: mpsc::Receiver<Request>,
    events: broadcast::Sender<Event>,
    stop: CancellationToken,
) -> Result<(), String> {
    let mut id = 0;
    let mut pending: HashMap<u64, (&str, Reply)> = HashMap::new();
    let mut housekeeping = HashMap::new();
    let mut last_frame = std::time::Instant::now() - Duration::from_secs(1);
    loop {
        tokio::select! {
            biased;
            _ = stop.cancelled() => return Ok(()),
            frame = socket.next() => {
                let frame = frame.ok_or("CDP WebSocket reached EOF.")?
                    .map_err(|error| format!("CDP receive: {error}"))?;
                let value: Value = match frame {
                    Message::Text(text) => serde_json::from_str(text.as_str()).map_err(|error| format!("CDP JSON: {error}"))?,
                    Message::Close(close) => return Err(format!("CDP WebSocket closed: {close:?}")),
                    Message::Ping(_) => {
                        socket.flush().await.map_err(|error| format!("CDP pong: {error}"))?;
                        continue;
                    }
                    _ => continue,
                };
                if let Some(response_id) = value["id"].as_u64() {
                    if let Some((method, reply)) = pending.remove(&response_id) {
                        let response = if let Some(error) = value.get("error") {
                            Err(format!("CDP {method}: {error}"))
                        } else {
                            value.get("result").cloned().ok_or_else(|| format!("CDP {method} omitted its result."))
                        };
                        if reply.send(response).is_err() {
                            // Caller timed out or left; the next response still has its own ID.
                            continue;
                        }
                    } else if let Some(method) = housekeeping.remove(&response_id) {
                        if let Some(error) = value.get("error") {
                            eprintln!("CDP {method}: {error}");
                        }
                    }
                    continue;
                }
                let method = value["method"].as_str().ok_or("CDP event omitted its method.")?;
                let session = value["sessionId"].as_str();
                let params = &value["params"];
                let followup = match method {
                    "Page.screencastFrame" => Some(("Page.screencastFrameAck", json!({
                        "sessionId": params["sessionId"].as_u64().ok_or("CDP frame omitted its acknowledgment ID.")?,
                    }))),
                    "Fetch.requestPaused" => {
                        let request = params["requestId"].as_str().ok_or("CDP paused request omitted its ID.")?;
                        let url = params["request"]["url"].as_str().ok_or("CDP paused request omitted its URL.")?;
                        if matches!(url, "about:blank" | "about:srcdoc") || super::policy::validate_navigation_url(url).is_ok() {
                            Some(("Fetch.continueRequest", json!({"requestId":request})))
                        } else {
                            Some(("Fetch.failRequest", json!({"requestId":request,"errorReason":"BlockedByClient"})))
                        }
                    }
                    _ => None,
                };
                if let Some((method, params)) = followup {
                    id += 1;
                    socket.send(wire(id, method, session, params)).await.map_err(|error| format!("CDP {method}: {error}"))?;
                    housekeeping.insert(id, method);
                }
                if method == "Page.screencastFrame" {
                    if last_frame.elapsed() < Duration::from_millis(80) {
                        continue;
                    }
                    last_frame = std::time::Instant::now();
                }
                if matches!(method, "Page.screencastFrame" | "Page.frameNavigated" | "Page.navigatedWithinDocument" | "Page.fileChooserOpened"
                    | "Target.targetCreated" | "Target.targetDestroyed" | "Target.targetInfoChanged"
                    | "Browser.downloadWillBegin" | "Browser.downloadProgress")
                    && events.send(Event { method: method.into(), session: session.map(str::to_owned), params: params.clone() }).is_err()
                {
                    // A peer can emit an event before the runtime subscribes or while it is shutting down.
                    continue;
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return Ok(()) };
                pending.retain(|_, (_, reply)| !reply.is_closed());
                if command.reply.is_closed() {
                    continue;
                }
                id += 1;
                socket.send(wire(id, command.method, command.session.as_deref(), command.params)).await
                    .map_err(|error| format!("CDP {} send: {error}", command.method))?;
                pending.insert(id, (command.method, command.reply));
            }
        }
    }
}
