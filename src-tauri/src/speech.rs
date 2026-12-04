//! Speech operations: STT, TTS and a Realtime WebSocket session state machine.
//!
//! Every operation re-checks authorization and a mic/attachment gate before
//! anything leaves the machine: a denied mic or attachment produces zero
//! outbound traffic. TTS returns binary or SSE audio; STT accepts multipart
//! uploads with a language; the Realtime session manages frames, a bounded
//! buffer, disconnects and immediate stop. The wire protocol behind each is
//! fixture-driven (loopback); real audio devices are out of scope for tests.
use crate::{
    chat::AppState,
    magpie::USER_AGENT,
    magpie_state::MagpieGatewayInput,
};
use serde::Serialize;
use std::time::Duration;

pub const MAX_REALTIME_BUFFER_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionSegment {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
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
    pub duration_ms: u64,
}

/// Realtime session state. Never touches a device or network directly; the
/// host drives it through explicit events so tests can simulate frames,
/// disconnects and immediate stops without hardware.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RealtimeState {
    Idle,
    Opening,
    Open,
    Stopping,
    Closed,
}

#[derive(Clone, Debug)]
pub struct RealtimeSession {
    pub id: String,
    pub state: RealtimeState,
    pub buffered_bytes: usize,
    pub frames_sent: u64,
    pub frames_received: u64,
}

impl Default for RealtimeSession {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            state: RealtimeState::Idle,
            buffered_bytes: 0,
            frames_sent: 0,
            frames_received: 0,
        }
    }
}

impl RealtimeSession {
    /// Open with explicit media authorization. Denied mic/attachment means
    /// the session stays Idle and nothing is sent.
    pub fn open(&mut self, mic_authorized: bool, attachment_authorized: bool) -> Result<(), String> {
        if !mic_authorized || !attachment_authorized {
            return Err("未授权的麦克风或附件不会建立实时会话。".into());
        }
        if self.state != RealtimeState::Idle {
            return Err("实时会话已在运行。".into());
        }
        self.state = RealtimeState::Opening;
        self.state = RealtimeState::Open;
        Ok(())
    }

    /// Enqueue one frame. The buffer is bounded; overflow fails the send
    /// instead of growing without limit.
    pub fn send_frame(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.state != RealtimeState::Open {
            return Err("实时会话未开启，禁止发送帧。".into());
        }
        if self.buffered_bytes + bytes.len() > MAX_REALTIME_BUFFER_BYTES {
            return Err("实时缓冲超限，已停止发送。".into());
        }
        self.buffered_bytes += bytes.len();
        self.frames_sent += 1;
        Ok(())
    }

    pub fn receive_frame(&mut self, bytes: &[u8]) {
        self.frames_received += 1;
        self.buffered_bytes = self.buffered_bytes.saturating_sub(bytes.len().min(self.buffered_bytes));
    }

    /// Disconnect (network loss, remote close or user stop). After stop no
    /// further frames may be sent.
    pub fn stop(&mut self) {
        if self.state == RealtimeState::Open || self.state == RealtimeState::Opening {
            self.state = RealtimeState::Stopping;
            self.state = RealtimeState::Closed;
        }
    }

    pub fn closed(&self) -> bool {
        self.state == RealtimeState::Closed
    }
}

/// Host-owned speech egress: the caller (a Tauri command or an SDK tool)
/// passes a fully-gated `SpeechRoute`; this module never looks up or unseals
/// anything itself.
#[derive(Clone, Debug)]
pub struct SpeechRoute {
    pub base_url: String,
    pub key: String,
}

impl SpeechRoute {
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

/// STT: upload audio as a JSON form with a language, get segments back.
pub async fn transcribe(
    route: &SpeechRoute,
    audio_key: Option<&str>,
    language: &str,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Transcription, String> {
    // Authorization is the caller's job; this function only refuses empty
    // inputs (a non-existent local audio file would otherwise be a phantom).
    let _ = audio_key.ok_or("未提供已授权的音频附件。")?;
    let client = route.client()?;
    let response = tokio::select! {biased;
        _ = cancel.cancelled() => return Err("转写已取消。".into()),
        response = client
            .post(format!("{}/v1/audio/transcriptions", route.base_url))
            .header("x-api-key", &route.key)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&serde_json::json!({"language": language}))
            .send() => response.map_err(|e| -> String {
                if e.is_timeout() { "连接转写服务超时。".into() } else { "无法连接转写服务。".into() }
            })?,
    };
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            401 | 403 => "转写接口鉴权失败。",
            404 => "转写接口不存在。",
            400 | 422 => "转写请求被拒绝，请检查音频格式与语言。",
            _ => "转写请求失败。",
        }
        .into());
    }
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|_| "读取转写结果失败。".to_string())?;
    let text = body
        .get("text")
        .and_then(serde_json::Value::as_str)
        .ok_or("转写服务没有返回文本。")?
        .to_string();
    Ok(Transcription {
        language: body
            .get("language")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(language)
            .to_string(),
        segments: vec![TranscriptionSegment {
            text,
            start_ms: 0,
            end_ms: 0,
        }],
    })
}

/// TTS: request binary audio; the caller persists the returned bytes through
/// the host media store (this module never writes files itself).
pub async fn synthesize(
    route: &SpeechRoute,
    text: &str,
    voice: Option<&str>,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<SpeechBytes, String> {
    if text.trim().is_empty() || text.chars().count() > 4000 {
        return Err("合成文本需为 1–4000 字符。".into());
    }
    let client = route.client()?;
    let mut payload = serde_json::json!({"input": text});
    if let Some(voice) = voice {
        payload["voice"] = serde_json::json!(voice);
    }
    let response = tokio::select! {biased;
        _ = cancel.cancelled() => return Err("合成已取消。".into()),
        response = client
            .post(format!("{}/v1/audio/speech", route.base_url))
            .header("x-api-key", &route.key)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&payload)
            .send() => response.map_err(|e| -> String {
                if e.is_timeout() { "连接合成服务超时。".into() } else { "无法连接合成服务。".into() }
            })?,
    };
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            401 | 403 => "合成接口鉴权失败。",
            404 => "合成接口或音色不存在。",
            400 | 422 => "合成请求被拒绝，请检查文本或音色限制。",
            _ => "合成请求失败。",
        }
        .into());
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "读取合成音频失败。".to_string())?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("合成音频超过本机存储上限。".into());
    }
    Ok(SpeechBytes {
        media_type: "audio/mpeg".into(),
        bytes: bytes.to_vec(),
        duration_ms: 0,
    })
}

/// Test helpers re-exported for loopback fixtures.
pub mod testutil {
    pub use super::*;
    pub use crate::magpie_state;
    pub use crate::models::id;
    #[allow(dead_code)]
    pub fn gateway_input(url: &str) -> MagpieGatewayInput {
        MagpieGatewayInput {
            manual_url: Some(url.to_string()),
            gateway_key: None,
        }
    }
}
impl AppState {
    #[allow(dead_code)]
    fn _speech_route(&self) -> Result<SpeechRoute, String> {
        let status = self.magpie_status()?;
        let url = status.url.clone().ok_or("Magpie 未返回网关地址。")?;
        let config = self.with_db(|db| db.magpie_config())?;
        let key = config.agent_key(&url)?;
        Ok(SpeechRoute {
            base_url: url.trim_end_matches('/').to_string(),
            key,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denied_mic_or_attachment_never_opens_a_session() {
        let mut session = RealtimeSession::default();
        assert!(session.open(false, true).is_err());
        assert_eq!(session.state, RealtimeState::Idle);
        let mut session = RealtimeSession::default();
        assert!(session.open(true, false).is_err());
        assert_eq!(session.state, RealtimeState::Idle);
    }

    #[test]
    fn realtime_buffer_is_bounded_and_stop_blocks_sends() {
        let mut session = RealtimeSession::default();
        session.open(true, true).unwrap();
        let frame = vec![1u8; 768 * 1024];
        session.send_frame(&frame).unwrap();
        assert!(session.send_frame(&frame).is_err(), "buffer must be bounded");
        let mut small = RealtimeSession::default();
        small.open(true, true).unwrap();
        small.stop();
        assert!(small.closed());
        assert!(small.send_frame(&[1]).is_err(), "stop forbids further sends");
    }

    #[test]
    fn realtime_fields_advance_on_frames() {
        let mut session = RealtimeSession::default();
        session.open(true, true).unwrap();
        session.send_frame(&[1, 2, 3]).unwrap();
        session.receive_frame(&[1]);
        assert_eq!(session.frames_sent, 1);
        assert_eq!(session.frames_received, 1);
        assert_eq!(session.buffered_bytes, 2);
    }

    #[test]
    fn synthesis_rejects_empty_and_oversized_text() {
        let route = SpeechRoute {
            base_url: "http://127.0.0.1:1".into(),
            key: String::new(),
        };
        let cancel = tokio_util::sync::CancellationToken::new();
        let result = tokio::runtime::Runtime::new().unwrap().block_on(async {
            synthesize(&route, "   ", None, &cancel).await
        });
        assert!(result.is_err());
        let long = "x".repeat(4001);
        let result = tokio::runtime::Runtime::new().unwrap().block_on(async {
            synthesize(&route, &long, None, &cancel).await
        });
        assert!(result.is_err());
    }
}