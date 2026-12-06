//! OpenAI-compatible speech adapters for host-authorized inputs.
use crate::{
    api::{self, BodyReadError, SendGate},
    magpie::USER_AGENT,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;
use std::{future::Future, task::Poll};
use tokio_util::sync::CancellationToken;

const MAX_TRANSCRIPTION_INPUT_BYTES: usize = 25 * 1024 * 1024;
const MAX_TRANSCRIPTION_RESULT_BYTES: usize = 4 * 1024 * 1024;
const MAX_SYNTHESIZED_AUDIO_BYTES: usize = 64 * 1024 * 1024;

pub const MAX_REALTIME_BUFFER_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionSegment {
    pub text: String,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcription {
    pub language: String,
    pub segments: Vec<TranscriptionSegment>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechBytes {
    pub media_type: String,
    pub bytes: Vec<u8>,
    pub duration_ms: Option<u64>,
}

const MAX_REALTIME_AUDIO_FRAME_BYTES: usize = 256 * 1024;
type RealtimeSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
pub(crate) type RealtimeGate<'a> = dyn FnMut(&mut dyn FnMut()) -> Result<(), String> + Send + 'a;

async fn poll_realtime<F: Future>(
    future: F,
    gate: &mut RealtimeGate<'_>,
) -> Result<F::Output, String> {
    tokio::pin!(future);
    std::future::poll_fn(|cx| {
        let mut result = Poll::Pending;
        match gate(&mut || result = future.as_mut().poll(cx)) {
            Ok(()) => result.map(Ok),
            Err(error) => Poll::Ready(Err(error)),
        }
    })
    .await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RealtimeState {
    Open,
    Closed,
}

pub struct RealtimeSession {
    socket: Option<RealtimeSocket>,
    cancel: CancellationToken,
}

impl RealtimeSession {
    /// Call only after the host authorizes the recipient and media source.
    pub async fn connect(
        route: &SpeechRoute,
        mic_authorized: bool,
        attachment_authorized: bool,
        cancel: &CancellationToken,
    ) -> Result<Self, String> {
        if !mic_authorized || !attachment_authorized {
            return Err("未授权的麦克风或附件不会建立实时会话。".into());
        }
        Self::connect_checked(route, cancel, false, &mut |poll| {
            poll();
            Ok(())
        })
        .await
    }

    pub(crate) async fn connect_checked(
        route: &SpeechRoute,
        cancel: &CancellationToken,
        manual_turn: bool,
        gate: &mut RealtimeGate<'_>,
    ) -> Result<Self, String> {
        use tokio_tungstenite::tungstenite::{
            client::IntoClientRequest,
            http::{header::AUTHORIZATION, HeaderValue},
            protocol::WebSocketConfig,
        };
        let mut url = url::Url::parse(&route.url("realtime")?).map_err(|_| "实时服务地址无效。")?;
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme).map_err(|_| "实时服务地址无效。")?;
        url.query_pairs_mut().append_pair("model", &route.model);
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| "实时服务地址无效。")?;
        let mut authorization = HeaderValue::from_str(&format!("Bearer {}", route.key))
            .map_err(|_| "实时接口密钥无效。")?;
        authorization.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, authorization);
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_REALTIME_BUFFER_BYTES))
            .max_frame_size(Some(MAX_REALTIME_BUFFER_BYTES))
            .max_write_buffer_size(MAX_REALTIME_BUFFER_BYTES);
        let (socket, _) = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("实时会话已取消。".into()),
            result = tokio::time::timeout(
                Duration::from_secs(15),
                poll_realtime(tokio_tungstenite::connect_async_with_config(request, Some(config), true), gate),
            ) => result.map_err(|_| "连接实时服务超时。")?
                ?
                .map_err(|_| "无法建立实时服务连接。")?,
        };
        let mut session = Self {
            socket: Some(socket),
            cancel: cancel.clone(),
        };
        session
            .send_event_checked(json!({
                "type": "session.update",
                "session": {
                    "type": "realtime",
                    "audio": {
                        "input": {
                            "format": {"type": "audio/pcm", "rate": 24000},
                            "turn_detection": if manual_turn { Value::Null } else { json!({"type": "server_vad"}) }
                        },
                        "output": {"format": {"type": "audio/pcm", "rate": 24000}}
                    }
                }
            }), gate)
            .await?;
        Ok(session)
    }

    pub fn state(&self) -> RealtimeState {
        if self.socket.is_some() && !self.cancel.is_cancelled() {
            RealtimeState::Open
        } else {
            RealtimeState::Closed
        }
    }

    /// The host supplies little-endian mono PCM16 at 24 kHz. The awaited write
    /// provides backpressure and there is no unbounded audio queue.
    pub async fn send_frame(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.send_frame_checked(bytes, &mut |poll| {
            poll();
            Ok(())
        })
        .await
    }

    pub(crate) async fn send_frame_checked(
        &mut self,
        bytes: &[u8],
        gate: &mut RealtimeGate<'_>,
    ) -> Result<(), String> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        if bytes.is_empty() || bytes.len() % 2 != 0 || bytes.len() > MAX_REALTIME_AUDIO_FRAME_BYTES
        {
            return Err("实时音频帧为空、不是完整的 PCM16 帧或超过缓冲上限。".into());
        }
        self.send_event_checked(
            json!({
                "type": "input_audio_buffer.append",
                "audio": STANDARD.encode(bytes)
            }),
            gate,
        )
        .await
    }

    pub(crate) async fn finish_input_checked(
        &mut self,
        gate: &mut RealtimeGate<'_>,
    ) -> Result<(), String> {
        self.send_event_checked(json!({"type": "input_audio_buffer.commit"}), gate)
            .await?;
        self.send_event_checked(json!({"type": "response.create"}), gate)
            .await
    }

    async fn send_event_checked(
        &mut self,
        event: Value,
        gate: &mut RealtimeGate<'_>,
    ) -> Result<(), String> {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;

        let socket = self.socket.as_mut().ok_or("实时会话已关闭。")?;
        let result = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err("实时会话已取消。".into()),
            result = tokio::time::timeout(
                Duration::from_secs(15),
                poll_realtime(socket.send(Message::Text(event.to_string().into())), gate),
            ) => match result {
                Ok(Ok(Ok(()))) => Ok(()),
                Ok(Ok(Err(_))) => Err("发送实时音频失败。".into()),
                Ok(Err(error)) => Err(error),
                Err(_) => Err("实时服务接收数据超时。".into()),
            },
        };
        if result.is_err() {
            self.socket.take();
        }
        result
    }

    pub async fn next_event(&mut self) -> Result<Option<Value>, String> {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;

        loop {
            let Some(socket) = self.socket.as_mut() else {
                return Ok(None);
            };
            let message = tokio::select! {
                biased;
                _ = self.cancel.cancelled() => {
                    self.socket.take();
                    return Err("实时会话已取消。".into());
                }
                frame = socket.next() => frame,
            };
            match message {
                Some(Ok(Message::Text(text))) => {
                    let event: Value = serde_json::from_str(text.as_str())
                        .map_err(|_| "实时服务返回了无效的会话事件。")?;
                    match event.get("type").and_then(Value::as_str) {
                        Some("error") => return Err("实时服务拒绝了当前会话操作。".into()),
                        Some(_) => return Ok(Some(event)),
                        None => return Err("实时服务返回了缺少类型的会话事件。".into()),
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                None | Some(Ok(Message::Close(_))) => {
                    self.socket.take();
                    return Ok(None);
                }
                _ => {
                    self.socket.take();
                    return Err("实时连接中断或收到无效的会话帧。".into());
                }
            }
        }
    }

    pub async fn stop(&mut self) {
        if let Some(mut socket) = self.socket.take() {
            let _ = tokio::time::timeout(Duration::from_millis(250), socket.close(None)).await;
        }
    }
}
/// The selected route and recipient resolved by the host.
#[derive(Clone, Debug)]
pub struct SpeechRoute {
    pub base_url: String,
    pub key: String,
    pub model: String,
}

impl SpeechRoute {
    fn url(&self, operation: &str) -> Result<String, String> {
        if self.model.trim().is_empty() || self.model.len() > 512 {
            return Err("语音操作缺少有效的模型。".into());
        }
        let base = api::normalize_base(&self.base_url)?;
        if base.ends_with("/v1") {
            Ok(format!("{base}/{operation}"))
        } else {
            Ok(format!("{base}/v1/{operation}"))
        }
    }

    fn client(&self) -> Result<reqwest::Client, String> {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|_| "无法初始化语音连接。".to_string())
    }
}

#[derive(Clone, Copy)]
pub struct SpeechAudio<'a> {
    pub mime: &'a str,
    pub bytes: &'a [u8],
}

impl SpeechAudio<'_> {
    fn upload_filename(&self) -> Result<&'static str, String> {
        if self.bytes.is_empty() || self.bytes.len() > MAX_TRANSCRIPTION_INPUT_BYTES {
            return Err("转写音频为空或超过 25 MiB。".into());
        }
        match self.mime {
            "audio/wav" | "audio/x-wav" | "audio/wave" => Ok("audio.wav"),
            "audio/mpeg" | "audio/mp3" => Ok("audio.mp3"),
            "audio/mp4" | "audio/x-m4a" | "audio/m4a" => Ok("audio.m4a"),
            "audio/webm" => Ok("audio.webm"),
            "audio/ogg" => Ok("audio.ogg"),
            "audio/flac" | "audio/x-flac" => Ok("audio.flac"),
            "video/mp4" => Ok("audio.mp4"),
            "video/webm" => Ok("audio.webm"),
            _ => Err("转写输入的音频格式不受支持。".into()),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum TranscriptFormat {
    Json,
    VerboseJson,
}

pub async fn transcribe(
    route: &SpeechRoute,
    audio: Option<SpeechAudio<'_>>,
    language: &str,
    cancel: &CancellationToken,
) -> Result<Transcription, String> {
    transcribe_checked(route, audio, language, cancel, &mut |poll| Ok(poll())).await
}

pub async fn transcribe_checked(
    route: &SpeechRoute,
    audio: Option<SpeechAudio<'_>>,
    language: &str,
    cancel: &CancellationToken,
    gate: &mut SendGate<'_>,
) -> Result<Transcription, String> {
    transcribe_with_format_checked(route, audio, language, TranscriptFormat::Json, cancel, gate)
        .await
}

pub async fn transcribe_with_format_checked(
    route: &SpeechRoute,
    audio: Option<SpeechAudio<'_>>,
    language: &str,
    format: TranscriptFormat,
    cancel: &CancellationToken,
    gate: &mut SendGate<'_>,
) -> Result<Transcription, String> {
    let audio = audio.ok_or("未提供已授权的音频附件。")?;
    if cancel.is_cancelled() {
        return Err("转写已取消。".into());
    }
    let language = language.trim();
    if !language.is_empty()
        && (language.len() != 2 || !language.bytes().all(|ch| ch.is_ascii_alphabetic()))
    {
        return Err("转写语言应为两字母语言代码。".into());
    }
    let filename = audio.upload_filename()?;
    let file = reqwest::multipart::Part::bytes(audio.bytes.to_vec())
        .file_name(filename)
        .mime_str(audio.mime)
        .map_err(|_| "转写音频的 MIME 类型无效。")?;
    let mut payload = reqwest::multipart::Form::new()
        .percent_encode_noop()
        .text("model", route.model.clone())
        .part("file", file);
    payload = match format {
        TranscriptFormat::Json => payload.text("response_format", "json"),
        TranscriptFormat::VerboseJson => payload
            .text("response_format", "verbose_json")
            .text("timestamp_granularities[]", "segment"),
    };
    if !language.is_empty() {
        payload = payload.text("language", language.to_owned());
    }
    let request = route
        .client()?
        .post(route.url("audio/transcriptions")?)
        .bearer_auth(&route.key)
        .header(reqwest::header::ACCEPT, "application/json")
        .multipart(payload);
    let response = api::checked_send(request, cancel, gate)
        .await
        .map_err(|error| {
            if cancel.is_cancelled() {
                "转写已取消。".into()
            } else {
                error
            }
        })?;
    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            401 | 403 => "转写接口鉴权失败。",
            404 => "转写接口或模型不存在。",
            400 | 422 => "转写请求被拒绝，请检查模型、音频格式与语言。",
            _ => "转写请求失败。",
        }
        .into());
    }
    let bytes = api::bounded_body(response, MAX_TRANSCRIPTION_RESULT_BYTES, cancel)
        .await
        .map_err(|error| match error {
            BodyReadError::Cancelled => "转写已取消。",
            BodyReadError::TooLarge => "转写结果超过本机存储上限。",
            BodyReadError::Transport => "读取转写结果失败。",
        })?;
    let body: Value = serde_json::from_slice(&bytes).map_err(|_| "转写服务返回了无效数据。")?;
    decode_transcription(&body, language)
}

fn read_timestamp(segment: &Value, key: &str) -> Result<Option<u64>, String> {
    let Some(value) = segment.get(key) else {
        return Ok(None);
    };
    let millis = value
        .as_f64()
        .map(|seconds| seconds * 1000.0)
        .filter(|millis| *millis >= 0.0 && *millis < u64::MAX as f64)
        .ok_or("转写服务返回了无效的时间戳。")?;
    Ok(Some(millis.round() as u64))
}

fn decode_transcription(body: &Value, language: &str) -> Result<Transcription, String> {
    let mut segments = Vec::new();
    if let Some(values) = body.get("segments") {
        for segment in values.as_array().ok_or("转写服务返回了无效的分段。")? {
            let text = segment
                .get("text")
                .and_then(Value::as_str)
                .ok_or("转写分段缺少文本。")?;
            let start_ms = read_timestamp(segment, "start")?;
            let end_ms = read_timestamp(segment, "end")?;
            if start_ms.zip(end_ms).is_some_and(|(start, end)| end < start) {
                return Err("转写分段的首尾时间无效。".into());
            }
            segments.push(TranscriptionSegment {
                text: text.to_owned(),
                start_ms,
                end_ms,
            });
        }
    }
    if segments.is_empty() {
        let text = body
            .get("text")
            .and_then(Value::as_str)
            .ok_or("转写服务没有返回文本。")?;
        if !text.is_empty() {
            segments.push(TranscriptionSegment {
                text: text.to_owned(),
                start_ms: None,
                end_ms: None,
            });
        }
    }
    let language = body
        .get("language")
        .and_then(Value::as_str)
        .or_else(|| body.pointer("/languages/0/code").and_then(Value::as_str))
        .unwrap_or(language)
        .to_owned();
    Ok(Transcription { language, segments })
}

/// Returns a bounded binary audio response for the host media store.
pub async fn synthesize(
    route: &SpeechRoute,
    text: &str,
    voice: Option<&str>,
    cancel: &CancellationToken,
) -> Result<SpeechBytes, String> {
    synthesize_checked(route, text, voice, cancel, &mut |poll| Ok(poll())).await
}

pub async fn synthesize_checked(
    route: &SpeechRoute,
    text: &str,
    voice: Option<&str>,
    cancel: &CancellationToken,
    gate: &mut SendGate<'_>,
) -> Result<SpeechBytes, String> {
    synthesize_request(route, text, voice, false, cancel, gate).await
}

pub async fn synthesize_event_stream_checked(
    route: &SpeechRoute,
    text: &str,
    voice: Option<&str>,
    cancel: &CancellationToken,
    gate: &mut SendGate<'_>,
) -> Result<SpeechBytes, String> {
    synthesize_request(route, text, voice, true, cancel, gate).await
}

async fn synthesize_request(
    route: &SpeechRoute,
    text: &str,
    voice: Option<&str>,
    sse: bool,
    cancel: &CancellationToken,
    gate: &mut SendGate<'_>,
) -> Result<SpeechBytes, String> {
    if text.trim().is_empty() || text.chars().count() > 4000 {
        return Err("合成文本需为 1–4000 字符。".into());
    }
    if cancel.is_cancelled() {
        return Err("合成已取消。".into());
    }
    let voice = voice.unwrap_or("alloy");
    if voice.trim().is_empty() || voice.len() > 128 {
        return Err("合成音色无效。".into());
    }
    let mut payload = json!({"model": route.model, "input": text, "voice": voice});
    if sse {
        payload["stream_format"] = json!("sse");
        payload["response_format"] = json!("mp3");
    }
    let request = route
        .client()?
        .post(route.url("audio/speech")?)
        .bearer_auth(&route.key)
        .header(
            reqwest::header::ACCEPT,
            if sse { "text/event-stream" } else { "audio/*" },
        )
        .json(&payload);
    let response = api::checked_send(request, cancel, gate)
        .await
        .map_err(|error| {
            if cancel.is_cancelled() {
                "合成已取消。".into()
            } else {
                error
            }
        })?;
    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            401 | 403 => "合成接口鉴权失败。",
            404 => "合成接口、模型或音色不存在。",
            400 | 422 => "合成请求被拒绝，请检查文本或音色限制。",
            _ => "合成请求失败。",
        }
        .into());
    }
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.split(';').next())
        .map(str::trim)
        .unwrap_or_default();
    if sse {
        if mime != "text/event-stream" {
            return Err("合成服务没有返回已配置的 SSE 音频流。".into());
        }
        return read_synthesized_events(response, cancel).await;
    }
    if !mime.starts_with("audio/") || mime.len() > 128 {
        return Err("合成服务没有返回二进制音频。".into());
    }
    let media_type = mime.to_owned();
    let bytes = api::bounded_body(response, MAX_SYNTHESIZED_AUDIO_BYTES, cancel)
        .await
        .map_err(|error| match error {
            BodyReadError::Cancelled => "合成已取消。",
            BodyReadError::TooLarge => "合成音频超过本机存储上限。",
            BodyReadError::Transport => "读取合成音频失败。",
        })?;
    if bytes.is_empty() {
        return Err("合成服务返回了空音频。".into());
    }
    Ok(SpeechBytes {
        media_type,
        bytes,
        duration_ms: None,
    })
}

async fn read_synthesized_events(
    response: reqwest::Response,
    cancel: &CancellationToken,
) -> Result<SpeechBytes, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use eventsource_stream::Eventsource;
    use futures_util::StreamExt;
    let events = response
        .bytes_stream()
        .scan(0usize, |total, item| {
            let item = item.map_err(|_| "读取合成音频失败。").and_then(|bytes| {
                *total = total.saturating_add(bytes.len());
                if *total > MAX_SYNTHESIZED_AUDIO_BYTES * 2 {
                    Err("合成音频流超过上限。")
                } else {
                    Ok(bytes)
                }
            });
            std::future::ready(Some(item))
        })
        .eventsource();
    tokio::pin!(events);
    let mut audio = Vec::new();
    while let Some(event) = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err("合成已取消。".into()),
        event = events.next() => event,
    } {
        let data = event.map_err(|_| "合成音频流无效或超过上限。")?;
        let value: Value =
            serde_json::from_str(&data.data).map_err(|_| "合成音频事件格式无效。")?;
        match value["type"].as_str() {
            Some("speech.audio.delta") => {
                let chunk = STANDARD
                    .decode(value["audio"].as_str().ok_or("合成事件缺少音频。")?)
                    .map_err(|_| "合成音频编码无效。")?;
                if chunk.len() > MAX_SYNTHESIZED_AUDIO_BYTES.saturating_sub(audio.len()) {
                    return Err("合成音频超过本机存储上限。".into());
                }
                audio.extend_from_slice(&chunk);
            }
            Some("speech.audio.done") if !audio.is_empty() => {
                return Ok(SpeechBytes {
                    media_type: "audio/mpeg".into(),
                    bytes: audio,
                    duration_ms: None,
                })
            }
            Some("error" | "speech.audio.done") => return Err("合成音频流未返回有效音频。".into()),
            _ => (),
        }
    }
    Err("合成音频流在终态前关闭。".into())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesis_rejects_empty_and_oversized_text() {
        let route = SpeechRoute {
            base_url: "http://127.0.0.1:1".into(),
            key: String::new(),
            model: "fixture-tts".into(),
        };
        let cancel = tokio_util::sync::CancellationToken::new();
        let result = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(async { synthesize(&route, "   ", None, &cancel).await });
        assert!(result.is_err());
        let long = "x".repeat(4001);
        let result = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(async { synthesize(&route, &long, None, &cancel).await });
        assert!(result.is_err());
    }
}
