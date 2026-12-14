use crate::{
    chat::{self, AppState},
    chat_store::BudgetDefaults,
    models::*,
};
use serde::Serialize;
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub fn list_workspace_undo_records(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<Vec<crate::workspace_undo::WorkspaceUndoRecord>, String> {
    state.with_db(|db| db.list_workspace_undo_records(&conversation_id))
}

#[tauri::command]
pub async fn revert_workspace_run(
    app: AppHandle,
    conversation_id: String,
    run_id: String,
) -> Result<crate::workspace_undo::RevertOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<AppState>().with_model_selection(Some(&conversation_id), |db| {
            db.revert_workspace_run(&conversation_id, &run_id)
        })
    }).await.map_err(|e| format!("工作区恢复任务失败：{e}"))?
}

#[tauri::command]
pub async fn read_workspace_undo_diff(
    app: AppHandle, conversation_id: String, run_id: String, rel_path: String,
) -> Result<crate::workspace_undo::WorkspaceFileDiff, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let db = state.db.lock().map_err(|_| "本地数据库状态不可用。")?;
        db.as_ref().map_err(Clone::clone)?.read_workspace_undo_diff(&conversation_id, &run_id, &rel_path)
    }).await.map_err(|e| format!("读取工作区 Diff 失败：{e}"))?
}

#[tauri::command]
pub async fn revert_workspace_file(
    app: AppHandle, conversation_id: String, run_id: String, rel_path: String,
) -> Result<crate::workspace_undo::RevertOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<AppState>().with_model_selection(Some(&conversation_id), |db| {
            db.revert_workspace_file(&conversation_id, &run_id, &rel_path)
        })
    }).await.map_err(|e| format!("工作区恢复任务失败：{e}"))?
}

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
    agent_permission_mode: crate::tool_permission::AgentPermissionMode,
    bots: Vec<Bot>,
    last_bot_id: String,
    last_conversations: std::collections::HashMap<String, String>,
    providers: Vec<Provider>,
    conversations: Vec<Conversation>,
    project_folders: Vec<String>,
    theme: String,
    last_conversation_id: Option<String>,
}
#[tauri::command]
pub fn bootstrap(state: State<AppState>) -> Result<Snapshot, String> {
    state.with_db(|db| {
        Ok(Snapshot {
            agent_permission_mode: crate::tool_permission::AgentPermissionMode::from_setting(db.setting("agent_permission_mode")?)?,
            bots: db.bots()?,
            last_bot_id: db.setting("last_bot")?.unwrap_or("hino".into()),
            last_conversations: db.last_conversations()?,
            providers: db.providers()?,
            conversations: db.conversations()?,
            project_folders: db.project_folders()?,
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
    agent_model_id: Option<String>,
    session_kind: Option<String>,
) -> Result<Conversation, String> {
    state.new_conversation_with_agent(&bot_id, model_entry_id.as_deref(), agent_model_id.as_deref(), session_kind.as_deref())
}
#[tauri::command]
pub fn set_conversation_agent_model(state: State<AppState>, conversation_id: String, agent_model_id: String) -> Result<(), String> {
    state.set_conversation_agent_model(&conversation_id, &agent_model_id)
}
#[tauri::command]
pub async fn delete_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<(), String> {
    state.remove_conversation(conversation_id).await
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
pub async fn choose_workspace_directory(app: AppHandle) -> Result<Option<String>, String> {
    choose_local_directory(app, "选择执行目录").await
}

async fn choose_local_directory(app: AppHandle, title: &str) -> Result<Option<String>, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_folder(move |folder| {
        if send.send(folder).is_err() {
            eprintln!("Folder picker result arrived after the request closed.");
        }
    });
    let folder = receive.await.map_err(|_| "文件夹选择窗口已关闭。")?;
    folder
        .map(|folder| {
            folder
                .into_path()
                .map(|path| path.to_string_lossy().into_owned())
                .map_err(|_| "请选择本地文件夹。".into())
        })
        .transpose()
}
#[tauri::command]
pub fn set_agent_workspace(
    state: State<'_, AppState>,
    conversation_id: String,
    path: Option<String>,
) -> Result<Option<String>, String> {
    if state.is_conversation_active(&conversation_id) {
        return Err("当前对话正在生成，停止或完成后再切换执行目录。".into());
    }
    state.with_db(|db| {
        db.set_conversation_workspace(&conversation_id, path.as_deref())
            .map(|path| path.map(|path| path.to_string_lossy().into_owned()))
    })
}
#[tauri::command]
pub fn set_bot_workspace(
    state: State<'_, AppState>,
    bot_id: String,
    path: Option<String>,
) -> Result<Option<String>, String> {
    if bot_id != "hino" && state.active_runs().iter().any(|run| run.bot_id == bot_id) {
        return Err("该子专员当前有运行中的对话，停止或完成后再修改固定目录。".into());
    }
    state.with_db(|db| {
        db.set_bot_workspace(&bot_id, path.as_deref())
            .map(|path| path.map(|path| path.to_string_lossy().into_owned()))
    })
}
#[tauri::command]
pub fn add_project_folder(
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<String>, String> {
    state.with_db(|db| db.add_project_folder(&path))
}
#[tauri::command]
pub fn remove_project_folder(
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<String>, String> {
    state.with_db(|db| db.remove_project_folder(&path))
}
#[tauri::command]
pub fn get_conversation_usage(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<Option<ConversationUsage>, String> {
    state.with_db(|db| db.conversation_usage(&conversation_id))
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
pub fn get_hino_core_model(state: State<'_, AppState>) -> Result<Option<String>, String> {
    state.with_db(crate::db::Db::get_hino_core_model)
}

#[tauri::command]
pub fn set_hino_core_model(
    state: State<'_, AppState>, model_id: Option<String>,
) -> Result<Option<String>, String> {
    state.with_model_selection(None, |db| db.set_hino_core_model(model_id.as_deref()))
}

#[tauri::command]
pub fn list_delegated_tasks(
    state: State<'_, AppState>, parent_conversation_id: String,
) -> Result<Vec<crate::hino_core::delegation::DelegatedTaskEntry>, String> {
    state.with_db(|db| db.list_delegated_tasks(&parent_conversation_id))
}

#[tauri::command]
pub fn list_memory_candidates(
    state: State<'_, AppState>, bot_id: Option<String>, status: Option<String>,
) -> Result<Vec<crate::hino_core::delegation::MemoryCandidateEntry>, String> {
    let bot = match bot_id.as_deref() { Some(bot) => bot, None => "hino" };
    state.with_db(|db| db.list_memory_candidates(bot, status.as_deref()))
}

#[tauri::command]
pub async fn approve_memory_candidate(
    app: tauri::AppHandle, state: State<'_, AppState>,
    host: State<'_, crate::baishou_host::commands::ManagedHost>, candidate_id: String,
) -> Result<crate::hino_core::delegation::MemoryCandidateEntry, String> {
    use tauri::Emitter;
    let host = host.inner().as_ref().map_err(|error| format!("{}: {}", error.code, error.message))?;
    let entry = crate::hino_core::delegation::approve(&state, host, &candidate_id).await?;
    app.emit("memory_candidates_updated", &entry.bot_id).map_err(|error| error.to_string())?;
    Ok(entry)
}

#[tauri::command]
pub async fn dismiss_memory_candidate(
    app: tauri::AppHandle, state: State<'_, AppState>, candidate_id: String,
) -> Result<crate::hino_core::delegation::MemoryCandidateEntry, String> {
    use tauri::Emitter;
    let entry = crate::hino_core::delegation::dismiss(&state, &candidate_id).await?;
    app.emit("memory_candidates_updated", &entry.bot_id).map_err(|error| error.to_string())?;
    Ok(entry)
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
    let report = verify_agent_model_matrix(state, model_id, None).await?;
    if report.overall_status == "verified" {
        Ok("基础对话、工具调用和结果回传均已验证。".into())
    } else {
        Err(report.checks.iter().take(3).filter(|c|c.status!="verified")
            .map(|c|format!("{} · {} {}", c.key,c.status,c.message)).collect::<Vec<_>>().join("\n"))
    }
}

#[tauri::command]
pub async fn verify_agent_model_matrix(
    state: State<'_, AppState>,
    model_id: String,
    probe_vision: Option<bool>,
) -> Result<AgentModelVerificationReport, String> {
    let model = state.with_db(|db| db.agent_model_config(&model_id))?;
    if model.magpie.is_some() {
        return Err("请在 Magpie 设置中运行 Agent 能力测试。".into());
    }
    if crate::native::is_native_url(&model.base_url) {
        return Err("此连接仅用于原生操作。".into());
    }
    let report = crate::agent_models::verify(&model, probe_vision.unwrap_or(false)).await;
    state.with_db(|db| db.store_verification(&model, &report))?;
    Ok(report)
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
pub async fn scan_local_magpie(
    state: State<'_, AppState>,
) -> Result<Vec<crate::magpie_state::DiscoveredMagpie>, String> {
    state.scan_local_magpie().await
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
    conversation_id: Option<String>,
    draft: Option<bool>,
) -> Result<AgentModelEntry, String> {
    if state.magpie_status()?.state == crate::magpie::ConnectionState::Unchecked {
        state.refresh_magpie().await?;
    }
    state.select_magpie_for(&model_id, effort.as_deref(), conversation_id.as_deref(), draft.unwrap_or(false))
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
pub async fn save_bot(
    state: State<'_, AppState>, host: State<'_, crate::baishou_host::commands::ManagedHost>,
    input: BotInput,
) -> Result<Bot, String> {
    // Wait for a previously authorized write to finish before changing its eligibility.
    if let (Some(bot), Some(_), Ok(host)) = (input.id.as_deref(), input.memory_mode.as_ref(), host.inner()) {
        let _admin = state.baishou_admin.lock().await;
        let _vault = host.lock_bot(bot).await;
        return state.with_db(|db| db.save_bot(input));
    }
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
    let runs = state.runs.lock().map_err(|_| "请求状态不可用。")?;
    if !runs.is_empty() {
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
    legacy_attachment_agent: Option<bool>,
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
        legacy_attachment_agent == Some(true),
        on_response,
    )
    .await
}
#[tauri::command]
pub fn stop_generation(state: State<AppState>, request_id: String) -> Result<(), String> {
    state.cancel(&request_id)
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
    state.resolve_capabilities(&model_id).map(|snapshot| state.desktop_capabilities(snapshot))
}

#[tauri::command]
pub fn get_magpie_model_capabilities(
    state: State<'_, AppState>,
    model_id: String,
    connection_revision: i64,
) -> Result<crate::model_capabilities::CapabilitySnapshot, String> {
    let snapshot = state.resolve_magpie_entry(&model_id, None)?;
    if snapshot.connection_revision != connection_revision {
        return Err("Magpie 连接已变化，请刷新目录。".into());
    }
    Ok(state.desktop_capabilities(snapshot))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaRouteOption {
    model_ref: String,
    model_name: String,
    operation_id: String,
}

#[tauri::command]
pub fn media_route_options(state: State<'_, AppState>) -> Result<Vec<MediaRouteOption>, String> {
    media_routes(&state)
}

fn media_routes(state: &AppState) -> Result<Vec<MediaRouteOption>, String> {
    use crate::model_capabilities::{resolve_magpie, MEDIA_OPERATIONS};
    let status = state.magpie_status()?;
    let mut routes = Vec::new();
    for model in &status.models {
        let Some(kind) = &model.kind else { continue };
        let snapshot = resolve_magpie(model, status.connection_revision, None);
        for operation in snapshot.operations {
            if operation.available && MEDIA_OPERATIONS.contains(&operation.operation_id.as_str())
                && state.operation_enabled(&operation.operation_id)
            {
                routes.push(MediaRouteOption {
                    model_ref: format!("magpie::{kind}::{}", model.id),
                    model_name: model.name.clone(),
                    operation_id: operation.operation_id,
                });
            }
        }
    }
    Ok(routes)
}

pub(crate) async fn confirm_operation(app: &AppHandle, title: &str, summary: String) -> Result<(), String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().message(summary).title(title).buttons(MessageDialogButtons::OkCancel);
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.parent(&window);
    }
    dialog.show(move |allowed| { let _ = send.send(allowed); });
    if receive.await.unwrap_or(false) {
        Ok(())
    } else {
        Err("已取消本次操作。".into())
    }
}

#[tauri::command]
pub fn plan_media_operation(
    state: State<'_, AppState>,
    conversation_id: String,
    model_ref: String,
    operation_id: String,
    prompt: String,
    asset_ids: Vec<String>,
) -> Result<crate::model_operations::OperationPlan, String> {
    if !state.operation_enabled(&operation_id) {
        return Err("当前环境未启用此媒体操作。".into());
    }
    state.plan_operation(&model_ref, &conversation_id, &operation_id, &prompt, asset_ids)
}

#[tauri::command]
pub async fn submit_media_operation(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    plan_id: String,
) -> Result<crate::media_jobs::MediaJob, String> {
    let plan = state.media_plan(&plan_id, &conversation_id)?;
    if !state.operation_enabled(&plan.operation_id) {
        return Err("当前环境未启用此媒体操作。".into());
    }
    let assets = plan.approved_assets.iter().map(|asset| asset.name.as_str()).collect::<Vec<_>>();
    confirm_operation(&app, "确认本次媒体请求", format!(
        "操作：{}\n模型：{}\n接收方：{}\n附件：{}\n\n{}\n\n供应商可能对本次请求计费。",
        plan.operation_id, plan.model_id, plan.recipient,
        if assets.is_empty() { "无".into() } else { assets.join("、") }, plan.prompt,
    )).await?;
    let approval = state.confirm_media_plan(&plan_id, &conversation_id)?;
    state.submit_media_job(crate::media_jobs::MediaJobRequest { plan_id, approval }).await
}

#[tauri::command]
pub fn stop_media_operation(
    state: State<'_, AppState>,
    conversation_id: String,
    job_id: String,
) -> Result<crate::media_jobs::MediaJob, String> {
    if state.get_media_job(&job_id)?.conversation_id != conversation_id {
        return Err("该媒体任务不属于此会话。".into());
    }
    state.stop_media_job(&job_id)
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
    let path = state.media_output_path(&conversation_id, &job_id)?;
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


#[tauri::command]
pub fn list_mcp_servers(state: State<'_, AppState>) -> Result<Vec<crate::mcp_registry::McpServerEntry>, String> {
    state.with_db(|db| {
        let root = crate::claude_sdk::config_root(db)?;
        if let Err(error) = crate::claude_import::migrate_imported_mcp(db, &root) {
            eprintln!("MCP migration: {error}");
        }
        db.list_mcp_servers()
    })
}

#[tauri::command]
pub fn save_mcp_server(state: State<'_, AppState>, input: crate::mcp_registry::McpServerInput) -> Result<crate::mcp_registry::McpServerEntry, String> {
    state.with_db(|db| db.save_mcp_server(input))
}

#[tauri::command]
pub fn delete_mcp_server(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.with_db(|db| db.delete_mcp_server(&id))
}

#[tauri::command]
pub fn set_mcp_tool_policy(state: State<'_, AppState>, id: String, tool: String, policy: Option<crate::mcp_registry::ToolPolicy>) -> Result<crate::mcp_registry::McpServerEntry, String> {
    state.with_db(|db| db.set_mcp_tool_policy(&id, tool, policy))
}

#[tauri::command]
pub async fn test_mcp_server(state: State<'_, AppState>, id: String) -> Result<crate::mcp_registry::McpTestReport, String> {
    let server = state.with_db(|db| db.mcp_probe_config(&id))?;
    let report = server.probe().await;
    state.with_db(|db| db.store_mcp_probe(&server, &report))?;
    Ok(report)
}

use crate::skills_manager::{SkillEntry, SkillPreview, SkillsManager};
use std::path::Path;

fn skills<T>(state: State<'_, AppState>, action: impl FnOnce(SkillsManager<'_>) -> Result<T, String>) -> Result<T, String> {
    state.with_db(|db| action(SkillsManager::new(&crate::claude_sdk::config_root(db)?)))
}

#[tauri::command]
pub fn list_skills(state: State<'_, AppState>) -> Result<Vec<SkillEntry>, String> {
    skills(state, |manager| manager.list_skills())
}

#[tauri::command]
pub fn preview_skill_source(state: State<'_, AppState>, source_path: String) -> Result<SkillPreview, String> {
    skills(state, |manager| manager.preview_skill_source(Path::new(&source_path)))
}

#[tauri::command]
pub fn read_installed_skill(state: State<'_, AppState>, skill_id: String) -> Result<SkillPreview, String> {
    skills(state, |manager| manager.read_installed_skill(&skill_id))
}

#[tauri::command]
pub fn install_skill(state: State<'_, AppState>, source_path: String, enable: bool, overwrite: bool, review_token: String) -> Result<SkillEntry, String> {
    skills(state, |manager| manager.install_skill(Path::new(&source_path), enable, overwrite, &review_token))
}

#[tauri::command]
pub fn set_skill_enabled(state: State<'_, AppState>, skill_id: String, enabled: bool, review_token: Option<String>) -> Result<SkillEntry, String> {
    skills(state, |manager| manager.set_skill_enabled(&skill_id, enabled, review_token.as_deref()))
}

#[tauri::command]
pub fn delete_skill(state: State<'_, AppState>, skill_id: String) -> Result<(), String> {
    skills(state, |manager| manager.delete_skill(&skill_id))
}

#[tauri::command]
pub async fn choose_skill_directory(app: AppHandle) -> Result<Option<String>, String> {
    choose_local_directory(app, "Skills").await
}

#[tauri::command]
pub fn get_sdk_update_status(
    state: State<'_, AppState>,
) -> Result<crate::sdk_updater::SdkUpdateStatus, String> {
    state.with_db(crate::sdk_updater::sdk_update_status)
}

#[tauri::command]
pub async fn check_sdk_update(
    state: State<'_, AppState>,
) -> Result<crate::sdk_updater::SdkUpdateStatus, String> {
    crate::sdk_updater::check_sdk_update(&state).await
}

#[tauri::command]
pub async fn install_sdk_update(
    state: State<'_, AppState>,
    on_progress: Channel<crate::sdk_updater::SdkUpdateProgress>,
) -> Result<crate::sdk_updater::SdkUpdateStatus, String> {
    crate::sdk_updater::install_sdk_update(&state, move |progress| {
        let _ = on_progress.send(progress);
    })
    .await
}

#[tauri::command]
pub fn rollback_sdk_to_bundled(
    state: State<'_, AppState>,
) -> Result<crate::sdk_updater::SdkUpdateStatus, String> {
    crate::sdk_updater::rollback_sdk_to_bundled(&state)
}

#[tauri::command]
pub fn get_app_update_config(
    state: State<'_, AppState>,
) -> Result<crate::app_updater::AppUpdateConfig, String> {
    state.with_db(crate::app_updater::load_app_update_config)
}

#[tauri::command]
pub fn save_app_update_config(
    state: State<'_, AppState>,
    input: crate::app_updater::AppUpdateConfig,
) -> Result<crate::app_updater::AppUpdateConfig, String> {
    state.with_db(|db| crate::app_updater::save_app_update_config(db, input))
}

#[tauri::command]
pub async fn check_app_update(
    state: State<'_, AppState>,
) -> Result<crate::app_updater::AppUpdateCheckResult, String> {
    crate::app_updater::check_app_update(&state).await
}

#[tauri::command]
pub async fn download_and_install_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
    asset_url: String,
    asset_name: String,
    expected_sha256: Option<String>,
    version: String,
    on_progress: Channel<crate::app_updater::AppUpdateDownloadProgress>,
) -> Result<String, String> {
    crate::app_updater::download_and_install_app_update(
        &app,
        &state,
        asset_url,
        asset_name,
        expected_sha256,
        version,
        move |progress| {
            let _ = on_progress.send(progress);
        },
    )
    .await
}

#[tauri::command]
pub fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let parsed = url::Url::parse(url.trim()).map_err(|_| "无效的链接地址。".to_string())?;
    if parsed.scheme() != "https" {
        return Err("仅允许打开 HTTPS 链接。".into());
    }
    app.opener()
        .open_url(parsed.as_str(), None::<&str>)
        .map_err(|e| format!("无法在浏览器打开链接：{e}"))
}
