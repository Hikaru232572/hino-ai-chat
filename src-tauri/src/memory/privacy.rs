use super::{
    store::MemoryStore,
    store::{decode, digest, encode, fingerprint, label, valid_id},
    types::*,
    RevisionReason,
};
use crate::models::now;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

#[derive(Default)]
pub(crate) struct Restrictions {
    pub memories: HashSet<String>,
    pub direct_memories: HashSet<String>,
    pub messages: HashSet<String>,
    pub cognition_echoes: HashSet<String>,
    pub fingerprints: HashSet<String>,
    pub holds: Vec<String>,
}
impl Restrictions {
    pub(crate) fn contains_protected_text(&self, text: &str) -> Result<bool> {
        for value in self.fingerprints.iter().filter_map(|fp| fp.strip_prefix("text-bytes:")) {
            let (length, hash) = value.split_once(':').ok_or(MemoryError::Database)?;
            let length = length.parse::<usize>().map_err(|_| MemoryError::Database)?;
            if text.char_indices().any(|(start, _)| {
                text.get(start..start.saturating_add(length))
                    .is_some_and(|span| digest(span) == hash)
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn protects_topic(&self, item: &MemoryItem) -> Result<bool> {
        match &item.topic_key {
            Some(topic) => self.contains_protected_text(topic),
            None => Ok(false),
        }
    }
}
struct RuleInput<'a> {
    kind: &'a str,
    status: PrivacyStatus,
    targets: &'a [TargetRef],
    fingerprints: &'a [String],
    unknown: bool,
}
impl MemoryStore<'_> {
    /// Exact known text only; this is not a semantic topic detector.
    pub fn matches_restricted_text(&self, scope: &BotScope, text: &str) -> Result<bool> {
        self.restrictions(scope)?.contains_protected_text(text)
    }
    /// Automatic correction retires known false evidence without erasing raw text
    /// or claiming a user-confirmed mutation. Called only inside job transaction.
    pub(crate) fn restrict_automatic_correction(
        &self,
        scope: &BotScope,
        target: &MemoryRef,
        job: &str,
    ) -> Result<()> {
        let (targets, fps) = self.expand_targets(scope, &[target.clone().into()])?;
        let op = format!("job-correction:{job}:{}", target.id);
        self.write_rule(
            scope,
            &op,
            &digest(&encode(&(job, target))?),
            RuleInput {
                kind: "correct",
                status: PrivacyStatus::Applied,
                targets: &targets,
                fingerprints: &fps,
                unknown: false,
            },
        )?;
        self.invalidate(scope)
    }
    /// Called inside the conversation deletion transaction, before source tombstones.
    pub(crate) fn clean_conversation_sources(&self, scope: &BotScope, conv: &str) -> Result<()> {
        self.conn.execute("UPDATE memory_sources SET state='blocked' WHERE bot_id=? AND conversation_ref=? AND source_kind<>'manual'",params![scope.id(),conv])?;
        self.sanitize(scope)?;
        Ok(())
    }
    pub(crate) fn sanitize_unusable_sources(&self, scope: &BotScope) -> Result<usize> {
        let blocked = self.block_unusable_message_sources(scope)?;
        Ok(blocked + self.sanitize(scope)?.len())
    }
    /// Old assistant turns have no provenance. Block only an affected conversation
    /// when a later unlinked reply could repeat a restricted source.
    pub fn check_chat_privacy(
        &self,
        scope: &BotScope,
        conversation: &str,
        persona: Option<&str>,
    ) -> Result<()> {
        let r = self.checked_chat_restrictions(scope, conversation, persona)?;
        if r.holds.is_empty() {
            Ok(())
        } else {
            Err(MemoryError::RequestBlocked(r.holds))
        }
    }
    pub(crate) fn checked_chat_restrictions(
        &self,
        scope: &BotScope,
        conversation: &str,
        persona: Option<&str>,
    ) -> Result<Restrictions> {
        let mut r = self.chat_restrictions(scope)?;
        if super::LEGACY_MEMORY_ENABLED && !r.holds.is_empty() {
            return Err(MemoryError::RequestBlocked(r.holds));
        }
        if let Some(persona) = persona {
            for fp in &r.fingerprints {
                if let Some(value) = fp.strip_prefix("text-bytes:") {
                    let (length, hash) = value.split_once(':').ok_or(MemoryError::Database)?;
                    let length = length.parse::<usize>().map_err(|_| MemoryError::Database)?;
                    if persona.char_indices().any(|(start, _)| {
                        persona
                            .get(start..start.saturating_add(length))
                            .is_some_and(|text| digest(text) == hash)
                    }) {
                        return Err(MemoryError::RequestBlocked(vec!["persona_conflict".into()]));
                    }
                }
            }
        }
        for mid in &r.messages {
            let source: Option<(String, i64, String)> = self
                .conn
                .query_row(
                    "SELECT conversation_id,seq,content FROM messages WHERE id=?",
                    [mid],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            if let Some((conv, seq, text)) = source {
                if persona.is_some_and(|p| !text.trim().is_empty() && p.contains(text.trim())) {
                    return Err(MemoryError::RequestBlocked(vec!["persona_conflict".into()]));
                }
                if conv == conversation {
                    let mut st=self.conn.prepare("SELECT m.id FROM messages m LEFT JOIN message_ai_state s ON s.message_id=m.id WHERE m.conversation_id=? AND m.seq>? AND m.role='assistant' AND m.status IN ('complete','stopped') AND length(m.content)>0 AND coalesce(s.ai_allowed,1)=1 AND coalesce(s.privacy_cancelled,0)=0 AND NOT EXISTS(SELECT 1 FROM message_context_links l WHERE l.assistant_message_id=m.id)")?;
                    for id in st.query_map(params![conv, seq], |row| row.get::<_, String>(0))? {
                        if !r.messages.contains(&id?) {
                              if super::LEGACY_MEMORY_ENABLED {
                                  return Err(MemoryError::RequestBlocked(vec![
                                      "legacy_dependency".into()
                                  ]));
                              }
                              r.holds.push("legacy_dependency".into());
                        }
                    }
                }
            }
        }
        Ok(r)
    }
    pub(crate) fn turns_with_legacy_references(
        &self,
        scope: &BotScope,
        conversation: &str,
    ) -> Result<Vec<String>> {
        // Exclude old injected evidence and later turns that reused it.
        let mut stmt = self.conn.prepare(
                "WITH RECURSIVE affected(message_id) AS (
                 SELECT sibling.id FROM message_context_links l
                 JOIN messages reply ON reply.id=l.assistant_message_id
                 JOIN messages sibling ON sibling.conversation_id=reply.conversation_id
                    AND sibling.turn_id=reply.turn_id
                 WHERE l.bot_id=?1 AND reply.conversation_id=?2 AND (
                    l.kind='memory'
                    OR (l.kind='recent_range' AND l.conversation_ref<>?2)
                    OR (l.kind='message' AND EXISTS(SELECT 1 FROM source_coordinates s
                        WHERE s.message_id=l.source_ref AND s.conversation_ref<>?2))
                 )
                 UNION
                 SELECT sibling.id FROM affected a
                 JOIN message_context_links l ON l.kind='message' AND l.source_ref=a.message_id
                 JOIN messages reply ON reply.id=l.assistant_message_id
                 JOIN messages sibling ON sibling.conversation_id=reply.conversation_id
                    AND sibling.turn_id=reply.turn_id
                 WHERE l.bot_id=?1 AND reply.conversation_id=?2
                 )
                 SELECT message_id FROM affected",
        )?;
        let rows = stmt.query_map(params![scope.id(), conversation], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub(crate) fn restrictions(&self, scope: &BotScope) -> Result<Restrictions> {
        self.collect_restrictions(scope, false, true)
    }
    pub(crate) fn chat_restrictions(&self, scope: &BotScope) -> Result<Restrictions> {
        self.collect_restrictions(scope, false, super::LEGACY_MEMORY_ENABLED)
    }
    pub(crate) fn prune_committed_version_history(&self, scope: &BotScope) -> Result<()> {
        let restrictions = self.collect_restrictions(scope, true, true)?;
        self.prune_version_history(scope, &restrictions)?;
        self.prune_remote_delivery_sources(scope, &restrictions)
    }

    fn prune_remote_delivery_sources(&self, scope: &BotScope, restrictions: &Restrictions) -> Result<()> {
        let mut delete = self.conn.prepare("DELETE FROM memory_remote_delivery_sources WHERE bot_id=?1 AND source_kind=?2 AND source_ref=?3")?;
        for (kind, refs) in [("message", &restrictions.messages), ("memory", &restrictions.memories)] {
            for source in refs {
                delete.execute(params![scope.id(), kind, source])?;
            }
        }
        Ok(())
    }
    fn collect_restrictions(
        &self,
        scope: &BotScope,
        committed_only: bool,
        evaluate_memory: bool,
    ) -> Result<Restrictions> {
        self.versions(scope)?;
        let mut out = Restrictions::default();
        if !committed_only {
            // Crash between journaling a local forget command and installing its
            // candidate rule is a visible request hold, never a silent release.
            let mut st=self.conn.prepare("SELECT operation_id FROM memory_controls c WHERE c.bot_id=? AND c.intent='forget' AND c.status NOT IN ('applied','cancelled') AND NOT EXISTS(SELECT 1 FROM memory_rules r WHERE r.bot_id=c.bot_id AND r.operation_id=c.operation_id)")?;
            for op in st.query_map([scope.id()], |r| r.get::<_, String>(0))? {
                out.holds.push(op?);
            }
        }
        let mut st=self.conn.prepare("SELECT operation_id,status,targets_json,selected_json,scope_unknown,fingerprints_json FROM memory_rules WHERE bot_id=? AND status<>'cancelled'")?;
        let rules = st
            .query_map([scope.id()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, bool>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (op, status, targets, selected, unknown, fps) in rules {
            if committed_only && status != "applied" {
                continue;
            }
            if status != "applied" && unknown {
                out.holds.push(op);
            }
            let targets: Vec<TargetRef> = decode(if status == "applied" {
                selected.as_deref().unwrap_or("[]")
            } else {
                &targets
            })?;
            out.fingerprints.extend(decode::<Vec<String>>(&fps)?);
            for t in targets {
                match t {
                    TargetRef::Message { id, .. } => {
                        out.messages.insert(id);
                    }
                    TargetRef::Memory { id, revision } => {
                        // A correction's old revision must not hide its new manual revision.
                        if !evaluate_memory || {
                            let current = self.inspect(scope, &id)?;
                            status != "applied" || current.revision <= revision
                        } {
                            out.direct_memories.insert(id.clone());
                            out.memories.insert(id);
                        }
                    }
                }
            }
        }
        if evaluate_memory {
            self.restrict_cognition_dependencies(scope, &mut out, !committed_only)?;
        }
        loop {
            let previous = (out.messages.len(), out.memories.len());
            for mid in out.messages.clone() {
                let mut st=self.conn.prepare("SELECT id FROM messages WHERE conversation_id=(SELECT conversation_id FROM messages WHERE id=?) AND turn_id=(SELECT turn_id FROM messages WHERE id=?)")?;
                for id in st.query_map(params![mid, mid], |r| r.get::<_, String>(0))? {
                    out.messages.insert(id?);
                }
                let mut st=self.conn.prepare("SELECT DISTINCT memory_id FROM memory_sources WHERE bot_id=? AND source_ref=? AND source_kind<>'manual'")?;
                for id in st.query_map(params![scope.id(), mid], |r| r.get::<_, String>(0))? {
                    let id = id?;
                    if !evaluate_memory
                        || self.qualified_evidence(scope, &self.inspect(scope, &id)?, &out)?.groups.is_empty()
                    {
                        out.memories.insert(id);
                    }
                }
                let mut st=self.conn.prepare("SELECT l.derived_ref FROM source_dependency_edges l WHERE l.bot_id=? AND ((l.kind='message' AND l.source_ref=?) OR (l.kind='recent_range' AND EXISTS(SELECT 1 FROM source_coordinates m WHERE m.message_id=? AND m.bot_id=l.bot_id AND m.conversation_ref=l.conversation_ref AND m.seq BETWEEN l.from_seq AND l.to_seq)))")?;
                for id in st.query_map(params![scope.id(), mid, mid], |r| r.get::<_, String>(0))? {
                    out.messages.insert(id?);
                }
            }
            for mid in out.memories.clone() {
                let mut st=self.conn.prepare("SELECT derived_ref FROM source_dependency_edges WHERE bot_id=? AND kind='memory' AND source_ref=?")?;
                for id in st.query_map(params![scope.id(), mid], |r| r.get::<_, String>(0))? {
                    out.messages.insert(id?);
                }
            }
            if previous == (out.messages.len(), out.memories.len()) {
                break;
            }
        }
        Ok(out)
    }
    fn expand_targets(
        &self,
        scope: &BotScope,
        targets: &[TargetRef],
    ) -> Result<(Vec<TargetRef>, Vec<String>)> {
        if targets.len() > 64 {
            return Err(MemoryError::InvalidInput);
        }
        let mut out = Vec::new();
        let mut fps = Vec::new();
        let mut roots = HashSet::new();
        for target in targets {
            if !roots.insert(encode(target)?) {
                return Err(MemoryError::InvalidInput);
            }
            if !out.contains(target) {
                out.push(target.clone());
            }
            match target {
                TargetRef::Memory { id, revision } => {
                    self.require_reference(
                        scope,
                        &MemoryRef {
                            id: id.clone(),
                            revision: *revision,
                        },
                    )?;
                    let fp: String = self.conn.query_row(
                        "SELECT content_fingerprint FROM memory_items WHERE bot_id=? AND id=?",
                        params![scope.id(), id],
                        |r| r.get(0),
                    )?;
                    fps.push(fp);
                    let text = self.inspect(scope, id)?.content;
                    let text = text.trim();
                    if !text.is_empty() {
                        fps.push(format!("text-bytes:{}:{}", text.len(), digest(text)));
                    }
                    let mut st=self.conn.prepare("SELECT source_ref FROM memory_sources WHERE bot_id=? AND memory_id=? AND source_kind<>'manual'")?;
                    for reference in
                        st.query_map(params![scope.id(), id], |r| r.get::<_, String>(0))?
                    {
                        let reference = reference?;
                        // Retained provenance remains a tombstone even after raw deletion.
                        let revision=self.conn.query_row("SELECT coalesce((SELECT revision FROM message_ai_state WHERE message_id=?),1)",[&reference],|r|r.get(0))?;
                        let t = TargetRef::Message {
                            id: reference.clone(),
                            revision,
                        };
                        let text:Option<String>=self.conn.query_row("SELECT m.content FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=? AND c.bot_id=?",params![reference,scope.id()],|r|r.get(0)).optional()?;
                        if let Some(text) = text {
                            let text = text.trim();
                            if !text.is_empty() {
                                fps.push(format!("text-bytes:{}:{}", text.len(), digest(text)));
                            }
                        }
                        if !out.contains(&t) {
                            out.push(t);
                        }
                    }
                }
                TargetRef::Message { id, revision } => {
                    let m = self.raw_message(scope, id)?;
                    if m.revision != *revision {
                        return Err(MemoryError::Conflict);
                    }
                    let text = m.content.trim();
                    if !text.is_empty() {
                        fps.push(format!("text-bytes:{}:{}", text.len(), digest(text)));
                    }
                }
            }
        }
        Ok((out, fps))
    }
    fn receipt(
        &self,
        scope: &BotScope,
        op: &str,
        status: PrivacyStatus,
        ids: Vec<String>,
    ) -> Result<MutationReceipt> {
        Ok(MutationReceipt {
            operation_id: op.into(),
            status,
            affected_ids: ids,
            versions: self.versions(scope)?,
        })
    }
    fn replay(
        &self,
        scope: &BotScope,
        op: &str,
        signature: &str,
    ) -> Result<Option<MutationReceipt>> {
        let row: Option<(String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT signature,result_json FROM memory_rules WHERE bot_id=? AND operation_id=?",
                params![scope.id(), op],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            None => Ok(None),
            Some((s, result)) => {
                if s != signature {
                    return Err(MemoryError::Conflict);
                }
                result.map(|s| decode(&s)).transpose()
            }
        }
    }
    fn invalidate(&self, scope: &BotScope) -> Result<()> {
        self.conn.execute("UPDATE bot_memory_state SET privacy_epoch=privacy_epoch+1,data_revision=data_revision+1 WHERE bot_id=?",[scope.id()])?;
        self.conn.execute(
            "UPDATE memory_jobs SET status='invalidated' WHERE bot_id=? AND status<>'succeeded'",
            [scope.id()],
        )?;
        self.conn.execute(
            "UPDATE search_index_state SET status='stale' WHERE bot_id=?",
            [scope.id()],
        )?;
        Ok(())
    }
    fn write_rule(
        &self,
        scope: &BotScope,
        op: &str,
        signature: &str,
        rule: RuleInput<'_>,
    ) -> Result<()> {
        valid_id(op)?;
        self.versions(scope)?;
        let time = now();
        self.conn.execute("INSERT INTO memory_rules(bot_id,operation_id,signature,kind,status,targets_json,selected_json,fingerprints_json,scope_unknown,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)",params![scope.id(),op,signature,rule.kind,label(&rule.status)?,encode(&rule.targets)?,if rule.status==PrivacyStatus::Applied{Some(encode(&rule.targets)?)}else{None},encode(&rule.fingerprints)?,rule.unknown,time,time])?;
        Ok(())
    }
    fn save_receipt(&self, scope: &BotScope, receipt: &MutationReceipt) -> Result<()> {
        self.conn.execute(
            "UPDATE memory_rules SET result_json=?,updated_at=? WHERE bot_id=? AND operation_id=?",
            params![encode(receipt)?, now(), scope.id(), receipt.operation_id],
        )?;
        Ok(())
    }
    fn sanitize(&self, scope: &BotScope) -> Result<Vec<String>> {
        self.sanitize_at(scope, self.next_memory_time()?)
    }
    fn sanitize_at(&self, scope: &BotScope, recorded_at: i64) -> Result<Vec<String>> {
        // A permanent mutation must never materialize another operation's provisional hold.
        let committed = self.collect_restrictions(scope, true, true)?;
        let r = &committed;
        for message in &r.messages {
            self.conn.execute("INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed) SELECT m.id,c.bot_id,0,0 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=? AND c.bot_id=? ON CONFLICT(message_id) DO UPDATE SET ai_allowed=0,evidence_allowed=0,revision=revision+1",params![message,scope.id()])?;
            self.conn.execute("UPDATE memory_sources SET state='blocked' WHERE bot_id=? AND source_ref=? AND source_kind<>'manual'",params![scope.id(),message])?;
            self.conn.execute(
                "DELETE FROM search_documents WHERE bot_id=? AND kind='message' AND source_id=?",
                params![scope.id(), message],
            )?;
        }
        let ids = self
            .conn
            .prepare(
                "SELECT id FROM memory_items WHERE bot_id=? AND status IN ('active','superseded','pending')",
            )?
            .query_map([scope.id()], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut affected = vec![];
        for id in ids {
            let item = self.inspect(scope, &id)?;
            let has_blocked_source:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM memory_sources WHERE bot_id=? AND memory_id=? AND state='blocked')",params![scope.id(),id],|r|r.get(0))?;
            let fp: String = self.conn.query_row(
                "SELECT content_fingerprint FROM memory_items WHERE bot_id=? AND id=?",
                params![scope.id(), id],
                |r| r.get(0),
            )?;
            let is_affected =
                r.memories.contains(&id) || has_blocked_source || r.fingerprints.contains(&fp);
            let already_cleared = item.content.is_empty()
                && item.topic_key.is_none()
                && item.status
                    == if r.direct_memories.contains(&id) {
                        MemoryStatus::Forgotten
                    } else {
                        MemoryStatus::Pending
                    };
            if is_affected && !already_cleared && self.qualified_evidence(scope, &item, r)?.groups.is_empty() {
                self.conn.execute("UPDATE memory_items SET content='',topic_key=NULL,status=?,revision=revision+1,updated_at=? WHERE bot_id=? AND id=?",params![if r.direct_memories.contains(&id){"forgotten"}else{"pending"},now(),scope.id(),id])?;
                self.advance_version(scope, &id, recorded_at, RevisionReason::Revoked, None)?;
                self.conn.execute(
                    "DELETE FROM search_documents WHERE bot_id=? AND kind='memory' AND source_id=?",
                    params![scope.id(), id],
                )?;
                affected.push(id);
            } else if r.protects_topic(&item)? {
                self.conn.execute(
                    "UPDATE memory_items SET topic_key=NULL,revision=revision+1,updated_at=? WHERE bot_id=? AND id=?",
                    params![now(),scope.id(),id],
                )?;
                self.advance_version(scope, &id, recorded_at, RevisionReason::Revoked, None)?;
                affected.push(id);
            }
        }
        self.prune_version_history(scope, r)?;
        self.prune_remote_delivery_sources(scope, r)?;
        self.reconsider_cognition(scope, r, recorded_at)?;
        Ok(affected)
    }
    pub fn apply_user_mutation(
        &self,
        scope: &BotScope,
        command: UserMutation,
    ) -> Result<MutationReceipt> {
        let tx = self.conn.unchecked_transaction()?;
        self.versions(scope)?;
        let signature = digest(&encode(&command)?);
        let confirm_existing = matches!(&command, UserMutation::ConfirmRemember { .. });
        let op = match &command {
            UserMutation::Restore { operation_id, .. }
            | UserMutation::ConfirmRemember { operation_id, .. }
            | UserMutation::CorrectSource { operation_id, .. }
            | UserMutation::Transition { operation_id, .. }
            | UserMutation::Add { operation_id, .. }
            | UserMutation::Correct { operation_id, .. }
            | UserMutation::Delete { operation_id, .. }
            | UserMutation::RemoveSource { operation_id, .. } => operation_id.clone(),
        };
        valid_id(&op)?;
        if let Some(receipt) = self.replay(scope, &op, &signature)? {
            tx.commit()?;
            return Ok(receipt);
        }
        let recorded_at = self.next_memory_time()?;
        let receipt = match command {
            UserMutation::Restore { mut draft, .. } => {
                draft.sources.clear();
                let mid = self.insert_with_restore(scope, &draft, true, Some(&op), true, recorded_at)?;
                self.conn.execute("INSERT INTO memory_restore_grants(bot_id,memory_id,operation_id) SELECT ?,?,operation_id FROM memory_controls WHERE bot_id=? AND operation_id=? AND intent='remember'",params![scope.id(),mid,scope.id(),op])?;
                if self.conn.changes() != 1 {
                    return Err(MemoryError::InvalidInput);
                }
                self.invalidate(scope)?;
                self.write_rule(
                    scope,
                    &op,
                    &signature,
                    RuleInput {
                        kind: "add",
                        status: PrivacyStatus::Applied,
                        targets: &[],
                        fingerprints: &[],
                        unknown: false,
                    },
                )?;
                self.receipt(scope, &op, PrivacyStatus::Applied, vec![mid])?
            }
            UserMutation::CorrectSource {
                message_id,
                revision,
                mut draft,
                ..
            } => {
                draft.sources.clear();
                let (targets, fps) = self.expand_targets(
                    scope,
                    &[TargetRef::Message {
                        id: message_id,
                        revision,
                    }],
                )?;
                self.write_rule(
                    scope,
                    &op,
                    &signature,
                    RuleInput {
                        kind: "correct",
                        status: PrivacyStatus::Applied,
                        targets: &targets,
                        fingerprints: &fps,
                        unknown: false,
                    },
                )?;
                self.invalidate(scope)?;
                let mut affected = self.sanitize_at(scope, recorded_at)?;
                let mid = self.insert(scope, &draft, true, Some(&op), recorded_at)?;
                self.advance_version(scope, &mid, recorded_at, RevisionReason::Corrected, None)?;
                affected.insert(0, mid);
                self.receipt(scope, &op, PrivacyStatus::Applied, affected)?
            }
            UserMutation::Transition {
                target,
                mut draft,
                state_change,
                ..
            } => {
                let old = self.require_reference(scope, &target)?;
                if draft.content.trim() == old.content.trim() {
                    return Err(MemoryError::InvalidInput);
                }
                draft.sources.clear();
                draft.topic_key = old.topic_key.clone().or(draft.topic_key);
                if state_change {
                    let prior = self.checkpoint_version(scope, &target.id)?;
                    let at = now();
                    draft.valid_from = Some(at.clone());
                    self.conn.execute("UPDATE memory_items SET status='superseded',valid_to=?,revision=revision+1,updated_at=? WHERE bot_id=? AND id=?",params![at,at,scope.id(),target.id])?;
                    self.advance_version(scope, &target.id, recorded_at, RevisionReason::StateChange, Some(prior))?;
                    self.invalidate(scope)?;
                } else {
                    let (targets, fps) = self.expand_targets(scope, &[target.clone().into()])?;
                    self.write_rule(
                        scope,
                        &op,
                        &signature,
                        RuleInput {
                            kind: "correct",
                            status: PrivacyStatus::Applied,
                            targets: &targets,
                            fingerprints: &fps,
                            unknown: false,
                        },
                    )?;
                    self.invalidate(scope)?;
                    self.sanitize_at(scope, recorded_at)?;
                    self.conn.execute("UPDATE memory_items SET status='invalid',revision=revision+1,updated_at=? WHERE bot_id=? AND id=?",params![now(),scope.id(),target.id])?;
                    self.advance_version(scope, &target.id, recorded_at, RevisionReason::Corrected, None)?;
                }
                let mid = self.insert(scope, &draft, true, Some(&op), recorded_at)?;
                self.conn.execute("UPDATE memory_items SET origin='confirmed',supersedes_id=? WHERE bot_id=? AND id=?",params![target.id,scope.id(),mid])?;
                self.advance_version(scope, &mid, recorded_at, if state_change { RevisionReason::StateChange } else { RevisionReason::Corrected }, None)?;
                if state_change {
                    self.write_rule(
                        scope,
                        &op,
                        &signature,
                        RuleInput {
                            kind: "add",
                            status: PrivacyStatus::Applied,
                            targets: &[],
                            fingerprints: &[],
                            unknown: false,
                        },
                    )?;
                }
                self.receipt(scope, &op, PrivacyStatus::Applied, vec![mid, target.id])?
            }
            UserMutation::Add { draft, .. } | UserMutation::ConfirmRemember { draft, .. } => {
                self.check_draft(scope, &draft, true)?;
                let prior:Option<String>=self.conn.query_row("SELECT id FROM memory_items WHERE bot_id=? AND content_fingerprint=? AND status='active'",params![scope.id(),fingerprint(&draft)?],|r|r.get(0)).optional()?;
                let mid = if let Some(mid) = prior.filter(|_| confirm_existing) {
                    let before = self.checkpoint_version(scope, &mid)?;
                    self.conn.execute("UPDATE memory_items SET manual_lock=1,origin='confirmed',revision=revision+1,updated_at=? WHERE bot_id=? AND id=?",params![now(),scope.id(),mid])?;
                    self.advance_version(scope, &mid, recorded_at, RevisionReason::Confirmed, Some(before))?;
                    self.conn.execute(
                        "UPDATE bot_memory_state SET data_revision=data_revision+1 WHERE bot_id=?",
                        [scope.id()],
                    )?;
                    self.conn.execute("INSERT INTO memory_sources(bot_id,memory_id,source_kind,source_ref,source_time,support_kind) VALUES(?,?,'manual',?,?,'full')",params![scope.id(),mid,op,now()])?;
                    mid
                } else {
                    self.insert(scope, &draft, true, Some(&op), recorded_at)?
                };
                self.write_rule(
                    scope,
                    &op,
                    &signature,
                    RuleInput {
                        kind: "add",
                        status: PrivacyStatus::Applied,
                        targets: &[],
                        fingerprints: &[],
                        unknown: false,
                    },
                )?;
                self.receipt(scope, &op, PrivacyStatus::Applied, vec![mid])?
            }
            UserMutation::Correct {
                target, content, ..
            } => {
                let item = self.require_reference(scope, &target)?;
                // A normalized no-op cannot install a permanent ban of its own current body.
                if content.trim() == item.content.trim() {
                    return Err(MemoryError::InvalidInput);
                }
                let mut d = MemoryDraft::fact(&content, vec![]);
                d.kind = item.kind;
                d.epistemic = item.epistemic;
                d.occurred_start = item.occurred_start;
                d.occurred_end = item.occurred_end;
                d.valid_from = item.valid_from;
                d.valid_to = item.valid_to;
                d.time_precision = item.time_precision;
                d.time_zone = item.time_zone;
                // Validate before installing the old-version rule, then preserve metadata.
                if content.trim().is_empty() || content.len() > 32768 {
                    return Err(MemoryError::InvalidInput);
                }
                if self
                    .restrictions(scope)?
                    .fingerprints
                    .contains(&fingerprint(&d)?)
                {
                    return Err(MemoryError::Restricted);
                }
                let (targets, fps) = self.expand_targets(scope, &[target.clone().into()])?;
                self.write_rule(
                    scope,
                    &op,
                    &signature,
                    RuleInput {
                        kind: "correct",
                        status: PrivacyStatus::Applied,
                        targets: &targets,
                        fingerprints: &fps,
                        unknown: false,
                    },
                )?;
                self.invalidate(scope)?;
                let mut affected = self.sanitize_at(scope, recorded_at)?;
                self.conn.execute("UPDATE memory_items SET content=?,content_fingerprint=?,topic_key=?,status='active',origin='manual',manual_lock=1,revision=revision+1,updated_at=? WHERE bot_id=? AND id=?",params![content.trim(),fingerprint(&d)?,item.topic_key,now(),scope.id(),target.id])?;
                self.advance_version(scope, &target.id, recorded_at, RevisionReason::Corrected, None)?;
                self.conn.execute(
                    "DELETE FROM memory_sources WHERE bot_id=? AND memory_id=?",
                    params![scope.id(), target.id],
                )?;
                self.conn.execute("INSERT INTO memory_sources(bot_id,memory_id,source_kind,source_ref,source_time,support_kind) VALUES(?,?,'manual',?,?,'full')",params![scope.id(),target.id,op,now()])?;
                affected.retain(|v| v != &target.id);
                affected.insert(0, target.id);
                self.receipt(scope, &op, PrivacyStatus::Applied, affected)?
            }
            UserMutation::Delete { target, .. } => {
                let (targets, fps) = self.expand_targets(scope, &[target.clone().into()])?;
                self.write_rule(
                    scope,
                    &op,
                    &signature,
                    RuleInput {
                        kind: "delete",
                        status: PrivacyStatus::Applied,
                        targets: &targets,
                        fingerprints: &fps,
                        unknown: false,
                    },
                )?;
                self.invalidate(scope)?;
                let mut ids = self.sanitize_at(scope, recorded_at)?;
                ids.retain(|v| v != &target.id);
                ids.insert(0, target.id);
                self.receipt(scope, &op, PrivacyStatus::Applied, ids)?
            }
            UserMutation::RemoveSource { message_id, .. } => {
                let m = self.raw_message(scope, &message_id)?;
                let targets = vec![TargetRef::Message {
                    id: message_id,
                    revision: m.revision,
                }];
                self.write_rule(
                    scope,
                    &op,
                    &signature,
                    RuleInput {
                        kind: "remove_source",
                        status: PrivacyStatus::Applied,
                        targets: &targets,
                        fingerprints: &[],
                        unknown: false,
                    },
                )?;
                self.invalidate(scope)?;
                let ids = self.sanitize_at(scope, recorded_at)?;
                self.receipt(scope, &op, PrivacyStatus::Applied, ids)?
            }
        };
        self.save_receipt(scope, &receipt)?;
        tx.commit()?;
        Ok(receipt)
    }
    pub fn begin_privacy(
        &self,
        scope: &BotScope,
        op: &str,
        candidates: Vec<TargetRef>,
        scope_unknown: bool,
    ) -> Result<PendingPrivacyOperation> {
        let tx = self.conn.unchecked_transaction()?;
        let signature = digest(&encode(&("forget", &candidates, scope_unknown))?);
        let prior: Option<String> = self
            .conn
            .query_row(
                "SELECT signature FROM memory_rules WHERE bot_id=? AND operation_id=?",
                params![scope.id(), op],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(prior) = prior {
            if prior != signature {
                return Err(MemoryError::Conflict);
            }
            let p = self.privacy_operation(scope, op)?;
            tx.commit()?;
            return Ok(p);
        }
        if candidates.is_empty() && !scope_unknown {
            return Err(MemoryError::InvalidInput);
        }
        let (expanded, fps) = self.expand_targets(scope, &candidates)?;
        self.write_rule(
            scope,
            op,
            &signature,
            RuleInput {
                kind: "forget",
                status: if scope_unknown {
                    PrivacyStatus::BlockedUntilResolution
                } else {
                    PrivacyStatus::AwaitingConfirmation
                },
                targets: &expanded,
                fingerprints: &fps,
                unknown: scope_unknown,
            },
        )?;
        self.invalidate(scope)?;
        let p = self.privacy_operation(scope, op)?;
        tx.commit()?;
        Ok(p)
    }
    pub fn privacy_operation(&self, scope: &BotScope, op: &str) -> Result<PendingPrivacyOperation> {
        self.versions(scope)?;
        let row:Option<(String,String,bool,i64,Option<String>)>=self.conn.query_row("SELECT status,targets_json,scope_unknown,operation_revision,failure_code FROM memory_rules WHERE bot_id=? AND operation_id=?",params![scope.id(),op],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()?;
        let (status, targets, scope_unknown, revision, failure_code) =
            row.ok_or(MemoryError::NotFound)?;
        Ok(PendingPrivacyOperation {
            operation_id: op.into(),
            revision,
            status: decode(&encode(&status)?)?,
            candidates: decode(&targets)?,
            scope_unknown,
            failure_code,
        })
    }
    /// Replace only this operation's provisional scope, using optimistic revision checking.
    pub fn revise_privacy(
        &self,
        scope: &BotScope,
        op: &str,
        expected_revision: i64,
        candidates: Vec<TargetRef>,
        scope_unknown: bool,
    ) -> Result<PendingPrivacyOperation> {
        let tx = self.conn.unchecked_transaction()?;
        let p = self.privacy_operation(scope, op)?;
        if p.revision != expected_revision
            || matches!(p.status, PrivacyStatus::Applied | PrivacyStatus::Cancelled)
        {
            return Err(MemoryError::Conflict);
        }
        if candidates.is_empty() && !scope_unknown {
            return Err(MemoryError::InvalidInput);
        }
        let (targets, fps) = self.expand_targets(scope, &candidates)?;
        self.conn.execute("UPDATE memory_rules SET targets_json=?,fingerprints_json=?,scope_unknown=?,status=?,failure_code=NULL,operation_revision=operation_revision+1,updated_at=? WHERE bot_id=? AND operation_id=?",params![encode(&targets)?,encode(&fps)?,scope_unknown,if scope_unknown{"blocked_until_resolution"}else{"awaiting_confirmation"},now(),scope.id(),op])?;
        self.invalidate(scope)?;
        let p = self.privacy_operation(scope, op)?;
        tx.commit()?;
        Ok(p)
    }
    /// Failure keeps the previous provisional restriction; callers supply a non-sensitive code.
    pub fn fail_privacy(
        &self,
        scope: &BotScope,
        op: &str,
        expected_revision: i64,
        code: &str,
    ) -> Result<PendingPrivacyOperation> {
        if code.is_empty()
            || code.len() > 64
            || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(MemoryError::InvalidInput);
        }
        let tx = self.conn.unchecked_transaction()?;
        let p = self.privacy_operation(scope, op)?;
        if p.status == PrivacyStatus::Failed
            && p.revision == expected_revision
            && p.failure_code.as_deref() == Some(code)
        {
            tx.commit()?;
            return Ok(p);
        }
        if p.revision != expected_revision
            || matches!(p.status, PrivacyStatus::Applied | PrivacyStatus::Cancelled)
        {
            return Err(MemoryError::Conflict);
        }
        self.conn.execute("UPDATE memory_rules SET status='failed',failure_code=?,operation_revision=operation_revision+1,updated_at=? WHERE bot_id=? AND operation_id=?",params![code,now(),scope.id(),op])?;
        self.invalidate(scope)?;
        let p = self.privacy_operation(scope, op)?;
        tx.commit()?;
        Ok(p)
    }
    pub fn pending_operations(&self, scope: &BotScope) -> Result<Vec<PendingPrivacyOperation>> {
        self.versions(scope)?;
        let ids=self.conn.prepare("SELECT operation_id FROM memory_rules WHERE bot_id=? AND status NOT IN ('applied','cancelled') ORDER BY created_at,operation_id")?.query_map([scope.id()],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        ids.iter()
            .map(|op| self.privacy_operation(scope, op))
            .collect()
    }
    pub fn cancel_privacy(&self, scope: &BotScope, op: &str) -> Result<MutationReceipt> {
        let tx = self.conn.unchecked_transaction()?;
        let p = self.privacy_operation(scope, op)?;
        if p.status == PrivacyStatus::Applied {
            return Err(MemoryError::Conflict);
        }
        if p.status != PrivacyStatus::Cancelled {
            self.conn.execute("UPDATE memory_rules SET status='cancelled',operation_revision=operation_revision+1,updated_at=? WHERE bot_id=? AND operation_id=?",params![now(),scope.id(),op])?;
            self.invalidate(scope)?;
        }
        let receipt = self.receipt(scope, op, PrivacyStatus::Cancelled, vec![])?;
        self.save_receipt(scope, &receipt)?;
        tx.commit()?;
        Ok(receipt)
    }
    pub fn confirm_privacy(
        &self,
        scope: &BotScope,
        op: &str,
        selected: Vec<TargetRef>,
    ) -> Result<MutationReceipt> {
        let tx = self.conn.unchecked_transaction()?;
        let p = self.privacy_operation(scope, op)?;
        if p.status == PrivacyStatus::Cancelled {
            return Err(MemoryError::Conflict);
        }
        if p.status == PrivacyStatus::Applied {
            let confirmation: Option<String> = self.conn.query_row(
                "SELECT confirmation_json FROM memory_rules WHERE bot_id=? AND operation_id=?",
                params![scope.id(), op],
                |r| r.get(0),
            )?;
            if confirmation.as_deref() != Some(encode(&selected)?.as_str()) {
                return Err(MemoryError::Conflict);
            }
            let old: String = self.conn.query_row(
                "SELECT result_json FROM memory_rules WHERE bot_id=? AND operation_id=?",
                params![scope.id(), op],
                |r| r.get(0),
            )?;
            tx.commit()?;
            return decode(&old);
        }
        if selected.is_empty() || selected.iter().any(|s| !p.candidates.contains(s)) {
            return Err(MemoryError::InvalidInput);
        }
        let (targets, fps) = self.expand_targets(scope, &selected)?;
        self.conn.execute("UPDATE memory_rules SET status='applied',selected_json=?,confirmation_json=?,fingerprints_json=?,scope_unknown=0,failure_code=NULL,operation_revision=operation_revision+1,updated_at=? WHERE bot_id=? AND operation_id=?",params![encode(&targets)?,encode(&selected)?,encode(&fps)?,now(),scope.id(),op])?;
        self.invalidate(scope)?;
        let ids = self.sanitize(scope)?;
        let receipt = self.receipt(scope, op, PrivacyStatus::Applied, ids)?;
        self.save_receipt(scope, &receipt)?;
        tx.commit()?;
        Ok(receipt)
    }
}
