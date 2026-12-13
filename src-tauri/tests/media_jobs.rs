//! The gateway is always a synthetic loopback fixture.
use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use hino_chat_core::{
    chat::{send_events, AppState},
    db::Db,
    magpie_state::MagpieGatewayInput,
    media_jobs::{MediaJobRequest, MediaJobStatus},
    models::AgentModelInput,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
use tokio::sync::Notify;

const IMAGE_MODEL: &str = "magpie::image::workbuddy/hunyuan-image";
const VIDEO_MODEL: &str = "magpie::video::workbuddy/kling-video";
const PNG: &[u8] = include_bytes!("../icons/16x16.png");
const MP4: &[u8] = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom";

async fn chat_model(Json(body): Json<Value>) -> impl axum::response::IntoResponse {
    let tool = "mcp__hino_memory__submit_media_task";
    let messages = body["messages"].as_array().unwrap();
    let tool_finished = messages.iter().any(|message| {
        message["content"].as_array().is_some_and(|parts| parts.iter().any(|part| {
            part["type"] == "tool_result" && part["tool_use_id"] == "toolu_media_fixture"
        }))
    });
    let (block, delta, reason) = if !tool_finished && body["tools"].as_array()
        .is_some_and(|tools| tools.iter().any(|entry| entry["name"] == tool))
    {
        let video = messages.iter().any(|message| {
            message["role"] == "user" && message["content"].to_string().contains("短视频")
        });
        let action = if video { "video.generate" } else { "image.generate" };
        (
            json!({"type":"tool_use","id":"toolu_media_fixture","name":tool,"input":{}}),
            json!({"type":"input_json_delta","partial_json":json!({"operation":action,"prompt":"合成蓝色圆形","asset_ids":[]}).to_string()}),
            "tool_use",
        )
    } else {
        (json!({"type":"text","text":""}), json!({"type":"text_delta","text":"合成测试回复。"}), "end_turn")
    };
    let mut stream = String::new();
    for (kind, event) in [
        ("message_start", json!({"type":"message_start","message":{"id":"msg_media_fixture","type":"message","role":"assistant","model":"preview-chat","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":20,"output_tokens":1}}})),
        ("content_block_start", json!({"type":"content_block_start","index":0,"content_block":block})),
        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":delta})),
        ("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ("message_delta", json!({"type":"message_delta","delta":{"stop_reason":reason,"stop_sequence":null},"usage":{"output_tokens":20}})),
        ("message_stop", json!({"type":"message_stop"})),
    ] {
        stream.push_str(&format!("event: {kind}\ndata: {event}\n\n"));
    }
    ([(header::CONTENT_TYPE, "text/event-stream")], stream)
}

#[derive(Default)]
struct Gateway {
    image_requests: Mutex<Vec<Value>>,
    edit_requests: Mutex<Vec<(HeaderMap, Bytes)>>,
    videos: AtomicUsize,
    polls: AtomicUsize,
    downloads: AtomicUsize,
    reject_result: AtomicBool,
    invalid_content: AtomicBool,
    prefer_inline: AtomicBool,
    hold_video: AtomicBool,
    hold_image: AtomicBool,
    received_status: Notify,
    received_image: Notify,
    release_status: Notify,
    release_image: Notify,
}

async fn serve(gateway: Arc<Gateway>) -> String {
    let router = Router::new()
        .route("/v1/messages", post(chat_model))
        .route("/v1/messages/count_tokens", post(|| async { Json(json!({"input_tokens":20})) }))
        .route("/api/hello", get(|| async { Json(json!({"name":"magpie","version":"0.1.5532"})) }))
        .route("/v1/models", get(|| async {
            Json(json!({"data":[
                {"id":"workbuddy/hunyuan-image","display_name":"Hunyuan","kind":"image",
                 "modalities":{"input":["text","image"],"output":["image"]},
                 "supported_endpoint_types":["image-generation","image-edit"]},
                {"id":"workbuddy/kling-video","display_name":"Kling","kind":"video",
                 "modalities":{"input":["text","image"],"output":["video"]},
                 "supported_endpoint_types":["openai-video"]},
                {"id":"auto/chat","display_name":"Chat","modalities":{"input":["text"],"output":["text"]}}
            ]}))
        }))
        .route("/v1/images/generations", post(|State(gateway): State<Arc<Gateway>>, Json(body): Json<Value>| async move {
            let inline = body["response_format"] == "b64_json";
            gateway.image_requests.lock().unwrap().push(body);
            if gateway.hold_image.load(Ordering::SeqCst) {
                gateway.received_image.notify_one();
                gateway.release_image.notified().await;
            }
            if gateway.reject_result.load(Ordering::SeqCst) {
                return (StatusCode::BAD_GATEWAY, Json(json!({})));
            }
            if gateway.prefer_inline.load(Ordering::SeqCst) {
                return if inline {
                    (StatusCode::OK, Json(json!({"data":[{"b64_json":STANDARD.encode(PNG),"mime_type":"image/png"}]})))
                } else {
                    (StatusCode::OK, Json(json!({"data":[{"url":"https://storage.example.test/fixture.png"}]})))
                };
            }
            (StatusCode::OK, Json(json!({"data":[{"url":"/generated/photo"}]})))
        }))
        .route("/v1/images/edits", post(|State(gateway): State<Arc<Gateway>>, headers: HeaderMap, bytes: Bytes| async move {
            gateway.edit_requests.lock().unwrap().push((headers, bytes));
            Json(json!({"data":[{"url":"/generated/photo"}]}))
        }))
        .route("/generated/photo", get(|State(gateway): State<Arc<Gateway>>| async move {
            gateway.downloads.fetch_add(1, Ordering::SeqCst);
            let bytes = if gateway.invalid_content.load(Ordering::SeqCst) { b"invalid".as_slice() } else { PNG };
            ([(header::CONTENT_TYPE, "image/png")], bytes)
        }))
        .route("/v1/videos", post(|State(gateway): State<Arc<Gateway>>| async move {
            gateway.videos.fetch_add(1, Ordering::SeqCst);
            Json(json!({"id":"task-99"}))
        }))
        .route("/v1/videos/task-99", get(|State(gateway): State<Arc<Gateway>>| async move {
            gateway.polls.fetch_add(1, Ordering::SeqCst);
            if gateway.hold_video.load(Ordering::SeqCst) {
                gateway.received_status.notify_one();
                gateway.release_status.notified().await;
            }
            Json(json!({"id":"task-99","status":"completed"}))
        }))
        .route("/v1/videos/task-99/content", get(|State(gateway): State<Arc<Gateway>>| async move {
            gateway.downloads.fetch_add(1, Ordering::SeqCst);
            ([(header::CONTENT_TYPE, "video/mp4")], MP4)
        }))
        .with_state(gateway);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

#[tokio::test]
async fn chat_media_requires_one_host_confirmation_before_submitting() {
    let gateway = Arc::new(Gateway::default());
    let url = serve(gateway.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let db = Db::open(&tmp.path().join("chat.sqlite")).unwrap();
    let chat = db.save_agent_model(AgentModelInput {
        profile: Default::default(),
        id: None, name: "Synthetic chat".into(), provider: "custom".into(),
        base_url: format!("{url}/v1"), model_id: "preview-chat".into(), api_key: None,
    }).unwrap();
    db.activate_agent_model(&chat.id).unwrap();
    let state = AppState::new(Ok(db));
    ready(&state, &url).await;
    for (prompt, expected, allow) in [
        ("画一个蓝色圆形", "image.generate", false),
        ("画一个蓝色圆形", "image.generate", true),
        ("生成一个蓝色圆形短视频", "video.generate", true),
    ] {
        let conversation = state.new_conversation_with_agent("hino", None, None, Some("agent_task")).unwrap().id;
        let before_images = gateway.image_requests.lock().unwrap().len();
        let before_videos = gateway.videos.load(Ordering::SeqCst);
        let mut permissions = 0;
        let mut finished = None;
        let mut terminal = None;
        tokio::time::timeout(std::time::Duration::from_secs(35), send_events(
            &state, &conversation, "claude-code", prompt, None,
            &mut |event| {
                if let Some(permission) = event.permission {
                    permissions += 1;
                    let action = serde_json::to_value(&permission).unwrap();
                    assert_eq!(action["action"]["kind"], "media_task");
                    assert_eq!(action["action"]["plan"]["operationId"], expected);
                    assert_eq!(gateway.image_requests.lock().unwrap().len(), before_images);
                    assert_eq!(gateway.videos.load(Ordering::SeqCst), before_videos);
                    state.resolve_tool_permission(&event.request_id, &permission.id, allow, None, None)?;
                }
                if event.kind == "finished" {
                    finished = Some(event.message_id);
                    terminal = Some((event.status, event.error));
                }
                Ok(())
            },
            |_, _| async { reqwest::Client::builder().no_proxy().build().map_err(|error| error.to_string()) },
        )).await.unwrap().unwrap();
        assert_eq!(permissions, 1, "{prompt}: {terminal:?}");
        let jobs = state.list_media_jobs(&conversation).unwrap();
        if allow {
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].message_id, finished);
            if expected == "video.generate" {
                assert_eq!(gateway.videos.load(Ordering::SeqCst), before_videos + 1);
                let committed = state.poll_media_job(&jobs[0].id).await.unwrap();
                assert_eq!(committed.status, MediaJobStatus::Committed);
            } else {
                assert_eq!(gateway.image_requests.lock().unwrap().len(), before_images + 1);
                assert_eq!(jobs[0].status, MediaJobStatus::Committed);
            }
        } else {
            assert!(jobs.is_empty());
            assert_eq!(gateway.image_requests.lock().unwrap().len(), before_images);
        }
    }
}

fn direct_image_model(db: &Db, url: &str, image_gen: bool) -> String {
    let mut profile = hino_chat_core::models::AgentModelProfile::default();
    profile.auth_mode = "bearer".into();
    profile.capabilities.image_gen = image_gen;
    db.save_agent_model(AgentModelInput {
        profile, id: None, name: "Fixture".into(), provider: "custom".into(),
        base_url: format!("{url}/v1"), model_id: "preview-chat".into(), api_key: Some("test-direct-key".into()),
    }).unwrap().id
}

fn assert_direct_auth(headers: &HeaderMap) {
    assert_eq!(headers["authorization"], "Bearer test-direct-key");
    assert!(!headers.contains_key("x-api-key"));
}

#[tokio::test]
async fn direct_generation_requires_approval_and_publishes_live_artifact() {
    let calls = Arc::new(AtomicUsize::new(0));
    let sent = calls.clone();
    let router = Router::new()
        .route("/v1/messages", post(chat_model))
        .route("/v1/messages/count_tokens", post(|| async { Json(json!({"input_tokens":20})) }))
        .route("/v1/images/generations", post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_direct_auth(&headers);
            assert_eq!(body["model"], "preview-chat");
            assert_eq!(body["prompt"], "合成蓝色圆形");
            sent.fetch_add(1, Ordering::SeqCst);
            Json(json!({"data":[{"b64_json":STANDARD.encode(PNG)}]}))
        }));
    let url = serve_router(router).await;
    let temp = tempfile::tempdir().unwrap();
    let db = Db::open(&temp.path().join("chat.sqlite")).unwrap();
    let entry = direct_image_model(&db, &url, true);
    let state = AppState::new(Ok(db));
    let conversation = state.new_conversation_with_agent("hino", None, None, Some("agent_task")).unwrap().id;
    assert_eq!(
        state.select_media_operation_model(&conversation, "image.generate", None).await.unwrap(),
        format!("direct::{entry}")
    );

    let mut approved = false;
    let mut artifact = None;
    let mut block = None;
    tokio::time::timeout(std::time::Duration::from_secs(35), send_events(
        &state, &conversation, "claude-code", "画一个蓝色圆形", None,
        &mut |event| {
            if let Some(permission) = event.permission {
                assert!(!approved);
                assert_eq!(calls.load(Ordering::SeqCst), 0);
                let action = serde_json::to_value(&permission).unwrap();
                let plan = &action["action"]["plan"];
                assert_eq!(plan["recipient"], format!("{url}/v1/images/generations"));
                assert_eq!(plan["modelId"], "preview-chat");
                assert_eq!(plan["prompt"], "合成蓝色圆形");
                assert_eq!(plan["approvedAssets"], json!([]));
                state.resolve_tool_permission(&event.request_id, &permission.id, true, None, None)?;
                approved = true;
            }
            if event.artifact.is_some() { artifact = event.artifact; }
            if let Some(value) = event.block {
                if value.kind == "artifact_ref" { block = Some(value); }
            }
            if event.kind == "finished" { assert!(artifact.is_some() && block.is_some()); }
            Ok(())
        },
        |_, _| async { reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string()) },
    )).await.unwrap().unwrap();
    assert!(approved);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let job = state.list_media_jobs(&conversation).unwrap().remove(0);
    assert_eq!(job.status, MediaJobStatus::Committed);
    assert_eq!(std::fs::read(state.media_output_path(&conversation, &job.id).unwrap()).unwrap(), PNG);
    let artifact = artifact.unwrap();
    let block = block.unwrap();
    assert_eq!(block.payload["mediaJobId"], job.id);
    assert_eq!(block.payload["artifactId"], artifact.id);
    state.with_db(|db| {
        assert_eq!(db.list_artifacts(&conversation)?.len(), 1);
        let messages = db.messages(&conversation, None)?;
        assert_eq!(messages.iter().flat_map(|m| &m.blocks).filter(|b| b.id == block.id).count(), 1);
        Ok(())
    }).unwrap();
}

async fn serve_router(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

#[tokio::test]
async fn direct_image_edit_checks_account_identity_and_previews_only_authorized_output() {
    let router = Router::new()
        .route("/v1/images/edits", post(|headers: HeaderMap, bytes: Bytes| async move {
            assert_direct_auth(&headers);
            assert!(headers[header::CONTENT_TYPE].to_str().unwrap().starts_with("multipart/form-data; boundary="));
            assert!(bytes.windows(PNG.len()).any(|part| part == PNG));
            assert!(bytes.windows(b"change background".len()).any(|part| part == b"change background"));
            Json(json!({"data":[{"url":"/image.png"}]}))
        }))
        .route("/image.png", get(|headers: HeaderMap| async move {
            assert!(!headers.contains_key("authorization") && !headers.contains_key("x-api-key"));
            ([(header::CONTENT_TYPE, "image/png")], PNG)
        }));
    let url = serve_router(router).await;
    let temp = tempfile::tempdir().unwrap();
    let db = Db::open(&temp.path().join("chat.sqlite")).unwrap();
    let entry = direct_image_model(&db, &url, true);
    let conversation = db.new_conversation(None).unwrap().id;
    let (asset, source) = seed_edit_asset(&db, temp.path(), &conversation);
    let state = AppState::new(Ok(db));
    let model = format!("direct::{entry}");
    let plan = state.plan_operation(&model, &conversation, "image.edit", "change background", vec![asset.clone()]).unwrap();
    let approval = state.confirm_media_plan(&plan.plan_id, &conversation).unwrap();
    assert_eq!(plan.approved_assets[0].asset_id, asset);
    let job = state.submit_media_job(MediaJobRequest { plan_id: plan.plan_id, approval }).await.unwrap();
    assert_eq!(job.status, MediaJobStatus::Committed, "{:?}", job.error);
    state.with_db(|db| {
        let artifact = &db.list_artifacts(&conversation)?[0];
        assert_eq!(std::fs::read(db.resolve_artifact_path(artifact)?).unwrap(), PNG);
        db.conn().execute(
            "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed)
             VALUES(?1,'hino',0,0) ON CONFLICT(message_id) DO UPDATE SET ai_allowed=0",
            [&source],
        ).unwrap();
        assert!(db.resolve_artifact_path(artifact).is_err());
        Ok(())
    }).unwrap();

    let pending = request(&state, &conversation, &model, "image.generate", "old account");
    state.with_db(|db| {
        let other = direct_image_model(db, &url, true);
        db.set_conversation_agent_model(&conversation, &other)
    }).unwrap();
    assert!(state.submit_media_job(pending).await.unwrap_err().contains("变化"));
}

#[tokio::test]
async fn unavailable_media_reports_capabilities_without_discovering_magpie() {
    let db = Db::memory().unwrap();
    let entry = direct_image_model(&db, "http://127.0.0.1:9", false);
    let conversation = db.new_conversation(None).unwrap().id;
    let state = AppState::new(Ok(db));
    let error = state.select_media_operation_model(&conversation, "image.generate", None).await.unwrap_err();
    assert!(error.contains("未开启图像生成能力") && error.contains("模型与网关"));
    assert_eq!(state.magpie_status().unwrap().state, hino_chat_core::magpie::ConnectionState::Unchecked);
    assert!(state.plan_operation(&format!("direct::{entry}"), &conversation, "image.generate", "fixture", vec![]).is_err());
}

async fn ready(state: &AppState, url: &str) {
    state
        .with_db(|db| {
            db.save_magpie_config(MagpieGatewayInput {
                manual_url: Some(url.to_string()),
                gateway_key: None,
            })
        })
        .unwrap();
    let status = state.refresh_magpie().await.unwrap();
    assert!(!status.models.is_empty(), "{:?}", status.error);
}

fn new_conversation(state: &AppState) -> String {
    state.new_conversation("hino", None).unwrap().id
}

fn request(
    state: &AppState,
    conversation: &str,
    model: &str,
    operation: &str,
    prompt: &str,
) -> MediaJobRequest {
    let plan = state
        .plan_operation(model, conversation, operation, prompt, vec![])
        .unwrap();
    let approval = state
        .confirm_media_plan(&plan.plan_id, conversation)
        .unwrap();
    MediaJobRequest {
        plan_id: plan.plan_id,
        approval,
    }
}

#[tokio::test]
async fn image_generation_posts_approved_intent_and_saves_the_validated_bytes() {
    let gateway = Arc::new(Gateway::default());
    let state = AppState::new(Db::memory());
    ready(&state, &serve(gateway.clone()).await).await;
    let conversation = new_conversation(&state);
    let job = state
        .submit_media_job(request(
            &state,
            &conversation,
            IMAGE_MODEL,
            "image.generate",
            "红色灯塔",
        ))
        .await
        .unwrap();

    assert_eq!(job.status, MediaJobStatus::Committed);
    assert!(job.approved_at_millis > 0);
    let path = state.media_output_path(&conversation, &job.id).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), PNG);
    let calls = gateway.image_requests.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["prompt"], "红色灯塔");
    assert_eq!(calls[0]["model"], "workbuddy/hunyuan-image");
    assert_eq!(gateway.downloads.load(Ordering::SeqCst), 1);
    assert!(state
        .media_output_path(&new_conversation(&state), &job.id)
        .is_err());
}

#[tokio::test]
async fn image_result_is_requested_inline_so_hino_needs_no_cdn_request() {
    let gateway = Arc::new(Gateway::default());
    gateway.prefer_inline.store(true, Ordering::SeqCst);
    let state = AppState::new(Db::memory());
    ready(&state, &serve(gateway.clone()).await).await;
    let conversation = new_conversation(&state);
    let job = state.submit_media_job(request(
        &state, &conversation, IMAGE_MODEL, "image.generate", "synthetic blue circle",
    )).await.unwrap();
    assert_eq!(job.status, MediaJobStatus::Committed);
    assert_eq!(std::fs::read(state.media_output_path(&conversation, &job.id).unwrap()).unwrap(), PNG);
    assert_eq!(gateway.image_requests.lock().unwrap().len(), 1);
    assert_eq!(gateway.downloads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn video_submission_persists_the_remote_task_and_never_posts_twice() {
    let gateway = Arc::new(Gateway::default());
    let url = serve(gateway.clone()).await;
    let temp = tempfile::tempdir().unwrap();
    let db_path = temp.path().join("chat.sqlite");
    let state = AppState::new(Db::open(&db_path));
    ready(&state, &url).await;
    let conversation = new_conversation(&state);
    let media_request = request(&state, &conversation, VIDEO_MODEL, "video.generate", "云起");
    let duplicate = MediaJobRequest {
        plan_id: media_request.plan_id.clone(),
        approval: media_request.approval.clone(),
    };

    let (first, second) = tokio::join!(
        state.submit_media_job(media_request),
        state.submit_media_job(duplicate)
    );
    let first = first.unwrap();
    assert_eq!(first.id, second.unwrap().id);
    assert_eq!(first.status, MediaJobStatus::Accepted);
    assert_eq!(first.remote_task_id.as_deref(), Some("task-99"));
    assert_eq!(first.output_path, None);
    assert_eq!(gateway.videos.load(Ordering::SeqCst), 1);
    drop(state);

    let reopened = AppState::new(Db::open(&db_path));
    assert_eq!(reopened.recover_media_jobs().unwrap(), 1);
    let done = reopened.poll_media_job(&first.id).await.unwrap();
    assert_eq!(done.status, MediaJobStatus::Committed);
    assert_eq!(
        std::fs::read(reopened.media_output_path(&conversation, &done.id).unwrap()).unwrap(),
        MP4
    );
    assert_eq!(gateway.videos.load(Ordering::SeqCst), 1);
    assert_eq!(gateway.polls.load(Ordering::SeqCst), 1);
    assert_eq!(gateway.downloads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn separate_plans_can_generate_twice_in_the_same_conversation() {
    let gateway = Arc::new(Gateway::default());
    let state = AppState::new(Db::memory());
    ready(&state, &serve(gateway.clone()).await).await;
    let conversation = new_conversation(&state);
    for prompt in ["红色灯塔", "蓝色灯塔"] {
        let job = state
            .submit_media_job(request(
                &state,
                &conversation,
                IMAGE_MODEL,
                "image.generate",
                prompt,
            ))
            .await
            .unwrap();
        assert_eq!(job.status, MediaJobStatus::Committed);
    }
    let calls = gateway.image_requests.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1]["prompt"], "蓝色灯塔");
}

#[tokio::test]
async fn malformed_download_never_becomes_an_artifact() {
    let gateway = Arc::new(Gateway::default());
    gateway.invalid_content.store(true, Ordering::SeqCst);
    let state = AppState::new(Db::memory());
    ready(&state, &serve(gateway.clone()).await).await;
    let conversation = new_conversation(&state);
    let job = state
        .submit_media_job(request(
            &state,
            &conversation,
            IMAGE_MODEL,
            "image.generate",
            "雨燕",
        ))
        .await
        .unwrap();
    assert_eq!(job.status, MediaJobStatus::Failed);
    assert_eq!(job.output_path, None);
    assert!(state.media_output_path(&conversation, &job.id).is_err());
    assert_eq!(gateway.downloads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn disrupted_submission_is_unknown_and_the_same_plan_cannot_repost() {
    let gateway = Arc::new(Gateway::default());
    gateway.reject_result.store(true, Ordering::SeqCst);
    let state = AppState::new(Db::memory());
    ready(&state, &serve(gateway.clone()).await).await;
    let conversation = new_conversation(&state);
    let media_request = request(&state, &conversation, IMAGE_MODEL, "image.generate", "月桂");
    let duplicate = MediaJobRequest {
        plan_id: media_request.plan_id.clone(),
        approval: media_request.approval.clone(),
    };
    let unknown = state.submit_media_job(media_request).await.unwrap();
    assert_eq!(unknown.status, MediaJobStatus::SubmissionUnknown);
    let repeated = state.submit_media_job(duplicate).await.unwrap();
    assert_eq!(repeated.id, unknown.id);
    assert_eq!(gateway.image_requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn interrupted_submissions_are_never_replayed_on_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("chat.sqlite");
    let state = AppState::new(Db::open(&path));
    let conversation = new_conversation(&state);
    let sql = rusqlite::Connection::open(&path).unwrap();
    for (id, status) in [("prepared", "prepared"), ("started", "submitting")] {
        sql.execute(
            "INSERT INTO media_jobs(id,bot_id,conversation_id,operation_id,plan_id,model_ref,recipient,payload_hash,status,created_at,updated_at)
             VALUES(?1,'hino',?2,'image.generate',?1,'m','media','h',?3,0,0)",
            rusqlite::params![id, &conversation, status],
        ).unwrap();
    }
    drop(sql);
    drop(state);
    let reopened = AppState::new(Db::open(&path));
    assert_eq!(reopened.recover_media_jobs().unwrap(), 0);
    assert_eq!(
        reopened.get_media_job("prepared").unwrap().status,
        MediaJobStatus::Failed
    );
    assert_eq!(
        reopened.get_media_job("started").unwrap().status,
        MediaJobStatus::SubmissionUnknown
    );
}

#[tokio::test]
async fn switching_gateways_blocks_polling_the_original_remote_task() {
    let original = Arc::new(Gateway::default());
    let current = Arc::new(Gateway::default());
    let state = AppState::new(Db::memory());
    ready(&state, &serve(original.clone()).await).await;
    let conversation = new_conversation(&state);
    let job = state
        .submit_media_job(request(
            &state,
            &conversation,
            VIDEO_MODEL,
            "video.generate",
            "红蜻蜓",
        ))
        .await
        .unwrap();
    ready(&state, &serve(current.clone()).await).await;

    assert_eq!(
        state.poll_media_job(&job.id).await.unwrap().status,
        MediaJobStatus::Revoked
    );
    assert_eq!(original.polls.load(Ordering::SeqCst), 0);
    assert_eq!(current.polls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn changing_gateway_while_submitting_blocks_result_download() {
    let original = Arc::new(Gateway::default());
    original.hold_image.store(true, Ordering::SeqCst);
    let current = Arc::new(Gateway::default());
    let state = Arc::new(AppState::new(Db::memory()));
    ready(&state, &serve(original.clone()).await).await;
    let conversation = new_conversation(&state);
    let media_request = request(&state, &conversation, IMAGE_MODEL, "image.generate", "日出");
    let submission = tokio::spawn({
        let state = state.clone();
        async move { state.submit_media_job(media_request).await.unwrap() }
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        original.received_image.notified(),
    )
    .await
    .unwrap();
    ready(&state, &serve(current.clone()).await).await;
    original.release_image.notify_one();

    let result = submission.await.unwrap();
    assert_eq!(result.status, MediaJobStatus::SubmissionUnknown);
    assert_eq!(result.output_path, None);
    assert_eq!(original.downloads.load(Ordering::SeqCst), 0);
    assert_eq!(current.downloads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn local_stop_during_poll_keeps_the_stop_and_prevents_download() {
    let gateway = Arc::new(Gateway::default());
    gateway.hold_video.store(true, Ordering::SeqCst);
    let state = Arc::new(AppState::new(Db::memory()));
    ready(&state, &serve(gateway.clone()).await).await;
    let conversation = new_conversation(&state);
    let job = state
        .submit_media_job(request(
            &state,
            &conversation,
            VIDEO_MODEL,
            "video.generate",
            "红蜻蜓",
        ))
        .await
        .unwrap();
    let polling = tokio::spawn({
        let state = state.clone();
        let id = job.id.clone();
        async move { state.poll_media_job(&id).await.unwrap() }
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        gateway.received_status.notified(),
    )
    .await
    .unwrap();
    assert_eq!(
        state.stop_media_job(&job.id).unwrap().status,
        MediaJobStatus::StoppedLocally
    );
    gateway.release_status.notify_one();
    assert_eq!(
        polling.await.unwrap().status,
        MediaJobStatus::StoppedLocally
    );
    assert_eq!(
        state.poll_media_job(&job.id).await.unwrap().status,
        MediaJobStatus::StoppedLocally
    );
    assert_eq!(gateway.downloads.load(Ordering::SeqCst), 0);
}

fn seed_edit_asset(db: &Db, root: &std::path::Path, conversation: &str) -> (String, String) {
    let assistant = db
        .start_turn(conversation, "claude-code", "准备图片。")
        .unwrap()
        .0;
    db.finish(&assistant, "已准备。", "complete", None).unwrap();
    let source = db
        .messages(conversation, None)
        .unwrap()
        .into_iter()
        .find(|message| message.role == "user")
        .unwrap();
    let asset = hino_chat_core::models::id();
    let storage = root.join("attachments");
    std::fs::create_dir_all(&storage).unwrap();
    let filename = format!("{asset}.png");
    std::fs::write(storage.join(&filename), PNG).unwrap();
    let sql = db.conn();
    sql.execute(
        "INSERT INTO attachments(id,bot_id,source_message_id,name,media_type,byte_size,storage_key,created_at)
         VALUES(?1,'hino',?2,'原图.png','image/png',?3,?4,0)",
        rusqlite::params![&asset, &source.id, PNG.len() as i64, filename],
    ).unwrap();
    sql.execute(
        "INSERT INTO message_attachments(message_id,attachment_id,position) VALUES(?1,?2,0)",
        rusqlite::params![&source.id, &asset],
    )
    .unwrap();
    (asset, source.id)
}

#[tokio::test]
async fn image_edit_uploads_the_original_approved_image_bytes() {
    let gateway = Arc::new(Gateway::default());
    let temp = tempfile::tempdir().unwrap();
    let db_path = temp.path().join("chat.sqlite");
    let db = Db::open(&db_path).unwrap();
    let conversation = db.new_conversation(None).unwrap().id;
    let (asset, source) = seed_edit_asset(&db, temp.path(), &conversation);
    let sql = rusqlite::Connection::open(&db_path).unwrap();
    let state = AppState::new(Ok(db));
    ready(&state, &serve(gateway.clone()).await).await;

    let plan = state
        .plan_operation(
            IMAGE_MODEL,
            &conversation,
            "image.edit",
            "更换背景",
            vec![asset],
        )
        .unwrap();
    let approval = state
        .confirm_media_plan(&plan.plan_id, &conversation)
        .unwrap();
    let job = state
        .submit_media_job(MediaJobRequest {
            plan_id: plan.plan_id,
            approval,
        })
        .await
        .unwrap();
    assert_eq!(job.status, MediaJobStatus::Committed);
    {
        let edits = gateway.edit_requests.lock().unwrap();
        let (headers, body) = &edits[0];
        assert!(headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("multipart/form-data; boundary="));
        assert!(body.windows(PNG.len()).any(|window| window == PNG));
        assert!(body
            .windows("更换背景".len())
            .any(|window| window == "更换背景".as_bytes()));
    }
    sql.execute(
        "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed)
         VALUES(?1,'hino',0,0) ON CONFLICT(message_id) DO UPDATE SET ai_allowed=0",
        [&source],
    )
    .unwrap();
    assert!(state.media_output_path(&conversation, &job.id).is_err());
    assert_eq!(
        state.list_media_jobs(&conversation).unwrap()[0].status,
        MediaJobStatus::Revoked
    );
}
