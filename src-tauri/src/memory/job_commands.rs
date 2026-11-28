use super::*;
use crate::chat::AppState;
#[tauri::command]
pub fn memory_history_ranges(
    state: tauri::State<'_, AppState>,
    bot_id: String,
    before: Option<i64>,
) -> std::result::Result<Vec<MemoryConversationRange>, String> {
    state.with_db(|db| db.memory_history_ranges(&bot_id, before))
}
#[tauri::command]
pub fn memory_settings(
    state: tauri::State<'_, AppState>,
    bot_id: String,
) -> std::result::Result<MemorySettingsStatus, String> {
    state.with_db(|db| db.memory_settings(&bot_id))
}
#[tauri::command]
pub fn configure_memory(
    state: tauri::State<'_, AppState>,
    bot_id: String,
    model_entry_id: Option<String>,
    enabled: bool,
) -> std::result::Result<MemorySettingsStatus, String> {
    state.with_db(|db| {
        db.configure_memory(&bot_id, model_entry_id.as_deref(), enabled)?;
        db.memory_settings(&bot_id)
    })
}
#[tauri::command]
pub fn authorize_memory_backfill(
    state: tauri::State<'_, AppState>,
    bot_id: String,
    conversation_id: String,
    from_seq: i64,
    to_seq: i64,
) -> std::result::Result<String, String> {
    state.with_db(|db| db.authorize_memory_backfill(&bot_id, &conversation_id, from_seq, to_seq))
}
#[tauri::command]
pub fn retry_memory_job(
    state: tauri::State<'_, AppState>,
    bot_id: String,
    job_id: String,
) -> std::result::Result<(), String> {
    state.with_db(|db| db.retry_memory_job(&bot_id, &job_id))
}
#[tauri::command]
pub fn memory_input_activity(state: tauri::State<'_, AppState>) {
    state.note_memory_input();
}
