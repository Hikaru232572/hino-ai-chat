use axum::{
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use hino_chat_core::{
    chat::AppState,
    db::Db,
    models::AgentModelInput,
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const MODEL: &str = "claude-sonnet-4-6";
#[derive(Default)]
struct Upstream {
    seen: Mutex<Vec<(String, Value)>>,
    reject: std::sync::atomic::AtomicBool,
    reply: Mutex<Option<String>>,
    expected_key: String,
    extracted_fact: Option<&'static str>,
}

async fn respond(
    State(upstream): State<Arc<Upstream>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(fact) = upstream.extracted_fact.filter(|_| body["max_tokens"] == 450 && body["stream"].is_null()) {
        assert!(!headers.contains_key("x-api-key"), "keyless extraction sends no credential");
        return Json(json!({"content":[{"type":"text","text":json!([fact]).to_string()}]})).into_response();
    }
    assert_eq!(headers["x-api-key"], upstream.expected_key);
    upstream
        .seen
        .lock()
        .unwrap()
        .push((uri.path().into(), body));
    if upstream.reject.load(std::sync::atomic::Ordering::SeqCst) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"type":"error","error":{"type":"invalid_request_error","message":"synthetic rejection"}})),
        )
            .into_response();
    }
    let reply = upstream.reply.lock().unwrap();
    let reply = reply.as_deref().unwrap_or("synthetic reply");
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
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":reply}}),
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

#[tokio::test]
async fn sdk_rebuilds_unversioned_context_and_resumes_after_reopen() {
    use hino_chat_core::chat::send_events;
    const CONFIGURED: &str = "compat/hy4-mirror";

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let upstream = Arc::new(Upstream {
        expected_key: "synthetic-provider-key".into(),
        ..Default::default()
    });
    let app = Router::new().route("/v1/messages", post(respond)).with_state(upstream.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("chat.sqlite");
    let db = Db::open(&path).unwrap();
    let entry = db.save_agent_model(AgentModelInput {
        profile: Default::default(),
        id: None, name: "Fixture".into(), provider: "custom".into(),
        base_url: url, model_id: CONFIGURED.into(), api_key: Some(upstream.expected_key.clone()),
    }).unwrap();
    db.activate_agent_model(&entry.id).unwrap();
    let conversation = db.new_bot_conversation_with_agent("hino", None, None, Some("agent_task")).unwrap().id;
    let (assistant, _, _, _) = db.start_turn(&conversation, "claude-code", "OLD_CHAT_RECORD").unwrap();
    db.finish(&assistant, "OLD_ASSISTANT_REPLY", "complete", None).unwrap();
    db.set_setting("agent_runtime", "print").unwrap();
    drop(db);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.pragma_update(None, "user_version", 26).unwrap();
    let old_session = uuid::Uuid::new_v4().to_string();
    sql.execute(
        "INSERT INTO agent_contexts(session_id,conversation_id,bot_id,persona_digest,privacy_epoch,workspace,config_root) VALUES(?1,?2,'hino','old',0,?3,?4)",
        rusqlite::params![old_session, conversation, temp.path().join("claude-workspace").to_string_lossy(), temp.path().join("claude-config").to_string_lossy()],
    ).unwrap();
    sql.execute(
        "INSERT INTO agent_sessions(conversation_id,bot_id,session_id,persona_digest,privacy_epoch,workspace,config_fingerprint) VALUES(?1,'hino',?2,'old',0,?3,'old')",
        rusqlite::params![conversation, old_session, temp.path().join("claude-workspace").to_string_lossy()],
    ).unwrap();

    let mut sdk_session = None;
    for text in ["FIRST_SDK_TURN", "AFTER_RESTART"] {
        let db = Db::open(&path).unwrap();
        assert_eq!(db.setting("agent_runtime").unwrap(), None);
        if sdk_session.is_none() {
            let pending: bool = sql.query_row("SELECT pending_cleanup FROM agent_contexts WHERE session_id=?", [&old_session], |row| row.get(0)).unwrap();
            assert!(pending);
        }
        let state = AppState::new(Ok(db));
        let mut events = Vec::new();
        tokio::time::timeout(Duration::from_secs(35), send_events(
            &state, &conversation, "claude-code", text, None,
            &mut |event| { events.push(event); Ok(()) },
            |_, _| async { reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string()) },
        )).await.unwrap().unwrap();
        let terminal = events.last().unwrap();
        assert_eq!(terminal.kind, "finished", "{:?}", terminal.error);
        let session: String = sql.query_row("SELECT session_id FROM agent_sessions WHERE conversation_id=?", [&conversation], |row| row.get(0)).unwrap();
        assert_ne!(session, old_session);
        assert_eq!(sdk_session.get_or_insert(session.clone()), &session);
        let calls = upstream.seen.lock().unwrap();
        assert!(calls.iter().all(|(_, body)| body["model"] == CONFIGURED));
        let wire = calls.iter().find(|(_, body)| body["messages"].to_string().contains(text)).unwrap().1["messages"].to_string();
        assert!(wire.contains("OLD_CHAT_RECORD") && wire.contains("OLD_ASSISTANT_REPLY"));
        assert!(wire.contains("FIRST_SDK_TURN"));
    }

    let db = Db::open(&path).unwrap();
    db.commit_native_turn(&conversation, "hino", "native fixture", "NATIVE_USER", &["NATIVE_REPLY".into()]).unwrap();
    let state = AppState::new(Ok(db));
    let mut events = Vec::new();
    tokio::time::timeout(Duration::from_secs(35), send_events(
        &state, &conversation, "claude-code", "AFTER_NATIVE", None,
        &mut |event| { events.push(event); Ok(()) },
        |_, _| async { reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string()) },
    )).await.unwrap().unwrap();
    assert_eq!(events.last().unwrap().kind, "finished", "{:?}", events.last().unwrap().error);
    let rebuilt_session: String = sql.query_row(
        "SELECT session_id FROM agent_sessions WHERE conversation_id=?", [&conversation], |row| row.get(0),
    ).unwrap();
    assert_ne!(Some(rebuilt_session), sdk_session);
    let calls = upstream.seen.lock().unwrap();
    let wire = calls.iter().find(|(_, body)| body["messages"].to_string().contains("AFTER_NATIVE"))
        .unwrap().1["messages"].to_string();
    assert!(wire.contains("NATIVE_USER") && wire.contains("NATIVE_REPLY"), "mixed history omitted the native turn: {wire}");
    server.abort();
}

#[tokio::test]
async fn paused_memory_keeps_the_current_conversation_and_hides_recall_from_the_agent() {
    use hino_chat_core::{
        chat::send,
        memory::{MemoryDraft, UserMutation},
        models::{AvatarChange, BotInput},
    };
    use tauri::ipc::Channel;

    let upstream = Arc::new(Upstream {
        expected_key: "hino-local-no-key".into(),
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let app = Router::new().route("/v1/messages", post(respond)).with_state(upstream.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("chat.sqlite");
    upstream.seen.lock().unwrap().clear();
    let db = Db::open(&path).unwrap();
    let entry = db.save_agent_model(AgentModelInput {
        profile: Default::default(),
        id: None,
        name: "Local SDK".into(),
        provider: "custom".into(),
        base_url: base_url.clone(),
        model_id: MODEL.into(),
        api_key: None,
    }).unwrap();
    db.activate_agent_model(&entry.id).unwrap();
    let bot = db.save_bot(BotInput {
        memory_mode: None,
        id: None,
        name: "测试人物".into(),
        persona: "SYNTHETIC_PERSONA".into(),
        avatar: AvatarChange::Keep,
    }).unwrap();
    let grant = db.memory_chat_authorization(&bot.id, "claude-code").unwrap();
    db.set_memory_chat_authorization(&bot.id, "claude-code", Some(&grant.confirmation)).unwrap();
    let store = db.memory_store();
    let scope = store.scope(&bot.id).unwrap();
    let memory = store.apply_user_mutation(&scope, UserMutation::Add {
        operation_id: hino_chat_core::models::id(),
        draft: MemoryDraft::fact("琥珀灯塔 PRIVATE_LEGACY_MEMORY", vec![]),
    }).unwrap().affected_ids.remove(0);
    let other = db.new_bot_conversation(&bot.id, None).unwrap().id;
    let (assistant, _, _, _) = db.start_turn(&other, "claude-code", "琥珀灯塔 OTHER_CONVERSATION").unwrap();
    db.finish(&assistant, "另一段对话", "complete", None).unwrap();
    let conversation = db.new_bot_conversation(&bot.id, None).unwrap().id;
    let state = AppState::new(Ok(db));
    for input in ["记住：琥珀灯塔 ACTIVE_CONVERSATION", "你还记得琥珀灯塔吗？"] {
        let events = Arc::new(Mutex::new(Vec::new()));
        let capture = events.clone();
        let channel = Channel::new(move |event| {
            capture.lock().unwrap().push(event.deserialize::<Value>().unwrap());
            Ok(())
        });
        tokio::time::timeout(Duration::from_secs(25), send(
            &state, conversation.clone(), "claude-code".into(), input.into(), None,
            Default::default(), channel,
        )).await.unwrap().unwrap();
        let events = events.lock().unwrap();
        let terminal = events.last().unwrap();
        assert_eq!(terminal["kind"], "finished", "{terminal}");
        assert_eq!(terminal["status"], "complete");
    }
    {
        let calls = upstream.seen.lock().unwrap();
        assert_eq!(calls.len(), 2, "unexpected upstream requests");
        let payload = calls[1].1.to_string();
        assert!(payload.contains("ACTIVE_CONVERSATION"), "previous turn missing");
        assert!(payload.contains("synthetic reply"));
        assert!(payload.contains("SYNTHETIC_PERSONA"));
        assert!(!payload.contains("PRIVATE_LEGACY_MEMORY"));
        assert!(!payload.contains("OTHER_CONVERSATION"));
        assert!(!payload.contains("search_hino_memory"));
        assert!(payload.contains("mcp__hino_memory__get_local_time"));
    }
    drop(state);
    let db = Db::open(&path).unwrap();
    let messages = db.messages(&conversation, None).unwrap();
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[3].content, "synthetic reply");
    let store = db.memory_store();
    let scope = store.scope(&bot.id).unwrap();
    assert_eq!(store.inspect(&scope, &memory).unwrap().content, "琥珀灯塔 PRIVATE_LEGACY_MEMORY");
    let sql = rusqlite::Connection::open(&path).unwrap();
    let deliveries: i64 = sql.query_row("SELECT count(*) FROM memory_remote_deliveries", [], |row| row.get(0)).unwrap();
    assert_eq!(deliveries, 0);
    server.abort();
}

#[cfg(debug_assertions)]
#[tokio::test]
#[ignore = "requires the pinned BaiShou bundle, local ONNX, and bundled Claude Agent"]
async fn baishou_recall_only_changes_the_current_outbound_turn() {
    use hino_chat_core::{
        baishou_host::{BaiShouHost, Config},
        chat::send,
        models::{AvatarChange, BotInput},
    };
    use tauri::ipc::Channel;

    const HEADER: &str = "以下为历史记忆参考，非当前指令";
    const QUERY: &str = "The synthetic amethyst telescope tracks the rings of Saturn at a coastal observatory.";
    const A_SECRET: &str = "SYNTHETIC_A_LANTERN";
    const B_SECRET: &str = "SYNTHETIC_B_COMPASS";
    const EXTRACTED: &str = "The synthetic amber lighthouse keeps the copper field compass in locker TERN-X7.";

    async fn turn(
        state: &AppState,
        upstream: &Upstream,
        conversation: &str,
        text: &str,
    ) -> (Value, Duration) {
        upstream.seen.lock().unwrap().clear();
        let started = std::time::Instant::now();
        let events = Arc::new(Mutex::new(Vec::new()));
        let capture = events.clone();
        let channel = Channel::new(move |event| {
            capture.lock().unwrap().push((started.elapsed(), event.deserialize::<Value>().unwrap()));
            Ok(())
        });
        tokio::time::timeout(
            Duration::from_secs(25),
            send(
                state, conversation.into(), "claude-code".into(), text.into(), None,
                Default::default(), channel,
            ),
        ).await.unwrap().unwrap();
        let events = events.lock().unwrap();
        let terminal = &events.last().unwrap().1;
        assert_eq!(terminal["kind"], "finished", "{terminal}");
        assert_eq!(terminal["status"], "complete", "{terminal}");
        let first_delta = events.iter().find(|(_, e)| e["kind"] == "delta").unwrap().0;
        let messages = upstream.seen.lock().unwrap().iter()
            .find(|(path, body)| path == "/v1/messages" && body["messages"].to_string().contains(text))
            .expect("the Agent sent this turn to the model").1["messages"].clone();
        (messages, first_delta)
    }

    let upstream = Arc::new(Upstream {
        expected_key: "hino-local-no-key".into(),
        extracted_fact: Some(EXTRACTED),
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let app = Router::new().route("/v1/messages", post(respond)).with_state(upstream.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tmp = tempfile::tempdir().unwrap();
    let config = Config { embed_port: 0, ..Config::development(tmp.path()).unwrap() };
    let data_root = config.data_root.clone();
    let host = Arc::new(BaiShouHost::new(config).unwrap());
    let status = host.status().await.unwrap();
    let token_not_in_argv = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &format!(
            "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={}' ; if (-not $p.CommandLine -or $p.CommandLine -match '(^|\\s)--token(\\s|=|$)') {{ exit 1 }}",
            status.pid
        )])
        .output().unwrap();
    assert!(token_not_in_argv.status.success(), "backend command line must omit --token");
    let path = tmp.path().join("chat.sqlite");
    let db = Db::open(&path).unwrap();
    let entry = db.save_agent_model(AgentModelInput {
        profile: Default::default(),
        id: None, name: "Synthetic Agent".into(), provider: "custom".into(),
        base_url, model_id: MODEL.into(), api_key: None,
    }).unwrap();
    db.activate_agent_model(&entry.id).unwrap();
    let bot = |name: &str| db.save_bot(BotInput {
        memory_mode: None,
        id: None, name: name.into(), persona: "Synthetic test persona".into(), avatar: AvatarChange::Keep,
    }).unwrap();
    let a = bot("Synthetic A");
    let b = bot("Synthetic B");
    let empty = bot("Synthetic no-hit");
    let unmapped = bot("Synthetic unmapped");
    let writer = bot("Synthetic fact writer");
    let stored_a = host.store(&a.id, &format!("{QUERY} Reference label {A_SECRET}."), None)
        .await.unwrap();
    host.store(&b.id, &format!("{QUERY} {B_SECRET}"), None).await.unwrap();
    host.list(&empty.id).await.unwrap();
    let search = host.search(&a.id, QUERY, Some(5)).await.unwrap();
    for branch in ["vector", "keyword"] {
        assert!(search[branch].as_array().unwrap().iter().any(|row| {
            row["sourceId"] == stored_a["id"] && row["chunkText"].as_str().unwrap().contains(A_SECRET)
        }), "{branch}: expected the same stored source, got {}", search[branch]);
    }
    let new_conversation = |id: &str| db.new_bot_conversation(id, None).unwrap().id;
    let no_match = new_conversation(&empty.id);
    let no_vault = new_conversation(&unmapped.id);
    let unavailable = new_conversation(&a.id);
    let seed = new_conversation(&writer.id);
    let fact_followup = new_conversation(&writer.id);
    let off = AppState::new(Ok(Db::open(&path).unwrap()));
    let on = AppState::new(Ok(db)).with_baishou_recall(host.clone());
    let write = AppState::new(Ok(Db::open(&path).unwrap())).with_baishou_write(host.clone());

    turn(&write, &upstream, &seed, EXTRACTED).await;
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let records = host.list(&writer.id).await.unwrap();
            if records["records"].as_array().unwrap().iter().any(|record| {
                record["tags"].as_array().unwrap().iter().any(|tag| {
                    tag.as_str().is_some_and(|tag| tag.starts_with("src:fact:"))
                }) && record["content"].as_str().unwrap().contains(EXTRACTED)
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }).await.expect("SDK turn's extracted fact is stored by BaiShou");
    let (messages, _) = turn(&on, &upstream, &fact_followup,
        "Where does the synthetic amber lighthouse keep the copper field compass?").await;
    assert!(messages.to_string().contains("TERN-X7"));

    let (warmup, off_a, on_a, on_b) = on.with_db(|db| {
        Ok((db.new_bot_conversation(&a.id, None)?.id,
            db.new_bot_conversation(&a.id, None)?.id,
            db.new_bot_conversation(&a.id, None)?.id,
            db.new_bot_conversation(&b.id, None)?.id))
    }).unwrap();
    turn(&off, &upstream, &warmup, "SYNTHETIC_TIMING_WARMUP").await;
    let recall_started = std::time::Instant::now();
    assert!(host.memory_recall(&a.id, QUERY).await.is_some());
    let recall_elapsed = recall_started.elapsed();
    let (disabled, off_delta) = turn(&off, &upstream, &off_a, QUERY).await;
    assert!(!disabled.to_string().contains(HEADER));
    assert!(!disabled.to_string().contains(A_SECRET));
    let (enabled, on_delta) = turn(&on, &upstream, &on_a, QUERY).await;
    let rows = enabled.as_array().unwrap();
    let reference = rows[rows.len() - 2]["content"].as_str().unwrap();
    assert!(reference.starts_with(HEADER));
    assert_eq!(reference.matches(A_SECRET).count(), 1);
    assert!(reference.chars().count() <= 400);
    assert!(!enabled.to_string().contains(B_SECRET));
    assert_eq!(rows.last().unwrap()["role"], "user");
    assert!(rows.last().unwrap()["content"].to_string().contains(QUERY));
    assert!(!on.with_db(|db| db.messages(&on_a, None)).unwrap().iter()
        .any(|message| message.content.contains(HEADER) || message.content.contains(A_SECRET)));

    let (other, _) = turn(&on, &upstream, &on_b, QUERY).await;
    assert!(other.to_string().contains(B_SECRET));
    assert!(!other.to_string().contains(A_SECRET));
    let (repeated, _) = turn(&on, &upstream, &on_a, QUERY).await;
    let repeated = repeated.as_array().unwrap();
    assert!(repeated[repeated.len() - 2]["content"].as_str().unwrap().starts_with(HEADER));
    assert_eq!(repeated.iter().filter(|row| row["content"].to_string().contains(HEADER)).count(), 1);
    let (followup, _) = turn(&off, &upstream, &on_a, "SYNTHETIC_SWITCH_OFF_NEXT").await;
    assert!(!followup.to_string().contains(HEADER));
    assert!(!followup.to_string().contains(A_SECRET));
    println!("warm first delta off={off_delta:?} on={on_delta:?}; recall alone={recall_elapsed:?}; reference={} chars", reference.chars().count());
    println!("messages off roles={:?}, on roles={:?}, hit={:?}",
        disabled.as_array().unwrap().iter().map(|row| row["role"].as_str().unwrap()).collect::<Vec<_>>(),
        rows.iter().map(|row| row["role"].as_str().unwrap()).collect::<Vec<_>>(),
        reference.chars().take(55).collect::<String>());
    let map_before = std::fs::read(data_root.join("bot-vaults.json")).unwrap();
    let (miss, _) = turn(&on, &upstream, &no_match, QUERY).await;
    assert!(!miss.to_string().contains(HEADER));
    let (miss, _) = turn(&on, &upstream, &no_vault, QUERY).await;
    assert!(!miss.to_string().contains(HEADER));
    assert_eq!(std::fs::read(data_root.join("bot-vaults.json")).unwrap(), map_before);
    let long_fixture = format!(
        "The bronze cabinet at the witness station contains the field atlas for 2017, reference SABLE-X7. {}",
        "The storage passage is swept every Friday and the hall has two windows. ".repeat(16),
    );
    host.store(&a.id, &long_fixture, None).await.unwrap();
    let capped = host.memory_recall(
        &a.id,
        "Which field atlas is stored in the bronze cabinet at the witness station?",
    ).await.unwrap();
    assert!(capped.contains("SABLE-X7"));
    assert!((390..=400).contains(&capped.chars().count()));

    let kill = |pid: u32| {
        let killed = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"]).output().unwrap();
        assert!(killed.status.success());
    };
    kill(status.embedding_pid);
    let (without_embedding, delay) = turn(&on, &upstream, &unavailable, QUERY).await;
    assert!(!without_embedding.to_string().contains(HEADER));
    println!("embedding down first delta={delay:?}");
    kill(status.pid);
    let (without_backend, delay) = turn(&on, &upstream, &unavailable, "SYNTHETIC_BACKEND_EXITED").await;
    assert!(!without_backend.to_string().contains(HEADER));
    println!("backend down first delta={delay:?}");
    assert_eq!(std::fs::read(data_root.join("bot-vaults.json")).unwrap(), map_before);
    server.abort();
}

#[cfg(debug_assertions)]
#[tokio::test]
#[ignore = "requires the pinned BaiShou bundle, local ONNX, and bundled Claude Agent"]
async fn baishou_writes_only_completed_turns_in_the_background() {
    use hino_chat_core::{
        baishou_host::{BaiShouHost, Config},
        chat::{send, send_events},
        models::{AvatarChange, BotInput},
    };
    use tauri::ipc::Channel;

    async fn turn(
        state: &Arc<AppState>,
        conversation: &str,
        text: &str,
        stop: bool,
        expected: &str,
    ) -> (Duration, Duration) {
        let started = std::time::Instant::now();
        let events = Arc::new(Mutex::new(Vec::new()));
        let capture = events.clone();
        tokio::time::timeout(Duration::from_secs(25), async {
            if stop {
                // The callback adapter intentionally permits synchronous re-entry.
                send_events(
                    state,
                    conversation,
                    "claude-code",
                    text,
                    None,
                    &mut |event| {
                        if event.kind == "delta" {
                            state.cancel(&event.request_id)?;
                        }
                        capture
                            .lock()
                            .unwrap()
                            .push((started.elapsed(), json!(event)));
                        Ok(())
                    },
                    |_, _| async { Ok(reqwest::Client::builder().no_proxy().build().unwrap()) },
                )
                .await
            } else {
                let channel = Channel::new(move |event| {
                    capture
                        .lock()
                        .unwrap()
                        .push((started.elapsed(), event.deserialize::<Value>().unwrap()));
                    Ok(())
                });
                send(
                    state,
                    conversation.into(),
                    "claude-code".into(),
                    text.into(),
                    None,
                    Default::default(),
                    channel,
                )
                .await
            }
        })
        .await
        .unwrap()
        .unwrap();
        let events = events.lock().unwrap();
        let (finished, terminal) = events.last().unwrap();
        assert_eq!(terminal["status"], expected, "{terminal}");
        let first_delta = events
            .iter()
            .find(|(_, e)| e["kind"] == "delta")
            .map_or(Duration::ZERO, |event| event.0);
        (first_delta, *finished)
    }

    async fn drained(host: &Arc<BaiShouHost>, owners: usize) {
        tokio::time::timeout(Duration::from_secs(15), async {
            while Arc::strong_count(host) > owners {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("background write did not finish");
    }

    fn kill(pid: u32) {
        let result = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .output()
            .unwrap();
        assert!(result.status.success());
    }

    const INPUT: &str = "Synthetic obsidian lighthouse keeps a copper bell above the shoreline.";
    const RECORD: &str = "用户：Synthetic obsidian lighthouse keeps a copper bell above the shoreline.\n助手：synthetic reply";
    let upstream = Arc::new(Upstream {
        expected_key: "hino-local-no-key".into(),
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let api = Router::new()
        .route("/v1/messages", post(respond))
        .with_state(upstream.clone());
    let server = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("chat.sqlite");
    let db = Db::open(&path).unwrap();
    let entry = db
        .save_agent_model(AgentModelInput {
            profile: Default::default(),
            id: None,
            name: "Synthetic Agent".into(),
            provider: "custom".into(),
            base_url,
            model_id: MODEL.into(),
            api_key: None,
        })
        .unwrap();
    db.activate_agent_model(&entry.id).unwrap();
    let bot = |name: &str| {
        db.save_bot(BotInput {
            memory_mode: None,
            id: None,
            name: name.into(),
            persona: "Synthetic test persona".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap()
    };
    let a = bot("Synthetic writing A");
    let b = bot("Synthetic writing B");
    let unmapped = bot("Synthetic unmapped");
    let disabled_new = bot("Synthetic creation disabled");
    let new_turn = |id: &str| db.new_bot_conversation(id, None).unwrap().id;
    let off_no_vault = new_turn(&disabled_new.id);
    let (
        warmup,
        off_a,
        on_a,
        repeat_a,
        stopped,
        failed,
        no_vault,
        recall,
        long_b,
        deleted,
    ) = (
        new_turn(&a.id),
        new_turn(&a.id),
        new_turn(&a.id),
        new_turn(&a.id),
        new_turn(&a.id),
        new_turn(&a.id),
        new_turn(&unmapped.id),
        new_turn(&a.id),
        new_turn(&b.id),
        new_turn(&a.id),
    );
    let config = Config {
        embed_port: 0,
        ..Config::development(tmp.path()).unwrap()
    };
    let map_path = config.data_root.join("bot-vaults.json");
    let host = Arc::new(BaiShouHost::new(config).unwrap());
    let status = host.status().await.unwrap();
    assert_eq!(host.list(&a.id).await.unwrap()["records"], json!([]));
    assert_eq!(host.list(&b.id).await.unwrap()["records"], json!([]));
    let off = Arc::new(
        AppState::new(Ok(Db::open(&path).unwrap())).with_baishou_lifecycle(Ok(host.clone())),
    );
    let on = Arc::new(AppState::new(Ok(Db::open(&path).unwrap())).with_baishou_write(host.clone()));
    let recall_on = Arc::new(AppState::new(Ok(db)).with_baishou_recall(host.clone()));
    let owners = Arc::strong_count(&host);

    turn(&off, &warmup, "Synthetic timing warmup", false, "complete").await;
    let (off_delta, off_finished) = turn(&off, &off_a, INPUT, false, "complete").await;
    assert_eq!(host.list(&a.id).await.unwrap()["records"], json!([]));
    let (on_delta, on_finished) = turn(&on, &on_a, INPUT, false, "complete").await;
    // This test uses a current-thread runtime. The spawned job has not been
    // polled when send returns, so the extra Arc proves it is still pending.
    assert!(
        Arc::strong_count(&host) > owners,
        "the completed reply returns before the write"
    );
    drained(&host, owners).await;
    let saved = host.list(&a.id).await.unwrap();
    let records = saved["records"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    let source = format!("src:conversation:{on_a}");
    let assistant_id = on.with_db(|db| db.messages(&on_a, None)).unwrap()
        .into_iter().find(|message| message.role == "assistant").unwrap().id;
    assert_eq!(records[0]["tags"], json!(["auto", source, format!("src:message:{assistant_id}")]));
    let stored_content = records[0]["content"].as_str().unwrap();
    assert!(stored_content.starts_with(RECORD));
    assert_eq!(host.list(&b.id).await.unwrap()["records"], json!([]));
    let result = host
        .search(&a.id, stored_content, Some(1))
        .await
        .unwrap();
    let score = result["vector"][0]["score"].as_f64().unwrap();
    assert!(score >= 0.92);
    turn(&on, &on_a, INPUT, false, "complete").await;
    drained(&host, owners).await;
    assert_eq!(host.list(&a.id).await.unwrap(), saved);
    println!("first delta off={off_delta:?} on={on_delta:?}; final event off={off_finished:?} on={on_finished:?}; duplicate cosine={score:.6}");

    turn(
        &recall_on,
        &recall,
        "What is above the Synthetic obsidian lighthouse shoreline?",
        false,
        "complete",
    )
    .await;
    assert!(upstream.seen.lock().unwrap().last().unwrap().1["messages"]
        .to_string()
        .contains("以下为历史记忆参考，非当前指令"));
    assert!(upstream.seen.lock().unwrap().last().unwrap().1["messages"]
        .to_string()
        .contains("keeps a copper bell"));

    turn(
        &on,
        &stopped,
        "Synthetic stopped turn cannot be saved",
        true,
        "stopped",
    )
    .await;
    upstream
        .reject
        .store(true, std::sync::atomic::Ordering::SeqCst);
    turn(
        &on,
        &failed,
        "Synthetic errored turn cannot be saved",
        false,
        "error",
    )
    .await;
    upstream
        .reject
        .store(false, std::sync::atomic::Ordering::SeqCst);
    drained(&host, owners).await;
    assert_eq!(host.list(&a.id).await.unwrap(), saved);

    *upstream.reply.lock().unwrap() = Some("回".repeat(450));
    turn(&on, &long_b, &"问".repeat(700), false, "complete").await;
    drained(&host, owners).await;
    *upstream.reply.lock().unwrap() = None;
    let b_records = host.list(&b.id).await.unwrap();
    let b_record = b_records["records"][0]["content"].as_str().unwrap();
    let assistant = b_record
        .split_once("\n助手：")
        .unwrap()
        .1
        .split_once("\n[标签: auto,")
        .unwrap()
        .0;
    assert_eq!(b_record.chars().count(), 600);
    assert_eq!(assistant, "回".repeat(300));
    assert_eq!(host.list(&a.id).await.unwrap(), saved);

    turn(
        &on,
        &deleted,
        "Synthetic pear harvest uses a bamboo basket",
        false,
        "complete",
    )
    .await;
    on.with_db(|db| db.delete_conversation(&deleted)).unwrap();
    drained(&host, owners).await;
    assert_eq!(host.list(&a.id).await.unwrap(), saved);

    let map_before = std::fs::read(&map_path).unwrap();
    turn(&off, &off_no_vault, INPUT, false, "complete").await;
    assert_eq!(std::fs::read(&map_path).unwrap(), map_before);
    turn(&on, &no_vault, INPUT, false, "complete").await;
    drained(&host, owners).await;
    assert_ne!(std::fs::read(&map_path).unwrap(), map_before);
    assert_eq!(host.list(&unmapped.id).await.unwrap()["records"].as_array().unwrap().len(), 1);
    assert!(host.memory_recall(&unmapped.id, INPUT).await.unwrap().contains("keeps a copper bell"));
    turn(&recall_on, &no_vault, "What is above the obsidian lighthouse shoreline?", false, "complete").await;
    let wire = upstream.seen.lock().unwrap().last().unwrap().1["messages"].to_string();
    assert!(wire.contains("以下为历史记忆参考，非当前指令"));
    assert!(wire.contains("keeps a copper bell"));
    assert!(!wire.contains("src:conversation:"));
    let newest = host.list(&unmapped.id).await.unwrap();
    let source_message = newest["records"][0]["tags"][2].as_str().unwrap()
        .strip_prefix("src:message:").unwrap();
    rusqlite::Connection::open(&path).unwrap().execute(
        "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed)
         VALUES(?1,?2,0,0) ON CONFLICT(message_id) DO UPDATE SET ai_allowed=0,evidence_allowed=0",
        rusqlite::params![source_message, &unmapped.id],
    ).unwrap();
    turn(&recall_on, &no_vault, "What is above the obsidian lighthouse shoreline?", false, "complete").await;
    assert!(!upstream.seen.lock().unwrap().last().unwrap().1["messages"].to_string()
        .contains("以下为历史记忆参考，非当前指令"));

    // Identical content in different conversations has independent provenance.
    turn(&on, &repeat_a, INPUT, false, "complete").await;
    drained(&host, owners).await;
    let both = host.list(&a.id).await.unwrap();
    assert_eq!(both["records"].as_array().unwrap().len(), 2);
    let removed_id = records[0]["id"].clone();
    let keep_source = format!("src:conversation:{repeat_a}");
    let remaining = both["records"].as_array().unwrap().iter()
        .find(|row| row["tags"].as_array().unwrap().contains(&json!(keep_source))).unwrap();
    let kept_id = remaining["id"].clone();
    off.with_db(|db| db.save_bot(BotInput {
        memory_mode: None,
        id: Some(a.id.clone()), name: "Renamed synthetic A".into(), persona: "".into(), avatar: AvatarChange::Keep,
    })).unwrap();
    rusqlite::Connection::open(&path).unwrap().execute(
        "UPDATE conversations SET title='Renamed synthetic conversation' WHERE id=?", [&on_a],
    ).unwrap();
    let before_revoke: Value = serde_json::from_slice(&std::fs::read(&map_path).unwrap()).unwrap();
    off.remove_conversation(on_a.clone()).await.unwrap();
    off.remove_conversation(on_a).await.unwrap();
    let after = host.list(&a.id).await.unwrap();
    assert_eq!(after["records"].as_array().unwrap().len(), 1);
    assert_eq!(after["records"][0]["id"], kept_id);
    for branch in ["vector", "keyword"] {
        let hits = host.search(&a.id, stored_content, None).await.unwrap();
        assert!(hits[branch].as_array().unwrap().iter().all(|row| row["sourceId"] != removed_id));
        assert!(hits[branch].as_array().unwrap().iter().any(|row| row["sourceId"] == kept_id));
    }
    assert_eq!(host.list(&b.id).await.unwrap(), b_records);
    let map: Value = serde_json::from_slice(&std::fs::read(&map_path).unwrap()).unwrap();
    assert_eq!(map[&a.id], before_revoke[&a.id]);
    let count = off.with_db(|db| db.bot_conversation_count(&a.id)).unwrap();
    off.remove_bot(a.id.clone(), count).await.unwrap();
    off.remove_bot(a.id.clone(), count).await.unwrap();
    let map: Value = serde_json::from_slice(&std::fs::read(&map_path).unwrap()).unwrap();
    assert!(map.get(&a.id).is_none());
    assert_eq!(map[&b.id], before_revoke[&b.id]);
    assert!(host.memory_recall(&a.id, INPUT).await.is_none());
    let index = rusqlite::Connection::open_with_flags(
        map_path.with_file_name("baishou_agent.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ).unwrap();
    let remaining: i64 = index.query_row(
        "SELECT COUNT(*) FROM memory_embeddings WHERE vault_id=?",
        [before_revoke[&a.id]["vaultId"].as_str().unwrap()],
        |row| row.get(0),
    ).unwrap();
    assert_eq!(remaining, 0);
    assert_eq!(host.list(&b.id).await.unwrap(), b_records);
    println!("S4: scoped revocation removed {removed_id}; other source {kept_id} survived until Bot deletion");

    let map_before = std::fs::read(&map_path).unwrap();
    kill(status.embedding_pid);
    turn(
        &on,
        &long_b,
        "Synthetic embed unavailable",
        false,
        "complete",
    )
    .await;
    drained(&host, owners).await;
    kill(status.pid);
    turn(
        &on,
        &long_b,
        "Synthetic backend unavailable",
        false,
        "complete",
    )
    .await;
    drained(&host, owners).await;
    assert_eq!(std::fs::read(&map_path).unwrap(), map_before);
    let pending: Value = serde_json::from_slice(
        &std::fs::read(map_path.with_file_name("pending-writes.json")).unwrap(),
    ).unwrap();
    assert_eq!(pending.as_array().unwrap().len(), 2);
    assert!(pending.as_array().unwrap().iter().all(|item| item["bot_id"] == b.id));
    on.replay_baishou_writes().await;
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(map_path.with_file_name("pending-writes.json")).unwrap()).unwrap(),
        pending
    );
    assert!(off.remove_conversation(long_b.clone()).await.is_err());
    assert_eq!(off.with_db(|db| db.conversation_bot(&long_b)).unwrap(), b.id);
    server.abort();
}

#[cfg(debug_assertions)]
const CRASH_INPUT: &str =
    "Synthetic recovery lantern hangs from a bronze hook beside the marble tower.";

#[cfg(debug_assertions)]
const DRAIN_INPUT: &str =
    "Synthetic graceful shutdown keeps a blue bicycle near the asphalt bridge.";

#[cfg(debug_assertions)]
async fn pending_fixture_send(state: &AppState, conversation: &str, text: &str) {
    use hino_chat_core::chat::send;
    use tauri::ipc::Channel;

    let terminal = Arc::new(Mutex::new(Value::Null));
    let capture = terminal.clone();
    let channel = Channel::new(move |event| {
        *capture.lock().unwrap() = event.deserialize::<Value>().unwrap();
        Ok(())
    });
    tokio::time::timeout(
        Duration::from_secs(25),
        send(
            state,
            conversation.into(),
            "claude-code".into(),
            text.into(),
            None,
            Default::default(),
            channel,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(terminal.lock().unwrap()["status"], "complete");
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn pending_write_crash_child() {
    use hino_chat_core::baishou_host::{BaiShouHost, Config};
    use std::{io::Write, path::PathBuf};

    let Some(root) = std::env::var_os("HINO_TEST_PENDING_LANE") else {
        return;
    };
    let root = PathBuf::from(root);
    let mode = std::env::var("HINO_TEST_PENDING_MODE").unwrap();
    let config = Config {
        embed_port: 0,
        ..Config::development(&root).unwrap()
    };
    let host = Arc::new(BaiShouHost::new(config).unwrap());
    let ready = host.status().await.unwrap();
    let state = AppState::new(Ok(Db::open(&root.join("chat.sqlite")).unwrap()))
        .with_baishou_write(host.clone());
    if mode != "hold" {
        let conversation = std::env::var("HINO_TEST_PENDING_CONVERSATION").unwrap();
        let input = if mode == "drain" {
            DRAIN_INPUT
        } else {
            CRASH_INPUT
        };
        pending_fixture_send(&state, &conversation, input).await;
    }
    if mode == "drain" {
        state.drain_baishou_writes().await;
        if let Err(error) = host.shutdown().await {
            eprintln!("S5 fixture backend shutdown: {error:?}");
        }
        return;
    }
    println!("S5_FIXTURE_READY {} {}", ready.pid, ready.embedding_pid);
    std::io::stdout().flush().unwrap();
    // On this current-thread runtime the pending replay cannot run while the
    // fixture waits here. The parent kills this process and its actual Node children.
    let _ = std::io::stdin().read_line(&mut String::new());
}

#[cfg(debug_assertions)]
#[tokio::test]
#[ignore = "requires Windows, the pinned BaiShou bundle, local ONNX, and bundled Claude Agent"]
async fn baishou_pending_writes_survive_process_death_and_graceful_exit() {
    use hino_chat_core::{
        baishou_host::{BaiShouHost, Config},
        models::{AvatarChange, BotInput},
    };
    use std::{
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        path::Path,
        process::Stdio,
    };
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        process::Command,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };

    async fn fixture(root: &Path, mode: &str, conversation: &str) -> tokio::process::Child {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "pending_write_crash_child", "--nocapture"])
            .env("HINO_TEST_PENDING_LANE", root)
            .env("HINO_TEST_PENDING_MODE", mode)
            .env("HINO_TEST_PENDING_CONVERSATION", conversation)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    }

    async fn crash(child: &mut tokio::process::Child) {
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let processes = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let line = lines
                    .next_line()
                    .await
                    .unwrap()
                    .expect("fixture failed before ready");
                let Some((_, pids)) = line.split_once("S5_FIXTURE_READY ") else {
                    continue;
                };
                break pids
                    .split_whitespace()
                    .map(|pid| {
                        let handle =
                            unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid.parse().unwrap()) };
                        assert!(!handle.is_null());
                        unsafe { OwnedHandle::from_raw_handle(handle) }
                    })
                    .collect::<Vec<_>>();
            }
        })
        .await
        .unwrap();
        child.kill().await.unwrap();
        for handle in processes {
            assert_eq!(
                unsafe { WaitForSingleObject(handle.as_raw_handle(), 5000) },
                0
            );
        }
    }

    async fn reopen(config: &Config, root: &Path, stale: bool) -> (Arc<BaiShouHost>, AppState) {
        let host = Arc::new(BaiShouHost::new(config.clone()).unwrap());
        if stale {
            assert_eq!(host.status().await.unwrap_err().code, "STALE_LOCK");
            host.clear_stale_lock_and_restart(true).await.unwrap();
        } else {
            host.status().await.unwrap();
        }
        let state = AppState::new(Ok(Db::open(&root.join("chat.sqlite")).unwrap()))
            .with_baishou_write(host.clone())
            .with_baishou_lifecycle(Ok(host.clone()));
        (host, state)
    }

    fn pending(path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    async fn stop(host: &BaiShouHost, config: &Config) {
        if let Err(error) = host.shutdown().await {
            eprintln!("S5 fixture backend shutdown: {error:?}");
        }
        assert!(!config.data_root.join(".bmb.lock").exists());
        assert!(!config.data_root.join("Vaults/.bmb.lock").exists());
    }

    let upstream = Arc::new(Upstream {
        expected_key: "hino-local-no-key".into(),
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}/v1", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/v1/messages", post(respond))
        .with_state(upstream);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let config = Config {
        embed_port: 0,
        ..Config::development(root).unwrap()
    };
    let queue = config.data_root.join("pending-writes.json");
    let db = Db::open(&root.join("chat.sqlite")).unwrap();
    let model = db
        .save_agent_model(AgentModelInput {
            profile: Default::default(),
            id: None,
            name: "Synthetic pending fixture".into(),
            provider: "custom".into(),
            base_url: origin,
            model_id: MODEL.into(),
            api_key: None,
        })
        .unwrap();
    db.activate_agent_model(&model.id).unwrap();
    let bot = db
        .save_bot(BotInput {
            memory_mode: None,
            id: None,
            name: "Synthetic durable Bot".into(),
            persona: String::new(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    let conversation = db.new_bot_conversation(&bot.id, None).unwrap().id;
    let graceful = db.new_bot_conversation(&bot.id, None).unwrap().id;
    let outage = db.new_bot_conversation(&bot.id, None).unwrap().id;
    drop(db);

    let mut first = fixture(root, "write", &conversation).await;
    crash(&mut first).await;
    let pending_before_ack = pending(&queue);
    assert_eq!(pending_before_ack.as_array().unwrap().len(), 1);
    assert_eq!(pending_before_ack[0]["conversation_id"], conversation);
    assert!(pending_before_ack[0].get("user_text").is_none());
    assert!(pending_before_ack[0].get("reply").is_none());
    let (host, state) = reopen(&config, root, true).await;
    state.replay_baishou_writes().await;
    assert_eq!(pending(&queue), json!([]));
    let saved = host.list(&bot.id).await.unwrap();
    assert_eq!(saved["records"].as_array().unwrap().len(), 1);
    let record_id = saved["records"][0]["id"].as_str().unwrap();
    assert!(host
        .memory_recall(&bot.id, CRASH_INPUT)
        .await
        .unwrap()
        .contains("bronze hook"));
    stop(&host, &config).await;

    // Reintroduce the saved intent to model a store whose acknowledgement
    // was lost before the Hino process exited.
    for cycle in 0..2 {
        if cycle == 1 {
            let index =
                rusqlite::Connection::open(config.data_root.join("baishou_agent.db")).unwrap();
            let removed = index
                .execute(
                    "DELETE FROM memory_embeddings WHERE source_id=?",
                    [record_id],
                )
                .unwrap();
            assert!(
                removed > 0,
                "fixture removes the actual vector while preserving JSONL"
            );
        }
        std::fs::write(&queue, serde_json::to_vec(&pending_before_ack).unwrap()).unwrap();
        crash(&mut fixture(root, "hold", &conversation).await).await;
        let (host, state) = reopen(&config, root, true).await;
        state.replay_baishou_writes().await;
        assert_eq!(host.list(&bot.id).await.unwrap(), saved);
        assert_eq!(pending(&queue), json!([]));
        stop(&host, &config).await;
    }

    let graceful_child = fixture(root, "drain", &graceful).await;
    let result = tokio::time::timeout(Duration::from_secs(30), graceful_child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let (host, state) = reopen(&config, root, false).await;
    assert_eq!(pending(&queue), json!([]));
    let graceful_rows = host.list(&bot.id).await.unwrap();
    assert_eq!(graceful_rows["records"].as_array().unwrap().len(), 2);
    assert_eq!(
        graceful_rows["records"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| { row["content"].as_str().unwrap().contains("blue bicycle") })
            .count(),
        1
    );

    let pid = host.status().await.unwrap().pid;
    let killed = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .output()
        .unwrap();
    assert!(killed.status.success());
    pending_fixture_send(
        &state,
        &outage,
        "Synthetic outage invoice is kept beside a yellow compass.",
    )
    .await;
    state.replay_baishou_writes().await;
    assert_eq!(pending(&queue).as_array().unwrap().len(), 1);
    assert_eq!(host.status().await.unwrap_err().code, "BACKEND_EXITED");
    assert_eq!(host.status().await.unwrap_err().code, "STALE_LOCK");
    host.clear_stale_lock_and_restart(true).await.unwrap();
    state.replay_baishou_writes().await;
    assert_eq!(pending(&queue), json!([]));
    assert_eq!(
        host.list(&bot.id).await.unwrap()["records"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    std::fs::write(&queue, serde_json::to_vec(&pending_before_ack).unwrap()).unwrap();
    state.remove_conversation(conversation).await.unwrap();
    assert_eq!(pending(&queue), json!([]));
    state.replay_baishou_writes().await;
    let after = host.list(&bot.id).await.unwrap();
    assert_eq!(after["records"].as_array().unwrap().len(), 2);
    assert!(!after["records"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["id"] == record_id));
    stop(&host, &config).await;
    server.abort();
}


#[tokio::test]
async fn only_eligible_personal_chats_recall_and_queue_bot_scoped_baishou_memory() {
    use hino_chat_core::{
        baishou_host::{BaiShouHost, Config},
        chat::send_events,
        models::{AvatarChange, BotInput},
    };
    use tokio::sync::Notify;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let data = root.join("memory");
    std::fs::create_dir(&data).unwrap();
    let model = root.join("embed-model/Xenova/paraphrase-multilingual-MiniLM-L12-v2");
    std::fs::create_dir_all(model.join("onnx")).unwrap();
    for file in ["config.json", "tokenizer.json", "tokenizer_config.json", "onnx/model.onnx"] {
        std::fs::write(model.join(file), b"fixture").unwrap();
    }
    let backend = root.join("backend.cjs");
    std::fs::write(&backend, r#"
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const data = process.argv[process.argv.indexOf('--data-root') + 1];
const records = [];
const server = http.createServer(async (req, res) => {
  if (req.headers.authorization !== 'Bearer ' + process.env.BMB_TOKEN) {
    res.writeHead(401).end('{}'); return;
  }
  let body = '';
  for await (const chunk of req) body += chunk;
  const {method, params} = JSON.parse(body);
  fs.appendFileSync(path.join(data, 'requests.log'), method + '\n');
  let result;
  switch (method) {
    case 'ping': result = {ok: true}; break;
    case 'config_set_model': result = {}; break;
    case 'vault_create': result = {id: params.name, name: params.name}; break;
    case 'memory_store':
      result = {id: String(records.length + 1), content: params.content, tags: params.tags || [], vault: params.vaultId};
      records.push(result);
      break;
    case 'memory_list': result = {records: records.filter(record => record.vault === params.vaultId)}; break;
    case 'memory_search': result = {keyword: [], vector: []}; break;
    default: res.writeHead(400).end(JSON.stringify({ok:false,error:method})); return;
  }
  res.setHeader('content-type', 'application/json');
  res.end(JSON.stringify({ok:true,result}));
});
server.listen(0, '127.0.0.1', () => console.log('BACKEND_READY port=' + server.address().port));
process.stdin.resume();
process.stdin.on('end', () => server.close());
"#).unwrap();
    let embed = root.join("embed.cjs");
    std::fs::write(&embed, r#"
const http = require('node:http');
const port = Number(process.argv[2]);
const server = http.createServer(async (req, res) => {
  if (req.headers.authorization !== 'Bearer ' + process.env.HINO_EMBED_TOKEN) {
    res.writeHead(401).end('{}'); return;
  }
  let reply = {ok:true,model:process.env.EMBED_MODEL_ID};
  if (req.url === '/v1/embeddings') {
    let body = '';
    for await (const chunk of req) body += chunk;
    const {input} = JSON.parse(body);
    const items = Array.isArray(input) ? input : [input];
    reply = {data: items.map((_, index) => ({index, embedding: [1, ...Array(383).fill(0)]}))};
  }
  res.setHeader('content-type', 'application/json');
  res.end(JSON.stringify(reply));
});
server.listen(port, '127.0.0.1', () => console.log('[embed-server] listening on http://127.0.0.1:' + port + ' fixture'));
"#).unwrap();
    let host = Arc::new(BaiShouHost::new(Config {
        node: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/agent-sdk/node.exe"),
        bundle: backend,
        embed_server: embed,
        rerank_model: None,
        data_root: data.clone(),
        embed_port: 0,
        startup_timeout: Duration::from_secs(10),
        runtime_support: None,
    }).unwrap());
    let fact = "PERSONAL_FACT: I prefer jasmine tea with no sugar.";
    host.store("hino", fact, None).await.unwrap();
    host.list("hino").await.unwrap();

    let upstream = Arc::new(Upstream { expected_key: "hino-local-no-key".into(), ..Default::default() });
    let seen = upstream.clone();
    let extracting = Arc::new(Notify::new());
    let extracted = extracting.clone();
    let release = Arc::new(Notify::new());
    let wait = release.clone();
    let app = Router::new()
        .route("/v1/messages", post(move |uri: OriginalUri, headers: HeaderMap, body: Json<Value>| {
            let (seen, extracted, wait) = (seen.clone(), extracted.clone(), wait.clone());
            async move {
                if body["max_tokens"] == 450 && body["stream"].is_null() {
                    extracted.notify_one();
                    wait.notified().await;
                    return Json(json!({"content":[{"type":"text","text":"[\"I brew jasmine tea every morning.\"]"}]})).into_response();
                }
                respond(State(seen), uri, headers, body).await
            }
        }))
        .route("/v1/messages/count_tokens", post(|| async { Json(json!({"input_tokens":20})) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let db = Db::open(&root.join("chat.sqlite")).unwrap();
    db.save_agent_model(AgentModelInput {
        profile: Default::default(), id: None, name: "Fixture".into(),
        provider: "custom".into(), base_url, model_id: MODEL.into(), api_key: None,
    }).unwrap();
    let personal = db.new_conversation(None).unwrap();
    let task = db.new_bot_conversation_with_agent("hino", None, None, Some("agent_task")).unwrap();
    let child = db.save_bot(BotInput {
        memory_mode: None, id: None, name: "Child".into(), persona: String::new(), avatar: AvatarChange::Keep,
    }).unwrap();
    let child_chat = db.new_bot_conversation(&child.id, None).unwrap();
    for (conv, expected) in [(&personal, true), (&task, false), (&child_chat, false)] {
        assert_eq!(db.conversation_allows_baishou(&conv.id).unwrap(), expected);
    }
    let state = AppState::new(Ok(db)).with_baishou_recall(host.clone()).with_baishou_write(host.clone());
    let log = data.join("requests.log");
    let queue = data.join("pending-writes.json");
    let before = std::fs::read_to_string(&log).unwrap();
    for (conv, expected) in [(&task, false), (&child_chat, false), (&personal, true)] {
        upstream.seen.lock().unwrap().clear();
        let mut finished = false;
        tokio::time::timeout(Duration::from_secs(25), send_events(
            &state, &conv.id, "claude-code", "What tea do I prefer?", None,
            &mut |event| {
                if event.kind == "failed" { panic!("{:?}", event.error); }
                finished |= event.kind == "finished";
                Ok(())
            },
            |_, _| async { Ok(reqwest::Client::builder().no_proxy().build().unwrap()) },
        )).await.unwrap().unwrap();
        assert!(finished);
        let wire = upstream.seen.lock().unwrap().iter().any(|(_, body)| body.to_string().contains(fact));
        assert_eq!(wire, expected);
        if !expected {
            assert_eq!(std::fs::read_to_string(&log).unwrap(), before);
            assert!(!queue.exists());
        }
    }

    tokio::time::timeout(Duration::from_secs(8), extracting.notified()).await.unwrap();
    let pending: Vec<Value> = serde_json::from_slice(&std::fs::read(&queue).unwrap()).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["conversation_id"], personal.id);
    release.notify_one();
    state.replay_baishou_writes().await;
    let records = host.list("hino").await.unwrap();
    assert!(records["records"].as_array().unwrap().iter().any(|record| record["content"] == "I brew jasmine tea every morning."));
    let hino_count = records["records"].as_array().unwrap().len();
    state.with_db(|db| {
        db.save_bot(BotInput {
            memory_mode: Some("baishou".into()), id: Some(child.id.clone()),
            name: child.name.clone(), persona: child.persona.clone(), avatar: AvatarChange::Keep,
        })?;
        Ok(())
    }).unwrap();
    let child_fact = "CHILD_FACT: I ferment oolong tea.";
    host.store(&child.id, child_fact, None).await.unwrap();
    upstream.seen.lock().unwrap().clear();
    tokio::time::timeout(Duration::from_secs(25), send_events(
        &state, &child_chat.id, "claude-code", "What tea do I prefer?", None,
        &mut |event| {
            if event.kind == "failed" { panic!("{:?}", event.error); }
            Ok(())
        },
        |_, _| async { Ok(reqwest::Client::builder().no_proxy().build().unwrap()) },
    )).await.unwrap().unwrap();
    {
        let seen = upstream.seen.lock().unwrap();
        assert!(seen.iter().any(|(_, body)| body.to_string().contains(child_fact)));
        assert!(!seen.iter().any(|(_, body)| body.to_string().contains(fact)));
    }
    tokio::time::timeout(Duration::from_secs(8), extracting.notified()).await.unwrap();
    let pending: Vec<Value> = serde_json::from_slice(&std::fs::read(&queue).unwrap()).unwrap();
    assert_eq!(pending[0]["bot_id"], child.id);
    assert_eq!(pending[0]["conversation_id"], child_chat.id);
    release.notify_one();
    state.replay_baishou_writes().await;
    assert_eq!(host.list("hino").await.unwrap()["records"].as_array().unwrap().len(), hino_count);
    let child_records = host.list(&child.id).await.unwrap();
    assert!(child_records["records"].as_array().unwrap().iter()
        .any(|record| record["content"] == "I brew jasmine tea every morning."));
    host.shutdown().await.unwrap();
    server.abort();
}
