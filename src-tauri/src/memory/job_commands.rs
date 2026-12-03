use super::*;
use crate::chat::AppState;
use super::remote::RemoteChatAuthorization;

#[tauri::command]
pub fn memory_remote_authorization(
    state: tauri::State<'_, AppState>, bot_id: String, model_entry_id: String, organizer: bool,
) -> std::result::Result<RemoteChatAuthorization, String> {
    if !LEGACY_MEMORY_ENABLED && (organizer || model_entry_id != crate::claude::MODEL) {
        return Err("当前构建仅提供 Agent 历史附件授权。".into());
    }
    state.with_db(|db| {
        if organizer {
            db.memory_organizer_authorization(&bot_id, &model_entry_id)
        } else {
            db.memory_chat_authorization(&bot_id, &model_entry_id)
        }
    })
}

#[tauri::command]
pub fn set_memory_chat_authorization(
    state: tauri::State<'_, AppState>, bot_id: String, model_entry_id: String, confirmation: Option<String>,
) -> std::result::Result<(), String> {
    if !LEGACY_MEMORY_ENABLED && model_entry_id != crate::claude::MODEL {
        return Err("当前构建仅提供 Agent 历史附件授权。".into());
    }
    state.with_db(|db| db.set_memory_chat_authorization(&bot_id, &model_entry_id, confirmation.as_deref()).map(|_| ()))
}

#[tauri::command]
pub fn revoke_memory_organizer_authorization(
    state: tauri::State<'_, AppState>, bot_id: String, lane: String,
) -> std::result::Result<(), String> {
    state.with_db(|db| db.revoke_memory_organizer_authorization(&bot_id, &lane))
}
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
    confirmation: Option<String>,
) -> std::result::Result<MemorySettingsStatus, String> {
    state.with_db(|db| {
        if enabled {
            let model = model_entry_id.as_deref().ok_or("请独立选择整理模型。")?;
            if confirmation.as_deref() != Some(db.memory_organizer_authorization(&bot_id, model)?.confirmation.as_str()) {
                return Err("请确认整理模型接收方。若接收方已变化，请重新确认。".into());
            }
        }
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
    confirmation: String,
) -> std::result::Result<String, String> {
    state.with_db(|db| {
        let status = db.memory_settings(&bot_id)?;
        let model = status.model_entry_id.as_deref().ok_or("请先保存整理模型。")?;
        if confirmation != db.memory_organizer_authorization(&bot_id, model)?.confirmation {
            return Err("整理模型接收方已变化，请重新确认旧聊天范围。".into());
        }
        db.authorize_memory_backfill(&bot_id, &conversation_id, from_seq, to_seq)
    })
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
