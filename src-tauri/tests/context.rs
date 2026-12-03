use hino_chat_core::{
    chat::{send_events, AppState},
    context::{ContextAssembler, ContextError, Material, ModelProfile},
};
use hino_chat_core::{db::Db, memory::*, models::*};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn setup() -> (tempfile::TempDir, Db, String, String) {
    setup_at("http://127.0.0.1:9/v1")
}
fn setup_at(base: &str) -> (tempfile::TempDir, Db, String, String) {
    let (dir, db, c, m) = setup_without_authorization(base);
    let route = db.memory_chat_authorization("hino", &m).unwrap();
    db.set_memory_chat_authorization("hino", &m, Some(&route.confirmation)).unwrap();
    (dir, db, c, m)
}
fn setup_without_authorization(base: &str) -> (tempfile::TempDir, Db, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("synthetic.sqlite")).unwrap();
    let p = db
        .save_provider(ProviderInput {
            id: None,
            name: "mock".into(),
            base_url: base.into(),
            api_key: None,
            models: vec![ModelInput {
                id: None,
                model_id: "mock".into(),
                name: "mock".into(),
            }],
        })
        .unwrap();
    let c = db.new_conversation(Some(&p.models[0].id)).unwrap();
    (dir, db, c.id, p.models[0].id.clone())
}

#[test]
fn known_window_budget_preserves_mandatory() {
    let (dir, db, c, m) = setup();
    let sql = rusqlite::Connection::open(dir.path().join("synthetic.sqlite")).unwrap();
    sql.execute(
        "INSERT INTO model_profiles(model_entry_id,window_tokens) VALUES(?,4096)",
        [&m],
    )
    .unwrap();
    assert!(
        db.start_turn(&c, &m, &"长".repeat(2000)).is_err(),
        "mandatory overflow must not create a turn"
    );
    assert!(db.messages(&c, None).unwrap().is_empty());
}

#[test]
fn current_history_and_assistant_echo_filtered() {
    let (_dir, db, c, m) = setup();
    let (a, _, _, _) = db.start_turn(&c, &m, "private source").unwrap();
    db.finish(&a, "private echo", "complete", None).unwrap();
    let (echo, _, _, _) = db.start_turn(&c, &m, "followup").unwrap();
    db.finish(&echo, "identified later echo", "complete", None)
        .unwrap();
    let user = db
        .messages(&c, None)
        .unwrap()
        .into_iter()
        .find(|x| x.role == "user")
        .unwrap();
    let scope = db.memory_store().scope("hino").unwrap();
    db.memory_store()
        .apply_user_mutation(
            &scope,
            UserMutation::RemoveSource {
                operation_id: "remove".into(),
                message_id: user.id,
            },
        )
        .unwrap();
    let (_, _, wire, _) = db.start_turn(&c, &m, "safe new input").unwrap();
    assert_eq!(wire.len(), 1, "private source and echo must both be absent");
    assert_eq!(wire[0].content, "safe new input");
}

#[test]
fn unresolved_scope_keeps_old_history_private() {
    let (_dir, db, c, m) = setup();
    let (assistant, _, _, _) = db.start_turn(&c, &m, "prior history").unwrap();
    db.finish(&assistant, "prior reply", "complete", None).unwrap();
    let scope = db.memory_store().scope("hino").unwrap();
    db.memory_store()
        .begin_privacy(&scope, "unresolved", vec![], true)
        .unwrap();
    if cfg!(feature = "legacy-memory") {
        assert!(db.start_turn(&c, &m, "draft").is_err());
    } else {
        let input = db.context_input(&c, &m, "draft").unwrap();
        assert!(input.turns.is_empty());
        assert_eq!(input.recall_notes.len(), 1);
    }
    assert_eq!(db.messages(&c, None).unwrap().len(), 2);
    db.memory_store()
        .cancel_privacy(&scope, "unresolved")
        .unwrap();
    assert!(db.start_turn(&c, &m, "draft").is_ok());
}

#[cfg(not(feature = "legacy-memory"))]
#[test]
fn paused_context_withholds_old_recall_and_later_echoes_but_preserves_their_history() {
    let (dir, db, c, m) = setup();
    let (recalled, _, _, _) = db.start_turn(&c, &m, "old recall request").unwrap();
    db.finish(&recalled, "old injected reply", "complete", None).unwrap();
    let (echo, _, _, _) = db.start_turn(&c, &m, "old follow-up").unwrap();
    db.finish(&echo, "old echo", "complete", None).unwrap();
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let memory = store.apply_user_mutation(&scope, UserMutation::Add {
        operation_id: id(),
        draft: MemoryDraft::fact("old long-term evidence", vec![]),
    }).unwrap().affected_ids.remove(0);
    let sql = rusqlite::Connection::open(dir.path().join("synthetic.sqlite")).unwrap();
    sql.execute(
        "INSERT INTO message_context_links(bot_id,assistant_message_id,kind,source_ref,source_version)
         VALUES('hino',?,'memory',?,1)",
        [&recalled, &memory],
    ).unwrap();
    let (new, _, wire, _) = db.start_turn(&c, &m, "new request").unwrap();
    assert_eq!(wire.len(), 1);
    assert_eq!(wire[0].content, "new request");
    db.finish(&new, "new reply", "complete", None).unwrap();
    let (_, _, next, _) = db.start_turn(&c, &m, "new follow-up").unwrap();
    assert_eq!(next.iter().map(|message| message.content.as_str()).collect::<Vec<_>>(),
        ["new request", "new reply", "new follow-up"]);
    assert_eq!(db.messages(&c, None).unwrap().len(), 8);
}

#[test]
fn privacy_commit_cancels_inflight_request_without_waiting_for_delta() {
    let (_dir, db, c, m) = setup();
    let state = hino_chat_core::chat::AppState::new(Ok(db));
    let cancel = tokio_util::sync::CancellationToken::new();
    state
        .prepare("r", &c, &m, "inflight", cancel.clone())
        .unwrap();
    state
        .with_db(|db| {
            let scope = db.memory_store().scope("hino").unwrap();
            db.memory_store()
                .begin_privacy(&scope, "hold", vec![], true)
                .unwrap();
            Ok(())
        })
        .unwrap();
    assert!(
        cancel.is_cancelled(),
        "privacy commit must cancel even a stalled network request"
    );
}

fn material(kind: &str, id: &str, n: usize) -> Material {
    let content = "x".repeat(n);
    Material {
        evidence: None,
        history: None,
        group: None,
        kind: kind.into(),
        id: id.into(),
        revision: 1,
        digest: content_digest(&content),
        message: WireMessage {
            role: "user".into(),
            content,
        },
    }
}
#[test]
fn unknown_window_limits_optional_injection_and_contiguous_turns() {
    let (_dir, db, c, m) = setup();
    let mut input = db.context_input(&c, &m, "current").unwrap();
    input.profile.window = Some(4096);
    input.profile.window_source = "fallback".into();
    input.memories = vec![
        material("memory", "m1", 2000),
        material("memory", "m2", 80),
    ];
    input.excerpts = vec![
        material("message", "h1", 920),
        material("message", "h2", 120),
    ];
    input.turns = vec![
        vec![material("message", "old-small", 20)],
        vec![material("message", "large-gap", 32000)],
        vec![material("message", "r1", 160)],
        vec![material("message", "r2", 160)],
    ];
    let p = ContextAssembler::assemble(input, None).unwrap();
    assert_eq!(p.notice.memory_count, 1); // 505; next would cross 512.
    assert_eq!(p.notice.excerpt_count, 1); // 235 => aggregate 740; next exceeds 768.
    assert_eq!(p.notice.history_turns, 2);
    assert_eq!(p.notice.omitted_turns, 2); // Never jump the large turn to fit old-small.
    assert_eq!(p.notice.mode, "unknown");
    assert!(p
        .notice
        .reasons
        .iter()
        .any(|r| r.contains("模型窗口未识别")));
    assert!(p.notice.estimated_input <= p.notice.input_limit);
}
#[test]
fn raw_verification_evidence_has_priority_over_optional_summary_when_budget_competes() {
    let (_dir, db, c, m) = setup();
    let mut input = db.context_input(&c, &m, "以前的安排").unwrap();
    input.profile.window = Some(4096);
    input.profile.window_source = "manual".into();
    input.memories = vec![material("memory", "summary", 4800)];
    let mut excerpt = material("history", "raw", 160);
    excerpt.history = Some(hino_chat_core::memory::HistoryExcerpt {
        message_id: "raw".into(),
        conversation_id: "old".into(),
        recorded_at: "2025-01-02T00:00:00Z".into(),
        role: "user".into(),
        revision: 1,
        char_offset: 0,
        char_length: 80,
        text: "x".repeat(160),
    });
    input.excerpts = vec![excerpt];
    let p = ContextAssembler::assemble(input, None).unwrap();
    assert_eq!(p.notice.excerpt_count, 1);
    assert_eq!(p.notice.memory_count, 0);
}

#[cfg(feature = "legacy-memory")]
#[tokio::test]
async fn raw_history_real_post_is_scoped_and_deleted_sources_are_absent_from_later_posts() {
    let (url, requests, server) = mock_api(false).await;
    let (dir, db, c, m) = setup_at(&url);
    let sql = rusqlite::Connection::open(dir.path().join("synthetic.sqlite")).unwrap();
    sql.execute_batch("PRAGMA foreign_keys=ON; INSERT INTO conversations(id,title,bot_id,updated_at) VALUES('old-history','synthetic','hino','now'); INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES('raw-source','old-history','old-turn','user','2024-12-08 灯塔集合时间9点，入口2号门。','complete','synthetic','2025-03-12T10:30:00+08:00');").unwrap();
    let scope = db.memory_store().scope("hino").unwrap();
    while !db
        .memory_store()
        .history_index_status(&scope)
        .unwrap()
        .complete
    {
        let b = db.memory_store().prepare_history_batch(&scope).unwrap();
        db.memory_store()
            .commit_history_batch(&scope, b.tokenize())
            .unwrap();
    }
    let state = AppState::new(Ok(db));
    send_events(
        &state,
        &c,
        &m,
        "以前灯塔几点集合，从哪个入口",
        None,
        &mut |_| Ok(()),
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    let first = requests.lock().unwrap()[0].to_string();
    assert!(first.contains("2号门"));
    assert!(first.contains("2025-03-12"));
    assert!(first.contains("2024-12-08"));
    state
        .with_db(|db| db.delete_conversation("old-history"))
        .unwrap();
    let next = state.with_db(|db| db.new_conversation(Some(&m))).unwrap();
    send_events(
        &state,
        &next.id,
        &m,
        "以前灯塔几点集合，从哪个入口",
        None,
        &mut |_| Ok(()),
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert!(!requests.lock().unwrap()[1].to_string().contains("2号门"));
    let bot = state
        .with_db(|db| {
            db.save_bot(BotInput {
                id: None,
                name: "Other".into(),
                persona: "other persona".into(),
                avatar: AvatarChange::Keep,
            })
        })
        .unwrap();
    let other = state.new_conversation(&bot.id, Some(&m)).unwrap();
    send_events(
        &state,
        &other.id,
        &m,
        "以前灯塔几点集合，从哪个入口",
        None,
        &mut |_| Ok(()),
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert!(!requests.lock().unwrap()[2].to_string().contains("2号门"));
    assert_eq!(requests.lock().unwrap().len(), 3);
    server.abort();
}
#[test]
fn unknown_window_large_mandatory_choice_is_bound_to_payload_epoch_and_config() {
    let (_dir, db, c, m) = setup();
    let text = "长输入".repeat(12000);
    let binding = match ContextAssembler::assemble(db.context_input(&c, &m, &text).unwrap(), None)
        .unwrap_err()
    {
        ContextError::CompatibilityChoice { binding, .. } => binding,
        e => panic!("{e:?}"),
    };
    let p = ContextAssembler::assemble(db.context_input(&c, &m, &text).unwrap(), Some(&binding))
        .unwrap();
    assert_eq!(p.messages().last().unwrap().content, text);
    assert_eq!(p.notice.memory_count, 0);
    assert!(ContextAssembler::assemble(
        db.context_input(&c, &m, &format!("{text}!")).unwrap(),
        Some(&binding)
    )
    .is_err());
    let scope = db.memory_store().scope("hino").unwrap();
    db.memory_store()
        .begin_privacy(&scope, "hold", vec![], true)
        .unwrap();
    if cfg!(feature = "legacy-memory") {
        assert!(db.context_input(&c, &m, &text).is_err());
    } else {
        let isolated = db.context_input(&c, &m, &text).unwrap();
        assert!(isolated.turns.is_empty());
        assert!(ContextAssembler::assemble(isolated, Some(&binding)).is_err());
    }
    db.memory_store().cancel_privacy(&scope, "hold").unwrap();
    assert!(
        ContextAssembler::assemble(db.context_input(&c, &m, &text).unwrap(), Some(&binding))
            .is_err()
    );
    let mut known = db.context_input(&c, &m, &text).unwrap();
    known.profile.window = Some(4096);
    known.profile.window_source = "manual".into();
    assert!(matches!(
        ContextAssembler::assemble(known, Some(&binding)),
        Err(ContextError::KnownLimit { .. })
    ));
}
#[test]
fn known_window_preserves_persona_current_and_two_legal_turns() {
    let (_dir, db, _c, m) = setup();
    let bot = db
        .save_bot(BotInput {
            id: None,
            name: "A".into(),
            persona: "完整人格\n不得裁剪".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    let c = db.new_bot_conversation(&bot.id, Some(&m)).unwrap();
    for text in ["old", "recent1", "recent2"] {
        let (a, _, _, _) = db.start_turn(&c.id, &m, text).unwrap();
        db.finish(&a, "answer", "complete", None).unwrap();
    }
    let mut input = db.context_input(&c.id, &m, "  current\n完整  ").unwrap();
    input.profile = ModelProfile {
        window: Some(4096),
        window_source: "manual".into(),
        ..Default::default()
    };
    let p = ContextAssembler::assemble(input, None).unwrap();
    assert_eq!(
        p.messages()[0].content,
        "你扮演的人物名称是「A」。\n\n完整人格\n不得裁剪"
    );
    assert_eq!(p.messages().last().unwrap().content, "  current\n完整  ");
    assert_eq!(p.notice.input_limit, 1780); // (4096-2048) minus 15% estimate margin.
    assert_eq!(p.notice.history_turns, 3);
}

#[test]
fn known_window_evidence_is_reserved_before_optional_history_and_required_references_never_drop() {
    let (_dir, db, c, m) = setup();
    let mut input = db.context_input(&c, &m, "current").unwrap();
    input.profile.window = Some(32768);
    input.profile.window_source = "manual".into();
    input.memories = vec![
        material("memory", "m1", 6100),
        material("memory", "m2", 80),
    ];
    input.excerpts = vec![
        material("message", "h1", 1960),
        material("message", "h2", 120),
    ];
    input.turns = vec![
        vec![material("message", "old", 100000)],
        vec![material("message", "r1", 160)],
        vec![material("message", "r2", 160)],
    ];
    let p = ContextAssembler::assemble(input, None).unwrap();
    assert_eq!(p.notice.input_limit, 26713); // (32768-2048) minus 15% estimate margin.
    assert_eq!(p.notice.memory_count, 1); // 1505, cannot add another 25 under 1536.
    assert_eq!(p.notice.excerpt_count, 1); // 510, aggregate 2030 under 2048.
    assert_eq!(p.notice.history_turns, 2); // Evidence retained before optional 15000 turn.
    assert_eq!(p.notice.omitted_turns, 1);
    let mut required = db.context_input(&c, &m, "current").unwrap();
    required.profile.window = Some(4096);
    required.profile.window_source = "manual".into();
    required.references = vec![material("message", "required", 8000)];
    assert!(matches!(
        ContextAssembler::assemble(required, None),
        Err(ContextError::KnownLimit { .. })
    ));
}

fn direct_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .unwrap()
}

#[tokio::test]
async fn short_text_tail_is_visible_before_the_upstream_finishes() {
    use futures_util::StreamExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let router = axum::Router::new().route("/v1/chat/completions", axum::routing::post(|| async {
        let stream = futures_util::stream::once(async {
            tokio::time::sleep(std::time::Duration::from_millis(35)).await;
            Ok::<_, std::convert::Infallible>("data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"second\"}}]}\n\n")
        }).chain(futures_util::stream::pending());
        axum::response::Response::builder().header("content-type", "text/event-stream")
            .body(axum::body::Body::from_stream(stream)).unwrap()
    }));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let (_dir, db, c, m) = setup_at(&url);
    let state = AppState::new(Ok(db));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut sink = |event: ChatEvent| { tx.send(event).unwrap(); Ok(()) };
    let sending = send_events(&state, &c, &m, "hello", None, &mut sink, |_, _| async { Ok(direct_client()) });
    let watching = async {
        let received = tokio::time::timeout(std::time::Duration::from_millis(750), async {
            let mut text = String::new();
            while let Some(event) = rx.recv().await {
                if event.kind == "delta" { text.push_str(event.delta.as_deref().unwrap()); }
                if text == "firstsecond" { return; }
            }
            panic!("event stream ended without the complete text");
        }).await;
        let request = state.active.lock().unwrap().as_ref().unwrap().request_id.clone();
        state.cancel(&request).unwrap();
        received
    };
    let (sent, received) = tokio::join!(sending, watching);
    sent.unwrap();
    server.abort();
    assert!(received.is_ok(), "the last text delta must not wait for another token or final result");
}
async fn mock_api(
    hold: bool,
) -> (
    String,
    Arc<Mutex<Vec<serde_json::Value>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(vec![]));
    let records = requests.clone();
    let task = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let records = records.clone();
            tokio::spawn(async move {
                let mut request = vec![];
                let mut buffer = [0; 4096];
                loop {
                    let n = socket.read(&mut buffer).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..n]);
                    if let Some(pos) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&request[..pos]);
                        let len = header
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|n| n.trim().parse::<usize>().unwrap())
                            })
                            .unwrap();
                        if request.len() >= pos + 4 + len {
                            records.lock().unwrap().push(
                                serde_json::from_slice(&request[pos + 4..pos + 4 + len]).unwrap(),
                            );
                            break;
                        }
                    }
                }
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Request-Id: synthetic-chat-ack\r\nConnection: close\r\n\r\n").await.unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(35)).await;
                if socket
                    .write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n")
                    .await
                    .is_err()
                {
                    return;
                }
                if hold {
                    let mut b = [0; 1];
                    let _ = socket.read(&mut b).await;
                } else {
                    let _ = socket.write_all(b"data: [DONE]\n\n").await;
                }
            });
        }
    });
    (url, requests, task)
}

#[cfg(feature = "legacy-memory")]
#[tokio::test]
async fn chat_uses_only_current_input_until_history_is_separately_authorized() {
    let (url, requests, server) = mock_api(false).await;
    let (dir, db, c, m) = setup_without_authorization(&url);
    let sql = rusqlite::Connection::open(dir.path().join("synthetic.sqlite")).unwrap();
    let (assistant, _, _, _) = db.start_turn(&c, &m, "合成历史不应默认外传").unwrap();
    db.finish(&assistant, "记下了测试码777", "complete", None).unwrap();
    let state = AppState::new(Ok(db));
    send_events(&state, &c, &m, "合成新输入", None, &mut |_| Ok(()), |_, _| async {
        Ok(direct_client())
    }).await.unwrap();
    let first = {
        let data = requests.lock().unwrap();
        data[0]["messages"].as_array().unwrap().clone()
    };
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["content"], "合成新输入");
    assert_eq!(sql.query_row("SELECT count(*) FROM memory_remote_deliveries", [], |r| r.get::<_,i64>(0)).unwrap(), 0);

    let route = state.with_db(|db| db.memory_chat_authorization("hino", &m)).unwrap();
    assert!(route.expires_at.is_none());
    assert!(state.with_db(|db| db.set_memory_chat_authorization("hino", &m, Some("wrong-recipient"))).is_err());
    state.with_db(|db| db.set_memory_chat_authorization("hino", &m, Some(&route.confirmation))).unwrap();
    send_events(&state, &c, &m, "请回忆合成历史", None, &mut |_| Ok(()), |_, _| async {
        Ok(direct_client())
    }).await.unwrap();
    assert!(requests.lock().unwrap()[1].to_string().contains("测试码777"));
    let delivery: (String, i64, String, i64) = sql.query_row(
        "SELECT purpose,source_count,payload_mac,length(provider_ack_mac) FROM memory_remote_deliveries",
        [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
    ).unwrap();
    assert_eq!(delivery.0, "chat_context");
    assert!(delivery.1 >= 2);
    assert_eq!(delivery.2.len(), 64);
    assert_eq!(delivery.3, 64);
    assert_eq!(sql.query_row("SELECT count(*) FROM memory_daily_budget", [], |r| r.get::<_,i64>(0)).unwrap(), 0);

    send_events(&state, &c, &m, "撤授权竞态", None, &mut |_| Ok(()), |_, _| async {
        state.with_db(|db| db.set_memory_chat_authorization("hino", &m, None))?;
        Ok(direct_client())
    }).await.unwrap();
    assert_eq!(requests.lock().unwrap().len(), 2);
    send_events(&state, &c, &m, "撤授权后仍可对话", None, &mut |_| Ok(()), |_, _| async {
        Ok(direct_client())
    }).await.unwrap();
    assert_eq!(requests.lock().unwrap()[2]["messages"].as_array().unwrap().len(), 1);
    assert!(state.with_db(|db| db.messages(&c, None)).unwrap().iter()
        .any(|message| message.content == "合成历史不应默认外传"));
    server.abort();
}

#[cfg(feature = "legacy-memory")]
#[tokio::test]
async fn l_http_local_controls_pending_block_and_confirmed_forget_filter_wire() {
    let (url, requests, server) = mock_api(false).await;
    let (_dir, db, c, m) = setup_at(&url);
    let (a, _, _, _) = db.start_turn(&c, &m, "private azure coffee fact").unwrap();
    db.finish(&a, "identified private azure echo", "complete", None)
        .unwrap();
    let user = db
        .messages(&c, None)
        .unwrap()
        .into_iter()
        .find(|v| v.role == "user")
        .unwrap();
    let s = db.memory_store();
    let scope = s.scope("hino").unwrap();
    let plan = s
        .validate_insert(
            &scope,
            MemoryDraft::fact(
                "private azure coffee fact",
                vec![SourceInput::Message {
                    message_id: user.id,
                    support: SupportKind::Full,
                }],
            ),
        )
        .unwrap();
    let memory = s.commit(plan.expected_versions(), plan).unwrap().memory;
    let state = AppState::new(Ok(db));
    let mut local = vec![];
    send_events(
        &state,
        &c,
        &m,
        "忘记azure",
        None,
        &mut |e| {
            local.push(e);
            Ok(())
        },
        |_, _| async { panic!("no proxy for controls") },
    )
    .await
    .unwrap();
    assert_eq!(local[0].kind, "local_control");
    assert!(requests.lock().unwrap().is_empty());
    let op = local[0].control.clone().unwrap();
    let mut blocked = vec![];
    send_events(
        &state,
        &c,
        &m,
        "safe conversation",
        None,
        &mut |e| {
            blocked.push(e);
            Ok(())
        },
        |_, _| async { panic!("pending privacy must block") },
    )
    .await
    .unwrap();
    assert!(blocked.iter().any(|e| e.kind == "blocked"));
    assert!(requests.lock().unwrap().is_empty());
    state
        .with_db(|db| {
            db.resolve_memory_control(
                "hino",
                &op.operation_id,
                op.revision,
                ControlResolution::Confirm {
                    selected: vec![memory.reference().into()],
                    content: None,
                    epistemic: None,
                },
            )
        })
        .unwrap();
    send_events(
        &state,
        &c,
        &m,
        "safe conversation",
        None,
        &mut |_| Ok(()),
        |_, _| async { Ok(reqwest::Client::new()) },
    )
    .await
    .unwrap();
    let wire = serde_json::to_string(&requests.lock().unwrap()[0]).unwrap();
    assert!(!wire.contains("azure"));
    assert!(!wire.contains("忘记"));
    assert!(!wire.contains("identified private"));
    assert_eq!(requests.lock().unwrap().len(), 1);
    server.abort();
}

#[test]
fn l_remention_authorizes_current_input_without_reactivating_old_extraction() {
    let (_dir, db, c, m) = setup();
    let s = db.memory_store();
    let scope = s.scope("hino").unwrap();
    let r = s
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: "add-private".into(),
                draft: MemoryDraft::fact("private coffee", vec![]),
            },
        )
        .unwrap();
    let old = s.inspect(&scope, &r.affected_ids[0]).unwrap();
    s.apply_user_mutation(
        &scope,
        UserMutation::Delete {
            operation_id: "forget-private".into(),
            target: old.reference(),
        },
    )
    .unwrap();
    let input = db.context_input(&c, &m, "我又想说private coffee").unwrap();
    assert!(input.recall_notes.iter().any(|s| s.contains("重新提及")));
    let (assistant, _, wire, _) = db.start_turn(&c, &m, "我又想说private coffee").unwrap();
    assert!(wire.iter().any(|v| v.content == "我又想说private coffee"));
    db.finish(&assistant, "private coffee is back", "complete", None)
        .unwrap();
    let sql = rusqlite::Connection::open(_dir.path().join("synthetic.sqlite")).unwrap();
    assert_eq!(
        sql.query_row(
            "SELECT count(*) FROM message_ai_state WHERE evidence_allowed=0",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        s.inspect(&scope, &old.id).unwrap().status,
        MemoryStatus::Forgotten
    );
    let later = db.context_input(&c, &m, "你好").unwrap();
    assert!(later
        .turns
        .iter()
        .flatten()
        .all(|v| !v.message.content.contains("private coffee")));
}

#[test]
fn l_forgetting_memory_also_tracks_its_distinct_raw_source_on_remention() {
    let (_dir, db, c, m) = setup();
    let s = db.memory_store();
    let scope = s.scope("hino").unwrap();
    let (a, _, _, _) = db.start_turn(&c, &m, "我喜欢喝咖啡，不加糖").unwrap();
    db.finish(&a, "收到", "complete", None).unwrap();
    let u = db
        .messages(&c, None)
        .unwrap()
        .into_iter()
        .find(|v| v.role == "user")
        .unwrap();
    let p = s
        .validate_insert(
            &scope,
            MemoryDraft::fact(
                "偏好无糖咖啡",
                vec![SourceInput::Message {
                    message_id: u.id,
                    support: SupportKind::Full,
                }],
            ),
        )
        .unwrap();
    let memory = s.commit(p.expected_versions(), p).unwrap().memory;
    s.apply_user_mutation(
        &scope,
        UserMutation::Delete {
            operation_id: "forget-distinct".into(),
            target: memory.reference(),
        },
    )
    .unwrap();
    assert!(db
        .context_input(&c, &m, "我喜欢喝咖啡，不加糖")
        .unwrap()
        .recall_notes
        .iter()
        .any(|v| v.contains("重新提及")));
}

#[cfg(feature = "legacy-memory")]
#[tokio::test]
async fn l_http_natural_forget_during_stream_cancels_without_a_second_post() {
    let (url, requests, server) = mock_api(true).await;
    let (_dir, db, c, m) = setup_at(&url);
    let state = Arc::new(AppState::new(Ok(db)));
    let signal = Arc::new(tokio::sync::Notify::new());
    let streamed = signal.clone();
    let s = state.clone();
    let conv = c.clone();
    let model = m.clone();
    let generation = tokio::spawn(async move {
        let mut events = vec![];
        send_events(
            &s,
            &conv,
            &model,
            "private amber detail",
            None,
            &mut |e| {
                if e.kind == "delta" {
                    streamed.notify_one();
                }
                events.push(e);
                Ok(())
            },
            |_, _| async { Ok(reqwest::Client::new()) },
        )
        .await
        .unwrap();
        events
    });
    tokio::time::timeout(std::time::Duration::from_secs(3), signal.notified())
        .await
        .unwrap();
    let mut local = vec![];
    send_events(
        &state,
        &c,
        &m,
        "忘记：private amber detail",
        None,
        &mut |e| {
            local.push(e);
            Ok(())
        },
        |_, _| async { panic!("local forget cannot resolve API") },
    )
    .await
    .unwrap();
    assert_eq!(local[0].kind, "local_control");
    assert_eq!(
        local[0].control.as_ref().unwrap().status,
        "blocked_until_resolution"
    );
    let events = tokio::time::timeout(std::time::Duration::from_secs(3), generation)
        .await
        .unwrap()
        .unwrap();
    assert!(events.iter().any(|e| e.kind == "privacy_cancelled"));
    assert_eq!(requests.lock().unwrap().len(), 1);
    server.abort();
}

#[tokio::test]
async fn l_http_remention_is_sent_once_and_never_enters_the_next_payload() {
    let (url, requests, server) = mock_api(false).await;
    let (_dir, db, c, m) = setup_at(&url);
    let s = db.memory_store();
    let scope = s.scope("hino").unwrap();
    let r = s
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: "private-add".into(),
                draft: MemoryDraft::fact("private amber detail", vec![]),
            },
        )
        .unwrap();
    let old = s.inspect(&scope, &r.affected_ids[0]).unwrap();
    s.apply_user_mutation(
        &scope,
        UserMutation::Delete {
            operation_id: "private-delete".into(),
            target: old.reference(),
        },
    )
    .unwrap();
    let state = AppState::new(Ok(db));
    for text in ["重新提到private amber detail", "你好"] {
        send_events(&state, &c, &m, text, None, &mut |_| Ok(()), |_, _| async {
            Ok(reqwest::Client::new())
        })
        .await
        .unwrap();
    }
    let records = requests.lock().unwrap();
    assert_eq!(records.len(), 2);
    assert!(records[0].to_string().contains("private amber detail"));
    assert!(!records[1].to_string().contains("private amber detail"));
    server.abort();
}

#[tokio::test]
async fn unknown_window_model_keeps_basic_chat_stop_and_continue() {
    let (url, requests, server) = mock_api(true).await;
    let (_dir, db, c, m) = setup_at(&url);
    let state = AppState::new(Ok(db));
    let mut events = vec![];
    send_events(
        &state,
        &c,
        &m,
        "hello",
        None,
        &mut |e| {
            if e.kind == "delta" {
                state.cancel(&e.request_id).unwrap();
            }
            events.push(e);
            Ok(())
        },
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert_eq!(events.last().unwrap().kind, "stopped");
    assert!(events.iter().any(|e| e.kind == "preparing"));
    assert_eq!(
        state.with_db(|db| db.messages(&c, None)).unwrap()[1].content,
        "partial"
    );
    send_events(
        &state,
        &c,
        &m,
        "continue",
        None,
        &mut |e| {
            if e.kind == "delta" {
                state.cancel(&e.request_id).unwrap();
            }
            Ok(())
        },
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    let records = requests.lock().unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].as_object().unwrap().len(), 3);
    assert_eq!(records[1]["messages"][1]["content"], "partial");
    assert_eq!(records[1]["messages"][2]["content"], "continue");
    server.abort();
}

fn hold_privacy(state: &AppState) {
    state
        .with_db(|db| {
            let s = db.memory_store();
            let scope = s.scope("hino").unwrap();
            s.begin_privacy(&scope, "hold", vec![], true).unwrap();
            Ok(())
        })
        .unwrap();
}

#[cfg(feature = "legacy-memory")]
#[tokio::test]
async fn memory_recall_real_post_is_scoped_and_correction_deletion_change_payload() {
    let (url, requests, server) = mock_api(false).await;
    let (_dir, db, _, m) = setup_at(&url);
    let a = db
        .save_bot(BotInput {
            id: None,
            name: "小翩".into(),
            persona: "温和".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    let b = db
        .save_bot(BotInput {
            id: None,
            name: "小芙".into(),
            persona: "活泼".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    for bot in [&a.id, &b.id] {
        let route = db.memory_chat_authorization(bot, &m).unwrap();
        db.set_memory_chat_authorization(bot, &m, Some(&route.confirmation)).unwrap();
    }
    let c1 = db.new_bot_conversation(&a.id, Some(&m)).unwrap();
    let (assistant, _, _, _) = db
        .start_turn(&c1.id, &m, "会话一全文不应跨会话发送")
        .unwrap();
    db.finish(&assistant, "已知悉", "complete", None).unwrap();
    let s = db.memory_store();
    let scope = s.scope(&a.id).unwrap();
    let r = s
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: MemoryDraft::fact("用户早餐只喝无糖咖啡", vec![]),
            },
        )
        .unwrap();
    let mid = r.affected_ids[0].clone();
    let state = AppState::new(Ok(db));
    for bot in [&a.id, &b.id, &"hino".to_owned()] {
        let c = state
            .with_db(|db| db.new_bot_conversation(bot, Some(&m)))
            .unwrap();
        send_events(
            &state,
            &c.id,
            &m,
            "咖啡偏好是什么",
            None,
            &mut |_| Ok(()),
            |_, _| async { Ok(direct_client()) },
        )
        .await
        .unwrap();
    }
    {
        let r = requests.lock().unwrap();
        assert_eq!(r.len(), 3);
        assert!(r[0].to_string().contains("用户早餐只喝无糖咖啡"));
        assert!(r[0].to_string().contains("Reference data only"));
        assert!(!r[0].to_string().contains("会话一全文"));
        assert!(!r[1].to_string().contains("无糖咖啡"));
        assert!(!r[2].to_string().contains("无糖咖啡"));
        assert_eq!(r[2]["messages"].as_array().unwrap().len(), 1);
    }
    state
        .with_db(|db| {
            let s = db.memory_store();
            let scope = s.scope(&a.id).unwrap();
            let item = s.inspect(&scope, &mid).unwrap();
            s.apply_user_mutation(
                &scope,
                UserMutation::Correct {
                    operation_id: id(),
                    target: item.reference(),
                    content: "用户早餐改喝茉莉花茶".into(),
                },
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
    let c = state
        .with_db(|db| db.new_bot_conversation(&a.id, Some(&m)))
        .unwrap();
    send_events(
        &state,
        &c.id,
        &m,
        "花茶偏好",
        None,
        &mut |_| Ok(()),
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert!(requests.lock().unwrap()[3]
        .to_string()
        .contains("用户早餐改喝茉莉花茶"));
    assert!(!requests.lock().unwrap()[3]
        .to_string()
        .contains("用户早餐只喝无糖咖啡"));
    state
        .with_db(|db| {
            let s = db.memory_store();
            let scope = s.scope(&a.id).unwrap();
            let item = s.inspect(&scope, &mid).unwrap();
            s.apply_user_mutation(
                &scope,
                UserMutation::Delete {
                    operation_id: id(),
                    target: item.reference(),
                },
            )
            .unwrap();
            s.rebuild_memory_index(&scope).unwrap();
            Ok(())
        })
        .unwrap();
    let c = state
        .with_db(|db| db.new_bot_conversation(&a.id, Some(&m)))
        .unwrap();
    send_events(
        &state,
        &c.id,
        &m,
        "花茶偏好",
        None,
        &mut |_| Ok(()),
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert!(!requests.lock().unwrap()[4]
        .to_string()
        .contains("用户早餐改喝茉莉花茶"));
    assert!(!requests.lock().unwrap()[4]
        .to_string()
        .contains("用户早餐只喝无糖咖啡"));
    server.abort();
}
#[tokio::test]
async fn forget_at_assembly_proxy_and_prepost_never_posts_old_payload() {
    for stage in ["notice", "proxy", "sending"] {
        let (url, requests, server) = mock_api(false).await;
        let (_dir, db, c, m) = setup_at(&url);
        let (previous, _, _, _) = db.start_turn(&c, &m, "source to forget").unwrap();
        db.finish(&previous, "known echo", "complete", None)
            .unwrap();
        let source = db.messages(&c, None).unwrap()[0].id.clone();
        let state = AppState::new(Ok(db));
        let mut events = vec![];
        send_events(
            &state,
            &c,
            &m,
            "draft",
            None,
            &mut |e| {
                if e.kind == stage {
                    forget_source(&state, &source);
                }
                events.push(e);
                Ok(())
            },
            |_, _| async {
                if stage == "proxy" {
                    forget_source(&state, &source);
                }
                Ok(direct_client())
            },
        )
        .await
        .unwrap();
        assert!(
            requests.lock().unwrap().is_empty(),
            "{stage} sent a stale payload"
        );
        assert_eq!(events.last().unwrap().submitted, Some(false));
        assert!(
            matches!(
                events.last().unwrap().issue,
                Some(ContextError::PrivacyBlocked { .. })
            ),
            "{stage} must expose a privacy recovery entry"
        );
        assert!(state.active.lock().unwrap().is_none());
        server.abort();
    }
}
fn forget_source(state: &AppState, message_id: &str) {
    state
        .with_db(|db| {
            let store = db.memory_store();
            let scope = store.scope("hino").unwrap();
            store
                .apply_user_mutation(
                    &scope,
                    UserMutation::RemoveSource {
                        operation_id: "forget-source".into(),
                        message_id: message_id.into(),
                    },
                )
                .unwrap();
            Ok(())
        })
        .unwrap();
}
#[tokio::test]
async fn preparing_cancel_creates_no_messages_or_network() {
    let (_dir, db, c, m) = setup();
    let state = AppState::new(Ok(db));
    let mut events = vec![];
    send_events(
        &state,
        &c,
        &m,
        "draft",
        None,
        &mut |e| {
            if e.kind == "preparing" {
                state.cancel(&e.request_id).unwrap();
            }
            events.push(e);
            Ok(())
        },
        |_, _| async { panic!("cancelled preparation resolved a proxy") },
    )
    .await
    .unwrap();
    assert!(state
        .with_db(|db| db.messages(&c, None))
        .unwrap()
        .is_empty());
    assert_eq!(events.last().unwrap().submitted, Some(false));
}
#[tokio::test]
async fn privacy_cancellation_partial_is_not_reused_and_does_not_claim_recall() {
    let (url, requests, server) = mock_api(true).await;
    let (_dir, db, c, m) = setup_at(&url);
    let state = AppState::new(Ok(db));
    let mut events = vec![];
    send_events(
        &state,
        &c,
        &m,
        "hello",
        None,
        &mut |e| {
            if e.kind == "delta" {
                hold_privacy(&state);
            }
            events.push(e);
            Ok(())
        },
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert_eq!(requests.lock().unwrap().len(), 1); // Already uploaded, only cancellation is possible.
    assert_eq!(events.last().unwrap().kind, "privacy_cancelled");
    assert_eq!(
        state.with_db(|db| db.messages(&c, None)).unwrap()[1].content,
        "partial"
    );
    state
        .with_db(|db| {
            let s = db.memory_store();
            let scope = s.scope("hino").unwrap();
            s.cancel_privacy(&scope, "hold").unwrap();
            Ok(())
        })
        .unwrap();
    let input = state
        .with_db(|db| db.context_input(&c, &m, "next").map_err(|e| e.to_string()))
        .unwrap();
    assert!(input.turns.is_empty());
    server.abort();
}
#[tokio::test]
async fn completed_sse_saves_history_and_hino_keeps_no_system_message() {
    let (url, requests, server) = mock_api(false).await;
    let (_dir, db, c, m) = setup_at(&url);
    let state = AppState::new(Ok(db));
    let mut events = vec![];
    send_events(
        &state,
        &c,
        &m,
        "hello",
        None,
        &mut |e| {
            events.push(e);
            Ok(())
        },
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert_eq!(events.last().unwrap().kind, "finished");
    assert_eq!(
        state.with_db(|db| db.messages(&c, None)).unwrap()[1].status,
        "complete"
    );
    assert_eq!(
        requests.lock().unwrap()[0]["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    server.abort();
}

#[test]
fn identified_private_persona_is_blocked_without_editing_bot() {
    let (_dir, db, _c, m) = setup();
    let bot = db
        .save_bot(BotInput {
            id: None,
            name: "A".into(),
            persona: "secret preference".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    let c = db.new_bot_conversation(&bot.id, Some(&m)).unwrap();
    let store = db.memory_store();
    let scope = store.scope(&bot.id).unwrap();
    let receipt = store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: "add".into(),
                draft: MemoryDraft::fact("secret preference", vec![]),
            },
        )
        .unwrap();
    let item = store.inspect(&scope, &receipt.affected_ids[0]).unwrap();
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Delete {
                operation_id: "delete".into(),
                target: item.reference(),
            },
        )
        .unwrap();
    assert!(
        matches!(
            db.context_input(&c.id, &m, "hello"),
            Err(ContextError::PrivacyBlocked { .. })
        ),
        "identified manual-memory content must not survive through persona"
    );
    assert_eq!(db.bot(&bot.id).unwrap().persona, "secret preference");
    assert!(db
        .context_input(
            &db.new_conversation(Some(&m)).unwrap().id,
            &m,
            "hino unaffected"
        )
        .is_ok());
}

#[test]
fn sources_and_model_configuration_are_rechecked_and_legacy_echo_is_not_assumed_safe() {
    let (dir, db, c, m) = setup();
    let (a, _, _, _) = db.start_turn(&c, &m, "source").unwrap();
    db.finish(&a, "echo", "complete", None).unwrap();
    let prepared =
        ContextAssembler::assemble(db.context_input(&c, &m, "next").unwrap(), None).unwrap();
    let sql = rusqlite::Connection::open(dir.path().join("synthetic.sqlite")).unwrap();
    sql.execute(
        "UPDATE messages SET content='modified without revision' WHERE id=?",
        [&a],
    )
    .unwrap();
    assert!(db.validate_context(&prepared).is_err());
    sql.execute("UPDATE messages SET content='echo' WHERE id=?", [&a])
        .unwrap();
    sql.execute("UPDATE models SET model_id='new-config' WHERE id=?", [&m])
        .unwrap();
    assert!(db.validate_context(&prepared).is_err());
    let (a2, _, _, _) = db.start_turn(&c, &m, "legacy followup").unwrap();
    db.finish(&a2, "possible unknown echo", "complete", None)
        .unwrap();
    sql.execute(
        "DELETE FROM message_context_links WHERE assistant_message_id=?",
        [&a2],
    )
    .unwrap();
    let source = db.messages(&c, None).unwrap()[0].id.clone();
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    store
        .apply_user_mutation(
            &scope,
            UserMutation::RemoveSource {
                operation_id: "forget".into(),
                message_id: source,
            },
        )
        .unwrap();
    let next = db.context_input(&c, &m, "next");
    if cfg!(feature = "legacy-memory") {
        assert!(matches!(next, Err(ContextError::PrivacyBlocked { .. })));
    } else {
        assert!(next.unwrap().turns.is_empty());
    }
    assert!(db
        .context_input(
            &db.new_conversation(Some(&m)).unwrap().id,
            &m,
            "safe separate conversation"
        )
        .is_ok());
}

#[tokio::test]
async fn large_unknown_choice_posts_exact_input_once_and_known_overflow_never_resolves_proxy() {
    let (url, requests, server) = mock_api(false).await;
    let (_dir, db, c, m) = setup_at(&url);
    let state = AppState::new(Ok(db));
    let text = "  超长输入\n".repeat(8000);
    let mut events = vec![];
    send_events(
        &state,
        &c,
        &m,
        &text,
        None,
        &mut |e| {
            events.push(e);
            Ok(())
        },
        |_, _| async { panic!("choice must precede proxy") },
    )
    .await
    .unwrap();
    assert!(state
        .with_db(|db| db.messages(&c, None))
        .unwrap()
        .is_empty());
    let binding = match events.last().unwrap().issue.clone().unwrap() {
        ContextError::CompatibilityChoice { binding, .. } => binding,
        e => panic!("{e:?}"),
    };
    send_events(
        &state,
        &c,
        &m,
        &text,
        Some(&binding),
        &mut |_| Ok(()),
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(requests.lock().unwrap()[0]["messages"][0]["content"], text);
    state
        .with_db(|db| {
            db.save_chat_profile(
                &m,
                ModelProfile {
                    manual_window: Some(4096),
                    window_source: "manual".into(),
                    ..Default::default()
                },
            )
        })
        .unwrap();
    let before = state.with_db(|db| db.messages(&c, None)).unwrap().len();
    send_events(
        &state,
        &c,
        &m,
        &text,
        Some(&binding),
        &mut |_| Ok(()),
        |_, _| async { panic!("known overflow must not resolve proxy") },
    )
    .await
    .unwrap();
    assert_eq!(
        state.with_db(|db| db.messages(&c, None)).unwrap().len(),
        before
    );
    server.abort();
}
#[tokio::test]
async fn large_known_window_request_over_16k_tokens_is_sent_without_local_rejection() {
    let (url, requests, server) = mock_api(false).await;
    let (_dir, db, c, m) = setup_at(&url);
    db.save_chat_profile(
        &m,
        ModelProfile {
            manual_window: Some(65_536),
            window_source: "manual".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let state = AppState::new(Ok(db));
    let text = "长".repeat(20_000);
    send_events(
        &state,
        &c,
        &m,
        &text,
        None,
        &mut |_| Ok(()),
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(
        requests.lock().unwrap()[0]["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["content"],
        text
    );
    server.abort();
}
#[test]
fn soft_threshold_marks_compaction_readiness_without_dropping_history() {
    let (_dir, db, c, m) = setup();
    let mut input = db.context_input(&c, &m, "current").unwrap();
    input.profile.window = Some(4096);
    input.profile.window_source = "manual".into();
    input.memories = vec![material("memory", "near", 40)];
    input.turns = vec![
        vec![material("message", "old", 4800)],
        vec![material("message", "r1", 1000)],
        vec![material("message", "r2", 1000)],
    ];
    let p = ContextAssembler::assemble(input, None).unwrap();
    assert_eq!(p.notice.history_turns, 3);
    assert_eq!(p.notice.omitted_turns, 0);
    assert!(p.notice.estimated_input >= p.notice.soft_limit);
    assert!(p
        .notice
        .reasons
        .iter()
        .any(|r| r.contains("软阈值") && r.contains("本轮不丢弃历史")));
}
#[test]
fn manual_window_wins_over_provider_metadata_and_clearing_falls_back_to_metadata() {
    let (_dir, db, _c, m) = setup();
    let mut p = db.chat_profile(&m).unwrap();
    p.manual_window = Some(4096);
    db.save_chat_profile(&m, p).unwrap();
    db.set_model_window_meta(&m, 131_072).unwrap();
    let p = db.chat_profile(&m).unwrap();
    assert_eq!(p.window, Some(4096));
    assert_eq!(p.window_source, "manual");
    let mut p = db.chat_profile(&m).unwrap();
    p.manual_window = None;
    db.save_chat_profile(&m, p).unwrap();
    let p = db.chat_profile(&m).unwrap();
    assert_eq!(p.window, Some(131_072));
    assert_eq!(p.window_source, "provider");
}
#[test]
fn agent_chat_path_resolves_active_provider_model_window() {
    let (_dir, db, _c, _m) = setup();
    db.save_agent_model(AgentModelInput {
        id: None,
        name: "deepseek".into(),
        provider: "deepseek".into(),
        base_url: "https://api.deepseek.com/anthropic".into(),
        model_id: "deepseek-flash[1m]".into(),
        api_key: None,
    })
    .unwrap();
    let p = db.chat_profile("claude-code").unwrap();
    assert_eq!(p.window, Some(1_048_576));
    assert_eq!(p.window_source, "spec");
    db.set_model_window_meta("deepseek-flash[1m]", 1_000_000).unwrap();
    let p = db.chat_profile("claude-code").unwrap();
    assert_eq!(p.window, Some(1_000_000));
    assert_eq!(p.window_source, "provider");
}
#[test]
fn agent_path_budget_accepts_input_over_16k_tokens() {
    let (_dir, db, c, _m) = setup();
    db.save_agent_model(AgentModelInput {
        id: None,
        name: "deepseek".into(),
        provider: "deepseek".into(),
        base_url: "https://api.deepseek.com/anthropic".into(),
        model_id: "deepseek-flash[1m]".into(),
        api_key: None,
    })
    .unwrap();
    let text = "长".repeat(20_000);
    let input = db.context_input(&c, "claude-code", &text).unwrap();
    let prepared = ContextAssembler::assemble(input, None).unwrap();
    assert_eq!(prepared.notice.window_tokens, 1_048_576);
    assert_eq!(prepared.notice.window_source, "spec");
    assert!(prepared.notice.estimated_input > 16_384);
    assert_eq!(prepared.messages().last().unwrap().content, text);
}
#[tokio::test]
async fn verified_output_parameter_is_explicit_and_profile_updates_are_versioned() {
    let (url, requests, server) = mock_api(false).await;
    let (_dir, db, c, m) = setup_at(&url);
    db.save_chat_profile(
        &m,
        ModelProfile {
            output_parameter: Some("max_completion_tokens".into()),
            output_limit: Some(123),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(db.save_chat_profile(&m, ModelProfile::default()).is_err());
    assert_eq!(db.chat_profile(&m).unwrap().revision, 1);
    let state = AppState::new(Ok(db));
    send_events(
        &state,
        &c,
        &m,
        "hello",
        None,
        &mut |_| Ok(()),
        |_, _| async { Ok(direct_client()) },
    )
    .await
    .unwrap();
    assert_eq!(requests.lock().unwrap()[0]["max_completion_tokens"], 123);
    assert!(requests.lock().unwrap()[0].get("max_tokens").is_none());
    server.abort();
}
#[tokio::test]
async fn pending_proxy_is_cancellable_and_keeps_prepared_draft_unsubmitted() {
    let (_dir, db, c, m) = setup();
    let state = AppState::new(Ok(db));
    let request = Arc::new(Mutex::new(String::new()));
    let rid = request.clone();
    let notified = Arc::new(tokio::sync::Notify::new());
    let notify = notified.clone();
    let mut events = vec![];
    let mut sink = |e: ChatEvent| {
        if e.kind == "preparing" {
            *rid.lock().unwrap() = e.request_id.clone();
        }
        events.push(e);
        Ok(())
    };
    let sending = send_events(
        &state,
        &c,
        &m,
        "draft",
        None,
        &mut sink,
        |_, _| async move {
            notify.notify_one();
            std::future::pending().await
        },
    );
    let stopping = async {
        notified.notified().await;
        state.cancel(&request.lock().unwrap()).unwrap();
    };
    let (result, _) = tokio::join!(sending, stopping);
    result.unwrap();
    assert_eq!(events.last().unwrap().kind, "stopped");
    assert_eq!(events.last().unwrap().submitted, Some(false));
}

#[tokio::test]
async fn privacy_commit_cancels_a_post_waiting_for_headers_without_any_delta() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (posted, seen) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut data = vec![];
        let mut buf = [0; 4096];
        loop {
            let n = socket.read(&mut buf).await.unwrap();
            assert!(n > 0);
            data.extend_from_slice(&buf[..n]);
            if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let header = String::from_utf8_lossy(&data[..pos]);
                let size = header
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|n| n.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if data.len() >= pos + 4 + size {
                    break;
                }
            }
        }
        posted.send(()).unwrap();
        socket.read(&mut buf).await.unwrap() == 0
    });
    let (_dir, db, c, m) = setup_at(&url);
    let state = AppState::new(Ok(db));
    let mut events = vec![];
    let mut sink = |e: ChatEvent| {
        events.push(e);
        Ok(())
    };
    let sending = send_events(&state, &c, &m, "hello", None, &mut sink, |_, _| async {
        Ok(direct_client())
    });
    let forgetting = async {
        seen.await.unwrap();
        hold_privacy(&state);
    };
    let (result, _) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::join!(sending, forgetting)
    })
    .await
    .unwrap();
    result.unwrap();
    assert_eq!(events.last().unwrap().kind, "privacy_cancelled");
    assert_eq!(events.last().unwrap().submitted, Some(true));
    assert!(!events.iter().any(|e| e.kind == "delta"));
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap(),
        "cancellation must close the pending connection"
    );
}
