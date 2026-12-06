//! Host-gated operation planning and authorization acceptance.
//!
//! Loopback-only: the fake gateway records every request it receives so the
//! test can assert the host never reaches the wire without authorization.
use axum::{
    extract::State as AxumState,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use hino_chat_core::{
    chat::AppState, db::Db, magpie_state::MagpieGatewayInput, media_jobs::MediaJobRequest,
};
use serde_json::json;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[derive(Default)]
struct Gateway {
    submissions: AtomicUsize,
    all_support: std::sync::atomic::AtomicBool,
}

async fn submit(AxumState(gateway): AxumState<Arc<Gateway>>) -> StatusCode {
    gateway.submissions.fetch_add(1, Ordering::SeqCst);
    StatusCode::BAD_REQUEST
}

fn router(gateway: Arc<Gateway>) -> Router {
    Router::new()
        .route(
            "/api/hello",
            get(|| async { Json(json!({"name": "magpie", "version": "0.1.5532"})) }),
        )
        .route(
            "/v1/models",
            get(
                |uri: axum::http::Uri, AxumState(gateway): AxumState<Arc<Gateway>>| async move {
                    if uri.query() == Some("kind=all")
                        && !gateway.all_support.load(Ordering::SeqCst)
                    {
                        return (StatusCode::BAD_REQUEST, Json(json!({"error": "no"})));
                    }
                    let mut data = vec![
                        json!({"id": "auto/chat-flash", "display_name": "Chat Flash",
                               "modalities": {"input": ["text"], "output": ["text"]}}),
                        json!({"id": "workbuddy/hunyuan-image-alpha", "kind": "image",
                               "display_name": "Hunyuan",
                               "modalities": {"input": ["text", "image"], "output": ["image"]},
                               "supported_endpoint_types": ["image-generation", "image-edit"]}),
                    ];
                    if uri.query() == Some("kind=chat") {
                        data.truncate(1);
                    }
                    (StatusCode::OK, Json(json!({"data": data})))
                },
            ),
        )
        .route("/v1/images/generations", post(submit))
        .route("/v1/images/edits", post(submit))
        .with_state(gateway)
}

async fn serve(gateway: Arc<Gateway>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router(gateway)).await.unwrap();
    });
    format!("http://{address}")
}

fn save_gateway(state: &AppState, url: &str) {
    state
        .with_db(|db| {
            db.save_magpie_config(MagpieGatewayInput {
                manual_url: Some(url.to_string()),
                gateway_key: None,
            })
        })
        .unwrap();
}

#[tokio::test]
async fn planning_and_authorization_are_bound_to_the_selected_conversation_and_plan() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    save_gateway(&state, &url);
    state.refresh_magpie().await.unwrap();
    let conversation = state.new_conversation("hino", None).unwrap();
    let other = state.new_conversation("hino", None).unwrap();
    let chat = state.select_magpie_model("auto/chat-flash", None).unwrap();
    assert!(state
        .plan_operation(&chat.id, &conversation.id, "image.generate", "灯塔", vec![])
        .is_err());

    let model = "magpie::image::workbuddy/hunyuan-image-alpha";
    let plan = state
        .plan_operation(model, &conversation.id, "image.generate", "灯塔", vec![])
        .unwrap();
    assert_eq!(plan.recipient, url);
    assert_eq!(plan.model_id, "workbuddy/hunyuan-image-alpha");
    assert_eq!(plan.prompt, "灯塔");
    assert!(state.media_plan(&plan.plan_id, &other.id).is_err());
    assert!(state.confirm_media_plan(&plan.plan_id, &other.id).is_err());
    let approval = state
        .confirm_media_plan(&plan.plan_id, &conversation.id)
        .unwrap();
    let other_plan = state
        .plan_operation(model, &conversation.id, "image.generate", "海岛", vec![])
        .unwrap();
    let error = state
        .submit_media_job(MediaJobRequest {
            plan_id: other_plan.plan_id,
            approval,
        })
        .await
        .unwrap_err();
    assert!(error.contains("确认"), "{error}");
    assert_eq!(gateway.submissions.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn revised_gateway_preflight_stops_an_approved_plan_before_posting() {
    let original = Arc::new(Gateway::default());
    let current = Arc::new(Gateway::default());
    for gateway in [&original, &current] {
        gateway.all_support.store(true, Ordering::SeqCst);
    }
    let state = AppState::new(Db::memory());
    let url = serve(original.clone()).await;
    save_gateway(&state, &url);
    state.refresh_magpie().await.unwrap();
    let conversation = state.new_conversation("hino", None).unwrap();
    let plan = state
        .plan_operation(
            "magpie::image::workbuddy/hunyuan-image-alpha",
            &conversation.id,
            "image.generate",
            "合成图",
            vec![],
        )
        .unwrap();
    let approval = state
        .confirm_media_plan(&plan.plan_id, &conversation.id)
        .unwrap();

    let next = serve(current.clone()).await;
    save_gateway(&state, &next);
    state.refresh_magpie().await.unwrap();
    let error = state
        .submit_media_job(MediaJobRequest {
            plan_id: plan.plan_id,
            approval,
        })
        .await
        .unwrap_err();
    assert!(error.contains("连接设置"), "{error}");
    assert_eq!(original.submissions.load(Ordering::SeqCst), 0);
    assert_eq!(current.submissions.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn revoked_attachment_intercepts_submission_before_the_wire() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("chat.sqlite");
    let db = Db::open(&path).unwrap();
    let conversation = db.new_conversation(None).unwrap().id;
    let assistant = db
        .start_turn(&conversation, "claude-code", "留存此前文件。")
        .unwrap()
        .0;
    db.finish(&assistant, "知道了。", "complete", None).unwrap();
    let source = db
        .messages(&conversation, None)
        .unwrap()
        .into_iter()
        .find(|message| message.role == "user")
        .unwrap();
    let attachment_id = hino_chat_core::models::id();
    let storage = temp.path().join("attachments");
    std::fs::create_dir_all(&storage).unwrap();
    let key = format!("{attachment_id}.png");
    let bytes = include_bytes!("../icons/16x16.png");
    std::fs::write(storage.join(&key), bytes).unwrap();
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute(
        "INSERT INTO attachments(id,bot_id,source_message_id,name,media_type,byte_size,storage_key,created_at)
         VALUES(?1,'hino',?2,'合成.png','image/png',?3,?4,0)",
        rusqlite::params![attachment_id, source.id, bytes.len() as i64, key],
    ).unwrap();
    sql.execute(
        "INSERT INTO message_attachments(message_id,attachment_id,position) VALUES(?1,?2,0)",
        rusqlite::params![source.id, attachment_id],
    )
    .unwrap();

    let state = AppState::new(Ok(db));
    save_gateway(&state, &url);
    state.refresh_magpie().await.unwrap();
    let plan = state
        .plan_operation(
            "magpie::image::workbuddy/hunyuan-image-alpha",
            &conversation,
            "image.edit",
            "修改合成图",
            vec![attachment_id],
        )
        .unwrap();
    let approval = state
        .confirm_media_plan(&plan.plan_id, &conversation)
        .unwrap();
    sql.execute(
        "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed)
         VALUES(?1,'hino',0,0) ON CONFLICT(message_id) DO UPDATE SET ai_allowed=0",
        [&source.id],
    )
    .unwrap();

    let error = state
        .submit_media_job(MediaJobRequest {
            plan_id: plan.plan_id,
            approval,
        })
        .await
        .unwrap_err();
    assert!(error.contains("附件"), "{error}");
    assert_eq!(gateway.submissions.load(Ordering::SeqCst), 0);
}
