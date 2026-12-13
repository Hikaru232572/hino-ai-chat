use super::{
    store::{digest, encode},
};
use crate::{
    db::Db,
    models::{id, Endpoint},
};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

pub(crate) const GRANT_LIFETIME_SECS: i64 = 30 * 24 * 60 * 60;
pub(crate) fn contains_credential(text: &str) -> bool {
    text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----")
        || text.lines().any(|line| {
            let Some((field, value)) = line.trim().split_once([':', '=']) else {
                return false;
            };
            let field = field.trim().trim_matches(['"', '\'']).to_ascii_uppercase();
            let value = value.trim().trim_matches(['"', '\'', ',']);
            if value.is_empty() {
                return false;
            }
            (field == "AUTHORIZATION"
                && ["bearer ", "basic "]
                    .iter()
                    .any(|prefix| value.to_ascii_lowercase().starts_with(prefix)))
                || matches!(
                    field.as_str(),
                    "X-API-KEY" | "API_KEY" | "ACCESS_TOKEN" | "CLIENT_SECRET" | "PASSWORD"
                )
                || field.ends_with("_API_KEY")
                || field.ends_with("_ACCESS_TOKEN")
                || field.ends_with("_CLIENT_SECRET")
        })
}

pub(crate) struct RemoteRoute {
    pub(crate) digest: String,
    pub(crate) recipient: String,
}

impl RemoteRoute {
    pub(crate) fn new(provider: &str, endpoint: &str, model: &str) -> Result<Self, String> {
        let url = url::Url::parse(endpoint).map_err(|_| "无效的远程接收端。")?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err("无效的远程接收端。".into());
        }
        Ok(Self {
            digest: digest(&encode(&(provider, url.as_str(), model)).map_err(|e| e.to_string())?),
            recipient: url.origin().ascii_serialization(),
        })
    }

    fn bind_account(&mut self, model_entry: &str, key_blob: &[u8]) {
        let cipher_digest = format!("{:x}", Sha256::digest(key_blob));
        self.digest = digest(&format!("{}\0{model_entry}\0{cipher_digest}", self.digest));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MemoryRemoteGrant {
    pub(crate) id: String,
    pub(crate) purpose: String,
    pub(crate) scope_key: String,
    pub(crate) recipient: String,
    pub(crate) approved_at: i64,
    pub(crate) expires_at: i64,
    pub(crate) live_after_seq: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteChatPolicy {
    pub(crate) hino_core: bool,
    pub(crate) route_digest: String,
    pub(crate) grant: Option<MemoryRemoteGrant>,
}

#[derive(serde::Serialize)]
pub struct RemoteChatAuthorization {
    pub recipient: String,
    pub model_label: String,
    pub confirmation: String,
    pub expires_at: Option<i64>,
}

impl Db {
    fn openai_memory_route(
        &self,
        purpose: &str,
        model: &str,
        endpoint: &Endpoint,
    ) -> Result<RemoteRoute, String> {
        let key_blob: Vec<u8> = self.conn.query_row(
            "SELECT p.key_blob FROM models m JOIN providers p ON p.id=m.provider_id WHERE m.id=?",
            [model], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        let mut route = RemoteRoute::new(purpose, &endpoint.url, &endpoint.model)?;
        route.bind_account(model, &key_blob);
        Ok(route)
    }

    fn chat_memory_route(&self, model: &str, conversation: Option<&str>, hino_core: bool) -> Result<(String, RemoteRoute, String), String> {
        if model == crate::claude::MODEL {
            let selected = match conversation {
                Some(id) if hino_core => self.resolve_hino_core_model(id)?,
                Some(id) => self.conversation_agent_model(id)?,
                None => self.active_agent_model()?,
            };
            // A route is bound to the same provider account and protocol whether
            // it is driven by the SDK or by the companion transport.
            let endpoint = if selected.base_url.is_empty() {
                "https://api.anthropic.com".into()
            } else {
                selected.base_url.clone()
            };
            let provider = selected.magpie.as_ref().map_or_else(
                || "anthropic".to_string(),
                |binding| format!("magpie:{}", binding.revision),
            );
            let mut route = RemoteRoute::new(&provider, &endpoint, &selected.model)?;
            let key_blob: Vec<u8> = self
                .conn
                .query_row(
                    "SELECT key_blob FROM agent_models WHERE id=?",
                    [&selected.entry_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            route.bind_account(&selected.entry_id, &key_blob);
            // A grant for one recipient must not authorize newly added auxiliary models.
            let profile = &selected.profile;
            if profile.aliases.slots().iter().any(|s| !s.is_empty())
                || profile.endpoint_tier == "openai_experimental" || profile.auth_mode != "x-api-key"
            {
                route.digest = digest(&encode(&(&route.digest, &profile.endpoint_tier,
                    &profile.auth_mode, &profile.aliases)).map_err(|e| e.to_string())?);
            }
            let label = if selected.model == "opusplan" {
                format!("{}（opusplan：Opus / Sonnet）", selected.name)
            } else {
                format!("{}（{}）", selected.name, selected.model)
            };
            return Ok((selected.entry_id, route, label));
        }
        let endpoint = self.chat_endpoint(model)?;
        let route = self.openai_memory_route("openai_compatible_chat", model, &endpoint)?;
        Ok((model.to_owned(), route, endpoint.label))
    }

    pub(crate) fn remote_chat_policy(
        &self,
        bot: &str,
        model: &str,
        conversation: Option<&str>,
        has_current_attachments: bool,
        hino_core: bool,
    ) -> Result<RemoteChatPolicy, String> {
        let (id, route, _) = self.chat_memory_route(model, conversation, hino_core)?;
        let attachment_history = if model == crate::claude::MODEL {
            has_current_attachments || conversation.map(|conv| self.conversation_has_attachment_sources(conv)).transpose()?.unwrap_or(false)
        } else {
            false
        };
        let grant = if attachment_history {
            self.find_memory_remote_grant(bot, "chat_context", model, &id, &route)?
        } else {
            None
        };
        Ok(RemoteChatPolicy {
            hino_core,
            route_digest: route.digest,
            grant,
        })
    }

    pub fn memory_chat_authorization(
        &self,
        bot: &str,
        model: &str,
    ) -> Result<RemoteChatAuthorization, String> {
        self.chat_authorization_for(bot, model, None)
    }

    pub(crate) fn chat_authorization_for(&self, bot: &str, model: &str, conversation: Option<&str>) -> Result<RemoteChatAuthorization, String> {
        self.memory_store().scope(bot).map_err(|e| e.to_string())?;
        let (id, route, label) = self.chat_memory_route(model, conversation, false)?;
        let current = self.find_memory_remote_grant(bot, "chat_context", model, &id, &route)?;
        Ok(RemoteChatAuthorization {
            confirmation: route.digest,
            recipient: route.recipient,
            model_label: label,
            expires_at: current.map(|grant| grant.expires_at),
        })
    }

    pub fn set_memory_chat_authorization(
        &self,
        bot: &str,
        model: &str,
        confirmation: Option<&str>,
    ) -> Result<bool, String> {
        self.set_chat_authorization_for(bot, model, confirmation, None)
    }

    pub(crate) fn set_chat_authorization_for(
        &self, bot: &str, model: &str, confirmation: Option<&str>, conversation: Option<&str>,
    ) -> Result<bool, String> {
        self.memory_store().scope(bot).map_err(|e| e.to_string())?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let changed = if let Some(confirmation) = confirmation {
            let (id, route, _) = self.chat_memory_route(model, conversation, false)?;
            if confirmation != route.digest {
                return Err("接收方已变化，请重新查看并确认。".into());
            }
            self.grant_memory_remote(bot, "chat_context", model, &id, &route, None)?
        } else {
            self.revoke_memory_remote_grant(bot, "chat_context", model)?
        };
        if changed && model == crate::claude::MODEL {
            tx.execute(
                "UPDATE agent_contexts SET pending_cleanup=1 WHERE bot_id=?",
                [bot],
            )
            .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM agent_sessions WHERE bot_id=?", [bot])
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }

    pub(crate) fn find_memory_remote_grant(
        &self,
        bot: &str,
        purpose: &str,
        scope_key: &str,
        model: &str,
        route: &RemoteRoute,
    ) -> Result<Option<MemoryRemoteGrant>, String> {
        let now = chrono::Utc::now().timestamp();
        self.conn
            .query_row(
                "SELECT id,purpose,scope_key,recipient,approved_at,expires_at,live_after_seq
             FROM memory_remote_grants WHERE bot_id=?1 AND purpose=?2 AND scope_key=?3
               AND model_entry_id=?4 AND route_digest=?5 AND revoked_at IS NULL
               AND approved_at<=?6 AND ?6<expires_at",
                params![bot, purpose, scope_key, model, route.digest, now],
                |r| {
                    Ok(MemoryRemoteGrant {
                        id: r.get(0)?,
                        purpose: r.get(1)?,
                        scope_key: r.get(2)?,
                        recipient: r.get(3)?,
                        approved_at: r.get(4)?,
                        expires_at: r.get(5)?,
                        live_after_seq: r.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub(crate) fn revoke_memory_remote_grant(
        &self,
        bot: &str,
        purpose: &str,
        scope_key: &str,
    ) -> Result<bool, String> {
        let changed = self
            .conn
            .execute(
                "UPDATE memory_remote_grants SET revoked_at=max(approved_at,?4)
             WHERE bot_id=?1 AND purpose=?2 AND scope_key=?3 AND revoked_at IS NULL",
                params![bot, purpose, scope_key, chrono::Utc::now().timestamp()],
            )
            .map_err(|e| e.to_string())?;
        Ok(changed != 0)
    }

    // The caller holds the authorization transaction. Existing approvals never
    // silently move to a different recipient or gain additional history.
    pub(crate) fn grant_memory_remote(
        &self,
        bot: &str,
        purpose: &str,
        scope_key: &str,
        model: &str,
        route: &RemoteRoute,
        live_after_seq: Option<i64>,
    ) -> Result<bool, String> {
        if self
            .find_memory_remote_grant(bot, purpose, scope_key, model, route)?
            .is_some()
        {
            return Ok(false);
        }
        self.revoke_memory_remote_grant(bot, purpose, scope_key)?;
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO memory_remote_grants(id,bot_id,purpose,scope_key,model_entry_id,route_digest,recipient,live_after_seq,approved_at,expires_at)
             VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![id(),bot,purpose,scope_key,model,route.digest,route.recipient,live_after_seq,now,now + GRANT_LIFETIME_SECS],
        ).map_err(|e| e.to_string())?;
        Ok(true)
    }
}
