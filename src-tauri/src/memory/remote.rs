use super::{
    store::{digest, encode},
    ExecutionInput,
};
use crate::{
    db::Db,
    models::{id, Endpoint},
};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

pub(crate) const GRANT_LIFETIME_SECS: i64 = 30 * 24 * 60 * 60;
pub(crate) const CONSENT_REQUIRED: &str = "authorization_required";
pub(crate) const PROTECTED_PAYLOAD: &str = "protected_payload";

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

impl super::MemoryStore<'_> {
    pub(crate) fn memory_allowed_for_remote(
        &self,
        scope: &super::BotScope,
        id: &str,
    ) -> super::Result<bool> {
        let item = self.inspect(scope, id)?;
        let restrictions = self.restrictions(scope)?;
        let sources = self.qualified_sources(scope, &item, &restrictions)?;
        Ok(!contains_credential(&item.content)
            && !item.topic_key.as_deref().is_some_and(contains_credential)
            && !sources.is_empty()
            && sources
                .iter()
                .all(|source| match source.source_kind.as_str() {
                    "manual" => true,
                    "message" => self
                        .raw_message(scope, &source.source_ref)
                        .is_ok_and(|message| !contains_credential(&message.content)),
                    _ => false,
                }))
    }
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

pub(crate) struct OrganizerPermit {
    pub(crate) route_digest: String,
    pub(crate) grant: MemoryRemoteGrant,
    pub(crate) authorized_from: i64,
}

impl Db {
    pub(crate) fn organizer_route_for(
        &self,
        model: &str,
        endpoint: &Endpoint,
    ) -> Result<RemoteRoute, String> {
        self.openai_memory_route("openai_compatible_organizer", model, endpoint)
    }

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

    fn chat_memory_route(&self, model: &str) -> Result<(String, RemoteRoute, String), String> {
        if model == crate::claude::MODEL {
            let selected = self.active_agent_model()?;
            let endpoint = if selected.base_url.is_empty() {
                "https://api.anthropic.com"
            } else {
                selected.base_url.as_str()
            };
            let provider = selected.magpie.as_ref().map_or_else(
                || "anthropic".to_string(),
                |binding| format!("magpie:{}", binding.revision),
            );
            let mut route = RemoteRoute::new(&provider, endpoint, &selected.model)?;
            let key_blob: Vec<u8> = self
                .conn
                .query_row(
                    "SELECT key_blob FROM agent_models WHERE id=?",
                    [&selected.entry_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            route.bind_account(&selected.entry_id, &key_blob);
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
    ) -> Result<RemoteChatPolicy, String> {
        let (id, route, _) = self.chat_memory_route(model)?;
        let attachment_history = if !super::LEGACY_MEMORY_ENABLED && model == crate::claude::MODEL {
            conversation.map(|conv| self.conversation_has_attachment_sources(conv)).transpose()?.unwrap_or(false)
        } else {
            false
        };
        let grant = if super::LEGACY_MEMORY_ENABLED || attachment_history {
            self.find_memory_remote_grant(bot, "chat_context", model, &id, &route)?
        } else {
            None
        };
        Ok(RemoteChatPolicy {
            route_digest: route.digest,
            grant,
        })
    }

    pub fn memory_chat_authorization(
        &self,
        bot: &str,
        model: &str,
    ) -> Result<RemoteChatAuthorization, String> {
        self.memory_store().scope(bot).map_err(|e| e.to_string())?;
        let (id, route, label) = self.chat_memory_route(model)?;
        let current = self.find_memory_remote_grant(bot, "chat_context", model, &id, &route)?;
        Ok(RemoteChatAuthorization {
            confirmation: route.digest,
            recipient: route.recipient,
            model_label: label,
            expires_at: current.map(|grant| grant.expires_at),
        })
    }

    pub fn memory_organizer_authorization(
        &self,
        bot: &str,
        model: &str,
    ) -> Result<RemoteChatAuthorization, String> {
        self.memory_store().scope(bot).map_err(|e| e.to_string())?;
        let endpoint = self.chat_endpoint(model)?;
        let route = self.organizer_route_for(model, &endpoint)?;
        let current = self.find_memory_remote_grant(bot, "live", "", model, &route)?;
        Ok(RemoteChatAuthorization {
            confirmation: route.digest,
            recipient: route.recipient,
            model_label: endpoint.label,
            expires_at: current.map(|grant| grant.expires_at),
        })
    }

    pub fn revoke_memory_organizer_authorization(
        &self,
        bot: &str,
        lane: &str,
    ) -> Result<(), String> {
        self.memory_store().scope(bot).map_err(|e| e.to_string())?;
        if !matches!(lane, "live" | "backfill") {
            return Err("整理授权范围无效。".into());
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE memory_remote_grants SET revoked_at=max(approved_at,?3)
             WHERE bot_id=?1 AND purpose=?2 AND revoked_at IS NULL",
            params![bot, lane, chrono::Utc::now().timestamp()],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE memory_jobs SET status='paused',error_code=?3,lease_owner=NULL,lease_until=NULL
             WHERE bot_id=?1 AND lane=?2 AND status IN ('pending','running','retry_wait')",
            params![bot, lane, CONSENT_REQUIRED],
        )
        .map_err(|e| e.to_string())?;
        if lane == "live" {
            tx.execute(
                "UPDATE memory_settings SET enabled=0,revision=revision+1 WHERE bot_id=?",
                [bot],
            )
            .map_err(|e| e.to_string())?;
        } else {
            tx.execute(
                "UPDATE memory_settings SET backfill_enabled=0,revision=revision+1 WHERE bot_id=?",
                [bot],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn set_memory_chat_authorization(
        &self,
        bot: &str,
        model: &str,
        confirmation: Option<&str>,
    ) -> Result<bool, String> {
        self.memory_store().scope(bot).map_err(|e| e.to_string())?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let changed = if let Some(confirmation) = confirmation {
            let (id, route, _) = self.chat_memory_route(model)?;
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

    pub(crate) fn organizer_after_seq(
        &self,
        bot: &str,
        model: &str,
    ) -> Result<Option<i64>, String> {
        let Ok(route) = self
            .chat_endpoint(model)
            .and_then(|endpoint| self.organizer_route_for(model, &endpoint))
        else {
            return Ok(None);
        };
        Ok(self
            .find_memory_remote_grant(bot, "live", "", model, &route)?
            .and_then(|g| g.live_after_seq))
    }

    pub(crate) fn organizer_permit(
        &self,
        input: &ExecutionInput,
        endpoint: &Endpoint,
    ) -> Result<OrganizerPermit, String> {
        let configured = self.chat_endpoint(&input.model_entry_id)?;
        let route = self.organizer_route_for(&input.model_entry_id, &configured)?;
        if endpoint.url != configured.url
            || endpoint.model != configured.model
            || endpoint.key != configured.key
        {
            return Err(CONSENT_REQUIRED.into());
        }
        let (lane, consent): (String, Option<String>) = self
            .conn
            .query_row(
                "SELECT lane,consent_id FROM memory_jobs WHERE job_id=? AND bot_id=?",
                params![input.job_id, input.bot_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        let scope_key = match (lane.as_str(), consent.as_deref()) {
            ("live", None) => "",
            ("backfill", Some(scope_key)) => scope_key,
            _ => return Err(CONSENT_REQUIRED.into()),
        };
        let grant = self
            .find_memory_remote_grant(
                &input.bot_id,
                &lane,
                scope_key,
                &input.model_entry_id,
                &route,
            )?
            .ok_or(CONSENT_REQUIRED)?;
        let from = match grant.live_after_seq {
            Some(from) if lane == "live" => from,
            None if lane == "backfill" => self
                .conn
                .query_row(
                    "SELECT from_seq FROM memory_backfill_consent
                     WHERE consent_id=?1 AND bot_id=?2 AND conversation_id=?3 AND to_seq>=?4",
                    params![scope_key, input.bot_id, input.conversation_id, input.to_seq],
                    |r| r.get::<_, i64>(0),
                )
                .optional()
                .map_err(|e| e.to_string())?
                .ok_or(CONSENT_REQUIRED)?,
            _ => return Err(CONSENT_REQUIRED.into()),
        };
        if input.from_seq < from
            || input
                .sources
                .iter()
                .any(|source| source.seq <= input.from_seq || source.seq > input.to_seq)
        {
            return Err(CONSENT_REQUIRED.into());
        }
        Ok(OrganizerPermit {
            route_digest: route.digest,
            grant,
            authorized_from: from,
        })
    }

    pub(crate) fn organizer_disclosure(
        &self,
        input: &ExecutionInput,
        permit: &OrganizerPermit,
    ) -> Result<ExecutionInput, String> {
        let mut outgoing = input.clone();
        outgoing.messages.clear();
        outgoing.candidates.clear();
        let store = self.memory_store();
        let scope = store.scope(&input.bot_id).map_err(|e| e.to_string())?;
        let restrictions = store.restrictions(&scope).map_err(|e| e.to_string())?;
        let conversation =
            (permit.grant.purpose == "backfill").then_some(input.conversation_id.as_str());
        let mut read = self.conn.prepare(
            "SELECT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id
             WHERE m.id=?1 AND c.bot_id=?2 AND m.seq>?3 AND m.seq<=?4
               AND (?5 IS NULL OR m.conversation_id=?5)
               AND (m.role='user' OR (m.role='assistant'
                  AND EXISTS(SELECT 1 FROM source_dependency_edges l WHERE l.bot_id=?2 AND l.derived_ref=m.id)
                  AND NOT EXISTS(SELECT 1 FROM source_dependency_edges l WHERE l.bot_id=?2 AND l.derived_ref=m.id
                    AND (l.kind<>'message' OR NOT EXISTS(
                      SELECT 1 FROM messages u WHERE u.id=l.source_ref AND u.conversation_id=m.conversation_id
                        AND u.turn_id=m.turn_id AND u.role='user' AND u.seq>?3 AND u.seq<=?4))))))",
        ).map_err(|e| e.to_string())?;
        let mut within_scope = |source: &str| {
            read.query_row(
                params![
                    source,
                    input.bot_id,
                    permit.authorized_from,
                    input.to_seq,
                    conversation
                ],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|e| e.to_string())
        };
        for message in &input.messages {
            if !within_scope(&message.source.id)? {
                continue;
            }
            if contains_credential(&message.content) {
                if message.source.role == "user" {
                    return Err(PROTECTED_PAYLOAD.into());
                }
                continue;
            }
            outgoing.messages.push(message.clone());
        }
        for candidate in &input.candidates {
            if contains_credential(&candidate.content)
                || candidate
                    .topic_key
                    .as_deref()
                    .is_some_and(contains_credential)
            {
                continue;
            }
            let sources = store
                .qualified_sources(&scope, candidate, &restrictions)
                .map_err(|e| e.to_string())?;
            let mut qualified = !sources.is_empty();
            for source in sources {
                if source.source_kind != "message"
                    || !within_scope(&source.source_ref)?
                    || !store
                        .raw_message(&scope, &source.source_ref)
                        .is_ok_and(|m| !contains_credential(&m.content))
                {
                    qualified = false;
                    break;
                }
            }
            if qualified {
                outgoing.candidates.push(candidate.clone());
            }
        }
        Ok(outgoing)
    }
}
