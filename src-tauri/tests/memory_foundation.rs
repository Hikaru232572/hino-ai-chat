#![cfg(feature = "legacy-memory")]
use hino_chat_core::db::Db;
use hino_chat_core::memory::*;
use rusqlite::{types::Value, Connection, OpenFlags};
use std::path::{Path, PathBuf};

fn v2(path: &Path) {
    let c = Connection::open(path).unwrap();
    c.execute_batch(include_str!("../migrations/001_initial.sql"))
        .unwrap();
    c.execute_batch(include_str!("../migrations/002_bots.sql"))
        .unwrap();
    c.pragma_update(None, "user_version", 2).unwrap();
    c.execute_batch("PRAGMA journal_mode=WAL;
      INSERT INTO providers VALUES('p','旧服务','https://example.test/v1',X'0001FF0203'),('local','本机','http://localhost/v1',X'');
      INSERT INTO models VALUES('m','p','old','旧模型'),('local-m','local','mock','模拟');
      INSERT INTO bots VALUES('a','小翩','完整人格',X'89504E470D0A1A0A0000000D494844520000000100000001','old','old'),('b','小芙','另一人格',NULL,'old','old');
      INSERT INTO conversations VALUES('ca','A','m','old','a'),('cb','B',NULL,'old','b'),('ch','Hino',NULL,'old','hino');
      INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES
      ('ua','ca','ta','user','偏好：无糖咖啡\n第二行🙂','complete','旧标签','2025-03-01T00:00:00Z'),
      ('aa','ca','ta','assistant','已了解','complete','旧标签','2025-03-01T00:00:00Z'),
      ('ub','cb','tb','user','另一人物的秘密','complete','旧标签','2025-03-02T00:00:00Z');
      INSERT INTO settings VALUES('unknown','保留未知设置'),('theme','dark');
      UPDATE settings SET value='a' WHERE key='last_bot';").unwrap();
}
fn rows(c: &Connection, table: &str) -> Vec<Vec<Value>> {
    let mut s = c
        .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
        .unwrap();
    let n = s.column_count();
    s.query_map([], |r| {
        (0..n)
            .map(|i| r.get(i))
            .collect::<rusqlite::Result<Vec<Value>>>()
    })
    .unwrap()
    .collect::<rusqlite::Result<_>>()
    .unwrap()
}
fn backups(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|p| p.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("v2-backup")
        })
        .collect()
}

#[test]
fn migration_preserves_v2_rows_and_key_blobs_and_optional_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.sqlite");
    v2(&path);
    let c = Connection::open(&path).unwrap();
    let tables = [
        "providers",
        "models",
        "bots",
        "conversations",
        "messages",
        "settings",
    ];
    let before: Vec<_> = tables.iter().map(|t| rows(&c, t)).collect();
    drop(c);
    let db = Db::open(&path).unwrap();
    let c = Connection::open(&path).unwrap();
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        27
    );
    for (t, old) in tables.iter().zip(&before) {
        let mut current = rows(&c, t);
        if *t == "settings" {
            current.retain(|row| row.first() != Some(&Value::Text("agent_legacy_cleanup".into())));
        }
        assert_eq!(&current, old, "changed legacy table {t}");
    }
    for t in [
        "memory_items",
        "memory_sources",
        "memory_rules",
        "message_ai_state",
        "message_context_links",
        "bot_memory_state",
        "memory_jobs",
        "memory_progress",
        "memory_attempts",
        "model_profiles",
        "search_documents",
        "search_index_state",
    ] {
        c.prepare(&format!("SELECT * FROM {t}")).unwrap();
    }
    assert_eq!(
        c.query_row("SELECT count(*) FROM model_profiles", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    c.execute(
        "INSERT INTO model_profiles(model_entry_id) VALUES('local-m')",
        [],
    )
    .unwrap();
    assert!(c
        .query_row(
            "SELECT window_tokens FROM model_profiles WHERE model_entry_id='local-m'",
            [],
            |r| r.get::<_, Option<i64>>(0)
        )
        .unwrap()
        .is_none());
    let conv = db.new_bot_conversation("a", Some("local-m")).unwrap();
    assert_eq!(
        db.start_turn(&conv.id, "local-m", "基础聊天")
            .unwrap()
            .2
            .len(),
        2
    );
    let copies = backups(dir.path());
    assert_eq!(copies.len(), 1);
    let copy = Connection::open_with_flags(&copies[0], OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        copy.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    for (t, old) in tables.iter().zip(before) {
        assert_eq!(rows(&copy, t), old);
    }
    let restore_dir = tempfile::tempdir().unwrap();
    let restored = restore_dir.path().join("restored.sqlite");
    std::fs::copy(&copies[0], &restored).unwrap();
    drop(Db::open(&restored).unwrap());
    let restored = Connection::open(&restored).unwrap();
    for table in tables {
        let mut current = rows(&restored, table);
        if table == "settings" {
            current.retain(|row| row.first() != Some(&Value::Text("agent_legacy_cleanup".into())));
        }
        assert_eq!(
            current,
            rows(&copy, table),
            "restored data differs in {table}"
        );
    }
    drop(copy);
    drop(c);
    drop(db);
    drop(Db::open(&path).unwrap());
    assert_eq!(backups(dir.path()).len(), 1);
}

#[test]
fn migration_failure_preserves_v2_schema_and_verified_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.sqlite");
    v2(&path);
    let c = Connection::open(&path).unwrap();
    let old = rows(&c, "messages");
    c.execute("CREATE TABLE memory_rules(conflict TEXT)", [])
        .unwrap();
    drop(c);
    assert!(Db::open(&path).is_err());
    let c = Connection::open(&path).unwrap();
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(rows(&c, "messages"), old);
    assert!(c.prepare("SELECT * FROM memory_items").is_err());
    assert_eq!(backups(dir.path()).len(), 1);
    assert_eq!(
        c.query_row(
            "SELECT hex(key_blob) FROM providers WHERE id='p'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "0001FF0203"
    );
}

fn fixture() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.sqlite");
    v2(&path);
    let db = Db::open(&path).unwrap();
    (dir, db)
}
fn draft(text: &str, sources: Vec<SourceInput>) -> MemoryDraft {
    MemoryDraft::fact(text, sources)
}
fn source(id: &str, support: SupportKind) -> SourceInput {
    SourceInput::Message {
        message_id: id.into(),
        support,
    }
}
fn add(db: &Db, bot: &str, op: &str, text: &str, sources: Vec<SourceInput>) -> String {
    let store = db.memory_store();
    let scope = store.scope(bot).unwrap();
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: op.into(),
                draft: draft(text, sources),
            },
        )
        .unwrap()
        .affected_ids[0]
        .clone()
}
#[test]
fn source_ownership_and_multi_source_are_enforced() {
    let (_dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let b = store.scope("b").unwrap();
    assert!(store
        .apply_user_mutation(
            &a,
            UserMutation::Add {
                operation_id: "bad".into(),
                draft: draft("不能跨人物", vec![source("ub", SupportKind::Full)])
            }
        )
        .is_err());
    let id = add(
        &db,
        "a",
        "add-a",
        "偏好",
        vec![source("ua", SupportKind::Full)],
    );
    assert!(store.inspect(&b, &id).is_err());
    let item = store.inspect(&a, &id).unwrap();
    let corrected = store
        .apply_user_mutation(
            &a,
            UserMutation::Correct {
                operation_id: "correct-a".into(),
                target: item.reference(),
                content: "更正为茶".into(),
            },
        )
        .unwrap();
    assert_eq!(corrected.affected_ids[0], id);
    assert_eq!(store.inspect(&a, &id).unwrap().content, "更正为茶");
    assert!(store.inspect(&a, &id).unwrap().manual_lock);
    assert!(store
        .validate_insert(&a, draft("偏好", vec![source("ua", SupportKind::Full)]))
        .is_err());
    assert!(store
        .apply_user_mutation(
            &a,
            UserMutation::Delete {
                operation_id: "stale".into(),
                target: item.reference()
            }
        )
        .is_err());
    assert_eq!(
        db.messages("ca", None).unwrap()[0].content,
        "偏好：无糖咖啡\n第二行🙂"
    );
    let h = store.scope("hino").unwrap();
    let hino = store
        .apply_user_mutation(
            &h,
            UserMutation::Add {
                operation_id: "hino-manual".into(),
                draft: draft("Hino独有", vec![]),
            },
        )
        .unwrap();
    assert_eq!(
        store
            .read_view(&h, &ReadRequest::default())
            .unwrap()
            .memories
            .len(),
        1
    );
    assert!(store.inspect(&a, &hino.affected_ids[0]).is_err());
}

#[test]
fn candidate_isolation_restart_cancel_and_confirm_are_scoped() {
    let (dir, db) = fixture();
    let id = add(
        &db,
        "a",
        "a1",
        "偏好",
        vec![source("ua", SupportKind::Full)],
    );
    let safe = add(&db, "a", "a2", "独立安全记忆", vec![]);
    let other = add(
        &db,
        "b",
        "b1",
        "B记忆",
        vec![source("ub", SupportKind::Full)],
    );
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let target = store.inspect(&a, &id).unwrap().reference();
    store
        .begin_privacy(&a, "pending", vec![target.clone().into()], false)
        .unwrap();
    let view = store
        .read_view(
            &a,
            &ReadRequest {
                message_ids: vec!["ua".into(), "aa".into()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        view.memories
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        vec![safe.as_str()]
    );
    assert!(view.messages.is_empty());
    assert_eq!(store.inspect(&a, &id).unwrap().status, MemoryStatus::Active);
    assert_eq!(
        store
            .read_view(&store.scope("b").unwrap(), &ReadRequest::default())
            .unwrap()
            .memories[0]
            .id,
        other
    );
    drop(db);
    let db = Db::open(&dir.path().join("chat.sqlite")).unwrap();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    assert_eq!(
        store.pending_operations(&a).unwrap()[0].operation_id,
        "pending"
    );
    store.cancel_privacy(&a, "pending").unwrap();
    assert_eq!(
        store
            .read_view(&a, &ReadRequest::default())
            .unwrap()
            .memories
            .len(),
        2
    );
    store
        .begin_privacy(&a, "confirmed", vec![target.clone().into()], false)
        .unwrap();
    store
        .confirm_privacy(&a, "confirmed", vec![target.into()])
        .unwrap();
    assert_eq!(
        store.inspect(&a, &id).unwrap().status,
        MemoryStatus::Forgotten
    );
    assert!(store.inspect(&a, &id).unwrap().content.is_empty());
    store.begin_privacy(&a, "unknown", vec![], true).unwrap();
    assert!(matches!(
        store.read_view(&a, &ReadRequest::default()),
        Err(MemoryError::RequestBlocked(_))
    ));
    assert_eq!(
        store.inspect(&a, &safe).unwrap().status,
        MemoryStatus::Active
    );
    store.cancel_privacy(&a, "unknown").unwrap();
    assert_eq!(
        store
            .read_view(&a, &ReadRequest::default())
            .unwrap()
            .memories
            .len(),
        1
    );
    assert!(store.validate_insert(&a, draft("偏好", vec![])).is_err());
}

#[test]
fn validated_commit_rejects_late_snapshot_and_deleted_bot() {
    let (_dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let plan = store
        .validate_insert(&a, draft("自动事实", vec![source("ua", SupportKind::Full)]))
        .unwrap();
    let expected = plan.expected_versions();
    store
        .begin_privacy(
            &a,
            "hold",
            vec![TargetRef::Message {
                id: "ua".into(),
                revision: 1,
            }],
            false,
        )
        .unwrap();
    assert!(store.commit(expected, plan).is_err());
    store.cancel_privacy(&a, "hold").unwrap();
    let plan = store
        .validate_insert(&a, draft("自动事实", vec![source("ua", SupportKind::Full)]))
        .unwrap();
    let expected = plan.expected_versions();
    db.delete_bot("a", 1).unwrap();
    assert!(store.commit(expected, plan).is_err());
    assert!(store.scope("a").is_err());
    assert!(store.scope("b").is_ok());
}

#[test]
fn source_cleanup_keeps_independent_support_and_unrelated_pending_content() {
    let (_dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let c = db.new_bot_conversation("a", Some("local-m")).unwrap();
    let (reply, _, _, _) = db.start_turn(&c.id, "local-m", "独立来源").unwrap();
    db.finish(&reply, "普通回复", "complete", None).unwrap();
    let raw = db
        .messages(&c.id, None)
        .unwrap()
        .into_iter()
        .find(|m| m.role == "user")
        .unwrap()
        .id;
    let insert = |d| {
        let plan = store.validate_insert(&a, d).unwrap();
        let e = plan.expected_versions();
        store.commit(e, plan).unwrap().memory
    };
    let full = insert(draft(
        "多来源完整事实",
        vec![
            source("ua", SupportKind::Full),
            source(&raw, SupportKind::Full),
        ],
    ));
    let partial = insert(draft(
        "合并部分事实",
        vec![
            source("ua", SupportKind::Partial),
            source(&raw, SupportKind::Partial),
        ],
    ));
    let mut uncertain = draft("假设不等于现实", vec![source(&raw, SupportKind::Full)]);
    uncertain.epistemic = Epistemic::Hypothetical;
    let pending = insert(uncertain);
    store
        .apply_user_mutation(
            &a,
            UserMutation::RemoveSource {
                operation_id: "source-clean".into(),
                message_id: "ua".into(),
            },
        )
        .unwrap();
    assert_eq!(
        store.inspect(&a, &full.id).unwrap().status,
        MemoryStatus::Active
    );
    assert_eq!(
        store.inspect(&a, &full.id).unwrap().content,
        "多来源完整事实"
    );
    let found = MemoryRetriever::search(&store, &a, "多来源完整事实", 5).unwrap();
    let evidence = found.items.iter().find(|hit| hit.memory.id == full.id).unwrap();
    assert_eq!(
        evidence.sources.iter().map(|s| s.source_ref.as_str()).collect::<Vec<_>>(),
        [raw.as_str()],
        "a complete alternative must not disclose the removed source"
    );
    assert_eq!(
        store.inspect(&a, &partial.id).unwrap().status,
        MemoryStatus::Pending
    );
    assert!(store.inspect(&a, &partial.id).unwrap().content.is_empty());
    assert_eq!(
        store.inspect(&a, &pending.id).unwrap().content,
        "假设不等于现实"
    );
    assert_eq!(
        store.inspect(&a, &pending.id).unwrap().status,
        MemoryStatus::Pending
    );
}

#[test]
fn evidence_eligibility_and_pinned_revision_are_checked_on_memory_reads() {
    let (dir, db) = fixture();
    let sql = Connection::open(dir.path().join("chat.sqlite")).unwrap();
    let store = db.memory_store();
    let scope = store.scope("a").unwrap();
    let plan = store
        .validate_insert(&scope, draft("合成咖啡事项", vec![source("ua", SupportKind::Full)]))
        .unwrap();
    let memory = store.commit(plan.expected_versions(), plan).unwrap().memory;
    let request = ReadRequest { memory_ids: vec![memory.id], ..Default::default() };
    assert_eq!(store.read_view(&scope, &request).unwrap().memories.len(), 1);
    let stale = store
        .validate_insert(&scope, draft("未提交的合成事项", vec![source("ua", SupportKind::Full)]))
        .unwrap();
    sql.execute(
        "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed) VALUES('ua','a',1,0)",
        [],
    ).unwrap();
    assert!(store.read_view(&scope, &request).unwrap().memories.is_empty());
    sql.execute("UPDATE message_ai_state SET evidence_allowed=1, revision=2 WHERE message_id='ua'", []).unwrap();
    let view = store.read_view(&scope, &ReadRequest { message_ids: vec!["ua".into()], ..Default::default() }).unwrap();
    assert_eq!(view.messages[0].revision, 2);
    assert!(store.read_view(&scope, &request).unwrap().memories.is_empty());
    assert!(matches!(
        store.commit(stale.expected_versions(), stale),
        Err(MemoryError::Conflict)
    ));
    db.delete_conversation("ca").unwrap();
    assert!(store.read_view(&scope, &request).unwrap().memories.is_empty());
    assert_eq!(store.sources(&scope, &request.memory_ids[0]).unwrap()[0].state, "blocked");
}

#[test]
fn pending_revision_failure_and_confirmation_replay_are_safe() {
    let (_dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let id = add(&db, "a", "one", "候选一", vec![]);
    let other = add(&db, "a", "two", "候选二", vec![]);
    let first: TargetRef = store.inspect(&a, &id).unwrap().reference().into();
    let second: TargetRef = store.inspect(&a, &other).unwrap().reference().into();
    let p = store.begin_privacy(&a, "resolve", vec![], true).unwrap();
    let p = store
        .revise_privacy(
            &a,
            "resolve",
            p.revision,
            vec![first.clone(), second.clone()],
            false,
        )
        .unwrap();
    assert!(store
        .revise_privacy(&a, "resolve", p.revision - 1, vec![], true)
        .is_err());
    let failed = store
        .fail_privacy(&a, "resolve", p.revision, "local_lookup_failed")
        .unwrap();
    assert_eq!(failed.status, PrivacyStatus::Failed);
    assert_eq!(failed.failure_code.as_deref(), Some("local_lookup_failed"));
    assert!(store
        .read_view(&a, &ReadRequest::default())
        .unwrap()
        .memories
        .is_empty());
    let p = store
        .revise_privacy(
            &a,
            "resolve",
            failed.revision,
            vec![first.clone(), second.clone()],
            false,
        )
        .unwrap();
    assert_eq!(p.status, PrivacyStatus::AwaitingConfirmation);
    let receipt = store
        .confirm_privacy(&a, "resolve", vec![first.clone()])
        .unwrap();
    assert_eq!(
        store.confirm_privacy(&a, "resolve", vec![first]).unwrap(),
        receipt
    );
    assert!(store.confirm_privacy(&a, "resolve", vec![second]).is_err());
    assert_eq!(
        store
            .read_view(&a, &ReadRequest::default())
            .unwrap()
            .memories[0]
            .id,
        other
    );
    assert!(store.cancel_privacy(&a, "resolve").is_err());
}

#[test]
fn offset_times_and_transaction_failure_do_not_damage_data() {
    let (dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let mut d = draft("时间事实", vec![]);
    d.occurred_start = Some("2025-01-01T10:00:00+08:00".into());
    d.occurred_end = Some("2025-01-01T03:00:00Z".into());
    let receipt = store
        .apply_user_mutation(
            &a,
            UserMutation::Add {
                operation_id: "time".into(),
                draft: d,
            },
        )
        .unwrap();
    let item = store.inspect(&a, &receipt.affected_ids[0]).unwrap();
    let before = store.versions(&a).unwrap();
    let c = Connection::open(dir.path().join("chat.sqlite")).unwrap();
    c.execute_batch("CREATE TRIGGER inject_privacy_failure BEFORE UPDATE ON memory_items BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").unwrap();
    let command = UserMutation::Delete {
        operation_id: "fail-delete".into(),
        target: item.reference(),
    };
    assert!(store.apply_user_mutation(&a, command.clone()).is_err());
    assert_eq!(store.versions(&a).unwrap(), before);
    assert_eq!(store.inspect(&a, &item.id).unwrap().content, "时间事实");
    assert!(store.privacy_operation(&a, "fail-delete").is_err());
    c.execute_batch("DROP TRIGGER inject_privacy_failure;")
        .unwrap();
    let receipt = store.apply_user_mutation(&a, command.clone()).unwrap();
    assert_eq!(store.apply_user_mutation(&a, command).unwrap(), receipt);
    assert!(store
        .apply_user_mutation(
            &a,
            UserMutation::Delete {
                operation_id: "fail-delete".into(),
                target: MemoryRef {
                    id: item.id,
                    revision: 999
                }
            }
        )
        .is_err());
}

#[test]
fn retained_sources_and_sql_owner_constraints_survive_bot_deletion() {
    let (dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let b = store.scope("b").unwrap();
    let id = add(
        &db,
        "a",
        "retain-a",
        "保留来源标识",
        vec![source("ua", SupportKind::Full)],
    );
    let bid = add(&db, "b", "retain-b", "B独立", vec![]);
    let before = store.versions(&b).unwrap();
    let c = Connection::open(dir.path().join("chat.sqlite")).unwrap();
    c.pragma_update(None, "foreign_keys", true).unwrap();
    assert!(c
        .execute(
            "UPDATE memory_items SET supersedes_id=? WHERE id=?",
            [&bid, &id]
        )
        .is_err());
    for sql in [
        "INSERT INTO message_ai_state(message_id,bot_id) VALUES('ua','b')",
        "INSERT INTO message_context_links(bot_id,assistant_message_id,kind,source_ref,source_version) VALUES('b','aa','message','ub',1)",
        "INSERT INTO memory_progress(bot_id,conversation_id,lane) VALUES('b','ca','live')",
        "INSERT INTO memory_jobs(job_id,bot_id,conversation_id,lane,from_seq,to_seq,algorithm_version,config_fingerprint) VALUES('bad','b','ca','live',1,3,'v1','c')",
        "INSERT INTO search_documents(bot_id,kind,source_id,source_revision,char_offset,char_length,generation) VALUES('b','message','ua',1,0,3,1)",
    ] {let error=c.execute_batch(sql).unwrap_err();assert_eq!(error.sqlite_error_code(),Some(rusqlite::ErrorCode::ConstraintViolation),"wrong failure for {sql}: {error}");}
    c.execute_batch("INSERT INTO memory_jobs(job_id,bot_id,conversation_id,lane,from_seq,to_seq,algorithm_version,config_fingerprint) VALUES('ja','a','ca','live',1,3,'v1','c');
        INSERT INTO memory_attempts(attempt_id,bot_id,job_id,budget_day,reserved_input,reserved_output,used_input,used_output,counting_mode,outcome) VALUES('attempt','a','ja','2026-10-26',100,30,NULL,NULL,'estimate','reserved');
        INSERT INTO memory_progress(bot_id,conversation_id,lane) VALUES('a','ca','live');
        INSERT INTO search_index_state(bot_id,kind,algorithm_version) VALUES('a','message','v1');").unwrap();
    let provenance = store.sources(&a, &id).unwrap();
    assert!(provenance
        .iter()
        .any(|s| s.source_ref == "ua" && s.live_message_id.is_some()));
    c.execute("DELETE FROM conversations WHERE id='ca'", [])
        .unwrap();
    let provenance = store.sources(&a, &id).unwrap();
    assert!(provenance.iter().any(|s| s.source_ref == "ua"
        && s.live_message_id.is_none()
        && s.source_kind == "retained"));
    assert_eq!(
        store
            .read_view(&a, &ReadRequest::default())
            .unwrap()
            .memories[0]
            .id,
        id
    );
    store
        .apply_user_mutation(
            &a,
            UserMutation::Delete {
                operation_id: "forget-retained".into(),
                target: store.inspect(&a, &id).unwrap().reference(),
            },
        )
        .unwrap();
    db.delete_bot("a", 0).unwrap();
    for table in [
        "memory_items",
        "memory_sources",
        "memory_rules",
        "message_ai_state",
        "message_context_links",
        "bot_memory_state",
        "memory_jobs",
        "memory_progress",
        "memory_attempts",
        "search_documents",
        "search_index_state",
    ] {
        assert_eq!(
            c.query_row(
                &format!("SELECT count(*) FROM {table} WHERE bot_id='a'"),
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0,
            "left rows in {table}"
        );
    }
    assert_eq!(store.versions(&b).unwrap(), before);
    assert_eq!(store.inspect(&b, &bid).unwrap().content, "B独立");
}

#[test]
fn forgotten_fingerprint_and_source_evidence_cannot_be_reused() {
    let (dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let id = add(
        &db,
        "a",
        "initial",
        "不再提供的事实",
        vec![source("ua", SupportKind::Full)],
    );
    store
        .apply_user_mutation(
            &a,
            UserMutation::Delete {
                operation_id: "remove".into(),
                target: store.inspect(&a, &id).unwrap().reference(),
            },
        )
        .unwrap();
    let c = Connection::open(dir.path().join("chat.sqlite")).unwrap();
    c.execute_batch("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES('fresh','ca','fresh-t','user','新来源','complete','mock','now');
        INSERT INTO message_ai_state(message_id,bot_id,evidence_allowed) VALUES('fresh','a',0);").unwrap();
    assert!(store
        .validate_insert(
            &a,
            draft("另一事实", vec![source("fresh", SupportKind::Full)])
        )
        .is_err());
    c.execute(
        "UPDATE message_ai_state SET evidence_allowed=1 WHERE message_id='fresh'",
        [],
    )
    .unwrap();
    assert!(matches!(
        store.validate_insert(
            &a,
            draft("不再提供的事实", vec![source("fresh", SupportKind::Full)])
        ),
        Err(MemoryError::Restricted)
    ));
    assert!(store
        .validate_insert(
            &a,
            draft("改写原信息", vec![source("ua", SupportKind::Full)])
        )
        .is_err());
    assert!(store
        .validate_insert(
            &a,
            draft("助手不是用户事实", vec![source("aa", SupportKind::Full)])
        )
        .is_err());
}

#[test]
fn failed_pending_scope_recovers_and_stale_candidates_require_revision() {
    let (dir, db) = fixture();
    let id = add(&db, "a", "recover", "待确认事实", vec![]);
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let root: TargetRef = store.inspect(&a, &id).unwrap().reference().into();
    let p = store
        .begin_privacy(&a, "recover-op", vec![root.clone()], false)
        .unwrap();
    let p = store
        .fail_privacy(&a, "recover-op", p.revision, "lookup_failed")
        .unwrap();
    assert_eq!(
        store
            .fail_privacy(&a, "recover-op", p.revision, "lookup_failed")
            .unwrap()
            .revision,
        p.revision
    );
    drop(db);
    let db = Db::open(&dir.path().join("chat.sqlite")).unwrap();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let restored = store.pending_operations(&a).unwrap().remove(0);
    assert_eq!(restored.revision, p.revision);
    assert_eq!(restored.failure_code, p.failure_code);
    assert!(store
        .read_view(&a, &ReadRequest::default())
        .unwrap()
        .memories
        .is_empty());
    store
        .apply_user_mutation(
            &a,
            UserMutation::Correct {
                operation_id: "while-pending".into(),
                target: store.inspect(&a, &id).unwrap().reference(),
                content: "人工修正".into(),
            },
        )
        .unwrap();
    assert!(matches!(
        store.confirm_privacy(&a, "recover-op", vec![root]),
        Err(MemoryError::Conflict)
    ));
    assert_eq!(
        store.privacy_operation(&a, "recover-op").unwrap().status,
        PrivacyStatus::Failed
    );
    store.cancel_privacy(&a, "recover-op").unwrap();
    assert_eq!(
        store
            .read_view(&a, &ReadRequest::default())
            .unwrap()
            .memories[0]
            .content,
        "人工修正"
    );
}

#[test]
fn malformed_source_data_is_an_error_not_a_silent_empty_view() {
    let (dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let c = Connection::open(dir.path().join("chat.sqlite")).unwrap();
    c.execute("UPDATE messages SET content=X'010203' WHERE id='ua'", [])
        .unwrap();
    assert!(matches!(
        store.read_view(
            &a,
            &ReadRequest {
                message_ids: vec!["ua".into()],
                ..Default::default()
            }
        ),
        Err(MemoryError::Database)
    ));
}

#[test]
fn independent_permanent_mutation_never_commits_pending_restrictions() {
    let (_dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let pending = add(
        &db,
        "a",
        "pending-a",
        "仍待确认",
        vec![source("ua", SupportKind::Full)],
    );
    let deleted = add(&db, "a", "deleted-b", "独立删除", vec![]);
    let target: TargetRef = store.inspect(&a, &pending).unwrap().reference().into();
    store
        .begin_privacy(&a, "temporary-only", vec![target], false)
        .unwrap();
    store
        .apply_user_mutation(
            &a,
            UserMutation::Delete {
                operation_id: "permanent-only".into(),
                target: store.inspect(&a, &deleted).unwrap().reference(),
            },
        )
        .unwrap();
    assert_eq!(store.inspect(&a, &pending).unwrap().content, "仍待确认");
    store.cancel_privacy(&a, "temporary-only").unwrap();
    let view = store
        .read_view(
            &a,
            &ReadRequest {
                message_ids: vec!["ua".into()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(view.memories[0].id, pending);
    assert_eq!(view.messages.len(), 1);
}

#[test]
fn unchanged_correction_is_rejected_without_a_fingerprint_tombstone() {
    let (_dir, db) = fixture();
    let store = db.memory_store();
    let a = store.scope("a").unwrap();
    let id = add(&db, "a", "tea", "茶", vec![source("ua", SupportKind::Full)]);
    let before = store.versions(&a).unwrap();
    let item = store.inspect(&a, &id).unwrap();
    let sources = store.sources(&a, &id).unwrap();
    assert!(matches!(
        store.apply_user_mutation(
            &a,
            UserMutation::Correct {
                operation_id: "no-change".into(),
                target: item.reference(),
                content: " 茶 ".into()
            }
        ),
        Err(MemoryError::InvalidInput)
    ));
    assert_eq!(store.versions(&a).unwrap(), before);
    assert_eq!(store.sources(&a, &id).unwrap().len(), sources.len());
    assert_eq!(
        store
            .read_view(&a, &ReadRequest::default())
            .unwrap()
            .memories[0]
            .id,
        id
    );
    assert!(store.privacy_operation(&a, "no-change").is_err());
}
