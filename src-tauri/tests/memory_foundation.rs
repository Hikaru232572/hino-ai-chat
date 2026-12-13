use hino_chat_core::db::Db;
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
        37
    );
    for (t, old) in tables.iter().zip(&before) {
        let mut current = rows(&c, t);
        if *t == "bots" {
            for row in &mut current {
                let mode = if row[0] == Value::Text("hino".into()) { "baishou" } else { "session_only" };
                assert_eq!(row.pop(), Some(Value::Text(mode.into())));
            }
        }
        if *t == "conversations" {
            for row in &mut current {
                let kind = if row[4] == Value::Text("hino".into()) { "hino_personal" } else { "agent_task" };
                assert_eq!(row.pop(), Some(Value::Text(kind.into())));
            }
            for row in &mut current {
                assert_eq!(row.pop(), Some(Value::Null), "legacy chat should inherit default");
            }
        }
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
        if table == "bots" {
            for row in &mut current {
                let mode = if row[0] == Value::Text("hino".into()) { "baishou" } else { "session_only" };
                assert_eq!(row.pop(), Some(Value::Text(mode.into())));
            }
        }
        if table == "conversations" {
            for row in &mut current {
                let kind = if row[4] == Value::Text("hino".into()) { "hino_personal" } else { "agent_task" };
                assert_eq!(row.pop(), Some(Value::Text(kind.into())));
            }
            for row in &mut current {
                assert_eq!(row.pop(), Some(Value::Null));
            }
        }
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

#[test]
fn schema6_upgrade_keeps_pending_privacy_rows_scoped_by_bot() {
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
    sql.execute_batch(
        "PRAGMA user_version=6;
         INSERT INTO bots(id,name,persona,created_at,updated_at)
         VALUES('a','A','persona','now','now');
         INSERT INTO memory_items(id,bot_id,kind,content,epistemic,content_fingerprint,
                                  created_at,updated_at,created_revision,origin,algorithm_version)
         VALUES('old-m','hino','fact','咖啡偏好','asserted','hash','now','now',1,'manual','old');
         INSERT INTO memory_rules(bot_id,operation_id,signature,kind,status,targets_json,
                                  scope_unknown,failure_code,created_at,updated_at)
         VALUES('hino','same-op','hash','forget','blocked_until_resolution','[]',1,NULL,'now','now'),
               ('a','same-op','hash','forget','failed','[]',1,'synthetic_retry','now','now'),
               ('hino','known','hash','forget','awaiting_confirmation',
                '[{\"kind\":\"memory\",\"id\":\"old-m\",\"revision\":1}]',0,NULL,'now','now');",
    )
    .unwrap();
    drop(sql);
    drop(Db::open(&path).unwrap());
    let sql = Connection::open(&path).unwrap();
    let control = |bot: &str, operation: &str| {
        sql.query_row(
            "SELECT status, json_array_length(candidates_json), failure_code
             FROM memory_controls WHERE bot_id=? AND operation_id=?",
            [bot, operation],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .unwrap()
    };
    assert_eq!(
        control("hino", "known"),
        ("awaiting_confirmation".into(), 1, None)
    );
    assert_eq!(
        control("hino", "same-op"),
        ("blocked_until_resolution".into(), 0, None)
    );
    assert_eq!(
        control("a", "same-op"),
        ("failed".into(), 0, Some("synthetic_retry".into()))
    );
}
