use super::remote::MemoryRemoteGrant;
use crate::db::Db;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

pub(crate) struct DeliverySource<'a> {
    pub(crate) kind: &'static str,
    pub(crate) id: &'a str,
    pub(crate) revision: i64,
    pub(crate) byte_from: usize,
    pub(crate) byte_to: usize,
}

pub(crate) struct Delivery<'a> {
    pub(crate) id: &'a str,
    pub(crate) bot: &'a str,
    pub(crate) grant: &'a MemoryRemoteGrant,
    pub(crate) job_or_turn: &'a str,
    pub(crate) transport: &'static str,
    pub(crate) payload: &'a [u8],
    pub(crate) sources: &'a [DeliverySource<'a>],
}

pub(super) fn hmac(key: &[u8], data: &[u8]) -> String {
    let mut block = [0_u8; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(data);
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    format!("{:x}", outer.finalize())
}

impl Db {
    pub(crate) fn record_chat_delivery(
        &self,
        prepared: &crate::context::PreparedContext,
        request_id: &str,
        transport: &'static str,
        payload: &[u8],
    ) -> Result<Option<String>, String> {
        let Some(grant) = prepared
            .remote
            .as_ref()
            .and_then(|policy| policy.grant.as_ref())
        else {
            return Ok(None);
        };
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let mut sources = Vec::with_capacity(prepared.sources.len());
        for source in &prepared.sources {
            let (kind, start) = if let Some(excerpt) = &source.history {
                (
                    "message",
                    self.memory_excerpt_byte_start(
                        prepared.scope.id(),
                        &source.id,
                        excerpt.char_offset,
                    )?,
                )
            } else if source.kind == "message" {
                ("message", 0)
            } else {
                ("memory", 0)
            };
            sources.push(DeliverySource {
                kind,
                id: &source.id,
                revision: source.revision,
                byte_from: start,
                byte_to: start + source.message.content.len(),
            });
        }
        let id = crate::models::id();
        self.record_memory_delivery(Delivery {
            id: &id,
            bot: prepared.scope.id(),
            grant,
            job_or_turn: request_id,
            transport,
            payload,
            sources: &sources,
        })?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Some(id))
    }

    pub(crate) fn memory_excerpt_byte_start(
        &self,
        bot: &str,
        message: &str,
        offset: i64,
    ) -> Result<usize, String> {
        let bytes: i64 = self
            .conn
            .query_row(
                "SELECT length(CAST(substr(m.content,1,?1) AS BLOB)) FROM messages m
             JOIN conversations c ON c.id=m.conversation_id WHERE m.id=?2 AND c.bot_id=?3",
                params![offset, message, bot],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        usize::try_from(bytes).map_err(|_| "远程引用位置无效。".into())
    }

    pub(crate) fn record_memory_tool_delivery(
        &self,
        prepared: &crate::context::PreparedContext,
        request_id: &str,
        value: &serde_json::Value,
    ) -> Result<Option<String>, String> {
        let mut sources = Vec::new();
        for (kind, key, id_field, content_field) in [
            ("memory", "memories", "id", "content"),
            ("message", "history", "message_id", "text"),
        ] {
            let records = value[key].as_array().ok_or("无效的记忆工具出站结果。")?;
            for item in records {
                let id = item[id_field].as_str().ok_or("无效的记忆工具来源。")?;
                let revision = item["revision"].as_i64().ok_or("无效的记忆工具版本。")?;
                let content = item[content_field].as_str().ok_or("无效的记忆工具内容。")?;
                let from = if kind == "message" {
                    let offset = item["char_offset"].as_i64().ok_or("无效的记忆工具片段。")?;
                    self.memory_excerpt_byte_start(prepared.scope.id(), id, offset)?
                } else {
                    0
                };
                sources.push(DeliverySource {
                    kind,
                    id,
                    revision,
                    byte_from: from,
                    byte_to: from + content.len(),
                });
            }
        }
        if sources.is_empty() {
            return Ok(None);
        }
        let grant = prepared
            .remote
            .as_ref()
            .and_then(|policy| policy.grant.as_ref())
            .ok_or("此回合没有记忆工具出站授权。")?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        let id = crate::models::id();
        self.record_memory_delivery(Delivery {
            id: &id,
            bot: prepared.scope.id(),
            grant,
            job_or_turn: request_id,
            transport: "agent_memory_tool",
            payload: &bytes,
            sources: &sources,
        })?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Some(id))
    }

    fn memory_remote_audit_key(&self) -> Result<[u8; 32], String> {
        let existing = self
            .conn
            .query_row(
                "SELECT protected_key FROM memory_remote_audit_key WHERE id=1",
                [],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(bytes) = existing {
            let key = crate::secrets::unprotect(&bytes)?;
            return serde_json::from_str(&key).map_err(|_| "远程记忆审计密钥无效。".into());
        }
        let mut key = [0; 32];
        for chunk in key.chunks_exact_mut(16) {
            chunk.copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        }
        let encoded = serde_json::to_string(&key).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT INTO memory_remote_audit_key(id,protected_key) VALUES(1,?)",
                [crate::secrets::protect(&encoded)?],
            )
            .map_err(|e| e.to_string())?;
        Ok(key)
    }

    // The caller's transaction includes the grant check and any budget charge.
    pub(crate) fn record_memory_delivery(&self, delivery: Delivery<'_>) -> Result<(), String> {
        let key = self.memory_remote_audit_key()?;
        let count = delivery.sources.len();
        self.conn.execute(
            "INSERT INTO memory_remote_deliveries(id,bot_id,grant_id,purpose,recipient,job_or_turn_id,
                attempt_number,approved_at,started_at,transport,payload_bytes,payload_mac,source_count,outcome)
             VALUES(?1,?2,?3,?4,?5,?6,
                (SELECT count(*)+1 FROM memory_remote_deliveries WHERE bot_id=?2 AND job_or_turn_id=?6 AND transport=?7),
                ?8,?9,?7,?10,?11,?12,'started')",
            params![delivery.id, delivery.bot, delivery.grant.id, delivery.grant.purpose,
                delivery.grant.recipient, delivery.job_or_turn, delivery.transport,
                delivery.grant.approved_at, chrono::Utc::now().timestamp_millis(),
                delivery.payload.len() as i64, hmac(&key, delivery.payload), count as i64],
        ).map_err(|e| e.to_string())?;
        let mut insert = self.conn.prepare(
            "INSERT OR IGNORE INTO memory_remote_delivery_sources(
                 delivery_id,bot_id,source_kind,source_ref,source_revision,byte_from,byte_to) VALUES(?,?,?,?,?,?,?)"
        ).map_err(|e| e.to_string())?;
        for source in delivery.sources {
            insert
                .execute(params![
                    delivery.id,
                    delivery.bot,
                    source.kind,
                    source.id,
                    source.revision,
                    source.byte_from as i64,
                    source.byte_to as i64
                ])
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub(crate) fn mark_memory_delivery(
        &self,
        id: &str,
        outcome: &str,
        provider_ack: Option<&[u8]>,
    ) -> Result<(), String> {
        let exists: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM memory_remote_deliveries WHERE id=?)",
                [id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists {
            return Ok(());
        }
        let ack = provider_ack
            .filter(|value| !value.is_empty() && value.len() <= 256)
            .map(|value| self.memory_remote_audit_key().map(|key| hmac(&key, value)))
            .transpose()?;
        self.conn.execute(
            "UPDATE memory_remote_deliveries SET outcome=?2,provider_ack_mac=coalesce(?3,provider_ack_mac) WHERE id=?1",
            params![id, outcome, ack],
        ).map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn payload_mac_matches_rfc_4231() {
        assert_eq!(
            super::hmac(&[0x0b; 20], b"Hi There"),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }
}
