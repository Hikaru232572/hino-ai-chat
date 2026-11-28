use axum::{
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use hino_chat_core::{
    chat::{send_events, AppState},
    db::Db,
    models::AgentModelInput,
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const MODEL: &str = "claude-sonnet-4-6";
const LEGACY: &str = "SYNTHETIC_MEMORY_HISTORY";

#[derive(Default)]
struct Upstream {
    seen: Mutex<Vec<(String, Value)>>,
    redirect: std::sync::atomic::AtomicBool,
    expected_key: String,
}

async fn respond(
    State(upstream): State<Arc<Upstream>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    assert_eq!(headers["x-api-key"], upstream.expected_key);
    upstream
        .seen
        .lock()
        .unwrap()
        .push((uri.path().into(), body));
    if upstream.redirect.load(std::sync::atomic::Ordering::SeqCst) {
        return (
            StatusCode::TEMPORARY_REDIRECT,
            [("location", "/different-recipient")],
        )
            .into_response();
    }
    let mut stream = String::new();
    for (kind, event) in [
        (
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_fixture","type":"message",
            "role":"assistant","model":MODEL,"content":[],"stop_reason":null,"stop_sequence":null,
            "usage":{"input_tokens":20,"output_tokens":1}}}),
        ),
        (
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        ),
        (
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"synthetic reply"}}),
        ),
        (
            "content_block_stop",
            json!({"type":"content_block_stop","index":0}),
        ),
        (
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":5}}),
        ),
        ("message_stop", json!({"type":"message_stop"})),
    ] {
        stream.push_str(&format!("event: {kind}\ndata: {event}\n\n"));
    }
    (
        [
            ("content-type", "text/event-stream"),
            ("request-id", "synthetic-ack"),
        ],
        stream,
    )
        .into_response()
}

async fn verify_runtime(runtime: &str, configured_model: &str, key: Option<&str>, magpie: bool) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let url = format!("{origin}/v1");
    let listed_model = configured_model.to_owned();
    let upstream = Arc::new(Upstream {
        expected_key: key.unwrap_or("hino-local-no-key").into(),
        ..Default::default()
    });
    let app = Router::new()
        .route(
            "/api/hello",
            get(|| async { Json(json!({"name":"magpie"})) }),
        )
        .route(
            "/v1/models",
            get(move || {
                let model = listed_model.clone();
                async move { Json(json!({"data":[{"id":model,"reasoning_levels":["low"]}]})) }
            }),
        )
        .route("/v1/messages", post(respond))
        .route("/different-recipient", post(respond))
        .with_state(upstream.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("synthetic.sqlite");
    let db = Db::open(&path).unwrap();
    let entry = db
        .save_agent_model(AgentModelInput {
            id: None,
            name: "Synthetic Agent".into(),
            provider: "custom".into(),
            base_url: url,
            model_id: configured_model.into(),
            api_key: key.map(str::to_owned),
        })
        .unwrap();
    db.activate_agent_model(&entry.id).unwrap();
    db.set_setting("agent_runtime", runtime).unwrap();
    let conversation = db.new_conversation(None).unwrap().id;
    let (previous, _, _, _) = db.start_turn(&conversation, "claude-code", LEGACY).unwrap();
    db.finish(&previous, "local previous reply", "complete", None)
        .unwrap();
    let sql = rusqlite::Connection::open(path).unwrap();
    if magpie {
        sql.execute(
            "UPDATE magpie_gateway SET manual_url=? WHERE singleton=1",
            [&origin],
        )
        .unwrap();
        sql.execute(
            "UPDATE agent_models SET provider='magpie',base_url=?,effort='low' WHERE id=?",
            rusqlite::params![origin, entry.id],
        )
        .unwrap();
    }
    let state = AppState::new(Ok(db));
    for (text, authorize, redirect) in [
        ("SYNTHETIC_CURRENT_ONLY", false, false),
        ("SYNTHETIC_GRANTED", true, false),
        ("SYNTHETIC_REDIRECT", true, true),
    ] {
        if authorize {
            state
                .with_db(|db| {
                    let preview = db.memory_chat_authorization("hino", "claude-code")?;
                    db.set_memory_chat_authorization(
                        "hino",
                        "claude-code",
                        Some(&preview.confirmation),
                    )
                })
                .unwrap();
        }
        upstream
            .redirect
            .store(redirect, std::sync::atomic::Ordering::SeqCst);
        let mut events = vec![];
        tokio::time::timeout(
            Duration::from_secs(25),
            send_events(
                &state,
                &conversation,
                "claude-code",
                text,
                None,
                &mut |event| {
                    events.push(event);
                    Ok(())
                },
                |_, _| async {
                    reqwest::Client::builder()
                        .no_proxy()
                        .redirect(reqwest::redirect::Policy::none())
                        .build()
                        .map_err(|err| err.to_string())
                },
            ),
        )
        .await
        .unwrap_or_else(|error| {
            let kinds: Vec<_> = events
                .iter()
                .map(|event| (&event.kind, &event.error))
                .collect();
            let paths: Vec<_> = upstream
                .seen
                .lock()
                .unwrap()
                .iter()
                .map(|(path, _)| path.clone())
                .collect();
            panic!("{runtime}/{text}: {error}; events={kinds:?}; upstream={paths:?}")
        })
        .unwrap();
        let wire = upstream.seen.lock().unwrap();
        let calls: Vec<_> = wire
            .iter()
            .filter(|(_, body)| body.to_string().contains(text))
            .collect();
        let terminal = events.last().unwrap();
        assert!(
            !calls.is_empty(),
            "{runtime}/{text}: {} {:?}; outbound paths: {:?}",
            terminal.kind,
            terminal.error,
            wire.iter().map(|(path, _)| path).collect::<Vec<_>>()
        );
        assert!(wire.iter().all(|(path, _)| path == "/v1/messages"));
        if !redirect {
            assert_eq!(terminal.kind, "finished", "{runtime}: {:?}", terminal.error);
            assert_eq!(calls[0].1.to_string().contains(LEGACY), authorize);
        }
    }
    let tracked: i64 = sql
        .query_row(
            "SELECT count(*) FROM memory_remote_deliveries
        WHERE transport='agent_http' AND purpose='chat_context' AND length(provider_ack_mac)=64",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(tracked >= 1);
    server.abort();
}

#[tokio::test]
async fn bundled_sdk_respects_legacy_history_authorization_and_redirect_boundary() {
    verify_runtime("sdk", MODEL, Some("synthetic-provider-key"), false).await;
}

#[tokio::test]
async fn bundled_cli_respects_legacy_history_authorization_and_redirect_boundary() {
    verify_runtime("print", MODEL, Some("synthetic-provider-key"), false).await;
}

#[tokio::test]
async fn bundled_agent_accepts_the_configured_sonnet_alias() {
    verify_runtime("sdk", "sonnet", None, false).await;
    verify_runtime("print", "sonnet", None, false).await;
}

#[tokio::test]
async fn loopback_magpie_chat_respects_history_grant_and_redirect_boundary() {
    verify_runtime("sdk", MODEL, Some(hino_chat_core::magpie::CLIENT_KEY), true).await;
}
