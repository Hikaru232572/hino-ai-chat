use hino_chat_core::db::Db;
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
        17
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
