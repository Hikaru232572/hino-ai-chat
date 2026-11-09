//! Local management DTOs are never directly used as model context.
use super::{index, store::digest, types::*, MemoryStore};
use crate::chat::AppState;
use rusqlite::params;
use tauri::State;

impl MemoryStore<'_> {
    pub fn list(
        &self,
        scope: &BotScope,
        query: &str,
        cursor: Option<&MemoryCursor>,
        limit: usize,
    ) -> Result<MemoryPage> {
        if limit == 0 || limit > 50 || query.len() > 512 {
            return Err(MemoryError::InvalidInput);
        }
        let versions = self.versions(scope)?;
        let query = index::normalize(query.trim());
        let query_digest = digest(&query);
        if cursor.is_some_and(|c| {
            c.bot_id != scope.id()
                || c.versions != versions
                || c.query_digest != query_digest
                || c.before <= 0
        }) {
            return Err(MemoryError::Conflict);
        }
        let index_pending = self.sync_memory_index(scope)?;
        let index_revision: i64 = self.conn.query_row(
            "SELECT coverage_revision FROM search_index_state WHERE bot_id=? AND kind='memory'",
            [scope.id()],
            |r| r.get(0),
        )?;
        if cursor.is_some_and(|c| c.index_revision != index_revision) {
            return Err(MemoryError::Conflict);
        }
        let expression =
            index::expression(scope, &query).unwrap_or_else(|| "tokens : zzznomatchtoken".into());
        let ids=self.conn.prepare("SELECT id,row_id FROM memory_items WHERE bot_id=?1 AND row_id<?2 AND (?3='' OR instr(lower(content),?3)>0 OR id IN (SELECT d.source_id FROM memory_fts JOIN search_documents d ON d.doc_rowid=memory_fts.rowid WHERE memory_fts MATCH ?5 AND d.bot_id=?1 AND d.kind='memory' AND d.dirty=0 AND d.generation=1 AND d.source_revision=memory_items.revision)) ORDER BY row_id DESC LIMIT ?4")?
            .query_map(params![scope.id(),cursor.map_or(i64::MAX,|c|c.before),query,(limit+1) as i64,expression],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let next = (ids.len() > limit).then(|| MemoryCursor {
            bot_id: scope.id().into(),
            query_digest,
            versions,
            before: ids[limit - 1].1,
            index_revision,
        });
        let items = ids
            .iter()
            .take(limit)
            .map(|(id, _)| self.inspect(scope, id))
            .collect::<Result<_>>()?;
        Ok(MemoryPage {
            items,
            next,
            versions,
            index_pending,
        })
    }
}

#[tauri::command]
pub fn list_memories(
    state: State<AppState>,
    bot_id: String,
    query: String,
    cursor: Option<MemoryCursor>,
    limit: usize,
) -> std::result::Result<MemoryPage, String> {
    state.with_db(|db| {
        let store = db.memory_store();
        let scope = store.scope(&bot_id).map_err(|e| e.to_string())?;
        store
            .list(&scope, &query, cursor.as_ref(), limit)
            .map_err(|e| e.to_string())
    })
}
#[tauri::command]
pub fn mutate_memory(
    state: State<AppState>,
    bot_id: String,
    command: UserMutation,
) -> std::result::Result<MutationReceipt, String> {
    state.with_db(|db| {
        let store = db.memory_store();
        let scope = store.scope(&bot_id).map_err(|e| e.to_string())?;
        store
            .apply_user_mutation(&scope, command)
            .map_err(|e| e.to_string())
    })
}
#[tauri::command]
pub fn memory_sources(
    state: State<AppState>,
    bot_id: String,
    target: MemoryRef,
) -> std::result::Result<Vec<SourceRef>, String> {
    state.with_db(|db| {
        let store = db.memory_store();
        let scope = store.scope(&bot_id).map_err(|e| e.to_string())?;
        if store
            .inspect(&scope, &target.id)
            .map_err(|e| e.to_string())?
            .revision
            != target.revision
        {
            return Err("记忆已变化，请刷新后查看来源。".into());
        }
        store.sources(&scope, &target.id).map_err(|e| e.to_string())
    })
}
