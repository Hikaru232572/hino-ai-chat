use crate::{
    chat::{self, AppState},
    chat_store::BudgetDefaults,
    models::*,
};
use serde::Serialize;
use tauri::{ipc::Channel, State};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub fn budget_defaults(state: State<AppState>) -> Result<BudgetDefaults, String> {
    state.with_db(|db| db.budget_defaults())
}
#[tauri::command]
pub fn save_budget_defaults(
    state: State<AppState>,
    input: BudgetDefaults,
) -> Result<(), String> {
    state.with_db(|db| db.save_budget_defaults(&input))
}
fn bare_model_id(id: &str) -> &str {
    id.rsplit('/')
        .next()
        .unwrap_or(id)
        .split('[')
        .next()
        .unwrap_or(id)
}
fn context_window(value: &serde_json::Value, model_id: &str) -> Option<usize> {
    let items = value
        .get("data")
        .and_then(serde_json::Value::as_array)
        .or_else(|| value.as_array())?;
    let number = |v: &serde_json::Value| {
        v.as_u64()
            .map(|n| n as usize)
            .or_else(|| v.as_str().and_then(|s| s.parse::<usize>().ok()))
    };
    let item_window = |item: &serde_json::Value| {
        [
            "context_length",
            "context_window",
            "max_context_tokens",
            "max_input_tokens",
            "max_model_len",
            "input_token_limit",
            "context_size",
        ]
        .iter()
        .find_map(|key| item.get(*key).and_then(number))
        .or_else(|| {
            item.get("top_provider")
                .and_then(|p| p.get("context_length"))
                .and_then(number)
        })
    };
    // Provider listings omit variant suffixes such as `deepseek-flash[1m]`;
    // compare the bare model name so an explicit long-context alias still
    // resolves to the provider's reported window.
    let wanted = bare_model_id(model_id);
    let matches = |id: &str| id == model_id || bare_model_id(id) == wanted;
    items
        .iter()
        .find(|item| item.get("id").and_then(serde_json::Value::as_str).is_some_and(matches))
        .and_then(item_window)
}
#[tauri::command]
pub async fn refresh_model_metadata(
    state: State<'_, AppState>,
    model: String,
) -> Result<Option<usize>, String> {
    let (base_url, model_id, key) =
        state.with_db(|db| db.model_provider_info(&model))?;
    let base = crate::api::normalize_base(&base_url)?;
    let mut urls = vec![format!("{base}/models")];
    // Anthropic-compatible endpoints (/anthropic) expose the model listing on
    // the origin instead; DeepSeek returns 404 below /anthropic/models.
    if let Some(root) = base.strip_suffix("/anthropic") {
        let fallback = format!("{root}/models");
        if fallback != urls[0] {
            urls.push(fallback);
        }
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|_| "无法创建模型信息请求。")?;
    for url in urls {
        let mut request = client.get(url).header("Accept", "application/json");
        if let Some(key) = key.as_deref().filter(|k| !k.is_empty()) {
            request = request.bearer_auth(key);
        }
        let Ok(response) = request.send().await else {
            continue;
        };
        if !response.status().is_success() {
            continue;
        }
        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|_| "服务商模型信息格式无法解析。")?;
        if let Some(window) = context_window(&value, &model_id) {
            state.with_db(|db| db.set_model_window_meta(&model, window))?;
            return Ok(Some(window));
        }
    }
    Ok(None)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    legacy_memory_enabled: bool,
    agent_permission_mode: crate::tool_permission::AgentPermissionMode,
    bots: Vec<Bot>,
    last_bot_id: String,
    last_conversations: std::collections::HashMap<String, String>,
    providers: Vec<Provider>,
    conversations: Vec<Conversation>,
    theme: String,
    last_conversation_id: Option<String>,
}
#[tauri::command]
pub fn bootstrap(state: State<AppState>) -> Result<Snapshot, String> {
    state.with_db(|db| {
        Ok(Snapshot {
            legacy_memory_enabled: crate::memory::LEGACY_MEMORY_ENABLED,
            agent_permission_mode: crate::tool_permission::AgentPermissionMode::from_setting(db.setting("agent_permission_mode")?)?,
            bots: db.bots()?,
            last_bot_id: db.setting("last_bot")?.unwrap_or("hino".into()),
            last_conversations: db.last_conversations()?,
            providers: db.providers()?,
            conversations: db.conversations()?,
            theme: db.setting("theme")?.unwrap_or("system".into()),
            last_conversation_id: db.setting("last_conversation")?.filter(|s| !s.is_empty()),
        })
    })
}
#[tauri::command]
pub fn list_conversations(state: State<AppState>) -> Result<Vec<Conversation>, String> {
    state.with_db(|db| db.conversations())
}
#[tauri::command]
pub fn read_messages(
    state: State<AppState>,
    conversation_id: String,
    before: Option<String>,
) -> Result<Vec<Message>, String> {
    state.with_db(|db| db.messages(&conversation_id, before.as_deref()))
}
#[tauri::command]
pub fn new_conversation(
    state: State<AppState>,
    bot_id: String,
    model_entry_id: Option<String>,
) -> Result<Conversation, String> {
    state.new_conversation(&bot_id, model_entry_id.as_deref())
}
#[tauri::command]
pub async fn delete_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
    cleanup_memories: Option<bool>,
) -> Result<(), String> {
    state
        .remove_conversation_with_memories(conversation_id, cleanup_memories.unwrap_or(false))
        .await
}
#[tauri::command]
pub fn get_agent_workspace(
    state: State<AppState>,
    conversation_id: String,
) -> Result<Option<String>, String> {
    state.with_db(|db| {
        Ok(db
            .conversation_workspace(&conversation_id)?
            .map(|path| path.to_string_lossy().into_owned()))
    })
}
#[tauri::command]
pub fn set_agent_workspace(
    state: State<'_, AppState>,
    conversation_id: String,
    path: Option<String>,
) -> Result<Option<String>, String> {
    let busy = state
        .active
        .lock()
        .map_err(|_| "请求状态不可用。")?
        .as_ref()
        .is_some_and(|active| active.conversation_id == conversation_id);
    if busy {
        return Err("当前对话正在生成，停止或完成后再切换执行目录。".into());
    }
    state.with_db(|db| {
        db.set_conversation_workspace(&conversation_id, path.as_deref())
            .map(|path| path.map(|path| path.to_string_lossy().into_owned()))
    })
}
#[tauri::command]
pub fn save_provider(state: State<AppState>, input: ProviderInput) -> Result<Provider, String> {
    state.with_db(|db| db.save_provider(input))
}
#[tauri::command]
pub fn delete_provider(state: State<AppState>, provider_id: String) -> Result<(), String> {
    state.with_db(|db| db.delete_provider(&provider_id))
}
#[tauri::command]
pub fn list_agent_models(
    state: State<AppState>,
) -> Result<Vec<AgentModelEntry>, String> {
    state.with_db(|db| db.agent_models())
}
#[tauri::command]
pub fn save_agent_model(
    state: State<AppState>,
    input: AgentModelInput,
) -> Result<AgentModelEntry, String> {
    state.with_db(|db| db.save_agent_model(input))
}
#[tauri::command]
pub fn delete_agent_model(state: State<AppState>, model_id: String) -> Result<(), String> {
    state.with_db(|db| db.delete_agent_model(&model_id))
}
#[tauri::command]
pub fn activate_agent_model(state: State<AppState>, model_id: String) -> Result<(), String> {
    state.with_db(|db| db.activate_agent_model(&model_id))
}
#[tauri::command]
pub async fn test_agent_model(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<String, String> {
    let model = state.with_db(|db| db.agent_model_config(&model_id))?;
    if model.magpie.is_some() {
        return Err("请在 Magpie 设置中运行 Agent 能力测试。".into());
    }
    let result = crate::agent_models::probe(&model).await;
    if result.is_ok() {
        state.with_db(|db| db.mark_agent_model_verified(&model_id))?;
    }
    result
}
#[tauri::command]
pub fn get_magpie_status(state: State<'_, AppState>) -> Result<crate::magpie_state::MagpieStatus, String> {
    state.magpie_status()
}
#[tauri::command]
pub async fn refresh_magpie(state: State<'_, AppState>) -> Result<crate::magpie_state::MagpieStatus, String> {
    state.refresh_magpie().await
}
#[tauri::command]
pub async fn save_magpie_gateway(
    state: State<'_, AppState>,
    input: crate::magpie_state::MagpieGatewayInput,
) -> Result<crate::magpie_state::MagpieStatus, String> {
    state.with_db(|db| db.save_magpie_config(input))?;
    state.refresh_magpie().await
}
#[tauri::command]
pub async fn select_magpie_model(
    state: State<'_, AppState>,
    model_id: String,
    effort: Option<String>,
) -> Result<AgentModelEntry, String> {
    if state.magpie_status()?.state == crate::magpie::ConnectionState::Unchecked {
        state.refresh_magpie().await?;
    }
    state.select_magpie_model(&model_id, effort.as_deref())
}
#[tauri::command]
pub async fn test_magpie_model(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<String, String> {
    let model = state.with_db(|db| db.agent_model_config(&model_id))?;
    if model.magpie.is_none() {
        return Err("请选择 Magpie 模型。".into());
    }
    let tested = state.confirm_magpie_model(&model).await?;
    crate::claude_sdk::probe_magpie(&model).await?;
    state.with_db(|db| {
        if !model.matches(&db.agent_model_config(&model_id)?)
            || db.check_magpie_model(&model)? != tested
        {
            return Err("模型配置在测试期间已更改，请重新测试。".into());
        }
        db.mark_agent_model_verified(&model_id)
    })?;
    Ok("Agent 测试通过。模型完成了流式输出和一次 MCP 工具调用往返。".into())
}
#[tauri::command]
pub fn preview_claude_import(
    state: State<AppState>,
    source: Option<String>,
) -> Result<crate::claude_import::ImportPreview, String> {
    state.with_db(|db| crate::claude_import::preview(&db, source.as_deref()))
}
#[tauri::command]
pub fn import_claude_extensions(
    state: State<AppState>,
    source: Option<String>,
    selection: crate::claude_import::ImportSelection,
) -> Result<crate::claude_import::ImportReport, String> {
    state.with_db(|db| crate::claude_import::import(&db, source.as_deref(), selection))
}
#[tauri::command]
pub fn select_model(
    state: State<AppState>,
    conversation_id: String,
    model_entry_id: String,
) -> Result<(), String> {
    state.with_db(|db| db.select_model(&conversation_id, &model_entry_id))
}
#[tauri::command]
pub fn remember_conversation(
    state: State<AppState>,
    bot_id: String,
    conversation_id: Option<String>,
) -> Result<(), String> {
    state.with_db(|db| db.remember(&bot_id, conversation_id.as_deref()))
}
#[tauri::command]
pub fn save_bot(state: State<AppState>, input: BotInput) -> Result<Bot, String> {
    state.with_db(|db| db.save_bot(input))
}
#[tauri::command]
pub fn read_bot_avatar(state: State<AppState>, bot_id: String) -> Result<Option<Vec<u8>>, String> {
    state.with_db(|db| db.bot_avatar(&bot_id))
}
#[tauri::command]
pub fn bot_conversation_count(state: State<AppState>, bot_id: String) -> Result<i64, String> {
    state.with_db(|db| db.bot_conversation_count(&bot_id))
}
#[tauri::command]
pub async fn delete_bot(
    state: State<'_, AppState>,
    bot_id: String,
    expected_count: i64,
) -> Result<(), String> {
    state.remove_bot(bot_id, expected_count).await
}
#[tauri::command]
pub fn set_theme(state: State<AppState>, theme: String) -> Result<(), String> {
    if !["system", "light", "dark"].contains(&theme.as_str()) {
        return Err("主题无效。".into());
    }
    state.with_db(|db| db.set_setting("theme", &theme))
}
#[tauri::command]
pub fn set_agent_permission_mode(
    state: State<AppState>,
    mode: crate::tool_permission::AgentPermissionMode,
) -> Result<(), String> {
    let active = state.active.lock().map_err(|_| "请求状态不可用。")?;
    if active.is_some() {
        return Err("请等待当前回复结束后再切换权限。".into());
    }
    let value = serde_json::to_value(mode).map_err(|e| e.to_string())?;
    // This preference cannot invalidate chat material. Keep the idle check and
    // write together without re-entering with_db's active-request checks.
    let db = state.db.lock().map_err(|_| "本地数据库状态不可用。")?;
    db.as_ref().map_err(Clone::clone)?.set_setting("agent_permission_mode", value.as_str().unwrap())
}

#[tauri::command]
pub async fn send_message(
    state: State<'_, AppState>,
    conversation_id: String,
    model_entry_id: String,
    text: String,
    compatibility_binding: Option<String>,
    permission_mode: Option<crate::tool_permission::AgentPermissionMode>,
    attachment_ids: Option<Vec<String>>,
    attachment_draft_id: Option<String>,
    attachment_submission_id: Option<String>,
    retry_turn_id: Option<String>,
    on_response: Channel<ChatEvent>,
) -> Result<(), String> {
    chat::send_with_attachments(
        state.inner(),
        conversation_id,
        model_entry_id,
        text,
        compatibility_binding,
        permission_mode.unwrap_or_default(),
        crate::attachments::AttachmentSubmission {
            ids: attachment_ids.unwrap_or_default(),
            draft_id: attachment_draft_id,
            submission_id: attachment_submission_id,
            retry_user_id: retry_turn_id,
        },
        on_response,
    )
    .await
}
#[tauri::command]
pub fn stop_generation(state: State<AppState>, request_id: String) -> Result<(), String> {
    state.cancel(&request_id)
}

// Stage 1B recovery entry only: no memory CRUD, search, or automatic interpretation.
#[cfg(feature = "legacy-memory")]
#[tauri::command]
pub fn chat_privacy_status(
    state: State<AppState>,
    bot_id: String,
) -> Result<Vec<crate::memory::PendingPrivacyOperation>, String> {
    state.with_db(|db| {
        let store = db.memory_store();
        let scope = store.scope(&bot_id).map_err(|e| e.to_string())?;
        store.pending_operations(&scope).map_err(|e| e.to_string())
    })
}
#[cfg(feature = "legacy-memory")]
#[tauri::command]
pub fn cancel_chat_privacy(
    state: State<AppState>,
    bot_id: String,
    operation_id: String,
) -> Result<(), String> {
    state.with_db(|db| {
        let store = db.memory_store();
        let scope = store.scope(&bot_id).map_err(|e| e.to_string())?;
        store
            .cancel_privacy(&scope, &operation_id)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}
#[tauri::command]
pub fn chat_model_profile(
    state: State<AppState>,
    model: String,
) -> Result<crate::context::ModelProfile, String> {
    state.with_db(|db| db.chat_profile(&model).map_err(|e| e.to_string()))
}
#[tauri::command]
pub fn save_chat_model_profile(
    state: State<AppState>,
    model: String,
    profile: crate::context::ModelProfile,
) -> Result<(), String> {
    state.with_db(|db| db.save_chat_profile(&model, profile))
}
/// Effective, host-gated operation capabilities for a saved model selection.
/// Resolution is pure: it reads persisted catalog cache + connection revision
/// and never performs network calls or returns credentials.
#[tauri::command]
pub fn get_model_capabilities(
    state: State<AppState>,
    model_id: String,
) -> Result<crate::model_capabilities::CapabilitySnapshot, String> {
    state.resolve_capabilities(&model_id)
}

/// List the host-owned media jobs for a conversation, newest first. Only the
/// conversation owner may see its jobs.
#[tauri::command]
pub fn list_media_jobs(
    state: State<AppState>,
    conversation_id: String,
) -> Result<Vec<crate::media_jobs::MediaJob>, String> {
    state.with_db(|db| {
        db.conversation_bot(&conversation_id)?;
        db.media_jobs_for_conversation(&conversation_id)
    })
}

/// Read a committed media output file for a conversation job. The file must
/// belong to this conversation's job and must be committed (or ready for
/// video), otherwise the caller gets a permission error.
#[tauri::command]
pub async fn open_media_output(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    job_id: String,
) -> Result<(), String> {
    state.with_db(|db| {
        db.conversation_bot(&conversation_id)?;
        let job = db.media_job(&job_id)?;
        if job.conversation_id != conversation_id || !job.status.terminal() || job.output_path.is_none() {
            return Err("该媒体产物不属于此会话或尚未完成。".into());
        }
        let _ = job;
        Ok::<_, String>(())
    })?;
    let path = state.with_db(|db| {
        let dir = db.media_output_dir()?;
        let job = db.media_job(&job_id)?;
        Ok::<_, String>(dir.join(job.output_path.unwrap_or_default()))
    })?;
    if !path.is_file() {
        return Err("媒体产物文件不存在或已被清理。".into());
    }
    app.opener()
        .open_path(path.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|_| "无法打开媒体产物。".into())
}

#[cfg(test)]
mod tests {
    use super::context_window;
    use serde_json::json;

    #[test]
    fn provider_metadata_accepts_common_window_fields() {
        assert_eq!(
            context_window(
                &json!({"data":[{"id":"deepseek-chat","context_length":131072}]}),
                "deepseek-chat"
            ),
            Some(131_072)
        );
        assert_eq!(
            context_window(
                &json!({"data":[{"id":"deepseek/deepseek-v3","top_provider":{"context_length":131072}}]}),
                "deepseek-v3"
            ),
            Some(131_072)
        );
        assert_eq!(
            context_window(
                &json!({"data":[{"id":"qwen3","max_model_len":"131072"}]}),
                "qwen3"
            ),
            Some(131_072)
        );
        assert_eq!(context_window(&json!({"data":[]}), "unknown"), None);
        assert_eq!(
            context_window(
                &json!({"data":[{"id":"deepseek-flash","context_window":1048576}]}),
                "deepseek-flash[1m]"
            ),
            Some(1_048_576)
        );
    }
}
