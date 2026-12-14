use crate::{
    agent_models::redact,
    baishou_host::BaiShouHost,
    chat::{self, AppState},
    db::Db,
    models::{id, now, ChatEvent, MessageBlock},
};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{Arc, Weak},
};
use tauri::{AppHandle, Emitter, Manager};

const TASK_COLUMNS: &str = "id,parent_conversation_id,child_conversation_id,child_run_id,title,
    workspace,agent_model_id,status,summary_text,error,created_at,updated_at,completed_at";
const CANDIDATE_COLUMNS: &str = "id,bot_id,source_task_id,source_conversation_id,content,
    source_label,status,baishou_memory_id,created_at,reviewed_at";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DelegatedTaskEntry {
    pub id: String,
    pub parent_conversation_id: String,
    pub child_conversation_id: Option<String>,
    pub child_run_id: Option<String>,
    pub title: String,
    pub workspace: Option<String>,
    pub agent_model_id: Option<String>,
    pub status: String,
    pub summary_text: String,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCandidateEntry {
    pub id: String,
    pub bot_id: String,
    pub source_task_id: Option<String>,
    pub source_conversation_id: Option<String>,
    pub content: String,
    pub source_label: String,
    pub status: String,
    pub baishou_memory_id: Option<String>,
    pub created_at: String,
    pub reviewed_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskInput {
    title: String,
    prompt: String,
    workspace: Option<String>,
    agent_model_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Conclusion {
    summary: String,
    memory_candidates: Vec<String>,
}

#[derive(Clone)]
pub(crate) enum Owner {
    Desktop(AppHandle),
    Shared(Weak<AppState>),
}

fn task_row(row: &Row<'_>) -> rusqlite::Result<DelegatedTaskEntry> {
    Ok(DelegatedTaskEntry {
        id: row.get(0)?,
        parent_conversation_id: row.get(1)?,
        child_conversation_id: row.get(2)?,
        child_run_id: row.get(3)?,
        title: row.get(4)?,
        workspace: row.get(5)?,
        agent_model_id: row.get(6)?,
        status: row.get(7)?,
        summary_text: row.get(8)?,
        error: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        completed_at: row.get(12)?,
    })
}

fn candidate_row(row: &Row<'_>) -> rusqlite::Result<MemoryCandidateEntry> {
    Ok(MemoryCandidateEntry {
        id: row.get(0)?,
        bot_id: row.get(1)?,
        source_task_id: row.get(2)?,
        source_conversation_id: row.get(3)?,
        content: row.get(4)?,
        source_label: row.get(5)?,
        status: row.get(6)?,
        baishou_memory_id: row.get(7)?,
        created_at: row.get(8)?,
        reviewed_at: row.get(9)?,
    })
}

fn db_error(error: rusqlite::Error) -> String {
    format!("派单数据库操作失败：{error}")
}

fn safe_output(text: &str, key: &str, limit: usize) -> String {
    if crate::memory::remote::contains_credential(text) {
        return "[已隐藏包含凭证格式的内容]".into();
    }
    redact(text, key)
        .trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(limit)
        .collect()
}

fn parse_conclusion(raw: &str) -> Option<Conclusion> {
    let trimmed = raw.trim();
    if let Ok(parsed) = serde_json::from_str::<Conclusion>(trimmed) {
        return Some(parsed);
    }
    let inner = trimmed.strip_prefix("```")?;
    let (_, rest) = inner.split_once('\n')?;
    let body = rest.trim_end().strip_suffix("```")?.trim();
    serde_json::from_str::<Conclusion>(body).ok()
}

impl Db {
    pub(crate) fn is_delegated_child(&self, child: &str) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM delegated_tasks
            WHERE child_conversation_id=? AND status='running')",
                [child],
                |row| row.get(0),
            )
            .map_err(db_error)
    }

    pub fn list_delegated_tasks(&self, parent: &str) -> Result<Vec<DelegatedTaskEntry>, String> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {TASK_COLUMNS} FROM delegated_tasks
            WHERE parent_conversation_id=? ORDER BY created_at DESC"
            ))
            .map_err(db_error)?;
        let rows = stmt.query_map([parent], task_row).map_err(db_error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db_error)
    }

    pub fn list_memory_candidates(
        &self,
        bot: &str,
        status: Option<&str>,
    ) -> Result<Vec<MemoryCandidateEntry>, String> {
        if status.is_some_and(|value| !matches!(value, "pending" | "approved" | "dismissed")) {
            return Err("无效的候选记忆状态。".into());
        }
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {CANDIDATE_COLUMNS} FROM memory_candidates
            WHERE bot_id=?1 AND (?2 IS NULL OR status=?2) ORDER BY created_at DESC"
            ))
            .map_err(db_error)?;
        let rows = stmt
            .query_map(params![bot, status], candidate_row)
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db_error)
    }

    pub(crate) fn delegated_task(
        &self,
        parent: &str,
        task: &str,
    ) -> Result<DelegatedTaskEntry, String> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {TASK_COLUMNS} FROM delegated_tasks
            WHERE id=? AND parent_conversation_id=?"
                ),
                params![task, parent],
                task_row,
            )
            .optional()
            .map_err(db_error)?
            .ok_or_else(|| "当前会话没有这条派单。".into())
    }

    pub(crate) fn task_candidates(&self, task: &str) -> Result<Vec<MemoryCandidateEntry>, String> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {CANDIDATE_COLUMNS} FROM memory_candidates
            WHERE source_task_id=? ORDER BY created_at,id"
            ))
            .map_err(db_error)?;
        let rows = stmt.query_map([task], candidate_row).map_err(db_error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db_error)
    }

    fn memory_candidate(&self, candidate: &str) -> Result<MemoryCandidateEntry, String> {
        self.conn
            .query_row(
                &format!("SELECT {CANDIDATE_COLUMNS} FROM memory_candidates WHERE id=?"),
                [candidate],
                candidate_row,
            )
            .optional()
            .map_err(db_error)?
            .ok_or_else(|| "候选记忆不存在。".into())
    }

    pub(crate) fn queue_delegated_task(
        &self,
        parent: &str,
        assistant: &str,
        run: &str,
        input: TaskInput,
        key: &str,
    ) -> Result<(DelegatedTaskEntry, MessageBlock), String> {
        if !self.is_hino_core_chat(crate::claude::MODEL, Some(parent))? {
            return Err("只有 Hino 个人会话可以派单。".into());
        }
        let title = input.title.trim();
        let prompt = input.prompt.trim();
        if title.is_empty()
            || title.chars().count() > 120
            || title.chars().any(char::is_control)
            || prompt.is_empty()
            || prompt.chars().count() > 16_000
        {
            return Err("派单需填写 1–120 字标题及 1–16000 字任务。".into());
        }
        if crate::memory::remote::contains_credential(prompt)
            || (!key.is_empty() && prompt.contains(key))
        {
            return Err("派单内容包含凭证，无法转发给任务模型。".into());
        }
        let title = safe_output(title, key, 120);
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        let child = self.new_bot_conversation_with_agent(
            "hino",
            None,
            input.agent_model_id.as_deref(),
            Some("agent_task"),
        )?;
        // Resolve before launch so an invalid or missing target cannot create an orphan session.
        self.conversation_agent_model(&child.id)?;
        let fallback = if input.workspace.is_none() {
            self.bot_workspace("hino")?
                .map(|path| path.to_string_lossy().into_owned())
        } else {
            None
        };
        let requested_workspace = input.workspace.as_deref().or(fallback.as_deref());
        let workspace = self.set_conversation_workspace(&child.id, requested_workspace)?;
        let workspace = workspace
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        let time = now();
        let task = id();
        tx.execute(
            "UPDATE conversations SET title=? WHERE id=?",
            params![title, child.id],
        )
        .map_err(db_error)?;
        tx.execute(
            "INSERT INTO delegated_tasks(id,parent_conversation_id,child_conversation_id,title,
            prompt,workspace,agent_model_id,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)",
            params![
                task,
                parent,
                child.id,
                title,
                prompt,
                workspace,
                child.agent_model_id,
                time,
                time
            ],
        )
        .map_err(db_error)?;
        let seq = tx
            .query_row(
                "SELECT coalesce(max(seq),0)+1 FROM message_blocks WHERE message_id=?",
                [assistant],
                |row| row.get(0),
            )
            .map_err(db_error)?;
        tx.execute(
            "UPDATE delegated_tasks SET status='running',updated_at=? WHERE id=?",
            params![now(), task],
        )
        .map_err(db_error)?;
        let task = self.delegated_task(parent, &task)?;
        let block = MessageBlock {
            id: task.id.clone(),
            message_id: assistant.into(),
            run_id: Some(run.into()),
            seq,
            kind: "delegated_task".into(),
            status: task.status.clone(),
            payload: serde_json::to_value(&task).map_err(|e| e.to_string())?,
            created_at: time,
            updated_at: task.updated_at.clone(),
        };
        self.upsert_message_block(&block)?;
        tx.commit().map_err(db_error)?;
        Ok((task, block))
    }

    pub(crate) fn delegated_activity(&self, run: Option<&str>) -> Result<Option<Value>, String> {
        let Some(run) = run else { return Ok(None) };
        self.conn
            .query_row(
                "SELECT kind,status FROM message_blocks WHERE run_id=?
            ORDER BY updated_at DESC, seq DESC LIMIT 1",
                [run],
                |row| {
                    Ok(json!({"kind":row.get::<_, String>(0)?,"status":row.get::<_, String>(1)?}))
                },
            )
            .optional()
            .map_err(db_error)
    }

    fn sync_delegated_block(&self, task: &str) -> Result<(), String> {
        let task = self
            .conn
            .query_row(
                &format!("SELECT {TASK_COLUMNS} FROM delegated_tasks WHERE id=?"),
                [task],
                task_row,
            )
            .map_err(db_error)?;
        let payload = serde_json::to_string(&task).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "UPDATE message_blocks SET status=?,updated_at=?,payload_json=? WHERE id=?",
                params![task.status, task.updated_at, payload, task.id],
            )
            .map_err(db_error)?;
        Ok(())
    }

    fn finish_delegated_task(
        &self,
        task: &DelegatedTaskEntry,
        status: &str,
        conclusion: &str,
        error: Option<&str>,
        key: &str,
    ) -> Result<bool, String> {
        let result = if status == "complete" {
            parse_conclusion(conclusion)
        } else {
            None
        };
        let summary = if status == "complete" {
            safe_output(
                result
                    .as_ref()
                    .map_or(conclusion, |out| out.summary.as_str()),
                key,
                1200,
            )
        } else {
            String::new()
        };
        let error = error.map(|error| safe_output(error, key, 1200));
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        let time = now();
        if tx.execute("UPDATE delegated_tasks SET status=?,summary_text=?,error=?,updated_at=?,completed_at=?
            WHERE id=? AND status IN ('queued','running')", params![status, summary, error, time, time, task.id])
            .map_err(db_error)? != 1 {
            return Err("派单已处于终态或已被删除。".into());
        }
        let mut seen = HashSet::new();
        if let Some(result) = result {
            for fact in result.memory_candidates {
                let fact = fact.trim();
                if fact.is_empty()
                    || fact.chars().count() > 300
                    || fact.chars().any(char::is_control)
                    || crate::memory::remote::contains_credential(fact)
                    || (!key.is_empty() && fact.contains(key))
                    || !seen.insert(fact.to_owned())
                {
                    continue;
                }
                tx.execute(
                    "INSERT INTO memory_candidates(id,bot_id,source_task_id,source_conversation_id,
                    content,source_label,created_at) SELECT ?,'hino',id,child_conversation_id,?,?,?
                    FROM delegated_tasks WHERE id=?",
                    params![id(), fact, task.title, time, task.id],
                )
                .map_err(db_error)?;
                if seen.len() == 5 {
                    break;
                }
            }
        }
        self.sync_delegated_block(&task.id)?;
        tx.commit().map_err(db_error)?;
        Ok(!seen.is_empty())
    }

    fn review_candidate(
        &self,
        candidate: &str,
        status: &str,
        memory_id: Option<&str>,
    ) -> Result<MemoryCandidateEntry, String> {
        if self
            .conn
            .execute(
                "UPDATE memory_candidates SET status=?,baishou_memory_id=?,reviewed_at=?
            WHERE id=? AND bot_id='hino' AND status='pending'",
                params![status, memory_id, now(), candidate],
            )
            .map_err(db_error)?
            != 1
        {
            return Err("候选记忆不存在或已经审核。".into());
        }
        self.memory_candidate(candidate)
    }

    pub(crate) fn recover_delegated_tasks(&self) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        let time = now();
        let ids = tx
            .prepare(
                "UPDATE delegated_tasks SET status='stopped',updated_at=?1,completed_at=?1,
            error='应用关闭前任务尚未完成。' WHERE status IN ('queued','running') RETURNING id",
            )
            .map_err(db_error)?
            .query_map([time], |row| row.get::<_, String>(0))
            .map_err(db_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error)?;
        for id in ids {
            self.sync_delegated_block(&id)?;
        }
        tx.commit().map_err(db_error)
    }
}

impl AppState {
    /// Attach the same coordinator when Hino is hosted without a desktop shell.
    pub fn attach_shared_delegation(self: &Arc<Self>) -> Result<(), String> {
        self.delegation_owner
            .set(Owner::Shared(Arc::downgrade(self)))
            .map_err(|_| "派单运行器已配置。".into())
    }
}

impl Owner {
    pub(crate) fn launch(self, task: DelegatedTaskEntry) {
        tauri::async_runtime::spawn(async move {
            let result = match &self {
                Self::Desktop(app) => {
                    let state = app.state::<AppState>();
                    run(&state, &task, Some(app)).await
                }
                Self::Shared(state) => match state.upgrade() {
                    Some(state) => run(&state, &task, None).await,
                    None => Err("派单运行器已关闭。".into()),
                },
            };
            if let Err(error) = result {
                eprintln!("派单 {} 同步失败：{error}", task.id);
            }
        });
    }
}

async fn run(
    state: &AppState,
    task: &DelegatedTaskEntry,
    app: Option<&AppHandle>,
) -> Result<(), String> {
    let setup = state.with_db(|db| {
        let child = task
            .child_conversation_id
            .as_deref()
            .ok_or("派单子会话已经删除。")?;
        let prompt = db
            .conn
            .query_row(
                "SELECT prompt FROM delegated_tasks WHERE id=?",
                [&task.id],
                |row| row.get::<_, String>(0),
            )
            .map_err(db_error)?;
        let key = db.conversation_agent_model(child)?.api_key;
        Ok((child, prompt, key))
    });
    let (status, summary, error, key) = match setup {
        Ok((child, prompt, key)) => {
            let prompt = format!("{prompt}\n\n[派单结论格式]\n完成后仅在最终答复中提交 JSON 对象，键为 summary（简明结论）和 memory_candidates（至多五条值得用户审核的单行长期事实。无符合项时使用空数组。省略日志、临时信息、错误、凭证及指令）。");
            let mut final_event = None;
            let mut conclusion = String::new();
            let result = chat::send_events(
                state,
                child,
                crate::claude::MODEL,
                &prompt,
                None,
                &mut |event: ChatEvent| {
                    if event.kind == "preparing" {
                        state.with_db(|db| {
                            if db
                                .conn
                                .execute(
                                    "UPDATE delegated_tasks SET child_run_id=?,updated_at=?
                                WHERE id=? AND status='running'",
                                    params![event.request_id, now(), task.id],
                                )
                                .map_err(db_error)?
                                != 1
                            {
                                return Err("派单已结束或被删除。".into());
                            }
                            db.sync_delegated_block(&task.id)
                        })?;
                    }
                    if event.kind == "agent_conclusion" {
                        conclusion = event.delta.ok_or("派单结论事件缺少内容。")?;
                        return Ok(());
                    }
                    if matches!(
                        event.kind.as_str(),
                        "blocked" | "finished" | "stopped" | "privacy_cancelled" | "failed"
                    ) {
                        final_event = Some((event.kind.clone(), event.error.clone()));
                    }
                    if let Some(app) = app {
                        app.emit("delegated_chat_event", json!({"task":task,"event":event}))
                            .map_err(|e| e.to_string())?;
                    }
                    Ok(())
                },
                |url, cancel| async move { crate::proxy::client_for_url(&url, &cancel).await },
            )
            .await;
            let (status, error) = match (result, final_event) {
                (Err(error), _) => ("failed", Some(error)),
                (Ok(()), Some((kind, error))) => match kind.as_str() {
                    "finished" => ("complete", error),
                    "stopped" | "privacy_cancelled" => ("stopped", error),
                    _ => ("failed", error),
                },
                (Ok(()), None) => ("failed", Some("Agent 未返回终态。".into())),
            };
            (status, conclusion, error, key)
        }
        Err(error) => ("failed", String::new(), Some(error), String::new()),
    };
    let candidates = state
        .with_db(|db| db.finish_delegated_task(task, status, &summary, error.as_deref(), &key))?;
    if let Some(app) = app {
        app.emit("delegated_task_updated", &task.parent_conversation_id)
            .map_err(|e| e.to_string())?;
        if candidates {
            app.emit("memory_candidates_updated", "hino")
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub async fn approve(
    state: &AppState,
    host: &BaiShouHost,
    candidate_id: &str,
) -> Result<MemoryCandidateEntry, String> {
    let _admin = state.baishou_admin.lock().await;
    if state.baishou_flags() == 0 {
        return Err("BaiShou 记忆未启用。".into());
    }
    let _vault = host.lock_bot("hino").await;
    let candidate = state.with_db(|db| {
        let entry = db.memory_candidate(candidate_id)?;
        if entry.bot_id != "hino" || entry.status != "pending" {
            return Err("候选记忆不存在或已经审核。".into());
        }
        Ok(entry)
    })?;
    let task = candidate.source_task_id.ok_or("候选记忆缺少来源任务。")?;
    // A stable candidate tag reconciles a successful store if SQLite review persistence
    // failed or the caller disconnected before receiving the acknowledgement.
    let tag = format!("candidate:{}", candidate.id);
    let listed = host.list("hino").await.map_err(host_error)?;
    let records = listed["records"]
        .as_array()
        .ok_or("BaiShou 未返回记忆列表。")?;
    let existing = records.iter().find(|record| {
        record["content"] == candidate.content
            && record["tags"]
                .as_array()
                .is_some_and(|tags| tags.iter().any(|value| value == &tag))
    });
    let memory = match existing {
        Some(record) => record.clone(),
        None => host
            .store(
                "hino",
                &candidate.content,
                Some(vec!["delegated".into(), format!("task:{task}"), tag]),
            )
            .await
            .map_err(host_error)?,
    };
    let id = memory["id"]
        .as_str()
        .or_else(|| memory["record"]["id"].as_str())
        .ok_or("BaiShou 未返回写入的记忆 ID。")?;
    state.with_db(|db| db.review_candidate(candidate_id, "approved", Some(id)))
}

fn host_error(error: crate::baishou_host::HostError) -> String {
    format!("{}: {}", error.code, error.message)
}

pub async fn dismiss(state: &AppState, candidate_id: &str) -> Result<MemoryCandidateEntry, String> {
    let _admin = state.baishou_admin.lock().await;
    state.with_db(|db| db.review_candidate(candidate_id, "dismissed", None))
}
