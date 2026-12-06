use crate::{
    chat::AppState,
    commands::confirm_operation,
    db::Db,
    magpie::MagpieModel,
    memory::ExpectedVersions,
    model_capabilities::REALTIME_SESSION,
    speech::{RealtimeSession, SpeechRoute, MAX_REALTIME_BUFFER_BYTES},
};
use base64::Engine;
use serde::Serialize;
use std::{sync::Mutex, time::Duration};
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MAX_FRAME_BYTES: usize = 4800;
const MAX_RECORDING_BYTES: usize = 24000 * 2 * 30;

#[derive(Default)]
pub(crate) struct LiveRealtime(Mutex<Option<LiveInput>>);

struct LiveInput {
    id: String,
    cancel: CancellationToken,
    frames: mpsc::Sender<Vec<u8>>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RealtimeEvent {
    Ready,
    Audio { bytes: Vec<u8> },
    Transcript { delta: String, role: &'static str },
    Error { message: String },
    Closed,
}

fn declares_realtime(model: &MagpieModel) -> bool {
    model.supported_endpoint_types.iter().any(|kind| {
        crate::model_capabilities::endpoint_type_operation(kind) == Some(REALTIME_SESSION)
    })
}

pub(crate) fn enabled(state: &AppState) -> bool {
    state.operation_enabled(REALTIME_SESSION)
        && std::env::var("HINO_REALTIME_PROTOCOL").as_deref() == Ok("openai")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeRoute {
    model_ref: String,
    model_name: String,
}

#[tauri::command]
pub fn realtime_model_routes(state: State<'_, AppState>) -> Result<Vec<RealtimeRoute>, String> {
    if !enabled(&state) {
        return Ok(Vec::new());
    }
    Ok(state
        .magpie_status()?
        .models
        .into_iter()
        .filter(declares_realtime)
        .map(|model| RealtimeRoute {
            model_ref: model.id,
            model_name: model.name,
        })
        .collect())
}

struct Binding {
    conversation: String,
    bot: String,
    versions: ExpectedVersions,
    url: String,
    model: String,
    revision: i64,
}

impl Binding {
    fn check(&self, state: &AppState, db: &Db) -> Result<(), String> {
        let denied = || "实时会话的接收方或授权已变化。".to_string();
        let store = db.memory_store();
        let scope = store.scope(&self.bot).map_err(|_| denied())?;
        if !enabled(state)
            || db.conversation_bot(&self.conversation)? != self.bot
            || store.versions(&scope).map_err(|_| denied())? != self.versions
            || db.magpie_config()?.revision != self.revision
            || !db
                .magpie_model_metadata(&self.url, &self.model)?
                .is_some_and(|model| declares_realtime(&model))
        {
            return Err(denied());
        }
        Ok(())
    }
}

#[tauri::command]
pub async fn start_realtime(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    model_ref: String,
    events: Channel<RealtimeEvent>,
) -> Result<String, String> {
    if !enabled(&state) {
        return Err("此环境未启用兼容的实时路线。".into());
    }
    let status = state.magpie_status()?;
    let url = status.url.ok_or("请先刷新 Magpie 目录。")?;
    let model = status
        .models
        .into_iter()
        .find(|entry| entry.id == model_ref && declares_realtime(entry))
        .ok_or("目录没有开放该实时模型。")?;
    let binding = state.with_db(|db| {
        let bot = db.conversation_bot(&conversation_id)?;
        let store = db.memory_store();
        let scope = store.scope(&bot).map_err(|error| error.to_string())?;
        let versions = store.versions(&scope).map_err(|error| error.to_string())?;
        let binding = Binding {
            conversation: conversation_id,
            bot,
            versions,
            url,
            model: model_ref,
            revision: status.connection_revision,
        };
        binding.check(&state, db)?;
        Ok(binding)
    })?;
    let started = std::time::Instant::now();
    confirm_operation(&app, "确认实时麦克风会话", format!(
        "模型：{}\n接收方：{}\n\n允许将本次麦克风音频发送到该接收方。会话最多持续 5 分钟，供应商可能计费。",
        model.name, binding.url,
    )).await?;
    if started.elapsed() > Duration::from_secs(1800) {
        return Err("实时会话确认已过期。".into());
    }
    let route = state.with_db(|db| {
        binding.check(&state, db)?;
        Ok(SpeechRoute {
            base_url: binding.url.clone(),
            model: binding.model.clone(),
            key: db.magpie_config()?.agent_key(&binding.url)?,
        })
    })?;
    let id = crate::models::id();
    let cancel = state.media_shutdown.child_token();
    let (frames, receiver) = mpsc::channel(4);
    {
        let mut slot = state
            .realtime
            .0
            .lock()
            .map_err(|_| "实时会话状态不可用。")?;
        if slot.is_some() {
            return Err("已有实时会话，请先结束。".into());
        }
        *slot = Some(LiveInput {
            id: id.clone(),
            cancel: cancel.clone(),
            frames,
        });
    }
    let session_id = id.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let outcome = tokio::time::timeout(
            Duration::from_secs(300),
            relay(&state, &binding, &route, &cancel, receiver, &events),
        )
        .await;
        if !cancel.is_cancelled() {
            let message = match outcome {
                Ok(Ok(())) => None,
                Ok(Err(message)) => Some(message),
                Err(_) => Some("实时会话已达到时限。".into()),
            };
            if let Some(message) = message {
                let _ = events.send(RealtimeEvent::Error { message });
            }
        }
        if let Ok(mut slot) = state.realtime.0.lock() {
            if slot
                .as_ref()
                .is_some_and(|session| session.id == session_id)
            {
                *slot = None;
            }
        }
        let _ = events.send(RealtimeEvent::Closed);
    });
    Ok(id)
}

async fn relay(
    state: &AppState,
    binding: &Binding,
    route: &SpeechRoute,
    cancel: &CancellationToken,
    mut input: mpsc::Receiver<Vec<u8>>,
    events: &Channel<RealtimeEvent>,
) -> Result<(), String> {
    let mut gate = |poll: &mut dyn FnMut()| {
        state.with_db(|db| {
            binding.check(state, db)?;
            poll();
            Ok(())
        })
    };
    let mut session = RealtimeSession::connect_checked(route, cancel, false, &mut gate).await?;
    events
        .send(RealtimeEvent::Ready)
        .map_err(|_| "实时界面已关闭。")?;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let outcome = async {
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(()),
                _ = tick.tick() => state.with_db(|db| binding.check(state, db))?,
                event = session.next_event() => {
                    let Some(event) = event? else { return Ok(()); };
                    if let Some(event) = project(event)? {
                        state.with_db(|db| binding.check(state, db))?;
                        events.send(event).map_err(|_| "实时界面已关闭。")?;
                    }
                },
                frame = input.recv() => {
                    let Some(frame) = frame else { return Ok(()); };
                    session.send_frame_checked(&frame, &mut gate).await?;
                },
            }
        }
    }
    .await;
    session.stop().await;
    outcome
}

fn project(event: serde_json::Value) -> Result<Option<RealtimeEvent>, String> {
    let event_kind = event["type"].as_str().unwrap_or_default();
    if matches!(
        event_kind,
        "response.output_audio.delta" | "response.audio.delta"
    ) {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(event["delta"].as_str().unwrap_or_default())
            .map_err(|_| "实时输出的音频编码无效。")?;
        if bytes.len() > MAX_REALTIME_BUFFER_BYTES || bytes.len() % 2 != 0 {
            return Err("实时输出的音频帧超过上限或格式无效。".into());
        }
        return Ok(Some(RealtimeEvent::Audio { bytes }));
    }
    let (text, role) = match event_kind {
        "response.output_audio_transcript.delta"
        | "response.audio_transcript.delta"
        | "response.output_text.delta" => (&event["delta"], "assistant"),
        "conversation.item.input_audio_transcription.delta" => (&event["delta"], "user"),
        _ => return Ok(None),
    };
    Ok(text
        .as_str()
        .filter(|value| !value.is_empty())
        .map(|delta| RealtimeEvent::Transcript {
            delta: delta.chars().take(4096).collect(),
            role,
        }))
}

pub(crate) fn wav_pcm(wav: &[u8]) -> Result<&[u8], String> {
    const ERROR: &str = "请选择不超过 30 秒的 24 kHz 单声道 PCM16 WAV。";
    if wav.get(..4) != Some(b"RIFF") || wav.get(8..12) != Some(b"WAVE") {
        return Err(ERROR.into());
    }
    let mut format = None;
    let mut pcm = None;
    let mut offset = 12;
    while let Some(header) = wav.get(offset..offset + 8) {
        let size = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        offset += 8;
        let chunk = wav
            .get(offset..offset.checked_add(size).ok_or(ERROR)?)
            .ok_or(ERROR)?;
        match &header[..4] {
            b"fmt " if format.is_none() => format = Some(chunk),
            b"data" if pcm.is_none() => pcm = Some(chunk),
            b"fmt " | b"data" => return Err(ERROR.into()),
            _ => (),
        };
        offset += size + size % 2;
    }
    let format = format.ok_or(ERROR)?;
    let pcm = pcm.ok_or(ERROR)?;
    if format.get(..8) != Some(&[1, 0, 1, 0, 192, 93, 0, 0])
        || format.get(12..16) != Some(&[2, 0, 16, 0])
        || pcm.len() < MAX_FRAME_BYTES
        || pcm.len() > MAX_RECORDING_BYTES
        || pcm.len() % 2 != 0
    {
        return Err(ERROR.into());
    }
    Ok(pcm)
}

fn wav_bytes(pcm: &[u8]) -> Vec<u8> {
    let length = pcm.len() as u32;
    let mut wav = Vec::with_capacity(pcm.len() + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(length + 36).to_le_bytes());
    wav.extend_from_slice(
        b"WAVEfmt \x10\0\0\0\x01\0\x01\0\xc0\x5d\0\0\x80\xbb\0\0\x02\0\x10\0data",
    );
    wav.extend_from_slice(&length.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

pub(crate) async fn run_recording(
    route: &SpeechRoute,
    pcm: &[u8],
    cancel: &CancellationToken,
    gate: &mut crate::speech::RealtimeGate<'_>,
) -> Result<Vec<crate::models::NativeOutputPart>, String> {
    use crate::models::NativeOutputPart;
    let mut session = RealtimeSession::connect_checked(route, cancel, true, gate).await?;
    let result = tokio::time::timeout(Duration::from_secs(45), async {
        for frame in pcm.chunks(MAX_FRAME_BYTES) {
            session.send_frame_checked(frame, gate).await?;
        }
        session.finish_input_checked(gate).await?;
        let mut response_pcm = Vec::new();
        let mut text = String::new();
        loop {
            let event = session
                .next_event()
                .await?
                .ok_or("实时连接关闭前没有返回终态。")?;
            gate(&mut || {})?;
            if event["type"] == "response.done" {
                if event["response"]["status"] != "completed" {
                    return Err("实时操作没有完整结束。".into());
                }
                break;
            }
            match project(event)? {
                Some(RealtimeEvent::Audio { bytes }) => {
                    if bytes.len() > MAX_RECORDING_BYTES.saturating_sub(response_pcm.len()) {
                        return Err("实时响应的音频超过 30 秒。".into());
                    }
                    response_pcm.extend_from_slice(&bytes);
                }
                Some(RealtimeEvent::Transcript {
                    delta,
                    role: "assistant",
                }) => {
                    if delta.len() > 48_000usize.saturating_sub(text.len()) {
                        return Err("实时响应的文本超过上限。".into());
                    }
                    text.push_str(&delta);
                }
                _ => (),
            }
        }
        let mut parts = Vec::new();
        if !text.trim().is_empty() {
            parts.push(NativeOutputPart::Text(text));
        }
        if !response_pcm.is_empty() {
            parts.push(NativeOutputPart::Audio {
                media_type: "audio/wav".into(),
                bytes: wav_bytes(&response_pcm),
            });
        }
        if parts.is_empty() {
            return Err("实时服务未返回可用内容。".into());
        }
        Ok(parts)
    })
    .await
    .map_err(|_| "等待实时响应超时。".to_string());
    session.stop().await;
    result?
}

#[cfg(test)]
mod tests {
    use super::{wav_bytes, wav_pcm, MAX_FRAME_BYTES};

    #[test]
    fn realtime_recording_extracts_exact_pcm_and_checks_format() {
        let pcm = vec![42; MAX_FRAME_BYTES];
        let mut wav = wav_bytes(&pcm);
        assert_eq!(wav_pcm(&wav).unwrap(), pcm);
        wav[22] = 2;
        assert!(wav_pcm(&wav).is_err());
        assert!(wav_pcm(&wav[..40]).is_err());
    }
}

#[tauri::command]
pub fn send_realtime(
    state: State<'_, AppState>,
    session_id: String,
    frame: Vec<u8>,
) -> Result<(), String> {
    if frame.is_empty() || frame.len() % 2 != 0 || frame.len() > MAX_FRAME_BYTES {
        return Err("实时音频帧大小或格式无效。".into());
    }
    let slot = state
        .realtime
        .0
        .lock()
        .map_err(|_| "实时会话状态不可用。")?;
    let session = slot
        .as_ref()
        .filter(|session| session.id == session_id && !session.cancel.is_cancelled())
        .ok_or("实时会话已经结束。")?;
    session.frames.try_send(frame).map_err(|_| {
        session.cancel.cancel();
        "实时音频发送缓冲已满，会话已停止。".into()
    })
}

#[tauri::command]
pub fn stop_realtime(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    let slot = state
        .realtime
        .0
        .lock()
        .map_err(|_| "实时会话状态不可用。")?;
    if let Some(session) = slot.as_ref().filter(|session| session.id == session_id) {
        session.cancel.cancel();
    }
    Ok(())
}
