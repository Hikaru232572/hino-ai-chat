//! Local history IPC and bounded indexing.
use super::*;
use crate::chat::AppState;
use tauri::State;

impl AppState {
    pub fn index_history_step(&self, bot: &str) -> std::result::Result<HistoryIndexStatus, String> {
        for _ in 0..3 {
            let batch = self.with_db(|db| {
                let s = db.memory_store();
                let scope = s.scope(bot).map_err(|e| e.to_string())?;
                s.prepare_history_batch(&scope).map_err(|e| e.to_string())
            })?;
            // The database mutex is released before any tokenization.
            let indexed = batch.tokenize();
            let result = self.with_db(|db| {
                let s = db.memory_store();
                let scope = s.scope(bot).map_err(|e| e.to_string())?;
                Ok(s.commit_history_batch(&scope, indexed))
            })?;
            match result {
                Ok(status) => return Ok(status),
                Err(MemoryError::Conflict) => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("历史资料正在变化，请稍后继续本地索引。".into())
    }
}
#[tauri::command]
pub async fn search_history(
    state: State<'_, AppState>,
    bot_id: String,
    query: HistoryQuery,
) -> std::result::Result<HistoryRecall, String> {
    let dense = if LEGACY_MEMORY_ENABLED && query.from.is_none() && query.to.is_none() {
        state.embedding.search(&state, &bot_id, None, None, &query.text).await
    } else {
        embedding::DenseHits::default()
    };
    state.with_db(|db| {
        let s = db.memory_store();
        let scope = s.scope(&bot_id).map_err(|e| e.to_string())?;
        let versions = s.versions(&scope).map_err(|e| e.to_string())?;
        let empty = embedding::DenseHits::default();
        super::query::history_lookup(&s, &scope, &query, dense.checked(&scope, versions, &empty))
            .map_err(|e| e.to_string())
    })
}
#[tauri::command]
pub fn history_index_status(
    state: State<AppState>,
    bot_id: String,
) -> std::result::Result<HistoryIndexStatus, String> {
    state.with_db(|db| {
        let s = db.memory_store();
        let scope = s.scope(&bot_id).map_err(|e| e.to_string())?;
        s.history_index_status(&scope).map_err(|e| e.to_string())
    })
}
#[tauri::command]
pub fn index_history_step(
    state: State<AppState>,
    bot_id: String,
    rebuild: bool,
) -> std::result::Result<HistoryIndexStatus, String> {
    if rebuild {
        state.with_db(|db| {
            let s = db.memory_store();
            let scope = s.scope(&bot_id).map_err(|e| e.to_string())?;
            s.start_history_rebuild(&scope).map_err(|e| e.to_string())
        })?;
    }
    state.index_history_step(&bot_id)
}
#[tauri::command]
pub fn history_neighbors(
    state: State<AppState>,
    bot_id: String,
    anchor: HistoryExcerpt,
) -> std::result::Result<Vec<HistoryExcerpt>, String> {
    state.with_db(|db| {
        let s = db.memory_store();
        let scope = s.scope(&bot_id).map_err(|e| e.to_string())?;
        s.history_neighbors(&scope, &anchor)
            .map_err(|e| e.to_string())
    })
}
#[tauri::command]
pub fn history_source(
    state: State<AppState>,
    bot_id: String,
    message_id: String,
) -> std::result::Result<HistoryExcerpt, String> {
    state.with_db(|db| {
        let s = db.memory_store();
        let scope = s.scope(&bot_id).map_err(|e| e.to_string())?;
        let length: i64 = s
            .conn
            .query_row(
                "SELECT min(80,length(content)) FROM history_eligible WHERE bot_id=? AND id=?",
                rusqlite::params![bot_id, message_id],
                |r| r.get(0),
            )
            .map_err(|_| "原文不存在或已受限。")?;
        s.history_excerpt(&scope, &message_id, 0, length)
            .map_err(|e| e.to_string())
    })
}
