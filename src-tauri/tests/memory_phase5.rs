//! Local acceptance using isolated synthetic databases and loopback HTTP.
#![cfg(feature = "legacy-memory")]
#[path = "support/phase5_recovery.rs"]
mod recovery;

use axum::{routing::post, Json, Router};
use hino_chat_core::{
    chat::{send_events, AppState},
    context::ModelProfile,
    db::Db,
    memory::{
        HistoryQuery, HistoryRetriever, MemoryDraft, MemoryError, MemoryRef, MemoryRetriever,
        SourceInput, SupportKind, UserMutation,
    },
    models::{ModelInput, ProviderInput},
};
use recovery::Recovery;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const SECRET: &str = "用户早餐只喝无糖咖啡";
const CONTROL: &str = "用户晚餐喜欢番茄汤";
const LOST: &str = "咖啡偏好是什么？";
const LEGAL: &str = "番茄汤偏好是什么？";
const POST_SWITCH: &str = "切换后新增的合成聊天";

fn snapshot(from: &Path, to: &Path) {
    let source = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    source
        .execute("VACUUM INTO ?1", [to.to_str().unwrap()])
        .unwrap();
    recovery::integrity(to).unwrap();
}

fn schema(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

fn stop_during_transaction(root: &Path, step: &str) {
    let marker = root.join(format!("{step}.ready"));
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "interrupted_transaction_worker", "--ignored"])
        .env("HINO_PHASE5_TEST_ROOT", root)
        .env("HINO_PHASE5_TEST_STEP", step)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    while !marker.exists() && Instant::now() < until && child.try_wait().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let at_checkpoint = marker.exists();
    let killed = child.kill();
    let result = child.wait().unwrap();
    assert!(at_checkpoint, "child missed checkpoint {step}: {result}");
    killed.unwrap();
    assert!(!result.success());
}

#[test]
#[ignore = "worker for the isolated process interruption tests"]
fn interrupted_transaction_worker() {
    let root = std::path::PathBuf::from(std::env::var_os("HINO_PHASE5_TEST_ROOT").unwrap());
    assert!(root.join("synthetic-phase5").is_file());
    let step = std::env::var("HINO_PHASE5_TEST_STEP").unwrap();
    let path = match step.as_str() {
        "schema" => root.join("candidate.sqlite"),
        "selector" => root.join("recovery.sqlite"),
        _ => panic!("unknown synthetic step"),
    };
    let mut sql = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    let tx = sql.transaction().unwrap();
    match step.as_str() {
        "schema" => {
            tx.execute_batch(include_str!("../migrations/002_bots.sql"))
                .unwrap();
            tx.pragma_update(None, "user_version", 2).unwrap();
        }
        "selector" => recovery::select_candidate(&tx).unwrap(),
        _ => unreachable!(),
    }
    fs::write(root.join(format!("{step}.ready")), []).unwrap();
    std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink()).unwrap();
    drop(tx);
}

#[test]
fn interrupted_migration_and_cutover_reopen_on_the_last_committed_selection() {
    let root = tempfile::tempdir().unwrap();
    let runner = Recovery::new(root.path(), "migration").unwrap();
    let old = root.path().join("legacy.sqlite");
    let candidate = root.path().join("candidate.sqlite");
    let conn = Connection::open(&old).unwrap();
    conn.execute_batch(include_str!("../migrations/001_initial.sql"))
        .unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL;
        INSERT INTO conversations VALUES('old-chat','合成旧会话',NULL,'2026-11-29');
        INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at)
          VALUES('old-source','old-chat','old-turn','user','合成旧历史','complete','fixture','2026-11-29');
        INSERT INTO settings VALUES('theme','dark');").unwrap();
    snapshot(&old, &candidate);
    assert_eq!(
        runner.selection().unwrap(),
        ("ready".into(), "legacy".into())
    );
    stop_during_transaction(root.path(), "schema");
    assert_eq!(schema(&candidate), 1);
    let sql = Connection::open(&candidate).unwrap();
    assert!(sql.prepare("SELECT id FROM bots").is_err());
    sql.execute("CREATE TABLE bots(conflict TEXT)", []).unwrap();
    drop(sql);
    assert!(Db::open(&candidate).is_err());
    assert_eq!(schema(&candidate), 1);
    assert_eq!(runner.selection().unwrap().1, "legacy");
    // Resume from the verified pre-cutover source into a separate candidate.
    fs::rename(&candidate, root.path().join("failed.sqlite")).unwrap();
    snapshot(&old, &candidate);
    let db = Db::open(&candidate).unwrap();
    runner.initialize(&db).unwrap();
    recovery::integrity(&candidate).unwrap();
    assert_eq!(schema(&candidate), 26);
    assert_eq!(
        db.messages("old-chat", None).unwrap()[0].content,
        "合成旧历史"
    );
    assert_eq!(db.setting("theme").unwrap().as_deref(), Some("dark"));
    db.memory_store()
        .rebuild_memory_index(&db.memory_store().scope("hino").unwrap())
        .unwrap();
    rebuild_history(&db);
    assert!(history_has(&db, "合成旧历史", "old-source"));
    stop_during_transaction(root.path(), "selector");
    assert_eq!(
        runner.selection().unwrap(),
        ("ready".into(), "legacy".into())
    );
    runner.cutover().unwrap();
    drop(db);
    assert_eq!(
        runner.selection().unwrap(),
        ("active".into(), "candidate".into())
    );
    assert_eq!(schema(&old), 1);
    assert_eq!(
        runner
            .open_selected()
            .unwrap()
            .messages("old-chat", None)
            .unwrap()
            .len(),
        1
    );
}

fn add(db: &Db, op: &str, draft: MemoryDraft) -> MemoryRef {
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let receipt = store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: op.into(),
                draft,
            },
        )
        .unwrap();
    store
        .inspect(&scope, &receipt.affected_ids[0])
        .unwrap()
        .reference()
}

fn recall_has(db: &Db, query: &str, text: &str) -> bool {
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    MemoryRetriever::search(&store, &scope, query, 5)
        .unwrap()
        .items
        .iter()
        .any(|row| row.memory.content.contains(text))
}

fn rebuild_history(db: &Db) {
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    store.start_history_rebuild(&scope).unwrap();
    for _ in 0..8 {
        let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
        if store.commit_history_batch(&scope, batch).unwrap().complete {
            return;
        }
    }
    panic!("small synthetic history projection did not finish");
}

fn history_has(db: &Db, query: &str, id: &str) -> bool {
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let result = HistoryRetriever::search(&store, &scope, &HistoryQuery::new(query), 10).unwrap();
    assert!(result.complete);
    result.items.iter().any(|row| row.message_id == id)
}

fn new_conversation(state: &AppState, model: &str) -> String {
    let conv = state
        .with_db(|db| db.new_bot_conversation("hino", Some(model)))
        .unwrap();
    conv.id
}

async fn send(state: &AppState, conv: &str, model: &str, query: &str) {
    send_events(
        state,
        conv,
        model,
        query,
        None,
        &mut |_| Ok(()),
        |_, _| async { Ok(reqwest::Client::builder().no_proxy().build().unwrap()) },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn restored_snapshot_replays_withdrawal_before_recall_and_before_loopback_send() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (wire_tx, mut wire) = tokio::sync::mpsc::unbounded_channel();
    let route = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let includes_secret = body.to_string().contains(SECRET);
            wire_tx.send(body).unwrap();
            let text = if includes_secret {
                SECRET
            } else {
                "合成回复"
            };
            async move {
                (
                    [("content-type", "text/event-stream")],
                    format!(
                        "data: {}\n\ndata: [DONE]\n\n",
                        json!({"choices":[{"delta":{"content":text}}]})
                    ),
                )
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, route).await.unwrap() });
    let root = tempfile::tempdir().unwrap();
    let runner = Recovery::new(root.path(), "forget-lineage").unwrap();
    let active = root.path().join("candidate.sqlite");
    let db = Db::open(&active).unwrap();
    runner.initialize(&db).unwrap();
    let provider = db
        .save_provider(ProviderInput {
            id: None,
            name: "Synthetic".into(),
            base_url: url,
            api_key: None,
            models: vec![ModelInput {
                id: None,
                model_id: "phase5".into(),
                name: "Phase five".into(),
            }],
        })
        .unwrap();
    let model = provider.models[0].id.clone();
    db.save_chat_profile(
        &model,
        ModelProfile {
            output_parameter: Some("max_tokens".into()),
            output_limit: Some(1024),
            ..Default::default()
        },
    )
    .unwrap();
    let grant = db.memory_chat_authorization("hino", &model).unwrap();
    db.set_memory_chat_authorization("hino", &model, Some(&grant.confirmation))
        .unwrap();
    db.configure_memory("hino", Some(&model), true).unwrap();
    let conv = db.new_bot_conversation("hino", Some(&model)).unwrap();
    let (assistant, _, _, _) = db.start_turn(&conv.id, &model, SECRET).unwrap();
    db.finish(&assistant, "合成源确认", "complete", None)
        .unwrap();
    let source = db.messages(&conv.id, None).unwrap()[0].id.clone();
    let source_input = SourceInput::Message {
        message_id: source.clone(),
        support: SupportKind::Full,
    };
    let target = add(
        &db,
        "phase5-seed",
        MemoryDraft::fact(SECRET, vec![source_input.clone()]),
    );
    add(&db, "phase5-control", MemoryDraft::fact(CONTROL, vec![]));
    assert!(recall_has(&db, LOST, SECRET));
    let state = AppState::new(Ok(db));
    let echo_conversation = new_conversation(&state, &model);
    send(&state, &echo_conversation, &model, LOST).await;
    assert!(wire.try_recv().unwrap().to_string().contains(SECRET));
    let echo = state
        .with_db(|db| {
            let echo = db
                .messages(&echo_conversation, None)?
                .into_iter()
                .find(|message| message.content == SECRET)
                .unwrap();
            rebuild_history(db);
            assert!(history_has(db, "无糖咖啡", &source));
            assert!(history_has(db, "无糖咖啡", &echo.id));
            Ok(echo.id)
        })
        .unwrap();
    drop(state);

    let old = root.path().join("pre-forget.sqlite");
    snapshot(&active, &old);
    runner.seal_snapshot(&old).unwrap();
    runner.cutover().unwrap();
    // Fault 1: the independent intent commits while the active SQLite is still at the old watermark.
    let event = runner.record("hino", target).unwrap();
    let active_db = Db::open(&active).unwrap();
    assert!(recall_has(&active_db, LOST, SECRET));
    let restored = root.path().join("candidate-restored.sqlite");
    let (restored_db, restored_snapshot) = runner.restore(&old, &restored).unwrap();
    assert_eq!(runner.watermark(&restored_db).unwrap(), 1);
    assert!(!recall_has(&restored_db, LOST, SECRET));
    assert_eq!(runner.watermark(&active_db).unwrap(), 0);
    // Fault 2: real privacy commit succeeds, then the writer exits before acknowledging the watermark.
    let receipt = event.apply(&active_db).unwrap();
    assert_eq!(runner.watermark(&active_db).unwrap(), 0);
    drop(active_db);

    let recovered_active = runner.open_selected().unwrap();
    assert_eq!(runner.watermark(&recovered_active).unwrap(), 1);
    let store = recovered_active.memory_store();
    let scope = store.scope("hino").unwrap();
    assert_eq!(
        store.versions(&scope).unwrap().privacy_epoch,
        receipt.versions.privacy_epoch
    );
    let (assistant, _, _, _) = recovered_active
        .start_turn(&conv.id, &model, POST_SWITCH)
        .unwrap();
    recovered_active
        .finish(&assistant, "本地响应", "complete", None)
        .unwrap();
    recovered_active.set_setting("theme", "dark").unwrap();
    // In-place rollback keeps post-switch writes and privacy; the synthetic stale copy is evaluated separately.
    recovered_active
        .configure_memory("hino", Some(&model), false)
        .unwrap();
    recovered_active
        .set_memory_chat_authorization("hino", &model, None)
        .unwrap();
    drop(recovered_active);
    let rolled_back = runner.open_selected().unwrap();
    assert!(!rolled_back.memory_settings("hino").unwrap().enabled);
    assert_eq!(
        rolled_back.setting("theme").unwrap().as_deref(),
        Some("dark")
    );
    let history = rolled_back.messages(&conv.id, None).unwrap();
    assert!(history.iter().any(|row| row.content == POST_SWITCH));
    assert!(history.iter().any(|row| row.content == SECRET));
    let state = AppState::new(Ok(rolled_back));
    send(&state, &conv.id, &model, LEGAL).await;
    let rollback_payload = wire.try_recv().unwrap().to_string();
    assert!(!rollback_payload.contains(CONTROL));
    assert!(!rollback_payload.contains(SECRET));
    drop(state);

    let db = restored_db;
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    assert_eq!(runner.watermark(&db).unwrap(), 1);
    assert_eq!(
        store.versions(&scope).unwrap().privacy_epoch,
        receipt.versions.privacy_epoch
    );
    assert!(!recall_has(&db, LOST, SECRET));
    store.rebuild_memory_index(&scope).unwrap();
    assert!(!recall_has(&db, LOST, SECRET));
    rebuild_history(&db);
    for id in [&source, &echo] {
        assert!(!history_has(&db, "无糖咖啡", id));
        assert!(matches!(
            store.history_excerpt(&scope, id, 0, 1),
            Err(MemoryError::Restricted)
        ));
    }
    let fresh_conv = db.new_bot_conversation("hino", Some(&model)).unwrap();
    let (assistant, _, _, _) = db
        .start_turn(&fresh_conv.id, &model, "新的合成第一人称资料")
        .unwrap();
    db.finish(&assistant, "合成回复", "complete", None).unwrap();
    let fresh_source = SourceInput::Message {
        message_id: db.messages(&fresh_conv.id, None).unwrap()[0].id.clone(),
        support: SupportKind::Full,
    };
    assert!(store
        .validate_insert(
            &scope,
            MemoryDraft::fact("可独立摄入的合成资料", vec![fresh_source.clone()])
        )
        .is_ok());
    assert!(matches!(
        store.validate_insert(&scope, MemoryDraft::fact(SECRET, vec![fresh_source])),
        Err(MemoryError::Restricted)
    ));
    assert!(store
        .validate_insert(
            &scope,
            MemoryDraft::fact("改写已撤回来源", vec![source_input])
        )
        .is_err());
    drop(db);

    let reopened = restored_snapshot.reopen().unwrap();
    assert_eq!(
        reopened
            .memory_store()
            .versions(&scope)
            .unwrap()
            .privacy_epoch,
        receipt.versions.privacy_epoch
    );
    let state = AppState::new(Ok(reopened));
    for (conversation, query, control) in [
        (new_conversation(&state, &model), LOST, false),
        (echo_conversation, LEGAL, true),
        (conv.id, LEGAL, true),
    ] {
        send(&state, &conversation, &model, query).await;
        let payload = wire.try_recv().unwrap().to_string();
        assert!(!payload.contains(SECRET));
        assert_eq!(payload.contains(CONTROL), control);
    }
    server.abort();
}

#[test]
fn recovery_closes_when_the_withdrawal_or_snapshot_cannot_be_proved() {
    let root = tempfile::tempdir().unwrap();
    let runner = Recovery::new(root.path(), "validation-lineage").unwrap();
    let active = root.path().join("candidate.sqlite");
    let db = Db::open(&active).unwrap();
    runner.initialize(&db).unwrap();
    let target = add(&db, "seed", MemoryDraft::fact(SECRET, vec![]));
    let sealed = root.path().join("sealed.sqlite");
    snapshot(&active, &sealed);
    runner.seal_snapshot(&sealed).unwrap();
    assert!(
        runner.open_selected().is_err(),
        "cannot open before cutover"
    );
    runner.cutover().unwrap();
    runner.record("hino", target).unwrap();
    db.set_setting("phase5:privacy_watermark", "1").unwrap();
    drop(db);
    assert!(
        runner.open_selected().is_err(),
        "a watermark cannot substitute for a receipt"
    );

    let mismatched = root.path().join("unregistered.sqlite");
    snapshot(&active, &mismatched);
    let candidate = root.path().join("restored.sqlite");
    assert!(runner.restore(&mismatched, &candidate).is_err());
    assert!(!candidate.exists());
    // Restore the valid watermark and prove this same candidate can open before faulting the journal.
    Db::open(&active)
        .unwrap()
        .set_setting("phase5:privacy_watermark", "0")
        .unwrap();
    assert_eq!(
        runner.watermark(&runner.open_selected().unwrap()).unwrap(),
        1
    );

    let sql = Connection::open(&active).unwrap();
    sql.execute(
        "UPDATE settings SET value='0' WHERE key='phase5:privacy_watermark'",
        [],
    )
    .unwrap();
    sql.execute(
        "UPDATE memory_rules SET status='cancelled' WHERE operation_id='phase5-withdrawal-1'",
        [],
    )
    .unwrap();
    let problem = runner
        .open_selected()
        .err()
        .expect("cancelled rule must not advance the watermark");
    assert_eq!(
        problem.to_string(),
        "withdrawal receipt is no longer applied"
    );
    sql.execute(
        "UPDATE memory_rules SET status='applied' WHERE operation_id='phase5-withdrawal-1'",
        [],
    )
    .unwrap();
    drop(sql);
    assert_eq!(
        runner.watermark(&runner.open_selected().unwrap()).unwrap(),
        1
    );

    let journal = root.path().join("recovery.sqlite");
    let sql = Connection::open(&journal).unwrap();
    let (bot, target): (String, String) = sql
        .query_row(
            "SELECT bot,target FROM withdrawals WHERE number=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    sql.execute("UPDATE withdrawals SET target='invalid-json'", [])
        .unwrap();
    assert!(runner.open_selected().is_err());
    sql.execute(
        "UPDATE withdrawals SET bot='missing-bot',target=?",
        [&target],
    )
    .unwrap();
    let failed = root.path().join("failed-restore.sqlite");
    let problem = runner
        .restore(&sealed, &failed)
        .err()
        .expect("replay against an unknown Bot must fail closed");
    assert!(!problem.to_string().contains(SECRET));
    sql.execute("DELETE FROM withdrawals", []).unwrap();
    let problem = runner.open_selected().err().expect("missing journal event");
    assert_eq!(
        problem.to_string(),
        "withdrawal journal does not reach published watermark"
    );
    sql.execute("INSERT INTO withdrawals VALUES(1,?,?)", [&bot, &target])
        .unwrap();
    drop(sql);
    assert_eq!(
        runner.watermark(&runner.open_selected().unwrap()).unwrap(),
        1
    );
    fs::rename(&journal, root.path().join("held-journal.sqlite")).unwrap();
    assert!(runner.open_selected().is_err());
    assert!(!journal.exists());
    fs::write(&journal, b"invalid synthetic journal").unwrap();
    assert!(runner.open_selected().is_err());
}
