use hino_chat_core::{
    context::ContextAssembler,
    db::Db,
    memory::{MemoryRetriever, RevisionReason, TemporalRead},
    models::*,
};

#[test]
fn long_basic_chat_input_is_not_rejected_by_optional_retrieval_limits() {
    let (db, _, c, m) = setup();
    let text = "长".repeat(30000);
    let input = db
        .context_input(&c, &m, &text)
        .expect("optional search must not impose a new basic-chat input limit");
    let error = ContextAssembler::assemble(input, None).unwrap_err();
    let hino_chat_core::context::ContextError::CompatibilityChoice { binding, .. } = error else {
        panic!("must preserve the existing one-time compatibility path");
    };
    let p = ContextAssembler::assemble(db.context_input(&c, &m, &text).unwrap(), Some(&binding))
        .unwrap();
    assert_eq!(p.messages().last().unwrap().content, text);
    assert_eq!(p.notice.memory_count, 0);
}

fn setup() -> (Db, String, String, String) {
    let db = Db::memory().unwrap();
    let p = db
        .save_provider(ProviderInput {
            id: None,
            name: "mock".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            api_key: None,
            models: vec![ModelInput {
                id: None,
                model_id: "mock".into(),
                name: "mock".into(),
            }],
        })
        .unwrap();
    let bot = db
        .save_bot(BotInput {
            memory_mode: None,
            id: None,
            name: "小翩".into(),
            persona: "温和".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    let conv = db
        .new_bot_conversation(&bot.id, Some(&p.models[0].id))
        .unwrap();
    (db, bot.id, conv.id, p.models[0].id.clone())
}

#[test]
fn schema3_upgrade_preserves_memory_and_rebuilds_only_derivatives_with_rollback() {
    use rusqlite::Connection;
    for conflict in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic-v3.sqlite");
        let c = Connection::open(&path).unwrap();
        c.execute_batch(include_str!("../migrations/001_initial.sql"))
            .unwrap();
        c.execute_batch(include_str!("../migrations/002_bots.sql"))
            .unwrap();
        c.execute_batch(include_str!("../migrations/003_memory.sql"))
            .unwrap();
        c.pragma_update(None, "user_version", 3).unwrap();
        c.execute_batch("INSERT INTO memory_items(id,bot_id,kind,content,epistemic,content_fingerprint,created_at,updated_at,created_revision,origin,manual_lock,algorithm_version) VALUES('old-memory','hino','fact','喜欢桂花茶','asserted','synthetic','2025-01-01T00:00:00Z','2025-01-01T00:00:00Z',1,'manual',1,'manual-v1'); INSERT INTO memory_sources(bot_id,memory_id,source_kind,source_ref,source_time,support_kind) VALUES('hino','old-memory','manual','original-manual-source','2025-01-01T00:00:00Z','full'); INSERT INTO providers VALUES('opaque','synthetic','http://127.0.0.1:9/v1',X'00FF1122');").unwrap();
        if conflict {
            c.execute("CREATE TABLE memory_fts(conflict TEXT)", [])
                .unwrap();
        }
        drop(c);
        let result = Db::open(&path);
        if conflict {
            assert!(result.is_err());
            let c = Connection::open(&path).unwrap();
            assert_eq!(
                c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                    .unwrap(),
                3
            );
            assert_eq!(
                c.query_row("SELECT content FROM memory_items", [], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                "喜欢桂花茶"
            );
        } else {
            let db = result.unwrap();
            let store = db.memory_store();
            let scope = store.scope("hino").unwrap();
            assert_eq!(
                store.inspect(&scope, "old-memory").unwrap().content,
                "喜欢桂花茶"
            );
            assert_eq!(
                store.sources(&scope, "old-memory").unwrap()[0].source_ref,
                "original-manual-source"
            );
            let baseline = store
                .read_version_at(&scope, "old-memory", &TemporalRead::default())
                .unwrap()
                .unwrap();
            let old_time = chrono::DateTime::parse_from_rfc3339("2025-01-01T00:00:00Z").unwrap();
            assert_eq!(baseline.reason, RevisionReason::LegacySnapshot);
            assert_eq!(baseline.memory.created_at, "2025-01-01T00:00:00Z");
            assert!(baseline.known_from_us > old_time.timestamp_micros());
            assert!(store
                .read_version_at(
                    &scope,
                    "old-memory",
                    &TemporalRead {
                        known_at_us: Some(old_time.timestamp_micros()),
                        effective_at: None,
                    }
                )
                .unwrap()
                .is_none());
            assert_eq!(
                MemoryRetriever::search(&store, &scope, "桂花茶", 10)
                    .unwrap()
                    .items
                    .len(),
                1
            );
            let c = Connection::open(&path).unwrap();
            assert_eq!(
                c.query_row(
                    "SELECT hex(key_blob) FROM providers WHERE id='opaque'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                "00FF1122"
            );
            assert_eq!(
                c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                    .unwrap(),
                37
            );
        }
        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .contains("v3-backup")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        let backup = Connection::open(&backups[0]).unwrap();
        assert_eq!(
            backup
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert_eq!(
            backup
                .query_row("SELECT content FROM memory_items", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "喜欢桂花茶"
        );
    }
}
