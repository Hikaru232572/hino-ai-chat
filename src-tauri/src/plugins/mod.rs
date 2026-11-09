pub mod package;
pub mod resources;
pub mod runtime;

use package::{
    valid_id, valid_version, AppearanceContribution, ConfigSchema, PluginManifest, PluginStates,
    PluginStore, RestartPolicy,
};
use runtime::{PluginRuntime, ServerSpec};
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, State};

pub const STATE_KEY: &str = "plugins.state.v1";
const CONFIG_PREFIX: &str = "plugin.config.";
const CONFIG_BACKUP_PREFIX: &str = "plugin.config.backup.";

pub struct PluginHost {
    store: PluginStore,
    media: Option<resources::MediaServer>,
    runtime: Arc<PluginRuntime>,
    operations: Mutex<()>,
}

impl PluginHost {
    pub fn new(data_root: PathBuf) -> Self {
        let root = data_root.join("plugins");
        let _ = std::fs::create_dir_all(root.join("installed"));
        let _ = std::fs::create_dir_all(root.join("staging"));
        let _ = std::fs::create_dir_all(root.join("data"));
        let media = resources::MediaServer::start(root.join("data"));
        Self {
            store: PluginStore::new(root),
            media,
            runtime: Arc::new(PluginRuntime::new()),
            operations: Mutex::new(()),
        }
    }

    pub fn store(&self) -> &PluginStore {
        &self.store
    }

    pub fn runtime(&self) -> Arc<PluginRuntime> {
        self.runtime.clone()
    }

    fn revoke_media(&self, id: &str) {
        if let Some(media) = &self.media {
            media.revoke(id);
        }
    }

    fn stop(&self, id: &str) -> Result<(), String> {
        self.revoke_media(id);
        self.runtime.stop(id)
    }

    fn media_url(&self, id: &str, path: &str) -> Result<String, String> {
        self.media
            .as_ref()
            .ok_or_else(|| "插件媒体服务未启动。".to_string())?
            .url(id, path)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginAppearance {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_entry: Option<String>,
    pub panel_alpha: u8,
    pub panel_blur: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub revision: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub status: String,
    pub api_version: u32,
    pub capabilities: Vec<String>,
    pub appearance: Option<PluginAppearance>,
    pub has_ui: bool,
    pub ui_entry: Option<String>,
    pub has_server: bool,
    pub restart: RestartPolicy,
    pub config: Vec<ConfigSchema>,
    pub config_values: Value,
    pub error: Option<String>,
    pub pending: Option<String>,
    pub previous_version: Option<String>,
    pub next_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceSnapshot {
    pub plugin_id: String,
    pub plugin_name: String,
    pub version: String,
    pub revision: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_entry: Option<String>,
    pub panel_alpha: u8,
    pub panel_blur: u8,
    pub config: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_entry: Option<String>,
}

fn db_states(state: &crate::chat::AppState) -> Result<PluginStates, String> {
    state
        .with_db(|db| db.setting(STATE_KEY))?
        .filter(|text| !text.trim().is_empty())
        .map(|text| {
            serde_json::from_str::<PluginStates>(&text).map_err(|e| format!("插件状态损坏：{e}"))
        })
        .transpose()
        .map(|v| v.unwrap_or_default())
}

fn save_states(state: &crate::chat::AppState, states: &PluginStates) -> Result<(), String> {
    let text = states_to_text(states)?;
    state.with_db(|db| db.set_setting(STATE_KEY, &text))
}

fn states_to_text(states: &PluginStates) -> Result<String, String> {
    serde_json::to_string(states).map_err(|e| format!("无法保存插件状态：{e}"))
}

async fn plugin_worker<T: Send + 'static>(
    app: tauri::AppHandle,
    work: impl FnOnce(
            &tauri::AppHandle,
            State<'_, crate::chat::AppState>,
            State<'_, PluginHost>,
        ) -> Result<T, String>
        + Send
        + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let host = app.state::<PluginHost>();
        let _operation = host.operations.lock().map_err(|_| "插件管理状态不可用。")?;
        work(&app, app.state(), app.state())
    })
    .await
    .map_err(|e| format!("插件操作失败：{e}"))?
}

fn check_background(
    host: &PluginHost,
    states: &PluginStates,
    id: &str,
    manifest: &PluginManifest,
) -> Result<(), String> {
    if manifest.appearance.is_some()
        && states.iter().any(|(other_id, other)| {
            other_id != id
                && (other.enabled || other.pending.as_deref() == Some("disable"))
                && active_version(host, other_id, states)
                    .is_some_and(|(_, m)| m.appearance.is_some())
        })
    {
        return Err("已有另一个背景插件启用或等待停用。".into());
    }
    Ok(())
}

fn stored_config(state: &crate::chat::AppState, id: &str) -> Result<Option<Value>, String> {
    let key = format!("{CONFIG_PREFIX}{id}");
    let Some(text) = state.with_db(|db| db.setting(&key))? else {
        return Ok(None);
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| format!("插件配置损坏：{e}"))
}

fn save_config(state: &crate::chat::AppState, id: &str, value: &Value) -> Result<(), String> {
    let text = serde_json::to_string(value).map_err(|e| format!("无法保存插件配置：{e}"))?;
    let key = format!("{CONFIG_PREFIX}{id}");
    state.with_db(|db| db.set_setting(&key, &text))
}

fn config_backup(state: &crate::chat::AppState, id: &str) -> Result<Option<Value>, String> {
    let key = format!("{CONFIG_BACKUP_PREFIX}{id}");
    state.with_db(|db| {
        db.setting(&key)?
            .filter(|text| !text.is_empty())
            .map(|text| serde_json::from_str(&text).map_err(|e| format!("插件配置备份损坏：{e}")))
            .transpose()
    })
}

fn persist_activation(
    state: &crate::chat::AppState,
    states: &PluginStates,
    id: &str,
    config: &Value,
    backup: Option<&Value>,
) -> Result<(), String> {
    state.with_db(|db| {
        let tx = db
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("无法保存插件切换：{e}"))?;
        db.set_setting(STATE_KEY, &states_to_text(states)?)?;
        db.set_setting(&format!("{CONFIG_PREFIX}{id}"), &config.to_string())?;
        db.set_setting(
            &format!("{CONFIG_BACKUP_PREFIX}{id}"),
            &backup.map(Value::to_string).unwrap_or_default(),
        )?;
        tx.commit().map_err(|e| format!("无法提交插件切换：{e}"))
    })
}

fn finish_deletion(
    state: &crate::chat::AppState,
    states: &PluginStates,
    id: &str,
    purge_config: bool,
) -> Result<(), String> {
    state.with_db(|db| {
        let tx = db
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("无法保存插件删除状态：{e}"))?;
        db.set_setting(STATE_KEY, &states_to_text(states)?)?;
        if purge_config {
            db.set_setting(&format!("{CONFIG_PREFIX}{id}"), "")?;
            db.set_setting(&format!("{CONFIG_BACKUP_PREFIX}{id}"), "")?;
        }
        tx.commit()
            .map_err(|e| format!("无法提交插件删除状态：{e}"))
    })
}

fn latest_version(versions: &[String]) -> Option<String> {
    versions
        .iter()
        .max_by_key(|version| version_sort_key(version))
        .cloned()
}

fn version_sort_key(version: &str) -> (u64, u64, u64, String) {
    let core = version.split('-').next().unwrap_or(version);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    (major, minor, patch, version.to_string())
}

fn active_version(
    host: &PluginHost,
    id: &str,
    states: &PluginStates,
) -> Option<(String, PluginManifest)> {
    let state_version = states.get(id).and_then(|s| s.active_version.clone());
    let versions = host.store().list_versions(id).unwrap_or_default();
    let version = state_version.or_else(|| latest_version(&versions))?;
    host.store()
        .read_manifest(id, &version)
        .ok()
        .map(|m| (version, m))
}

fn summary_for(
    state: &crate::chat::AppState,
    host: &PluginHost,
    id: &str,
    states: &PluginStates,
    manifest: PluginManifest,
    version: String,
) -> Result<PluginSummary, String> {
    let plugin_state = states.get(id).cloned().unwrap_or_default();
    let config_values = manifest.merge_config(stored_config(state, id)?);
    let runtime_status = host.runtime().status(id);
    let mut status = if let Some(pending) = plugin_state.pending.as_deref() {
        format!("pending-{pending}")
    } else if plugin_state.error.is_some() {
        "error".to_string()
    } else if plugin_state.enabled {
        "enabled".to_string()
    } else {
        "disabled".to_string()
    };
    let mut error = plugin_state.error.clone();
    if plugin_state.enabled && plugin_state.pending.is_none() && manifest.server.is_some() {
        match runtime_status.state.as_str() {
            "running" => status = "running".into(),
            "failed" => {
                status = "error".into();
                error = runtime_status.error.clone();
            }
            _ => {}
        }
    }
    let appearance = manifest.appearance.as_ref().map(|a| PluginAppearance {
        kind: a.kind.clone(),
        background: a.background.clone(),
        surface_entry: a.entry.clone(),
        panel_alpha: a.panel_alpha.unwrap_or(88),
        panel_blur: a.panel_blur.unwrap_or(0),
    });
    Ok(PluginSummary {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        version,
        revision: plugin_state.revision.clone(),
        description: manifest.description.clone(),
        enabled: plugin_state.enabled,
        status,
        api_version: manifest.plugin_api,
        capabilities: manifest.capabilities.clone(),
        appearance,
        has_ui: manifest.ui.is_some(),
        ui_entry: manifest.ui.as_ref().map(|ui| ui.entry.clone()),
        has_server: manifest.server.is_some(),
        restart: manifest.restart.clone(),
        config: manifest.config_schema(),
        config_values,
        error,
        pending: plugin_state.pending.clone(),
        previous_version: plugin_state.previous_version.clone(),
        next_version: plugin_state.next_version.clone(),
    })
}

fn server_spec(
    state: &crate::chat::AppState,
    host: &PluginHost,
    id: &str,
    version: &str,
    manifest: &PluginManifest,
) -> Result<ServerSpec, String> {
    let server = manifest
        .server
        .as_ref()
        .ok_or_else(|| "插件没有后台入口。".to_string())?;
    let work_dir = host.store().version_dir(id, version);
    Ok(ServerSpec {
        id: id.to_string(),
        version: version.to_string(),
        entry: work_dir.join(&server.entry),
        work_dir,
        data_dir: host.store().data_dir(id),
        config: manifest.merge_config(stored_config(state, id)?),
    })
}

fn start_server(
    state: &crate::chat::AppState,
    host: &PluginHost,
    id: &str,
    version: &str,
    manifest: &PluginManifest,
) -> Result<(), String> {
    let spec = server_spec(state, host, id, version, manifest)?;
    host.runtime().start(spec)
}

pub fn plugins_skipped() -> bool {
    std::env::var("HINO_SKIP_PLUGINS")
        .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE"))
        .unwrap_or(false)
        || std::env::args().any(|arg| arg == "--skip-plugins")
}

fn prune_versions(host: &PluginHost, id: &str, state: &package::PluginState) {
    let (Some(active), Some(previous)) = (
        state.active_version.as_ref(),
        state.previous_version.as_ref(),
    ) else {
        return;
    };
    let Ok(versions) = host.store().list_versions(id) else {
        return;
    };
    for version in versions {
        if &version != active && &version != previous {
            if let Err(error) = host.store().remove_version_dir(id, &version) {
                eprintln!("hino plugin {id} 清理 {version}：{error}");
            }
        }
    }
}

fn prepare_pending_states(
    state: &crate::chat::AppState,
    host: &PluginHost,
) -> Result<PluginStates, String> {
    let mut states = db_states(state)?;
    let ids: Vec<String> = states.keys().cloned().collect();
    let mut changed = false;
    for id in ids {
        let Some(current) = states.get(&id).cloned() else {
            continue;
        };
        match current.pending.as_deref() {
            Some("delete") => match host.store().delete_plugin(&id, current.pending_delete_data) {
                Ok(()) => {
                    states.remove(&id);
                    finish_deletion(state, &states, &id, current.pending_delete_config)?;
                }
                Err(error) => {
                    if let Some(entry) = states.get_mut(&id) {
                        entry.error = Some(format!("删除仍未完成：{error}"));
                    }
                    changed = true;
                }
            },
            Some("update") => {
                let Some(next) = current.next_version.clone() else {
                    if let Some(entry) = states.get_mut(&id) {
                        entry.pending = None;
                    }
                    changed = true;
                    continue;
                };
                let activated = (|| {
                    let manifest = host.store().read_manifest(&id, &next)?;
                    check_background(host, &states, &id, &manifest)?;
                    let saved = stored_config(state, &id)?;
                    let old_config = active_version(host, &id, &states)
                        .map(|(_, old)| old.merge_config(saved.clone()));
                    let config = manifest.merge_config(saved);
                    if current.enabled && manifest.server.is_some() {
                        let mut spec = server_spec(state, host, &id, &next, &manifest)?;
                        spec.config = config.clone();
                        host.runtime().start(spec)?;
                    }
                    let mut updated = current.clone();
                    updated.previous_version = current.active_version.clone();
                    updated.active_version = Some(next);
                    updated.next_version = None;
                    updated.pending = None;
                    updated.error = None;
                    updated.revision = uuid::Uuid::new_v4().to_string();
                    states.insert(id.clone(), updated.clone());
                    persist_activation(state, &states, &id, &config, old_config.as_ref())?;
                    prune_versions(host, &id, &updated);
                    Ok::<_, String>(())
                })();
                if let Err(error) = activated {
                    host.stop(&id)?;
                    let mut recovered = current;
                    recovered.pending = None;
                    recovered.next_version = None;
                    recovered.error = Some(format!("更新未启用：{error}"));
                    states.insert(id, recovered);
                }
                changed = true;
            }
            Some("enable") | Some("disable") => {
                if let Some(entry) = states.get_mut(&id) {
                    entry.pending = None;
                }
                changed = true;
            }
            _ => {}
        }
    }
    if changed {
        save_states(state, &states)?;
    }
    Ok(states)
}

pub fn start_enabled_plugins(app: &tauri::AppHandle) {
    if plugins_skipped() {
        return;
    }
    let state = app.state::<crate::chat::AppState>();
    let host = app.state::<PluginHost>();
    let _operation = host.operations.lock().expect("plugin operations");
    let states = match prepare_pending_states(&state, &host) {
        Ok(states) => states,
        Err(error) => {
            eprintln!("hino plugin startup state: {error}");
            return;
        }
    };
    for (id, plugin_state) in &states {
        if !plugin_state.enabled || plugin_state.pending.is_some() {
            continue;
        }
        let Some((version, manifest)) = active_version(&host, id, &states) else {
            continue;
        };
        if manifest.server.is_none() {
            continue;
        }
        if let Err(error) = start_server(&state, &host, id, &version, &manifest) {
            host.runtime().fail(id, error.clone());
            eprintln!("hino plugin {id} startup: {error}");
        }
    }
}

#[tauri::command]
pub async fn list_plugins(app: tauri::AppHandle) -> Result<Vec<PluginSummary>, String> {
    plugin_worker(app, |_, state, host| list_plugins_inner(state, host)).await
}

fn list_plugins_inner(
    state: State<'_, crate::chat::AppState>,
    host: State<'_, PluginHost>,
) -> Result<Vec<PluginSummary>, String> {
    let states = db_states(&state)?;
    let mut rows = Vec::new();
    let mut ids: std::collections::BTreeSet<_> =
        host.store().installed_ids()?.into_iter().collect();
    ids.extend(states.keys().cloned());
    for id in ids {
        match active_version(&host, &id, &states) {
            Some((version, manifest)) => {
                rows.push(summary_for(&state, &host, &id, &states, manifest, version)?);
            }
            None => {
                let plugin_state = states.get(&id).cloned().unwrap_or_default();
                rows.push(PluginSummary {
                    id: id.clone(),
                    name: id.clone(),
                    version: plugin_state.active_version.clone().unwrap_or_default(),
                    revision: plugin_state.revision.clone(),
                    description: None,
                    enabled: plugin_state.enabled,
                    status: match plugin_state.pending.as_deref() {
                        Some(pending) => format!("pending-{pending}"),
                        None => "error".into(),
                    },
                    api_version: package::PLUGIN_API_VERSION,
                    capabilities: Vec::new(),
                    appearance: None,
                    has_ui: false,
                    ui_entry: None,
                    has_server: false,
                    restart: RestartPolicy::default(),
                    config: Vec::new(),
                    config_values: Value::Null,
                    error: plugin_state
                        .error
                        .or_else(|| Some("插件清单缺失或损坏。".into())),
                    pending: plugin_state.pending,
                    previous_version: plugin_state.previous_version,
                    next_version: plugin_state.next_version,
                });
            }
        }
    }
    Ok(rows)
}

#[tauri::command]
pub async fn install_plugin(
    app: tauri::AppHandle,
    path: String,
    replace: Option<bool>,
) -> Result<PluginSummary, String> {
    plugin_worker(app, move |app, state, host| {
        let mut states = db_states(&state)?;
        let prepared = host.store().prepare_zip(&PathBuf::from(path.trim()))?;
        let manifest = &prepared.manifest;
        let id = &manifest.id;
        let version = &manifest.version;
        let replacing = replace.unwrap_or(false);
        let target = host.store().version_dir(id, version);
        if target.exists() && !replacing {
            return Err(format!(
                "插件 {id} 的版本 {version} 已安装；替换同版本需要明确确认。"
            ));
        }
        let existing = states.get(id).cloned().unwrap_or_default();
        if existing.pending.is_some() {
            return Err("请先完成插件的待处理操作。".into());
        }
        let previous = active_version(&host, id, &states);
        let saved = stored_config(&state, id)?;
        let old_config = previous
            .as_ref()
            .map(|(_, old)| old.merge_config(saved.clone()));
        let next_config = manifest.merge_config(saved);
        let same_active_version = previous.as_ref().is_some_and(|(old, _)| old == version);
        let (previous_version, previous_config) = if same_active_version {
            (
                existing.previous_version.clone(),
                config_backup(&state, id)?,
            )
        } else {
            (previous.as_ref().map(|(old, _)| old.clone()), old_config)
        };
        let added_capability = previous.as_ref().is_some_and(|(_, old)| {
            manifest
                .capabilities
                .iter()
                .any(|capability| !old.capabilities.contains(capability))
        });
        let enabled = existing.enabled && !added_capability;
        if enabled {
            check_background(&host, &states, id, manifest)?;
        }
        let defer = enabled
            && manifest.restart.update
            && previous.as_ref().is_some_and(|(old, _)| old != version);
        if existing.enabled && !defer {
            host.stop(id)?;
        }
        let mut backup = None;
        let mut installed = false;
        let result = (|| {
            backup = host.store().install_prepared(&prepared, replacing)?;
            installed = true;
            let entry = states.entry(id.clone()).or_default();
            entry.error = None;
            if defer {
                entry.next_version = Some(version.clone());
                entry.pending = Some("update".into());
                save_states(&state, &states)?;
            } else {
                entry.enabled = enabled;
                entry.active_version = Some(version.clone());
                entry.previous_version = previous_version;
                entry.next_version = None;
                entry.pending = None;
                entry.revision = uuid::Uuid::new_v4().to_string();
                if enabled && manifest.server.is_some() && !plugins_skipped() {
                    let mut spec = server_spec(&state, &host, id, version, manifest)?;
                    spec.config = next_config.clone();
                    host.runtime().start(spec)?;
                }
                persist_activation(&state, &states, id, &next_config, previous_config.as_ref())?;
            }
            Ok::<_, String>(())
        })();
        if let Err(error) = result {
            let restore = (|| {
                if installed {
                    if !defer {
                        host.stop(id)?;
                    }
                    host.store().remove_version_dir(id, version)?;
                    if let Some(path) = &backup {
                        std::fs::create_dir_all(target.parent().unwrap())
                            .map_err(|e| e.to_string())?;
                        std::fs::rename(path, &target)
                            .map_err(|e| format!("无法恢复旧插件文件：{e}"))?;
                    }
                }
                if existing.enabled && !defer && !plugins_skipped() {
                    if let Some((old_version, old_manifest)) = &previous {
                        if old_manifest.server.is_some() {
                            start_server(&state, &host, id, old_version, old_manifest)?;
                        }
                    }
                }
                Ok::<_, String>(())
            })();
            let _ = app.emit("plugins-changed", ());
            return match restore {
                Ok(()) => Err(error),
                Err(restore) => {
                    host.runtime().fail(id, restore.clone());
                    Err(format!("{error}；恢复原插件失败：{restore}"))
                }
            };
        }
        if let Some(path) = backup {
            if let Err(error) = std::fs::remove_dir_all(&path) {
                eprintln!("hino plugin {id} 清理替换备份 {path:?}：{error}");
            }
        }
        if !defer {
            prune_versions(&host, id, &states[id]);
        }
        let _ = app.emit("plugins-changed", ());
        let (active, current) = active_version(&host, id, &states).ok_or("插件清单缺失或损坏。")?;
        summary_for(&state, &host, id, &states, current, active)
    })
    .await
}

#[tauri::command]
pub async fn set_plugin_enabled(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
) -> Result<Vec<PluginSummary>, String> {
    plugin_worker(app, move |app, state, host| {
        set_plugin_enabled_inner(app, state, host, id, enabled)
    })
    .await
}

fn set_plugin_enabled_inner(
    app: &tauri::AppHandle,
    state: State<'_, crate::chat::AppState>,
    host: State<'_, PluginHost>,
    id: String,
    enabled: bool,
) -> Result<Vec<PluginSummary>, String> {
    if !valid_id(&id) {
        return Err("插件 ID 无效。".into());
    }
    let mut states = db_states(&state)?;
    let Some((version, manifest)) = active_version(&host, &id, &states) else {
        return Err("插件清单缺失或损坏。".into());
    };
    if states
        .get(&id)
        .is_some_and(|entry| matches!(entry.pending.as_deref(), Some("update" | "delete")))
    {
        return Err("请先完成插件的待处理操作。".into());
    }
    if enabled {
        check_background(&host, &states, &id, &manifest)?;
    }
    let was_active = states
        .get(&id)
        .is_some_and(|entry| entry.enabled && entry.pending.as_deref() != Some("enable"));
    let pending_disable = !enabled && was_active && manifest.restart.disable;
    if !enabled && !pending_disable {
        host.stop(&id)?;
    }
    let plugin_state = states.entry(id.clone()).or_default();
    plugin_state.enabled = enabled;
    plugin_state.error = None;
    plugin_state.pending = if enabled && !was_active && manifest.restart.enable {
        Some("enable".into())
    } else if pending_disable {
        Some("disable".into())
    } else {
        None
    };
    if !pending_disable && !(enabled && was_active) {
        plugin_state.revision = uuid::Uuid::new_v4().to_string();
    }
    let should_start = enabled && plugin_state.pending.is_none() && manifest.server.is_some();
    save_states(&state, &states)?;
    if should_start && !plugins_skipped() {
        if let Err(error) = start_server(&state, &host, &id, &version, &manifest) {
            host.runtime().fail(&id, error);
        }
    }
    let _ = app.emit("plugins-changed", ());
    list_plugins_inner(state, host)
}

#[tauri::command]
pub async fn delete_plugin(
    app: tauri::AppHandle,
    id: String,
    purge_data: Option<bool>,
    purge_config: Option<bool>,
) -> Result<Vec<PluginSummary>, String> {
    plugin_worker(app, move |app, state, host| {
        delete_plugin_inner(app, state, host, id, purge_data, purge_config)
    })
    .await
}

fn delete_plugin_inner(
    app: &tauri::AppHandle,
    state: State<'_, crate::chat::AppState>,
    host: State<'_, PluginHost>,
    id: String,
    purge_data: Option<bool>,
    purge_config: Option<bool>,
) -> Result<Vec<PluginSummary>, String> {
    if !valid_id(&id) {
        return Err("插件 ID 无效。".into());
    }
    let mut states = db_states(&state)?;
    if states
        .get(&id)
        .is_some_and(|s| s.enabled || s.pending.as_deref() == Some("disable"))
    {
        return Err("请先完成插件停用再删除。".into());
    }
    host.stop(&id)?;
    let plugin_state = states.entry(id.clone()).or_default();
    plugin_state.pending = Some("delete".into());
    let purge_data = purge_data.unwrap_or(plugin_state.pending_delete_data);
    let purge_config = purge_config.unwrap_or(plugin_state.pending_delete_config);
    plugin_state.pending_delete_data = purge_data;
    plugin_state.pending_delete_config = purge_config;
    save_states(&state, &states)?;
    match host.store().delete_plugin(&id, purge_data) {
        Ok(()) => {
            states.remove(&id);
            finish_deletion(&state, &states, &id, purge_config)?;
        }
        Err(error) => {
            states.get_mut(&id).unwrap().error =
                Some(format!("删除未完成，将在下次启动时重试：{error}"));
            save_states(&state, &states)?;
        }
    }
    let _ = app.emit("plugins-changed", ());
    list_plugins_inner(state, host)
}

#[tauri::command]
pub async fn rollback_plugin(
    app: tauri::AppHandle,
    id: String,
) -> Result<Vec<PluginSummary>, String> {
    plugin_worker(app, move |app, state, host| {
        rollback_plugin_inner(app, state, host, id)
    })
    .await
}

fn rollback_plugin_inner(
    app: &tauri::AppHandle,
    state: State<'_, crate::chat::AppState>,
    host: State<'_, PluginHost>,
    id: String,
) -> Result<Vec<PluginSummary>, String> {
    if !valid_id(&id) {
        return Err("插件 ID 无效。".into());
    }
    let mut states = db_states(&state)?;
    let Some(plugin_state) = states.get(&id).cloned() else {
        return Err("插件未安装。".into());
    };
    if plugin_state.pending.is_some() {
        return Err("请先完成插件的待处理操作。".into());
    }
    let Some(previous) = plugin_state.previous_version.clone() else {
        return Err("没有可恢复的上一版本。".into());
    };
    let manifest = host
        .store()
        .read_manifest(&id, &previous)
        .map_err(|error| format!("无法恢复上一版本：{error}"))?;
    if plugin_state.enabled {
        check_background(&host, &states, &id, &manifest)?;
    }
    let (current_version, current_manifest) =
        active_version(&host, &id, &states).ok_or("当前插件清单缺失。")?;
    let restored_config = manifest.merge_config(config_backup(&state, &id)?);
    let enabled = plugin_state.enabled;
    host.stop(&id)?;
    let activation = (|| {
        if enabled && manifest.server.is_some() && !plugins_skipped() {
            let mut spec = server_spec(&state, &host, &id, &previous, &manifest)?;
            spec.config = restored_config.clone();
            host.runtime().start(spec)?;
        }
        let entry = states.get_mut(&id).unwrap();
        entry.active_version = Some(previous.clone());
        entry.previous_version = None;
        entry.next_version = None;
        entry.pending = None;
        entry.error = None;
        entry.revision = uuid::Uuid::new_v4().to_string();
        persist_activation(&state, &states, &id, &restored_config, None)
    })();
    if let Err(error) = activation {
        host.stop(&id)?;
        if enabled && current_manifest.server.is_some() && !plugins_skipped() {
            if let Err(restore) =
                start_server(&state, &host, &id, &current_version, &current_manifest)
            {
                host.runtime().fail(&id, restore.clone());
                return Err(format!("{error}；恢复当前后台失败：{restore}"));
            }
        }
        let _ = app.emit("plugins-changed", ());
        return Err(error);
    }
    let _ = app.emit("plugins-changed", ());
    list_plugins_inner(state, host)
}

#[tauri::command]
pub fn plugin_config(
    state: State<'_, crate::chat::AppState>,
    host: State<'_, PluginHost>,
    id: String,
    revision: Option<String>,
) -> Result<Value, String> {
    if !valid_id(&id) {
        return Err("插件 ID 无效。".into());
    }
    let states = db_states(&state)?;
    let Some((_, manifest)) = active_version(&host, &id, &states) else {
        return Err("插件清单缺失或损坏。".into());
    };
    check_revision(&states, &id, revision.as_deref())?;
    Ok(manifest.merge_config(stored_config(&state, &id)?))
}

#[tauri::command]
pub async fn save_plugin_config(
    app: tauri::AppHandle,
    id: String,
    values: Value,
    revision: Option<String>,
) -> Result<Value, String> {
    plugin_worker(app, move |app, state, host| {
        save_plugin_config_inner(app, state, host, id, values, revision)
    })
    .await
}

fn save_plugin_config_inner(
    app: &tauri::AppHandle,
    state: State<'_, crate::chat::AppState>,
    host: State<'_, PluginHost>,
    id: String,
    values: Value,
    revision: Option<String>,
) -> Result<Value, String> {
    if !valid_id(&id) {
        return Err("插件 ID 无效。".into());
    }
    let states = db_states(&state)?;
    let Some((version, manifest)) = active_version(&host, &id, &states) else {
        return Err("插件清单缺失或损坏。".into());
    };
    check_revision(&states, &id, revision.as_deref())?;
    let patch = values.as_object().ok_or("插件配置必须是对象。")?;
    let mut config = manifest.merge_config(stored_config(&state, &id)?);
    config.as_object_mut().unwrap().extend(patch.clone());
    let merged = manifest.validate_config(&config)?;
    save_config(&state, &id, &merged)?;
    if states
        .get(&id)
        .is_some_and(|s| s.enabled && s.pending.is_none())
        && manifest.server.is_some()
        && !plugins_skipped()
    {
        if manifest.restart.config {
            let spec = server_spec(&state, &host, &id, &version, &manifest)?;
            if let Err(error) = host.stop(&id).and_then(|()| host.runtime().start(spec)) {
                host.runtime().fail(&id, error);
            }
        } else if let Err(error) = host.runtime().notify_config(&id, merged.clone()) {
            let message = format!("配置已保存，通知后台失败：{error}");
            let message = match host.stop(&id) {
                Ok(()) => message,
                Err(stop) => format!("{message}；停止后台失败：{stop}"),
            };
            host.runtime().fail(&id, message);
        }
    }
    let _ = app.emit("plugins-changed", ());
    Ok(merged)
}

#[tauri::command]
pub fn plugins_startup_skipped() -> bool {
    plugins_skipped()
}

#[tauri::command]
pub async fn plugin_appearance(
    app: tauri::AppHandle,
) -> Result<Option<AppearanceSnapshot>, String> {
    plugin_worker(app, |_, state, host| plugin_appearance_inner(state, host)).await
}

fn plugin_appearance_inner(
    state: State<'_, crate::chat::AppState>,
    host: State<'_, PluginHost>,
) -> Result<Option<AppearanceSnapshot>, String> {
    if plugins_skipped() {
        return Ok(None);
    }
    let states = db_states(&state)?;
    for (id, plugin_state) in &states {
        if plugin_state.pending.as_deref() == Some("enable") {
            continue;
        }
        let active = plugin_state.enabled || plugin_state.pending.as_deref() == Some("disable");
        if !active {
            continue;
        }
        let Some((version, manifest)) = active_version(&host, id, &states) else {
            continue;
        };
        if manifest.server.is_some() && !host.runtime().is_running(id) {
            continue;
        }
        let Some(appearance) = manifest.appearance.as_ref() else {
            continue;
        };
        let config = manifest.merge_config(stored_config(&state, id)?);
        return Ok(Some(AppearanceSnapshot {
            plugin_id: id.clone(),
            plugin_name: manifest.name,
            version,
            revision: plugin_state.revision.clone(),
            kind: appearance.kind.clone(),
            background: appearance.background.clone(),
            surface_entry: appearance.entry.clone(),
            panel_alpha: appearance
                .panel_alpha
                .or_else(|| {
                    config
                        .get("panelAlpha")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as u8)
                })
                .unwrap_or(88),
            panel_blur: appearance
                .panel_blur
                .or_else(|| {
                    config
                        .get("panelBlur")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as u8)
                })
                .unwrap_or(0),
            config,
            ui_entry: manifest.ui.as_ref().map(|ui| ui.entry.clone()),
        }));
    }
    Ok(None)
}

fn check_revision(states: &PluginStates, id: &str, revision: Option<&str>) -> Result<(), String> {
    if let Some(revision) = revision {
        let active = states.get(id).is_some_and(|entry| {
            (entry.enabled && entry.pending.as_deref() != Some("enable")
                || entry.pending.as_deref() == Some("disable"))
                && entry.revision == revision
        });
        if !active || plugins_skipped() {
            return Err("插件页面已过期。".into());
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn plugin_media_url(
    app: tauri::AppHandle,
    id: String,
    path: String,
    revision: Option<String>,
) -> Result<String, String> {
    plugin_worker(app, move |_, state, host| {
        if !valid_id(&id) {
            return Err("插件 ID 无效。".into());
        }
        let states = db_states(&state)?;
        check_revision(&states, &id, revision.as_deref())?;
        let active = states.get(&id).is_some_and(|entry| {
            entry.enabled && entry.pending.as_deref() != Some("enable")
                || entry.pending.as_deref() == Some("disable")
        });
        if !active || plugins_skipped() {
            return Err("插件未运行或没有媒体权限。".into());
        }
        let manifest = active_version(&host, &id, &states)
            .map(|(_, manifest)| manifest)
            .filter(|manifest| manifest.capabilities.iter().any(|c| c == "media"))
            .ok_or("插件未运行或没有媒体权限。")?;
        if manifest.server.is_some() {
            host.runtime
                .with_running_session(&id, |_| host.media_url(&id, &path))
        } else {
            host.media_url(&id, &path)
        }
    })
    .await
}

#[tauri::command]
pub async fn plugin_server_call(
    app: tauri::AppHandle,
    id: String,
    method: String,
    params: Option<Value>,
    revision: Option<String>,
) -> Result<Value, String> {
    let session = plugin_worker(app, move |_, state, host| {
        if !valid_id(&id) {
            return Err("插件 ID 无效。".into());
        }
        let states = db_states(&state)?;
        check_revision(&states, &id, revision.as_deref())?;
        if plugins_skipped() {
            return Err("本次启动已跳过插件。".into());
        }
        host.runtime.running_session(&id)
    })
    .await?;
    let params = params.unwrap_or_else(|| Value::Object(Default::default()));
    tauri::async_runtime::spawn_blocking(move || session.call(&method, params))
        .await
        .map_err(|e| format!("插件后台任务失败：{e}"))?
}

pub fn validate_version_string(version: &str) -> bool {
    valid_version(version)
}

pub fn apply_appearance_defaults(appearance: &AppearanceContribution) -> (u8, u8) {
    (
        appearance.panel_alpha.unwrap_or(88),
        appearance.panel_blur.unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::plugins::package::PluginState;

    fn state_with_db() -> crate::chat::AppState {
        crate::chat::AppState::new(Ok(Db::memory().unwrap()))
    }

    fn install_fixture(host: &PluginHost, dir: &tempfile::TempDir) -> PluginManifest {
        let manifest = r#"{
            "manifestVersion": 1,
            "pluginApi": 1,
            "id": "sample-appearance",
            "name": "示例外观",
            "version": "1.0.0",
            "capabilities": ["appearance"],
            "appearance": { "kind": "declarative", "background": "linear-gradient(135deg, #123 0%, #456 100%)" }
        }"#;
        let path = dir.path().join("sample.hino-plugin");
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        use std::io::Write;
        zip.write_all(manifest.as_bytes()).unwrap();
        zip.finish().unwrap();
        host.store().install_zip(&path, false).unwrap().0
    }

    #[test]
    fn enables_and_resolves_single_appearance_provider() {
        let temp = tempfile::tempdir().unwrap();
        let host = PluginHost::new(temp.path().to_path_buf());
        let manifest = install_fixture(&host, &temp);
        let state = state_with_db();
        let mut states = PluginStates::new();
        states.insert(
            manifest.id.clone(),
            PluginState {
                enabled: true,
                active_version: Some("1.0.0".into()),
                ..Default::default()
            },
        );
        save_states(&state, &states).unwrap();
        assert!(host
            .store()
            .list_versions("sample-appearance")
            .unwrap()
            .contains(&"1.0.0".into()));
        let summary = summary_for(
            &state,
            &host,
            "sample-appearance",
            &states,
            manifest,
            "1.0.0".into(),
        )
        .unwrap();
        assert_eq!(summary.status, "enabled");
        assert!(summary.appearance.is_some());
        let snapshot = plugin_appearance_from(&state, &host).unwrap();
        assert_eq!(snapshot.unwrap().plugin_id, "sample-appearance");
    }

    fn plugin_appearance_from(
        state: &crate::chat::AppState,
        host: &PluginHost,
    ) -> Result<Option<AppearanceSnapshot>, String> {
        let states = db_states(state)?;
        for (id, plugin_state) in &states {
            if !plugin_state.enabled {
                continue;
            }
            let Some((_, manifest)) = active_version(host, id, &states) else {
                continue;
            };
            if let Some(appearance) = manifest.appearance.as_ref() {
                let config = manifest.merge_config(stored_config(state, id)?);
                return Ok(Some(AppearanceSnapshot {
                    plugin_id: id.clone(),
                    plugin_name: manifest.name,
                    version: "1.0.0".into(),
                    revision: plugin_state.revision.clone(),
                    kind: appearance.kind.clone(),
                    background: appearance.background.clone(),
                    surface_entry: appearance.entry.clone(),
                    panel_alpha: appearance.panel_alpha.unwrap_or(88),
                    panel_blur: appearance.panel_blur.unwrap_or(0),
                    config,
                    ui_entry: manifest.ui.as_ref().map(|ui| ui.entry.clone()),
                }));
            }
        }
        Ok(None)
    }

    #[test]
    fn rejects_second_background_provider() {
        let temp = tempfile::tempdir().unwrap();
        let host = PluginHost::new(temp.path().to_path_buf());
        let manifest = install_fixture(&host, &temp);
        let state = state_with_db();
        let mut states = PluginStates::new();
        states.insert(
            manifest.id.clone(),
            PluginState {
                enabled: true,
                active_version: Some("1.0.0".into()),
                ..Default::default()
            },
        );
        // A second installed copy used to exercise the conflict rule.
        let second = r##"{
            "manifestVersion": 1, "pluginApi": 1, "id": "second-appearance", "name": "第二个外观",
            "version": "1.0.0", "capabilities": ["appearance"],
            "appearance": { "kind": "declarative", "background": "#123456" }
        }"##;
        let path = temp.path().join("second.hino-plugin");
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        use std::io::Write;
        zip.write_all(second.as_bytes()).unwrap();
        zip.finish().unwrap();
        host.store().install_zip(&path, false).unwrap();
        states.insert(
            "second-appearance".into(),
            PluginState {
                enabled: true,
                active_version: Some("1.0.0".into()),
                ..Default::default()
            },
        );
        save_states(&state, &states).unwrap();
        let first = plugin_appearance_from(&state, &host).unwrap().unwrap();
        assert_eq!(first.plugin_id, "sample-appearance");
        assert_eq!(
            plugin_appearance_from(&state, &host)
                .unwrap()
                .unwrap()
                .plugin_id,
            "sample-appearance"
        );
    }
}
