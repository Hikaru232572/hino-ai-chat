//! Speech operations loopback acceptance.
//!
//! A fake gateway records every request it receives. These tests prove the
//! STT/TTS wire shapes, the bounded Realtime session state machine, and that
//! authorization failures produce zero outbound traffic.
use axum::{
    extract::State,
    http::StatusCode,
    routing::post,
    Json, Router,
};
use hino_chat_core::speech::{
    synthesize, transcribe, RealtimeSession, RealtimeState, SpeechRoute,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Gateway {
    transcription_requests: AtomicUsize,
    speech_requests: AtomicUsize,
    bodies: Mutex<Vec<Value>>,
}

async fn serve() -> (String, Arc<Gateway>) {
    let gateway: Arc<Gateway> = Arc::new(Gateway::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route(
            "/v1/audio/transcriptions",
            post(
                |State(gateway): State<Arc<Gateway>>, body: String| async move {
                    gateway.transcription_requests.fetch_add(1, Ordering::SeqCst);
                    let parsed: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                    gateway.bodies.lock().unwrap().push(parsed.clone());
                    Json(json!({
                        "language": parsed["language"].as_str().unwrap_or("zh"),
                        "text": "这是合成的转写文本。"
                    }))
                },
            ),
        )
        .route(
            "/v1/audio/speech",
            post(|State(gateway): State<Arc<Gateway>>, body: String| async move {
                gateway.speech_requests.fetch_add(1, Ordering::SeqCst);
                gateway.bodies.lock().unwrap().push(serde_json::from_str(&body).unwrap_or(json!({})));
                (
                    StatusCode::OK,
                    [("content-type", "audio/mpeg")],
                    vec![0xFF, 0xF3, 0x90, 0x01, 0x02],
                )
            }),
        )
        .with_state(gateway.clone());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{address}"), gateway)
}

#[tokio::test]
async fn transcription_posts_language_and_returns_segments() {
    let (base, gateway) = serve().await;
    let route = SpeechRoute {
        base_url: base.clone(),
        key: "speech-key".into(),
    };
    let cancel = CancellationToken::new();
    let result = transcribe(&route, Some("audio-key"), "zh", &cancel).await.unwrap();
    assert_eq!(result.language, "zh");
    assert_eq!(result.segments[0].text, "这是合成的转写文本。");
    assert_eq!(gateway.transcription_requests.load(Ordering::SeqCst), 1);
    let sent = gateway.bodies.lock().unwrap()[0].clone();
    assert_eq!(sent["language"], "zh");
}

#[tokio::test]
async fn absence_of_an_authorized_audio_key_produces_zero_requests() {
    let (base, gateway) = serve().await;
    let route = SpeechRoute {
        base_url: base.clone(),
        key: "speech-key".into(),
    };
    let cancel = CancellationToken::new();
    let error = transcribe(&route, None, "zh", &cancel).await.unwrap_err();
    assert!(error.contains("已授权"), "{error}");
    assert_eq!(gateway.transcription_requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn synthesis_posts_text_and_voice_and_returns_local_output() {
    let (base, gateway) = serve().await;
    let route = SpeechRoute {
        base_url: base.clone(),
        key: "speech-key".into(),
    };
    let cancel = CancellationToken::new();
    let output = synthesize(&route, "你好，Hino。", Some("nova"), &cancel).await.unwrap();
    assert_eq!(output.media_type, "audio/mpeg");
    assert_eq!(output.bytes, vec![0xFF, 0xF3, 0x90, 0x01, 0x02]);
    assert_eq!(gateway.speech_requests.load(Ordering::SeqCst), 1);
    let sent = gateway.bodies.lock().unwrap().last().unwrap().clone();
    assert_eq!(sent["input"], "你好，Hino。");
    assert_eq!(sent["voice"], "nova");
}

#[test]
fn realtime_session_requires_both_authorizations_and_stops_cleanly() {
    // Denied mic -> Idle, no traffic.
    let mut session = RealtimeSession::default();
    assert!(session.open(false, true).is_err());
    assert_eq!(session.state, RealtimeState::Idle);
    // Denied attachment -> Idle.
    let mut session = RealtimeSession::default();
    assert!(session.open(true, false).is_err());
    assert_eq!(session.state, RealtimeState::Idle);
    // Authorized -> Open; stop -> Closed; further sends rejected.
    let mut session = RealtimeSession::default();
    session.open(true, true).unwrap();
    assert_eq!(session.state, RealtimeState::Open);
    session.send_frame(&[1, 2, 3]).unwrap();
    session.stop();
    assert!(session.closed());
    assert!(session.send_frame(&[1]).is_err());
    assert_eq!(session.frames_sent, 1);
}