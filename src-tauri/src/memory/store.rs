use super::{privacy::Restrictions, types::*};
use crate::models::{id, now};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub(crate) fn encode<T: Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|_| MemoryError::InvalidInput)
}
pub(crate) fn decode<T: DeserializeOwned>(v: &str) -> Result<T> {
    serde_json::from_str(v).map_err(|_| MemoryError::Database)
}
pub(crate) fn label<T: Serialize>(v: &T) -> Result<String> {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .ok_or(MemoryError::InvalidInput)
}
pub(crate) fn digest(v: &str) -> String {
    format!("{:x}", Sha256::digest(v.as_bytes()))
}
pub(crate) fn fingerprint(d: &MemoryDraft) -> Result<String> {
    Ok(digest(&encode(&(
        d.kind,
        d.content.trim(),
        d.epistemic,
        &d.occurred_start,
        &d.occurred_end,
        &d.valid_from,
        &d.valid_to,
    ))?))
}
pub(crate) fn valid_id(v: &str) -> Result<()> {
    if v.is_empty() || v.len() > 1024 || v.chars().any(char::is_control) {
        Err(MemoryError::InvalidInput)
    } else {
        Ok(())
    }
}

/// Borrowed synchronous repository; callers retain the existing Db mutex.
/// inspect is local-management-only; read_view is the filtered AI-material boundary.
pub struct MemoryStore<'a> {
    pub(crate) conn: &'a Connection,
}
impl<'a> MemoryStore<'a> {
    pub(crate) fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }
    pub fn scope(&self, bot: &str) -> Result<BotScope> {
        valid_id(bot)?;
        if !self
            .conn
            .query_row("SELECT EXISTS(SELECT 1 FROM bots WHERE id=?)", [bot], |r| {
                r.get::<_, bool>(0)
            })?
        {
            return Err(MemoryError::NotFound);
        }
        Ok(BotScope { id: bot.into() })
    }
    pub fn versions(&self, scope: &BotScope) -> Result<ExpectedVersions> {
        self.conn
            .query_row(
                "SELECT privacy_epoch,data_revision FROM bot_memory_state WHERE bot_id=?",
                [scope.id()],
                |r| {
                    Ok(ExpectedVersions {
                        privacy_epoch: r.get(0)?,
                        data_revision: r.get(1)?,
                    })
                },
            )
            .optional()?
            .ok_or(MemoryError::NotFound)
    }
    pub fn inspect(&self, scope: &BotScope, memory: &str) -> Result<MemoryItem> {
        self.versions(scope)?;
        let mut st=self.conn.prepare("SELECT id,bot_id,kind,content,status,epistemic,topic_key,revision,manual_lock,created_at,updated_at,occurred_start,occurred_end,time_precision,time_zone,valid_from,valid_to,origin,algorithm_version FROM memory_items WHERE bot_id=? AND id=?")?;
        let row = st
            .query_row(params![scope.id(), memory], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, bool>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, Option<String>>(11)?,
                    r.get::<_, Option<String>>(12)?,
                    r.get::<_, String>(13)?,
                    r.get::<_, Option<String>>(14)?,
                    r.get::<_, Option<String>>(15)?,
                    r.get::<_, Option<String>>(16)?,
                    r.get::<_, String>(17)?,
                    r.get::<_, String>(18)?,
                ))
            })
            .optional()?
            .ok_or(MemoryError::NotFound)?;
        Ok(MemoryItem {
            id: row.0,
            bot_id: row.1,
            kind: decode(&encode(&row.2)?)?,
            content: row.3,
            status: decode(&encode(&row.4)?)?,
            epistemic: decode(&encode(&row.5)?)?,
            topic_key: row.6,
            revision: row.7,
            manual_lock: row.8,
            created_at: row.9,
            updated_at: row.10,
            occurred_start: row.11,
            occurred_end: row.12,
            time_precision: row.13,
            time_zone: row.14,
            valid_from: row.15,
            valid_to: row.16,
            origin: row.17,
            algorithm_version: row.18,
        })
    }
    pub(crate) fn raw_message(&self, scope: &BotScope, mid: &str) -> Result<SourceMessage> {
        self.conn.query_row("SELECT m.id,m.conversation_id,m.role,m.content,coalesce(s.revision,1) FROM messages m JOIN conversations c ON c.id=m.conversation_id LEFT JOIN message_ai_state s ON s.message_id=m.id WHERE m.id=? AND c.bot_id=? AND m.status IN ('complete','stopped') AND length(m.content)>0 AND coalesce(s.ai_allowed,1)=1 AND coalesce(s.privacy_cancelled,0)=0 AND coalesce(s.origin,'chat')='chat'",params![mid,scope.id()],|r|Ok(SourceMessage{id:r.get(0)?,conversation_id:r.get(1)?,role:r.get(2)?,content:r.get(3)?,revision:r.get(4)?})).optional()?.ok_or(MemoryError::Restricted)
    }
    pub fn sources(&self, scope: &BotScope, memory: &str) -> Result<Vec<SourceRef>> {
        self.inspect(scope, memory)?;
        let mut st=self.conn.prepare("SELECT source_ref,source_kind,live_message_id,conversation_ref,source_time,support_kind,state FROM memory_sources WHERE bot_id=? AND memory_id=? ORDER BY id")?;
        let rows = st
            .query_map(params![scope.id(), memory], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get::<_, String>(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|r| {
                Ok(SourceRef {
                    source_ref: r.0,
                    source_kind: r.1,
                    live_message_id: r.2,
                    conversation_ref: r.3,
                    source_time: r.4,
                    support: decode(&encode(&r.5)?)?,
                    state: r.6,
                })
            })
            .collect()
    }
    pub fn read_view(&self, scope: &BotScope, request: &ReadRequest) -> Result<MemoryView> {
        let tx = self.conn.unchecked_transaction()?;
        let versions = self.versions(scope)?;
        if request.limit == 0
            || request.limit > 100
            || request.memory_ids.len() > 100
            || request.message_ids.len() > 100
        {
            return Err(MemoryError::InvalidInput);
        }
        let restrictions = self.restrictions(scope)?;
        if !restrictions.holds.is_empty() {
            return Err(MemoryError::RequestBlocked(restrictions.holds));
        }
        let mut memories = vec![];
        if request.memory_ids.is_empty() {
            let mut st = self.conn.prepare(
                "SELECT id FROM memory_items WHERE bot_id=? AND status='active' ORDER BY row_id",
            )?;
            let mut rows = st.query([scope.id()])?;
            while let Some(row) = rows.next()? {
                let item = self.inspect(scope, &row.get::<_, String>(0)?)?;
                if self.memory_allowed(scope, &item, &restrictions)? {
                    memories.push(item);
                }
                if memories.len() == request.limit {
                    break;
                }
            }
        } else {
            for mid in &request.memory_ids {
                let item = self.inspect(scope, mid)?;
                if memories.len() < request.limit
                    && self.memory_allowed(scope, &item, &restrictions)?
                {
                    memories.push(item);
                }
            }
        }
        let mut messages = vec![];
        for mid in &request.message_ids {
            // Ownership is checked even for excluded rows, never accept a foreign ID.
            let owner:Option<String>=self.conn.query_row("SELECT c.bot_id FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=?",[mid],|r|r.get(0)).optional()?;
            if owner.as_deref() != Some(scope.id()) {
                return Err(MemoryError::NotFound);
            }
            if restrictions.messages.contains(mid) {
                continue;
            }
            match self.raw_message(scope, mid) {
                Ok(message) if messages.len() < request.limit => messages.push(message),
                Ok(_) | Err(MemoryError::Restricted) => {}
                Err(error) => return Err(error),
            }
        }
        tx.commit()?;
        Ok(MemoryView {
            versions,
            memories,
            messages,
        })
    }
    pub(crate) fn memory_allowed(
        &self,
        scope: &BotScope,
        item: &MemoryItem,
        r: &Restrictions,
    ) -> Result<bool> {
        if !matches!(item.status, MemoryStatus::Active | MemoryStatus::Superseded)
            || r.memories.contains(&item.id)
        {
            return Ok(false);
        }
        let fp: String = self.conn.query_row(
            "SELECT content_fingerprint FROM memory_items WHERE bot_id=? AND id=?",
            params![scope.id(), item.id],
            |row| row.get(0),
        )?;
        if r.fingerprints.contains(&fp) {
            let grant:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM memory_restore_grants g JOIN memory_sources s ON s.bot_id=g.bot_id AND s.memory_id=g.memory_id AND s.source_kind='manual' AND s.source_ref=g.operation_id AND s.state='live' WHERE g.bot_id=? AND g.memory_id=?)",params![scope.id(),item.id],|r|r.get(0))?;
            if !item.manual_lock || !grant {
                return Ok(false);
            }
        }
        let mut st=self.conn.prepare("SELECT source_ref,support_kind,state,live_message_id,source_kind FROM memory_sources WHERE bot_id=? AND memory_id=?")?;
        let mut rows = st.query(params![scope.id(), item.id])?;
        let mut full = false;
        let mut support = false;
        let mut tainted = false;
        while let Some(row) = rows.next()? {
            let reference: String = row.get(0)?;
            let kind: String = row.get(1)?;
            let state: String = row.get(2)?;
            let live: Option<String> = row.get(3)?;
            let source_kind: String = row.get(4)?;
            let live_allowed = if source_kind == "message" {
                match live.as_ref().map(|m| self.raw_message(scope, m)) {
                    Some(Ok(_)) => true,
                    None | Some(Err(MemoryError::Restricted)) => false,
                    Some(Err(error)) => return Err(error),
                }
            } else {
                true
            };
            let allowed = state != "blocked"
                && (source_kind == "manual" || !r.messages.contains(&reference))
                && live_allowed;
            if allowed && kind != "context" {
                support = true;
                full |= kind == "full";
            }
            if !allowed && kind != "context" {
                tainted = true;
            }
        }
        Ok(full || (support && !tainted))
    }
    pub(crate) fn check_draft(
        &self,
        scope: &BotScope,
        d: &MemoryDraft,
        manual: bool,
    ) -> Result<Vec<(String, String)>> {
        self.check_draft_with_restore(scope, d, manual, false)
    }
    fn check_draft_with_restore(
        &self,
        scope: &BotScope,
        d: &MemoryDraft,
        manual: bool,
        restored: bool,
    ) -> Result<Vec<(String, String)>> {
        if d.content.trim().is_empty()
            || d.content.len() > 32768
            || d.sources.len() > 64
            || d.algorithm_version.is_empty()
            || d.algorithm_version.len() > 128
        {
            return Err(MemoryError::InvalidInput);
        }
        if !["unknown", "instant", "day", "month", "range"].contains(&d.time_precision.as_str()) {
            return Err(MemoryError::InvalidInput);
        }
        for value in [
            &d.occurred_start,
            &d.occurred_end,
            &d.valid_from,
            &d.valid_to,
        ]
        .into_iter()
        .flatten()
        {
            if chrono::DateTime::parse_from_rfc3339(value).is_err() {
                return Err(MemoryError::InvalidInput);
            }
        }
        for (from, to) in [
            (&d.occurred_start, &d.occurred_end),
            (&d.valid_from, &d.valid_to),
        ] {
            if let (Some(a), Some(b)) = (from, to) {
                if chrono::DateTime::parse_from_rfc3339(a).map_err(|_| MemoryError::InvalidInput)?
                    > chrono::DateTime::parse_from_rfc3339(b)
                        .map_err(|_| MemoryError::InvalidInput)?
                {
                    return Err(MemoryError::InvalidInput);
                }
            }
        }
        let restrictions = self.restrictions(scope)?;
        if !manual && !restrictions.holds.is_empty() {
            return Err(MemoryError::RequestBlocked(restrictions.holds));
        }
        let text = d.content.trim();
        if !(restored && manual)
            && (restrictions.fingerprints.contains(&fingerprint(d)?)
                || restrictions.fingerprints.contains(&format!(
                    "text-bytes:{}:{}",
                    text.len(),
                    digest(text)
                )))
        {
            return Err(MemoryError::Restricted);
        }
        if !manual && d.sources.is_empty() {
            return Err(MemoryError::InvalidInput);
        }
        let mut digests = vec![];
        let mut seen = HashSet::new();
        let mut evidence = false;
        for SourceInput::Message {
            message_id,
            support,
        } in &d.sources
        {
            if !seen.insert(message_id) || restrictions.messages.contains(message_id) {
                return Err(MemoryError::Restricted);
            }
            let m = self.raw_message(scope, message_id)?;
            let eligible:bool=self.conn.query_row("SELECT coalesce((SELECT evidence_allowed FROM message_ai_state WHERE message_id=?),1)",[message_id],|r|r.get(0))?;
            if !eligible
                || (d.kind == MemoryKind::Fact
                    && m.role != "user"
                    && *support != SupportKind::Context)
            {
                return Err(MemoryError::Restricted);
            }
            evidence |= *support != SupportKind::Context;
            digests.push((m.id, digest(&m.content)));
        }
        if !manual && !evidence {
            return Err(MemoryError::InvalidInput);
        }
        Ok(digests)
    }
    pub fn validate_insert(&self, scope: &BotScope, draft: MemoryDraft) -> Result<ValidatedPlan> {
        let tx = self.conn.unchecked_transaction()?;
        let expected = self.versions(scope)?;
        let source_digests = self.check_draft(scope, &draft, false)?;
        tx.commit()?;
        Ok(ValidatedPlan {
            scope: scope.clone(),
            draft,
            expected,
            source_digests,
        })
    }
    pub fn commit(&self, expected: ExpectedVersions, plan: ValidatedPlan) -> Result<CommitReceipt> {
        let tx = self.conn.unchecked_transaction()?;
        if expected != plan.expected || self.versions(&plan.scope)? != expected {
            return Err(MemoryError::Conflict);
        }
        if self.check_draft(&plan.scope, &plan.draft, false)? != plan.source_digests {
            return Err(MemoryError::Conflict);
        }
        let mid = self.insert(&plan.scope, &plan.draft, false, None)?;
        let memory = self.inspect(&plan.scope, &mid)?;
        let versions = self.versions(&plan.scope)?;
        tx.commit()?;
        Ok(CommitReceipt { memory, versions })
    }
    pub(crate) fn insert(
        &self,
        scope: &BotScope,
        d: &MemoryDraft,
        manual: bool,
        operation: Option<&str>,
    ) -> Result<String> {
        self.insert_with_restore(scope, d, manual, operation, false)
    }
    pub(crate) fn insert_with_restore(
        &self,
        scope: &BotScope,
        d: &MemoryDraft,
        manual: bool,
        operation: Option<&str>,
        restored: bool,
    ) -> Result<String> {
        self.check_draft_with_restore(scope, d, manual, restored)?;
        let fp = fingerprint(d)?;
        if self.conn.query_row("SELECT EXISTS(SELECT 1 FROM memory_items WHERE bot_id=? AND content_fingerprint=? AND status='active')",params![scope.id(),fp],|r|r.get::<_,bool>(0))? {return Err(MemoryError::Conflict);}
        self.conn.execute(
            "UPDATE bot_memory_state SET data_revision=data_revision+1 WHERE bot_id=?",
            [scope.id()],
        )?;
        let generation = self.versions(scope)?.data_revision;
        let mid = id();
        let time = now();
        let status = if manual || matches!(d.epistemic, Epistemic::Asserted | Epistemic::Plan) {
            "active"
        } else {
            "pending"
        };
        self.conn.execute("INSERT INTO memory_items(id,bot_id,kind,content,status,epistemic,topic_key,content_fingerprint,occurred_start,occurred_end,time_precision,time_zone,valid_from,valid_to,created_at,updated_at,created_revision,origin,manual_lock,algorithm_version) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",params![mid,scope.id(),label(&d.kind)?,d.content.trim(),status,label(&d.epistemic)?,d.topic_key,fp,d.occurred_start,d.occurred_end,d.time_precision,d.time_zone,d.valid_from,d.valid_to,time,time,generation,if manual{"manual"}else{"automatic"},manual,d.algorithm_version])?;
        for SourceInput::Message {
            message_id,
            support,
        } in &d.sources
        {
            let m = self.raw_message(scope, message_id)?;
            self.conn.execute("INSERT INTO memory_sources(bot_id,memory_id,source_kind,source_ref,live_message_id,conversation_ref,source_time,support_kind) SELECT ?,?,'message',id,id,conversation_id,created_at,? FROM messages WHERE id=?",params![scope.id(),mid,label(support)?,m.id])?;
        }
        if manual {
            self.conn.execute("INSERT INTO memory_sources(bot_id,memory_id,source_kind,source_ref,source_time,support_kind) VALUES(?,?,'manual',?,?,'full')",params![scope.id(),mid,operation.ok_or(MemoryError::InvalidInput)?,time])?;
        }
        Ok(mid)
    }
    pub(crate) fn require_reference(
        &self,
        scope: &BotScope,
        target: &MemoryRef,
    ) -> Result<MemoryItem> {
        let item = self.inspect(scope, &target.id)?;
        if item.revision != target.revision
            || !matches!(
                item.status,
                MemoryStatus::Active | MemoryStatus::Pending | MemoryStatus::Superseded
            )
        {
            return Err(MemoryError::Conflict);
        }
        Ok(item)
    }
}
