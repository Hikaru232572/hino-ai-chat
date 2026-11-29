//! Durable formation windows, conservative global ledger, and atomic local commits.
use super::{
    store::{decode, digest, encode},
    *,
};
use crate::{
    db::Db,
    models::{id, now},
};
use chrono::{Local, TimeZone, Timelike};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};

type JResult<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
/// One memory extraction call may return up to 8 atomic changes; 1024 tokens
/// truncated real responses, so the cap now matches a full proposal.
const MEMORY_OUTPUT_CAP: usize = 4096;

// The proposal protocol can express at most eight changes. Keep a bound on
// new evidence, even when an unusually short conversation fits the byte cap.
const MAX_FORMATION_TURNS: usize = 8;
const TARGET_INPUT: usize = 6000;
const LIVE_MAX_WAIT: i64 = 23 * 3600 + 45 * 60;

#[derive(Clone, Copy)]
enum BatchPolicy {
    Adaptive,
    #[cfg(test)]
    Fixed(usize),
}
impl BatchPolicy {
    fn closes_before(self, input: &ExecutionInput, turns: usize, predicted_output: usize) -> bool {
        match self {
            Self::Adaptive => {
                turns > MAX_FORMATION_TURNS
                    || input.estimated_input() > TARGET_INPUT
                    || predicted_output > input.output_budget
            }
            #[cfg(test)]
            Self::Fixed(size) => turns > size,
        }
    }
}

struct FormationRange<'a> {
    conversation: &'a str,
    from: i64,
    limit: i64,
    consent: Option<&'a str>,
    repair_of: Option<&'a str>,
}

fn memory_output_budget(p: &crate::context::ModelProfile) -> usize {
    p.output_limit
        .unwrap_or(MEMORY_OUTPUT_CAP)
        .min(MEMORY_OUTPUT_CAP)
}
fn input_limit(p: &crate::context::ModelProfile) -> usize {
    let mut limit = 8192.min(p.input_limit.unwrap_or(8192));
    if let Some(w) = p.window {
        let margin = w.div_ceil(20).clamp(256, 4096);
        limit = limit.min(w.saturating_sub(memory_output_budget(p) + margin));
    }
    limit
}
pub fn memory_budget_day() -> String {
    budget_day_at(chrono::Utc::now().timestamp())
}
fn budget_day_at(unix: i64) -> String {
    Local
        .timestamp_opt(unix, 0)
        .single()
        .unwrap_or_else(Local::now)
        .format("%Y-%m-%d")
        .to_string()
}
const BACKFILL_RELEASE_HOUR: u32 = 20;

/// Find the first valid minute of the local budget window, including DST transitions.
fn local_budget_boundary(unix: i64, next_day: bool, hour: u32) -> i64 {
    let Some(current) = Local.timestamp_opt(unix, 0).single() else {
        return unix.saturating_add(86_400);
    };
    let date = current.date_naive();
    let date = if next_day {
        date.succ_opt().unwrap_or(date)
    } else {
        date
    };
    let Some(start) = date.and_hms_opt(hour, 0, 0) else {
        return unix.saturating_add(86_400);
    };
    (0..180)
        .find_map(|minutes| {
            let time = start.checked_add_signed(chrono::Duration::minutes(minutes))?;
            let candidate = Local.from_local_datetime(&time).earliest()?.timestamp();
            (candidate > unix).then_some(candidate)
        })
        .unwrap_or_else(|| unix.saturating_add(86_400))
}

pub(crate) fn next_memory_budget_day(unix: i64) -> i64 {
    local_budget_boundary(unix, true, 0)
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MemoryBudget {
    pub attempts: i64,
    pub input_reserved: i64,
    pub output_reserved: i64,
}
impl MemoryBudget {
    fn fits(&self, input: i64, output: i64, share: i64) -> bool {
        self.attempts < 20 / share
            && self.input_reserved.saturating_add(input) <= 160_000 / share
            && self.output_reserved.saturating_add(output) <= 20_000 / share
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryJobStatus {
    pub job_id: String,
    pub conversation_id: String,
    pub lane: String,
    pub from_seq: i64,
    pub to_seq: i64,
    pub status: String,
    pub error_code: Option<String>,
    pub retry_count: i64,
    pub next_run: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemorySettingsStatus {
    pub bot_id: String,
    pub enabled: bool,
    pub model_entry_id: Option<String>,
    pub auto_from_seq: Option<i64>,
    pub budget_day: String,
    pub budget: MemoryBudget,
    pub jobs: Vec<MemoryJobStatus>,
    pub ranges: Vec<MemoryConversationRange>,
    pub paused_reason: Option<String>,
    pub live_expires_at: Option<i64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryConversationRange {
    pub position: i64,
    pub conversation_id: String,
    pub title: String,
    pub first_seq: i64,
    pub last_seq: i64,
    pub message_count: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JobCommitReceipt {
    pub job_id: String,
    pub memory_ids: Vec<String>,
    pub consumed_seq: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<ExtractionDiagnostics>,
}

impl Db {
    pub fn memory_budget(&self, day: &str) -> JResult<MemoryBudget> {
        self.conn.query_row("SELECT attempts,input_reserved,output_reserved FROM memory_daily_budget WHERE budget_day=?",[day],|r|Ok(MemoryBudget{attempts:r.get(0)?,input_reserved:r.get(1)?,output_reserved:r.get(2)?})).optional().map(|v|v.unwrap_or_default()).map_err(err)
    }
    pub fn memory_settings(&self, bot: &str) -> JResult<MemorySettingsStatus> {
        let s = self.memory_store();
        let scope = s.scope(bot).map_err(err)?;
        let config = self
            .conn
            .query_row(
                "SELECT enabled,model_entry_id FROM memory_settings WHERE bot_id=?",
                [bot],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(err)?
            .unwrap_or((false, None));
        let baseline = self
            .conn
            .query_row(
                "SELECT auto_from_seq FROM bot_memory_state WHERE bot_id=?",
                [scope.id()],
                |r| r.get(0),
            )
            .map_err(err)?;
        let jobs=self.conn.prepare("SELECT job_id,conversation_id,lane,from_seq,to_seq,status,error_code,retry_count,next_run FROM memory_jobs WHERE bot_id=? ORDER BY rowid DESC LIMIT 50").map_err(err)?.query_map([bot],|r|Ok(MemoryJobStatus{job_id:r.get(0)?,conversation_id:r.get(1)?,lane:r.get(2)?,from_seq:r.get(3)?,to_seq:r.get(4)?,status:r.get(5)?,error_code:r.get(6)?,retry_count:r.get(7)?,next_run:r.get(8)?})).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        let day = memory_budget_day();
        let paused_reason = self
            .conn
            .query_row(
                "SELECT paused_reason FROM bot_memory_state WHERE bot_id=?",
                [bot],
                |r| r.get(0),
            )
            .map_err(err)?;
        let ranges = self.memory_history_ranges(bot, None)?;
        let live_expires_at = config.1.as_deref().and_then(|model| {
            self.memory_organizer_authorization(bot, model)
                .ok()
                .and_then(|route| route.expires_at)
        });
        Ok(MemorySettingsStatus {
            bot_id: bot.into(),
            enabled: config.0,
            model_entry_id: config.1,
            auto_from_seq: baseline,
            budget: self.memory_budget(&day)?,
            budget_day: day,
            jobs,
            ranges,
            paused_reason,
            live_expires_at,
        })
    }
    pub fn memory_history_ranges(
        &self,
        bot: &str,
        before: Option<i64>,
    ) -> JResult<Vec<MemoryConversationRange>> {
        self.memory_store().scope(bot).map_err(err)?;
        self.conn.prepare("SELECT c.id,c.title,min(m.seq),max(m.seq),count(*),c.rowid FROM conversations c JOIN messages m ON m.conversation_id=c.id WHERE c.bot_id=?1 AND (?2 IS NULL OR c.rowid<?2) GROUP BY c.id ORDER BY c.rowid DESC LIMIT 50").map_err(err)?.query_map(params![bot,before],|r|Ok(MemoryConversationRange{conversation_id:r.get(0)?,title:r.get(1)?,first_seq:r.get(2)?,last_seq:r.get(3)?,message_count:r.get(4)?,position:r.get(5)?})).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
    }
    pub fn configure_memory(&self, bot: &str, model: Option<&str>, enabled: bool) -> JResult<()> {
        self.memory_store().scope(bot).map_err(err)?;
        if enabled && model.is_none() {
            return Err("请独立选择整理模型。".into());
        }
        if let Some(m) = model {
            let (p, _) = self.profile_config(m).map_err(err)?;
            if enabled && (p.output_parameter.is_none() || p.output_limit.is_none()) {
                return Err("整理模型需要已验证的输出上限参数，请在模型预算中配置。".into());
            }
        }
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        tx.execute(
            "UPDATE bot_memory_state SET paused_reason=NULL WHERE bot_id=?",
            [bot],
        )
        .map_err(err)?;
        if enabled {
            tx.execute("UPDATE bot_memory_state SET auto_from_seq=(SELECT coalesce(max(m.seq),0) FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE c.bot_id=?1) WHERE bot_id=?1 AND auto_from_seq IS NULL",[bot]).map_err(err)?;
            let model = model.ok_or("请独立选择整理模型。")?;
            let route = self.organizer_route_for(model, &self.chat_endpoint(model)?)?;
            let newest_seq = tx.query_row(
                "SELECT coalesce(max(m.seq),0) FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE c.bot_id=?",
                [bot],
                |r| r.get::<_, i64>(0),
            ).map_err(err)?;
            self.grant_memory_remote(bot, "live", "", model, &route, Some(newest_seq))?;
        }
        tx.execute("INSERT INTO memory_settings(bot_id,model_entry_id,enabled,backfill_enabled) VALUES(?,?,?,?)
                    ON CONFLICT(bot_id) DO UPDATE SET model_entry_id=excluded.model_entry_id,enabled=excluded.enabled,
                    backfill_enabled=excluded.backfill_enabled,revision=revision+1",params![bot,model,enabled,enabled]).map_err(err)?;
        // Resume is explicit. In-flight configuration is never rebound silently.
        // Pause only active work; resume also invalidates paused work. Preserve history.
        tx.execute("UPDATE memory_jobs SET status=CASE WHEN ? THEN 'invalidated' ELSE 'paused' END,error_code=CASE WHEN ? THEN 'configuration_changed' ELSE 'user_paused' END,lease_owner=NULL,lease_until=NULL WHERE bot_id=? AND (status IN ('pending','running','retry_wait') OR (? AND status='paused'))",params![enabled,enabled,bot,enabled]).map_err(err)?;
        tx.commit().map_err(err)
    }
    pub fn authorize_memory_backfill(
        &self,
        bot: &str,
        conv: &str,
        from: i64,
        to: i64,
    ) -> JResult<String> {
        // Serialize check-and-insert across connections, not just the app mutex.
        // Keep historical rows intact; exact repeats return the existing grant.
        let tx =
            Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(err)?;
        if from < 0 || to <= from || self.conversation_bot(conv)? != bot {
            return Err("旧历史范围无效。".into());
        }
        let max: i64 = tx
            .query_row(
                "SELECT coalesce(max(seq),0) FROM messages WHERE conversation_id=?",
                [conv],
                |r| r.get(0),
            )
            .map_err(err)?;
        if to > max {
            return Err("范围超出当前消息。".into());
        }
        // Boundaries must not split a turn, including a future streaming completion.
        let split:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM messages a JOIN messages b ON a.conversation_id=b.conversation_id AND a.turn_id=b.turn_id WHERE a.conversation_id=?1 AND ((a.seq<=?2 AND b.seq>?2) OR (a.seq<=?3 AND b.seq>?3)))",params![conv,from,to],|r|r.get(0)).map_err(err)?;
        if split {
            return Err("请选择完整轮次范围。".into());
        }
        let existing: Option<String> = tx.query_row(
            "SELECT consent_id FROM memory_backfill_consent WHERE bot_id=? AND conversation_id=? AND from_seq=? AND to_seq=? ORDER BY rowid LIMIT 1",
            params![bot,conv,from,to], |r| r.get(0),
        ).optional().map_err(err)?;
        let consent = if let Some(consent) = existing {
            consent
        } else {
            let consent = id();
            tx.execute("INSERT INTO memory_backfill_consent(consent_id,bot_id,conversation_id,from_seq,to_seq,consumed_seq,created_at) VALUES(?,?,?,?,?,?,?)",params![consent,bot,conv,from,to,from,now()]).map_err(err)?;
            consent
        };
        let model = tx
            .query_row(
                "SELECT model_entry_id FROM memory_settings WHERE bot_id=?",
                [bot],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(err)?
            .flatten();
        if let Some(model) = model {
            let route = self.organizer_route_for(&model, &self.chat_endpoint(&model)?)?;
            self.grant_memory_remote(bot, "backfill", &consent, &model, &route, None)?;
            tx.execute(
                "UPDATE memory_settings SET backfill_enabled=1 WHERE bot_id=?",
                [bot],
            )
            .map_err(err)?;
            tx.execute("UPDATE memory_jobs SET status='invalidated',error_code='authorization_changed'
                        WHERE bot_id=? AND consent_id=? AND status='paused' AND error_code IN ('authorization_required','user_paused')",
                params![bot,consent],
            ).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(consent)
    }
    pub fn enqueue_memory_jobs(&self, unix: i64) -> JResult<()> {
        self.enqueue_memory_jobs_with_policy(unix, BatchPolicy::Adaptive)
    }

    fn enqueue_memory_jobs_with_policy(&self, unix: i64, policy: BatchPolicy) -> JResult<()> {
        let tx =
            Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(err)?;
        let configs = tx.prepare(
            "SELECT s.bot_id,s.model_entry_id,coalesce(b.auto_from_seq,0),s.enabled,s.backfill_enabled
             FROM memory_settings s JOIN bot_memory_state b ON b.bot_id=s.bot_id
             WHERE (s.enabled=1 OR s.backfill_enabled=1) AND s.model_entry_id IS NOT NULL
               AND b.paused_reason IS NULL ORDER BY s.rowid"
        ).map_err(err)?.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,bool>(3)?,r.get::<_,bool>(4)?))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        for (bot, model, baseline, live_enabled, backfill_enabled) in configs {
            let repairs = tx
                .prepare(
                    "SELECT j.job_id,j.conversation_id,j.from_seq,j.to_seq,j.consent_id
                 FROM memory_jobs j WHERE j.bot_id=?1 AND j.needs_rebuild=1
                  AND ((j.lane='live' AND ?2) OR (j.lane='backfill' AND ?3))
                  AND NOT EXISTS(SELECT 1 FROM memory_jobs r WHERE r.repair_of=j.job_id
                    AND r.status IN ('pending','running','retry_wait','paused'))
                 ORDER BY j.rowid LIMIT 20",
                )
                .map_err(err)?
                .query_map(params![bot, live_enabled, backfill_enabled], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                })
                .map_err(err)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(err)?;
            for (root, conv, from, limit, consent) in repairs {
                self.enqueue_range(
                    &bot,
                    &model,
                    FormationRange {
                        conversation: &conv,
                        from,
                        limit,
                        consent: consent.as_deref(),
                        repair_of: Some(&root),
                    },
                    policy,
                )?;
            }
            if live_enabled {
                let cutoff = self.organizer_after_seq(&bot, &model)?.unwrap_or(baseline);
                let convs = tx
                    .prepare(
                        "SELECT c.id,max(coalesce(p.consumed_seq,?2),?3)
                     FROM conversations c LEFT JOIN memory_progress p ON p.bot_id=c.bot_id
                        AND p.conversation_id=c.id AND p.lane='live'
                     WHERE c.bot_id=?1 ORDER BY c.rowid",
                    )
                    .map_err(err)?
                    .query_map(params![bot, baseline, cutoff], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                    })
                    .map_err(err)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(err)?;
                let mut live = vec![];
                let mut total_turns = 0;
                let mut oldest = i64::MAX;
                for (conv, from) in convs {
                    let (count,time):(i64,Option<i64>)=tx.query_row(
                        "SELECT count(*),min(CAST(strftime('%s',u.created_at) AS INTEGER))
                         FROM messages u WHERE u.conversation_id=? AND u.seq>? AND u.role='user' AND u.status='complete'
                          AND EXISTS(SELECT 1 FROM messages a WHERE a.conversation_id=u.conversation_id
                             AND a.turn_id=u.turn_id AND a.role='assistant' AND a.status<>'streaming')",
                        params![conv,from],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
                    if count == 0 {
                        continue;
                    }
                    total_turns += count;
                    oldest = oldest.min(time.unwrap_or(i64::MAX));
                    let continuation: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM memory_jobs WHERE conversation_id=?1
                         AND lane='live' AND status='succeeded' AND repair_of IS NULL AND to_seq=?2 AND batch_through>?2)",
                        params![conv,from], |r| r.get(0),
                    ).map_err(err)?;
                    live.push((conv, from, continuation));
                }
                for (conv, from, continuation) in live {
                    if total_turns >= 3
                        || unix.saturating_sub(oldest) >= LIVE_MAX_WAIT
                        || continuation
                    {
                        self.enqueue_range(
                            &bot,
                            &model,
                            FormationRange {
                                conversation: &conv,
                                from,
                                limit: i64::MAX,
                                consent: None,
                                repair_of: None,
                            },
                            policy,
                        )?;
                    }
                }
            }
            if backfill_enabled {
                let consents=tx.prepare("SELECT consent_id,conversation_id,consumed_seq,to_seq FROM memory_backfill_consent WHERE bot_id=? AND consumed_seq<to_seq ORDER BY rowid").map_err(err)?.query_map([&bot],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
                for (consent, conv, from, limit) in consents {
                    self.enqueue_range(
                        &bot,
                        &model,
                        FormationRange {
                            conversation: &conv,
                            from,
                            limit,
                            consent: Some(&consent),
                            repair_of: None,
                        },
                        policy,
                    )?;
                }
            }
        }
        tx.commit().map_err(err)
    }

    fn enqueue_range(
        &self,
        bot: &str,
        model: &str,
        range: FormationRange<'_>,
        policy: BatchPolicy,
    ) -> JResult<()> {
        let FormationRange {
            conversation: conv,
            from,
            limit,
            consent,
            repair_of,
        } = range;
        let lane = if consent.is_some() {
            "backfill"
        } else {
            "live"
        };
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM memory_jobs WHERE bot_id=?1 AND conversation_id=?2 AND lane=?3
             AND repair_of IS ?4 AND status IN ('pending','running','retry_wait','paused'))",
            params![bot,conv,lane,repair_of], |r| r.get(0),
        ).map_err(err)?;
        if exists {
            return Ok(());
        }
        let (profile, config) = self.profile_config(model).map_err(err)?;
        let store = self.memory_store();
        let scope = store.scope(bot).map_err(err)?;
        let versions = store.versions(&scope).map_err(err)?;
        let mut input = ExecutionInput {
            job_id: id(),
            bot_id: bot.into(),
            conversation_id: conv.into(),
            from_seq: from,
            to_seq: from,
            model_entry_id: model.into(),
            config_fingerprint: config,
            versions,
            sources: vec![],
            messages: vec![],
            candidates: vec![],
            lease_owner: String::new(),
            input_budget: input_limit(&profile),
            output_budget: memory_output_budget(&profile),
        };
        let mut failure = None;
        if profile.output_parameter.is_none() || profile.output_limit.is_none() {
            failure = Some("capability")
        }
        let turns=self.conn.prepare("SELECT turn_id,min(seq),max(seq) FROM messages WHERE conversation_id=? AND seq>? AND seq<=? GROUP BY turn_id ORDER BY min(seq) LIMIT 64").map_err(err)?.query_map(params![conv,from,limit],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        let restrictions = store.restrictions(&scope).map_err(err)?;
        let batch_through = turns.last().map_or(from, |(_, _, end)| *end);
        let mut selected_turns = 0;
        let mut predicted_output = 0;
        for (turn, _, end) in turns {
            let rows=self.conn.prepare("SELECT id,seq,coalesce(s.revision,1),m.role,m.status,m.created_at,length(CAST(m.content AS BLOB)),coalesce(s.evidence_allowed,1) FROM messages m LEFT JOIN message_ai_state s ON s.message_id=m.id WHERE m.conversation_id=? AND m.turn_id=? ORDER BY m.seq").map_err(err)?.query_map(params![conv,turn],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,i64>(6)?,r.get::<_,bool>(7)?))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            if rows.iter().any(|r| r.4 == "streaming") || !rows.iter().any(|r| r.3 == "assistant") {
                break;
            }
            if rows.iter().any(|r| r.1 <= from || r.1 > limit) {
                if input.to_seq == from {
                    failure = Some("split_turn");
                    input.to_seq = end;
                }
                break;
            }
            let before = input.messages.len();
            let mut blocked = false;
            for (mid, seq, revision, role, status, time, bytes, evidence) in rows {
                // Permanent privacy/cancellation and local-control qualifications
                // are deliberate exclusions, not unprocessed evidence. Provisional
                // rules (whose evidence flag is still true) keep the range paused.
                if !evidence || restrictions.cognition_echoes.contains(&mid) {
                    continue;
                }
                if restrictions.messages.contains(&mid) {
                    failure = Some("privacy");
                    blocked = true;
                    break;
                }
                if !["complete", "stopped"].contains(&status.as_str()) {
                    continue;
                }
                if bytes > 8192 {
                    failure = Some("input_too_large");
                    blocked = true;
                    break;
                }
                match store.raw_message(&scope, &mid) {
                    Ok(m) => {
                        let source = JobSource {
                            id: mid,
                            seq,
                            revision,
                            digest: digest(&m.content),
                            role,
                            status,
                            recorded_at: time,
                        };
                        input.messages.push(ExecutionMessage {
                            source,
                            content: m.content,
                        });
                    }
                    Err(MemoryError::Restricted) => {}
                    Err(e) => return Err(err(e)),
                }
            }
            if blocked {
                input.messages.truncate(before);
                if input.to_seq == from {
                    input.to_seq = end;
                } else {
                    failure = None;
                }
                break;
            }
            if input.estimated_input() > input.input_budget || input.messages.len() > 64 {
                input.messages.truncate(before);
                if input.to_seq == from {
                    failure = Some("input_too_large");
                    input.to_seq = end;
                }
                break;
            }
            let user_bytes = input.messages[before..]
                .iter()
                .filter(|m| m.source.role == "user")
                .map(|m| m.content.len())
                .sum::<usize>();
            let next_output = predicted_output
                + if user_bytes == 0 {
                    0
                } else {
                    (128 + user_bytes.saturating_sub(256).div_ceil(4)).min(512)
                };
            let next_turns = selected_turns + usize::from(user_bytes != 0);
            if repair_of.is_none()
                && input.to_seq > from
                && policy.closes_before(&input, next_turns, next_output)
            {
                input.messages.truncate(before);
                break;
            }
            selected_turns = next_turns;
            predicted_output = next_output;
            input.to_seq = end;
        }
        if repair_of.is_some() && input.to_seq != limit {
            // Never commit a partial repair as the replacement for a complete window.
            failure.get_or_insert("repair_window_too_large");
            input.to_seq = limit;
        }
        if input.to_seq <= from {
            return Ok(());
        }
        if !restrictions.holds.is_empty() {
            failure = Some("privacy")
        }
        input.sources = input.messages.iter().map(|m| m.source.clone()).collect();
        let work_key = digest(
            &encode(&(
                bot,
                conv,
                lane,
                consent,
                repair_of,
                from,
                input.to_seq,
                &input.sources,
                MEMORY_PROTOCOL_VERSION,
                "update-v2",
                failure,
            ))
            .map_err(err)?,
        );
        self.conn.execute(
            "INSERT INTO memory_jobs(job_id,bot_id,conversation_id,lane,from_seq,to_seq,source_manifest,
                privacy_epoch,data_revision,protocol_version,algorithm_version,config_fingerprint,model_entry_id,
                status,error_code,created_at,consent_id,work_key,repair_of,batch_through)
             VALUES(?,?,?,?,?,?,?,?,?,?,'update-v2',?,?,?,?,?,?,?,?,?)
             ON CONFLICT(work_key) WHERE work_key IS NOT NULL AND status<>'invalidated' DO NOTHING",
            params![input.job_id,bot,conv,lane,from,input.to_seq,encode(&input.sources).map_err(err)?,
                versions.privacy_epoch,versions.data_revision,MEMORY_PROTOCOL_VERSION,input.config_fingerprint,model,
                if failure.is_some(){"paused"}else{"pending"},failure,now(),
                consent,work_key,repair_of,batch_through],
        ).map_err(err)?;
        Ok(())
    }
    fn collect_organizer_candidates(&self, input: &mut ExecutionInput, query: &str) -> JResult<()> {
        if query.len() > 4096 {
            return Ok(());
        }
        let s = self.memory_store();
        let scope = s.scope(&input.bot_id).map_err(err)?;
        let restrictions = s.restrictions(&scope).map_err(err)?;
        let mut memories = vec![];
        // Explicitly quoted old facts must remain available to corrections even
        // when chat's current-state/lexical thresholds omit them.
        let exact=self.conn.prepare("SELECT id FROM memory_items WHERE bot_id=?1 AND status='active' AND length(content)>0 AND length(CAST(content AS BLOB))<=2048 AND (instr(?2,content)>0 OR (topic_key IS NOT NULL AND length(topic_key)>0 AND instr(?2,topic_key)>0)) ORDER BY manual_lock DESC,row_id DESC LIMIT 10").map_err(err)?.query_map(params![input.bot_id,query],|r|r.get::<_,String>(0)).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        for mid in exact {
            let m = s.inspect(&scope, &mid).map_err(err)?;
            if s.memory_allowed(&scope, &m, &restrictions).map_err(err)? {
                memories.push(m);
            }
        }
        match MemoryRetriever::search(&s, &scope, query, 10) {
            Ok(recall) => memories.extend(recall.items.into_iter().map(|i| i.memory)),
            Err(MemoryError::RequestBlocked(_) | MemoryError::Restricted) => return Ok(()),
            Err(e) => return Err(err(e)),
        }
        input.candidates.clear();
        for m in memories {
            if super::cognition_rules::observation(&m)
                || input.candidates.iter().any(|old| old.id == m.id) {
                continue;
            }
            input.candidates.push(m);
            if input.estimated_input() > input.input_budget {
                input.candidates.pop();
            }
            if input.candidates.len() == 10 {
                break;
            }
        }
        Ok(())
    }
    pub fn claim_memory_job(&self, session: &str, unix: i64) -> JResult<Option<ExecutionInput>> {
        let tx =
            Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(err)?;
        let busy: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM memory_jobs WHERE status='running')",
                [],
                |r| r.get(0),
            )
            .map_err(err)?;
        if busy {
            return Ok(None);
        }
        let jobs = tx.prepare(
            "SELECT j.job_id FROM memory_jobs j JOIN memory_settings s ON s.bot_id=j.bot_id
              JOIN bot_memory_state b ON b.bot_id=j.bot_id
              LEFT JOIN memory_formation_service f ON f.bot_id=j.bot_id
             WHERE (CASE WHEN j.lane='backfill' THEN s.backfill_enabled ELSE s.enabled END)=1
              AND b.paused_reason IS NULL AND j.status IN ('pending','retry_wait') AND j.next_run<=?1
             ORDER BY CASE WHEN j.source_manifest='[]' THEN 0 WHEN j.lane='explicit' THEN 1 ELSE 2 END,
                      coalesce(f.last_claim,0), CASE j.lane WHEN 'live' THEN 0 ELSE 1 END, j.rowid LIMIT 20"
        ).map_err(err)?.query_map([unix], |r| r.get::<_,String>(0)).map_err(err)?
            .collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
        for job in jobs {
            // A new lease token fences old work even if the session reclaims the same job.
            let owner = format!("{session}:{}", id());
            tx.execute("UPDATE memory_jobs SET status='running',lease_owner=?,lease_until=?,error_code=NULL,next_run=0 WHERE job_id=?",
                params![owner,unix.saturating_add(240).to_string(),job]).map_err(err)?;
            if let Ok(mut input) = self.load_memory_job(&job) {
                self.pin_memory_candidates(&mut input)?;
                if self.validate_memory_job(&input).is_ok() {
                    if !input.sources.is_empty() {
                        if let Some((reason, until)) = self.lease_attempt_wait(&input, unix)? {
                            tx.execute(
                                "UPDATE memory_jobs SET status='retry_wait',error_code=?,next_run=?,lease_owner=NULL,lease_until=NULL WHERE job_id=?",
                                params![reason.code(),until,job],
                            ).map_err(err)?;
                            continue;
                        }
                    }
                    tx.execute(
                        "INSERT INTO memory_formation_service(bot_id,last_claim)
                         SELECT ?1,coalesce(max(last_claim),0)+1 FROM memory_formation_service WHERE true
                         ON CONFLICT(bot_id) DO UPDATE SET last_claim=excluded.last_claim",
                        [&input.bot_id],
                    ).map_err(err)?;
                    tx.commit().map_err(err)?;
                    if input.sources.is_empty() {
                        let proposal = MemoryProposal {
                            protocol_version: MEMORY_PROTOCOL_VERSION,
                            job_id: input.job_id.clone(),
                            changes: vec![],
                        };
                        let plan = UpdatePolicy::validate(&input, proposal).map_err(err)?;
                        self.commit_memory_job(&input, plan)?;
                        return Ok(None);
                    }
                    return Ok(Some(input));
                }
            }
            tx.execute("UPDATE memory_jobs SET status='paused',error_code='stale_or_private',lease_owner=NULL,lease_until=NULL WHERE job_id=?",[job]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(None)
    }
    fn pin_memory_candidates(&self, input: &mut ExecutionInput) -> JResult<()> {
        let s = self.memory_store();
        let scope = s.scope(&input.bot_id).map_err(err)?;
        let versions = s.versions(&scope).map_err(err)?;
        let (_, config) = self.profile_config(&input.model_entry_id).map_err(err)?;
        if versions.privacy_epoch != input.versions.privacy_epoch
            || config != input.config_fingerprint
        {
            return Ok(());
        }
        // Pin fresh candidates at the lease boundary. An edited but unrelated
        // window must not leave older queued work with stale candidate evidence.
        let query = input
            .messages
            .iter()
            .filter(|m| m.source.role == "user")
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if !query.is_empty() {
            self.collect_organizer_candidates(input, &query)?;
        }
        let refs = input
            .candidates
            .iter()
            .map(|m| (&m.id, m.revision, digest(&encode(m).unwrap_or_default())))
            .collect::<Vec<_>>();
        input.versions.data_revision = versions.data_revision;
        self.conn.execute(
            "UPDATE memory_jobs SET data_revision=?,candidate_manifest=? WHERE job_id=? AND lease_owner=?",
            params![versions.data_revision,encode(&refs).map_err(err)?,input.job_id,input.lease_owner],
        ).map_err(err)?;
        Ok(())
    }

    fn load_memory_job(&self, job: &str) -> JResult<ExecutionInput> {
        let row=self.conn.query_row("SELECT bot_id,conversation_id,from_seq,to_seq,model_entry_id,config_fingerprint,privacy_epoch,data_revision,source_manifest,coalesce(lease_owner,'') FROM memory_jobs WHERE job_id=?",[job],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,i64>(6)?,r.get::<_,i64>(7)?,r.get::<_,String>(8)?,r.get::<_,String>(9)?))).map_err(err)?;
        let s = self.memory_store();
        let scope = s.scope(&row.0).map_err(err)?;
        let sources: Vec<JobSource> = decode(&row.8).map_err(err)?;
        let mut messages = vec![];
        for source in &sources {
            let m = s.raw_message(&scope, &source.id).map_err(err)?;
            messages.push(ExecutionMessage {
                source: source.clone(),
                content: m.content,
            });
        }
        let p = self.chat_profile(&row.4).map_err(err)?;
        Ok(ExecutionInput {
            job_id: job.into(),
            bot_id: row.0,
            conversation_id: row.1,
            from_seq: row.2,
            to_seq: row.3,
            model_entry_id: row.4,
            config_fingerprint: row.5,
            versions: ExpectedVersions {
                privacy_epoch: row.6,
                data_revision: row.7,
            },
            sources,
            messages,
            candidates: vec![],
            lease_owner: row.9,
            input_budget: input_limit(&p),
            output_budget: memory_output_budget(&p),
        })
    }
    pub fn validate_memory_job(&self, input: &ExecutionInput) -> JResult<()> {
        let s = self.memory_store();
        let scope = s.scope(&input.bot_id).map_err(err)?;
        if s.versions(&scope).map_err(err)? != input.versions
            || self.conversation_bot(&input.conversation_id)? != input.bot_id
        {
            return Err("stale".into());
        }
        let valid:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM memory_jobs j JOIN memory_settings s ON s.bot_id=j.bot_id WHERE job_id=? AND j.bot_id=? AND j.conversation_id=? AND j.from_seq=? AND j.to_seq=? AND j.status='running' AND j.lease_owner=? AND CAST(j.lease_until AS INTEGER)>? AND (CASE WHEN j.lane='backfill' THEN s.backfill_enabled ELSE s.enabled END)=1 AND s.model_entry_id=j.model_entry_id AND j.model_entry_id=? AND j.config_fingerprint=? AND j.source_manifest=?)",params![input.job_id,input.bot_id,input.conversation_id,input.from_seq,input.to_seq,input.lease_owner,chrono::Utc::now().timestamp(),input.model_entry_id,input.config_fingerprint,encode(&input.sources).map_err(err)?],|r|r.get(0)).map_err(err)?;
        if !valid {
            return Err("lease_or_configuration".into());
        }
        let (profile, config) = self.profile_config(&input.model_entry_id).map_err(err)?;
        if config != input.config_fingerprint
            || profile.output_parameter.is_none()
            || profile.output_limit.is_none()
            || input.output_budget != memory_output_budget(&profile)
            || input.input_budget != input_limit(&profile)
            || input.estimated_input() > input.input_budget
        {
            return Err("capability_or_budget".into());
        }
        s.check_chat_privacy(&scope, &input.conversation_id, None)
            .map_err(err)?;
        let restrictions = s.restrictions(&scope).map_err(err)?;
        if !restrictions.holds.is_empty() {
            return Err("privacy".into());
        }
        if input.messages.len() != input.sources.len() {
            return Err("source_manifest".into());
        }
        for (source, message) in input.sources.iter().zip(&input.messages) {
            if restrictions.messages.contains(&source.id) || source != &message.source {
                return Err("privacy".into());
            }
            let current = s.raw_message(&scope, &source.id).map_err(err)?;
            let meta:(i64,String,String,bool)=self.conn.query_row("SELECT m.seq,m.status,m.created_at,coalesce(s.evidence_allowed,1) FROM messages m LEFT JOIN message_ai_state s ON s.message_id=m.id WHERE m.id=?",[&source.id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(err)?;
            if current.conversation_id != input.conversation_id
                || current.revision != source.revision
                || current.role != source.role
                || digest(&current.content) != source.digest
                || message.content != current.content
                || meta.0 != source.seq
                || meta.1 != source.status
                || meta.2 != source.recorded_at
                || !meta.3
            {
                return Err("source_changed".into());
            }
        }
        let expected: String = self
            .conn
            .query_row(
                "SELECT candidate_manifest FROM memory_jobs WHERE job_id=?",
                [&input.job_id],
                |r| r.get(0),
            )
            .map_err(err)?;
        let actual = input
            .candidates
            .iter()
            .map(|m| (&m.id, m.revision, digest(&encode(m).unwrap_or_default())))
            .collect::<Vec<_>>();
        if encode(&actual).map_err(err)? != expected {
            return Err("candidate_changed".into());
        }
        for m in &input.candidates {
            if encode(&s.inspect(&scope, &m.id).map_err(err)?).map_err(err)?
                != encode(m).map_err(err)?
            {
                return Err("candidate_changed".into());
            }
            if !s
                .memory_allowed(
                    &scope,
                    &s.inspect(&scope, &m.id).map_err(err)?,
                    &restrictions,
                )
                .map_err(err)?
            {
                return Err("candidate_private".into());
            }
        }
        Ok(())
    }
    fn route_backoff(&self, route: &str, unix: i64) -> JResult<Option<i64>> {
        self.conn
            .query_row(
                "SELECT next_run FROM memory_organizer_backoff WHERE route_digest=? AND next_run>?",
                params![route, unix],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)
    }

    pub(crate) fn record_memory_rate_limit(&self, route: &str, until: i64) -> JResult<()> {
        self.conn
            .execute(
                "INSERT INTO memory_organizer_backoff(route_digest,next_run) VALUES(?,?)
             ON CONFLICT(route_digest) DO UPDATE SET next_run=max(next_run,excluded.next_run)",
                params![route, until],
            )
            .map_err(err)?;
        Ok(())
    }

    pub(crate) fn memory_attempt_wait(
        &self,
        permit: &remote::OrganizerPermit,
        disclosed: &ExecutionInput,
        unix: i64,
    ) -> JResult<Option<(ExecutionError, i64)>> {
        if let Some(until) = self.route_backoff(&permit.route_digest, unix)? {
            return Ok(Some((ExecutionError::RouteBackoff, until)));
        }
        let b = self.memory_budget(&budget_day_at(unix))?;
        let i = disclosed.estimated_input() as i64;
        let o = disclosed.output_budget as i64;
        if !b.fits(i, o, 1) {
            return Ok(Some((
                ExecutionError::DailyBudget,
                next_memory_budget_day(unix),
            )));
        }
        if permit.grant.purpose == "backfill"
            && !b.fits(i, o, 2)
            && Local
                .timestamp_opt(unix, 0)
                .single()
                .is_some_and(|t| t.hour() < BACKFILL_RELEASE_HOUR)
        {
            return Ok(Some((
                ExecutionError::BackfillReserve,
                local_budget_boundary(unix, false, BACKFILL_RELEASE_HOUR),
            )));
        }
        Ok(None)
    }

    fn lease_attempt_wait(
        &self,
        input: &ExecutionInput,
        unix: i64,
    ) -> JResult<Option<(ExecutionError, i64)>> {
        let Ok(endpoint) = self.chat_endpoint(&input.model_entry_id) else {
            return Ok(None);
        };
        let Ok(permit) = self.organizer_permit(input, &endpoint) else {
            return Ok(None);
        };
        let Ok(disclosed) = self.organizer_disclosure(input, &permit) else {
            return Ok(None);
        };
        self.memory_attempt_wait(&permit, &disclosed, unix)
    }

    pub fn reserve_memory_attempt(&self, input: &ExecutionInput, day: &str) -> JResult<String> {
        self.reserve_memory_attempt_with_audit(input, day, None)
    }
    pub(crate) fn reserve_memory_attempt_with_audit(
        &self,
        input: &ExecutionInput,
        day: &str,
        remote: Option<(&remote::OrganizerPermit, &[u8], &ExecutionInput)>,
    ) -> JResult<String> {
        let tx =
            Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(err)?;
        self.validate_memory_job(input)?;
        let unix = chrono::Utc::now().timestamp();
        let today = budget_day_at(unix);
        let day = if let Some((permit, _, disclosed)) = remote {
            if let Some((reason, _)) = self.memory_attempt_wait(permit, disclosed, unix)? {
                return Err(reason.code().into());
            }
            &today
        } else {
            day
        };
        if chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err() {
            return Err("budget_day".into());
        }
        let b = self.memory_budget(day)?;
        let i = remote
            .map(|(_, _, disclosed)| disclosed)
            .unwrap_or(input)
            .estimated_input() as i64;
        let o = input.output_budget as i64;
        if !b.fits(i, o, 1) {
            return Err("daily_budget".into());
        }
        tx.execute("INSERT INTO memory_daily_budget(budget_day,attempts,input_reserved,output_reserved) VALUES(?,1,?,?) ON CONFLICT(budget_day) DO UPDATE SET attempts=attempts+1,input_reserved=input_reserved+excluded.input_reserved,output_reserved=output_reserved+excluded.output_reserved",params![day,i,o]).map_err(err)?;
        let attempt = id();
        tx.execute("INSERT INTO memory_attempts(attempt_id,bot_id,job_id,budget_day,reserved_input,reserved_output,counting_mode,outcome) VALUES(?,?,?,?,?,?,'utf8_conservative','unknown')",params![attempt,input.bot_id,input.job_id,day,i,o]).map_err(err)?;
        if let Some((permit, payload, disclosed)) = remote {
            let sources: Vec<_> = disclosed
                .messages
                .iter()
                .map(|message| remote_audit::DeliverySource {
                    kind: "message",
                    id: &message.source.id,
                    revision: message.source.revision,
                    byte_from: 0,
                    byte_to: message.content.len(),
                })
                .chain(
                    disclosed
                        .candidates
                        .iter()
                        .map(|item| remote_audit::DeliverySource {
                            kind: "memory",
                            id: &item.id,
                            revision: item.revision,
                            byte_from: 0,
                            byte_to: item.content.len(),
                        }),
                )
                .collect();
            self.record_memory_delivery(remote_audit::Delivery {
                id: &attempt,
                bot: &input.bot_id,
                grant: &permit.grant,
                job_or_turn: &input.job_id,
                transport: "organizer_http",
                payload,
                sources: &sources,
            })?;
        }
        tx.commit().map_err(err)?;
        Ok(attempt)
    }
    pub fn finish_memory_attempt(
        &self,
        attempt: &str,
        outcome: &str,
        usage: Option<(Option<i64>, Option<i64>)>,
        status: Option<u16>,
    ) -> JResult<()> {
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        let (ri, ro, ui, uo): (i64, i64, Option<i64>, Option<i64>) = tx
            .query_row(
                "SELECT reserved_input,reserved_output,used_input,used_output FROM memory_attempts WHERE attempt_id=?",
                [attempt],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .map_err(err)?;
        let (i, o) = usage.unwrap_or((None, None));
        // Keep the reservation for unknown or malformed usage. Settle each field
        // once with the first valid report even when the proposal itself fails.
        let i = i.filter(|v| *v >= 0 && ui.is_none());
        let o = o.filter(|v| *v >= 0 && uo.is_none());
        let di = i.map_or(0, |v| v - ri);
        let do_ = o.map_or(0, |v| v - ro);
        if di != 0 || do_ != 0 {
            tx.execute("UPDATE memory_daily_budget SET input_reserved=max(0,input_reserved+?1),output_reserved=max(0,output_reserved+?2) WHERE budget_day=(SELECT budget_day FROM memory_attempts WHERE attempt_id=?3)",params![di,do_,attempt]).map_err(err)?;
        }
        tx.execute("UPDATE memory_attempts SET outcome=?,used_input=coalesce(?,used_input),used_output=coalesce(?,used_output),http_status=coalesce(?,http_status) WHERE attempt_id=?",params![outcome,i,o,status,attempt]).map_err(err)?;
        self.mark_memory_delivery(attempt, outcome, None)?;
        tx.commit().map_err(err)
    }
    pub fn fail_memory_job(
        &self,
        input: &ExecutionInput,
        error: ExecutionError,
        unix: i64,
    ) -> JResult<()> {
        let tx =
            Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(err)?;
        let retries: Option<i64> = tx.query_row(
            "SELECT retry_count FROM memory_jobs WHERE job_id=? AND status='running' AND lease_owner=?",
            params![input.job_id,input.lease_owner], |r| r.get(0),
        ).optional().map_err(err)?;
        let Some(retries) = retries else {
            return Ok(());
        };
        let retry_at = if retries == 0 {
            match error {
                ExecutionError::Network | ExecutionError::Server => {
                    let jitter = (uuid::Uuid::new_v4().as_u128() % 15) as i64;
                    Some(unix.saturating_add(60 + jitter))
                }
                ExecutionError::RateLimitedUntil(until) => Some(until),
                ExecutionError::RateLimitUnknown => Some(next_memory_budget_day(unix)),
                _ => None,
            }
        } else {
            None
        };
        let deferred = match error {
            ExecutionError::DailyBudget => Some(next_memory_budget_day(unix)),
            ExecutionError::BackfillReserve | ExecutionError::RouteBackoff => Some(
                self.lease_attempt_wait(input, unix)?
                    .map_or(unix.saturating_add(60), |(_, until)| until),
            ),
            _ => None,
        };
        let next = retry_at.or(deferred);
        let status = if next.is_some() {
            "retry_wait"
        } else if error == ExecutionError::Cancelled {
            "pending"
        } else {
            "paused"
        };
        tx.execute(
            "UPDATE memory_jobs SET status=?,error_code=?,retry_count=retry_count+?,next_run=?,lease_owner=NULL,lease_until=NULL
             WHERE job_id=? AND status='running' AND lease_owner=?",
            params![status,error.code(),i64::from(retry_at.is_some()),next.unwrap_or_default(),input.job_id,input.lease_owner],
        ).map_err(err)?;
        if matches!(
            error,
            ExecutionError::Auth
                | ExecutionError::Model
                | ExecutionError::Quota
                | ExecutionError::Capability
        ) {
            tx.execute(
                "UPDATE bot_memory_state SET paused_reason=? WHERE bot_id=?",
                params![error.code(), input.bot_id],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)
    }
    pub fn recover_memory_jobs(&self, session: &str) -> JResult<()> {
        // No successful receipt is retried; unknown attempts retain reservations.
        self.conn.execute("UPDATE memory_jobs SET status='pending',error_code='restart_recheck',lease_owner=NULL,lease_until=NULL WHERE status='running' AND (lease_owner IS NULL OR (lease_owner<>?1 AND substr(lease_owner,1,length(?1)+1)<>?1||':'))",[session]).map_err(err)?;
        Ok(())
    }
    pub fn pause_memory_jobs_on_exit(&self) -> JResult<()> {
        self.conn.execute("UPDATE memory_jobs SET status='pending',error_code='exit_recheck',lease_owner=NULL,lease_until=NULL WHERE status='running'",[]).map_err(err)?;
        Ok(())
    }
    pub fn retry_memory_job(&self, bot: &str, job: &str) -> JResult<()> {
        self.conn.execute("UPDATE bot_memory_state SET paused_reason=NULL WHERE bot_id=? AND EXISTS(SELECT 1 FROM memory_jobs WHERE job_id=? AND bot_id=? AND status='paused')",params![bot,job,bot]).map_err(err)?;
        // Explicit retry rebuilds from authoritative sources; never advances progress.
        self.conn.execute("UPDATE memory_jobs SET status='invalidated',error_code='user_retry',lease_owner=NULL,lease_until=NULL WHERE bot_id=? AND job_id=? AND status='paused'",params![bot,job]).map_err(err)?;
        Ok(())
    }
    pub fn record_memory_diagnostics(
        &self,
        input: &ExecutionInput,
        diagnostics: &ExtractionDiagnostics,
    ) -> JResult<()> {
        if diagnostics.job_id != input.job_id {
            return Err("diagnostic_job".into());
        }
        // A stale worker must never overwrite a successful receipt or new lease.
        let changed = self.conn.execute(
            "UPDATE memory_jobs SET result_json=? WHERE job_id=? AND bot_id=? AND status='running' AND lease_owner=?",
            params![encode(&serde_json::json!({"diagnostics":diagnostics})).map_err(err)?,input.job_id,input.bot_id,input.lease_owner],
        ).map_err(err)?;
        if changed != 1 {
            return Err("diagnostic_stale".into());
        }
        Ok(())
    }
    pub fn record_memory_response_diagnostics(
        &self,
        input: &ExecutionInput,
        attempt: &str,
        finish_reason: Option<&str>,
        finish_reason_state: &str,
    ) -> JResult<()> {
        // Closed failure metadata only: never the raw response, content or prompt.
        let changed = self.conn.execute(
            "UPDATE memory_jobs SET result_json=? WHERE job_id=? AND bot_id=? AND status='running' AND lease_owner=?",
            params![encode(&serde_json::json!({"response_diagnostics":{
                "failure_stage":"response_finish_reason",
                "finish_reason":finish_reason,
                "finish_reason_state":finish_reason_state,
                "attempt_id":attempt,
            }})).map_err(err)?,input.job_id,input.bot_id,input.lease_owner],
        ).map_err(err)?;
        if changed != 1 {
            return Err("diagnostic_stale".into());
        }
        Ok(())
    }
    pub fn commit_memory_job(
        &self,
        input: &ExecutionInput,
        plan: ValidatedUpdatePlan,
    ) -> JResult<JobCommitReceipt> {
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        let prior:Option<String>=tx.query_row("SELECT result_json FROM memory_jobs WHERE job_id=? AND bot_id=? AND status='succeeded'",params![input.job_id,input.bot_id],|r|r.get(0)).optional().map_err(err)?.flatten();
        if let Some(p) = prior {
            return decode(&p).map_err(err);
        }
        if plan.job_id != input.job_id {
            return Err("plan_job".into());
        }
        self.validate_memory_job(input)?;
        let s = self.memory_store();
        let scope = s.scope(&input.bot_id).map_err(err)?;
        let (lane, consent, repair): (String, Option<String>, Option<String>) = tx
            .query_row(
                "SELECT lane,consent_id,repair_of FROM memory_jobs WHERE job_id=?",
                [&input.job_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(err)?;
        let recorded_at = s.next_memory_time().map_err(err)?;
        let mut corrected = false;
        let mut ids = vec![];
        let mut saved_or_linked = std::collections::BTreeSet::new();
        for p in plan.changes {
            let c = p.change;
            s.check_draft(&scope, &c.draft, false).map_err(err)?;
            let duplicate = s.automatic_duplicate(&scope, &c.draft, true).map_err(err)?;
            let old = c
                .target
                .as_ref()
                .map(|t| s.require_reference(&scope, t).map_err(err))
                .transpose()?;
            let protected = old
                .as_ref()
                .is_some_and(|m| m.manual_lock || m.origin != "automatic");
            let locked_topic:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM memory_items WHERE bot_id=? AND topic_key=? AND status='active' AND (manual_lock=1 OR origin<>'automatic'))",params![input.bot_id,c.draft.topic_key],|r|r.get(0)).map_err(err)?;
            let was_duplicate = duplicate.is_some();
            let mid = if let Some(mid) = duplicate {
                if !p.pending && !protected && !locked_topic {
                    let before = s.checkpoint_version(&scope, &mid).map_err(err)?;
                    if let Some(root) = &repair {
                        s.remove_edited_support(&scope, &mid, root, &c.draft.sources)
                            .map_err(err)?;
                    }
                    let changed = s
                        .attach_message_sources(&scope, &mid, &c.draft.sources)
                        .map_err(err)?;
                    if changed > 0 {
                        saved_or_linked.insert(mid.clone());
                        tx.execute(
                            "UPDATE memory_items SET revision=revision+1,updated_at=? WHERE id=?",
                            params![now(), mid],
                        )
                        .map_err(err)?;
                        s.advance_version(
                            &scope,
                            &mid,
                            recorded_at,
                            RevisionReason::EvidenceChanged,
                            Some(before),
                        )
                        .map_err(err)?;
                        tx.execute("UPDATE bot_memory_state SET data_revision=data_revision+1 WHERE bot_id=?",[&input.bot_id]).map_err(err)?;
                    }
                }
                mid
            } else {
                let mid = s
                    .insert(&scope, &c.draft, false, None, recorded_at)
                    .map_err(err)?;
                saved_or_linked.insert(mid.clone());
                mid
            };
            if p.pending || protected || locked_topic {
                if !was_duplicate {
                    tx.execute(
                        "UPDATE memory_items SET status='pending' WHERE id=?",
                        [&mid],
                    )
                    .map_err(err)?;
                }
            } else if let Some(old) = old {
                if old.id == mid {
                    ids.push(mid);
                    continue;
                }
                let (state, reason, prior) = if c.action == ChangeAction::Correction {
                    s.restrict_automatic_correction(&scope, &old.reference(), &input.job_id)
                        .map_err(err)?;
                    corrected = true;
                    ("invalid", RevisionReason::Corrected, None)
                } else {
                    let reason = if c.action == ChangeAction::StateChange {
                        RevisionReason::StateChange
                    } else {
                        RevisionReason::Supplement
                    };
                    let before = s.checkpoint_version(&scope, &old.id).map_err(err)?;
                    ("superseded", reason, Some(before))
                };
                tx.execute("UPDATE memory_items SET status=?,valid_to=CASE WHEN ?='superseded' AND ? IS NOT NULL THEN ? ELSE valid_to END,revision=revision+1,updated_at=? WHERE id=? AND manual_lock=0 AND origin='automatic'",params![state,state,c.draft.valid_from,c.draft.valid_from,now(),old.id]).map_err(err)?;
                s.advance_version(&scope, &old.id, recorded_at, reason, prior)
                    .map_err(err)?;
                if !was_duplicate {
                    s.advance_version(&scope, &mid, recorded_at, reason, None)
                        .map_err(err)?;
                }
                tx.execute(
                    "UPDATE memory_items SET supersedes_id=? WHERE id=?",
                    params![old.id, mid],
                )
                .map_err(err)?;
            }
            ids.push(mid);
        }
        if corrected {
            s.prune_committed_version_history(&scope).map_err(err)?;
        }
        s.form_cognition(&scope, input, recorded_at).map_err(err)?;
        if let Some(root) = repair {
            if tx.execute("UPDATE memory_jobs SET needs_rebuild=0 WHERE job_id=? AND needs_rebuild=1", [root]).map_err(err)? != 1 {
                return Err("repair_conflict".into());
            }
        } else if lane == "live" {
            let baseline: i64 = tx
                .query_row(
                    "SELECT auto_from_seq FROM bot_memory_state WHERE bot_id=?",
                    [&input.bot_id],
                    |r| r.get(0),
                )
                .map_err(err)?;
            let current=tx.query_row("SELECT consumed_seq FROM memory_progress WHERE bot_id=? AND conversation_id=? AND lane='live'",params![input.bot_id,input.conversation_id],|r|r.get::<_,i64>(0)).optional().map_err(err)?.unwrap_or(baseline);
            let current = current.max(self.organizer_after_seq(&input.bot_id, &input.model_entry_id)?.unwrap_or(baseline));
            if current != input.from_seq {
                return Err("cursor_conflict".into());
            }
            tx.execute("INSERT INTO memory_progress(bot_id,conversation_id,lane,consumed_seq) VALUES(?,?,'live',?) ON CONFLICT(bot_id,conversation_id,lane) DO UPDATE SET consumed_seq=excluded.consumed_seq",params![input.bot_id,input.conversation_id,input.to_seq]).map_err(err)?;
        } else if lane == "backfill" && tx.execute("UPDATE memory_backfill_consent SET consumed_seq=? WHERE consent_id=? AND bot_id=? AND consumed_seq=?",params![input.to_seq,consent,input.bot_id,input.from_seq]).map_err(err)?!=1 {
            return Err("consent_conflict".into())
        }
        let mut diagnostics = plan.diagnostics;
        diagnostics.saved_or_linked_memories = Some(saved_or_linked.len());
        let receipt = JobCommitReceipt {
            job_id: input.job_id.clone(),
            memory_ids: ids,
            consumed_seq: input.to_seq,
            diagnostics: Some(diagnostics),
        };
        tx.execute("UPDATE memory_jobs SET status='succeeded',result_json=?,lease_owner=NULL,lease_until=NULL,error_code=NULL WHERE job_id=?",params![encode(&receipt).map_err(err)?,input.job_id]).map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(receipt)
    }
}

#[cfg(test)]
#[path = "phase3_replay.rs"]
mod phase3_replay;
