//! Persistent schedules and claims. Claimed runs use the normal interactive Agent path.
use crate::{
    agent_models::redact,
    chat::{self, AppState},
    db::Db,
    models::{id, ChatEvent},
};
use chrono::{DateTime, Days, Local, NaiveTime, SecondsFormat, TimeDelta, TimeZone, Utc};
use rusqlite::{params, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio_util::sync::CancellationToken;

const COLUMNS: &str = "id,bot_id,name,prompt,schedule_kind,schedule_value,workspace,agent_model_id,
    enabled,next_run_at,last_run_at,last_status,last_error,last_conversation_id,created_at,updated_at";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotAutomation {
    pub id: String,
    pub bot_id: String,
    pub name: String,
    pub prompt: String,
    pub schedule_kind: String,
    pub schedule_value: String,
    pub workspace: Option<String>,
    pub agent_model_id: Option<String>,
    pub enabled: bool,
    pub next_run_at: Option<String>,
    pub last_run_at: Option<String>,
    pub last_status: String,
    pub last_error: Option<String>,
    pub last_conversation_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotAutomationInput {
    pub id: Option<String>,
    pub bot_id: String,
    pub name: String,
    pub prompt: String,
    pub schedule_kind: String,
    pub schedule_value: String,
    pub workspace: Option<String>,
    pub agent_model_id: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRun {
    pub id: String,
    pub automation_id: String,
    pub conversation_id: Option<String>,
    pub status: String,
    pub summary_text: String,
    pub error: Option<String>,
    pub started_at: String,
    pub completed_at: Option<String>,
}

pub struct ClaimedAutomation {
    pub automation: BotAutomation,
    pub run_id: String,
    pub conversation_id: String,
    bound_model_id: Option<String>,
}

#[derive(Default)]
pub(crate) struct Runtime {
    stop: CancellationToken,
    claim_gate: Mutex<()>,
    running: AtomicUsize,
}

fn timestamp(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn parse_timestamp(value: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(value)
        .map(|date| date.with_timezone(&Utc))
        .map_err(|e| format!("时间须为带时区的 RFC3339：{e}"))
}

enum Schedule {
    Once(DateTime<Utc>),
    Interval(TimeDelta),
    Daily(NaiveTime),
}

impl Schedule {
    fn parse(kind: &str, value: &str) -> Result<Self, String> {
        match kind {
            "once" => Ok(Self::Once(parse_timestamp(value)?)),
            "interval" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                let minutes = value
                    .parse::<i64>()
                    .map_err(|_| "间隔须为 5–10080 的整数分钟。")?;
                if !(5..=10080).contains(&minutes) {
                    return Err("间隔须为 5–10080 的整数分钟。".into());
                }
                Ok(Self::Interval(TimeDelta::minutes(minutes)))
            }
            "daily"
                if value.len() == 5
                    && value.as_bytes()[2] == b':'
                    && value
                        .bytes()
                        .enumerate()
                        .all(|(i, b)| i == 2 || b.is_ascii_digit()) =>
            {
                NaiveTime::parse_from_str(value, "%H:%M")
                    .map(Self::Daily)
                    .map_err(|_| "每日时间须为 00:00–23:59。".into())
            }
            "interval" => Err("间隔须为 5–10080 的整数分钟。".into()),
            "daily" => Err("每日时间须为 00:00–23:59。".into()),
            _ => Err("无效的调度类型。".into()),
        }
    }

    fn next(&self, now: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
        match self {
            Self::Once(when) if *when > now => Ok(*when),
            Self::Once(_) => Err("单次运行时间须晚于当前时间。".into()),
            Self::Interval(interval) => now
                .checked_add_signed(*interval)
                .ok_or("下次运行时间超出范围。".into()),
            Self::Daily(time) => {
                let start = now.with_timezone(&Local).date_naive();
                // On a fall-back date use the earlier occurrence only. Skip dates
                // where the requested wall time does not exist.
                for offset in 0..=7 {
                    let day = start
                        .checked_add_days(Days::new(offset))
                        .ok_or("下次运行日期超出范围。")?;
                    if let Some(candidate) =
                        Local.from_local_datetime(&day.and_time(*time)).earliest()
                    {
                        let candidate = candidate.with_timezone(&Utc);
                        if candidate > now {
                            return Ok(candidate);
                        }
                    }
                }
                Err("本机时区无法确定未来的每日运行时间。".into())
            }
        }
    }
}

pub fn compute_next_run(kind: &str, value: &str, now: DateTime<Utc>) -> Result<String, String> {
    Ok(timestamp(Schedule::parse(kind, value)?.next(now)?))
}

fn automation_row(row: &Row<'_>) -> rusqlite::Result<BotAutomation> {
    Ok(BotAutomation {
        id: row.get(0)?,
        bot_id: row.get(1)?,
        name: row.get(2)?,
        prompt: row.get(3)?,
        schedule_kind: row.get(4)?,
        schedule_value: row.get(5)?,
        workspace: row.get(6)?,
        agent_model_id: row.get(7)?,
        enabled: row.get(8)?,
        next_run_at: row.get(9)?,
        last_run_at: row.get(10)?,
        last_status: row.get(11)?,
        last_error: row.get(12)?,
        last_conversation_id: row.get(13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
    })
}

fn db_error(error: rusqlite::Error) -> String {
    format!("自动化数据库操作失败：{error}")
}

impl Db {
    fn immediate(&self) -> Result<Transaction<'_>, String> {
        Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_error)
    }

    pub fn list_automations(&self, bot: Option<&str>) -> Result<Vec<BotAutomation>, String> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {COLUMNS} FROM bot_automations
            WHERE (?1 IS NULL OR bot_id=?1) ORDER BY created_at DESC,id"
            ))
            .map_err(db_error)?;
        let rows = stmt.query_map([bot], automation_row).map_err(db_error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db_error)
    }

    pub fn list_automation_runs(&self, automation: &str) -> Result<Vec<AutomationRun>, String> {
        let mut stmt = self.conn.prepare("SELECT id,automation_id,conversation_id,status,summary_text,
            error,started_at,completed_at FROM automation_runs WHERE automation_id=? ORDER BY started_at DESC,id")
            .map_err(db_error)?;
        let rows = stmt
            .query_map([automation], |row| {
                Ok(AutomationRun {
                    id: row.get(0)?,
                    automation_id: row.get(1)?,
                    conversation_id: row.get(2)?,
                    status: row.get(3)?,
                    summary_text: row.get(4)?,
                    error: row.get(5)?,
                    started_at: row.get(6)?,
                    completed_at: row.get(7)?,
                })
            })
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db_error)
    }

    fn automation(&self, id: &str) -> Result<BotAutomation, String> {
        self.conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM bot_automations WHERE id=?"),
                [id],
                automation_row,
            )
            .optional()
            .map_err(db_error)?
            .ok_or("自动化不存在。".into())
    }

    pub fn save_automation(&self, input: BotAutomationInput) -> Result<BotAutomation, String> {
        let BotAutomationInput {
            id: existing,
            bot_id,
            name,
            prompt,
            schedule_kind,
            schedule_value,
            workspace,
            agent_model_id,
            enabled,
        } = input;
        let name = name.trim();
        let prompt = prompt.trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err("请填写 1–80 字的自动化名称，勿使用控制字符。".into());
        }
        if prompt.is_empty()
            || prompt.chars().count() > 16000
            || crate::memory::remote::contains_credential(prompt)
        {
            return Err("任务须为 1–16000 字，且不得包含凭据。".into());
        }
        let workspace = workspace
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if let Some(workspace) = workspace {
            let path = Path::new(workspace);
            if workspace.chars().any(char::is_control) || !path.is_absolute() {
                return Err("执行目录须为不含控制字符的绝对路径。".into());
            }
            let info = std::fs::metadata(path).map_err(|e| format!("无法读取执行目录：{e}"))?;
            if !info.is_dir() {
                return Err("执行路径不是目录。".into());
            }
        }
        let agent = agent_model_id.as_deref().filter(|id| !id.is_empty());
        let schedule = Schedule::parse(&schedule_kind, &schedule_value)?;
        let now = Utc::now();
        let tx = self.immediate()?;
        self.bot(&bot_id)?;
        if let Some(agent) = agent {
            self.validate_agent_target(agent)?;
        }
        let old = existing
            .as_deref()
            .map(|id| self.automation(id))
            .transpose()?;
        let enabled = match (enabled, &old) {
            (Some(flag), _) => flag,
            (None, Some(old)) => old.enabled,
            (None, None) => true,
        };
        if old
            .as_ref()
            .is_some_and(|entry| entry.last_status == "running")
        {
            return Err("自动化正在运行，请等待结束再编辑。".into());
        }
        let next = match old.as_ref() {
            Some(old)
                if enabled
                    && old.enabled
                    && old.schedule_kind == schedule_kind
                    && old.schedule_value == schedule_value =>
            {
                old.next_run_at.clone()
            }
            _ if enabled => Some(timestamp(schedule.next(now)?)),
            _ => {
                if old.is_none() {
                    schedule.next(now)?;
                }
                None
            }
        };
        let time = timestamp(now);
        let id = if let Some(old) = old {
            tx.execute("UPDATE bot_automations SET bot_id=?,name=?,prompt=?,schedule_kind=?,schedule_value=?,
                workspace=?,agent_model_id=?,enabled=?,next_run_at=?,updated_at=? WHERE id=?",
                params![bot_id,name,prompt,schedule_kind,schedule_value,workspace,agent,enabled,next,time,old.id])
                .map_err(db_error)?;
            old.id
        } else {
            let id = id();
            tx.execute("INSERT INTO bot_automations(id,bot_id,name,prompt,schedule_kind,schedule_value,
                workspace,agent_model_id,enabled,next_run_at,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                params![id,bot_id,name,prompt,schedule_kind,schedule_value,workspace,agent,enabled,next,time,time])
                .map_err(db_error)?;
            id
        };
        let entry = self.automation(&id)?;
        tx.commit().map_err(db_error)?;
        Ok(entry)
    }

    pub fn toggle_automation(&self, id: &str, enabled: bool) -> Result<BotAutomation, String> {
        let tx = self.immediate()?;
        let entry = self.automation(id)?;
        if entry.enabled == enabled {
            tx.commit().map_err(db_error)?;
            return Ok(entry);
        }
        let now = Utc::now();
        let next = if enabled {
            Some(compute_next_run(
                &entry.schedule_kind,
                &entry.schedule_value,
                now,
            )?)
        } else {
            None
        };
        tx.execute(
            "UPDATE bot_automations SET enabled=?,next_run_at=?,updated_at=? WHERE id=?",
            params![enabled, next, timestamp(now), id],
        )
        .map_err(db_error)?;
        let entry = self.automation(id)?;
        tx.commit().map_err(db_error)?;
        Ok(entry)
    }

    fn delete_automation(&self, id: &str) -> Result<(), String> {
        let tx = self.immediate()?;
        if self.automation(id)?.last_status == "running" {
            return Err("自动化正在运行，请等待结束再删除。".into());
        }
        tx.execute("DELETE FROM bot_automations WHERE id=?", [id])
            .map_err(db_error)?;
        tx.commit().map_err(db_error)
    }

    pub fn claim_due_automations(
        &self,
        now_rfc3339: &str,
    ) -> Result<Vec<ClaimedAutomation>, String> {
        let now = parse_timestamp(now_rfc3339)?;
        let tx = self.immediate()?;
        let due = {
            let mut stmt = tx.prepare(&format!("SELECT {COLUMNS} FROM bot_automations
                WHERE enabled=1 AND next_run_at<=? AND last_status<>'running' ORDER BY next_run_at,id"))
                .map_err(db_error)?;
            let rows = stmt
                .query_map([timestamp(now)], automation_row)
                .map_err(db_error)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db_error)?
        };
        let claimed = due
            .into_iter()
            .map(|entry| self.claim(entry, now))
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit().map_err(db_error)?;
        Ok(claimed)
    }

    pub fn claim_automation_now(&self, automation: &str) -> Result<ClaimedAutomation, String> {
        let tx = self.immediate()?;
        let claim = self.claim(self.automation(automation)?, Utc::now())?;
        tx.commit().map_err(db_error)?;
        Ok(claim)
    }

    fn claim(&self, entry: BotAutomation, now: DateTime<Utc>) -> Result<ClaimedAutomation, String> {
        if entry.last_status == "running" {
            return Err("自动化已在运行。".into());
        }
        let schedule = Schedule::parse(&entry.schedule_kind, &entry.schedule_value)?;
        let enabled = entry.enabled && !matches!(schedule, Schedule::Once(_));
        let next = if enabled {
            Some(timestamp(schedule.next(now)?))
        } else {
            None
        };
        let child =
            self.new_bot_conversation_with_agent(&entry.bot_id, None, None, Some("agent_task"))?;
        let bound_model_id = entry.agent_model_id.clone().or(child.agent_model_id);
        let time = timestamp(now);
        let run = id();
        self.conn
            .execute(
                "UPDATE conversations SET title=?,agent_model_id=? WHERE id=?",
                params![entry.name, bound_model_id, child.id],
            )
            .map_err(db_error)?;
        self.conn
            .execute(
                "INSERT INTO automation_runs(id,automation_id,conversation_id,status,started_at)
            VALUES(?,?,?,'running',?)",
                params![run, entry.id, child.id, time],
            )
            .map_err(db_error)?;
        self.conn
            .execute(
                "UPDATE bot_automations SET last_status='running',last_run_at=?1,last_error=NULL,
            last_conversation_id=?2,next_run_at=?3,enabled=?4,updated_at=?1 WHERE id=?5",
                params![time, child.id, next, enabled, entry.id],
            )
            .map_err(db_error)?;
        Ok(ClaimedAutomation {
            automation: self.automation(&entry.id)?,
            run_id: run,
            conversation_id: child.id,
            bound_model_id,
        })
    }

    pub(crate) fn is_automation_child(&self, child: &str) -> Result<bool, String> {
        self.conn.query_row("SELECT EXISTS(SELECT 1 FROM automation_runs WHERE conversation_id=? AND status='running')",
            [child], |row| row.get(0)).map_err(db_error)
    }

    fn finish_automation(
        &self,
        claim: &ClaimedAutomation,
        status: &str,
        summary: &str,
        error: Option<&str>,
    ) -> Result<(), String> {
        let tx = self.immediate()?;
        let time = timestamp(Utc::now());
        if tx
            .execute(
                "UPDATE automation_runs SET status=?,summary_text=?,error=?,completed_at=?
            WHERE id=? AND automation_id=? AND status='running'",
                params![
                    status,
                    summary,
                    error,
                    time,
                    claim.run_id,
                    claim.automation.id
                ],
            )
            .map_err(db_error)?
            != 1
        {
            return Err("运行记录不存在或已结束。".into());
        }
        if tx
            .execute(
                "UPDATE bot_automations SET last_status=?,last_error=?,updated_at=?
            WHERE id=? AND last_status='running'",
                params![status, error, time, claim.automation.id],
            )
            .map_err(db_error)?
            != 1
        {
            return Err("自动化状态已变化。".into());
        }
        tx.commit().map_err(db_error)
    }

    pub(crate) fn recover_automations(&self) -> Result<(), String> {
        let tx = self.immediate()?;
        let time = timestamp(Utc::now());
        let error = "应用退出时自动化尚未完成。";
        tx.execute("UPDATE automation_runs SET status='stopped',error=?,completed_at=? WHERE status='running'",
            params![error,time]).map_err(db_error)?;
        tx.execute("UPDATE bot_automations SET last_status='stopped',last_error=?,updated_at=? WHERE last_status='running'",
            params![error,time]).map_err(db_error)?;
        tx.commit().map_err(db_error)
    }
}

fn safe_output(value: &str, key: &str) -> String {
    if crate::memory::remote::contains_credential(value) {
        return "[已隐藏包含凭据格式的内容]".into();
    }
    redact(value, key).trim().chars().take(1200).collect()
}

pub async fn execute(
    state: &AppState,
    claim: &ClaimedAutomation,
    cancel: CancellationToken,
    emit: &mut (dyn FnMut(ChatEvent) -> Result<(), String> + Send),
) -> Result<(), String> {
    if cancel.is_cancelled() {
        return state.with_db(|db| db.finish_automation(claim, "stopped", "", None));
    }
    let setup = state.with_db(|db| {
        let kind: String = db
            .conn
            .query_row(
                "SELECT session_kind FROM conversations WHERE id=?",
                [&claim.conversation_id],
                |row| row.get(0),
            )
            .map_err(db_error)?;
        if kind != "agent_task" {
            return Err("自动化必须在独立 Agent 任务会话执行。".into());
        }
        if let Some(id) = &claim.bound_model_id {
            db.validate_agent_target(id)?;
            if db
                .conversation_agent_model_id(&claim.conversation_id)?
                .as_deref()
                != Some(id)
            {
                return Err("自动化认领的模型已变化。".into());
            }
        }
        db.set_conversation_workspace(
            &claim.conversation_id,
            claim.automation.workspace.as_deref(),
        )?;
        let model = db.conversation_agent_model(&claim.conversation_id)?;
        if !model.api_key.is_empty() && claim.automation.prompt.contains(&model.api_key) {
            return Err("自动化任务包含模型凭据。".into());
        }
        Ok(model.api_key)
    });
    let key = match setup {
        Ok(key) => key,
        Err(error) => {
            return state.with_db(|db| {
                db.finish_automation(claim, "failed", "", Some(&safe_output(&error, "")))
            })
        }
    };
    let mut final_event = None;
    let mut summary = String::new();
    let result = chat::send_automation_events(
        state,
        &claim.conversation_id,
        &claim.automation.prompt,
        cancel.clone(),
        &mut |event| {
            if event.kind == "agent_conclusion" {
                summary = event.delta.ok_or("自动化结论事件缺少内容。")?;
                return Ok(());
            }
            if matches!(
                event.kind.as_str(),
                "finished" | "failed" | "blocked" | "stopped" | "privacy_cancelled"
            ) {
                final_event = Some((event.kind.clone(), event.error.clone()));
            }
            emit(event)
        },
    )
    .await;
    let (status, error) = match (result, final_event) {
        (Err(error), _) => ("failed", Some(error)),
        (Ok(()), Some((kind, error))) if kind == "finished" => ("complete", error),
        (Ok(()), Some((kind, error)))
            if matches!(kind.as_str(), "stopped" | "privacy_cancelled")
                || (kind == "blocked" && cancel.is_cancelled()) =>
        {
            ("stopped", error)
        }
        (Ok(()), Some((_, error))) => ("failed", error),
        (Ok(()), None) => ("failed", Some("Agent 未返回终态。".into())),
    };
    let error = error.as_deref().map(|error| safe_output(error, &key));
    let summary = if status == "complete" {
        safe_output(&summary, &key)
    } else {
        String::new()
    };
    state.with_db(|db| db.finish_automation(claim, status, &summary, error.as_deref()))
}

impl Runtime {
    pub(crate) fn stop(&self) -> Result<(), String> {
        let _gate = self
            .claim_gate
            .lock()
            .map_err(|_| "自动化调度状态不可用。")?;
        self.stop.cancel();
        Ok(())
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.running.load(Ordering::Acquire) == 0
    }

    fn claim_and_launch(
        &self,
        app: &AppHandle,
        claim: impl FnOnce() -> Result<Vec<ClaimedAutomation>, String>,
    ) -> Result<Vec<BotAutomation>, String> {
        let _gate = self
            .claim_gate
            .lock()
            .map_err(|_| "自动化调度状态不可用。")?;
        if self.stop.is_cancelled() {
            return Err("自动化调度已关闭。".into());
        }
        let entries = claim()?;
        self.running.fetch_add(entries.len(), Ordering::AcqRel);
        let mut changed = Vec::with_capacity(entries.len());
        for entry in entries {
            changed.push(entry.automation.clone());
            let app = app.clone();
            let cancel = self.stop.child_token();
            tauri::async_runtime::spawn(async move {
                let state = app.state::<AppState>();
                struct Job<'a>(&'a AtomicUsize);
                impl Drop for Job<'_> {
                    fn drop(&mut self) {
                        self.0.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                let _job = Job(&state.automations.running);
                let id = &entry.automation.id;
                if let Err(error) = app.emit("automations_updated", id) {
                    eprintln!("Automation {id} notification: {error}");
                }
                let result = execute(&state, &entry, cancel, &mut |event| {
                    app.emit("automation_chat_event", json!({
                        "task":{
                            "title":entry.automation.name,"botId":entry.automation.bot_id,
                            "agentModelId":entry.bound_model_id,"updatedAt":entry.automation.updated_at
                        },
                        "event":event
                    })).map_err(|e| e.to_string())
                }).await;
                if let Err(error) = &result {
                    eprintln!("Automation {id}: {error}");
                    if let Err(notify_error) = app.emit("automation_error", error) {
                        eprintln!("Automation {id} notification: {notify_error}");
                    }
                }
                if let Err(error) = app.emit("automations_updated", id) {
                    eprintln!("Automation {id} notification: {error}");
                }
            });
        }
        Ok(changed)
    }
}

pub(crate) fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                _ = state.automations.stop.cancelled() => break,
                _ = tick.tick() => {
                    let result = state.automations.claim_and_launch(&app, ||
                        state.with_db(|db| db.claim_due_automations(&timestamp(Utc::now()))));
                    if let Err(error) = result {
                        if state.automations.stop.is_cancelled() {
                            break;
                        }
                        eprintln!("Automation scheduler: {error}");
                        if let Err(notify_error) = app.emit("automation_error", error) {
                            eprintln!("Automation scheduler notification: {notify_error}");
                        }
                    }
                }
            }
        }
    });
}

#[tauri::command]
pub fn list_automations(
    state: State<'_, AppState>,
    bot_id: Option<String>,
) -> Result<Vec<BotAutomation>, String> {
    state.with_db(|db| db.list_automations(bot_id.as_deref()))
}

#[tauri::command]
pub fn save_automation(
    app: AppHandle,
    state: State<'_, AppState>,
    input: BotAutomationInput,
) -> Result<BotAutomation, String> {
    let entry = state.with_db(|db| db.save_automation(input))?;
    app.emit("automations_updated", &entry.id)
        .map_err(|e| e.to_string())?;
    Ok(entry)
}

#[tauri::command]
pub fn toggle_automation(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<BotAutomation, String> {
    let entry = state.with_db(|db| db.toggle_automation(&id, enabled))?;
    app.emit("automations_updated", &entry.id)
        .map_err(|e| e.to_string())?;
    Ok(entry)
}

#[tauri::command]
pub fn delete_automation(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    state.with_db(|db| db.delete_automation(&id))?;
    app.emit("automations_updated", &id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn run_automation_now(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<BotAutomation, String> {
    state
        .automations
        .claim_and_launch(&app, || {
            state.with_db(|db| Ok(vec![db.claim_automation_now(&id)?]))
        })?
        .into_iter()
        .next()
        .ok_or("未认领自动化。".into())
}

#[tauri::command]
pub fn list_automation_runs(
    state: State<'_, AppState>,
    automation_id: String,
) -> Result<Vec<AutomationRun>, String> {
    state.with_db(|db| db.list_automation_runs(&automation_id))
}
