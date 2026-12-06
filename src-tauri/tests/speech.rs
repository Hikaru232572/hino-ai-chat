//! Speech operation contracts through a real loopback HTTP server.
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use hino_chat_core::speech::{
    synthesize, synthesize_event_stream_checked, transcribe, transcribe_with_format_checked,
    SpeechAudio, SpeechRoute, TranscriptFormat,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

const AUDIO: &[u8] = b"RIFF\xff\x80\x00\x00WAVE\xff\x7f\x00";

#[derive(Default)]
struct Gateway {
    transcription: Mutex<Vec<(HeaderMap, Bytes)>>,
    synthesis: Mutex<Vec<Value>>,
}

async fn serve() -> (String, Arc<Gateway>) {
    let gateway = Arc::new(Gateway::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route(
            "/v1/audio/transcriptions",
            post(
                |State(gateway): State<Arc<Gateway>>, headers: HeaderMap, bytes: Bytes| async move {
                    gateway.transcription.lock().unwrap().push((headers, bytes));
                    Json(json!({
                        "language": "zh",
                        "text": "第一段。第二段。",
                        "segments": [
                            {"start": 0.125, "end": 1.500, "text": "第一段。"},
                            {"start": 1.75, "end": 3.418, "text": "第二段。"}
                        ]
                    }))
                },
            ),
        )
        .route(
            "/v1/audio/speech",
            post(
                |State(gateway): State<Arc<Gateway>>, Json(body): Json<Value>| async move {
                    let text = body["input"].as_str().unwrap_or_default();
                    let (content_type, bytes) = match text {
                        "sse" => ("text/event-stream", b"data: placeholder\n\n".to_vec()),
                        "sse audio" => (
                            "text/event-stream",
                            concat!(
                                "data: {\"type\":\"speech.audio.delta\",\"audio\":\"SUQz\"}\n\n",
                                "data: {\"type\":\"speech.audio.delta\",\"audio\":\"AQID\"}\n\n",
                                "data: {\"type\":\"speech.audio.done\",\"usage\":{}}\n\n"
                            )
                            .as_bytes()
                            .to_vec(),
                        ),
                        "sse truncated" => (
                            "text/event-stream",
                            b"data: {\"type\":\"speech.audio.delta\",\"audio\":\"SUQz\"}\n\n"
                                .to_vec(),
                        ),
                        _ => ("audio/wav", AUDIO.to_vec()),
                    };
                    gateway.synthesis.lock().unwrap().push(body);
                    (StatusCode::OK, [("content-type", content_type)], bytes)
                },
            ),
        )
        .with_state(gateway.clone());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{address}"), gateway)
}

fn route(base_url: String, model: &str) -> SpeechRoute {
    SpeechRoute {
        base_url,
        key: "speech-key".into(),
        model: model.into(),
    }
}

fn audio() -> SpeechAudio<'static> {
    SpeechAudio {
        mime: "audio/wav",
        bytes: AUDIO,
    }
}

fn contains_bytes(body: &[u8], expected: &[u8]) -> bool {
    body.windows(expected.len()).any(|part| part == expected)
}

#[tokio::test]
async fn transcription_uploads_exact_audio_bytes_and_preserves_supplier_timestamps() {
    let (base, gateway) = serve().await;
    let route = route(format!("{base}/v1/"), "fixture-whisper");
    let result = transcribe_with_format_checked(
        &route,
        Some(audio()),
        "zh",
        TranscriptFormat::VerboseJson,
        &CancellationToken::new(),
        &mut |poll| Ok(poll()),
    )
    .await
    .unwrap();
    assert_eq!(result.language, "zh");
    let timestamped: Vec<_> = result
        .segments
        .iter()
        .map(|segment| (segment.text.as_str(), segment.start_ms, segment.end_ms))
        .collect();
    assert_eq!(
        timestamped,
        [
            ("第一段。", Some(125), Some(1500)),
            ("第二段。", Some(1750), Some(3418)),
        ]
    );
    let sent = gateway.transcription.lock().unwrap();
    assert_eq!(sent.len(), 1);
    let (headers, bytes) = &sent[0];
    assert!(headers["content-type"]
        .to_str()
        .unwrap()
        .starts_with("multipart/form-data; boundary="));
    assert_eq!(headers["authorization"], "Bearer speech-key");
    for pair in [
        b"name=\"model\"\r\n\r\nfixture-whisper\r\n".as_slice(),
        b"name=\"language\"\r\n\r\nzh\r\n",
        b"name=\"response_format\"\r\n\r\nverbose_json\r\n",
        b"name=\"timestamp_granularities[]\"\r\n\r\nsegment\r\n",
    ] {
        assert!(
            contains_bytes(bytes, pair),
            "missing {}",
            String::from_utf8_lossy(pair)
        );
    }
    assert!(contains_bytes(
        bytes,
        b"name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
    ));
    let expected_file = [AUDIO, b"\r\n--"].concat();
    assert!(contains_bytes(bytes, &expected_file));
}

#[tokio::test]
async fn absence_of_authorized_audio_or_send_permission_produces_zero_requests() {
    let (base, gateway) = serve().await;
    let route = route(base, "fixture-stt");
    let cancel = CancellationToken::new();
    let error = transcribe(&route, None, "zh", &cancel).await.unwrap_err();
    assert!(error.contains("已授权"), "{error}");
    let revoked = transcribe_with_format_checked(
        &route,
        Some(audio()),
        "zh",
        TranscriptFormat::Json,
        &cancel,
        &mut |_| Err("批准已撤回".into()),
    )
    .await
    .unwrap_err();
    assert!(revoked.contains("撤回"));
    assert!(gateway.transcription.lock().unwrap().is_empty());
}

#[tokio::test]
async fn synthesis_posts_model_text_and_voice_and_preserves_the_audio_mime() {
    let (base, gateway) = serve().await;
    let route = route(base, "fixture-tts");
    let output = synthesize(
        &route,
        "你好，Hino。",
        Some("nova"),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(output.media_type, "audio/wav");
    assert_eq!(output.bytes, AUDIO);
    assert_eq!(output.duration_ms, None);
    assert_eq!(
        gateway.synthesis.lock().unwrap().as_slice(),
        [json!({"model": "fixture-tts", "input": "你好，Hino。", "voice": "nova"})]
    );
}

#[tokio::test]
async fn synthesis_does_not_store_an_sse_response_as_audio() {
    let (base, gateway) = serve().await;
    let route = route(base, "fixture-tts");
    let error = synthesize(&route, "sse", None, &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(error.contains("二进制音频"));
    assert_eq!(gateway.synthesis.lock().unwrap()[0]["voice"], "alloy");
}

#[tokio::test]
async fn synthesis_sse_preserves_audio_bytes_and_requires_a_terminal_event() {
    let (base, gateway) = serve().await;
    let route = route(base, "fixture-tts");
    let cancel = CancellationToken::new();
    let mut gate = |poll: &mut dyn FnMut() -> hino_chat_core::api::SendPoll| Ok(poll());
    let output =
        synthesize_event_stream_checked(&route, "sse audio", Some("nova"), &cancel, &mut gate)
            .await
            .unwrap();
    assert_eq!(output.media_type, "audio/mpeg");
    assert_eq!(output.bytes, b"ID3\x01\x02\x03");
    assert!(synthesize_event_stream_checked(
        &route,
        "sse truncated",
        Some("nova"),
        &cancel,
        &mut gate
    )
    .await
    .is_err());
    let requests = gateway.synthesis.lock().unwrap();
    assert_eq!(requests[0]["stream_format"], "sse");
    assert_eq!(requests[0]["response_format"], "mp3");
}
#[tokio::test]
async fn realtime_denial_never_connects() {
    use hino_chat_core::speech::RealtimeSession;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let route = route(
        format!("http://{}", listener.local_addr().unwrap()),
        "realtime-model",
    );
    for (mic, attachment) in [(false, true), (true, false)] {
        assert!(
            RealtimeSession::connect(&route, mic, attachment, &CancellationToken::new())
                .await
                .is_err()
        );
    }
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn realtime_sends_selected_model_and_pcm_over_websocket_then_closes() {
    use futures_util::{SinkExt, StreamExt};
    use hino_chat_core::speech::{RealtimeSession, RealtimeState};
    use tokio_tungstenite::tungstenite::{
        handshake::server::{Request, Response},
        Message,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let route = route(
        format!("http://{}", listener.local_addr().unwrap()),
        "fixture-live",
    );
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut session =
            tokio_tungstenite::accept_hdr_async(socket, |req: &Request, res: Response| {
                assert_eq!(
                    req.uri().path_and_query().unwrap().as_str(),
                    "/v1/realtime?model=fixture-live"
                );
                assert_eq!(req.headers()["authorization"], "Bearer speech-key");
                Ok(res)
            })
            .await
            .unwrap();
        session
            .send(Message::Text(r#"{"type":"session.created"}"#.into()))
            .await
            .unwrap();
        let event = session.next().await.unwrap().unwrap().into_text().unwrap();
        let config = serde_json::from_str::<Value>(&event).unwrap();
        assert_eq!(config["type"], "session.update");
        assert_eq!(
            config["session"]["audio"]["input"]["format"],
            json!({"type": "audio/pcm", "rate": 24000})
        );
        let event = session.next().await.unwrap().unwrap().into_text().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&event).unwrap(),
            json!({"type": "input_audio_buffer.append", "audio": "AQD/fw=="})
        );
        session
            .send(Message::Text(
                r#"{"type":"response.output_audio.delta","delta":"AgA="}"#.into(),
            ))
            .await
            .unwrap();
        assert!(matches!(
            session.next().await.unwrap().unwrap(),
            Message::Close(_)
        ));
    });
    let cancel = CancellationToken::new();
    let mut client = RealtimeSession::connect(&route, true, true, &cancel)
        .await
        .unwrap();
    assert_eq!(client.state(), RealtimeState::Open);
    assert_eq!(
        client.next_event().await.unwrap().unwrap()["type"],
        "session.created"
    );
    assert!(client.send_frame(&vec![0; 1024 * 1024 + 2]).await.is_err());
    client.send_frame(&[1, 0, 255, 127]).await.unwrap();
    assert_eq!(client.next_event().await.unwrap().unwrap()["delta"], "AgA=");
    client.stop().await;
    assert_eq!(client.state(), RealtimeState::Closed);
    assert!(client.send_frame(&[0, 0]).await.is_err());
    tokio::time::timeout(std::time::Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn realtime_cancellation_interrupts_a_waiting_read_and_forbids_later_audio() {
    use futures_util::StreamExt;
    use hino_chat_core::speech::{RealtimeSession, RealtimeState};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let route = route(
        format!("http://{}", listener.local_addr().unwrap()),
        "fixture-live",
    );
    let (ready, received) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
        socket.next().await.unwrap().unwrap();
        ready.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    let cancel = CancellationToken::new();
    let mut client = RealtimeSession::connect(&route, true, true, &cancel)
        .await
        .unwrap();
    received.await.unwrap();
    let pending_receive = tokio::spawn(async move {
        let error = client.next_event().await.unwrap_err();
        assert!(error.contains("取消"));
        assert_eq!(client.state(), RealtimeState::Closed);
        assert!(client.send_frame(&[0, 0]).await.is_err());
    });
    cancel.cancel();
    tokio::time::timeout(std::time::Duration::from_secs(2), pending_receive)
        .await
        .unwrap()
        .unwrap();
    server.abort();
}
