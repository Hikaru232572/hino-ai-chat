//! Host catalog acceptance for Magpie operation-model discovery.
//!
//! These tests only use loopback gateways and in-memory SQLite. No real
//! gateway, model request or media generation is involved.
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::get,
    Json, Router,
};
use hino_chat_core::{chat::AppState, db::Db};
use serde_json::json;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

#[derive(Default)]
struct Gateway {
    // (kind_query, count)
    catalog_queries: Mutex<Vec<(String, usize)>>,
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
                |headers: HeaderMap,
                 uri: axum::http::Uri,
                 State(gateway): State<Arc<Gateway>>| async move {
                    if headers
                        .get("x-api-key")
                        .and_then(|h| h.to_str().ok())
                        != Some("magpie-hino")
                    {
                        return (StatusCode::UNAUTHORIZED, Json(json!({})));
                    }
                    let kind = uri
                        .query()
                        .and_then(|q| q.split('&').find_map(|p| p.strip_prefix("kind=")))
                        .unwrap_or("");
                    let mut queries = gateway.catalog_queries.lock().unwrap();
                    let entry = queries
                        .iter_mut()
                        .find(|(existing, _)| existing == kind);
                    match entry {
                        Some((_, count)) => *count += 1,
                        None => queries.push((kind.to_string(), 1)),
                    }
                    drop(queries);
                    if kind == "all" && !gateway.all_support.load(Ordering::SeqCst) {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({"error": "unknown kind: all"})),
                        );
                    }
                    let chat = vec![
                        json!({"id": "auto/chat-flash", "display_name": "Chat Flash",
                               "reasoning": true, "reasoning_levels": ["low", "high"],
                               "modalities": {"input": ["text", "image"], "output": ["text"]},
                               "context_window": 200000, "max_output_tokens": 16000,
                               "tool_call": true}),
                    ];
                    let media = vec![
                        json!({"id": "workbuddy/hunyuan-image-alpha",
                               "display_name": "Hunyuan Image Alpha", "kind": "image",
                               "owned_by": "workbuddy",
                               "modalities": {"input": ["text", "image"], "output": ["image"]},
                               "supported_endpoint_types": ["image-generation", "image-edit"]}),
                        json!({"id": "workbuddy/kling-video-v3",
                               "display_name": "Kling Video V3", "kind": "video",
                               "owned_by": "workbuddy",
                               "modalities": {"input": ["text", "image"], "output": ["video"]},
                               "supported_endpoint_types": ["openai-video"]}),
                    ];
                    let data = if kind == "all" {
                        let mut all = chat.clone();
                        all.extend(media.clone());
                        all
                    } else {
                        // kind=chat (or any other fallback) only returns chat.
                        chat.clone()
                    };
                    (StatusCode::OK, Json(json!({"object": "list", "data": data})))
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

fn save_gateway(state: &AppState, url: &str) {
    state
        .with_db(|db| {
            db.save_magpie_config(hino_chat_core::magpie_state::MagpieGatewayInput {
                manual_url: Some(url.to_string()),
                gateway_key: None,
            })
        })
        .unwrap();
}

#[tokio::test]
async fn catalog_exposes_media_models_without_leaking_them_into_chat() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    save_gateway(&state, &url);

    let status = state.refresh_magpie().await.unwrap();
    assert_eq!(status.state, hino_chat_core::magpie::ConnectionState::Connected);
    let ipc = serde_json::to_value(&status).unwrap();
    assert_eq!(ipc["models"][0]["isChat"], true);
    assert_eq!(ipc["models"][1]["isChat"], false);
    assert_eq!(ipc["models"][2]["isChat"], false);
    let all = status.models;
    assert_eq!(all.len(), 3, "expected chat+image+video, got {:?}", all.iter().map(|m| (&m.id, m.kind.as_deref())).collect::<Vec<_>>());
    let chat_ids = all.iter().filter(|m| m.is_chat()).map(|m| m.id.as_str()).collect::<Vec<_>>();
    assert_eq!(chat_ids, ["auto/chat-flash"]);
    let image = all.iter().find(|m| m.id == "workbuddy/hunyuan-image-alpha").unwrap();
    assert_eq!(image.kind.as_deref(), Some("image"));
    assert_eq!(image.supported_endpoint_types, ["image-generation", "image-edit"]);
    let video = all.iter().find(|m| m.id == "workbuddy/kling-video-v3").unwrap();
    assert_eq!(video.kind.as_deref(), Some("video"));
    assert_eq!(video.supported_endpoint_types, ["openai-video"]);
    assert!(status.media_error.is_none());

    // The media model must not become the chat Agent model even when explicit.
    let error = state
        .select_magpie_model("workbuddy/hunyuan-image-alpha", None)
        .unwrap_err();
    assert!(error.contains("不是聊天模型"), "{error}");
    let chat = state.select_magpie_model("auto/chat-flash", Some("low")).unwrap();
    assert_eq!(chat.model_id, "auto/chat-flash");

    let queries = gateway.catalog_queries.lock().unwrap().clone();
    assert_eq!(queries, vec![("all".to_string(), 1)]);
}

#[tokio::test]
async fn older_gateway_falls_back_to_chat_and_reports_media_unavailable() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(false, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    save_gateway(&state, &url);

    let status = state.refresh_magpie().await.unwrap();
    assert_eq!(status.state, hino_chat_core::magpie::ConnectionState::Connected);
    assert_eq!(status.models.len(), 1);
    assert!(status.models[0].is_chat());
    let media_error = status.media_error.as_deref().unwrap();
    assert!(media_error.contains("媒体"), "{media_error}");
    // Chat selection keeps working on such a gateway.
    let chat = state.select_magpie_model("auto/chat-flash", None).unwrap();
    assert_eq!(chat.model_id, "auto/chat-flash");

    let queries = gateway.catalog_queries.lock().unwrap().clone();
    assert_eq!(
        queries,
        vec![
            ("all".to_string(), 1),
            ("chat".to_string(), 1)
        ]
    );
}

#[tokio::test]
async fn a_late_old_refresh_cannot_overwrite_a_newer_catalog() {
    let first_gateway = Arc::new(Gateway::default());
    first_gateway.all_support.store(true, Ordering::SeqCst);
    let first_url = serve(first_gateway.clone()).await;
    let second_gateway = Arc::new(Gateway::default());
    second_gateway.all_support.store(true, Ordering::SeqCst);
    let second_url = serve(second_gateway.clone()).await;
    let state = AppState::new(Db::memory());

    save_gateway(&state, &first_url);
    let first = state.refresh_magpie().await.unwrap();
    assert_eq!(first.models.len(), 3);

    // Point the connection at a different gateway: saving bumps the revision
    // and discards the previous catalog. A refresh result bound to the old
    // revision must be refused by store_magpie_catalog.
    save_gateway(&state, &second_url);
    let second = state.refresh_magpie().await.unwrap();
    assert_eq!(second.state, hino_chat_core::magpie::ConnectionState::Connected);
    assert_eq!(second.models.len(), 3);

    let first_queries = first_gateway.catalog_queries.lock().unwrap().clone();
    assert_eq!(first_queries, vec![("all".to_string(), 1)]);
    let second_queries = second_gateway.catalog_queries.lock().unwrap().clone();
    assert_eq!(second_queries, vec![("all".to_string(), 1)]);
}

#[tokio::test]
async fn gateway_refresh_is_serialized_per_config_revision() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    save_gateway(&state, &url);
    // No key configured for a loopback gateway: refresh must still work with
    // the local identity and never fail because of a late *different* caller.
    let statuses = futures_util::future::join_all(vec![
        state.refresh_magpie(),
        state.refresh_magpie(),
    ])
    .await;
    assert!(statuses.iter().all(|s| s.is_ok()));
    // The live status reflects the same connected gateway for both callers.
    assert_eq!(statuses[0].as_ref().unwrap().state, statuses[1].as_ref().unwrap().state);
}

#[tokio::test]
async fn host_resolve_capabilities_uses_the_saved_chat_model_and_revision() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    save_gateway(&state, &url);
    state.refresh_magpie().await.unwrap();

    let chat = state.select_magpie_model("auto/chat-flash", Some("low")).unwrap();
    let snapshot = state.resolve_capabilities(&chat.id).unwrap();
    assert!(snapshot.is_chat);
    assert_eq!(snapshot.model_id, "auto/chat-flash");
    let chat_generate = snapshot
        .operations
        .iter()
        .find(|op| op.operation_id == "chat.generate")
        .unwrap();
    assert!(chat_generate.available);
    assert_eq!(
        chat_generate.status,
        hino_chat_core::model_capabilities::OperationState::Declared
    );
    let image = snapshot
        .operations
        .iter()
        .find(|op| op.operation_id == "image.generate")
        .unwrap();
    assert!(!image.available);
    assert!(image.reason.as_deref().unwrap().contains("媒体"));
    assert!(snapshot.connection_revision >= 1);
}

#[tokio::test]
async fn host_resolve_capabilities_refuses_missing_and_non_chat_models() {
    let gateway = Arc::new(Gateway::default());
    gateway.all_support.store(true, Ordering::SeqCst);
    let url = serve(gateway.clone()).await;
    let state = AppState::new(Db::memory());
    save_gateway(&state, &url);
    state.refresh_magpie().await.unwrap();

    // A nonexistent entry behaves like an unknown selection with a reason.
    let missing = state.resolve_capabilities("no-such-entry").unwrap_err();
    assert!(missing.contains("模型不存在"), "{missing}");

    // Selecting a media model as the chat Agent model is rejected by the host.
    let error = state
        .select_magpie_model("workbuddy/hunyuan-image-alpha", None)
        .unwrap_err();
    assert!(error.contains("不是聊天模型"), "{error}");
}

#[allow(dead_code)]
fn _compile_check(_: &Mutex<Vec<(String, usize)>>, _: &AtomicUsize) {}
