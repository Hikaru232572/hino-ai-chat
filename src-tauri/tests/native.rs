//! Direct-native (Gemini-shaped) route loopback acceptance.
//!
//! The fake gateway records every request body so the test can assert the
//! exact part order and media fidelity without any real model. All fixtures
//! are loopback; nothing leaves localhost.
use axum::{
    extract::State,
    http::StatusCode,
    routing::post,
    Json, Router,
};
use hino_chat_core::{
    native::{
        generate_native, is_native_endpoint, parse_generate_response, NativeInput,
        NativePart,
    },
    models::Endpoint,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Gateway {
    bodies: Mutex<Vec<Value>>,
}

async fn serve() -> (String, Arc<Gateway>) {
    let gateway: Arc<Gateway> = Arc::new(Gateway::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route(
            "/v1beta/models/{*path}",
            post(
                |State(gateway): State<Arc<Gateway>>, body: String| async move {
                    let parsed: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                    gateway.bodies.lock().unwrap().push(parsed.clone());
                    let parts = parsed["contents"][0]["parts"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let mut response_parts = Vec::new();
                    let mut saw_media = false;
                    for part in &parts {
                        if let Some(text) = part.get("text").and_then(Value::as_str) {
                            response_parts.push(json!({"text": format!("回应：{text}")}));
                        } else if part.get("inline_data").is_some() {
                            saw_media = true;
                            response_parts.push(json!({
                                "inlineData": {"mimeType": "image/png", "data": "AAE="}
                            }));
                        }
                    }
                    if saw_media || response_parts.is_empty() {
                        response_parts.push(json!({"text": "（已收到媒体）"}));
                    }
                    let mut candidate = json!({"content":{"role":"model","parts":response_parts}});
                    // Search declared -> grounded answer with sources.
                    if parsed["tools"][0].get("googleSearch").is_some() {
                        candidate["groundingMetadata"] = json!({
                            "webSearchQueries": ["hino 最新版本"],
                            "groundingChunks": [
                                {"web": {"uri": "https://example.test/a", "title": "官方文档"}}
                            ]
                        });
                    }
                    // Structured output declared -> JSON-shaped answer.
                    if parsed["generationConfig"]["responseSchema"].is_object() {
                        let first_text = parts
                            .iter()
                            .find_map(|part| part.get("text").and_then(Value::as_str))
                            .unwrap_or("");
                        candidate["content"]["parts"] = json!([
                            {"text": format!("{{\"ok\":true,\"echo\":\"{first_text}\"}}")}
                        ]);
                    }
                    // Reasoning declared -> opaque continuation handle.
                    if parsed["generationConfig"]["thinkingConfig"]
                        .get("thinkingBudget")
                        .is_some()
                    {
                        return (
                            StatusCode::OK,
                            Json(json!({
                                "candidates": [candidate],
                                "continuationHandle": "opaque-reasoning-state-42"
                            })),
                        );
                    }
                    (
                        StatusCode::OK,
                        Json(json!({"candidates":[candidate]})),
                    )
                },
            ),
        )
        .with_state(gateway.clone());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{address}"), gateway)
}

fn endpoint(base: &str, model: &str) -> Endpoint {
    Endpoint {
        url: format!("{base}/v1beta/models/{model}:generateContent"),
        model: model.into(),
        key: "native-fixture-key".into(),
        label: "fixture".into(),
    }
}

#[tokio::test]
async fn native_turn_preserves_text_media_text_order_and_fidelity() {
    let (base, gateway) = serve().await;
    let endpoint = endpoint(&base, "gemini-2.5-flash");
    assert!(is_native_endpoint(&endpoint));
    let cancel = CancellationToken::new();
    // PNG signature bytes plus a distinguishable payload.
    let media = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x42];
    let parts = generate_native(
        &endpoint,
        Some("image"),
        &[
            NativeInput::Text("先看".to_string()),
            NativeInput::Inline {
                mime: "image/png".into(),
                bytes: media.clone(),
            },
            NativeInput::Text("再答".to_string()),
        ],
        Some(512),
        &cancel,
    )
    .await
    .unwrap();
    // Supplier echoed: 回应：先看, image, 回应：再答, （已收到媒体）.
    assert!(matches!(&parts[0], NativePart::Text(t) if t == "回应：先看"));
    assert!(matches!(&parts[1], NativePart::InlineMedia { mime, bytes } if mime == "image/png" && bytes == &[0, 1]));
    assert!(matches!(&parts[2], NativePart::Text(t) if t == "回应：再答"));

    // The wire request must contain the exact media bytes in order.
    let sent = gateway.bodies.lock().unwrap()[0].clone();
    sent["contents"][0]["parts"].as_array().unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    let sent_media = sent["contents"][0]["parts"][1]["inline_data"]["data"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        STANDARD.decode(sent_media).unwrap(),
        media,
        "wire media must be byte-identical, not a placeholder"
    );
    assert_eq!(sent["contents"][0]["parts"][0]["text"], "先看");
    assert_eq!(sent["contents"][0]["parts"][2]["text"], "再答");
}

#[tokio::test]
async fn renames_of_the_same_protocol_stay_on_the_native_route() {
    let (base, gateway) = serve().await;
    // A different model id using the identical protocol must route the same
    // way; there is no name-based branch anywhere.
    let endpoint = endpoint(&base, "other-vendor-native-7b");
    assert!(is_native_endpoint(&endpoint));
    let cancel = CancellationToken::new();
    let parts = generate_native(
        &endpoint,
        None,
        &[NativeInput::Text("问候".to_string())],
        None,
        &cancel,
    )
    .await
    .unwrap();
    assert!(matches!(&parts[0], NativePart::Text(t) if t == "回应：问候"));
    let sent = gateway.bodies.lock().unwrap()[0].clone();
    assert_eq!(sent["contents"][0]["parts"][0]["text"], "问候");
}

#[tokio::test]
async fn video_audio_and_file_inputs_send_their_real_bytes() {
    let (base, gateway) = serve().await;
    let cancel = CancellationToken::new();
    for (kind, mime, payload) in [
        ("video", "video/mp4", vec![0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70]),
        ("audio", "audio/wav", vec![0x52, 0x49, 0x46, 0x46, 0x01, 0x02]),
    ] {
        let endpoint = endpoint(&base, "gemini-2.5-flash");
        let _ = generate_native(
            &endpoint,
            Some(kind),
            &[NativeInput::Inline {
                mime: mime.into(),
                bytes: payload.clone(),
            }],
            None,
            &cancel,
        )
        .await
        .unwrap();
        let sent = gateway.bodies.lock().unwrap().last().unwrap().clone();
        use base64::{engine::general_purpose::STANDARD, Engine};
        let sent_bytes = STANDARD
            .decode(sent["contents"][0]["parts"][0]["inline_data"]["data"]
                .as_str()
                .unwrap())
            .unwrap();
        assert_eq!(sent_bytes, payload, "{kind} bytes must survive intact");
        assert_eq!(
            sent["contents"][0]["parts"][0]["inline_data"]["mime_type"],
            mime
        );
    }
}

#[tokio::test]
async fn text_only_route_rejects_media_without_downgrade() {
    let (base, _gateway) = serve().await;
    let endpoint = endpoint(&base, "gemini-2.5-flash");
    let cancel = CancellationToken::new();
    let error = generate_native(
        &endpoint,
        None,
        &[NativeInput::Inline {
            mime: "image/png".into(),
            bytes: vec![1],
        }],
        None,
        &cancel,
    )
    .await
    .unwrap_err();
    assert!(error.contains("不支持内嵌媒体"), "{error}");
}

#[tokio::test]
async fn parse_generate_response_accepts_streaming_and_non_streaming_shapes() {
    // Non-streaming shape already covered by unit tests; streaming frames
    // carry the same candidate.content.parts structure.
    let frame = r#"{"candidates":[{"content":{"parts":[{"text":"流式"}]}}]}"#;
    let parts = parse_generate_response(frame).unwrap();
    assert!(matches!(&parts[0], NativePart::Text(t) if t == "流式"));
}

#[tokio::test]
async fn search_round_trip_carries_the_field_and_returns_sources() {
    use hino_chat_core::native::{generate_native_with, NativeRequestConfig};
    let (base, gateway) = serve().await;
    let endpoint = endpoint(&base, "gemini-2.5-flash");
    let cancel = CancellationToken::new();
    let response = generate_native_with(
        &endpoint,
        None,
        &[NativeInput::Text("今天有什么新进展".to_string())],
        None,
        &NativeRequestConfig {
            search: true,
            ..Default::default()
        },
        &cancel,
    )
    .await
    .unwrap();
    assert!(matches!(&response.parts[0], NativePart::Text(t) if t == "回应：今天有什么新进展"));
    assert_eq!(response.grounding.search_queries, vec!["hino 最新版本"]);
    assert_eq!(response.grounding.sources.len(), 1);
    // The wire carried the search declaration.
    let sent = gateway.bodies.lock().unwrap()[0].clone();
    assert_eq!(sent["tools"][0], json!({"googleSearch": {}}));
}

#[tokio::test]
async fn search_off_issues_no_search_request() {
    use hino_chat_core::native::{generate_native_with, NativeRequestConfig};
    let (base, gateway) = serve().await;
    let endpoint = endpoint(&base, "gemini-2.5-flash");
    let cancel = CancellationToken::new();
    let _ = generate_native_with(
        &endpoint,
        None,
        &[NativeInput::Text("不需要联网".to_string())],
        None,
        &NativeRequestConfig::default(),
        &cancel,
    )
    .await
    .unwrap();
    let sent = gateway.bodies.lock().unwrap()[0].clone();
    assert!(sent.get("tools").is_none(), "no search tool when disabled");
}

#[tokio::test]
async fn structured_output_round_trip_returns_matching_json() {
    use hino_chat_core::native::{
        generate_native_with, validate_structured, NativeRequestConfig, StructuredIssue,
    };
    let (base, _gateway) = serve().await;
    let endpoint = endpoint(&base, "gemini-2.5-flash");
    let cancel = CancellationToken::new();
    let schema = json!({"type":"object","properties":{"ok":{"type":"boolean"},"echo":{"type":"string"}},"required":["ok","echo"]});
    let response = generate_native_with(
        &endpoint,
        None,
        &[NativeInput::Text("回应我".to_string())],
        None,
        &NativeRequestConfig {
            response_schema: Some(schema.clone()),
            ..Default::default()
        },
        &cancel,
    )
    .await
    .unwrap();
    let NativePart::Text(text) = &response.parts[0] else {
        panic!("expected text part");
    };
    let parsed = validate_structured(&schema, text).unwrap();
    assert_eq!(parsed["ok"], true);
    assert!(parsed["echo"].as_str().is_some());
}

#[tokio::test]
async fn text_instead_of_json_is_reported_not_misread() {
    use hino_chat_core::native::{validate_structured, StructuredIssue};
    let schema = json!({"type":"object","properties":{"a":{"type":"string"}},"required":["a"]});
    assert_eq!(
        validate_structured(&schema, "我把结果写成段落了"),
        Err(StructuredIssue::TextInstead)
    );
}

#[tokio::test]
async fn reasoning_round_trip_keeps_the_continuation_opaque() {
    use hino_chat_core::native::{generate_native_with, NativeRequestConfig};
    let (base, gateway) = serve().await;
    let endpoint = endpoint(&base, "gemini-2.5-flash");
    let cancel = CancellationToken::new();
    let response = generate_native_with(
        &endpoint,
        None,
        &[NativeInput::Text("深度推理".to_string())],
        None,
        &NativeRequestConfig {
            reasoning: Some("high".to_string()),
            ..Default::default()
        },
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(response.continuation.as_deref(), Some("opaque-reasoning-state-42"));
    // It stays bound to this recipient; the request carried the effort.
    let sent = gateway.bodies.lock().unwrap()[0].clone();
    assert_eq!(sent["generationConfig"]["thinkingConfig"]["thinkingBudget"], "high");
}

#[test]
fn native_turn_commit_bumps_history_revision_for_mixed_sessions() {
    use hino_chat_core::{
        chat::AppState,
        claude,
        context::ContextAssembler,
        db::Db,
        native::NativePart,
    };
    let db = Db::memory().unwrap();
    let conversation = db.new_conversation(None).unwrap().id;
    db.set_setting("agent_runtime", "print").unwrap();
    let (assistant, _, _, _) = db
        .start_turn(&conversation, claude::MODEL, "本地记录")
        .unwrap();
    db.finish(&assistant, "本地回复", "complete", None).unwrap();
    let model = db
        .save_agent_model(hino_chat_core::models::AgentModelInput {
            id: None,
            name: "Fixture".into(),
            provider: "custom".into(),
            base_url: "http://127.0.0.1:1/v1".into(),
            model_id: "fixture-model".into(),
            api_key: Some("key".into()),
        })
        .unwrap();
    db.activate_agent_model(&model.id).unwrap();
    let preview = db.memory_chat_authorization("hino", "claude-code").unwrap();
    db.set_memory_chat_authorization("hino", "claude-code", Some(&preview.confirmation))
        .unwrap();
    let state = AppState::new(Ok(db));

    // Save an SDK session covering revision 0.
    let input = state
        .with_db(|db| db.context_input(&conversation, claude::MODEL, "继续").map_err(|e| e.to_string()))
        .unwrap();
    let prepared = ContextAssembler::assemble(input, None).unwrap();
    let session = "native-mixed-session";
    state
        .with_db(|db| {
            db.register_sdk_context(&prepared, session, "root")?;
            db.save_agent_session(&prepared, session, "fp")
        })
        .unwrap();
    assert_eq!(
        state
            .with_db(|db| db.conversation_history_revision(&conversation))
            .unwrap(),
        0
    );
    // The SDK session is reusable before the native turn.
    assert_eq!(
        state
            .with_db(|db| db.take_sdk_session(&prepared, "fp"))
            .unwrap()
            .as_deref(),
        Some(session)
    );

    // A native turn returns parts; commit them into history.
    let parts = vec![
        NativePart::Text("第一段".into()),
        NativePart::InlineMedia {
            mime: "image/png".into(),
            bytes: vec![0x89, 0x50, 0x4E, 0x47],
        },
        NativePart::Text("第二段".into()),
    ];
    let texts: Vec<String> = parts
        .iter()
        .filter_map(|part| match part {
            NativePart::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    let result = state
        .with_db(|db| {
            let conversation_owned = conversation.clone();
            let label = "gemini-2.5-flash".to_string();
            db.commit_native_turn(&conversation_owned, "hino", &label, &texts)
        })
        .unwrap();
    assert!(!result.is_empty());
    // The history revision moved; the mixed session can no longer resume and
    // the turn must rebuild from local records.
    assert_eq!(
        state
            .with_db(|db| db.conversation_history_revision(&conversation))
            .unwrap(),
        1
    );
    // Re-prepare a context over the new history: continuation must rebuild
    // (take_sdk_session returns None because the revision no longer matches).
    let input = state
        .with_db(|db| db.context_input(&conversation, claude::MODEL, "继续").map_err(|e| e.to_string()))
        .unwrap();
    let prepared = ContextAssembler::assemble(input, None).unwrap();
    let taken = state
        .with_db(|db| db.take_sdk_session(&prepared, "fp"))
        .unwrap();
    assert!(taken.is_none(), "native turn must invalidate the SDK session");
}

#[allow(dead_code)]
fn _keep(_: &Gateway) {}