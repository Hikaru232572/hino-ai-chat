use hino_chat_core::db::Db;
use hino_chat_core::memory::{MemoryRetriever, UserMutation};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

fn legacy(root: &Path) -> PathBuf {
    let path = root.join("chat.sqlite");
    let c = Connection::open(&path).unwrap();
    c.execute_batch(include_str!("../migrations/001_initial.sql"))
        .unwrap();
    c.execute_batch("PRAGMA journal_mode=WAL;
      INSERT INTO providers VALUES('p','旧服务','https://example.test/v1',X'00010203');
      INSERT INTO models VALUES('m','p','old-model','旧模型');
      INSERT INTO conversations VALUES('c','保留旧对话','m','old-time');
      INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES('u','c','t','user','原文换行\n第二行','complete','旧标签','old-time'),('a','c','t','assistant','旧回复','complete','旧标签','old-time');
      INSERT INTO settings VALUES('theme','dark'),('last_conversation','c'),('unknown','preserve');").unwrap();
    path
}
fn assert_legacy(c: &Connection) {
    assert_eq!(
        c.query_row("SELECT hex(key_blob) FROM providers", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "00010203"
    );
    assert_eq!(
        c.query_row(
            "SELECT group_concat(content,'|') FROM (SELECT content FROM messages ORDER BY seq)",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "原文换行\n第二行|旧回复"
    );
    assert_eq!(
        c.query_row("SELECT value FROM settings WHERE key='unknown'", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap(),
        "preserve"
    );
    assert_eq!(
        c.query_row("SELECT updated_at FROM conversations", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "old-time"
    );
}
#[test]
fn legacy_upgrade_creates_verified_backup_and_restores_without_data_loss() {
    let dir = tempfile::tempdir().unwrap();
    let path = legacy(dir.path());
    drop(Db::open(&path).unwrap());
    let c = Connection::open(&path).unwrap();
    assert_legacy(&c);
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        35
    );
    assert_eq!(
        c.query_row("SELECT bot_id FROM conversations", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "hino"
    );
    assert_eq!(
        c.query_row(
            "SELECT value FROM settings WHERE key='last_conversation:hino'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "c"
    );
    let backup: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("v1-backup")
        })
        .collect();
    assert_eq!(backup.len(), 1);
    let old = Connection::open_with_flags(&backup[0], OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_legacy(&old);
    assert_eq!(
        old.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    drop(old);
    let restored = dir.path().join("restored.sqlite");
    std::fs::copy(&backup[0], &restored).unwrap();
    drop(Db::open(&restored).unwrap());
    assert_legacy(&Connection::open(restored).unwrap());
    drop(c);
    drop(Db::open(&path).unwrap());
    assert_eq!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e
                .file_name()
                .to_string_lossy()
                .starts_with("chat.v1-backup"))
            .count(),
        1
    );
}
#[test]
fn failed_migration_rolls_back_and_future_version_is_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = legacy(dir.path());
    let c = Connection::open(&path).unwrap();
    c.execute("CREATE TABLE bots(conflict TEXT)", []).unwrap();
    drop(c);
    assert!(Db::open(&path).is_err());
    let c = Connection::open(&path).unwrap();
    assert_legacy(&c);
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(c.prepare("SELECT bot_id FROM conversations").is_err());
    c.pragma_update(None, "user_version", 99).unwrap();
    drop(c);
    assert!(Db::open(&path).is_err());
    let c = Connection::open(&path).unwrap();
    assert_legacy(&c);
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        99
    );
}

fn legacy_v16(root: &Path) -> PathBuf {
    let path = legacy(root);
    let old = Connection::open(&path).unwrap();
    old.pragma_update(None, "foreign_keys", true).unwrap();
    for migration in [
        include_str!("../migrations/002_bots.sql"),
        include_str!("../migrations/003_memory.sql"),
        include_str!("../migrations/004_memory_search.sql"),
        include_str!("../migrations/005_history_search.sql"),
        include_str!("../migrations/006_memory_jobs.sql"),
        include_str!("../migrations/007_memory_controls.sql"),
        include_str!("../migrations/008_agent_sessions.sql"),
        include_str!("../migrations/009_agent_context_cleanup.sql"),
        include_str!("../migrations/010_codex_tasks.sql"),
        include_str!("../migrations/011_reminders.sql"),
        include_str!("../migrations/012_auto_memory_cleanup.sql"),
        include_str!("../migrations/013_agent_workspace.sql"),
        include_str!("../migrations/014_agent_config_root.sql"),
        include_str!("../migrations/015_agent_models.sql"),
        include_str!("../migrations/016_magpie_gateway.sql"),
    ] {
        old.execute_batch(migration).unwrap();
    }
    old.pragma_update(None, "user_version", 16).unwrap();
    path
}

#[test]
fn v16_upgrade_does_not_turn_legacy_partial_support_into_a_fallback_after_withdrawal() {
    let dir = tempfile::tempdir().unwrap();
    let path = legacy_v16(dir.path());
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "UPDATE messages SET content='银杉茶选用大叶',created_at='2025-02-18T08:00:00Z' WHERE id='u';
         INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at)
         VALUES('partial','c','t2','user','银杉茶的茶叶','complete','旧模型','2025-02-18T08:01:00Z');
         INSERT INTO memory_items(id,bot_id,kind,content,epistemic,content_fingerprint,created_at,updated_at,created_revision,origin,algorithm_version)
         VALUES('mixed','hino','fact','银杉茶选用大叶','asserted','mixed-fingerprint','now','now',1,'automatic','legacy'),
               ('partial-only','hino','fact','银杉茶有茶叶','asserted','partial-fingerprint','now','now',1,'automatic','legacy');
         INSERT INTO memory_sources(bot_id,memory_id,source_kind,source_ref,live_message_id,conversation_ref,source_time,support_kind)
         VALUES('hino','mixed','message','u','u','c','2025-02-18T08:00:00Z','full'),
               ('hino','mixed','message','partial','partial','c','2025-02-18T08:01:00Z','partial'),
               ('hino','partial-only','message','partial','partial','c','2025-02-18T08:01:00Z','partial');",
    ).unwrap();
    drop(old);

    let db = Db::open(&path).unwrap();
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let recall = || MemoryRetriever::search(&store, &scope, "银杉茶", 10).unwrap();
    let before = recall();
    assert!(before.items.iter().any(|hit| hit.memory.id == "mixed"));
    assert!(before.items.iter().any(|hit| hit.memory.id == "partial-only"));

    store.apply_user_mutation(&scope, UserMutation::RemoveSource {
        operation_id: "withdraw-full-source".into(),
        message_id: "u".into(),
    }).unwrap();
    let after = recall();
    assert!(!after.items.iter().any(|hit| hit.memory.id == "mixed"));
    assert!(after.items.iter().any(|hit| hit.memory.id == "partial-only"));
}

#[test]
fn v18_upgrade_preserves_legacy_jobs_and_ranges_without_creating_remote_grants() {
    let dir = tempfile::tempdir().unwrap();
    let path = legacy_v16(dir.path());
    let old = Connection::open(&path).unwrap();
    old.pragma_update(None, "foreign_keys", true).unwrap();
    for migration in [
        include_str!("../migrations/017_memory_evidence.sql"),
        include_str!("../migrations/018_memory_revisions.sql"),
    ] {
        old.execute_batch(migration).unwrap();
    }
    old.execute_batch(
        "PRAGMA user_version=18;
         INSERT INTO memory_settings(bot_id,model_entry_id,enabled) VALUES('hino','m',1);
         INSERT INTO memory_backfill_consent(
              consent_id,bot_id,conversation_id,from_seq,to_seq,consumed_seq,created_at)
         VALUES('old-range','hino','c',0,2,1,'old-time');",
    ).unwrap();
    drop(old);
    drop(Db::open(&path).unwrap());
    let upgraded = Connection::open(&path).unwrap();
    assert_legacy(&upgraded);
    let state: (i64, i64, i64, i64) = upgraded.query_row(
        "SELECT enabled,backfill_enabled,
                (SELECT consumed_seq FROM memory_backfill_consent WHERE consent_id='old-range'),
                (SELECT count(*) FROM memory_remote_grants) FROM memory_settings WHERE bot_id='hino'",
        [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
    ).unwrap();
    assert_eq!(state, (1,0,1,0));
    for table in ["memory_fts_config", "history_fts_config"] {
        let enabled: i64 = upgraded.query_row(&format!("SELECT v FROM {table} WHERE k='secure-delete'"),
            [], |row| row.get(0)).unwrap();
        assert_eq!(enabled, 1);
    }
    let (_, _, uncheckpointed): (i64, i64, i64) = upgraded.query_row("PRAGMA wal_checkpoint(TRUNCATE)",
        [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    assert_eq!(uncheckpointed, 0);
    let backup = std::fs::read_dir(dir.path()).unwrap().filter_map(Result::ok)
        .find(|entry| entry.file_name().to_string_lossy().contains("v18-backup")).unwrap();
    let restored = Connection::open_with_flags(backup.path(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_legacy(&restored);
    assert_eq!(restored.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(), 18);
}
