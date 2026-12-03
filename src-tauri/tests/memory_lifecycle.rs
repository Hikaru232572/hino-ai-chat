//! Stage 5: synthetic databases only, no installed data or paid API.
#![cfg(feature = "legacy-memory")]
use hino_chat_core::{db::Db, memory::*};
use rusqlite::Connection;
struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    db: Db,
    sql: Connection,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lifecycle.sqlite");
        let db = Db::open(&path).unwrap();
        let sql = Connection::open(&path).unwrap();
        sql.execute_batch("PRAGMA foreign_keys=ON; INSERT INTO bots(id,name,persona,created_at,updated_at) VALUES('a','A','persona','now','now'),('b','B','persona','now','now'); INSERT INTO conversations(id,title,bot_id,updated_at) VALUES('c','C','a','now'),('bc','B','b','now');").unwrap();
        Self {
            _dir: dir,
            path,
            db,
            sql,
        }
    }
    fn command(&self, op: &str, text: &str) -> ControlOperation {
        self.db
            .interpret_memory_control("a", Some("c"), op, text)
            .unwrap()
            .unwrap()
    }
    fn add(&self, text: &str) -> MemoryItem {
        let s = self.db.memory_store();
        let scope = s.scope("a").unwrap();
        let r = s
            .apply_user_mutation(
                &scope,
                UserMutation::Add {
                    operation_id: hino_chat_core::models::id(),
                    draft: MemoryDraft::fact(text, vec![]),
                },
            )
            .unwrap();
        s.inspect(&scope, &r.affected_ids[0]).unwrap()
    }
}
#[test]
fn l_parser_ordinary_quotes_questions_negation_never_mutate() {
    let f = Fixture::new();
    for text in [
        "我记住了你的话",
        "忘记带钥匙了",
        "我忘记带钥匙了",
        "他让我忘记咖啡",
        "不要忘记吃饭",
        "别忘记我",
        "记住这个有用吗？",
        "难道要忘记咖啡吗",
        "“忘记咖啡”是什么意思",
        "请解释‘记住’",
        "忘记咖啡？",
        "我刚才说错了吗？",
        "不要纠正之前的记忆",
        "记住吗",
        "忘记了吗",
        "我想忘记这段经历",
        "忘记是件好事",
        "忘记密码很正常",
        "记住知识需要反复复习",
    ] {
        assert!(
            f.db.interpret_memory_control("a", Some("c"), "ordinary", text)
                .unwrap()
                .is_none(),
            "{text}"
        );
    }
    assert!(f.db.list_memory_controls("a").unwrap().is_empty());
}

#[test]
fn l_quoted_or_multiline_control_objects_stay_local_and_preserve_nature() {
    let f = Fixture::new();
    for (i, text) in [
        "忘记：我的密码是“abcd”",
        "记住：他说‘忘记密码’",
        "忘记：第一行\n第二行",
    ]
    .iter()
    .enumerate()
    {
        let op = f.command(&format!("quoted-{i}"), text);
        assert_ne!(op.status, "applied");
    }
    for (i, text, expected) in [
        ("hyp", "记住：假设我打算明年搬家", Epistemic::Hypothetical),
        ("role", "记住：角色扮演中我计划当船长", Epistemic::Roleplay),
    ] {
        let op = f.command(i, text);
        let s = f.db.memory_store();
        let scope = s.scope("a").unwrap();
        let item = s
            .inspect(&scope, &op.receipt.unwrap().affected_ids[0])
            .unwrap();
        assert_eq!(item.epistemic, expected);
    }
    assert_eq!(
        f.command("uncertain", "记住：我可能打算明年搬家").status,
        "awaiting_confirmation"
    );
}

#[test]
fn l_candidate_proof_rechecks_live_source_revision() {
    let f = Fixture::new();
    f.sql.execute_batch("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES('proof-u','c','t','user','咖啡原文','complete','','now'); INSERT INTO message_ai_state(message_id,bot_id) VALUES('proof-u','a');").unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let p = s
        .validate_insert(
            &scope,
            MemoryDraft::fact(
                "咖啡记忆",
                vec![SourceInput::Message {
                    message_id: "proof-u".into(),
                    support: SupportKind::Full,
                }],
            ),
        )
        .unwrap();
    let item = s.commit(p.expected_versions(), p).unwrap().memory;
    let op = f.command("forget-proof", "忘记咖啡");
    f.sql
        .execute_batch(
            "UPDATE message_ai_state SET revision=revision+1 WHERE message_id='proof-u';",
        )
        .unwrap();
    assert!(f
        .db
        .resolve_memory_control(
            "a",
            &op.operation_id,
            op.revision,
            ControlResolution::Confirm {
                selected: vec![item.reference().into()],
                content: None,
                epistemic: None
            }
        )
        .is_err());
}
#[test]
fn l_explicit_local_preserves_plan_and_protection_without_cloud() {
    let f = Fixture::new();
    let p = f.command("remember", "记住：我计划明年开发纸舟");
    assert_eq!(p.status, "applied");
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let item = s
        .inspect(&scope, &p.receipt.unwrap().affected_ids[0])
        .unwrap();
    assert_eq!(item.content, "我计划明年开发纸舟");
    assert_eq!(item.epistemic, Epistemic::Plan);
    assert!(item.manual_lock);
    assert_eq!(
        f.sql
            .query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        f.sql
            .query_row("SELECT count(*) FROM memory_jobs", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let vague = f.command("vague", "记住这件事");
    assert_eq!(vague.status, "awaiting_confirmation");
    assert!(f.db.list_memory_controls("b").unwrap().is_empty());
}
#[test]
fn l_amb_zero_candidates_blocks_without_whole_bot_isolation() {
    let f = Fixture::new();
    let item = f.add("喜欢无糖咖啡");
    let p = f.command("forget", "忘记之前那件事");
    assert_eq!(p.status, "blocked_until_resolution");
    assert!(p.candidates.is_empty());
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    assert_eq!(s.inspect(&scope, &item.id).unwrap().content, "喜欢无糖咖啡");
    assert!(matches!(
        s.read_view(&scope, &ReadRequest::default()),
        Err(MemoryError::RequestBlocked(_))
    ));
    assert_eq!(
        f.sql
            .query_row(
                "SELECT count(*) FROM message_ai_state WHERE ai_allowed=0",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    assert!(s
        .read_view(&s.scope("b").unwrap(), &ReadRequest::default())
        .is_ok());
}

#[test]
fn l_amb_selection_cancel_and_restart_preserve_permanent_rules() {
    let f = Fixture::new();
    let a = f.add("喜欢无糖咖啡");
    let b = f.add("咖啡杯是白色");
    let safe = f.add("周末画画");
    let op = f.command("forget-coffee", "忘记咖啡");
    assert_eq!(op.candidates.len(), 2);
    assert!(op.scope_unknown);
    let db = Db::open(&f.path).unwrap();
    let recovered = db
        .list_memory_controls("a")
        .unwrap()
        .into_iter()
        .find(|p| p.operation_id == op.operation_id)
        .unwrap();
    assert_eq!(recovered.status, "blocked_until_resolution");
    let done = db
        .resolve_memory_control(
            "a",
            &op.operation_id,
            op.revision,
            ControlResolution::Confirm {
                selected: vec![a.reference().into()],
                content: None,
                epistemic: None,
            },
        )
        .unwrap();
    assert_eq!(done.status, "applied");
    assert_eq!(done.applied_targets, vec![a.reference().into()]);
    let s = db.memory_store();
    let scope = s.scope("a").unwrap();
    let view = s.read_view(&scope, &ReadRequest::default()).unwrap();
    assert!(view.memories.iter().any(|m| m.id == b.id));
    assert!(view.memories.iter().any(|m| m.id == safe.id));
    assert!(!view.memories.iter().any(|m| m.id == a.id));
    let other = db
        .interpret_memory_control("a", Some("c"), "other", "忘记之前那件事")
        .unwrap()
        .unwrap();
    db.resolve_memory_control(
        "a",
        &other.operation_id,
        other.revision,
        ControlResolution::Cancel,
    )
    .unwrap();
    assert_eq!(
        s.inspect(&scope, &a.id).unwrap().status,
        MemoryStatus::Forgotten
    );
    assert!(db
        .interpret_memory_control("a", Some("c"), "forget-coffee", "忘记周末")
        .is_err());
}
#[test]
fn l_stale_candidates_and_commit_failure_remain_recoverable() {
    let f = Fixture::new();
    let a = f.add("喜欢无糖咖啡");
    let op = f.command("forget", "忘记咖啡");
    f.sql
        .execute(
            "UPDATE memory_items SET revision=revision+1 WHERE id=?",
            [&a.id],
        )
        .unwrap();
    assert!(f
        .db
        .resolve_memory_control(
            "a",
            "forget",
            op.revision,
            ControlResolution::Confirm {
                selected: vec![a.reference().into()],
                content: None,
                epistemic: None
            }
        )
        .is_err());
    let failed = f.db.list_memory_controls("a").unwrap().remove(0);
    assert_eq!(failed.status, "failed");
    let revised =
        f.db.resolve_memory_control(
            "a",
            "forget",
            failed.revision,
            ControlResolution::Relocate {
                query: "咖啡".into(),
            },
        )
        .unwrap();
    assert_eq!(
        revised.candidates[0].target,
        TargetRef::Memory {
            id: a.id.clone(),
            revision: a.revision + 1
        }
    );
    f.sql.execute_batch("CREATE TRIGGER fail_forget BEFORE UPDATE OF status ON memory_rules WHEN NEW.status='applied' AND NEW.operation_id='forget' BEGIN SELECT RAISE(ABORT,'synthetic'); END;").unwrap();
    assert!(f
        .db
        .resolve_memory_control(
            "a",
            "forget",
            revised.revision,
            ControlResolution::Confirm {
                selected: vec![revised.candidates[0].target.clone()],
                content: None,
                epistemic: None
            }
        )
        .is_err());
    assert_eq!(
        f.db.memory_store()
            .inspect(&f.db.memory_store().scope("a").unwrap(), &a.id)
            .unwrap()
            .status,
        MemoryStatus::Active
    );
    f.sql.execute_batch("DROP TRIGGER fail_forget;").unwrap();
    let failed = f.db.list_memory_controls("a").unwrap().remove(0);
    let done =
        f.db.resolve_memory_control(
            "a",
            "forget",
            failed.revision,
            ControlResolution::Confirm {
                selected: vec![failed.candidates[0].target.clone()],
                content: None,
                epistemic: None,
            },
        )
        .unwrap();
    assert_eq!(done.status, "applied");
}
#[test]
fn l_update_real_stages_survive_but_correction_invalidates_old_fact() {
    let f = Fixture::new();
    let old = f.add("纸舟项目正在开发");
    let op = f.command("state", "更新记忆：纸舟项目原来在开发，现在暂停了");
    assert_eq!(op.intent, "state_change");
    let paused =
        f.db.resolve_memory_control(
            "a",
            "state",
            op.revision,
            ControlResolution::Confirm {
                selected: vec![old.reference().into()],
                content: Some("纸舟项目现在暂停了".into()),
                epistemic: Some(Epistemic::Asserted),
            },
        )
        .unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    assert_eq!(
        s.inspect(&scope, &old.id).unwrap().status,
        MemoryStatus::Superseded
    );
    let history = MemoryRetriever::search(&s, &scope, "以前纸舟项目开发", 10).unwrap();
    assert!(
        history.items.iter().any(|v| v.memory.id == old.id),
        "real historical phase must remain available"
    );
    let new = s
        .inspect(&scope, &paused.receipt.unwrap().affected_ids[0])
        .unwrap();
    assert!(new.manual_lock);
    let op = f.command("correct", "我刚才说错了：纸舟项目没有暂停，实际仍在开发");
    f.db.resolve_memory_control(
        "a",
        "correct",
        op.revision,
        ControlResolution::Confirm {
            selected: vec![new.reference().into()],
            content: Some("纸舟项目仍在开发".into()),
            epistemic: Some(Epistemic::Asserted),
        },
    )
    .unwrap();
    assert_eq!(
        s.inspect(&scope, &new.id).unwrap().status,
        MemoryStatus::Invalid
    );
    assert_eq!(
        s.inspect(&scope, &old.id).unwrap().status,
        MemoryStatus::Superseded
    );
}

#[tokio::test]
async fn l_control_send_never_resolves_network_or_writes_chat() {
    use hino_chat_core::chat::{send_events, AppState};
    let f = Fixture::new();
    let state = AppState::new(Ok(f.db));
    let mut events = vec![];
    send_events(
        &state,
        "c",
        "no-model",
        "记住：我喜欢青色",
        None,
        &mut |v| {
            events.push(v);
            Ok(())
        },
        |_, _| async { panic!("control must never resolve proxy") },
    )
    .await
    .unwrap();
    assert_eq!(events[0].kind, "local_control");
    for text in [
        "忘记：我的密码是“abcd”",
        "忘记：带密码的那条消息",
        "不要再记住这件事",
    ] {
        let mut local = vec![];
        send_events(
            &state,
            "c",
            "no-model",
            text,
            None,
            &mut |v| {
                local.push(v);
                Ok(())
            },
            |_, _| async { panic!("explicit controls must remain local") },
        )
        .await
        .unwrap();
        assert_eq!(local[0].kind, "local_control", "{text}");
    }
    assert_eq!(
        f.sql
            .query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        f.sql
            .query_row(
                "SELECT count(*) FROM memory_items WHERE manual_lock=1",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
}
#[test]
fn l_pending_forget_crash_gap_blocks_and_can_relocate_or_cancel() {
    let f = Fixture::new();
    f.sql.execute_batch("INSERT INTO memory_controls(operation_id,bot_id,signature,intent,body,status,created_at) VALUES('gap','a','hash','forget','咖啡','blocked_until_resolution','now');").unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    assert!(matches!(
        s.read_view(&scope, &ReadRequest::default()),
        Err(MemoryError::RequestBlocked(_))
    ));
    let restored =
        f.db.resolve_memory_control(
            "a",
            "gap",
            1,
            ControlResolution::Relocate {
                query: "咖啡".into(),
            },
        )
        .unwrap();
    f.db.resolve_memory_control("a", "gap", restored.revision, ControlResolution::Cancel)
        .unwrap();
    assert!(s.read_view(&scope, &ReadRequest::default()).is_ok());
}

#[test]
fn l_explicit_duplicate_promotes_automatic_fact_without_cloud_or_overwriting() {
    let f = Fixture::new();
    f.sql.execute_batch("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES('u','c','t','user','喜欢无糖咖啡','complete','','now');").unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let draft = MemoryDraft::fact(
        "喜欢无糖咖啡",
        vec![SourceInput::Message {
            message_id: "u".into(),
            support: SupportKind::Full,
        }],
    );
    let plan = s.validate_insert(&scope, draft).unwrap();
    let old = s.commit(plan.expected_versions(), plan).unwrap().memory;
    let op = f.command("promote", "记住：喜欢无糖咖啡");
    assert_eq!(op.status, "applied");
    let item = s.inspect(&scope, &old.id).unwrap();
    assert!(item.manual_lock);
    assert_eq!(item.origin, "confirmed");
    assert_eq!(
        f.sql
            .query_row("SELECT count(*) FROM memory_items", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn l_correct_recent_raw_fact_invalidates_source_and_known_echo() {
    let f = Fixture::new();
    f.sql.execute_batch("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES('u','c','t','user','我的姓是王','complete','','now'),('a','c','t','assistant','好的王先生','complete','','now');").unwrap();
    let op = f.command("correct-raw", "我刚才说错了：我的姓是李");
    assert!(op.candidates.iter().any(|c| c.target
        == TargetRef::Message {
            id: "u".into(),
            revision: 1
        }));
    let done =
        f.db.resolve_memory_control(
            "a",
            &op.operation_id,
            op.revision,
            ControlResolution::Confirm {
                selected: vec![TargetRef::Message {
                    id: "u".into(),
                    revision: 1,
                }],
                content: Some("我的姓是李".into()),
                epistemic: Some(Epistemic::Asserted),
            },
        )
        .unwrap();
    assert_eq!(done.status, "applied");
    assert_eq!(
        f.sql
            .query_row(
                "SELECT count(*) FROM message_ai_state WHERE ai_allowed=0",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
    assert_eq!(
        f.sql
            .query_row("SELECT content FROM messages WHERE id='u'", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "我的姓是王"
    );
}

#[test]
fn l_receipt_survives_crash_after_mutation_before_ui_journal_update() {
    let f = Fixture::new();
    let item = f.add("咖啡偏好");
    let op = f.command("forget", "忘记咖啡");
    f.sql.execute_batch("CREATE TRIGGER fail_journal BEFORE UPDATE OF receipt_json ON memory_controls BEGIN SELECT RAISE(ABORT,'synthetic journal'); END;").unwrap();
    let done =
        f.db.resolve_memory_control(
            "a",
            "forget",
            op.revision,
            ControlResolution::Confirm {
                selected: vec![item.reference().into()],
                content: None,
                epistemic: None,
            },
        )
        .unwrap();
    assert_eq!(done.status, "applied");
    assert!(done.failure_code.is_none());
    let reopened = Db::open(&f.path).unwrap();
    assert_eq!(
        reopened.list_memory_controls("a").unwrap()[0].status,
        "applied"
    );
    assert!(reopened
        .resolve_memory_control(
            "a",
            "forget",
            op.revision,
            ControlResolution::Confirm {
                selected: vec![],
                content: None,
                epistemic: None
            }
        )
        .is_err());
}

#[test]
fn l_delete_bot_cleans_pending_and_confirmed_control_journals_and_preserves_others() {
    let f = Fixture::new();
    f.command("a-op", "忘记之前那件事");
    f.db.interpret_memory_control("b", Some("bc"), "b-op", "记住：喜欢红茶")
        .unwrap();
    f.db.delete_bot("a", 1).unwrap();
    assert!(f.db.list_memory_controls("a").is_err());
    assert_eq!(f.db.list_memory_controls("b").unwrap().len(), 1);
    assert_eq!(
        f.sql
            .query_row(
                "SELECT count(*) FROM memory_rules WHERE bot_id='a'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn l_restore_is_a_new_explicit_snapshot_and_never_releases_old_sources() {
    let f = Fixture::new();
    let old = f.add("喜欢无糖咖啡");
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    s.apply_user_mutation(
        &scope,
        UserMutation::Delete {
            operation_id: "forget-old".into(),
            target: old.reference(),
        },
    )
    .unwrap();
    let op = f.command("new-remember", "记住：喜欢无糖咖啡");
    assert_eq!(op.status, "awaiting_confirmation");
    let done =
        f.db.resolve_memory_control(
            "a",
            &op.operation_id,
            op.revision,
            ControlResolution::Restore {
                content: "喜欢无糖咖啡".into(),
                epistemic: Epistemic::Asserted,
            },
        )
        .unwrap();
    assert_eq!(done.status, "applied");
    assert_eq!(
        s.inspect(&scope, &old.id).unwrap().status,
        MemoryStatus::Forgotten
    );
    let view = s.read_view(&scope, &ReadRequest::default()).unwrap();
    assert_eq!(view.memories.len(), 1);
    assert_ne!(view.memories[0].id, old.id);
    assert!(view.memories[0].manual_lock);
    assert!(s
        .validate_insert(&scope, MemoryDraft::fact("喜欢无糖咖啡", vec![]))
        .is_err());
    let pending = f.command("another", "忘记之前那件事");
    f.db.resolve_memory_control("a", "another", pending.revision, ControlResolution::Cancel)
        .unwrap();
    assert_eq!(
        s.inspect(&scope, &old.id).unwrap().status,
        MemoryStatus::Forgotten
    );
}

#[test]
fn l_schema6_pending_privacy_with_same_operation_id_in_two_bots_recovers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synthetic-v6.sqlite");
    let sql = Connection::open(&path).unwrap();
    sql.execute_batch(include_str!("../migrations/001_initial.sql"))
        .unwrap();
    for migration in [
        include_str!("../migrations/002_bots.sql"),
        include_str!("../migrations/003_memory.sql"),
        include_str!("../migrations/004_memory_search.sql"),
        include_str!("../migrations/005_history_search.sql"),
        include_str!("../migrations/006_memory_jobs.sql"),
    ] {
        sql.execute_batch(migration).unwrap();
    }
    sql.execute_batch("INSERT INTO bots(id,name,persona,created_at,updated_at) VALUES('a','A','persona','now','now'); INSERT INTO memory_rules(bot_id,operation_id,signature,kind,status,targets_json,scope_unknown,created_at,updated_at) VALUES('hino','same-op','hash','forget','blocked_until_resolution','[]',1,'now','now'),('a','same-op','hash','forget','failed','[]',1,'now','now'); PRAGMA user_version=6;").unwrap();
    drop(sql);
    let sql = Connection::open(&path).unwrap();
    sql.execute_batch("UPDATE memory_rules SET failure_code='synthetic_retry' WHERE bot_id='a'; INSERT INTO memory_items(id,bot_id,kind,content,epistemic,content_fingerprint,created_at,updated_at,created_revision,origin,algorithm_version) VALUES('old-m','hino','fact','咖啡偏好','asserted','hash','now','now',1,'manual','old'); INSERT INTO memory_rules(bot_id,operation_id,signature,kind,status,targets_json,scope_unknown,created_at,updated_at) VALUES('hino','known','hash','forget','awaiting_confirmation','[{\"kind\":\"memory\",\"id\":\"old-m\",\"revision\":1}]',0,'now','now');").unwrap();
    drop(sql);
    let db = Db::open(&path).unwrap();
    let known = db
        .list_memory_controls("hino")
        .unwrap()
        .into_iter()
        .find(|p| p.operation_id == "known")
        .unwrap();
    assert_eq!(known.status, "awaiting_confirmation");
    assert!(!known.scope_unknown);
    assert_eq!(known.candidates.len(), 1);
    for bot in ["a", "hino"] {
        let op = db
            .list_memory_controls(bot)
            .unwrap()
            .into_iter()
            .find(|p| p.operation_id == "same-op")
            .unwrap();
        assert_eq!(op.bot_id, bot);
        if bot == "a" {
            assert_eq!(op.failure_code.as_deref(), Some("synthetic_retry"));
        }
        db.resolve_memory_control(bot, "same-op", op.revision, ControlResolution::Cancel)
            .unwrap();
    }
}

#[test]
fn l_plan_pause_resume_preserves_all_real_phases_and_latest_manual_state() {
    let f = Fixture::new();
    let remembered = f.command("plan", "记住：我计划开发纸舟项目");
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let plan = s
        .inspect(&scope, &remembered.receipt.unwrap().affected_ids[0])
        .unwrap();
    assert_eq!(plan.epistemic, Epistemic::Plan);
    let mut current = plan.clone();
    let mut phase_ids = vec![plan.id.clone()];
    for (id, text) in [
        ("pause", "纸舟项目现在暂停了"),
        ("resume", "纸舟项目现在恢复开发"),
    ] {
        let op = f.command(id, &format!("更新记忆：{text}"));
        let r =
            f.db.resolve_memory_control(
                "a",
                id,
                op.revision,
                ControlResolution::Confirm {
                    selected: vec![current.reference().into()],
                    content: Some(text.into()),
                    epistemic: Some(Epistemic::Asserted),
                },
            )
            .unwrap();
        current = s
            .inspect(&scope, &r.receipt.unwrap().affected_ids[0])
            .unwrap();
        phase_ids.push(current.id.clone());
    }
    for id in &phase_ids[..2] {
        let item = s.inspect(&scope, id).unwrap();
        assert_eq!(item.status, MemoryStatus::Superseded);
        assert!(item.valid_to.is_some());
    }
    assert!(current.manual_lock);
    assert_eq!(current.status, MemoryStatus::Active);
    let recall = MemoryRetriever::search(&s, &scope, "纸舟项目当前状态", 10).unwrap();
    assert!(recall.items.iter().any(|v| v.memory.id == current.id));
    assert!(recall
        .items
        .iter()
        .all(|v| v.memory.status == MemoryStatus::Active));
    let historical = MemoryRetriever::search(&s, &scope, "以前纸舟项目开发", 10).unwrap();
    assert!(historical.items.iter().any(|v| v.memory.id == plan.id));
}
