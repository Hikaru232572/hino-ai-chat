//! Direct-native (Gemini-shaped) route loopback acceptance.
//!
//! The fake gateway records every request body so the test can assert the
//! exact part order and media fidelity without any real model. All fixtures
//! are loopback; nothing leaves localhost.
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use hino_chat_core::{
    models::Endpoint,
    native::{
        generate_native, generate_native_continuing, generate_native_with, is_native_endpoint,
        parse_generate_response, NativeInput, NativePart, NativeRequestConfig,
    },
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
                |State(gateway): State<Arc<Gateway>>, headers: HeaderMap, body: String| async move {
                    assert_eq!(headers["x-goog-api-key"], "native-fixture-key");
                    let parsed: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                    gateway.bodies.lock().unwrap().push(parsed.clone());
                    let request_content = parsed["contents"].as_array().unwrap().last().unwrap();
                    let parts = request_content["parts"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let mut response_parts = Vec::new();
                    let mut saw_media = false;
                    for part in &parts {
                        if let Some(text) = part.get("text").and_then(Value::as_str) {
                            response_parts.push(json!({"text": format!("回应：{text}")}));
                        } else if part.get("inlineData").is_some() {
                            saw_media = true;
                            if parsed["generationConfig"]["responseModalities"]
                                .as_array()
                                .is_some_and(|types| types.contains(&json!("IMAGE")))
                            {
                                response_parts.push(json!({
                                    "inlineData": {"mimeType": "image/png", "data": "AAE="}
                                }));
                            }
                        }
                    }
                    if saw_media || response_parts.is_empty() {
                        response_parts.push(json!({"text": "（已收到媒体）"}));
                    }
                    let mut candidate = json!({
                        "finishReason": "STOP",
                        "content":{"role":"model","parts":response_parts}
                    });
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
                    if parsed["generationConfig"]["responseJsonSchema"].is_object() {
                        let first_text = parts
                            .iter()
                            .find_map(|part| part.get("text").and_then(Value::as_str))
                            .unwrap_or("");
                        let (first, second) = match first_text {
                            "mismatch" => (r#"{"ok":"true","#, r#""echo":"test"}"#),
                            "truncated" => {
                                candidate["finishReason"] = json!("MAX_TOKENS");
                                (r#"{"ok":true,"#, "")
                            }
                            _ => (r#"{"ok":true,"#, r#""echo":"test"}"#),
                        };
                        candidate["content"]["parts"] = json!([{"text": first}, {"text": second}]);
                    }
                    if parsed["generationConfig"]["thinkingConfig"].is_object() {
                        let parts = candidate["content"]["parts"].as_array_mut().unwrap();
                        parts.insert(
                            0,
                            json!({
                                "thought": true, "text": "private", "thoughtSignature": "b3BhcXVl"
                            }),
                        );
                        parts[1]["thoughtSignature"] = json!("b3BhcXVl");
                    }
                    (StatusCode::OK, Json(json!({"candidates":[candidate]})))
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
async fn native_continuation_replays_unchanged_signed_parts_only_to_the_frozen_recipient() {
    let (base, gateway) = serve().await;
    let original = endpoint(&base, "fixture-native");
    let config = NativeRequestConfig {
        reasoning: Some("low".into()),
        ..Default::default()
    };
    let cancel = CancellationToken::new();
    let mut gate = |poll: &mut dyn FnMut() -> hino_chat_core::api::SendPoll| Ok(poll());
    let input = [NativeInput::Text("第一轮".into())];
    let (result, history) =
        generate_native_continuing(&original, &input, &config, None, &cancel, &mut gate)
            .await
            .unwrap();
    let history = history.unwrap();
    assert_eq!(result.parts.len(), 1);
    assert!(!format!("{history:?}").contains("b3BhcXVl"));
    let input = [NativeInput::Text("第二轮".into())];
    let different_model = endpoint(&base, "fixture-other");
    assert!(generate_native_continuing(
        &different_model,
        &input,
        &config,
        Some(&history),
        &cancel,
        &mut gate,
    )
    .await
    .is_err());
    assert_eq!(gateway.bodies.lock().unwrap().len(), 1);
    let (result, _) = generate_native_continuing(
        &original,
        &input,
        &config,
        Some(&history),
        &cancel,
        &mut gate,
    )
    .await
    .unwrap();
    assert!(matches!(&result.parts[0], NativePart::Text(text) if text == "回应：第二轮"));
    let bodies = gateway.bodies.lock().unwrap();
    assert_eq!(
        bodies[1]["contents"],
        json!([
            {"role":"user","parts":[{"text":"第一轮"}]},
            {"role":"model","parts":[
                {"thought":true,"text":"private","thoughtSignature":"b3BhcXVl"},
                {"text":"回应：第一轮","thoughtSignature":"b3BhcXVl"}
            ]},
            {"role":"user","parts":[{"text":"第二轮"}]}
        ])
    );
}

#[tokio::test]
async fn native_turn_preserves_text_media_text_order_and_fidelity() {
    let (base, gateway) = serve().await;
    let endpoint = endpoint(&base, "gemini-2.5-flash");
    assert!(is_native_endpoint(&endpoint));
    let cancel = CancellationToken::new();
    // PNG signature bytes plus a distinguishable payload.
    let media = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x42];
    let response = generate_native_with(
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
        &NativeRequestConfig {
            output_modalities: vec!["TEXT".into(), "IMAGE".into()],
            ..Default::default()
        },
        &cancel,
    )
    .await
    .unwrap();
    let parts = response.parts;
    // Supplier echoed: 回应：先看, image, 回应：再答, （已收到媒体）.
    assert!(matches!(&parts[0], NativePart::Text(t) if t == "回应：先看"));
    assert!(
        matches!(&parts[1], NativePart::InlineMedia { mime, bytes } if mime == "image/png" && bytes == &[0, 1])
    );
    assert!(matches!(&parts[2], NativePart::Text(t) if t == "回应：再答"));

    // The wire request must contain the exact media bytes in order.
    let sent = gateway.bodies.lock().unwrap()[0].clone();
    sent["contents"][0]["parts"].as_array().unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    let sent_media = sent["contents"][0]["parts"][1]["inlineData"]["data"]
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
    assert_eq!(
        sent["generationConfig"]["responseModalities"],
        json!(["TEXT", "IMAGE"])
    );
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
        (
            "video",
            "video/mp4",
            vec![0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70],
        ),
        (
            "audio",
            "audio/wav",
            vec![0x52, 0x49, 0x46, 0x46, 0x01, 0x02],
        ),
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
            .decode(
                sent["contents"][0]["parts"][0]["inlineData"]["data"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(sent_bytes, payload, "{kind} bytes must survive intact");
        assert_eq!(
            sent["contents"][0]["parts"][0]["inlineData"]["mimeType"],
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
    use hino_chat_core::native::{generate_native_with, validate_structured, NativeRequestConfig};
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
    let text: String = response
        .parts
        .iter()
        .map(|part| match part {
            NativePart::Text(text) => text.as_str(),
            _ => panic!("expected text part"),
        })
        .collect();
    let parsed = validate_structured(&schema, &text).unwrap();
    assert_eq!(response.structured, Some(Ok(parsed.clone())));
    assert_eq!(parsed["ok"], true);
    assert!(parsed["echo"].as_str().is_some());
}

#[tokio::test]
async fn structured_round_trip_distinguishes_mismatch_from_truncation() {
    use hino_chat_core::native::{NativeFinish, StructuredIssue};
    let (base, gateway) = serve().await;
    let endpoint = endpoint(&base, "fixture");
    let config = NativeRequestConfig {
        response_schema: Some(
            json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"]}),
        ),
        ..Default::default()
    };
    for (prompt, finish, issue) in [
        (
            "mismatch",
            NativeFinish::Complete,
            StructuredIssue::SchemaMismatch,
        ),
        (
            "truncated",
            NativeFinish::Truncated,
            StructuredIssue::Partial,
        ),
    ] {
        let response = generate_native_with(
            &endpoint,
            None,
            &[NativeInput::Text(prompt.into())],
            None,
            &config,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(response.finish, finish);
        assert_eq!(response.structured, Some(Err(issue)));
    }
    assert!(generate_native_with(
        &endpoint,
        None,
        &[NativeInput::Text("invalid schema".into())],
        None,
        &NativeRequestConfig {
            response_schema: Some(json!({"type":"invalid"})),
            ..Default::default()
        },
        &CancellationToken::new(),
    )
    .await
    .is_err());
    assert_eq!(gateway.bodies.lock().unwrap().len(), 2);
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
async fn reasoning_round_trip_withholds_thought_and_signature() {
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
    assert!(
        matches!(response.parts.as_slice(), [NativePart::Text(text)] if text == "回应：深度推理")
    );
    assert!(!format!("{response:?}").contains("b3BhcXVl"));
    let sent = gateway.bodies.lock().unwrap()[0].clone();
    assert_eq!(
        sent["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        "HIGH"
    );
}

#[test]
fn native_turn_commit_bumps_history_revision_for_mixed_sessions() {
    use hino_chat_core::{
        chat::AppState, claude, context::ContextAssembler, db::Db, native::NativePart,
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
            profile: Default::default(),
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
        .with_db(|db| {
            db.context_input(&conversation, claude::MODEL, "继续")
                .map_err(|e| e.to_string())
        })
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
            db.commit_native_turn(&conversation_owned, "hino", &label, "原生输入", &texts)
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
        .with_db(|db| {
            db.context_input(&conversation, claude::MODEL, "继续")
                .map_err(|e| e.to_string())
        })
        .unwrap();
    let prepared = ContextAssembler::assemble(input, None).unwrap();
    assert!(prepared
        .messages()
        .iter()
        .any(|message| message.role == "user" && message.content == "原生输入"));
    assert!(prepared
        .messages()
        .iter()
        .any(|message| message.role == "assistant" && message.content == "第一段\n第二段"));
    let taken = state
        .with_db(|db| db.take_sdk_session(&prepared, "fp"))
        .unwrap();
    assert!(
        taken.is_none(),
        "native turn must invalidate the SDK session"
    );
}

#[allow(dead_code)]
fn _keep(_: &Gateway) {}

#[test]
fn generate_content_registration_uses_the_exact_url_path() {
    let valid = endpoint("http://127.0.0.1:1", "renamed-model");
    assert!(is_native_endpoint(&valid));
    for invalid in [
        "https://example.test/v1/chat/completions?q=:generateContent",
        "https://example.test/v1/chat/completions#:generateContent",
        "https://example.test/v1beta/models/a:generateContentOther",
        "https://example.test/v1beta/models/a:generateContent/extra",
        "https://example.test/unrelated/a:generateContent",
    ] {
        assert!(
            !is_native_endpoint(&Endpoint {
                url: invalid.into(),
                ..valid.clone()
            }),
            "{invalid}"
        );
    }
}

#[test]
fn native_mime_must_match_the_declared_input_modality() {
    let endpoint = endpoint("http://127.0.0.1:1", "image-model");
    assert!(hino_chat_core::native::build_request(
        &endpoint,
        Some("image"),
        &[NativeInput::Inline {
            mime: "audio/wav".into(),
            bytes: vec![1]
        }],
        None,
    )
    .is_err());
}

#[test]
fn native_output_omits_thought_content_and_rejects_filtered_answers() {
    let parts = parse_generate_response(
        r#"{"candidates":[{"finishReason":"STOP","content":{"parts":[
        {"text":"PRIVATE TEXT","thought":true,"thoughtSignature":"OPAQUE SECRET"},
        {"text":"public result","thoughtSignature":"OPAQUE SECRET"}
    ]}}]}"#,
    )
    .unwrap();
    assert!(matches!(parts.as_slice(), [NativePart::Text(text)] if text == "public result"));
    assert!(parse_generate_response(r#"{"candidates":[{"finishReason":"SAFETY","content":{"parts":[{"text":"blocked text"}]}}]}"#).is_err());
}

#[test]
fn structured_values_check_nested_types_and_accept_arrays_and_scalars() {
    use hino_chat_core::native::validate_structured;
    let schema = json!({"type":"array","items":{"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"]}});
    assert_eq!(
        validate_structured(&schema, r#"[{"ok":true}]"#).unwrap(),
        json!([{"ok":true}])
    );
    assert!(validate_structured(&schema, r#"[{"ok":"true"}]"#).is_err());
    assert_eq!(
        validate_structured(&json!({"type":"integer"}), "7").unwrap(),
        7
    );
}

#[tokio::test]
async fn native_response_body_read_can_be_cancelled_after_headers() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sent_headers, ready) = tokio::sync::oneshot::channel();
    let gateway = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\n\r\n{")
            .await
            .unwrap();
        sent_headers.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    let endpoint = endpoint(&format!("http://{address}"), "fixture");
    let cancel = CancellationToken::new();
    let response = tokio::spawn({
        let cancel = cancel.clone();
        async move {
            generate_native(
                &endpoint,
                None,
                &[NativeInput::Text("question".into())],
                None,
                &cancel,
            )
            .await
        }
    });
    ready.await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    cancel.cancel();
    let result = tokio::time::timeout(std::time::Duration::from_secs(2), response).await;
    gateway.abort();
    assert!(result
        .expect("body read did not stop")
        .unwrap()
        .unwrap_err()
        .contains("取消"));
}
