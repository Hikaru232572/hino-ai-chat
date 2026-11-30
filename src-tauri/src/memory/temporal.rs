use super::{
    privacy::Restrictions,
    store::{decode, encode, label, MemoryStore},
    types::*,
};
use chrono::{DateTime, FixedOffset, Utc};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionReason {
    LegacySnapshot,
    Created,
    Confirmed,
    EvidenceChanged,
    StateChange,
    Supplement,
    Corrected,
    Revoked,
}

#[derive(Clone, Debug, Default)]
pub struct TemporalRead {
    /// UTC microseconds. None selects the currently recorded head.
    pub known_at_us: Option<i64>,
    /// Optional independently selected time in the claim's valid interval.
    pub effective_at: Option<DateTime<FixedOffset>>,
}

#[derive(Clone, Debug)]
pub struct RecordedMemory {
    pub memory: MemoryItem,
    pub known_from_us: i64,
    pub known_until_us: Option<i64>,
    pub reason: RevisionReason,
}

pub(crate) struct VersionCheckpoint {
    snapshot: RecordedMemory,
    groups: Vec<String>,
}

fn intersects(earlier: &[String], current: &[String]) -> bool {
    earlier.iter().any(|group| current.contains(group))
}

fn covers(memory: &MemoryItem, effective: Option<DateTime<FixedOffset>>) -> Result<bool> {
    let Some(effective) = effective else {
        return Ok(true);
    };
    let parse = |value: Option<&str>| {
        value
            .map(DateTime::parse_from_rfc3339)
            .transpose()
            .map_err(|_| MemoryError::Database)
    };
    let from = parse(memory.valid_from.as_deref())?;
    let to = parse(memory.valid_to.as_deref())?;
    Ok(from.is_none_or(|from| effective >= from) && to.is_none_or(|to| effective < to))
}

impl MemoryStore<'_> {
    /// Allocate a strictly increasing wall-clock coordinate inside the caller's
    /// write transaction. Related writes share the allocated value.
    pub(crate) fn next_memory_time(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "UPDATE memory_authority_clock SET last_us=max(last_us+1,?1) WHERE id=1 RETURNING last_us",
            [Utc::now().timestamp_micros()],
            |r| r.get(0),
        )?)
    }

    fn recorded_head(&self, scope: &BotScope, id: &str) -> Result<RecordedMemory> {
        let item = self.inspect(scope, id)?;
        let (from, reason): (i64, String) = self.conn.query_row(
            "SELECT known_from_us,revision_reason FROM memory_items WHERE bot_id=? AND id=?",
            params![scope.id(), id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if from <= 0 {
            return Err(MemoryError::Database);
        }
        Ok(RecordedMemory {
            memory: item,
            known_from_us: from,
            known_until_us: None,
            reason: decode(&encode(&reason)?)?,
        })
    }

    pub(crate) fn checkpoint_version(
        &self,
        scope: &BotScope,
        id: &str,
    ) -> Result<VersionCheckpoint> {
        let snapshot = self.recorded_head(scope, id)?;
        let restricted = self.restrictions(scope)?;
        let groups = if restricted.holds.is_empty() {
            self.qualified_evidence(scope, &snapshot.memory, &restricted)?
                .groups
        } else {
            Vec::new()
        };
        Ok(VersionCheckpoint { snapshot, groups })
    }

    pub(crate) fn advance_version(
        &self,
        scope: &BotScope,
        id: &str,
        recorded_at: i64,
        reason: RevisionReason,
        prior: Option<VersionCheckpoint>,
    ) -> Result<()> {
        if let Some(prior) = prior {
            let from = prior.snapshot.known_from_us;
            if from > recorded_at
                || prior.snapshot.memory.bot_id != scope.id()
                || prior.snapshot.memory.id != id
            {
                return Err(MemoryError::Conflict);
            }
            if from < recorded_at && !prior.groups.is_empty() {
                self.conn.execute(
                    "INSERT INTO memory_item_history(
                        bot_id,memory_id,revision,known_from_us,known_until_us,revision_reason,snapshot_json,support_groups_json
                     ) VALUES(?,?,?,?,?,?,?,?)",
                    params![
                        scope.id(), id, prior.snapshot.memory.revision, from, recorded_at,
                        label(&prior.snapshot.reason)?, encode(&prior.snapshot.memory)?, encode(&prior.groups)?,
                    ],
                )?;
            }
        }
        if self.conn.execute(
            "UPDATE memory_items SET known_from_us=?,revision_reason=? WHERE bot_id=? AND id=?",
            params![recorded_at, label(&reason)?, scope.id(), id],
        )? != 1
        {
            return Err(MemoryError::NotFound);
        }
        Ok(())
    }

    pub fn read_version_at(
        &self,
        scope: &BotScope,
        id: &str,
        query: &TemporalRead,
    ) -> Result<Option<RecordedMemory>> {
        let tx = self.conn.unchecked_transaction()?;
        let restricted = self.restrictions(scope)?;
        if !restricted.holds.is_empty() {
            return Err(MemoryError::RequestBlocked(restricted.holds));
        }
        let head = self.recorded_head(scope, id)?;
        let groups = self
            .qualified_evidence(scope, &head.memory, &restricted)?
            .groups;
        let version = if groups.is_empty() {
            None
        } else if let Some(known) = query
            .known_at_us
            .filter(|known| *known < head.known_from_us)
        {
            self.archived_version_at(scope, id, known, &groups)?
        } else {
            Some(head)
        };
        let result = match version {
            Some(v)
                if !restricted.protects_topic(&v.memory)?
                    && covers(&v.memory, query.effective_at)? =>
            {
                Some(v)
            }
            _ => None,
        };
        tx.commit()?;
        Ok(result)
    }

    fn archived_version_at(
        &self,
        scope: &BotScope,
        id: &str,
        known: i64,
        groups: &[String],
    ) -> Result<Option<RecordedMemory>> {
        let row = self.conn.query_row(
            "SELECT known_from_us,known_until_us,revision,revision_reason,snapshot_json,support_groups_json
             FROM memory_item_history WHERE bot_id=?1 AND memory_id=?2 AND known_from_us<=?3 AND ?3<known_until_us
             ORDER BY known_from_us DESC LIMIT 1",
            params![scope.id(), id, known],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_,i64>(2)?, r.get::<_,String>(3)?,
                r.get::<_,String>(4)?, r.get::<_,String>(5)?)),
        ).optional()?;
        let Some((from, until, revision, reason, snapshot, proof)) = row else {
            return Ok(None);
        };
        if !intersects(&decode::<Vec<String>>(&proof)?, groups) {
            return Ok(None);
        }
        let memory: MemoryItem = decode(&snapshot)?;
        if memory.id != id || memory.bot_id != scope.id() || memory.revision != revision {
            return Err(MemoryError::Database);
        }
        Ok(Some(RecordedMemory {
            memory,
            known_from_us: from,
            known_until_us: Some(until),
            reason: decode(&encode(&reason)?)?,
        }))
    }

    pub(crate) fn prune_version_history(
        &self,
        scope: &BotScope,
        committed: &Restrictions,
    ) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT memory_id,revision,support_groups_json,snapshot_json FROM memory_item_history WHERE bot_id=? ORDER BY memory_id",
        )?;
        let history = stmt
            .query_map([scope.id()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut eligible: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (id, revision, proof, snapshot) in history {
            let groups = match eligible.entry(id.clone()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let head = self.inspect(scope, &id)?;
                    entry.insert(self.qualified_evidence(scope, &head, committed)?.groups)
                }
            };
            if !intersects(&decode::<Vec<String>>(&proof)?, groups)
                || committed.protects_topic(&decode::<MemoryItem>(&snapshot)?)?
            {
                self.conn.execute(
                    "DELETE FROM memory_item_history WHERE bot_id=? AND memory_id=? AND revision=?",
                    params![scope.id(), id, revision],
                )?;
            }
        }
        Ok(())
    }
}
