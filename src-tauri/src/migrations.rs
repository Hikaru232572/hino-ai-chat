//! Ordered, transactional schema upgrades. Never call against user data in tests.
use crate::models::id;
use rusqlite::{types::ValueRef, Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) const CURRENT_SCHEMA: i64 = 37;
fn db_error(error: rusqlite::Error) -> String {
    #[cfg(debug_assertions)]
    {
        eprintln!("migrations: {error}");
    }
    "数据库升级失败；已回滚，请保留原数据和备份。".into()
}

struct Snapshot {
    tables: Vec<(String, (u64, Vec<u8>))>,
    settings: Vec<(String, String)>,
}
fn fingerprint(c: &Connection, query: &str) -> Result<(u64, Vec<u8>), String> {
    let mut stmt = c.prepare(query).map_err(db_error)?;
    let columns = stmt.column_count();
    let mut rows = stmt.query([]).map_err(db_error)?;
    let mut hash = Sha256::new();
    let mut count = 0;
    while let Some(row) = rows.next().map_err(db_error)? {
        hash.update([0xff]);
        for i in 0..columns {
            match row.get_ref(i).map_err(db_error)? {
                ValueRef::Null => hash.update([0]),
                ValueRef::Integer(v) => {
                    hash.update([1]);
                    hash.update(v.to_le_bytes());
                }
                ValueRef::Real(v) => {
                    hash.update([2]);
                    hash.update(v.to_bits().to_le_bytes());
                }
                ValueRef::Text(v) | ValueRef::Blob(v) => {
                    hash.update([
                        if matches!(row.get_ref(i).map_err(db_error)?, ValueRef::Text(_)) {
                            3
                        } else {
                            4
                        },
                    ]);
                    hash.update((v.len() as u64).to_le_bytes());
                    hash.update(v);
                }
            }
        }
        count += 1;
    }
    Ok((count, hash.finalize().to_vec()))
}
impl Snapshot {
    fn capture(c: &Connection, version: i64) -> Result<Self, String> {
        let mut tables = Vec::new();
        let mut names = vec!["providers", "models", "conversations", "messages", "bots"];
        if version >= 3 {
            names.extend([
                "memory_items",
                "memory_sources",
                "memory_rules",
                "bot_memory_state",
                "message_ai_state",
                "message_context_links",
                "memory_jobs",
                "memory_progress",
                "memory_attempts",
                "model_profiles",
            ]);
        }
        if version >= 5 {
            names.extend(["deleted_message_coordinates", "retained_context_links"]);
        }
        if version >= 6 {
            names.extend([
                "memory_settings",
                "memory_daily_budget",
                "memory_backfill_consent",
            ]);
        }
        if version >= 7 {
            names.extend(["memory_controls", "memory_restore_grants"]);
        }
        if version >= 10 {
            names.extend(["codex_tasks"]);
        }
        if version >= 11 {
            names.extend(["reminders"]);
        }
        if version >= 12 {
            names.extend(["agent_auto_memory_cleanup"]);
        }
        if version >= 15 {
            names.extend(["agent_models"]);
        }
        if version >= 16 {
            names.push("magpie_gateway");
        }
        if version >= 17 {
            names.extend(["memory_support_groups", "memory_support_members"]);
        }
        if version >= 18 {
            names.extend(["memory_authority_clock", "memory_item_history"]);
        }
        if version >= 19 {
            names.extend(["memory_remote_grants", "memory_remote_audit_key", "memory_remote_deliveries", "memory_remote_delivery_sources", "memory_native_cleanup"]);
        }
        if version >= 22 {
            names.extend(["memory_formation_service", "memory_organizer_backoff"]);
        }
        if version >= 23 {
            names.extend(["memory_cognition_key", "memory_cognition_signals", "memory_cognition_reviews"]);
        }
        if version >= 24 {
            names.extend(["attachments", "message_attachments", "attachment_dependencies",
                "attachment_native_sources", "attachment_file_cleanup"]);
        }
        if version >= 25 {
            names.push("codex_attachment_origins");
        }
        if version >= 26 {
            names.push("codex_task_attachment_sources");
        }
        for name in names {
            if name == "bots" && version < 2 {
                continue;
            }
            let columns = c
                .prepare(&format!("PRAGMA table_info({name})"))
                .map_err(db_error)?
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(db_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db_error)?;
            if columns.is_empty() {
                return Err("旧数据库结构不完整，未升级。".into());
            }
            let projection = columns
                .iter()
                .map(|s| format!("\"{}\"", s.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(",");
            let query = format!("SELECT {projection} FROM {name} ORDER BY rowid");
            tables.push((query.clone(), fingerprint(c, &query)?));
        }
        let settings = c
            .prepare("SELECT key,value FROM settings ORDER BY key")
            .map_err(db_error)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error)?;
        Ok(Self { tables, settings })
    }
    fn verify(&self, c: &Connection) -> Result<(), String> {
        for (query, original) in &self.tables {
            if &fingerprint(c, query)? != original {
                return Err("升级数据校验不一致，已回滚。".into());
            }
        }
        for (key, value) in &self.settings {
            let after: Option<String> = c
                .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(db_error)?;
            if after.as_ref() != Some(value) {
                return Err("升级设置校验不一致，已回滚。".into());
            }
        }
        Ok(())
    }
}
fn integrity(c: &Connection) -> Result<(), String> {
    let ok: String = c
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(db_error)?;
    let mut statement = c.prepare("PRAGMA foreign_key_check").map_err(db_error)?;
    if ok != "ok"
        || statement
            .query([])
            .map_err(db_error)?
            .next()
            .map_err(db_error)?
            .is_some()
    {
        return Err("数据库完整性或外键校验失败，未完成升级。".into());
    }
    Ok(())
}

pub(crate) fn upgrade(c: &Connection, path: Option<&Path>) -> Result<(), String> {
    let mut version: i64 = c
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(db_error)?;
    if version > CURRENT_SCHEMA {
        return Err("数据版本高于此应用版本，请使用较新的 hino。".into());
    }
    c.pragma_update(None, "foreign_keys", true)
        .map_err(db_error)?;
    if version == CURRENT_SCHEMA {
        return Ok(());
    }
    if version == 0 {
        c.execute_batch(include_str!("../migrations/001_initial.sql"))
            .map_err(db_error)?;
        version = 1;
        // Fresh databases have no old user data requiring a disk backup.
        return migrate(c, version, None);
    }
    migrate(c, version, path)
}
fn migrate(c: &Connection, version: i64, path: Option<&Path>) -> Result<(), String> {
    migrate_to(c, version, path, CURRENT_SCHEMA)
}

fn migrate_to(c: &Connection, version: i64, path: Option<&Path>, target: i64) -> Result<(), String> {
    integrity(c)?;
    let before = Snapshot::capture(c, version)?;
    if let Some(path) = path {
        let backup = path.with_file_name(format!(
            "{}.v{version}-backup-{}.sqlite",
            path.file_stem().unwrap_or_default().to_string_lossy(),
            id()
        ));
        c.execute("VACUUM main INTO ?1", [backup.to_string_lossy().as_ref()])
            .map_err(|_| "升级前一致性备份失败，未升级；请检查空间和权限。".to_string())?;
        let copy = Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(db_error)?;
        integrity(&copy)?;
        before.verify(&copy)?;
        let v: i64 = copy
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(db_error)?;
        if v != version {
            return Err("升级备份版本校验失败，未升级。".into());
        }
    }
    let tx = c.unchecked_transaction().map_err(db_error)?;
    if version < 2 {
        tx.execute_batch(include_str!("../migrations/002_bots.sql"))
            .map_err(db_error)?;
    }
    if version < 3 {
        tx.execute_batch(include_str!("../migrations/003_memory.sql"))
            .map_err(db_error)?;
    }
    if version < 4 {
        tx.execute_batch(include_str!("../migrations/004_memory_search.sql"))
            .map_err(db_error)?;
    }
    if version < 5 {
        tx.execute_batch(include_str!("../migrations/005_history_search.sql"))
            .map_err(db_error)?;
    }
    if version < 6 {
        tx.execute_batch(include_str!("../migrations/006_memory_jobs.sql"))
            .map_err(db_error)?;
    }
    if version < 7 {
        tx.execute_batch(include_str!("../migrations/007_memory_controls.sql"))
            .map_err(db_error)?;
    }
    if version < 8 {
        tx.execute_batch(include_str!("../migrations/008_agent_sessions.sql"))
            .map_err(db_error)?;
    }
    if version < 9 {
        tx.execute_batch(include_str!("../migrations/009_agent_context_cleanup.sql"))
            .map_err(db_error)?;
    }
    if version < 10 {
        tx.execute_batch(include_str!("../migrations/010_codex_tasks.sql"))
            .map_err(db_error)?;
    }
    if version < 11 {
        tx.execute_batch(include_str!("../migrations/011_reminders.sql"))
            .map_err(db_error)?;
    }
    if version < 12 {
        tx.execute_batch(include_str!("../migrations/012_auto_memory_cleanup.sql"))
            .map_err(db_error)?;
    }
    if version < 13 {
        tx.execute_batch(include_str!("../migrations/013_agent_workspace.sql"))
            .map_err(db_error)?;
    }
    if version < 14 {
        tx.execute_batch(include_str!("../migrations/014_agent_config_root.sql"))
            .map_err(db_error)?;
    }
    if version < 15 {
        tx.execute_batch(include_str!("../migrations/015_agent_models.sql"))
            .map_err(db_error)?;
    }
    if version < 16 {
        tx.execute_batch(include_str!("../migrations/016_magpie_gateway.sql"))
            .map_err(db_error)?;
    }
    if version < 17 {
        tx.execute_batch(include_str!("../migrations/017_memory_evidence.sql"))
            .map_err(db_error)?;
    }
    if version < 18 {
        tx.execute_batch(include_str!("../migrations/018_memory_revisions.sql"))
            .map_err(db_error)?;
    }
    if version < 19 {
        tx.execute_batch(include_str!("../migrations/019_memory_remote_authorization.sql"))
            .map_err(db_error)?;
    }
    if version < 20 {
        tx.execute_batch(include_str!("../migrations/020_memory_embeddings.sql"))
            .map_err(db_error)?;
    }
    if version < 21 {
        tx.execute_batch(include_str!("../migrations/021_memory_compact_vectors.sql"))
            .map_err(db_error)?;
        crate::memory::embedding::compact_v20_vectors(&tx).map_err(db_error)?;
    }
    if version < 22 {
        tx.execute_batch(include_str!("../migrations/022_memory_formation.sql"))
            .map_err(db_error)?;
    }
    if version < 23 {
        tx.execute_batch(include_str!("../migrations/023_memory_cognition.sql"))
            .map_err(db_error)?;
    }
    if version < 24 {
        tx.execute_batch(include_str!("../migrations/024_attachments.sql"))
            .map_err(db_error)?;
    }
    if version < 25 {
        tx.execute_batch(include_str!("../migrations/025_attachment_task_scope.sql"))
            .map_err(db_error)?;
    }
    if version < 26 {
        // The first v25 candidate did not have dependency_count. Preserve
        // those origins but give them no authority to disclose legacy tasks.
        let has_count: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('codex_attachment_origins') WHERE name='dependency_count')",
            [], |row| row.get(0),
        ).map_err(db_error)?;
        if !has_count {
            tx.execute_batch("ALTER TABLE codex_attachment_origins ADD COLUMN dependency_count INTEGER NOT NULL DEFAULT 0")
                .map_err(db_error)?;
        }
        tx.execute_batch(include_str!("../migrations/026_codex_attachment_sources.sql"))
            .map_err(db_error)?;
    }
    before.verify(&tx)?;
    if version < 27 {
        tx.execute_batch(include_str!("../migrations/027_embedded_sdk.sql"))
            .map_err(db_error)?;
    }
    if version < 28 {
        // Idempotent: old test fixtures and partial upgrades may already hold
        // the column; only add it once.
        let has_revision: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('agent_sessions') WHERE name='history_revision')",
            [], |row| row.get(0),
        ).map_err(db_error)?;
        if !has_revision {
            tx.execute_batch(include_str!("../migrations/028_conversation_history_revisions.sql"))
                .map_err(db_error)?;
        } else {
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS conversation_history_revisions(
                   conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
                   revision INTEGER NOT NULL
                 )",
            )
            .map_err(db_error)?;
        }
    }
    if version < 29 {
        // Idempotent: old test fixtures and partial upgrades may already hold
        // the media_jobs table; only create it once.
        let has_jobs: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='media_jobs')",
            [], |row| row.get(0),
        ).map_err(db_error)?;
        if !has_jobs {
            tx.execute_batch(include_str!("../migrations/029_media_jobs.sql"))
                .map_err(db_error)?;
        }
    }
    if version < 30 {
        let has_binding: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('media_jobs') WHERE name='authorization')",
            [], |row| row.get(0),
        ).map_err(db_error)?;
        if !has_binding {
            tx.execute_batch(include_str!("../migrations/030_media_jobs_binding.sql"))
                .map_err(db_error)?;
        }
    }
    if version < 31 {
        tx.execute_batch(include_str!("../migrations/031_native_message_output.sql"))
            .map_err(db_error)?;
    }
    if version < 32 {
        tx.execute_batch(include_str!(
            "../migrations/032_agent_runs_blocks_artifacts.sql"
        ))
        .map_err(db_error)?;
    }
    if version < 33 && target >= 33 {
        // Some upgrade fixtures replay earlier versions on an already extended database.
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('agent_models') WHERE name='endpoint_tier')",
            [], |row| row.get(0),
        ).map_err(db_error)?;
        if !present {
            tx.execute_batch(include_str!("../migrations/033_agent_model_profiles_and_matrix.sql"))
                .map_err(db_error)?;
        }
        tx.prepare("SELECT m.auth_mode,m.alias_opus,m.alias_sonnet,m.alias_haiku,m.alias_small_fast,
                    m.alias_subagent,m.declared_vision,m.declared_thinking,m.declared_image_gen,
                    c.agent_model_id,v.binding FROM agent_models m, conversations c, agent_model_verifications v LIMIT 0")
            .map_err(db_error)?;
    }
    if version < 34 && target >= 34 {
        // Upgrade tests also replay historical versions on extended databases.
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('bots') WHERE name='memory_mode')",
            [], |row| row.get(0),
        ).map_err(db_error)?;
        if !present {
            tx.execute_batch(include_str!("../migrations/034_memory_isolation_and_workspace_undo.sql"))
                .map_err(db_error)?;
        }
        tx.prepare("SELECT b.memory_mode,c.session_kind,u.summary_json FROM bots b, conversations c, workspace_undo_records u LIMIT 0")
            .map_err(db_error)?;
    }
    if version < 35 && target >= 35 {
        tx.execute_batch(include_str!("../migrations/035_mcp_servers_and_tool_policies.sql"))
            .map_err(db_error)?;
    }
    if version < 36 && target >= 36 {
        tx.execute_batch(include_str!("../migrations/036_hino_core_delegation_and_memory_candidates.sql"))
            .map_err(db_error)?;
    }
    if version < 37 && target >= 37 {
        tx.execute_batch(include_str!("../migrations/037_bot_automations.sql"))
            .map_err(db_error)?;
    }
    integrity(&tx)?;
    if version == 1 {
        let invalid: i64 = tx
            .query_row(
                "SELECT count(*) FROM conversations WHERE bot_id IS NULL OR bot_id<>'hino'",
                [],
                |r| r.get(0),
            )
            .map_err(db_error)?;
        if invalid != 0 {
            return Err("旧会话人物归属校验失败，已回滚。".into());
        }
    }
    tx.pragma_update(None, "user_version", target)
        .map_err(db_error)?;
    tx.commit().map_err(db_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrade_034_adds_mcp_registry_without_changing_existing_data() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(include_str!("../migrations/001_initial.sql")).unwrap();
        migrate_to(&connection, 1, None, 34).unwrap();
        connection.execute("INSERT INTO settings(key,value) VALUES('stage-c-fixture','preserved')", []).unwrap();
        assert!(connection.prepare("SELECT id FROM mcp_servers").is_err());
        upgrade(&connection, None).unwrap();
        assert_eq!(connection.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(), 37);
        assert_eq!(connection.query_row("SELECT value FROM settings WHERE key='stage-c-fixture'", [], |row| row.get::<_, String>(0)).unwrap(), "preserved");
        assert_eq!(connection.query_row("SELECT count(*) FROM mcp_servers", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
    }
    #[test]
    fn upgrade_035_preserves_conversations_and_messages() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../migrations/001_initial.sql")).unwrap();
        migrate_to(&db, 1, None, 35).unwrap();
        db.execute_batch("INSERT INTO conversations(id,title,updated_at,bot_id,session_kind)
            VALUES('legacy','Retained','1','hino','agent_task');
            INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at)
            VALUES('legacy-message','legacy','legacy-turn','user','Untouched text','complete','Fixture','1');").unwrap();
        upgrade(&db, None).unwrap();
        assert_eq!(db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(), 37);
        assert_eq!(db.query_row("SELECT title || ':' || session_kind FROM conversations WHERE id='legacy'",
            [], |row| row.get::<_, String>(0)).unwrap(), "Retained:agent_task");
        assert_eq!(db.query_row("SELECT content FROM messages WHERE id='legacy-message'",
            [], |row| row.get::<_, String>(0)).unwrap(), "Untouched text");
        for table in ["delegated_tasks", "memory_candidates"] {
            assert_eq!(db.query_row(&format!("SELECT count(*) FROM {table}"), [],
                |row| row.get::<_, i64>(0)).unwrap(), 0);
        }
    }

    #[test]
    fn upgrade_036_preserves_delegations() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../migrations/001_initial.sql")).unwrap();
        migrate_to(&db, 1, None, 36).unwrap();
        db.execute_batch("INSERT INTO conversations(id,title,updated_at,bot_id) VALUES('parent','Parent','1','hino');
            INSERT INTO delegated_tasks(id,parent_conversation_id,title,prompt,created_at,updated_at)
            VALUES('d','parent','Retained','Prompt','1','1');
            INSERT INTO memory_candidates(id,source_task_id,content,created_at) VALUES('m','d','Fact','1');").unwrap();
        upgrade(&db, None).unwrap();
        assert_eq!(db.pragma_query_value(None,"user_version",|row| row.get::<_, i64>(0)).unwrap(), 37);
        assert_eq!(db.query_row("SELECT d.title || ':' || m.content FROM delegated_tasks d
            JOIN memory_candidates m ON m.source_task_id=d.id",[],|row| row.get::<_, String>(0)).unwrap(), "Retained:Fact");
        assert_eq!(db.query_row("SELECT count(*) FROM bot_automations",[],|row| row.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn upgrade_032_preserves_old_model() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(include_str!("../migrations/001_initial.sql")).unwrap();
        migrate_to(&c, 1, None, 32).unwrap();
        c.execute("INSERT INTO agent_models(id,name,provider,base_url,model_id,created_at,updated_at) VALUES('a','A','claude','','opus','1','1')", []).unwrap();
        upgrade(&c, None).unwrap();
        let defaults: bool = c.query_row("SELECT endpoint_tier='anthropic_official' AND auth_mode='x-api-key' AND alias_haiku='' AND declared_vision=0 AND model_id='opus' FROM agent_models WHERE id='a'", [], |r| r.get(0)).unwrap();
        assert!(defaults);
    }

    #[test]
    fn upgrade_033_preserves_data_and_separates_conversation_kinds() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(include_str!("../migrations/001_initial.sql")).unwrap();
        migrate_to(&c, 1, None, 33).unwrap();
        c.execute_batch(
            "INSERT INTO bots(id,name,persona,created_at,updated_at) VALUES('child','Child','Persona','1','1');
             INSERT INTO conversations(id,bot_id,title,updated_at) VALUES
             ('personal','hino','Old personal','1'),('task','child','Old child','1');"
        ).unwrap();
        upgrade(&c, None).unwrap();
        let rows: Vec<_> = c.prepare("SELECT b.memory_mode,c.session_kind,c.title FROM conversations c JOIN bots b ON b.id=c.bot_id ORDER BY c.id")
            .unwrap().query_map([], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?)))
            .unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(rows, [
            ("baishou".into(), "hino_personal".into(), "Old personal".into()),
            ("session_only".into(), "agent_task".into(), "Old child".into()),
        ]);
    }

    fn old() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(include_str!("../migrations/001_initial.sql"))
            .unwrap();
        c.execute_batch(include_str!("../migrations/002_bots.sql"))
            .unwrap();
        c.pragma_update(None, "user_version", 2).unwrap();
        c
    }
    #[test]
    fn sqlite_full_rolls_back_without_disabling_constraints() {
        let c = old();
        let pages: i64 = c
            .pragma_query_value(None, "page_count", |r| r.get(0))
            .unwrap();
        c.pragma_update(None, "max_page_count", pages).unwrap();
        assert!(upgrade(&c, None).is_err());
        assert_eq!(
            c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert!(c.prepare("SELECT * FROM memory_items").is_err());
    }
    #[test]
    fn failed_backup_location_never_starts_schema_changes() {
        let c = old();
        let dir = tempfile::tempdir().unwrap();
        let impossible = dir.path().join("missing").join("chat.sqlite");
        assert!(upgrade(&c, Some(&impossible)).is_err());
        assert_eq!(
            c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert!(c.prepare("SELECT * FROM memory_items").is_err());
    }

    #[test]
    fn v20_projection_is_compacted_without_mutating_authoritative_evidence() {
        use crate::{db::Db, memory::{MemoryDraft, UserMutation}};
        use rusqlite::params;

        let database = Db::memory().unwrap();
        let store = database.memory_store();
        let scope = store.scope("hino").unwrap();
        let source = store.apply_user_mutation(&scope, UserMutation::Add {
            operation_id: id(),
            draft: MemoryDraft::fact("合成本地迁移校验原文。", vec![]),
        }).unwrap().affected_ids.remove(0);
        store.sync_memory_index(&scope).unwrap();
        let before = store.inspect(&scope, &source).unwrap();
        let conn = &database.conn;
        conn.execute_batch("DROP TRIGGER memory_embedding_privacy; DROP TRIGGER memory_embedding_projection; DROP TABLE memory_embeddings;").unwrap();
        conn.execute_batch(include_str!("../migrations/020_memory_embeddings.sql")).unwrap();
        // Remove the additive objects introduced after v20 before replaying the upgrade.
        conn.execute_batch(
            "DROP TRIGGER invalidate_attachment_native_after_source_revoke;
             DROP TRIGGER invalidate_attachment_native_before_source_delete;
             DROP TRIGGER queue_attachment_file_cleanup;
             DROP TABLE attachment_native_sources;
             DROP TABLE attachment_dependencies;
             DROP TABLE message_attachments;
             DROP TABLE attachments;
             DROP TABLE attachment_file_cleanup;
             DROP TABLE codex_task_attachment_sources;
             DROP TABLE codex_attachment_origins;
             DROP TRIGGER memory_cognition_root_edit;
             DROP TRIGGER memory_cognition_root_delete;
             DROP INDEX memory_cognition_items;
             DROP TABLE memory_cognition_reviews;
             DROP TABLE memory_cognition_signals;
             DROP TABLE memory_cognition_key;
             DROP TRIGGER memory_formation_source_edited;
             DROP TABLE memory_formation_service;
             DROP TABLE memory_organizer_backoff;
             DROP INDEX one_unfinished_memory_range;
             DROP INDEX one_unfinished_memory_repair;
             DROP INDEX memory_formation_work_key;
             DROP INDEX memory_formation_window;
             DROP INDEX memory_formation_dirty;
             ALTER TABLE memory_jobs DROP COLUMN batch_through;
             ALTER TABLE memory_jobs DROP COLUMN needs_rebuild;
             ALTER TABLE memory_jobs DROP COLUMN repair_of;
             ALTER TABLE memory_jobs DROP COLUMN work_key;
             CREATE UNIQUE INDEX one_unfinished_memory_range ON memory_jobs(bot_id,conversation_id,lane)
                WHERE status IN ('pending','running','retry_wait','paused');",
        ).unwrap();
        conn.pragma_update(None, "user_version", 20).unwrap();
        let mut old_vector = vec![0_u8; 4096];
        old_vector[..4].copy_from_slice(&1.0f32.to_le_bytes());
        conn.execute(
            "INSERT INTO memory_embeddings(doc_rowid,bot_id,space,vector)
             SELECT doc_rowid,bot_id,'bge-m3-int8-469da05-cls-512-v1',?1
             FROM search_documents WHERE source_id=?2", params![old_vector, source],
        ).unwrap();

        upgrade(conn, None).unwrap();
        let (space, packed): (String, Vec<u8>) = conn.query_row(
            "SELECT space,vector FROM memory_embeddings", [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(space, crate::memory::embedding::SPACE);
        assert_eq!(packed.len(), 1028);
        assert_eq!(packed[4], 127);
        assert!(packed[5..].iter().all(|&code| code == 0));
        let after = store.inspect(&scope, &source).unwrap();
        assert_eq!(before.reference(), after.reference());
        assert_eq!(before.content, after.content);
    }
}
