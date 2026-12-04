//! Migration / rollback drill (task 11).
//!
//! Uses a temporary schema-27 database copy with synthetic attachments:
//! upgrade to the current schema, verify the pre-upgrade snapshot backup is
//! written and restorable, and verify an older build would refuse the new
//! schema rather than silently corrupting data.
use hino_chat_core::db::Db;
use rusqlite::Connection;

/// Build a genuine schema-27 database with a synthetic attachment row,
/// mirroring the historical state before this branch's migrations locked in.
fn schema27_with_attachment(root: &std::path::Path) -> std::path::PathBuf {
    let path = root.join("chat-v27.sqlite");
    let c = Connection::open(&path).unwrap();
    c.execute_batch(include_str!("../migrations/001_initial.sql")).unwrap();
    let mut version = 1;
    for sql in [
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
        include_str!("../migrations/017_memory_evidence.sql"),
        include_str!("../migrations/018_memory_revisions.sql"),
        include_str!("../migrations/019_memory_remote_authorization.sql"),
        include_str!("../migrations/020_memory_embeddings.sql"),
        include_str!("../migrations/021_memory_compact_vectors.sql"),
        include_str!("../migrations/022_memory_formation.sql"),
        include_str!("../migrations/023_memory_cognition.sql"),
        include_str!("../migrations/024_attachments.sql"),
        include_str!("../migrations/025_attachment_task_scope.sql"),
        include_str!("../migrations/026_codex_attachment_sources.sql"),
        include_str!("../migrations/027_embedded_sdk.sql"),
    ] {
        c.execute_batch(sql).unwrap();
        version += 1;
        c.pragma_update(None, "user_version", version).unwrap();
    }
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(),
        27
    );
    // Synthetic attachment row (mirrors what 024 defines).
    c.execute(
        "INSERT INTO attachments(id,bot_id,draft_id,name,media_type,byte_size,storage_key,created_at)
         VALUES('att-1','hino','draft-1','合成备忘.md','text/markdown',12,'att-1.md',0)",
        [],
    )
    .unwrap();
    drop(c);
    path
}

#[test]
fn schema27_copy_upgrades_to_current_with_verified_backup_and_restore() {
    let dir = tempfile::tempdir().unwrap();
    let path = schema27_with_attachment(dir.path());
    // Open with the current build: upgrades 27 -> 29.
    drop(Db::open(&path).unwrap());
    let c = Connection::open(&path).unwrap();
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(),
        29
    );
    // The attachment survived.
    let count: i64 = c
        .query_row("SELECT count(*) FROM attachments WHERE id='att-1'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
    drop(c);

    // The pre-upgrade backup exists and restores to schema 27 with the same
    // attachment (rollback path).
    let backups: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains("v27-backup"))
        .collect();
    assert_eq!(backups.len(), 1, "exactly one v27 snapshot backup");
    let restored = dir.path().join("restored.sqlite");
    std::fs::copy(backups[0].path(), &restored).unwrap();
    let old = Connection::open(restored).unwrap();
    assert_eq!(
        old.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(),
        27
    );
    let count: i64 = old
        .query_row("SELECT count(*) FROM attachments WHERE id='att-1'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1, "restored backup keeps the attachment");
    assert!(old.prepare("SELECT * FROM media_jobs").is_err(), "v27 snapshot has no media_jobs");
}

#[test]
fn a_future_schema_is_rejected_by_this_build_like_an_old_build_would_reject_ours() {
    let dir = tempfile::tempdir().unwrap();
    let path = schema27_with_attachment(dir.path());
    drop(Db::open(&path).unwrap());
    // Simulate a *newer* build having bumped the schema beyond 29 (the same
    // check an older build would hit on our 29 when the next version ships).
    let c = Connection::open(&path).unwrap();
    c.pragma_update(None, "user_version", 99).unwrap();
    drop(c);
    let error = match Db::open(&path) {
        Ok(_) => panic!("future schema 99 must be refused by this build"),
        Err(error) => error,
    };
    assert!(error.contains("版本高于"), "{error}");
    // The data is untouched by the refusal.
    let c = Connection::open(&path).unwrap();
    assert_eq!(c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), 99);
    let count: i64 = c
        .query_row("SELECT count(*) FROM attachments WHERE id='att-1'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn reopening_at_current_schema_is_cheap_and_data_stays() {
    let dir = tempfile::tempdir().unwrap();
    let path = schema27_with_attachment(dir.path());
    // Upgraded once...
    drop(Db::open(&path).unwrap());
    // ...then reopened: no second migration, no new backups.
    drop(Db::open(&path).unwrap());
    let backups = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains("backup"))
        .count();
    assert_eq!(backups, 1, "no duplicate backup on reopen at the same schema");
    let c = Connection::open(&path).unwrap();
    assert_eq!(c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), 29);
}