use super::{
    privacy::Restrictions,
    store::{digest, encode, label, MemoryStore},
    types::*,
};
use rusqlite::params;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct QualifiedEvidence {
    pub(crate) groups: Vec<String>,
    pub(crate) sources: Vec<SourceRef>,
}

impl MemoryStore<'_> {
    pub(crate) fn evidence_message(&self, scope: &BotScope, id: &str) -> Result<SourceMessage> {
        let source = self.raw_message(scope, id)?;
        let allowed: bool = self.conn.query_row(
            "SELECT coalesce((SELECT evidence_allowed FROM message_ai_state WHERE message_id=?),1)",
            [id],
            |row| row.get(0),
        )?;
        if !allowed {
            return Err(MemoryError::Restricted);
        }
        Ok(source)
    }

    pub(super) fn live_source_matches(
        &self,
        scope: &BotScope,
        reference: &str,
        user_required: bool,
        revision: Option<i64>,
        pin: Option<&str>,
    ) -> Result<bool> {
        match self.evidence_message(scope, reference) {
            Ok(live) if user_required && live.role != "user" => Ok(false),
            Ok(live) => match (revision, pin) {
                (Some(version), Some(hash)) => {
                    Ok(live.revision == version && digest(&live.content) == hash)
                }
                (None, None) => Ok(true), // Migration has no earlier revision to assert.
                _ => Err(MemoryError::Database),
            },
            Err(MemoryError::Restricted) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Add one cohort from a validated draft. Whole supports are alternatives;
    /// partial supports are jointly required within this cohort.
    pub(crate) fn attach_message_sources(
        &self,
        scope: &BotScope,
        memory: &str,
        sources: &[SourceInput],
    ) -> Result<usize> {
        let mut changes = 0;
        let mut partials = Vec::new();
        let mut complete = true;
        for SourceInput::Message {
            message_id,
            support,
        } in sources
        {
            let message = self.evidence_message(scope, message_id)?;
            let pin = digest(&message.content);
            changes += self.conn.execute(
                "INSERT INTO memory_sources(bot_id,memory_id,source_kind,source_ref,live_message_id,conversation_ref,source_time,support_kind,source_revision,source_digest)
                 SELECT ?1,?2,'message',id,id,conversation_id,created_at,?3,?4,?5 FROM messages WHERE id=?6
                 ON CONFLICT(bot_id,memory_id,source_ref) DO NOTHING",
                params![scope.id(), memory, label(support)?, message.revision, pin, message_id],
            )?;
            if *support == SupportKind::Partial {
                partials.push(message_id.as_str());
                let eligible: bool = self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM memory_sources WHERE bot_id=?1 AND memory_id=?2 AND source_ref=?3
                     AND source_kind='message' AND state='live' AND support_kind='partial'
                     AND ((source_revision=?4 AND source_digest=?5) OR (source_revision IS NULL AND source_digest IS NULL)))",
                    params![scope.id(), memory, message_id, message.revision, pin],
                    |row| row.get(0),
                )?;
                complete &= eligible;
            }
        }
        if complete && !partials.is_empty() {
            partials.sort_unstable();
            let group = format!("partial:{}", digest(&encode(&partials)?));
            changes += self.conn.execute(
                "INSERT INTO memory_support_groups(bot_id,memory_id,group_id,required_count) VALUES(?,?,?,?)
                 ON CONFLICT(bot_id,memory_id,group_id) DO NOTHING",
                params![scope.id(), memory, group, partials.len() as i64],
            )?;
            for source in partials {
                changes += self.conn.execute(
                    "INSERT INTO memory_support_members(bot_id,memory_id,group_id,source_ref) VALUES(?,?,?,?)
                     ON CONFLICT(bot_id,memory_id,group_id,source_ref) DO NOTHING",
                    params![scope.id(), memory, group, source],
                )?;
            }
        }
        Ok(changes)
    }

    pub(crate) fn qualified_evidence(
        &self,
        scope: &BotScope,
        item: &MemoryItem,
        restricted: &Restrictions,
    ) -> Result<QualifiedEvidence> {
        if item.bot_id != scope.id()
            || !matches!(item.status, MemoryStatus::Active | MemoryStatus::Superseded)
            || restricted.memories.contains(&item.id)
        {
            return Ok(QualifiedEvidence::default());
        }
        let fingerprint: String = self.conn.query_row(
            "SELECT content_fingerprint FROM memory_items WHERE bot_id=? AND id=?",
            params![scope.id(), item.id],
            |row| row.get(0),
        )?;
        if restricted.fingerprints.contains(&fingerprint) {
            let restored: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM memory_restore_grants g JOIN memory_sources s
                 ON s.bot_id=g.bot_id AND s.memory_id=g.memory_id AND s.source_kind='manual'
                 AND s.source_ref=g.operation_id AND s.state='live' WHERE g.bot_id=? AND g.memory_id=?)",
                params![scope.id(), item.id],
                |row| row.get(0),
            )?;
            if !item.manual_lock || !restored {
                return Ok(QualifiedEvidence::default());
            }
        }

        let sources: BTreeMap<_, _> = self
            .sources(scope, &item.id)?
            .into_iter()
            .map(|source| (source.source_ref.clone(), source))
            .collect();
        let mut statement = self.conn.prepare(
            "SELECT g.group_id,g.required_count,s.id,s.source_ref,s.source_revision,s.source_digest
             FROM memory_support_groups g JOIN memory_support_members m USING(bot_id,memory_id,group_id)
             JOIN memory_sources s USING(bot_id,memory_id,source_ref)
             WHERE g.bot_id=? AND g.memory_id=?
             AND g.required_count=(
                SELECT count(*) FROM memory_support_members n
                WHERE n.bot_id=g.bot_id AND n.memory_id=g.memory_id AND n.group_id=g.group_id
             )
             ORDER BY g.group_id,s.id",
        )?;
        let mut result = BTreeMap::new();
        let mut groups = BTreeMap::<String, (i64, Vec<(i64, &SourceRef)>)>::new();
        let mut rows = statement.query(params![scope.id(), item.id])?;
        while let Some(row) = rows.next()? {
            let group: String = row.get(0)?;
            let required: i64 = row.get(1)?;
            let id: i64 = row.get(2)?;
            let reference: String = row.get(3)?;
            let revision: Option<i64> = row.get(4)?;
            let pin: Option<String> = row.get(5)?;
            let source = sources.get(&reference).ok_or(MemoryError::Database)?;
            let members = groups
                .entry(group)
                .or_insert_with(|| (required, Vec::new()));
            if source.support == SupportKind::Context || source.state == "blocked" {
                continue;
            }
            let eligible = match source.source_kind.as_str() {
                "manual" => source.state == "live" && !super::cognition_rules::observation(item),
                "retained" => {
                    source.state == "retained" && !restricted.messages.contains(&reference)
                        && !super::cognition_rules::observation(item)
                }
                "message" => {
                    if source.state != "live" || restricted.messages.contains(&reference) {
                        false
                    } else {
                        self.live_source_matches(
                            scope,
                            &reference,
                            item.kind == MemoryKind::Fact,
                            revision,
                            pin.as_deref(),
                        )?
                    }
                }
                _ => return Err(MemoryError::Database),
            };
            if eligible {
                members.1.push((id, source));
            }
        }
        let mut accepted = Vec::new();
        for (group, (required, members)) in groups {
            if members.len() as i64 == required {
                accepted.push(group);
                result.extend(members);
            }
        }
        Ok(QualifiedEvidence {
            groups: accepted,
            sources: result.into_values().cloned().collect(),
        })
    }

    pub(crate) fn qualified_sources(
        &self,
        scope: &BotScope,
        item: &MemoryItem,
        restricted: &Restrictions,
    ) -> Result<Vec<SourceRef>> {
        if restricted.protects_topic(item)? {
            return Ok(Vec::new());
        }
        Ok(self.qualified_evidence(scope, item, restricted)?.sources)
    }

    pub(crate) fn memory_allowed(
        &self,
        scope: &BotScope,
        item: &MemoryItem,
        restricted: &Restrictions,
    ) -> Result<bool> {
        Ok(!self.qualified_sources(scope, item, restricted)?.is_empty())
    }
}
