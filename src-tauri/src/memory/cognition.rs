use super::{
    cognition_rules::{observation, parse, Facet, Signal, Stance},
    privacy::Restrictions,
    remote::contains_credential,
    remote_audit::hmac,
    store::{digest, encode},
    BotScope, Epistemic, ExecutionInput, MemoryDraft, MemoryError, MemoryItem, MemoryStatus,
    MemoryStore, Result, RevisionReason, SourceInput, SupportKind,
};
use crate::models::now;
use chrono::{DateTime, FixedOffset, Utc};
use rusqlite::{params, OptionalExtension};
use std::collections::{BTreeSet, HashSet};

const VERSIONS: &str = "('cognition-goal-v1','cognition-thinking-v1','cognition-value-v1')";

struct SignalSource {
    id: String,
    body: String,
    conversation: String,
    seq: i64,
    recorded: DateTime<FixedOffset>,
}

fn observation_text(facet: Facet, scope: &str, value: &str) -> String {
    let scope = scope.to_lowercase();
    let value = value.to_lowercase();
    match facet {
        Facet::Goal => format!(
            "限域观察：用户在{scope}的独立情景中多次提到当前目标是{value}。此项记录目标意向。"
        ),
        Facet::Thinking => {
            format!("限域观察：用户在{scope}的独立情景中多次采用{value}的决策方式。")
        }
        Facet::Value => format!("限域观察：用户在{scope}的独立决策情景中多次优先考虑{value}。"),
    }
}

struct Witness<'a> {
    source: &'a SignalSource,
    family: String,
    day: chrono::NaiveDate,
}

fn choose_witnesses<'a, 'b>(
    candidates: &'b [Witness<'a>],
    minimum: usize,
    chosen: &mut Vec<&'b Witness<'a>>,
) -> bool {
    if chosen.len() == minimum {
        return true;
    }
    for (index, candidate) in candidates.iter().enumerate() {
        if candidates.len() - index < minimum - chosen.len() {
            break;
        }
        if chosen.iter().any(|old| {
            old.family == candidate.family
                || old.day == candidate.day
                || old.source.conversation == candidate.source.conversation
        }) {
            continue;
        }
        chosen.push(candidate);
        if choose_witnesses(&candidates[index + 1..], minimum, chosen) {
            return true;
        }
        chosen.pop();
    }
    false
}

// Check combinations of distinct event families, conversations and UTC
// days. Keep the proof search bounded and conservative for very large facets.
fn witnesses<'a>(supports: &[&'a SignalSource], minimum: usize) -> Vec<&'a SignalSource> {
    const MAX_PROOF_CANDIDATES: usize = 128;
    let mut seen = HashSet::new();
    let candidates: Vec<_> = supports
        .iter()
        .filter_map(|&source| {
            let family = parse(&source.body)?.event?;
            let day = source.recorded.with_timezone(&Utc).date_naive();
            seen.insert((family.clone(), source.conversation.as_str(), day))
                .then_some(Witness {
                    source,
                    family,
                    day,
                })
        })
        .take(MAX_PROOF_CANDIDATES)
        .collect();
    let mut chosen = Vec::new();
    choose_witnesses(&candidates, minimum, &mut chosen);
    chosen.into_iter().map(|witness| witness.source).collect()
}

impl MemoryStore<'_> {
    fn cognition_key(&self, scope: &BotScope, signal: &Signal<'_>) -> Result<String> {
        let secret: Vec<u8> =
            self.conn
                .query_row("SELECT key FROM memory_cognition_key", [], |r| r.get(0))?;
        Ok(hmac(
            &secret,
            format!(
                "cognition\0{}\0{}\0{}",
                scope.id(),
                signal.facet.version(),
                signal.scope.to_lowercase()
            )
            .as_bytes(),
        ))
    }

    fn pin_cognition_source(
        &self,
        scope: &BotScope,
        id: &str,
        key: &str,
        rev: i64,
        pin: &str,
        counter: bool,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO memory_cognition_signals(bot_id,message_id,facet_key,source_revision,source_digest,live_counter) VALUES(?,?,?,?,?,?)
             ON CONFLICT(bot_id,message_id) DO UPDATE SET facet_key=excluded.facet_key,source_revision=excluded.source_revision,
               source_digest=excluded.source_digest,live_counter=excluded.live_counter",
            params![scope.id(),id,key,rev,pin,counter],
        )?;
        Ok(())
    }

    fn live_counter_key(&self, scope: &BotScope, text: &str) -> Result<Option<String>> {
        let Some(signal) = parse(text).filter(|s| s.stance != Stance::Weak) else {
            return Ok(None);
        };
        let key = self.cognition_key(scope, &signal)?;
        let matches: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM memory_cognition_reviews r JOIN memory_items m
              ON m.bot_id=r.bot_id AND m.id=r.memory_id WHERE r.bot_id=? AND r.facet_key=?
              AND m.status='active' AND m.manual_lock=0 AND (lower(m.content)=lower(?3))=?4)",
            params![
                scope.id(),
                key,
                observation_text(signal.facet, signal.scope, signal.value),
                matches!(signal.stance, Stance::Correction | Stance::Change),
            ],
            |r| r.get(0),
        )?;
        Ok(matches.then_some(key))
    }

    pub(crate) fn is_live_cognition_counter(&self, scope: &BotScope, text: &str) -> Result<bool> {
        Ok(self.live_counter_key(scope, text)?.is_some())
    }

    /// Quarantine before egress without moving the prepared turn's versions.
    /// The ordinary organizer transaction subsequently records the durable verdict.
    pub(crate) fn quarantine_live_cognition_counter(
        &self,
        scope: &BotScope,
        id: &str,
        text: &str,
    ) -> Result<()> {
        let Some(key) = self.live_counter_key(scope, text)? else {
            return Ok(());
        };
        let source = self.evidence_message(scope, id)?;
        self.pin_cognition_source(
            scope,
            id,
            &key,
            source.revision,
            &digest(&source.content),
            true,
        )?;
        // Existing agent transcripts may contain this observation independently
        // of the freshly prepared wire. Use the usual Bot-scoped cleanup journal.
        self.conn
            .execute("DELETE FROM agent_sessions WHERE bot_id=?", [scope.id()])?;
        self.conn.execute(
            "UPDATE agent_contexts SET pending_cleanup=1 WHERE bot_id=?",
            [scope.id()],
        )?;
        let echo_ids = encode(&self.restrictions(scope)?.cognition_echoes)?;
        self.conn.execute(
            "UPDATE memory_jobs SET status='invalidated',error_code='cognition_changed',lease_owner=NULL,lease_until=NULL
             WHERE bot_id=? AND status IN ('pending','running','retry_wait')
               AND EXISTS(SELECT 1 FROM json_each(source_manifest) s JOIN json_each(?) m ON m.value=json_extract(s.value,'$.id'))",
            params![scope.id(),echo_ids],
        )?;
        Ok(())
    }

    pub(super) fn form_cognition(
        &self,
        scope: &BotScope,
        input: &ExecutionInput,
        recorded_at: i64,
    ) -> Result<()> {
        let restrictions = self.restrictions(scope)?;
        let mut keys = BTreeSet::new();
        for message in &input.messages {
            let id = &message.source.id;
            if message.source.role != "user" {
                continue;
            }
            let prior: Option<String> = self.conn.query_row(
                "SELECT facet_key FROM memory_cognition_signals WHERE bot_id=? AND message_id=?",
                params![scope.id(),id], |r| r.get(0),
            ).optional()?;
            keys.extend(prior);
            let signal = parse(&message.content);
            if let Some(signal) = signal.filter(|_| !restrictions.messages.contains(id)) {
                if !contains_credential(&message.content)
                    && !restrictions.contains_protected_text(&message.content)?
                    && self.live_source_matches(
                        scope,
                        id,
                        true,
                        Some(message.source.revision),
                        Some(&message.source.digest),
                    )?
                {
                    let key = self.cognition_key(scope, &signal)?;
                    self.pin_cognition_source(
                        scope,
                        id,
                        &key,
                        message.source.revision,
                        &message.source.digest,
                        false,
                    )?;
                    keys.insert(key);
                    continue;
                }
            }
            self.conn.execute(
                "DELETE FROM memory_cognition_signals WHERE bot_id=? AND message_id=?",
                params![scope.id(), id],
            )?;
        }
        if !keys.is_empty() {
            let restrictions = self.restrictions(scope)?;
            for key in keys {
                self.review_cognition(scope, &key, recorded_at, &restrictions)?;
            }
        }
        Ok(())
    }

    pub(super) fn reconsider_cognition(
        &self,
        scope: &BotScope,
        restriction: &Restrictions,
        recorded_at: i64,
    ) -> Result<()> {
        if restriction.messages.is_empty() && restriction.memories.is_empty() {
            return Ok(());
        }
        let messages = encode(&restriction.messages)?;
        let keys = self
            .conn
            .prepare(
                "SELECT facet_key FROM memory_cognition_signals
             WHERE bot_id=?1 AND message_id IN (SELECT value FROM json_each(?2))
             UNION SELECT facet_key FROM memory_cognition_reviews
             WHERE bot_id=?1 AND memory_id IN (SELECT value FROM json_each(?3))",
            )?
            .query_map(
                params![scope.id(), messages, encode(&restriction.memories)?],
                |r| r.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        self.conn.execute(
            "DELETE FROM memory_cognition_signals WHERE bot_id=? AND message_id IN (SELECT value FROM json_each(?))",
            params![scope.id(),messages],
        )?;
        for key in keys {
            self.review_cognition(scope, &key, recorded_at, restriction)?;
        }
        Ok(())
    }

    fn cognition_sources(
        &self,
        scope: &BotScope,
        key: &str,
        restrictions: &Restrictions,
    ) -> Result<Vec<SignalSource>> {
        let mut query = self.conn.prepare(
            "SELECT s.message_id,s.source_revision,s.source_digest,m.seq,m.created_at
             FROM memory_cognition_signals s JOIN messages m ON m.id=s.message_id
             JOIN conversations c ON c.id=m.conversation_id AND c.bot_id=s.bot_id
             WHERE s.bot_id=? AND s.facet_key=? AND s.live_counter=0 ORDER BY julianday(m.created_at),m.seq",
        )?;
        let rows = query.query_map(params![scope.id(), key], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let mut sources = Vec::new();
        for row in rows {
            let (id, revision, pin, seq, time) = row?;
            if restrictions.messages.contains(&id) {
                continue;
            }
            let message = match self.evidence_message(scope, &id) {
                Err(MemoryError::Restricted) => continue,
                other => other?,
            };
            if message.role != "user"
                || message.revision != revision
                || digest(&message.content) != pin
                || restrictions.contains_protected_text(&message.content)?
            {
                continue;
            }
            let Ok(recorded) = DateTime::parse_from_rfc3339(&time) else {
                continue;
            };
            if recorded > Utc::now() {
                continue;
            }
            sources.push(SignalSource {
                id,
                body: message.content,
                conversation: message.conversation_id,
                seq,
                recorded,
            });
        }
        Ok(sources)
    }

    fn review_cognition(
        &self,
        scope: &BotScope,
        key: &str,
        recorded_at: i64,
        restrictions: &Restrictions,
    ) -> Result<()> {
        let prior: Option<(Option<String>, i64)> = self.conn.query_row(
            "SELECT memory_id,blocked_through FROM memory_cognition_reviews WHERE bot_id=? AND facet_key=?",
            params![scope.id(),key], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;
        let (previous, mut blocked_through) = prior.unwrap_or_default();
        let old = previous
            .as_ref()
            .map(|id| self.inspect(scope, id))
            .transpose()?;
        let waiting_for_counter: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM memory_cognition_signals s JOIN messages m ON m.id=s.message_id
             LEFT JOIN message_ai_state a ON a.message_id=m.id
             WHERE s.bot_id=? AND s.facet_key=? AND s.live_counter=1
               AND coalesce(a.evidence_allowed,1)=1 AND s.source_revision=coalesce(a.revision,1))",
            params![scope.id(),key], |r| r.get(0),
        )?;
        if waiting_for_counter || old.as_ref().is_some_and(|item| item.manual_lock) {
            return Ok(());
        }
        let sources = self.cognition_sources(scope, key, restrictions)?;
        let signals: Vec<_> = sources
            .iter()
            .filter_map(|source| parse(&source.body).map(|signal| (source, signal)))
            .collect();

        let changes: Vec<_> = signals
            .iter()
            .filter(|(_, signal)| signal.stance == Stance::Change)
            .collect();
        let mut revoked = false;
        for (source, signal) in &signals {
            if signal.stance != Stance::Correction {
                continue;
            }
            let text = observation_text(signal.facet, signal.scope, signal.value);
            let ids = self.conn.prepare(
                "SELECT id FROM memory_items WHERE bot_id=? AND algorithm_version=? AND topic_key=? COLLATE NOCASE AND content=? COLLATE NOCASE
                 AND status IN ('active','superseded') AND manual_lock=0",
            )?.query_map(params![scope.id(),signal.facet.version(),signal.scope,text], |r| r.get::<_,String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if !ids.is_empty() {
                blocked_through = blocked_through.max(source.seq);
            }
            for id in ids {
                self.retire_cognition(scope, &self.inspect(scope, &id)?, recorded_at, None)?;
                revoked = true;
            }
        }

        // A stated change only closes a snapshot it actually names and follows.
        if let Some(old) = old
            .as_ref()
            .filter(|item| item.status == MemoryStatus::Active)
        {
            let supporting = self.qualified_evidence(scope, old, restrictions)?.sources;
            let boundary = changes.iter().find(|(source, signal)| {
                old.content.eq_ignore_ascii_case(&observation_text(
                    signal.facet,
                    signal.scope,
                    signal.value,
                )) && !supporting.is_empty()
                    && supporting.iter().all(|root| {
                        DateTime::parse_from_rfc3339(&root.source_time)
                            .is_ok_and(|at| at < source.recorded)
                    })
            });
            if let Some((source, _)) = boundary {
                let current = self.inspect(scope, &old.id)?;
                if current.status == MemoryStatus::Active {
                    self.retire_cognition(scope, &current, recorded_at, Some(source.recorded))?;
                    revoked = true;
                }
            }
        }
        let changed_before = |source: &SignalSource, signal: &Signal<'_>| {
            changes.iter().any(|(at, change)| {
                source.recorded <= at.recorded && change.value.eq_ignore_ascii_case(signal.value)
            })
        };
        let relevant: Vec<_> = signals
            .iter()
            .filter(|(source, signal)| {
                matches!(signal.stance, Stance::Support | Stance::Direct)
                    && !changed_before(source, signal)
            })
            .collect();
        let support: Vec<_> = relevant
            .iter()
            .copied()
            .filter(|(source, signal)| {
                signal.stance == Stance::Support && source.seq > blocked_through
            })
            .collect();
        let candidate = support.first().map(|(_, signal)| signal);
        let conflict = relevant.first().is_some_and(|(_, candidate)| {
            relevant
                .iter()
                .any(|(_, signal)| !signal.value.eq_ignore_ascii_case(candidate.value))
                || signals.iter().any(|(_, signal)| {
                    signal.stance == Stance::Correction
                        && signal.value.eq_ignore_ascii_case(candidate.value)
                })
        });
        if conflict {
            blocked_through = relevant
                .iter()
                .map(|(source, _)| source.seq)
                .fold(blocked_through, i64::max);
        }
        let chosen = candidate
            .filter(|_| !conflict)
            .map(|candidate| {
                let sources: Vec<_> = support.iter().map(|(source, _)| *source).collect();
                witnesses(&sources, candidate.facet.minimum())
            })
            .unwrap_or_default();

        let current = previous
            .as_ref()
            .map(|id| self.inspect(scope, id))
            .transpose()?;
        let enough = candidate.is_some_and(|signal| chosen.len() == signal.facet.minimum());
        let desired = candidate
            .filter(|_| enough)
            .map(|signal| observation_text(signal.facet, signal.scope, signal.value));
        let keep = match (&current, &desired) {
            (Some(item), Some(text))
                if item.status == MemoryStatus::Active && &item.content == text =>
            {
                !self
                    .qualified_evidence(scope, item, restrictions)?
                    .groups
                    .is_empty()
            }
            _ => false,
        };
        if let Some(item) = current
            .as_ref()
            .filter(|item| !keep && item.status == MemoryStatus::Active)
        {
            self.retire_cognition(scope, item, recorded_at, None)?;
            revoked = true;
        }
        let mut memory = if keep { previous.clone() } else { None };
        let mut rejected = false;
        if !keep {
            if let (Some(signal), Some(text)) = (candidate, desired) {
                let mut draft = MemoryDraft::fact(
                    &text,
                    chosen
                        .iter()
                        .map(|source| SourceInput::Message {
                            message_id: source.id.clone(),
                            support: SupportKind::Partial,
                        })
                        .collect(),
                );
                draft.topic_key = Some(signal.scope.to_string());
                draft.algorithm_version = signal.facet.version().to_owned();
                if signal.facet == Facet::Goal {
                    draft.epistemic = Epistemic::Plan;
                }
                if restrictions.holds.is_empty() && !restrictions.contains_protected_text(&text)? {
                    match self.insert(scope, &draft, false, None, recorded_at) {
                        Ok(id) => memory = Some(id),
                        Err(MemoryError::Restricted | MemoryError::Conflict) => rejected = true,
                        Err(e) => return Err(e),
                    }
                } else {
                    rejected = true;
                }
            }
        }
        let (status, reason) = if memory.is_some() {
            ("available", "independent_support")
        } else if conflict {
            ("needs_review", "counter")
        } else if signals.iter().any(|(source, signal)| {
            signal.stance == Stance::Support && changed_before(source, signal)
        }) {
            ("pending", "state_change")
        } else if rejected || previous.is_some() {
            ("withdrawn", "restricted")
        } else {
            ("pending", "insufficient")
        };
        self.conn.execute(
            "INSERT INTO memory_cognition_reviews(bot_id,facet_key,memory_id,status,reason,reviewed_at,blocked_through) VALUES(?,?,?,?,?,?,?)
             ON CONFLICT(bot_id,facet_key) DO UPDATE SET memory_id=excluded.memory_id,status=excluded.status,reason=excluded.reason,
               reviewed_at=excluded.reviewed_at,blocked_through=excluded.blocked_through",
            params![scope.id(),key,memory,status,reason,recorded_at,blocked_through],
        )?;
        if revoked {
            self.prune_committed_version_history(scope)?;
        }
        Ok(())
    }

    fn retire_cognition(
        &self,
        scope: &BotScope,
        item: &MemoryItem,
        recorded_at: i64,
        effective_to: Option<DateTime<FixedOffset>>,
    ) -> Result<()> {
        if let Some(at) = effective_to {
            let prior = self.checkpoint_version(scope, &item.id)?;
            self.conn.execute(
                "UPDATE memory_items SET status='superseded',valid_to=?,revision=revision+1,updated_at=? WHERE bot_id=? AND id=?",
                params![at.to_rfc3339(),now(),scope.id(),item.id],
            )?;
            self.advance_version(
                scope,
                &item.id,
                recorded_at,
                RevisionReason::StateChange,
                Some(prior),
            )?;
        } else {
            self.conn.execute(
                "UPDATE memory_items SET status='invalid',content='',topic_key=NULL,revision=revision+1,updated_at=? WHERE bot_id=? AND id=?",
                params![now(),scope.id(),item.id],
            )?;
            self.advance_version(scope, &item.id, recorded_at, RevisionReason::Revoked, None)?;
        }
        self.conn.execute(
            "UPDATE bot_memory_state SET data_revision=data_revision+1,privacy_epoch=privacy_epoch+1 WHERE bot_id=?",
            [scope.id()],
        )?;
        self.conn.execute(
            "UPDATE memory_jobs SET status='invalidated',error_code='cognition_changed',lease_owner=NULL,lease_until=NULL
             WHERE bot_id=? AND status IN ('pending','retry_wait')",
            [scope.id()],
        )?;
        Ok(())
    }

    // Mirror revoked/source-stale observations into the existing dependency walk.
    // Past goals can still be looked up as historical evidence, but their
    // assistant echoes cannot re-enter ordinary recent context.
    pub(super) fn restrict_cognition_dependencies(
        &self,
        scope: &BotScope,
        restrictions: &mut Restrictions,
        include_pending: bool,
    ) -> Result<()> {
        let mut pending = self.conn.prepare(
            "SELECT s.message_id,s.source_revision,s.source_digest,r.memory_id
             FROM memory_cognition_signals s JOIN memory_cognition_reviews r USING(bot_id,facet_key)
             WHERE s.bot_id=? AND ?2 AND s.live_counter=1 AND r.memory_id IS NOT NULL",
        )?;
        for row in pending.query_map(params![scope.id(), include_pending], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })? {
            let (source, rev, pin, memory) = row?;
            if !restrictions.messages.contains(&source)
                && self.live_source_matches(scope, &source, true, Some(rev), Some(&pin))?
            {
                let live = self.evidence_message(scope, &source)?;
                if self.is_live_cognition_counter(scope, &live.content)? {
                    restrictions.memories.insert(memory);
                }
            }
        }
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id FROM memory_items WHERE bot_id=? AND algorithm_version IN {VERSIONS} AND manual_lock=0"
        ))?;
        let ids = stmt.query_map([scope.id()], |r| r.get::<_, String>(0))?;
        for id in ids {
            let id = id?;
            let item = self.inspect(scope, &id)?;
            let unavailable = observation(&item)
                && self
                    .qualified_evidence(scope, &item, restrictions)?
                    .groups
                    .is_empty();
            if unavailable {
                restrictions.memories.insert(id.clone());
            }
            if unavailable || item.status == MemoryStatus::Superseded {
                let mut links = self.conn.prepare(
                    "SELECT l.derived_ref FROM source_dependency_edges l WHERE l.bot_id=?1 AND l.kind='memory' AND l.source_ref=?2
                     UNION
                     SELECT sibling.id FROM source_dependency_edges l JOIN messages m ON m.id=l.derived_ref
                     JOIN messages sibling ON sibling.conversation_id=m.conversation_id AND sibling.turn_id=m.turn_id
                     WHERE l.bot_id=?1 AND l.kind='memory' AND l.source_ref=?2",
                )?;
                for derived in
                    links.query_map(params![scope.id(), id], |r| r.get::<_, String>(0))?
                {
                    let derived = derived?;
                    restrictions.cognition_echoes.insert(derived.clone());
                    restrictions.messages.insert(derived);
                }
            }
        }
        Ok(())
    }
}
