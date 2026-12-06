//! Stage 3 global Agent model storage and the user-triggered connection probe.
//!
//! Key material is protected with Hino's existing DPAPI wrapper and is only
//! unsealed for a turn or a probe started by the user, never logged or returned.
use crate::{api::normalize_base, models::*, secrets};
use rusqlite::{params, OptionalExtension};

pub(crate) const KEYLESS_AGENT_PLACEHOLDER: &str = "hino-local-no-key";

pub struct RuntimeModel {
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
    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.entry_id == other.entry_id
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
        "ollama" => Ok("ollama"),
        "custom" => Ok("custom"),
        _ => Err("请选择支持的模型提供方。".into()),
    }
}

fn base_url(provider: &str, value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        // Only the official Claude endpoint may rely on the SDK default.
        return if provider == "claude" {
            Ok(String::new())
        } else {
            Err("请填写 Anthropic 兼容的 Base URL。".into())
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
        self.conn.query_row(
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
        ).map_err(model_error)
    }

    pub fn agent_models(&self) -> Result<Vec<AgentModelEntry>, String> {
        let active = self.setting("agent_model_id")?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id,name,provider,base_url,model_id,length(key_blob)>0,verified_at IS NOT NULL,updated_at,effort FROM agent_models ORDER BY created_at,rowid",
            )
            .map_err(model_error)?;
        let rows = stmt
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let base_url: String = r.get(3)?;
                let agent_compatible = !crate::native::is_native_url(&base_url);
                Ok(AgentModelEntry {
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
        Ok(rows)
    }

    pub fn save_agent_model(&self, input: AgentModelInput) -> Result<AgentModelEntry, String> {
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err("请填写 1–80 字的模型名称，不含换行或控制字符。".into());
        }
        let provider = provider(&input.provider)?;
        let base = base_url(provider, &input.base_url)?;
        let model = model_id(&input.model_id)?;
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
            let same = old_provider == provider && old_base == base && old_model == model;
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
        // The first configured model becomes active so chat can start without a
        // second manual step; later models still require an explicit choice.
        if crate::native::is_native_url(&base) {
            tx.execute("DELETE FROM settings WHERE key='agent_model_id' AND value=?", [&id])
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
        let (provider, base_url): (String, String) = self.conn
            .query_row("SELECT provider,base_url FROM agent_models WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?)))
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

    pub fn active_agent_model(&self) -> Result<RuntimeModel, String> {
        let id = self
            .setting("agent_model_id")?
            .ok_or("尚未设置全局 Agent 模型，请到设置中配置并设为当前模型。")?;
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
            .query_row(
                "SELECT model_id FROM agent_models WHERE id=?",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(model_error)
    }

    pub fn agent_model_config(&self, id: &str) -> Result<RuntimeModel, String> {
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
            (config.agent_key(&base_url)?, Some(MagpieBinding { revision: config.revision, effort }))
        } else if blob.is_empty() {
            (String::new(), None)
        } else {
            (secrets::unprotect(&blob)?, None)
        };
        Ok(RuntimeModel {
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

fn redact(text: &str, key: &str) -> String {
    if key.is_empty() {
        text.to_string()
    } else {
        text.replace(key, "<redacted>")
    }
}

/// One minimal Anthropic Messages request. A successful tool_use is the only
/// result that marks the model verified; a plain text reply stays unverified.
pub(crate) async fn probe(model: &RuntimeModel) -> Result<String, String> {
    let url = messages_url(&model.base_url)?;
    let mut request = reqwest::Client::new()
        .post(&url)
        .timeout(std::time::Duration::from_secs(60))
        .header("anthropic-version", "2023-06-01")
        .json(&serde_json::json!({
            "model": model.model,
            "max_tokens": 4096,
            "messages": [{"role":"user","content":"Call the hino_agent_test tool now, without arguments."}],
            "tools": [{
                "name": "hino_agent_test",
                "description": "Connectivity probe. Call this tool immediately.",
                "input_schema": {"type": "object", "properties": {}, "required": []}
            }],
            "tool_choice": {"type": "auto"}
        }));
    if !model.api_key.is_empty() {
        request = request.header("x-api-key", &model.api_key);
    }
    let response = request.send().await.map_err(|e| {
        if e.is_timeout() {
            "连接超时，请检查模型端点与网络。".to_string()
        } else if e.is_connect() {
            "无法连接模型端点，请检查 Base URL 与网络代理。".to_string()
        } else {
            "连接请求失败，请检查端点配置。".to_string()
        }
    })?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|_| "无法读取模型端点响应。".to_string())?;
    let value: serde_json::Value = serde_json::from_str(&body)
        .map_err(|_| format!("模型端点返回了非 JSON 响应（HTTP {status}）。"))?;
    if !status.is_success() {
        let detail = value
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .unwrap_or("端点拒绝了测试请求。");
        return Err(format!(
            "连接测试失败（HTTP {status}）：{}",
            redact(detail, &model.api_key)
        ));
    }
    let content = value
        .get("content")
        .and_then(|v| v.as_array())
        .ok_or("模型端点没有返回消息内容。")?;
    if content
        .iter()
        .any(|block| block["type"] == "tool_use" && block["name"] == "hino_agent_test")
    {
        return Ok("连接成功，模型已完成一次工具调用。".into());
    }
    let text = content
        .iter()
        .filter_map(|block| block["text"].as_str())
        .collect::<String>();
    if text.is_empty() {
        Err("连接测试未返回工具调用或文本，模型未被标记为已验证。".into())
    } else {
        Err(format!(
            "端点已连通但未返回工具调用，未标记验证：{}",
            redact(text.trim(), &model.api_key)
        ))
    }
}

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
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let model = RuntimeModel {
            entry_id: "fixture".into(),
            name: "Fixture".into(),
            magpie: None,
            base_url: format!("http://{address}"),
            model: "test-model".into(),
            api_key: "unit-test-key".into(),
        };
        let note = probe(&model).await.unwrap();
        assert!(note.contains("工具调用"), "{note}");
    }
}
