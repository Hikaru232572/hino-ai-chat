use crate::{api::normalize_base, models::*, secrets};
use rusqlite::{params, Connection, OptionalExtension};
use std::{collections::HashSet, path::Path};

pub struct Db {
    pub(crate) conn: Connection,
    pub(crate) attachment_temp_root: std::cell::RefCell<Option<tempfile::TempDir>>,
}
fn err(_: rusqlite::Error) -> String {
    "本地数据库操作失败；请保留数据文件并重试。".into()
}
impl Db {
    /// Read-only connection access for tests and audit boundaries. All
    /// mutations in the app go through the typed Db methods; this accessor
    /// never grants raw writes by itself.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
    pub fn memory_store(&self) -> crate::memory::MemoryStore<'_> {
        crate::memory::MemoryStore::new(&self.conn)
    }
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::initialize(Connection::open(path).map_err(err)?, Some(path))
    }
    pub fn memory() -> Result<Self, String> {
        Self::initialize(Connection::open_in_memory().map_err(err)?, None)
    }
    fn initialize(conn: Connection, path: Option<&Path>) -> Result<Self, String> {
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(err)?;
        crate::migrations::upgrade(&conn, path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;")
            .map_err(err)?;
        conn.execute("UPDATE messages SET status='interrupted',error='上次生成意外中断' WHERE status='streaming'",[]).map_err(err)?;
        let db = Self { conn, attachment_temp_root: Default::default() };
        if path.is_some() {
            db.recover_attachment_files();
        }
        Ok(db)
    }
    pub fn setting(&self, key: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err)
    }
    pub fn bots(&self) -> Result<Vec<Bot>, String> {
        let mut st=self.conn.prepare("SELECT id,name,persona,avatar_png IS NOT NULL,updated_at FROM bots ORDER BY id='hino' DESC,created_at,rowid").map_err(err)?;
        let rows = st
            .query_map([], |r| {
                Ok(Bot {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    persona: r.get(2)?,
                    has_avatar: r.get(3)?,
                    updated_at: r.get(4)?,
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(rows)
    }
    pub fn bot(&self, bot: &str) -> Result<Bot, String> {
        self.bots()?
            .into_iter()
            .find(|b| b.id == bot)
            .ok_or_else(|| "这个人物已被删除，请重新选择。".into())
    }
    pub fn bot_avatar(&self, bot: &str) -> Result<Option<Vec<u8>>, String> {
        self.conn
            .query_row("SELECT avatar_png FROM bots WHERE id=?", [bot], |r| {
                r.get(0)
            })
            .map_err(err)
    }
    pub fn save_bot(&self, input: BotInput) -> Result<Bot, String> {
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err("请填写 1–80 字的人物名称，不含换行或控制字符。".into());
        }
        if input.persona.len() > 262144 {
            return Err("人格提示词超过 256KiB，请缩短后保存。".into());
        }
        if input.id.as_deref() == Some("hino") {
            return Err("Hino 是内置默认空间，不能修改。".into());
        }
        if let AvatarChange::Replace(bytes) = &input.avatar {
            if bytes.len() < 24
                || bytes.len() > 524288
                || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                || &bytes[12..16] != b"IHDR"
            {
                return Err("头像无效，请选择图片并重试。".into());
            }
            let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
            if width == 0 || height == 0 || width > 256 || height > 256 {
                return Err("头像尺寸应在 256 像素以内。".into());
            }
        }
        let bid = input.id.clone().unwrap_or_else(id);
        let time = now();
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        if input.id.is_some() {
            if tx
                .execute(
                    "UPDATE bots SET name=?,persona=?,updated_at=? WHERE id=?",
                    params![name, input.persona, time, bid],
                )
                .map_err(err)?
                == 0
            {
                return Err("人物不存在，请刷新。".into());
            }
        } else {
            tx.execute(
                "INSERT INTO bots(id,name,persona,created_at,updated_at) VALUES(?,?,?,?,?)",
                params![bid, name, input.persona, time, time],
            )
            .map_err(err)?;
        }
        match input.avatar {
            AvatarChange::Keep => {}
            AvatarChange::Remove => {
                tx.execute("UPDATE bots SET avatar_png=NULL WHERE id=?", [&bid])
                    .map_err(err)?;
            }
            AvatarChange::Replace(bytes) => {
                tx.execute(
                    "UPDATE bots SET avatar_png=? WHERE id=?",
                    params![bytes, bid],
                )
                .map_err(err)?;
            }
        }
        tx.commit().map_err(err)?;
        self.bot(&bid)
    }
    pub fn conversation_bot(&self, conv: &str) -> Result<String, String> {
        self.find_conversation_bot(conv).map_err(|_| "这段对话已被删除。".to_owned())?
            .ok_or_else(|| "这段对话已被删除。".into())
    }
    pub(crate) fn find_conversation_bot(&self, conv: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row("SELECT bot_id FROM conversations WHERE id=?", [conv], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err)
    }
    #[cfg(not(feature = "legacy-memory"))]
    pub(crate) fn baishou_source_allowed(
        &self, bot_id: &str, conversation: &str, assistant: Option<&str>,
    ) -> Result<bool, String> {
        if self.find_conversation_bot(conversation)?.as_deref() != Some(bot_id) {
            return Ok(false);
        }
        let Some(assistant) = assistant else { return Ok(true) };
        self.conn.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM messages a
                WHERE a.id=?1 AND a.conversation_id=?2 AND a.role='assistant' AND a.status='complete'
                AND NOT EXISTS (
                    SELECT 1 FROM messages source JOIN message_ai_state state ON state.message_id=source.id
                    WHERE source.conversation_id=a.conversation_id AND source.turn_id=a.turn_id
                    AND (state.ai_allowed=0 OR state.evidence_allowed=0)
                )
            )",
            params![assistant, conversation],
            |row| row.get(0),
        ).map_err(err)
    }
    #[cfg(not(feature = "legacy-memory"))]
    pub(crate) fn baishou_pending_text(
        &self, bot: &str, conversation: &str, assistant: &str,
    ) -> Result<Option<(String, String)>, String> {
        if !self.baishou_source_allowed(bot, conversation, Some(assistant))? {
            return Ok(None);
        }
        self.conn.query_row(
            "SELECT u.content, a.content FROM messages a JOIN messages u
             ON u.conversation_id=a.conversation_id AND u.turn_id=a.turn_id AND u.role='user'
             WHERE a.id=?1 AND a.conversation_id=?2 ORDER BY u.seq DESC LIMIT 1",
            params![assistant, conversation],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().map_err(err)
    }
    pub fn bot_conversation_count(&self, bot: &str) -> Result<i64, String> {
        self.bot(bot)?;
        self.conn
            .query_row(
                "SELECT count(*) FROM conversations WHERE bot_id=?",
                [bot],
                |r| r.get(0),
            )
            .map_err(err)
    }
    pub fn remember(&self, bot: &str, conv: Option<&str>) -> Result<(), String> {
        self.bot(bot)?;
        if let Some(c) = conv {
            if self.conversation_bot(c)? != bot {
                return Err("会话人物归属不匹配。".into());
            }
        }
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        tx.execute("INSERT INTO settings(key,value) VALUES('last_bot',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[bot]).map_err(err)?;
        if let Some(c) = conv {
            tx.execute("INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![format!("last_conversation:{bot}"),c]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(())
    }
    pub fn last_conversations(&self) -> Result<std::collections::HashMap<String, String>, String> {
        let mut st=self.conn.prepare("SELECT b.id,c.id FROM bots b JOIN settings s ON s.key='last_conversation:'||b.id JOIN conversations c ON c.id=s.value AND c.bot_id=b.id").map_err(err)?;
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(rows)
    }
    pub fn delete_bot(&self, bot: &str, expected_count: i64) -> Result<(), String> {
        if bot == "hino" {
            return Err("Hino 是内置默认空间，不能删除。".into());
        }
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        if self.bot_conversation_count(bot)? != expected_count {
            return Err("人物的对话数量已变化，请重新确认删除。".into());
        }
        tx.execute("DELETE FROM bots WHERE id=?", [bot])
            .map_err(err)?;
        tx.execute(
            "DELETE FROM settings WHERE key=?",
            [format!("last_conversation:{bot}")],
        )
        .map_err(err)?;
        tx.execute(
            "UPDATE settings SET value='hino' WHERE key='last_bot' AND value=?",
            [bot],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        self.cleanup_attachment_files();
        Ok(())
    }
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn.execute("INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value]).map_err(err)?;
        Ok(())
    }
    pub fn providers(&self) -> Result<Vec<Provider>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id,name,base_url,length(key_blob)>0 FROM providers ORDER BY rowid")
            .map_err(err)?;
        let mut providers = stmt
            .query_map([], |r| {
                Ok(Provider {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    base_url: r.get(2)?,
                    has_key: r.get(3)?,
                    models: vec![],
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        for p in &mut providers {
            let mut stmt=self.conn.prepare("SELECT id,provider_id,model_id,name FROM models WHERE provider_id=? ORDER BY rowid").map_err(err)?;
            p.models = stmt
                .query_map([&p.id], |r| {
                    Ok(ModelEntry {
                        id: r.get(0)?,
                        provider_id: r.get(1)?,
                        model_id: r.get(2)?,
                        name: r.get(3)?,
                    })
                })
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
        }
        Ok(providers)
    }
    pub fn save_provider(&self, input: ProviderInput) -> Result<Provider, String> {
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err("请填写 1–80 字的服务商名称。".into());
        }
        let base = normalize_base(&input.base_url)?;
        if input.models.is_empty() || input.models.len() > 100 {
            return Err("每个服务商需配置 1–100 个模型。".into());
        }
        let mut names = HashSet::new();
        for m in &input.models {
            let mid = m.model_id.trim();
            if mid.is_empty()
                || mid.len() > 256
                || mid.chars().any(char::is_control)
                || !names.insert(mid)
            {
                return Err("模型 ID 不能为空、重复或包含控制字符。".into());
            }
        }
        let blob = if let Some(key) = input.api_key.as_ref() {
            let k = key.trim();
            if k.len() > 4096
                || k.chars().any(char::is_whitespace)
                || reqwest::header::HeaderValue::from_str(k).is_err()
            {
                return Err("API Key 无效，请检查空格或换行。".into());
            }
            Some(if k.is_empty() {
                vec![]
            } else {
                secrets::protect(k)?
            })
        } else {
            None
        };
        let pid = input.id.clone().unwrap_or_else(id);
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        if input.id.is_some() {
            let updated=tx.execute("UPDATE providers SET name=?,base_url=?,key_blob=coalesce(?,key_blob) WHERE id=?",params![name,base,blob,pid]).map_err(err)?;
            if updated == 0 {
                return Err("服务商不存在，请刷新。".into());
            }
        } else {
            tx.execute(
                "INSERT INTO providers(id,name,base_url,key_blob) VALUES(?,?,?,?)",
                params![pid, name, base, blob.unwrap_or_default()],
            )
            .map_err(err)?;
        }
        let mut keep = HashSet::new();
        for m in input.models {
            let mid = m.id.clone().unwrap_or_else(id);
            let label = if m.name.trim().is_empty() {
                m.model_id.trim()
            } else {
                m.name.trim()
            };
            if m.id.is_some() {
                let owner: Option<String> = tx
                    .query_row("SELECT provider_id FROM models WHERE id=?", [&mid], |r| {
                        r.get(0)
                    })
                    .optional()
                    .map_err(err)?;
                if owner.as_deref() != Some(&pid) {
                    return Err("模型归属不匹配，请刷新。".into());
                }
                tx.execute(
                    "UPDATE models SET model_id=?,name=? WHERE id=?",
                    params![m.model_id.trim(), label, mid],
                )
                .map_err(err)?;
            } else {
                tx.execute(
                    "INSERT INTO models(id,provider_id,model_id,name) VALUES(?,?,?,?)",
                    params![mid, pid, m.model_id.trim(), label],
                )
                .map_err(err)?;
            }
            keep.insert(mid);
        }
        let ids = {
            let mut st = tx
                .prepare("SELECT id FROM models WHERE provider_id=?")
                .map_err(err)?;
            let result = st
                .query_map([&pid], |r| r.get::<_, String>(0))
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            result
        };
        for mid in ids {
            if !keep.contains(&mid) {
                tx.execute("DELETE FROM models WHERE id=?", [mid])
                    .map_err(err)?;
            }
        }
        tx.commit().map_err(err)?;
        self.providers()?
            .into_iter()
            .find(|p| p.id == pid)
            .ok_or("保存配置失败。".into())
    }
    pub fn delete_provider(&self, pid: &str) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM providers WHERE id=?", [pid])
            .map_err(err)?;
        Ok(())
    }
    pub fn new_conversation(&self, model: Option<&str>) -> Result<Conversation, String> {
        self.new_bot_conversation("hino", model)
    }
    pub fn new_bot_conversation(
        &self,
        bot: &str,
        model: Option<&str>,
    ) -> Result<Conversation, String> {
        let c = Conversation {
            id: id(),
            bot_id: bot.into(),
            title: "新对话".into(),
            model_entry_id: model.map(str::to_owned),
            updated_at: now(),
        };
        self.conn
            .execute(
                "INSERT INTO conversations(id,title,model_entry_id,updated_at,bot_id) VALUES(?,?,?,?,?)",
                params![c.id, c.title, c.model_entry_id, c.updated_at, c.bot_id],
            )
            .map_err(err)?;
        Ok(c)
    }
    pub fn conversations(&self) -> Result<Vec<Conversation>, String> {
        let mut st=self.conn.prepare("SELECT id,title,model_entry_id,updated_at,bot_id FROM conversations ORDER BY updated_at DESC,rowid DESC").map_err(err)?;
        let rows = st
            .query_map([], |r| {
                Ok(Conversation {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    model_entry_id: r.get(2)?,
                    updated_at: r.get(3)?,
                    bot_id: r.get(4)?,
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(rows)
    }
    pub fn select_model(&self, conv: &str, model: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE conversations SET model_entry_id=? WHERE id=?",
                params![model, conv],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn messages(&self, conv: &str, before: Option<&str>) -> Result<Vec<Message>, String> {
        let mut st=self.conn.prepare("SELECT id,conversation_id,turn_id,role,content,status,model_label,created_at,error FROM messages WHERE conversation_id=?1 AND seq<coalesce((SELECT seq FROM messages WHERE id=?2 AND conversation_id=?1),9223372036854775807) ORDER BY seq DESC LIMIT 50").map_err(err)?;
        let mut rows = st
            .query_map(params![conv, before], |r| {
                Ok(Message {
                    id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    turn_id: r.get(2)?,
                    role: r.get(3)?,
                    content: r.get(4)?,
                    status: r.get(5)?,
                    model_label: r.get(6)?,
                    created_at: r.get(7)?,
                    error: r.get(8)?,
                    attachments: vec![],
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        rows.reverse();
        self.populate_message_attachments(&mut rows)?;
        Ok(rows)
    }
    pub fn start_turn(
        &self,
        conv: &str,
        model: &str,
        text: &str,
    ) -> Result<(String, String, Vec<WireMessage>, Endpoint), String> {
        let input = self
            .context_input(conv, model, text)
            .map_err(|e| e.to_string())?;
        let prepared =
            crate::context::ContextAssembler::assemble(input, None).map_err(|e| e.to_string())?;
        let endpoint = self.chat_endpoint(model)?;
        let (assistant, turn) = self.commit_context(&prepared, &endpoint.label)?;
        Ok((assistant, turn, prepared.messages().to_vec(), endpoint))
    }
    pub fn finish(
        &self,
        message: &str,
        text: &str,
        status: &str,
        error: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE messages SET content=?,status=?,error=? WHERE id=?",
                params![text, status, error, message],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn delete_conversation(&self, conv: &str) -> Result<(), String> {
        self.delete_conversation_with_memories(conv, false)
    }

    /// Commit a direct-native turn into local history as an assistant message
    /// and bump the history revision in the same transaction, so any SDK
    /// continuation that covered the pre-native history cannot resume.
    /// `texts` are the native output text parts in supplier order; media parts
    /// are persisted separately by the caller and referenced by asset text.
    pub fn commit_native_turn(
        &self,
        conversation: &str,
        bot: &str,
        label: &str,
        texts: &[String],
    ) -> Result<String, String> {
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        // The conversation must belong to this bot, otherwise the native turn
        // could be written into another Bot's history.
        let owner: String = tx
            .query_row(
                "SELECT bot_id FROM conversations WHERE id=?",
                [conversation],
                |row| row.get(0),
            )
            .map_err(err)?;
        if owner != bot {
            return Err("会话归属校验失败，未提交原生回合。".into());
        }
        let assistant = id();
        let content = texts.join("\n");
        tx.execute(
            "INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at)
             VALUES(?1,?2,?1,'assistant',?3,'complete',?4,?5)",
            params![assistant, conversation, content, label, now()],
        )
        .map_err(err)?;
        tx.execute(
            "UPDATE conversations SET updated_at=?1 WHERE id=?2",
            params![now(), conversation],
        )
        .map_err(err)?;
        self.bump_history_revision(&tx, conversation)?;
        tx.commit().map_err(err)?;
        Ok(assistant)
    }
}

impl Db {
    pub fn insert_media_job(
        &self,
        job: &crate::media_jobs::MediaJob,
        payload_hash: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO media_jobs(id,bot_id,conversation_id,message_id,operation_id,plan_id,model_ref,recipient,payload_hash,status,remote_task_id,asset_paths,output_path,retry_count,error,created_at,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,NULL,?15,?16)",
                params![
                    job.id,
                    job.bot_id,
                    job.conversation_id,
                    job.message_id,
                    job.operation_id,
                    job.plan_id,
                    job.model_ref,
                    "media",
                    payload_hash,
                    job.status.as_str(),
                    job.remote_task_id,
                    serde_json::to_string(&job.asset_paths).unwrap_or_else(|_| "[]".into()),
                    job.output_path,
                    job.retry_count as i64,
                    job.created_at,
                    job.updated_at,
                ],
            )
            .map_err(err)?;
        Ok(())
    }

    pub fn update_media_job_status(
        &self,
        job_id: &str,
        status: crate::media_jobs::MediaJobStatus,
        remote_task_id: Option<&str>,
        output_path: Option<&str>,
        error: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE media_jobs SET status=?,remote_task_id=COALESCE(?,remote_task_id),
                     output_path=COALESCE(?,output_path),error=COALESCE(?,error),updated_at=?
                 WHERE id=?",
                params![
                    status.as_str(),
                    remote_task_id,
                    output_path,
                    error,
                    crate::models::now(),
                    job_id
                ],
            )
            .map_err(err)?;
        Ok(())
    }

    pub fn media_job(&self, job_id: &str) -> Result<crate::media_jobs::MediaJob, String> {
        self.conn
            .query_row(
                "SELECT id,bot_id,conversation_id,message_id,operation_id,plan_id,model_ref,status,remote_task_id,asset_paths,output_path,retry_count,error,created_at,updated_at
                 FROM media_jobs WHERE id=?",
                [job_id],
                |row| media_job_row(row),
            )
            .map_err(err)
    }

    pub fn media_jobs_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<crate::media_jobs::MediaJob>, String> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id,bot_id,conversation_id,message_id,operation_id,plan_id,model_ref,status,remote_task_id,asset_paths,output_path,retry_count,error,created_at,updated_at
                 FROM media_jobs WHERE conversation_id=? ORDER BY created_at,
                 rowid",
            )
            .map_err(err)?;
        let rows = statement
            .query_map([conversation_id], |row| media_job_row(row))
            .map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    pub fn pending_media_jobs(&self) -> Result<Vec<crate::media_jobs::MediaJob>, String> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id,bot_id,conversation_id,message_id,operation_id,plan_id,model_ref,status,remote_task_id,asset_paths,output_path,retry_count,error,created_at,updated_at
                 FROM media_jobs WHERE status IN ('prepared','submitting','accepted','queued','running','downloading')",
            )
            .map_err(err)?;
        let rows = statement
            .query_map([], |row| media_job_row(row))
            .map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }

    /// Return an existing committed/in-flight job with the same inputs so a
    /// duplicate submission never POSTs twice.
    pub fn find_media_job_by_hash(
        &self,
        conversation_id: &str,
        payload_hash: &str,
    ) -> Result<Option<crate::media_jobs::MediaJob>, String> {
        self.conn
            .query_row(
                "SELECT id,bot_id,conversation_id,message_id,operation_id,plan_id,model_ref,status,remote_task_id,asset_paths,output_path,retry_count,error,created_at,updated_at
                 FROM media_jobs WHERE conversation_id=? AND payload_hash=?
                 AND status NOT IN ('cancelled') ORDER BY created_at DESC LIMIT 1",
                params![conversation_id, payload_hash],
                |row| media_job_row(row),
            )
            .optional()
            .map_err(err)
    }

    pub fn commit_media_job(
        &self,
        job_id: &str,
        status: crate::media_jobs::MediaJobStatus,
        output_path: &str,
    ) -> Result<(), String> {
        self.update_media_job_status(job_id, status, None, Some(output_path), None)?;
        Ok(())
    }
}

fn media_job_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<crate::media_jobs::MediaJob> {
    macro_rules! status {
        ($value:expr) => {
            match $value.as_str() {
                "prepared" => crate::media_jobs::MediaJobStatus::Prepared,
                "submitting" => crate::media_jobs::MediaJobStatus::Submitting,
                "accepted" => crate::media_jobs::MediaJobStatus::Accepted,
                "queued" => crate::media_jobs::MediaJobStatus::Queued,
                "running" => crate::media_jobs::MediaJobStatus::Running,
                "ready" => crate::media_jobs::MediaJobStatus::Ready,
                "downloading" => crate::media_jobs::MediaJobStatus::Downloading,
                "committed" => crate::media_jobs::MediaJobStatus::Committed,
                "failed" => crate::media_jobs::MediaJobStatus::Failed,
                "cancelled" => crate::media_jobs::MediaJobStatus::Cancelled,
                _ => crate::media_jobs::MediaJobStatus::Failed,
            }
        };
    }
    let raw: String = row.get(7)?;
    let status = status!(raw);
    Ok(crate::media_jobs::MediaJob {
        id: row.get(0)?,
        bot_id: row.get(1)?,
        conversation_id: row.get(2)?,
        message_id: row.get(3)?,
        operation_id: row.get(4)?,
        plan_id: row.get(5)?,
        model_ref: row.get(6)?,
        status,
        remote_task_id: row.get(8)?,
        asset_paths: serde_json::from_str(&row.get::<_, String>(9)?).unwrap_or_default(),
        output_path: row.get(10)?,
        retry_count: row.get::<_, i64>(11)?.max(0) as u32,
        error: row.get(12)?,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
        approved_at_millis: 0,
    })
}

#[cfg(test)]
mod attachment_contract_tests {
    use super::*;

    #[test]
    fn legacy_messages_load_with_an_empty_attachment_list() {
        let db = Db::memory().unwrap();
        let conversation = db.new_conversation(None).unwrap();
        db.start_turn(&conversation.id, crate::claude::MODEL, "旧文本")
            .unwrap();
        let history = serde_json::to_value(db.messages(&conversation.id, None).unwrap()).unwrap();
        assert_eq!(history[0]["attachments"], serde_json::json!([]));
    }
}
