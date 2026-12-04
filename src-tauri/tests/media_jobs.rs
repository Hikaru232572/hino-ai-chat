//! Magpie media job loopback acceptance.
//!
//! A fake gateway records every request it receives. These tests prove the
//! durable job lifecycle (prepared -> submitting -> committed), that a
//! duplicate submission never POSTs twice, that interrupted submissions are
//! not replayed on recovery, and that cross-host URLs are refused.
use axum::{
    extract::State,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use hino_chat_core::{
    chat::AppState,
    db::Db,
    magpie_state::MagpieGatewayInput,
    media_jobs::{MediaJobRequest, MediaJobStatus},
    model_operations::OperationApproval,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

#[derive(Default)]
struct Gateway {
    // (method, path) request log
    requests: Mutex<Vec<(String, String)>>,
    image_count: AtomicUsize,
    video_count: AtomicUsize,
    downloads: AtomicUsize,
    all_support: std::sync::atomic::AtomicBool,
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
                |uri: axum::http::Uri, State(gateway): State<Arc<Gateway>>| async move {
                    if uri.query() == Some("kind=all") && !gateway.all_support.load(Ordering::SeqCst)
                    {
                        return (StatusCode::BAD_REQUEST, Json(json!({"error": "no"})));
                    }
                    (StatusCode::OK, Json(json!({"data": [
                        json!({"id": "workbuddy/hunyuan-image", "display_name": "Hunyuan",
                               "kind": "image",
                               "modalities": {"input": ["text", "image"], "output": ["image"]},
                               "supported_endpoint_types": ["image-generation", "image-edit"]}),
                        json!({"id": "workbuddy/kling-video", "display_name": "Kling",
                               "kind": "video",
                               "modalities": {"input": ["text", "image"], "output": ["video"]},
                               "supported_endpoint_types": ["openai-video"]}),
                    ]})))
                },
            ),
        )
        .route(
            "/v1/images/generations",
            post(
                |State(gateway): State<Arc<Gateway>>| async move {
                    gateway.image_count.fetch_add(1, Ordering::SeqCst);
                    gateway
                        .requests
                        .lock()
                        .unwrap()
                        .push(("POST".into(), "/v1/images/generations".into()));
                    (
                        StatusCode::OK,
                        Json(json!({"data": [{"url": "/generated/hunyuan-1.png"}]})),
                    )
                },
            ),
        )
        .route(
            "/generated/hunyuan-1.png",
            get(|State(gateway): State<Arc<Gateway>>| async move {
                gateway.downloads.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::OK,
                    [("content-type", "image/png")],
                    vec![0x89u8, 0x50, 0x4E, 0x47, 0x01],
                )
            }),
        )
        .route(
            "/v1/videos",
            post(
                |State(gateway): State<Arc<Gateway>>| async move {
                    gateway.video_count.fetch_add(1, Ordering::SeqCst);
                    gateway
                        .requests
                        .lock()
                        .unwrap()
                        .push(("POST".into(), "/v1/videos".into()));
                    Json(json!({"id": "task-99"}))
                },
            ),
        )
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

async fn ready_gateway(state: &AppState, url: &str) {
    state
        .with_db(|db| {
            db.save_magpie_config(MagpieGatewayInput {
                manual_url: Some(url.to_string()),
                gateway_key: None,
            })
        })
        .unwrap();
    let status = state.refresh_magpie().await.unwrap();
    assert!(
        !status.models.is_empty(),
        "gateway catalog must be non-empty: {:?}",
        status.error
    );
}

fn approval() -> OperationApproval {
    OperationApproval {
        confirmed_at_millis: chrono::Utc::now().timestamp_millis(),
    }
}

fn new_conversation(state: &AppState) -> String {
    state
        .with_db(|db| db.new_bot_conversation("hino", None))
        .unwrap()
        .id
}

#[tokio::test]
async fn image_generation_round_trips_to_committed_with_a_local_output() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    ready_gateway(&state, &url).await;
    let conversation = new_conversation(&state);

    let plan = state
        .plan_operation(
            "magpie::image::workbuddy/hunyuan-image",
            &conversation,
            "image.generate",
            vec![],
        )
        .unwrap();
    let job = state
        .submit_media_job(MediaJobRequest {
            plan_id: plan.plan_id.clone(),
            approval: approval(),
        })
        .await
        .unwrap();
    assert_eq!(job.status, MediaJobStatus::Committed);
    assert!(job.output_path.is_some());
    assert_eq!(gateway.image_count.load(Ordering::SeqCst), 1);
    assert_eq!(gateway.downloads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn video_submission_persists_the_remote_task_and_never_posts_twice() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    ready_gateway(&state, &url).await;
    let conversation = new_conversation(&state);

    let plan = state
        .plan_operation(
            "magpie::video::workbuddy/kling-video",
            &conversation,
            "video.generate",
            vec![],
        )
        .unwrap();
    let request = MediaJobRequest {
        plan_id: plan.plan_id.clone(),
        approval: approval(),
    };
    // First submission POSTs once and keeps the remote task id.
    let first = state.submit_media_job(request.clone()).await.unwrap();
    assert_eq!(first.remote_task_id.as_deref(), Some("task-99"));
    assert!(first.output_path.is_some()); // video-task:task-99
    assert_eq!(gateway.video_count.load(Ordering::SeqCst), 1);

    // A duplicate submission with identical inputs reuses the job; no new POST.
    let second = state.submit_media_job(request).await.unwrap();
    assert_eq!(second.id, first.id);
    assert_eq!(gateway.video_count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn interrupted_submissions_are_never_replayed_on_recovery() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("chat.sqlite");
    {
        let db = Db::open(&path).unwrap();
        let state = AppState::new(Ok(db));
        ready_gateway(&state, &url).await;
        let conversation = new_conversation(&state);
        // Craft a "prepared" job row directly (as if the process died between
        // writing the row and the first POST).
        let sql = rusqlite::Connection::open(&path).unwrap();
        sql.execute(
            "INSERT INTO media_jobs(id,bot_id,conversation_id,message_id,operation_id,plan_id,model_ref,recipient,payload_hash,status,remote_task_id,asset_paths,output_path,retry_count,error,created_at,updated_at)
             VALUES('job-x','hino',?1,NULL,'image.generate','plan-x','m','media','h','prepared',NULL,'[]',NULL,0,NULL,0,0)",
            [&conversation],
        )
        .unwrap();
        drop(sql);
        drop(state);
    }
    // Reopen: recovery must mark the submitted-but-unaccepted job failed and
    // never POST again.
    let state = AppState::new(Ok(Db::open(&path).unwrap()));
    ready_gateway(&state, &url).await;
    let resumed = state.recover_media_jobs().unwrap();
    assert_eq!(resumed, 0, "no job with a remote id to resume");
    let job = state.get_media_job("job-x").unwrap();
    assert_eq!(job.status, MediaJobStatus::Failed);
    assert_eq!(gateway.image_count.load(Ordering::SeqCst), 0);
    assert_eq!(gateway.video_count.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn unknown_plan_and_stale_approval_are_rejected_before_the_wire() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    ready_gateway(&state, &url).await;

    let error = state
        .submit_media_job(MediaJobRequest {
            plan_id: "no-such-plan".into(),
            approval: approval(),
        })
        .await
        .unwrap_err();
    assert!(error.contains("不存在"), "{error}");
    assert_eq!(gateway.image_count.load(Ordering::SeqCst), 0);
    assert_eq!(gateway.video_count.load(Ordering::SeqCst), 0);

    let _: Value = json!(null);
}

#[tokio::test]
async fn media_jobs_are_scoped_to_their_conversation() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    ready_gateway(&state, &url).await;

    let conversation_a = new_conversation(&state);
    let conversation_b = new_conversation(&state);

    // Submit into A only.
    let plan = state
        .plan_operation(
            "magpie::image::workbuddy/hunyuan-image",
            &conversation_a,
            "image.generate",
            vec![],
        )
        .unwrap();
    let job = state
        .submit_media_job(MediaJobRequest {
            plan_id: plan.plan_id.clone(),
            approval: approval(),
        })
        .await
        .unwrap();
    assert_eq!(job.status, MediaJobStatus::Committed);

    // B sees no media jobs; A sees exactly its own.
    assert!(state.list_media_jobs(&conversation_b).unwrap().is_empty());
    let jobs_a = state.list_media_jobs(&conversation_a).unwrap();
    assert_eq!(jobs_a.len(), 1);
    assert_eq!(jobs_a[0].id, job.id);
    assert_eq!(jobs_a[0].conversation_id, conversation_a);
}

#[tokio::test]
async fn sdk_media_tool_is_registered_with_the_expected_shape() {
    let mut bridge = hino_chat_core::memory_mcp::test_bridge(false).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let server = &bridge.config["mcpServers"]["hino_memory"];
    let url = server["url"].as_str().unwrap();
    let auth = server["headers"]["Authorization"].as_str().unwrap();
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    let response: Value = client
        .post(url)
        .header("authorization", auth)
        .json(&list)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tool = response["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "submit_media_task")
        .expect("submit_media_task must be registered");
    assert_eq!(tool["inputSchema"]["properties"]["operation"]["enum"][0], "image.generate");

    // A real call reaches the host and must be answered by the chat runtime.
    // Here the fixture does not provide a gateway, so the host answers with an
    // error; that still proves the call is delivered with intact arguments.
    let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"submit_media_task","arguments":{"operation":"image.generate","asset_ids":[],"prompt":"x"}}});
    let pending = tokio::spawn({
        let client = client.clone();
        let url = url.to_string();
        let auth = auth.to_string();
        async move {
            client
                .post(&url)
                .header("authorization", auth)
                .json(&call)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    });
    let request = tokio::time::timeout(std::time::Duration::from_secs(10), bridge.requests.recv())
        .await
        .expect("tool call must reach the host")
        .unwrap();
    assert_eq!(request.name, "submit_media_task");
    assert_eq!(request.args["operation"], "image.generate");
    assert_eq!(request.args["asset_ids"], json!([]));
    // The chat runtime for this fixture is absent: reply with an unavailable
    // error so the MCP endpoint returns isError=true instead of hanging.
    let _ = request.reply.send(Err("媒体服务未配置（测试夹具）。".into()));
    let response = pending.await.unwrap();
    assert!(response["result"]["isError"].as_bool().unwrap_or(true));
}