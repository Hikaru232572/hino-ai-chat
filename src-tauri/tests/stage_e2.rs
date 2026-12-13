use axum::{
    body::Body,
    http::HeaderMap,
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use chrono::{Local, SecondsFormat, Utc};
use futures_util::StreamExt;
use hino_chat_core::{
    automations::{self, BotAutomationInput},
    chat::AppState,
    db::Db,
    models::{AgentModelInput, AgentModelProfile},
    side_chat::{self, SideChatEvent, SideChatRequest},
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Barrier},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const KEY: &str = "stage-e2-synthetic-secret";
const AGENT: &str = "claude-sonnet-4-6";

async fn serve(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let worker = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, worker)
}

fn save_model(db: &Db, url: &str, model: &str, tier: &str) -> String {
    db.save_agent_model(AgentModelInput {
        profile: AgentModelProfile {
            endpoint_tier: tier.into(),
            auth_mode: if tier == "openai_experimental" {
                "bearer".into()
            } else {
                "x-api-key".into()
            },
            ..Default::default()
        },
        id: None,
        name: model.into(),
        provider: "custom".into(),
        base_url: url.into(),
        model_id: model.into(),
        api_key: Some(KEY.into()),
    })
    .unwrap()
    .id
}

fn anthropic(model: &str, word: &str) -> String {
    [
        json!({"type":"message_start","message":{"id":"msg_fixture","type":"message","role":"assistant",
            "model":model,"content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":12,"output_tokens":0}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":word}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":4}}),
        json!({"type":"message_stop"}),
    ].iter().map(|value| format!("event: {}\ndata: {value}\n\n", value["type"].as_str().unwrap())).collect()
}

fn verify_side(body: &Value) {
    assert!(!body.to_string().contains(KEY));
    assert!(!body.to_string().contains("AFTER_CUTOFF"));
    assert!(body.get("tools").is_none());
    assert!(body["messages"].to_string().contains("read_only_reference"));
    assert!(body["messages"].to_string().contains("readonly fixture"));
}

fn counts(db: &Db) -> Vec<i64> {
    [
        "messages",
        "agent_runs",
        "message_blocks",
        "agent_sessions",
        "memory_candidates",
        "delegated_tasks",
    ]
    .into_iter()
    .map(|table| {
        db.conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    })
    .collect()
}

#[tokio::test]
async fn isolated_side_chat_streams_both_protocols_and_stops_only_its_request() {
    let (url, server) = serve(Router::new()
        .route("/v1/messages", post(|headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["x-api-key"], KEY);
            verify_side(&body);
            ([("content-type","text/event-stream")],anthropic("side-anthropic","Anthropic excerpt"))
        }))
        .route("/v1/chat/completions", post(|headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], format!("Bearer {KEY}"));
            verify_side(&body);
            let prefix = "data: {\"choices\":[{\"delta\":{\"content\":\"OpenAI excerpt\"}}]}\n\n";
            if body["messages"].to_string().contains("cancel fixture") {
                let stream = futures_util::stream::iter([Ok::<_, std::io::Error>(prefix)])
                    .chain(futures_util::stream::pending());
                return ([("content-type","text/event-stream")], Body::from_stream(stream)).into_response();
            }
            ([("content-type","text/event-stream")], format!("{prefix}data: {{\"choices\":[{{\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n")).into_response()
        }))).await;
    let db = Db::memory().unwrap();
    let anthropic_id = save_model(&db, &url, "side-anthropic", "custom_gateway");
    let openai_id = save_model(&db, &url, "side-openai", "openai_experimental");
    db.set_hino_core_model(Some(&anthropic_id)).unwrap();
    let personal = db.new_conversation(None).unwrap();
    let task = db
        .new_bot_conversation_with_agent("hino", None, Some(&openai_id), Some("agent_task"))
        .unwrap();
    let (assistant, _, _, _) = db
        .start_turn(&personal.id, "claude-code", "Main conversation")
        .unwrap();
    db.finish(&assistant, "Main answer", "complete", None)
        .unwrap();
    let before = counts(&db);
    let state = AppState::new(Ok(db));
    let main = CancellationToken::new();
    state
        .begin_submission("main-request", &personal.id, main.clone())
        .unwrap();
    for (id, conversation, question, expected, stopped) in [
        ("s1", &personal.id, "question", "Anthropic excerpt", false),
        ("s2", &task.id, "question", "OpenAI excerpt", false),
        ("s3", &task.id, "cancel fixture", "OpenAI excerpt", true),
    ] {
        let request: SideChatRequest = serde_json::from_value(json!({
            "requestId":id,"conversationId":conversation,"sourceKind":"workspace_file","sourceTitle":"fixture",
            "sourceExcerpt":format!("readonly fixture {KEY} {}AFTER_CUTOFF", "文".repeat(9000)),
            "history":[{"role":"assistant","content":KEY}],"question":question
        })).unwrap();
        let mut answer = String::new();
        let mut ended = false;
        tokio::time::timeout(
            Duration::from_secs(8),
            side_chat::ask(
                &state,
                request,
                &mut |event| {
                    match event {
                        SideChatEvent::Delta { request_id, delta } => {
                            assert_eq!(request_id, id);
                            answer.push_str(&delta);
                            if stopped {
                                side_chat::stop(&state, "main-request")?;
                                side_chat::stop(&state, id)?;
                            }
                        }
                        SideChatEvent::Finished { .. } => {
                            assert!(!stopped);
                            ended = true;
                        }
                        SideChatEvent::Stopped { .. } => {
                            assert!(stopped);
                            ended = true;
                        }
                        SideChatEvent::Failed { error, .. } => panic!("{error}"),
                    }
                    Ok(())
                },
                |_, _| async { Ok(reqwest::Client::builder().no_proxy().build().unwrap()) },
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(ended);
        assert_eq!(answer, expected);
        assert!(!main.is_cancelled());
        assert_eq!(state.with_db(|db| Ok(counts(db))).unwrap(), before);
    }
    state.release("main-request");
    server.abort();
}

fn input(kind: &str, value: &str) -> BotAutomationInput {
    BotAutomationInput {
        id: None,
        bot_id: "hino".into(),
        name: "Fixture automation".into(),
        prompt: "synthetic scheduled work".into(),
        schedule_kind: kind.into(),
        schedule_value: value.into(),
        workspace: None,
        agent_model_id: None,
        enabled: None,
    }
}

#[test]
fn schedules_are_strict_and_local_daily_time_is_in_the_future() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-13T00:00:00+00:00")
        .unwrap()
        .with_timezone(&Utc);
    let once = automations::compute_next_run("once", "2026-12-13T09:00:00+08:00", now).unwrap();
    assert!(once.starts_with("2026-12-13T01:00:00."));
    let interval = automations::compute_next_run("interval", "5", now).unwrap();
    assert!(interval.starts_with("2026-12-13T00:05:00."));
    let daily = automations::compute_next_run("daily", "17:45", now)
        .unwrap()
        .parse::<chrono::DateTime<Utc>>()
        .unwrap();
    assert!(daily > now);
    assert_eq!(
        daily.with_timezone(&Local).format("%H:%M").to_string(),
        "17:45"
    );
    for (kind, value) in [
        ("once", "2026-12-13T00:00:00Z"),
        ("once", "2026-12-13"),
        ("interval", "4"),
        ("interval", "10081"),
        ("interval", "5.0"),
        ("daily", "6:10"),
        ("daily", "24:00"),
        ("daily", "07:1x"),
    ] {
        assert!(
            automations::compute_next_run(kind, value, now).is_err(),
            "{kind} {value}"
        );
    }
    let db = Db::memory().unwrap();
    let mut invalid = input("interval", "15");
    invalid.prompt = "API_KEY: fixture".into();
    assert!(db.save_automation(invalid).is_err());
    let mut invalid = input("interval", "15");
    invalid.workspace = Some("relative".into());
    assert!(db.save_automation(invalid).is_err());
}

#[test]
fn due_claim_is_atomic_across_database_connections() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.sqlite");
    let db = Db::open(&path).unwrap();
    let entry = db.save_automation(input("interval", "5")).unwrap();
    let now =
        (Utc::now() + chrono::TimeDelta::minutes(10)).to_rfc3339_opts(SecondsFormat::Nanos, true);
    let barrier = Arc::new(Barrier::new(2));
    let counts = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let barrier = barrier.clone();
                let path = &path;
                let now = &now;
                scope.spawn(move || {
                    let db = Db::open(path).unwrap();
                    barrier.wait();
                    db.claim_due_automations(now).unwrap().len()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|job| job.join().unwrap())
            .sum::<usize>()
    });
    assert_eq!(counts, 1);
    assert_eq!(db.list_automation_runs(&entry.id).unwrap().len(), 1);
    assert!(db.claim_automation_now(&entry.id).is_err());
}

#[tokio::test]
async fn due_automation_executes_real_sdk_once_with_approval_mode_and_recovers() {
    let (url, server) = serve(
        Router::new()
            .route(
                "/v1/messages",
                post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                    assert_eq!(headers["x-api-key"], KEY);
                    assert_eq!(body["model"], AGENT);
                    assert!(body["messages"]
                        .to_string()
                        .contains("synthetic scheduled work"));
                    (
                        [("content-type", "text/event-stream")],
                        anthropic(AGENT, "Scheduled conclusion"),
                    )
                }),
            )
            .route(
                "/v1/messages/count_tokens",
                post(|| async { Json(json!({"input_tokens":25})) }),
            ),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.sqlite");
    let db = Db::open(&path).unwrap();
    let model = save_model(&db, &url, AGENT, "custom_gateway");
    db.activate_agent_model(&model).unwrap();
    let once = (Utc::now() + chrono::TimeDelta::minutes(1)).to_rfc3339();
    let automation = db.save_automation(input("once", &once)).unwrap();
    let due = (Utc::now() + chrono::TimeDelta::minutes(2)).to_rfc3339();
    let mut claimed = db.claim_due_automations(&due).unwrap();
    assert_eq!(claimed.len(), 1);
    let claim = claimed.pop().unwrap();
    assert!(!claim.automation.enabled);
    assert!(claim.automation.next_run_at.is_none());
    let child = db
        .conversations()
        .unwrap()
        .into_iter()
        .find(|row| row.id == claim.conversation_id)
        .unwrap();
    assert_eq!(child.session_kind, "agent_task");
    assert!(!db.conversation_allows_baishou(&child.id).unwrap());
    let state = AppState::new(Ok(db));
    tokio::time::timeout(
        Duration::from_secs(35),
        automations::execute(&state, &claim, CancellationToken::new(), &mut |event| {
            if event.kind == "preparing" {
                let active = state.active_run(&child.id).unwrap();
                assert_eq!(
                    serde_json::to_value(active.permission_mode).unwrap(),
                    "requestApproval"
                );
            }
            Ok(())
        }),
    )
    .await
    .unwrap()
    .unwrap();
    state
        .with_db(|db| {
            let history = db.list_automation_runs(&automation.id)?;
            assert_eq!(history[0].status, "complete", "{history:?}");
            assert_eq!(history[0].summary_text, "Scheduled conclusion");
            assert_eq!(db.list_agent_runs(&child.id)?[0].engine, "claude_sdk");
            assert!(db.claim_due_automations(&due)?.is_empty());
            db.claim_automation_now(&automation.id)?;
            Ok(())
        })
        .unwrap();
    drop(state);
    let reopened = Db::open(&path).unwrap();
    assert_eq!(
        reopened.list_automations(None).unwrap()[0].last_status,
        "stopped"
    );
    let history = reopened.list_automation_runs(&automation.id).unwrap();
    assert_eq!(history.len(), 2);
    assert!(history
        .iter()
        .any(|run| run.status == "stopped" && run.completed_at.is_some()));
    assert!(reopened.claim_due_automations(&due).unwrap().is_empty());
    server.abort();
}
