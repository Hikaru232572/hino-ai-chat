use serde_json::Value;
use std::net::IpAddr;
use url::Url;
pub fn loopback(url: &Url) -> bool {
    match url.host_str() {
        Some("localhost") => true,
        Some(host) => host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}
pub fn normalize_base(value: &str) -> Result<String, String> {
    let mut u =
        Url::parse(value.trim()).map_err(|_| "API 地址无效，请填写完整的 http(s) 地址。")?;
    if u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err("API 地址不能包含账号、密码、查询参数或片段。".into());
    }
    if u.scheme() != "https" && !(u.scheme() == "http" && loopback(&u)) {
        return Err("远程 API 请使用 HTTPS；HTTP 仅用于本机模型服务。".into());
    }
    let mut path = u.path().trim_end_matches('/').to_string();
    if let Some(base) = path.strip_suffix("/chat/completions") {
        path = base.to_string();
    }
    u.set_path(&path);
    Ok(u.to_string().trim_end_matches('/').to_string())
}
#[derive(Debug, PartialEq)]
pub enum Chunk {
    Text(String),
    End(String),
    Usage { prompt: i64, completion: i64 },
    Skip,
}
pub struct StreamOutcome {
    pub status: String,
    pub usage: Option<(i64, i64)>,
    pub(crate) provider_ack: Option<Vec<u8>>,
}
pub async fn stream_completion(
    endpoint: &crate::models::Endpoint,
    messages: &[crate::models::WireMessage],
    cancel: &tokio_util::sync::CancellationToken,
    client: reqwest::Client,
    on_text: &mut (dyn FnMut(&str) -> Result<(), String> + Send),
) -> Result<String, String> {
    stream_checked_completion(
        endpoint,
        chat_payload(endpoint, messages, None)?,
        cancel,
        client,
        on_text,
        &mut |poll| Ok(poll()),
    )
    .await
    .map(|outcome| outcome.status)
}
pub type SendPoll = std::task::Poll<Result<reqwest::Response, reqwest::Error>>;
pub type SendGate<'a> =
    dyn FnMut(&mut dyn FnMut() -> SendPoll) -> Result<SendPoll, String> + Send + 'a;

pub(crate) fn chat_payload(
    endpoint: &crate::models::Endpoint,
    messages: &[crate::models::WireMessage],
    output: Option<(&str, usize)>,
) -> Result<Vec<u8>, String> {
    let mut payload = serde_json::json!({"model":endpoint.model,"messages":messages,"stream":true});
    if let Some((parameter, limit)) = output {
        payload[parameter] = serde_json::json!(limit);
    }
    serde_json::to_vec(&payload).map_err(|_| "无法编码聊天请求。".into())
}

/// Both chat and memory use this checked-poll mechanism; a permit is never cached
/// across Pending. Caller holds only a short local validation boundary per poll.
pub async fn checked_send(
    request: reqwest::RequestBuilder,
    cancel: &tokio_util::sync::CancellationToken,
    gate: &mut SendGate<'_>,
) -> Result<reqwest::Response, String> {
    use std::future::Future;
    // RequestBuilder::send enters the HTTP client synchronously. Construct its
    // transport future inside the first checked poll as well.
    let sending = async move { request.send().await };
    tokio::pin!(sending);
    let checked = std::future::poll_fn(|cx| match gate(&mut || sending.as_mut().poll(cx)) {
        Ok(std::task::Poll::Ready(r)) => std::task::Poll::Ready(r.map_err(network_error)),
        Ok(std::task::Poll::Pending) => std::task::Poll::Pending,
        Err(e) => std::task::Poll::Ready(Err(e)),
    });
    tokio::select! {biased;_=cancel.cancelled()=>Err("cancelled".into()),r=checked=>r}
}

pub(crate) enum BodyReadError {
    Cancelled,
    TooLarge,
    Transport,
}

pub(crate) async fn bounded_body(
    mut response: reqwest::Response,
    maximum: usize,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Vec<u8>, BodyReadError> {
    if response.content_length().is_some_and(|length| length > maximum as u64) {
        return Err(BodyReadError::TooLarge);
    }
    let mut bytes = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(BodyReadError::Cancelled),
            chunk = response.chunk() => chunk.map_err(|_| BodyReadError::Transport)?,
        };
        let Some(chunk) = chunk else { return Ok(bytes) };
        if chunk.len() > maximum - bytes.len() {
            return Err(BodyReadError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
}
pub async fn stream_checked_completion(
    endpoint: &crate::models::Endpoint,
    payload: Vec<u8>,
    cancel: &tokio_util::sync::CancellationToken,
    client: reqwest::Client,
    on_text: &mut (dyn FnMut(&str) -> Result<(), String> + Send),
    gate: &mut SendGate<'_>,
) -> Result<StreamOutcome, String> {
    use eventsource_stream::Eventsource;
    use futures_util::StreamExt;
    use std::time::Duration;
    let mut used = None;
    let mut request = client
        .post(&endpoint.url)
        .header("Accept", "text/event-stream")
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(payload);
    if !endpoint.key.is_empty() {
        request = request.bearer_auth(&endpoint.key);
    }
    // Each poll is checked under the caller's short DB gate. The lock is released
    // before Pending; it never spans a network wait or a stored approval permit.
    let response = tokio::select! {biased;_=cancel.cancelled()=>return Ok(StreamOutcome{status:"stopped".into(),usage:used,provider_ack:None}),r=checked_send(request,cancel,gate)=>r?};
    let provider_ack = response.headers().get("x-request-id")
        .or_else(|| response.headers().get("request-id"))
        .filter(|header| header.as_bytes().len() <= 256)
        .map(|header| header.as_bytes().to_vec());
    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            401 | 403 => "鉴权失败，请检查 API Key 和模型访问权限。",
            404 => "接口或模型不存在，请检查 Base URL 与模型 ID。",
            407 => "系统代理需要认证，请检查代理软件。",
            429 => "请求受到限制或额度不足，请稍后重试。",
            400 | 422 => "服务拒绝了请求，请检查模型及上下文长度。",
            500..=599 => "模型服务暂时不可用，请稍后重试。",
            _ => "API 请求失败，请检查服务配置。",
        }
        .into());
    }
    let mut stream = response.bytes_stream().eventsource();
    let mut progress = crate::stream_progress::StreamProgress::new(std::time::Instant::now());
    let mut clock = tokio::time::interval(Duration::from_millis(1000));
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(StreamOutcome{status:"stopped".into(),usage:used,provider_ack}),
            _ = clock.tick() => {
                // Heartbeat / empty frames only maintain the connection. The
                // effective-progress clock decides first-output and stall
                // timeouts; a slow reasoning route was granted its own budget.
                if let Some(kind) = progress.tick(std::time::Instant::now(), crate::stream_progress::StreamTick::Transport) {
                    return Err(match kind {
                        crate::stream_progress::StreamTimeout::FirstOutput =>
                            "进入模型流后长时间没有有效输出，请检查网络或模型状态。".into(),
                        crate::stream_progress::StreamTimeout::Stall =>
                            "模型输出停滞，已保留已收到的内容。".into(),
                    });
                }
            }
            frame = stream.next() => {
                match frame {
                    Some(Ok(event)) => {
                        for part in parse_chunk(&event.data)? {
                            match part {
                                Chunk::Text(text) => {
                                    if cancel.is_cancelled() {
                                        return Ok(StreamOutcome {
                                            status: "stopped".into(),
                                            usage: used,
                                            provider_ack,
                                        });
                                    }
                                    progress.tick(
                                        std::time::Instant::now(),
                                        crate::stream_progress::StreamTick::Progress,
                                    );
                                    on_text(&text)?;
                                }
                                Chunk::Usage { prompt, completion } => {
                                    used = Some((prompt, completion));
                                    progress.tick(
                                        std::time::Instant::now(),
                                        crate::stream_progress::StreamTick::Progress,
                                    );
                                }
                                Chunk::End(reason) => {
                                    return match reason.as_str() {
                                        "stop" => Ok(StreamOutcome {
                                            status: "complete".into(),
                                            usage: used,
                                            provider_ack,
                                        }),
                                        "length" => Ok(StreamOutcome {
                                            status: "truncated".into(),
                                            usage: used,
                                            provider_ack,
                                        }),
                                        "content_filter" => {
                                            Err("服务对本次内容进行了筛选，回复未完成。".into())
                                        }
                                        _ => Err("模型返回了首版暂不支持的响应类型。".into()),
                                    }
                                }
                                Chunk::Skip => {}
                            }
                        }
                    }
                    Some(Err(_)) => return Err("流式连接中断或数据无效，已保留收到的内容。".into()),
                    None => return Err("连接在回复完成前关闭，已保留收到的内容。".into()),
                }
            }
        }
    }
}
fn network_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "连接超时，请检查网络和代理。"
    } else if e.is_connect() {
        "无法连接模型服务，请检查地址、网络和系统代理。"
    } else {
        "网络请求失败，请检查服务配置。"
    }
    .into()
}
pub fn parse_chunk(data: &str) -> Result<Vec<Chunk>, String> {
    if data.trim() == "[DONE]" {
        return Ok(vec![Chunk::End("stop".into())]);
    }
    let v: Value = serde_json::from_str(data).map_err(|_| "服务返回了无法解析的流式数据。")?;
    if v.get("error").is_some() {
        return Err("服务在生成过程中返回错误，请检查服务状态与配置。".into());
    }
    let choices = v.get("choices").and_then(Value::as_array);
    let mut out = vec![];
    if let Some(usage) = v.get("usage") {
        let prompt = usage
            .get("prompt_tokens")
            .or_else(|| usage.get("input_tokens"))
            .and_then(Value::as_i64);
        let completion = usage
            .get("completion_tokens")
            .or_else(|| usage.get("output_tokens"))
            .and_then(Value::as_i64);
        if let (Some(prompt), Some(completion)) = (prompt, completion) {
            out.push(Chunk::Usage { prompt, completion });
        }
    }
    let Some(choices) = choices else {
        if out.is_empty() {
            return Err("服务没有返回 Chat Completions 数据。".into());
        }
        return Ok(out);
    };
    for c in choices {
        if c.get("index").and_then(Value::as_u64).unwrap_or(0) != 0 {
            continue;
        }
        if let Some(s) = c.pointer("/delta/content").and_then(Value::as_str) {
            if !s.is_empty() {
                out.push(Chunk::Text(s.into()));
            }
        }
        if let Some(reason) = c.get("finish_reason").and_then(Value::as_str) {
            out.push(Chunk::End(reason.into()));
        }
    }
    if out.is_empty() {
        out.push(Chunk::Skip);
    }
    Ok(out)
}
