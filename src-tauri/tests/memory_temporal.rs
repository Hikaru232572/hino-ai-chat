use chrono::{DateTime, FixedOffset};
use hino_chat_core::{db::Db, memory::*};
use rusqlite::Connection;

fn time(value: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(value).unwrap()
}

fn manual(store: &MemoryStore<'_>, scope: &BotScope, body: &str) -> String {
    let mut draft = MemoryDraft::fact(body, vec![]);
    draft.valid_from = Some("2000-01-01T00:00:00+00:00".into());
    store
        .apply_user_mutation(
            scope,
            UserMutation::Add {
                operation_id: "original".into(),
                draft,
            },
        )
        .unwrap()
        .affected_ids[0]
        .clone()
}

fn today(store: &MemoryStore<'_>, scope: &BotScope, id: &str) -> RecordedMemory {
    store
        .read_version_at(scope, id, &TemporalRead::default())
        .unwrap()
        .unwrap()
}

fn transition(
    store: &MemoryStore<'_>,
    scope: &BotScope,
    old: &RecordedMemory,
) -> Result<MutationReceipt> {
    store.apply_user_mutation(
        scope,
        UserMutation::Transition {
            operation_id: "changed".into(),
            target: old.memory.reference(),
            draft: MemoryDraft::fact("后来改到东门", vec![]),
            state_change: true,
        },
    )
}

#[test]
fn actual_state_transition_has_independent_system_and_effective_boundaries() {
    let db = Db::memory().unwrap();
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let id = manual(&store, &scope, "原来在西门");
    let first = today(&store, &scope, &id);
    let changed = transition(&store, &scope, &first).unwrap();
    let post = today(&store, &scope, &id);
    let next = today(&store, &scope, &changed.affected_ids[0]);
    assert_eq!(post.reason, RevisionReason::StateChange);
    assert_eq!(post.memory.status, MemoryStatus::Superseded);
    assert!(post.known_from_us > first.known_from_us);
    assert_eq!(post.known_from_us, next.known_from_us);

    let boundary = time(post.memory.valid_to.as_ref().unwrap());
    assert_eq!(Some(boundary), next.memory.valid_from.as_deref().map(time));
    let past_knowledge = store
        .read_version_at(
            &scope,
            &id,
            &TemporalRead {
                known_at_us: Some(first.known_from_us),
                effective_at: Some(boundary),
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(past_knowledge.memory.status, MemoryStatus::Active);
    assert_eq!(past_knowledge.known_until_us, Some(post.known_from_us));
    assert_eq!(past_knowledge.memory.valid_to, None);
    assert!(store
        .read_version_at(
            &scope,
            &id,
            &TemporalRead {
                known_at_us: Some(post.known_from_us),
                effective_at: Some(boundary),
            }
        )
        .unwrap()
        .is_none());
    assert!(store
        .read_version_at(
            &scope,
            &next.memory.id,
            &TemporalRead {
                known_at_us: Some(first.known_from_us),
                effective_at: Some(boundary),
            }
        )
        .unwrap()
        .is_none());
}

#[test]
fn correction_and_forgetting_revoke_historical_bodies() {
    for forget in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.sqlite");
        let db = Db::open(&path).unwrap();
        let store = db.memory_store();
        let scope = store.scope("hino").unwrap();
        let id = manual(&store, &scope, "需要撤回的旧叙述");
        let first = today(&store, &scope, &id);
        transition(&store, &scope, &first).unwrap();
        let current = today(&store, &scope, &id);
        let command = if forget {
            UserMutation::Delete {
                operation_id: "forget".into(),
                target: current.memory.reference(),
            }
        } else {
            UserMutation::Correct {
                operation_id: "correct".into(),
                target: current.memory.reference(),
                content: "同一来源的修正叙述".into(),
            }
        };
        store.apply_user_mutation(&scope, command).unwrap();
        let read = TemporalRead {
            known_at_us: Some(first.known_from_us),
            effective_at: None,
        };
        assert!(store.read_version_at(&scope, &id, &read).unwrap().is_none());
        let sql = Connection::open(&path).unwrap();
        let archives: i64 = sql
            .query_row(
                "SELECT count(*) FROM memory_item_history WHERE bot_id='hino' AND memory_id=?",
                [&id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(archives, 0, "revocation must remove old bodies");
        if !forget {
            let corrected = today(&store, &scope, &id);
            assert_eq!(corrected.memory.content, "同一来源的修正叙述");
            assert_eq!(corrected.reason, RevisionReason::Corrected);
        }
    }
}

#[test]
fn rolled_back_state_change_does_not_publish_a_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synthetic.sqlite");
    let db = Db::open(&path).unwrap();
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let id = manual(&store, &scope, "旧状态仍有效");
    let first = today(&store, &scope, &id);
    let sql = Connection::open(&path).unwrap();
    sql.execute_batch(
        "CREATE TRIGGER fail_new_fact BEFORE INSERT ON memory_items
      WHEN NEW.content='后来改到东门' BEGIN SELECT RAISE(ABORT,'synthetic write failure'); END;",
    )
    .unwrap();
    assert!(transition(&store, &scope, &first).is_err());
    let after = today(&store, &scope, &id);
    assert_eq!(after.known_from_us, first.known_from_us);
    assert_eq!(after.memory.status, MemoryStatus::Active);
    assert_eq!(after.memory.revision, first.memory.revision);
    let history: i64 = sql
        .query_row("SELECT count(*) FROM memory_item_history", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(history, 0);
}

#[test]
fn revoked_body_cannot_reappear_through_a_different_records_topic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synthetic.sqlite");
    let db = Db::open(&path).unwrap();
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let private = "原记录里待遗忘的独立片段";
    let id = manual(&store, &scope, private);
    let first = today(&store, &scope, &id);
    let middle_id = transition(&store, &scope, &first)
        .unwrap()
        .affected_ids
        .remove(0);
    let sql = Connection::open(&path).unwrap();
    // Old data could use an earlier claim's body as the topic label.
    sql.execute(
        "UPDATE memory_items SET topic_key=? WHERE id=?",
        [private, &middle_id],
    )
    .unwrap();
    let middle = today(&store, &scope, &middle_id);
    let next = store
        .apply_user_mutation(
            &scope,
            UserMutation::Transition {
                operation_id: "another-change".into(),
                target: middle.memory.reference(),
                draft: MemoryDraft::fact("另一条独立的新事实", vec![]),
                state_change: true,
            },
        )
        .unwrap()
        .affected_ids
        .remove(0);
    let old = today(&store, &scope, &id);
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Delete {
                operation_id: "forget-derived-topic".into(),
                target: old.memory.reference(),
            },
        )
        .unwrap();
    let current = today(&store, &scope, &next);
    assert_eq!(current.memory.content, "另一条独立的新事实");
    assert_eq!(current.memory.topic_key, None);
    let historical = TemporalRead {
        known_at_us: Some(middle.known_from_us),
        effective_at: None,
    };
    assert!(store
        .read_version_at(&scope, &middle_id, &historical)
        .unwrap()
        .is_none());
}
