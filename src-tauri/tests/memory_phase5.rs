use hino_chat_core::{
    db::Db,
    memory::{HistoryQuery, HistoryRetriever},
};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn assert_integrity(path: &Path) {
    let sql = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let check: String = sql
        .pragma_query_value(None, "quick_check", |row| row.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    assert!(sql
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query([])
        .unwrap()
        .next()
        .unwrap()
        .is_none());
}

fn snapshot(from: &Path, to: &Path) {
    let source = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    source
        .execute("VACUUM INTO ?1", [to.to_str().unwrap()])
        .unwrap();
    assert_integrity(to);
}

fn schema(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

fn stop_during_migration(root: &Path) {
    let marker = root.join("migration.ready");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "interrupted_migration_worker", "--ignored"])
        .env("HINO_MIGRATION_TEST_ROOT", root)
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
    assert!(
        at_checkpoint,
        "child missed the migration checkpoint: {result}"
    );
    killed.unwrap();
    assert!(!result.success());
}

#[test]
#[ignore = "worker for the isolated process interruption test"]
fn interrupted_migration_worker() {
    let Some(root) = std::env::var_os("HINO_MIGRATION_TEST_ROOT").map(std::path::PathBuf::from)
    else {
        return;
    };
    let path = root.join("candidate.sqlite");
    let mut sql = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    let tx = sql.transaction().unwrap();
    tx.execute_batch(include_str!("../migrations/002_bots.sql"))
        .unwrap();
    tx.pragma_update(None, "user_version", 2).unwrap();
    fs::write(root.join("migration.ready"), []).unwrap();
    std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink()).unwrap();
    drop(tx);
}

#[test]
fn interrupted_migration_rolls_back_and_retry_recovers_searchable_history() {
    let root = tempfile::tempdir().unwrap();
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
    stop_during_migration(root.path());
    assert_eq!(schema(&candidate), 1);
    let sql = Connection::open(&candidate).unwrap();
    assert!(sql.prepare("SELECT id FROM bots").is_err());
    sql.execute("CREATE TABLE bots(conflict TEXT)", []).unwrap();
    drop(sql);
    assert!(Db::open(&candidate).is_err());
    assert_eq!(schema(&candidate), 1);

    fs::rename(&candidate, root.path().join("failed.sqlite")).unwrap();
    snapshot(&old, &candidate);
    let db = Db::open(&candidate).unwrap();
    assert_integrity(&candidate);
    assert_eq!(schema(&candidate), 34);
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
    drop(db);

    assert_eq!(schema(&old), 1);
    let reopened = Db::open(&candidate).unwrap();
    assert_eq!(reopened.messages("old-chat", None).unwrap().len(), 1);
    assert!(history_has(&reopened, "合成旧历史", "old-source"));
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
