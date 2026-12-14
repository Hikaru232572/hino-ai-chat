use crate::{
    agent_models::RuntimeModel,
    chat::AppState,
    db::Db,
    magpie::{self, ConnectionState, GatewayRefresh, MagpieModel},
    models::{id, now, AgentModelEntry},
    secrets,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const CHECK_INTERVAL: Duration = Duration::from_secs(45);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MagpieGatewayInput {
    pub manual_url: Option<String>,
    pub gateway_key: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MagpieStatus {
    pub manual_url: Option<String>,
    pub has_key: bool,
    pub state: ConnectionState,
    pub url: Option<String>,
    pub version: Option<String>,
    pub error: Option<String>,
    #[serde(serialize_with = "serialize_catalog_models")]
    pub models: Vec<MagpieModel>,
    pub refreshed_at: Option<String>,
    pub connection_revision: i64,
    /// Set when the gateway answered chat categories but media discovery is
    /// unavailable. The chat selector keeps working normally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_error: Option<String>,
}

fn serialize_catalog_models<S>(models: &[MagpieModel], serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct CatalogModel<'a> {
        #[serde(flatten)]
        model: &'a MagpieModel,
        is_chat: bool,
    }
    serializer.collect_seq(models.iter().map(|model| CatalogModel {
        model,
        is_chat: model.is_chat(),
    }))
}

pub struct MagpieConfig {
    pub revision: i64,
    pub(crate) manual_url: Option<String>,
    pub(crate) key_blob: Vec<u8>,
}

impl MagpieConfig {
    fn key(&self) -> Result<Option<String>, String> {
        if self.key_blob.is_empty() {
            Ok(None)
        } else {
            secrets::unprotect(&self.key_blob).map(Some)
        }
    }

    pub(crate) fn agent_key(&self, url: &str) -> Result<String, String> {
        match self.key()? {
            Some(key) => Ok(key),
            None if magpie::is_loopback(url) => Ok(magpie::CLIENT_KEY.into()),
            None => Err("此 Magpie 地址需要有效的网关密钥。".into()),
        }
    }
}

struct Catalog {
    url: Option<String>,
    version: Option<String>,
    refreshed_at: Option<String>,
    models: Vec<MagpieModel>,
}

#[derive(Default)]
pub(crate) struct MagpieState {
    live: Mutex<Option<(i64, Instant, GatewayRefresh)>>,
    refresh: tokio::sync::Mutex<()>,
}

fn db_error(_: rusqlite::Error) -> String {
    "无法读取或保存 Magpie 设置。".into()
}

impl Db {
    pub fn magpie_config(&self) -> Result<MagpieConfig, String> {
        self.conn
            .query_row(
                "SELECT revision,manual_url,key_blob FROM magpie_gateway WHERE singleton=1",
                [],
                |r| {
                    Ok(MagpieConfig {
                        revision: r.get(0)?,
                        manual_url: r.get(1)?,
                        key_blob: r.get(2)?,
                    })
                },
            )
            .map_err(db_error)
    }

    pub fn save_magpie_config(&self, input: MagpieGatewayInput) -> Result<(), String> {
        let manual_url = input
            .manual_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(magpie::normalize_address)
            .transpose()?;
        let config = self.magpie_config()?;
        let next_key = input.gateway_key.as_deref().map(str::trim);
        if let Some(key) = next_key {
            if key.len() > 4096
                || key.chars().any(char::is_whitespace)
                || reqwest::header::HeaderValue::from_str(key).is_err()
                || key.starts_with("magpie-")
            {
                return Err("请输入有效的 Magpie 网关密钥。".into());
            }
        }
        let address_changed = manual_url != config.manual_url;
        let key_changed = match next_key {
            Some("") => !config.key_blob.is_empty(),
            Some(key) => config.key().ok().flatten().as_deref() != Some(key),
            None => address_changed && !config.key_blob.is_empty(),
        };
        if !address_changed && !key_changed {
            return Ok(());
        }
        let key_blob = if key_changed {
            let key = next_key.unwrap_or_default();
            if key.is_empty() {
                Vec::new()
            } else {
                secrets::protect(key)?
            }
        } else {
            config.key_blob
        };
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        tx.execute(
            "UPDATE magpie_gateway SET manual_url=?,key_blob=?,revision=revision+1,
             catalog_url=NULL,catalog_version=NULL,refreshed_at=NULL,catalog_json='[]'
             WHERE singleton=1",
            params![manual_url, key_blob],
        )
        .map_err(db_error)?;
        tx.execute(
            "UPDATE agent_models SET verified_at=NULL WHERE provider='magpie'",
            [],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)
    }

    fn magpie_catalog(&self) -> Result<Catalog, String> {
        let (url, version, refreshed_at, json): (Option<String>, Option<String>, Option<String>, String) =
            self.conn.query_row(
                "SELECT catalog_url,catalog_version,refreshed_at,catalog_json FROM magpie_gateway WHERE singleton=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            ).map_err(db_error)?;
        let models =
            serde_json::from_str(&json).map_err(|_| "Magpie 模型缓存无法读取，请刷新目录。")?;
        Ok(Catalog {
            url,
            version,
            refreshed_at,
            models,
        })
    }

    fn store_magpie_catalog(&self, revision: i64, result: &GatewayRefresh) -> Result<(), String> {
        if self.magpie_config()?.revision != revision {
            return Err("Magpie 连接设置已变化，请重新测试。".into());
        }
        if let (ConnectionState::Connected, Some(url), Some(models)) =
            (result.state, &result.url, &result.models)
        {
            let json = serde_json::to_string(models).map_err(|_| "无法保存 Magpie 模型目录。")?;
            let previous = self.magpie_catalog()?;
            let tx = self.conn.unchecked_transaction().map_err(db_error)?;
            if previous.url.as_deref() == Some(url) {
                if previous.version != result.version {
                    tx.execute(
                        "UPDATE agent_models SET verified_at=NULL WHERE provider='magpie' AND base_url=?",
                        [url],
                    ).map_err(db_error)?;
                } else if previous.models != *models {
                    let by_id: std::collections::HashMap<_, _> =
                        models.iter().map(|model| (&model.id, model)).collect();
                    for model in &previous.models {
                        if by_id.get(&model.id).copied() != Some(model) {
                            tx.execute(
                                "UPDATE agent_models SET verified_at=NULL
                                 WHERE provider='magpie' AND base_url=? AND model_id=?",
                                params![url, model.id],
                            )
                            .map_err(db_error)?;
                        }
                    }
                }
            }
            tx.execute(
                "UPDATE magpie_gateway SET catalog_url=?,catalog_version=?,refreshed_at=?,catalog_json=? WHERE singleton=1",
                params![url, result.version, now(), json],
            ).map_err(db_error)?;
            tx.commit().map_err(db_error)?;
        }
        Ok(())
    }

    fn magpie_status(&self, live: Option<&GatewayRefresh>) -> Result<MagpieStatus, String> {
        let config = self.magpie_config()?;
        let catalog = self.magpie_catalog()?;
        Ok(MagpieStatus {
            has_key: !config.key_blob.is_empty(),
            state: live.map(|r| r.state).unwrap_or(ConnectionState::Unchecked),
            url: live
                .and_then(|r| r.url.clone())
                .or(catalog.url)
                .or_else(|| config.manual_url.clone()),
            version: live.and_then(|r| r.version.clone()).or(catalog.version),
            error: live.and_then(|r| r.error.clone()),
            models: catalog.models,
            refreshed_at: catalog.refreshed_at,
            connection_revision: config.revision,
            manual_url: config.manual_url,
            media_error: live.and_then(|r| r.media_error.clone()),
        })
    }

    pub(crate) fn magpie_model_metadata(
        &self,
        url: &str,
        id: &str,
    ) -> Result<Option<MagpieModel>, String> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT model.value FROM magpie_gateway, json_each(catalog_json) AS model
             WHERE singleton=1 AND catalog_url=? AND json_extract(model.value, '$.id')=? LIMIT 1",
                params![url, id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)?;
        json.map(|value| {
            serde_json::from_str(&value).map_err(|_| "Magpie 模型缓存无法读取，请刷新目录。".into())
        })
        .transpose()
    }

    #[cfg(test)]
    fn select_magpie_model(&self, url: &str, model: &MagpieModel, effort: Option<&str>) -> Result<AgentModelEntry, String> {
        self.bind_magpie_model(None, false, url, model, effort)
    }

    fn bind_magpie_model(
        &self,
        conversation: Option<&str>,
        draft: bool,
        url: &str,
        model: &MagpieModel,
        effort: Option<&str>,
    ) -> Result<AgentModelEntry, String> {
        if !model.is_chat() {
            return Err("该目录条目不是聊天模型，不能设为聊天模型。请在媒体操作中选择。".into());
        }
        validate_effort(model, effort)?;
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM agent_models WHERE provider='magpie' AND base_url=? AND model_id=?",
                params![url, model.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)?;
        // A picker must not rewrite effort or updated_at on a route used by another turn.
        let reuse = existing.is_some() && (conversation.is_some() || draft);
        let entry = existing.unwrap_or_else(id);
        let time = now();
        if !reuse {
            tx.execute(
            "INSERT INTO agent_models(id,name,provider,base_url,model_id,effort,created_at,updated_at)
             VALUES(?,?,'magpie',?,?,?,?,?)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name,effort=excluded.effort,updated_at=excluded.updated_at,
             verified_at=CASE WHEN agent_models.effort IS excluded.effort THEN agent_models.verified_at END
             WHERE agent_models.effort IS NOT excluded.effort OR agent_models.name<>excluded.name",
            params![entry, model.name, url, model.id, effort, time, time],
        ).map_err(db_error)?;
        }
        if let Some(conv) = conversation {
            self.set_conversation_agent_model_in(&tx, conv, &entry)?;
        } else if !draft {
            tx.execute(
                "INSERT INTO settings(key,value) VALUES('agent_model_id',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [&entry],
            ).map_err(db_error)?;
        }
        tx.commit().map_err(db_error)?;
        self.agent_models()?
            .into_iter()
            .find(|model| model.id == entry)
            .ok_or_else(|| "无法读取所选 Magpie 模型。".into())
    }

    pub(crate) fn check_magpie_model(&self, model: &RuntimeModel) -> Result<String, String> {
        let binding = model.magpie.as_ref().ok_or("请选择 Magpie 模型。")?;
        if self.magpie_config()?.revision != binding.revision {
            return Err("Magpie 连接设置已变化，请重新发送。".into());
        }
        let metadata = self
            .magpie_model_metadata(&model.base_url, &model.model)?
            .ok_or("当前模型已不在此 Magpie 目录中，请刷新后手动选择模型。")?;
        if !metadata.is_chat() {
            return Err("该模型不是聊天模型，不能用于 Agent 对话。请在媒体操作中选择。".into());
        }
        validate_effort(&metadata, binding.effort.as_deref())?;
        let version: Option<String> = self
            .conn
            .query_row(
                "SELECT catalog_version FROM magpie_gateway WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .map_err(db_error)?;
        let json = serde_json::to_string(&(version, metadata))
            .map_err(|_| "无法校验 Magpie 模型目录。")?;
        Ok(crate::memory::content_digest(&json))
    }
}

fn validate_effort(model: &MagpieModel, effort: Option<&str>) -> Result<(), String> {
    if effort.is_some_and(|effort| !model.available_efforts.iter().any(|value| value == effort)) {
        return Err("此模型当前不支持所选推理档位，请重新选择推理档位。".into());
    }
    Ok(())
}

impl AppState {
    pub fn magpie_status(&self) -> Result<MagpieStatus, String> {
        self.with_db(|db| {
            let revision = db.magpie_config()?.revision;
            let live = self
                .magpie
                .live
                .lock()
                .map_err(|_| "Magpie 连接状态不可用。")?;
            db.magpie_status(
                live.as_ref()
                    .filter(|(rev, time, _)| *rev == revision && time.elapsed() < CHECK_INTERVAL)
                    .map(|(_, _, result)| result),
            )
        })
    }

    pub async fn refresh_magpie(&self) -> Result<MagpieStatus, String> {
        let _refresh = self.magpie.refresh.lock().await;
        let config = self.with_db(Db::magpie_config)?;
        let key = config.key()?;
        let result = magpie::refresh(config.manual_url.as_deref(), key.as_deref()).await;
        self.with_db(|db| {
            db.store_magpie_catalog(config.revision, &result)?;
            let status = db.magpie_status(Some(&result))?;
            let mut live = self
                .magpie
                .live
                .lock()
                .map_err(|_| "Magpie 连接状态不可用。")?;
            *live = Some((config.revision, Instant::now(), result));
            Ok(status)
        })
    }

    pub fn select_magpie_model(
        &self,
        model_id: &str,
        effort: Option<&str>,
    ) -> Result<AgentModelEntry, String> {
        self.select_magpie_for(model_id, effort, None, false)
    }

    pub(crate) fn select_magpie_for(&self, model_id: &str, effort: Option<&str>, conversation: Option<&str>, draft: bool) -> Result<AgentModelEntry, String> {
        self.with_model_selection(conversation, |db| {
            let revision = db.magpie_config()?.revision;
            let live = self
                .magpie
                .live
                .lock()
                .map_err(|_| "Magpie 连接状态不可用。")?;
            let status = db.magpie_status(
                live.as_ref()
                    .filter(|(rev, time, _)| *rev == revision && time.elapsed() < CHECK_INTERVAL)
                    .map(|(_, _, result)| result),
            )?;
            let url = connected_url(&status)?;
            let model = status
                .models
                .iter()
                .find(|model| model.id == model_id)
                .ok_or("此模型已不在 Magpie 目录中，请刷新后重新选择。")?;
            db.bind_magpie_model(conversation, draft, url, model, effort)
        })
    }

    pub(crate) async fn confirm_magpie_model(
        &self,
        model: &RuntimeModel,
    ) -> Result<String, String> {
        let status = self.refresh_magpie().await?;
        if connected_url(&status)? != model.base_url {
            return Err("检测到 Magpie 网关地址变化，请从当前目录重新选择模型。".into());
        }
        self.with_db(|db| db.check_magpie_model(model))
    }
}

fn connected_url(status: &MagpieStatus) -> Result<&str, String> {
    if status.state != ConnectionState::Connected {
        return Err(status
            .error
            .clone()
            .unwrap_or_else(|| "Magpie 未连接，请测试连接并刷新模型目录。".into()));
    }
    status
        .url
        .as_deref()
        .ok_or_else(|| "Magpie 未返回网关地址。".into())
}

pub(crate) fn agent_error(error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    let summary = if lower.contains("insufficient_quota")
        || lower.contains("quota_exceeded")
        || lower.contains("out of quota")
        || lower.contains("quota exhausted")
        || lower.contains("billing limit")
        || error.contains("额度已耗尽")
    {
        "Magpie 或上游供应商的额度已耗尽。"
    } else if lower.contains("authentication_error")
        || lower.contains("permission_error")
        || lower.contains("invalid api key")
        || lower.contains("401 ")
        || lower.contains("403 ")
    {
        "Magpie 或上游供应商拒绝了认证或访问。"
    } else if lower.contains("rate_limit_error") || lower.contains("429 ") {
        "Magpie 或上游供应商当前限流。"
    } else if lower.contains("not_found_error") || lower.contains("model_not_found") {
        "Magpie 或上游供应商找不到该模型。"
    } else if lower.contains("overloaded_error") || lower.contains("503 ") || lower.contains("529 ")
    {
        "Magpie 或上游供应商暂时不可用。"
    } else if lower.contains("connection refused") || lower.contains("econnrefused") {
        "无法连接 Magpie 网关。"
    } else if lower.contains("timed out") || lower.contains("timeout") {
        "Magpie 请求超时。"
    } else {
        return error.into();
    };
    format!("{summary} {error}")
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredMagpie {
    pub url: String,
    pub version: Option<String>,
    pub source: String,
    pub needs_key: bool,
    pub is_current: bool,
}

#[derive(Deserialize)]
struct HelloProbe {
    name: String,
    version: Option<String>,
}

fn local_magpie_config_ports() -> Vec<u16> {
    let mut dirs = Vec::new();
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from) {
        if xdg.is_absolute() {
            dirs.push(xdg.join("magpie").join("settings.json"));
        }
    }
    let home_key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    if let Some(home) = std::env::var_os(home_key).filter(|v| !v.is_empty()) {
        dirs.push(
            std::path::PathBuf::from(home)
                .join(".config")
                .join("magpie")
                .join("settings.json"),
        );
    }
    if cfg!(windows) {
        for var in ["APPDATA", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var).filter(|v| !v.is_empty()) {
                dirs.push(
                    std::path::PathBuf::from(base)
                        .join("magpie")
                        .join("settings.json"),
                );
            }
        }
    }
    let mut ports = Vec::new();
    for path in dirs {
        if let Ok(bytes) = std::fs::read(&path) {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                if let Some(port) = val.get("port").and_then(|p| p.as_u64()) {
                    if (1024..=65535).contains(&port) {
                        let p = port as u16;
                        if !ports.contains(&p) {
                            ports.push(p);
                        }
                    }
                }
            }
        }
    }
    ports
}

async fn probe_local_magpie_url(
    client: reqwest::Client,
    url: String,
    source: &'static str,
    saved_key: Option<String>,
    is_current: bool,
) -> Option<DiscoveredMagpie> {
    let endpoint = format!("{url}/api/hello");
    let mut keys: Vec<&str> = vec![magpie::CLIENT_KEY];
    if let Some(k) = saved_key.as_deref().filter(|s| !s.trim().is_empty()) {
        keys.push(k);
    }
    let mut saw_auth = false;
    for key in keys {
        let Ok(resp) = client.get(&endpoint).header("x-api-key", key).send().await else {
            return None;
        };
        if resp.status().is_success() {
            if let Ok(hello) = resp.json::<HelloProbe>().await {
                if hello.name == "magpie" {
                    return Some(DiscoveredMagpie {
                        url,
                        version: hello.version,
                        source: source.into(),
                        needs_key: false,
                        is_current,
                    });
                }
            }
            return None;
        }
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED
            || resp.status() == reqwest::StatusCode::FORBIDDEN
        {
            saw_auth = true;
            continue;
        }
        return None;
    }
    if saw_auth && source == "config" {
        return Some(DiscoveredMagpie {
            url,
            version: None,
            source: source.into(),
            needs_key: true,
            is_current,
        });
    }
    None
}

impl AppState {
    pub async fn scan_local_magpie(&self) -> Result<Vec<DiscoveredMagpie>, String> {
        let (manual_url, saved_key) = self.with_db(|db| {
            let cfg = db.magpie_config()?;
            Ok((cfg.manual_url.clone(), cfg.key().ok().flatten()))
        })?;
        let current_url = self
            .magpie_status()
            .ok()
            .and_then(|s| s.url)
            .or_else(|| manual_url.clone());

        let mut candidates: Vec<(String, &'static str)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut push = |url: String, source: &'static str| {
            let key = url.to_ascii_lowercase();
            if seen.insert(key) {
                candidates.push((url, source));
            }
        };

        for port in local_magpie_config_ports() {
            push(format!("http://127.0.0.1:{port}"), "config");
        }
        if let Some(manual) = manual_url.as_deref() {
            if magpie::is_loopback(manual) {
                push(manual.to_owned(), "saved");
            }
        }
        for port in 3425u16..=3435 {
            push(format!("http://127.0.0.1:{port}"), "scan");
        }

        let client = reqwest::Client::builder()
            .user_agent(magpie::USER_AGENT)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_millis(800))
            .build()
            .map_err(|_| "无法初始化本机 Magpie 扫描客户端。".to_string())?;

        let mut join_set = tokio::task::JoinSet::new();
        for (url, source) in candidates {
            let is_current = current_url
                .as_deref()
                .is_some_and(|cur| cur.eq_ignore_ascii_case(&url));
            let c = client.clone();
            let k = saved_key.clone();
            join_set.spawn(async move {
                probe_local_magpie_url(c, url, source, k, is_current).await
            });
        }

        let mut found = Vec::new();
        while let Some(res) = join_set.join_next().await {
            if let Ok(Some(item)) = res {
                found.push(item);
            }
        }
        found.sort_by(|a, b| {
            let rank = |s: &str| match s {
                "config" => 0,
                "saved" => 1,
                _ => 2,
            };
            rank(&a.source)
                .cmp(&rank(&b.source))
                .then_with(|| a.url.cmp(&b.url))
        });
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::magpie::MagpieModel;

    fn catalog(ids: &[&str]) -> GatewayRefresh {
        let models = ids
            .iter()
            .map(|id| MagpieModel {
                id: (*id).into(),
                name: "Catalog model".into(),
                provider: Some("vendor".into()),
                routing_group: true,
                reasoning: Some(true),
                supported_efforts: vec!["none".into(), "low".into()],
                available_efforts: vec!["low".into()],
                input_modalities: vec!["text".into()],
                output_modalities: vec!["text".into()],
                context_window: Some(123_456),
                max_output_tokens: Some(12_000),
                tool_call: Some(true),
                kind: None,
                native_endpoints: None,
                supported_endpoint_types: Vec::new(),
            })
            .collect();
        GatewayRefresh {
            state: ConnectionState::Connected,
            url: Some("http://127.0.0.1:3425".into()),
            version: Some("fixture".into()),
            error: None,
            models: Some(models),
            media_error: None,
        }
    }

    #[test]
    fn media_catalog_entries_cannot_become_the_chat_model() {
        let db = Db::memory().unwrap();
        let mut snapshot = catalog(&["group/Two Words"]);
        let models = snapshot.models.as_mut().unwrap();
        models.push(MagpieModel {
            id: "workbuddy/hunyuan-image-alpha".into(),
            name: "Hunyuan Image Alpha".into(),
            provider: Some("workbuddy".into()),
            routing_group: false,
            reasoning: None,
            supported_efforts: Vec::new(),
            available_efforts: Vec::new(),
            input_modalities: vec!["text".into(), "image".into()],
            output_modalities: vec!["image".into()],
            context_window: None,
            max_output_tokens: None,
            tool_call: None,
            kind: Some("image".into()),
            native_endpoints: Some(false),
            supported_endpoint_types: vec!["image-generation".into(), "image-edit".into()],
        });
        models.push(MagpieModel {
            id: "workbuddy/kling-video-v3".into(),
            name: "Kling Video V3".into(),
            provider: Some("workbuddy".into()),
            routing_group: false,
            reasoning: None,
            supported_efforts: Vec::new(),
            available_efforts: Vec::new(),
            input_modalities: vec!["text".into(), "image".into()],
            output_modalities: vec!["video".into()],
            context_window: None,
            max_output_tokens: None,
            tool_call: None,
            kind: Some("video".into()),
            native_endpoints: None,
            supported_endpoint_types: vec!["openai-video".into()],
        });
        db.store_magpie_catalog(0, &snapshot).unwrap();
        // Media entries stay visible in the host catalog but selecting them as
        // the chat Agent model is rejected with an explicit reason.
        for kind in ["image", "video"] {
            let media = snapshot
                .models
                .as_ref()
                .unwrap()
                .iter()
                .find(|m| m.kind.as_deref() == Some(kind))
                .unwrap();
            assert!(!media.is_chat());
            let error = db
                .select_magpie_model("http://127.0.0.1:3425", media, None)
                .unwrap_err();
            assert!(error.contains("不是聊天模型"), "{error}");
        }
        // The chat entry remains selectable and no media entry leaked into it.
        let selected = db
            .select_magpie_model(
                "http://127.0.0.1:3425",
                &snapshot.models.as_ref().unwrap()[0],
                Some("low"),
            )
            .unwrap();
        assert_eq!(selected.model_id, "group/Two Words");
    }

    #[test]
    fn catalog_refresh_preserves_explicit_selection_when_a_model_disappears() {
        let db = Db::memory().unwrap();
        let snapshot = catalog(&["group/Two Words", "vendor/other"]);
        db.store_magpie_catalog(0, &snapshot).unwrap();
        assert!(db
            .select_magpie_model(
                "http://127.0.0.1:3425",
                &snapshot.models.as_ref().unwrap()[0],
                Some("none")
            )
            .is_err());
        let selected = db
            .select_magpie_model(
                "http://127.0.0.1:3425",
                &snapshot.models.as_ref().unwrap()[0],
                Some("low"),
            )
            .unwrap();
        assert_eq!(selected.model_id, "group/Two Words");
        assert_eq!(selected.effort.as_deref(), Some("low"));
        assert_eq!(
            db.chat_profile(crate::claude::MODEL).unwrap().window,
            Some(123_456)
        );

        db.mark_agent_model_verified(&selected.id).unwrap();
        db.store_magpie_catalog(0, &catalog(&["vendor/other"]))
            .unwrap();
        let model = db.active_agent_model().unwrap();
        assert_eq!(model.entry_id, selected.id);
        assert_eq!(model.model, "group/Two Words");
        assert!(db.check_magpie_model(&model).is_err());
        db.store_magpie_catalog(0, &snapshot).unwrap();
        assert!(!db.agent_models().unwrap()[0].verified);
    }

    #[tokio::test]
    async fn sending_a_removed_model_stops_before_submitting_chat_history() {
        use axum::{routing::get, Json, Router};
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        let removed = Arc::new(AtomicBool::new(false));
        let served = removed.clone();
        let router = Router::new()
            .route("/api/hello", get(|| async { Json(serde_json::json!({"name": "magpie"})) }))
            .route("/v1/models", get(move || {
                let removed = served.load(Ordering::SeqCst);
                async move {
                    let data = if removed { vec![] } else {
                        vec![serde_json::json!({"id": "group/example", "reasoning_levels": ["low"]})]
                    };
                    Json(serde_json::json!({"data": data}))
                }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async { axum::serve(listener, router).await.unwrap() });

        let state = AppState::new(Db::memory());
        state
            .with_db(|db| {
                db.save_magpie_config(MagpieGatewayInput {
                    manual_url: Some(url),
                    gateway_key: None,
                })
            })
            .unwrap();
        state.refresh_magpie().await.unwrap();
        let selected = state
            .select_magpie_model("group/example", Some("low"))
            .unwrap();
        let conversation = state.new_conversation("hino", None).unwrap();
        removed.store(true, Ordering::SeqCst);

        let mut events = Vec::new();
        crate::chat::send_events(
            &state,
            &conversation.id,
            crate::claude::MODEL,
            "Hello",
            None,
            &mut |event| {
                events.push(event);
                Ok(())
            },
            |_, _| async { panic!("must not resolve a chat endpoint") },
        )
        .await
        .unwrap();
        let blocked = events.last().unwrap();
        assert_eq!(blocked.kind, "blocked");
        assert_eq!(blocked.submitted, Some(false));
        assert!(blocked
            .error
            .as_deref()
            .unwrap()
            .contains("已不在此 Magpie 目录"));
        assert!(state
            .with_db(|db| db.messages(&conversation.id, None))
            .unwrap()
            .is_empty());
        assert_eq!(
            state
                .with_db(|db| db.active_agent_model())
                .unwrap()
                .entry_id,
            selected.id
        );
    }

    #[test]
    fn key_is_preserved_only_for_the_same_address() {
        let db = Db::memory().unwrap();
        let save = |address: &str, key: Option<&str>| {
            db.save_magpie_config(MagpieGatewayInput {
                manual_url: Some(address.into()),
                gateway_key: key.map(str::to_owned),
            })
            .unwrap();
        };
        save("http://127.0.0.1:3425", Some("sk-magpie-fixture"));
        save("127.0.0.1:3425/v1/", None);
        assert!(db.magpie_status(None).unwrap().has_key);
        save("http://127.0.0.1:3426", None);
        assert!(!db.magpie_status(None).unwrap().has_key);
    }

    #[test]
    fn saving_a_new_endpoint_discards_old_catalog_and_rejects_late_refresh() {
        let db = Db::memory().unwrap();
        db.store_magpie_catalog(0, &catalog(&["vendor/one"]))
            .unwrap();
        db.save_magpie_config(MagpieGatewayInput {
            manual_url: Some("http://127.0.0.1:3426".into()),
            gateway_key: None,
        })
        .unwrap();
        assert!(db.magpie_status(None).unwrap().models.is_empty());
        assert!(db
            .store_magpie_catalog(0, &catalog(&["vendor/one"]))
            .is_err());
    }
}
