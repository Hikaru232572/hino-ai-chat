//! Shared Agent model storage and the user-triggered connection probe.
//!
//! Key material is protected with Hino's existing DPAPI wrapper and is only
//! unsealed for a turn or a probe started by the user, never logged or returned.
use crate::{api::normalize_base, models::*, secrets};
use rusqlite::{params, OptionalExtension};

pub(crate) const KEYLESS_AGENT_PLACEHOLDER: &str = "hino-local-no-key";

pub struct RuntimeModel {
    pub(crate) provider: String,
    pub(crate) profile: AgentModelProfile,
    pub latest_verification: Option<AgentModelVerificationReport>,
    pub(crate) entry_id: String,
    pub(crate) name: String,
    pub(crate) base_url: String,
    pub(crate) model: String,
    pub(crate) api_key: String,
    pub(crate) magpie: Option<MagpieBinding>,
}

pub(crate) struct MagpieBinding {
    pub(crate) revision: i64,
    pub(crate) effort: Option<String>,
}

impl RuntimeModel {
    pub(crate) fn permits_wire_model(&self, wire: &str) -> bool {
        std::iter::once(self.model.as_str())
            .chain(self.profile.aliases.slots())
            .any(|slot| !slot.is_empty() && permits_wire_model(slot, wire))
    }

    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.entry_id == other.entry_id
            && self.provider == other.provider
            && self.profile.endpoint_tier == other.profile.endpoint_tier
            && self.profile.auth_mode == other.profile.auth_mode
            && self.profile.aliases == other.profile.aliases
            && self.profile.capabilities == other.profile.capabilities
            && self.base_url == other.base_url
            && self.model == other.model
            && self.api_key == other.api_key
            && self.magpie.as_ref().map(|b| (b.revision, &b.effort))
                == other.magpie.as_ref().map(|b| (b.revision, &b.effort))
    }
}

/// Claude Code expands its native model aliases before submitting an HTTP body.
/// A named custom route or full model ID continues to match exactly.
pub(crate) fn permits_wire_model(configured: &str, wire: &str) -> bool {
    if wire.is_empty() || wire == "[1m]" {
        return false;
    }
    let configured = configured.strip_suffix("[1m]").unwrap_or(configured);
    let wire = wire.strip_suffix("[1m]").unwrap_or(wire);
    if configured == wire {
        return true;
    }
    match configured {
        "sonnet" => wire.starts_with("claude-sonnet-"),
        "opus" => wire.starts_with("claude-opus-"),
        "haiku" => wire.starts_with("claude-haiku-") || wire.starts_with("claude-3-5-haiku-"),
        "fable" => wire.starts_with("claude-fable-"),
        "mythos" => wire.starts_with("claude-mythos-"),
        "opusplan" => wire.starts_with("claude-opus-") || wire.starts_with("claude-sonnet-"),
        _ => false,
    }
}

fn model_error(_: rusqlite::Error) -> String {
    "本地数据库操作失败；请保留数据文件并重试。".into()
}

fn provider(value: &str) -> Result<&'static str, String> {
    match value.trim() {
        "claude" => Ok("claude"),
        "deepseek" => Ok("deepseek"),
        "minimax" => Ok("minimax"),
        "glm" => Ok("glm"),
        "kimi" => Ok("kimi"),
        "openrouter" => Ok("openrouter"),
        "ollama" => Ok("ollama"),
        "custom" => Ok("custom"),
        _ => Err("请选择支持的模型提供方。".into()),
    }
}

pub(crate) fn sdk_version() -> &'static str {
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION.get_or_init(|| {
        let lock: serde_json::Value = serde_json::from_str(
            include_str!("../../tools/agent-sdk.lock.json").trim_start_matches('\u{feff}'),
        )
        .expect("SDK lock");
        lock["sdkVersion"].as_str().expect("sdkVersion").to_owned()
    })
}

fn endpoint_tier(value: &str) -> Result<(), String> {
    match value {
        "anthropic_official" | "custom_gateway" | "openai_experimental" => Ok(()),
        _ => Err("无效的接口类型。".into()),
    }
}

fn auth_mode(value: &str) -> Result<(), String> {
    match value {
        "x-api-key" | "bearer" => Ok(()),
        _ => Err("无效的鉴权方式。".into()),
    }
}

impl ModelAliases {
    pub(crate) fn slots(&self) -> [&str; 5] {
        [
            &self.opus,
            &self.sonnet,
            &self.haiku,
            &self.subagent,
            &self.small_fast,
        ]
    }
}

fn read_profile(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentModelProfile> {
    Ok(AgentModelProfile {
        endpoint_tier: r.get("endpoint_tier")?,
        auth_mode: r.get("auth_mode")?,
        aliases: ModelAliases {
            opus: r.get("alias_opus")?,
            sonnet: r.get("alias_sonnet")?,
            haiku: r.get("alias_haiku")?,
            subagent: r.get("alias_subagent")?,
            small_fast: r.get("alias_small_fast")?,
        },
        capabilities: ModelCapabilities {
            vision: r.get("declared_vision")?,
            image_gen: r.get("declared_image_gen")?,
            thinking: r.get("declared_thinking")?,
        },
    })
}

fn base_url(provider: &str, value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        // Only the official Claude endpoint may rely on the SDK default.
        return if provider == "claude" {
            Ok(String::new())
        } else {
            Err("请填写 Base URL。".into())
        };
    }
    normalize_base(value).map(|normalized| {
        // Treat the official URL as the SDK default so switching from blank to
        // the explicit official URL does not rebuild the session needlessly.
        if provider == "claude" && normalized.trim_end_matches('/') == "https://api.anthropic.com" {
            String::new()
        } else {
            normalized
        }
    })
}

fn model_id(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > 256
        || value.chars().any(char::is_control)
        || value.chars().any(char::is_whitespace)
    {
        return Err("模型 ID 不能为空、带空格或控制字符，且不超过 256 字。".into());
    }
    Ok(value.to_string())
}

impl crate::db::Db {
    pub(crate) fn agent_operation_binding(&self, id: &str) -> Result<String, String> {
        use sha2::{Digest, Sha256};
        self.conn
            .query_row(
                "SELECT provider,base_url,model_id,key_blob FROM agent_models WHERE id=?",
                [id],
                |row| {
                    let mut digest = Sha256::new();
                    for at in 0..3 {
                        let value = row.get::<_, String>(at)?;
                        digest.update(value.len().to_le_bytes());
                        digest.update(value.as_bytes());
                    }
                    digest.update(row.get::<_, Vec<u8>>(3)?);
                    Ok(format!("{:x}", digest.finalize()))
                },
            )
            .map_err(model_error)
    }

    fn latest_verification(
        &self,
        id: &str,
    ) -> Result<Option<AgentModelVerificationReport>, String> {
        let binding = self.agent_operation_binding(id)?;
        let row: Option<(String,String,String)> = self.conn.query_row(
            "SELECT v.overall_status,v.tested_at,v.checks_json FROM agent_model_verifications v
             JOIN agent_models m ON m.id=v.model_entry_id
             WHERE m.id=? AND v.provider=m.provider AND v.base_url=m.base_url AND v.model_id=m.model_id
             AND v.endpoint_tier=m.endpoint_tier AND v.auth_mode=m.auth_mode AND v.sdk_version=? AND v.binding=?
             ORDER BY v.tested_at DESC,v.rowid DESC LIMIT 1",
            params![id,sdk_version(),binding], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))
        ).optional().map_err(model_error)?;
        row.map(|(overall_status, tested_at, json)| {
            Ok(AgentModelVerificationReport {
                overall_status,
                tested_at,
                sdk_version: sdk_version().into(),
                checks: serde_json::from_str(&json).map_err(|_| "验证记录格式错误。")?,
            })
        })
        .transpose()
    }

    pub fn agent_models(&self) -> Result<Vec<AgentModelEntry>, String> {
        let active = self.setting("agent_model_id")?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id,name,provider,base_url,model_id,length(key_blob)>0,verified_at IS NOT NULL,updated_at,effort,endpoint_tier,auth_mode,alias_opus,alias_sonnet,alias_haiku,alias_subagent,alias_small_fast,declared_vision,declared_image_gen,declared_thinking FROM agent_models ORDER BY created_at,rowid",
            )
            .map_err(model_error)?;
        let mut rows = stmt
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let base_url: String = r.get(3)?;
                let agent_compatible = !crate::native::is_native_url(&base_url);
                Ok(AgentModelEntry {
                    profile: read_profile(r)?,
                    latest_verification: None,
                    active: agent_compatible && active.as_deref() == Some(id.as_str()),
                    id,
                    name: r.get(1)?,
                    provider: r.get(2)?,
                    base_url,
                    agent_compatible,
                    model_id: r.get(4)?,
                    has_key: r.get(5)?,
                    verified: r.get(6)?,
                    updated_at: r.get(7)?,
                    effort: r.get(8)?,
                })
            })
            .map_err(model_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(model_error)?;
        for entry in &mut rows {
            entry.latest_verification = self.latest_verification(&entry.id)?;
            if entry.provider != "magpie" {
                entry.verified &= entry
                    .latest_verification
                    .as_ref()
                    .is_some_and(|v| v.overall_status == "verified");
            }
        }
        Ok(rows)
    }

    pub fn save_agent_model(&self, input: AgentModelInput) -> Result<AgentModelEntry, String> {
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err("请填写 1–80 字的模型名称，不含换行或控制字符。".into());
        }
        let provider = provider(&input.provider)?;
        let mut base = base_url(provider, &input.base_url)?;
        if input.profile.endpoint_tier == "openai_experimental"
            && input
                .base_url
                .trim()
                .trim_end_matches('/')
                .ends_with("/chat/completions")
        {
            base = crate::openai_bridge::url(input.base_url.trim())?;
        }
        let model = model_id(&input.model_id)?;
        let profile = &input.profile;
        endpoint_tier(&profile.endpoint_tier)?;
        auth_mode(&profile.auth_mode)?;
        if base.is_empty() && profile.endpoint_tier != "anthropic_official" {
            return Err("请填写网关地址。".into());
        }
        let [opus, sonnet, haiku, subagent, small_fast] = profile.aliases.slots().map(str::trim);
        for alias in [opus, sonnet, haiku, subagent, small_fast] {
            if !alias.is_empty() {
                model_id(alias)?;
            }
        }
        let c = &profile.capabilities;
        let blob = if let Some(key) = input.api_key.as_ref() {
            let key = key.trim();
            if key.len() > 4096
                || key.chars().any(char::is_whitespace)
                || reqwest::header::HeaderValue::from_str(key).is_err()
            {
                return Err("API Key 无效，请检查空格或换行。".into());
            }
            Some(if key.is_empty() {
                vec![]
            } else {
                secrets::protect(key)?
            })
        } else {
            None
        };
        let id = input.id.clone().unwrap_or_else(id);
        let now = now();
        let tx = self.conn.unchecked_transaction().map_err(model_error)?;
        if let Some(id) = input.id.as_ref() {
            let existing: Option<(String, String, String, Option<String>)> = tx
                .query_row(
                    "SELECT provider,base_url,model_id,verified_at FROM agent_models WHERE id=?",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(model_error)?;
            let (old_provider, old_base, old_model, old_verified) =
                existing.ok_or("模型不存在，请刷新。")?;
            if old_provider == "magpie" {
                return Err("请从 Magpie 模型目录选择或配置此模型。".into());
            }
            let old_profile = tx
                .query_row("SELECT * FROM agent_models WHERE id=?", [id], read_profile)
                .map_err(model_error)?;
            let same = old_profile.endpoint_tier == profile.endpoint_tier
                && old_profile.auth_mode == profile.auth_mode
                && old_provider == provider
                && old_base == base
                && old_model == model;
            let verified = if same && blob.is_none() {
                old_verified
            } else {
                None
            };
            tx.execute(
                "UPDATE agent_models SET name=?,provider=?,base_url=?,model_id=?,key_blob=coalesce(?,key_blob),updated_at=?,verified_at=? WHERE id=?",
                params![name, provider, base, model, blob, now, verified, id],
            )
            .map_err(model_error)?;
        } else {
            tx.execute(
                "INSERT INTO agent_models(id,name,provider,base_url,model_id,key_blob,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?)",
                params![id, name, provider, base, model, blob.unwrap_or_default(), now, now],
            )
            .map_err(model_error)?;
        }
        tx.execute("UPDATE agent_models SET endpoint_tier=?,auth_mode=?,alias_opus=?,alias_sonnet=?,alias_haiku=?,
            alias_subagent=?,alias_small_fast=?,declared_vision=?,declared_image_gen=?,declared_thinking=? WHERE id=?",
            params![profile.endpoint_tier,profile.auth_mode,opus,sonnet,haiku,subagent,small_fast,c.vision,c.image_gen,c.thinking,id]).map_err(model_error)?;
        // The first configured model becomes active so chat can start without a
        // second manual step; later models still require an explicit choice.
        if crate::native::is_native_url(&base) {
            tx.execute(
                "UPDATE conversations SET agent_model_id=NULL WHERE agent_model_id=?",
                [&id],
            )
            .map_err(model_error)?;
            tx.execute(
                "DELETE FROM settings WHERE key='agent_model_id' AND value=?",
                [&id],
            )
            .map_err(model_error)?;
        } else if tx
            .query_row(
                "SELECT value FROM settings WHERE key='agent_model_id'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(model_error)?
            .is_none()
        {
            tx.execute(
                "INSERT INTO settings(key,value) VALUES('agent_model_id',?)",
                [&id],
            )
            .map_err(model_error)?;
        }
        tx.commit().map_err(model_error)?;
        self.agent_models()?
            .into_iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| "模型保存后未能读取，请刷新。".to_string())
    }

    pub fn delete_agent_model(&self, id: &str) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(model_error)?;
        let active: Option<String> = tx
            .query_row(
                "SELECT value FROM settings WHERE key='agent_model_id'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(model_error)?;
        let removed = tx
            .execute("DELETE FROM agent_models WHERE id=?", [id])
            .map_err(model_error)?;
        if removed == 0 {
            return Err("模型不存在，请刷新。".into());
        }
        if active.as_deref() == Some(id) {
            tx.execute("DELETE FROM settings WHERE key='agent_model_id'", [])
                .map_err(model_error)?;
        }
        tx.commit().map_err(model_error)
    }

    pub fn activate_agent_model(&self, id: &str) -> Result<(), String> {
        let (provider, base_url): (String, String) = self
            .conn
            .query_row(
                "SELECT provider,base_url FROM agent_models WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(model_error)?
            .ok_or("模型不存在，请刷新。")?;
        if provider == "magpie" {
            return Err("请从当前 Magpie 目录选择此模型。".into());
        }
        if crate::native::is_native_url(&base_url) {
            return Err("此连接仅用于原生操作。".into());
        }
        self.set_setting("agent_model_id", id)
    }

    /// Registry entry ID (not the provider's wire model ID). Never opens DPAPI.
    pub fn conversation_agent_model_id(
        &self,
        conversation_id: &str,
    ) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT coalesce(m.id,(SELECT value FROM settings WHERE key='agent_model_id'))
             FROM conversations c LEFT JOIN agent_models m ON m.id=c.agent_model_id WHERE c.id=?",
                [conversation_id],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(model_error)
    }

    pub fn get_hino_core_model(&self) -> Result<Option<String>, String> {
        Ok(self.setting("hino_core_model_id")?.filter(|id| !id.is_empty()))
    }

    pub fn set_hino_core_model(&self, model_id: Option<&str>) -> Result<Option<String>, String> {
        if let Some(id) = model_id.filter(|id| !id.is_empty()) {
            let exists = self.conn.query_row("SELECT EXISTS(SELECT 1 FROM agent_models WHERE id=?)",
                [id], |row| row.get::<_, bool>(0)).map_err(model_error)?;
            if !exists {
                return Err("Hino 伴侣模型不存在，请刷新。".into());
            }
            self.conn.execute("INSERT INTO settings(key,value) VALUES('hino_core_model_id',?)
                ON CONFLICT(key) DO UPDATE SET value=excluded.value", [id]).map_err(model_error)?;
        } else {
            self.conn.execute("DELETE FROM settings WHERE key='hino_core_model_id'", []).map_err(model_error)?;
        }
        self.get_hino_core_model()
    }

    pub(crate) fn hino_core_model_id(&self, conversation_id: &str) -> Result<Option<String>, String> {
        let bound: Option<String> = self.conn.query_row(
            "SELECT agent_model_id FROM conversations WHERE id=?", [conversation_id], |row| row.get(0),
        ).optional().map_err(model_error)?.ok_or("会话不存在。")?;
        match bound {
            Some(id) => Ok(Some(id)),
            None => match self.get_hino_core_model()? {
                Some(id) => Ok(Some(id)),
                None => self.setting("agent_model_id"),
            },
        }
    }

    pub fn resolve_hino_core_model(&self, conversation_id: &str) -> Result<RuntimeModel, String> {
        let id = self.hino_core_model_id(conversation_id)?.ok_or("请先配置 Hino 伴侣模型。")?;
        self.resolve_runtime_model(&id).map_err(|error| format!("Hino 伴侣模型 {id}: {error}"))
    }

    pub fn conversation_agent_model(&self, conversation_id: &str) -> Result<RuntimeModel, String> {
        let Some(id) = self.conversation_agent_model_id(conversation_id)? else {
            return self.active_agent_model();
        };
        let model = self.resolve_runtime_model(&id)?;
        if crate::native::is_native_url(&model.base_url) {
            return Err("请为 Agent 对话另选兼容连接。".into());
        }
        Ok(model)
    }

    pub fn active_agent_model(&self) -> Result<RuntimeModel, String> {
        let id = self
            .setting("agent_model_id")?
            .ok_or("请为当前对话选择模型，或在设置中配置新对话默认模型。")?;
        let model = self.agent_model_config(&id)?;
        if crate::native::is_native_url(&model.base_url) {
            return Err("请为 Agent 对话另选兼容连接。".into());
        }
        Ok(model)
    }

    /// Provider model id only; budgeting must not unseal the API key.
    pub fn active_agent_model_id(&self) -> Result<Option<String>, String> {
        let Some(id) = self.setting("agent_model_id")? else {
            return Ok(None);
        };
        self.conn
            .query_row("SELECT model_id FROM agent_models WHERE id=?", [id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(model_error)
    }

    pub fn agent_model_config(&self, id: &str) -> Result<RuntimeModel, String> {
        self.resolve_runtime_model(id)
    }

    pub fn resolve_runtime_model(&self, id: &str) -> Result<RuntimeModel, String> {
        let (base_url, model, blob, provider, name, effort): (String, String, Vec<u8>, String, String, Option<String>) = self
            .conn
            .query_row(
                "SELECT base_url,model_id,key_blob,provider,name,effort FROM agent_models WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()
            .map_err(model_error)?
            .ok_or("模型不存在，请刷新。")?;
        let (api_key, magpie) = if provider == "magpie" {
            let config = self.magpie_config()?;
            (
                config.agent_key(&base_url)?,
                Some(MagpieBinding {
                    revision: config.revision,
                    effort,
                }),
            )
        } else if blob.is_empty() {
            (String::new(), None)
        } else {
            (secrets::unprotect(&blob)?, None)
        };
        Ok(RuntimeModel {
            provider,
            profile: self
                .conn
                .query_row("SELECT * FROM agent_models WHERE id=?", [id], read_profile)
                .map_err(model_error)?,
            latest_verification: self.latest_verification(id)?,
            entry_id: id.to_owned(),
            name,
            base_url,
            model,
            api_key,
            magpie,
        })
    }

    pub fn mark_agent_model_verified(&self, id: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE agent_models SET verified_at=? WHERE id=?",
                params![now(), id],
            )
            .map_err(model_error)?;
        Ok(())
    }
}

pub(crate) fn messages_url(base_url: &str) -> Result<String, String> {
    let base = if base_url.is_empty() {
        "https://api.anthropic.com".to_string()
    } else {
        normalize_base(base_url)?
    };
    let base = base.trim_end_matches('/');
    if base.ends_with("/v1/messages") {
        Ok(base.to_string())
    } else if base.ends_with("/v1") {
        Ok(format!("{base}/messages"))
    } else {
        Ok(format!("{base}/v1/messages"))
    }
}

pub(crate) fn apply_upstream_auth(
    builder: reqwest::RequestBuilder,
    model: &RuntimeModel,
) -> reqwest::RequestBuilder {
    match model.profile.auth_mode.as_str() {
        "bearer" if model.api_key.is_empty() => builder,
        "bearer" => builder.bearer_auth(&model.api_key),
        _ if model.api_key.is_empty() => builder.header("x-api-key", KEYLESS_AGENT_PLACEHOLDER),
        _ => builder.header("x-api-key", &model.api_key),
    }
}

pub(crate) fn redact(text: &str, key: &str) -> String {
    if key.is_empty() {
        text.to_string()
    } else {
        text.replace(key, "<redacted>")
    }
}

pub(crate) fn upstream_error_message(
    json: Option<&serde_json::Value>,
    raw: &[u8],
    api_key: &str,
) -> String {
    if let Some(message) = json.and_then(|v| {
        [&v["error"]["message"], &v["message"]]
            .into_iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::trim)
            .find(|message| !message.is_empty())
    }) {
        return redact(message, api_key);
    }
    let raw = String::from_utf8_lossy(raw);
    let body = raw.trim();
    if body.is_empty() {
        return "Upstream response body is empty".into();
    }
    redact(body, api_key).chars().take(400).collect()
}

mod matrix;
pub(crate) use matrix::verify;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_claude_keeps_the_sdk_default_base_url() {
        assert!(base_url("claude", "").unwrap().is_empty());
        assert!(base_url("custom", "").is_err());
        assert!(messages_url("").unwrap().ends_with("/v1/messages"));
        assert_eq!(
            messages_url("https://api.deepseek.com/anthropic").unwrap(),
            "https://api.deepseek.com/anthropic/v1/messages"
        );
    }

    #[test]
    fn only_the_connection_fields_are_validated() {
        assert!(provider("matrix").is_err());
        assert!(model_id("deep seek").is_err());
        assert!(model_id("deepseek-chat").is_ok());
        assert!(normalize_base("http://example.test").is_err());
    }

    #[test]
    fn profile_validation_and_invalidation() {
        let db = crate::db::Db::memory().unwrap();
        let mut input: AgentModelInput = serde_json::from_value(serde_json::json!({
            "name":"Demo","provider":"kimi","baseUrl":"https://example.test","modelId":"demo"
        }))
        .unwrap();
        input.profile.auth_mode = "invalid".into();
        assert!(db.save_agent_model(input.clone()).is_err());
        input.profile.auth_mode = "bearer".into();
        input.profile.endpoint_tier = "invalid".into();
        assert!(db.save_agent_model(input.clone()).is_err());
        input.profile.endpoint_tier = "custom_gateway".into();
        input.profile.aliases.haiku = "bad id".into();
        assert!(db.save_agent_model(input.clone()).is_err());
        input.profile.aliases.haiku = "fast\u{0001}mode".into();
        assert!(db.save_agent_model(input.clone()).is_err());
        input.profile.aliases.haiku = "  fast  ".into();
        let saved = db.save_agent_model(input.clone()).unwrap();
        assert_eq!(saved.profile.aliases.haiku, "fast");
        assert_eq!(db.conversation_agent_model_id("missing").unwrap(), None);
        let id = saved.id;
        input.id = Some(id.clone());
        for i in 0..2 {
            db.conn
                .execute("UPDATE agent_models SET verified_at='old'", [])
                .unwrap();
            if i == 0 {
                input.profile.auth_mode = "x-api-key".into()
            } else {
                input.base_url = "https://example.org".into()
            }
            let entry = db.save_agent_model(input.clone()).unwrap();
            assert!(!entry.verified);
            assert!(db
                .conn
                .query_row("SELECT verified_at IS NULL FROM agent_models", [], |r| r
                    .get::<_, bool>(
                    0
                ))
                .unwrap());
        }
    }

    #[test]
    fn official_claude_injects_only_explicit_slots() {
        let db = crate::db::Db::memory().unwrap();
        let input = serde_json::from_value(serde_json::json!({
            "name":"Claude","provider":"claude","baseUrl":"","modelId":"sonnet",
            "aliases":{"haiku":"claude-haiku-test","subagent":"claude-sonnet-test"}
        }))
        .unwrap();
        let entry = db.save_agent_model(input).unwrap();
        let mut model = db.resolve_runtime_model(&entry.id).unwrap();
        let slot_env = |model: &RuntimeModel| {
            crate::claude_sdk::config_env("test", model, None)
                .unwrap()
                .into_iter()
                .map(|(key, value)| (key.into_string().unwrap(), value.into_string().unwrap()))
                .filter(|(key, _)| {
                    key.starts_with("ANTHROPIC_DEFAULT_")
                        || matches!(
                            key.as_str(),
                            "ANTHROPIC_MODEL"
                                | "ANTHROPIC_SMALL_FAST_MODEL"
                                | "CLAUDE_CODE_SUBAGENT_MODEL"
                        )
                })
                .collect::<std::collections::HashMap<_, _>>()
        };
        let env = slot_env(&model);
        assert_eq!(env.len(), 2);
        assert_eq!(env["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "claude-haiku-test");
        assert_eq!(env["CLAUDE_CODE_SUBAGENT_MODEL"], "claude-sonnet-test");

        model.profile.aliases.opus = "custom-opus".into();
        model.profile.aliases.sonnet = "custom-sonnet".into();
        model.profile.aliases.small_fast = "custom-small".into();
        let env = slot_env(&model);
        assert_eq!(env.len(), 5);
        assert_eq!(env["ANTHROPIC_DEFAULT_OPUS_MODEL"], "custom-opus");
        assert_eq!(env["ANTHROPIC_DEFAULT_SONNET_MODEL"], "custom-sonnet");
        assert_eq!(env["ANTHROPIC_SMALL_FAST_MODEL"], "custom-small");
    }

    #[test]
    fn auth_and_direct_slots_are_exclusive() {
        let db = crate::db::Db::memory().unwrap();
        for provider in ["deepseek", "openrouter", "custom"] {
            let input=serde_json::from_value(serde_json::json!({
                "name":"Demo","provider":provider,"baseUrl":"http://127.0.0.1:9876","modelId":"main",
                "aliases":{"haiku":"deepseek-chat"}
            })).unwrap();
            let mut model = db
                .resolve_runtime_model(&db.save_agent_model(input).unwrap().id)
                .unwrap();
            let env: std::collections::HashMap<_, _> =
                crate::claude_sdk::config_env("test", &model, None)
                    .unwrap()
                    .into_iter()
                    .map(|(k, v)| (k.into_string().unwrap(), v.into_string().unwrap()))
                    .collect();
            for key in [
                "ANTHROPIC_MODEL",
                "ANTHROPIC_DEFAULT_OPUS_MODEL",
                "ANTHROPIC_DEFAULT_SONNET_MODEL",
                "ANTHROPIC_DEFAULT_FABLE_MODEL",
                "CLAUDE_CODE_SUBAGENT_MODEL",
            ] {
                assert_eq!(env[key], "main");
            }
            assert_eq!(env["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "deepseek-chat");
            assert_eq!(env["ANTHROPIC_SMALL_FAST_MODEL"], "deepseek-chat");
            assert!(env["NO_PROXY"].contains("127.0.0.1"));
            assert!(model.permits_wire_model("deepseek-chat"));
            assert!(!model.permits_wire_model("gpt-4o-random"));
            let req = |m: &RuntimeModel| {
                apply_upstream_auth(reqwest::Client::new().post(&m.base_url), m)
                    .build()
                    .unwrap()
            };
            model.api_key = "fixture".into();
            let r = req(&model);
            assert_eq!(r.headers()["x-api-key"], "fixture");
            assert!(!r.headers().contains_key("authorization"));
            model.profile.auth_mode = "bearer".into();
            let r = req(&model);
            assert_eq!(r.headers()["authorization"], "Bearer fixture");
            assert!(!r.headers().contains_key("x-api-key"));
            model.api_key.clear();
            assert!(!req(&model).headers().contains_key("authorization"));
        }
    }

    #[tokio::test]
    async fn probe_only_verifies_a_tool_call() {
        use axum::{routing::post, Json, Router};
        let app = Router::new().route(
            "/v1/messages",
            post(|Json(body): Json<serde_json::Value>| async move {
                assert!(body["tools"][0]["name"] == "hino_agent_test");
                if body["tool_choice"]["type"] != "auto" {
                    return (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({
                        "error": {"message": "Thinking mode does not support this tool_choice"}
                    })));
                }
                assert!(body["max_tokens"].as_u64().unwrap() >= 4096);
                assert!(body.get("thinking").is_none());
                (axum::http::StatusCode::OK, Json(serde_json::json!({
                    "content": [{"type": "tool_use", "id": "toolu_test", "name": "hino_agent_test", "input": {}}]
                })))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let model = RuntimeModel {
            provider: "custom".into(),
            profile: Default::default(),
            latest_verification: None,
            entry_id: "fixture".into(),
            name: "Fixture".into(),
            magpie: None,
            base_url: format!("http://{address}"),
            model: "test-model".into(),
            api_key: "unit-test-key".into(),
        };
        let (_, call) = matrix::probe(&model).await.unwrap();
        assert_eq!(call, "toolu_test");
    }
}
