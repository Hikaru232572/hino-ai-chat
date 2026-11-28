use super::*;
use crate::chat::AppState;
use tauri::State;

#[tauri::command]
pub fn interpret_memory_control(
    state: State<AppState>,
    bot_id: String,
    conversation_id: Option<String>,
    operation_id: String,
    text: String,
) -> std::result::Result<Option<ControlOperation>, String> {
    state.with_db(|db| {
        db.interpret_memory_control(&bot_id, conversation_id.as_deref(), &operation_id, &text)
    })
}
#[tauri::command]
pub fn list_memory_controls(
    state: State<AppState>,
    bot_id: String,
) -> std::result::Result<Vec<ControlOperation>, String> {
    state.with_db(|db| db.list_memory_controls(&bot_id))
}
#[tauri::command]
pub fn resolve_memory_control(
    state: State<AppState>,
    bot_id: String,
    operation_id: String,
    revision: i64,
    resolution: ControlResolution,
) -> std::result::Result<ControlOperation, String> {
    state.with_db(|db| db.resolve_memory_control(&bot_id, &operation_id, revision, resolution))
}
