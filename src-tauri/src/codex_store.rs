//! Durable Codex delegation records. Enqueue/claim/finish only; the serial
//! worker and CLI launch live in crate::codex_jobs.
use crate::{attachments::ScopedAttachment, context::PreparedContext, db::Db, models::*};
use rusqlite::{params, OptionalExtension, Row};
use serde::Serialize;

fn err(_: rusqlite::Error) -> String {
    "本地数据库操作失败；请保留数据文件并重试。".into()
}

#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CodexTask {
    pub id: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub task: String,
    pub project_path: String,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub result: Option<String>,
    pub report: Option<String>,
    pub error: Option<String>,
    pub message_id: Option<String>,
}

#[derive(Clone)]
pub struct CodexJob {
    pub task: CodexTask,
    pub persona: String,
}

const SELECT_TASK: &str = "SELECT id,bot_id,conversation_id,task,project_path,status,created_at,updated_at,result,report,error,message_id FROM codex_tasks";
fn row_to_task(row: &Row<'_>) -> rusqlite::Result<CodexTask> {
    Ok(CodexTask {
        id: row.get(0)?,
        bot_id: row.get(1)?,
        conversation_id: row.get(2)?,
        task: row.get(3)?,
        project_path: row.get(4)?,
        status: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        result: row.get(8)?,
        report: row.get(9)?,
        error: row.get(10)?,
        message_id: row.get(11)?,
    })
}

impl Db {
    pub fn enqueue_codex_task(
        &self,
        p: &PreparedContext,
        task: &str,
        project_path: &str,
    ) -> Result<CodexTask, String> {
        self.validate_context(p).map_err(|e| e.to_string())?;
        let time = now();
        let task_id = id();
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        tx
            .execute(
                "INSERT INTO codex_tasks(id,bot_id,conversation_id,task,project_path,status,privacy_epoch,created_at,updated_at) VALUES(?,?,?,?,?,'queued',?,?,?)",
                params![task_id, p.scope.id(), p.conversation, task, project_path, p.versions.privacy_epoch, time, time],
            )
            .map_err(err)?;
        if let Some(assistant) = p.submitted_assistant_id() {
            tx.execute(
                "INSERT INTO codex_attachment_origins(task_id,assistant_message_id,dependency_count)
                 SELECT ?1,?2,(SELECT count(*) FROM attachment_dependencies WHERE message_id=?2)
                 WHERE EXISTS(SELECT 1 FROM attachment_dependencies WHERE message_id=?2)",
                params![task_id, assistant],
            )
            .map_err(err)?;
            tx.execute(
                "INSERT INTO codex_task_attachment_sources(task_id,attachment_id,source_message_id)
                 SELECT ?1,attachment_id,source_message_id FROM attachment_dependencies WHERE message_id=?2",
                params![task_id, assistant],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(CodexTask {
            id: task_id,
            bot_id: p.scope.id().into(),
            conversation_id: p.conversation.clone(),
            task: task.into(),
            project_path: project_path.into(),
            status: "queued".into(),
            created_at: time.clone(),
            updated_at: time,
            result: None,
            report: None,
            error: None,
            message_id: None,
        })
    }
    pub fn list_codex_tasks(&self, bot: &str) -> Result<Vec<CodexTask>, String> {
        let mut st = self
            .conn
            .prepare(&format!(
                "{SELECT_TASK} WHERE bot_id=? ORDER BY created_at DESC LIMIT 20"
            ))
            .map_err(err)?;
        let rows = st
            .query_map([bot], row_to_task)
            .map_err(err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(err)?;
        Ok(rows)
    }
    pub fn get_codex_task(&self, bot: &str, id: &str) -> Result<CodexTask, String> {
        self.conn
            .query_row(
                &format!("{SELECT_TASK} WHERE bot_id=? AND id=?"),
                params![bot, id],
                row_to_task,
            )
            .optional()
            .map_err(err)?
            .ok_or_else(|| "未找到该 Codex 任务，或任务不属于当前人物。".into())
    }
    // An empty result permits an ordinary task. An attachment-derived task
    // must still have every source it recorded when it was delegated.
    pub(crate) fn codex_task_attachment_sources(
        &self,
        p: &PreparedContext,
        task: &CodexTask,
    ) -> Result<Option<Vec<ScopedAttachment>>, String> {
        let Some((origin, expected_count)) = self.codex_attachment_origin(&task.id)? else {
            return Ok(Some(Vec::new()));
        };
        if p.conversation != task.conversation_id || !p.allows_remote_history() || expected_count <= 0 {
            return Ok(None);
        }
        let exists = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1 AND conversation_id=?2)",
            params![origin, p.conversation],
            |row| row.get::<_, bool>(0),
        ).map_err(err)?;
        if !exists {
            return Ok(None);
        }
        let sources = self.authorized_codex_task_attachments(&p.conversation, &origin, &task.id)?;
        Ok((sources.len() as i64 == expected_count).then_some(sources))
    }

    fn codex_attachment_origin(
        &self,
        task: &str,
    ) -> Result<Option<(String, i64)>, String> {
        self.conn
            .query_row(
                "SELECT assistant_message_id,dependency_count FROM codex_attachment_origins WHERE task_id=?",
                [task],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(err)
    }
    pub fn take_queued_codex_task(&self) -> Result<Option<CodexJob>, String> {
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        let claimed: Option<String> = tx
            .query_row(
                "SELECT id FROM codex_tasks WHERE status='queued' ORDER BY created_at,rowid LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let Some(task_id) = claimed else {
            tx.commit().map_err(err)?;
            return Ok(None);
        };
        tx.execute(
            "UPDATE codex_tasks SET status='running',updated_at=? WHERE id=?",
            params![now(), task_id],
        )
        .map_err(err)?;
        let task = tx
            .query_row(
                &format!("{SELECT_TASK} WHERE id=?"),
                [&task_id],
                row_to_task,
            )
            .map_err(err)?;
        let bot = self.bot(&task.bot_id)?;
        tx.commit().map_err(err)?;
        Ok(Some(CodexJob {
            task,
            persona: crate::claude::persona(&bot),
        }))
    }
    pub fn codex_task_is_current(&self, id: &str) -> Result<bool, String> {
        let row: Option<(String, String, i64, String)> = self
            .conn
            .query_row(
                "SELECT bot_id,conversation_id,privacy_epoch,status FROM codex_tasks WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?;
        let Some((bot_id, conversation_id, epoch, status)) = row else {
            return Ok(false);
        };
        if status != "running" {
            return Ok(false);
        }
        let current: Option<i64> = self
            .conn
            .query_row(
                "SELECT privacy_epoch FROM bot_memory_state WHERE bot_id=?",
                [&bot_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        if current != Some(epoch) {
            return Ok(false);
        }
        let owner: Option<String> = self
            .conn
            .query_row(
                "SELECT bot_id FROM conversations WHERE id=?",
                [&conversation_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        Ok(owner.as_deref() == Some(bot_id.as_str()))
    }
    pub fn finish_codex_task(
        &self,
        id: &str,
        status: &str,
        result: Option<&str>,
        report: &str,
        error: Option<&str>,
    ) -> Result<Option<CodexTask>, String> {
        if !["completed", "failed", "interrupted"].contains(&status) {
            return Err("Codex 任务完成状态无效。".into());
        }
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        let row: Option<(String, String, i64, String)> = tx
            .query_row(
                "SELECT bot_id,conversation_id,privacy_epoch,status FROM codex_tasks WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?;
        let Some((bot_id, conversation_id, epoch, task_status)) = row else {
            tx.commit().map_err(err)?;
            return Ok(None);
        };
        if task_status != "running" {
            tx.commit().map_err(err)?;
            return Ok(None);
        }
        let current: i64 = tx
            .query_row(
                "SELECT privacy_epoch FROM bot_memory_state WHERE bot_id=?",
                [&bot_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?
            .ok_or("人物隐私状态缺失。")?;
        if current != epoch {
            tx.commit().map_err(err)?;
            return Ok(None);
        }
        let owner: Option<String> = tx
            .query_row(
                "SELECT bot_id FROM conversations WHERE id=?",
                [&conversation_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        if owner.as_deref() != Some(bot_id.as_str()) {
            tx.commit().map_err(err)?;
            return Ok(None);
        }
        let message = crate::models::id();
        let time = now();
        tx.execute(
            "INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES(?,?,?,'assistant',?,'complete',?,?)",
            params![message, conversation_id, message, report, "Claude Code · Codex任务", time],
        )
        .map_err(err)?;
        // Task reports are not reviewed memory; never feed them back as evidence.
        tx.execute(
            "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed) VALUES(?,?,0,0)",
            params![message, bot_id],
        )
        .map_err(err)?;
        tx.execute(
            "UPDATE conversations SET updated_at=? WHERE id=?",
            params![time, conversation_id],
        )
        .map_err(err)?;
        tx.execute(
            "UPDATE codex_tasks SET status=?,result=?,report=?,error=?,message_id=?,updated_at=? WHERE id=? AND status='running'",
            params![status, result, report, error, message, time, id],
        )
        .map_err(err)?;
        let task = tx
            .query_row(&format!("{SELECT_TASK} WHERE id=?"), [id], row_to_task)
            .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(Some(task))
    }
    pub fn recover_codex_tasks(&self) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE codex_tasks SET status='interrupted',error='应用已退出，任务未继续执行',updated_at=? WHERE status IN ('queued','running')",
                params![now()],
            )
            .map_err(err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        context::ContextAssembler,
        models::{AvatarChange, BotInput},
    };

    fn setup() -> (Db, Bot, Conversation, PreparedContext) {
        let db = Db::memory().unwrap();
        let bot = db
            .save_bot(BotInput {
                memory_mode: None,
                id: None,
                name: "委托测试人物".into(),
                persona: "测试人格".into(),
                avatar: AvatarChange::Keep,
            })
            .unwrap();
        let conversation = db.new_bot_conversation(&bot.id, None).unwrap();
        let prepared = ContextAssembler::assemble(
            db.context_input(
                &conversation.id,
                crate::claude::MODEL,
                "请委托 Codex 研究可行性。",
            )
            .unwrap(),
            None,
        )
        .unwrap();
        (db, bot, conversation, prepared)
    }

    fn fresh_prepared(db: &Db, conversation: &str) -> PreparedContext {
        ContextAssembler::assemble(
            db.context_input(conversation, crate::claude::MODEL, "再来一次委托。")
                .unwrap(),
            None,
        )
        .unwrap()
    }

    fn add_source(db: &Db, bot: &Bot, user: &str, assistant: &str) -> String {
        let attachment_id = id();
        let key = format!("{attachment_id}.txt");
        let storage = db.attachment_storage().unwrap();
        std::fs::write(storage.join(&key), b"p").unwrap();
        db.conn
            .execute(
                "INSERT INTO attachments(id,bot_id,source_message_id,name,media_type,byte_size,storage_key,created_at)
                 VALUES(?1,?2,?3,'来源.txt','text/plain',1,?4,0)",
                rusqlite::params![attachment_id, bot.id, user, key],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO message_attachments(message_id,attachment_id,position) VALUES(?,?,(SELECT count(*) FROM message_attachments WHERE message_id=?1))",
                rusqlite::params![user, attachment_id],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO attachment_dependencies(message_id,attachment_id,source_message_id) VALUES(?1,?2,?3)",
                rusqlite::params![assistant, attachment_id, user],
            )
            .unwrap();

        attachment_id
    }

    fn attachment_task() -> (Db, Bot, PreparedContext, CodexTask, String, String, String) {
        let (db, bot, conversation, prepared) = setup();
        // Commit a plain submission; this creates a user + assistant message
        // and records the submitted assistant id on `prepared`.
        let (assistant, _turn) = db.commit_context(&prepared, "测试").unwrap();
        assert_eq!(prepared.submitted_assistant_id(), Some(assistant.as_str()));
        let user = db
            .messages(&conversation.id, None)
            .unwrap()
            .into_iter()
            .find(|m| m.role == "user")
            .expect("submitted turn has a user message")
            .id;

        let source = add_source(&db, &bot, &user, &assistant);
        let task = db.enqueue_codex_task(&prepared, "研究来源", "D:\\研究").unwrap();
        assert!(db.codex_task_attachment_sources(&prepared, &task).unwrap().is_some());
        (db, bot, prepared, task, user, assistant, source)
    }

    #[test]
    fn attachment_origin_task_stays_hidden_after_dependency_wipe() {
        let (db, _, prepared, task, _, assistant, _) = attachment_task();
        db.conn.execute("DELETE FROM attachment_dependencies WHERE message_id=?", [&assistant]).unwrap();
        assert!(!db.codex_task_attachment_sources(&prepared, &task).unwrap().is_some());
    }

    #[test]
    fn attachment_task_rejects_an_equal_number_of_replacement_sources() {
        let (db, bot, prepared, task, user, assistant, original) = attachment_task();
        db.conn.execute("DELETE FROM attachment_dependencies WHERE message_id=?", [&assistant]).unwrap();
        let replacement = add_source(&db, &bot, &user, &assistant);
        assert_ne!(replacement, original);
        assert!(!db.codex_task_attachment_sources(&prepared, &task).unwrap().is_some(), "a replacement does not validate the original task");
    }

    #[test]
    fn attachment_task_allows_extra_sources_after_delegating() {
        let (db, bot, prepared, task, user, assistant, original) = attachment_task();
        add_source(&db, &bot, &user, &assistant);
        let sources = db.codex_task_attachment_sources(&prepared, &task).unwrap()
            .expect("all of the task sources remain valid");
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].metadata.id, original);
        assert_eq!(sources[0].source_message_id, user);
    }

    #[tokio::test]
    async fn codex_task_tool_inherits_only_original_sources_and_status_omits_text() {
        let (db, bot, prepared, task, user, assistant, original) = attachment_task();
        add_source(&db, &bot, &user, &assistant);

        let followup = fresh_prepared(&db, &prepared.conversation);
        let (recipient, _) = db.commit_context(&followup, "测试").unwrap();
        let state = crate::chat::AppState::new(Ok(db));
        let (input, _) = crate::claude::turn_input(&state, &followup, false, None).unwrap();
        assert!(input.contains(&task.id));
        assert!(!input.contains(&task.task));

        let (reply, _receiver) = tokio::sync::oneshot::channel();
        let call = crate::memory_mcp::Call {
            name: "get_codex_task".into(),
            args: serde_json::json!({"task_id": task.id}),
            reply,
        };
        let result = crate::claude::call_tool(
            &state, &followup, &call, &tokio_util::sync::CancellationToken::new(),
            &mut |_| Ok(()),
        ).await.unwrap();
        assert_eq!(result["task"].as_str(), Some(task.task.as_str()));
        state.with_db(|db| {
            let sources = db.conn.prepare(
                "SELECT attachment_id,source_message_id FROM attachment_dependencies WHERE message_id=?",
            ).unwrap().query_map([recipient], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap().collect::<rusqlite::Result<Vec<(String, String)>>>().unwrap();
            assert_eq!(sources, [(original, user)]);
            Ok(())
        }).unwrap();
    }

    #[test]
    fn attachment_task_is_hidden_from_other_conversations_and_ungranted_receivers() {
        let (db, bot, prepared, task, _, _, _) = attachment_task();
        let other = db.new_bot_conversation(&bot.id, None).unwrap();
        let other_context = fresh_prepared(&db, &other.id);
        assert!(db.codex_task_attachment_sources(&other_context, &task).unwrap().is_none());

        let model = db.save_agent_model(AgentModelInput {
            profile: Default::default(),
            id: None,
            name: "附件授权夹具".into(),
            provider: "custom".into(),
            base_url: "http://127.0.0.1:3425".into(),
            model_id: "claude-sonnet-4-6".into(),
            api_key: Some("attachment-fixture-key".into()),
        }).unwrap();
        db.activate_agent_model(&model.id).unwrap();
        let ungranted = db.prepare_remote_submission(
            &prepared.conversation, crate::claude::MODEL, "查看任务", None, Default::default(),
        ).unwrap();
        assert!(!ungranted.allows_remote_history());
        assert!(db.codex_task_attachment_sources(&ungranted, &task).unwrap().is_none());
    }

    #[test]
    fn attachment_task_remains_available_when_the_same_source_is_rebound() {
        let (db, _, prepared, task, user, assistant, original) = attachment_task();
        db.conn.execute("DELETE FROM attachment_dependencies WHERE message_id=?", [&assistant]).unwrap();
        db.conn.execute(
            "INSERT INTO attachment_dependencies(message_id,attachment_id,source_message_id) VALUES(?,?,?)",
            params![assistant, original, user],
        ).unwrap();
        assert!(db.codex_task_attachment_sources(&prepared, &task).unwrap().is_some());

        std::fs::remove_file(db.attachment_storage().unwrap().join(format!("{original}.txt"))).unwrap();
        assert!(db.codex_task_attachment_sources(&prepared, &task).unwrap().is_none());
    }

    #[test]
    fn both_v25_schemas_upgrade_without_trusting_old_task_origins() {
        for counted in [false, true] {
            let (db, _, prepared, task, _, assistant, _) = attachment_task();
            db.conn.execute_batch("DROP TABLE codex_task_attachment_sources").unwrap();
            if !counted {
                db.conn.execute_batch("ALTER TABLE codex_attachment_origins DROP COLUMN dependency_count").unwrap();
            }
            db.conn.pragma_update(None, "user_version", 25).unwrap();
            crate::migrations::upgrade(&db.conn, None).unwrap();
            assert_eq!(
                db.conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(),
                crate::migrations::CURRENT_SCHEMA,
            );
            assert_eq!(
                db.codex_attachment_origin(&task.id).unwrap(),
                Some((assistant.clone(), i64::from(counted))),
            );
            assert_eq!(db.get_codex_task(prepared.scope.id(), &task.id).unwrap().task, task.task);
            assert!(db.codex_task_attachment_sources(&prepared, &task).unwrap().is_none());

            let new_task = db.enqueue_codex_task(&prepared, "升级后重新委托", "D:\\研究").unwrap();
            assert!(db.codex_task_attachment_sources(&prepared, &new_task).unwrap().is_some());
            let other = db.new_bot_conversation(prepared.scope.id(), None).unwrap();
            let plain = fresh_prepared(&db, &other.id);
            let normal_task = db.enqueue_codex_task(&plain, "普通任务", "D:\\研究").unwrap();
            assert!(db.codex_task_attachment_sources(&plain, &normal_task).unwrap().unwrap().is_empty());
        }
    }

    #[test]
    fn codex_task_is_pinned_to_bot_and_finish_reports_to_original_conversation() {
        let (db, bot, conversation, prepared) = setup();
        let task = db
            .enqueue_codex_task(&prepared, "研究可行性", "D:\\研究目录")
            .unwrap();
        assert_eq!(task.bot_id, bot.id);
        assert_eq!(task.conversation_id, conversation.id);
        assert_eq!(task.status, "queued");

        let other = db
            .save_bot(BotInput {
                memory_mode: None,
                id: None,
                name: "另一个人物".into(),
                persona: "".into(),
                avatar: AvatarChange::Keep,
            })
            .unwrap();
        assert!(db.list_codex_tasks(&other.id).unwrap().is_empty());
        assert!(db.get_codex_task(&other.id, &task.id).is_err());
        assert_eq!(db.list_codex_tasks(&bot.id).unwrap().len(), 1);

        let job = db.take_queued_codex_task().unwrap().unwrap();
        assert_eq!(job.task.id, task.id);
        assert_eq!(job.persona, crate::claude::persona(&bot));
        assert!(db.take_queued_codex_task().unwrap().is_none());

        let before: String = db
            .conn
            .query_row(
                "SELECT updated_at FROM conversations WHERE id=?",
                [&conversation.id],
                |r| r.get(0),
            )
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let finished = db
            .finish_codex_task(
                &task.id,
                "completed",
                Some("结果摘要"),
                "任务汇报正文",
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(finished.status, "completed");
        assert_eq!(finished.result.as_deref(), Some("结果摘要"));
        assert_eq!(finished.report.as_deref(), Some("任务汇报正文"));
        assert!(finished.message_id.is_some());

        let messages = db.messages(&conversation.id, None).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].role, "assistant");
        assert_eq!(messages[0].content, "任务汇报正文");
        assert_eq!(messages[0].model_label, "Claude Code · Codex任务");
        assert_eq!(messages[0].id, finished.message_id.as_deref().unwrap());
        let (ai, evidence): (i64, i64) = db
            .conn
            .query_row(
                "SELECT ai_allowed,evidence_allowed FROM message_ai_state WHERE message_id=?",
                [&messages[0].id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((ai, evidence), (0, 0));
        let after: String = db
            .conn
            .query_row(
                "SELECT updated_at FROM conversations WHERE id=?",
                [&conversation.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(after, before);
    }

    #[test]
    fn privacy_change_and_deletion_void_tasks_and_recovery_interrupts_unfinished() {
        let (db, bot, conversation, prepared) = setup();
        let task = db
            .enqueue_codex_task(&prepared, "研究甲", "D:\\甲")
            .unwrap();
        db.take_queued_codex_task().unwrap();

        // Privacy epoch change voids the task and clears recoverable content.
        db.conn
            .execute(
                "UPDATE codex_tasks SET error='旧私密错误' WHERE id=?",
                [&task.id],
            )
            .unwrap();
        db.conn
            .execute(
                "UPDATE bot_memory_state SET privacy_epoch=privacy_epoch+1 WHERE bot_id=?",
                [&bot.id],
            )
            .unwrap();
        let stored = db.get_codex_task(&bot.id, &task.id).unwrap();
        assert_eq!(stored.status, "cancelled");
        assert_eq!(stored.task, "");
        assert_eq!(stored.project_path, "");
        assert_eq!(stored.result, None);
        assert_eq!(stored.report, None);
        assert_eq!(stored.error, None);
        assert_eq!(stored.message_id, None);
        assert!(!db.codex_task_is_current(&task.id).unwrap());
        assert!(db
            .finish_codex_task(&task.id, "completed", Some("r"), "汇报", None)
            .unwrap()
            .is_none());
        assert!(db.messages(&conversation.id, None).unwrap().is_empty());

        // Persona edits cancel queued/running tasks but keep the record.
        let prepared = fresh_prepared(&db, &conversation.id);
        let task = db
            .enqueue_codex_task(&prepared, "研究乙", "D:\\乙")
            .unwrap();
        db.save_bot(BotInput {
            memory_mode: None,
            id: Some(bot.id.clone()),
            name: bot.name,
            persona: "新的人格".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
        let stored = db.get_codex_task(&bot.id, &task.id).unwrap();
        assert_eq!(stored.status, "cancelled");
        assert_eq!(stored.task, "研究乙");

        // Reopening interrupts unfinished work instead of rerunning it.
        let prepared = fresh_prepared(&db, &conversation.id);
        let task = db
            .enqueue_codex_task(&prepared, "研究丙", "D:\\丙")
            .unwrap();
        db.recover_codex_tasks().unwrap();
        let stored = db.get_codex_task(&bot.id, &task.id).unwrap();
        assert_eq!(stored.status, "interrupted");
        assert_eq!(stored.error.as_deref(), Some("应用已退出，任务未继续执行"));

        // Conversation deletion cascades to task records.
        db.conn
            .execute("DELETE FROM conversations WHERE id=?", [&conversation.id])
            .unwrap();
        assert!(db.get_codex_task(&bot.id, &task.id).is_err());
        assert!(db
            .finish_codex_task(&task.id, "completed", Some("r"), "汇报", None)
            .unwrap()
            .is_none());
        assert!(db.list_codex_tasks(&bot.id).unwrap().is_empty());
    }
}
