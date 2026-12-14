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
            db.interrupt_workspace_undo_records()?;
            db.recover_delegated_tasks()?;
            db.recover_automations()?;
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
        let mut st = self
            .conn
            .prepare(
                "SELECT b.id,b.name,b.persona,b.avatar_png IS NOT NULL,b.updated_at,b.memory_mode,s.value
                 FROM bots b
                 LEFT JOIN settings s ON s.key = 'bot_workspace:' || b.id
                 ORDER BY b.id='hino' DESC,b.created_at,b.rowid",
            )
            .map_err(err)?;
        let rows = st
            .query_map([], |r| {
                let workspace: Option<String> = r.get(6)?;
                Ok(Bot {
                    memory_mode: r.get(5)?,
                    workspace: workspace.filter(|value| !value.trim().is_empty()),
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
        if input.memory_mode.as_deref().is_some_and(|mode| !matches!(mode, "session_only" | "baishou")) {
            return Err("子 Bot 的记忆模式必须为 session_only 或 baishou。".into());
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
                    "UPDATE bots SET name=?,persona=?,updated_at=?,memory_mode=coalesce(?,memory_mode) WHERE id=?",
                    params![name, input.persona, time, input.memory_mode, bid],
                )
                .map_err(err)?
                == 0
            {
                return Err("人物不存在，请刷新。".into());
            }
        } else {
            tx.execute(
                "INSERT INTO bots(id,name,persona,created_at,updated_at,memory_mode) VALUES(?,?,?,?,?,coalesce(?,'session_only'))",
                params![bid, name, input.persona, time, time, input.memory_mode],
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
    pub fn conversation_allows_baishou(&self, conversation_id: &str) -> Result<bool, String> {
        self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations c JOIN bots b ON b.id=c.bot_id
             WHERE c.id=? AND b.memory_mode='baishou' AND (
                 (c.bot_id='hino' AND c.session_kind='hino_personal')
                 OR (c.bot_id<>'hino' AND c.session_kind<>'agent_task')))",
            [conversation_id], |row| row.get(0),
        ).map_err(err)
    }

    pub fn baishou_source_allowed(
        &self, bot_id: &str, conversation: &str, assistant: Option<&str>,
    ) -> Result<bool, String> {
        if self.find_conversation_bot(conversation)?.as_deref() != Some(bot_id)
            || !self.conversation_allows_baishou(conversation)?
        {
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
            "DELETE FROM settings WHERE key=? OR key=?",
            params![format!("last_conversation:{bot}"), format!("bot_workspace:{bot}")],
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
        self.new_bot_conversation_with_agent(bot, model, None, None)
    }

    pub fn new_bot_conversation_with_agent(
        &self, bot: &str, model: Option<&str>, agent: Option<&str>, session_kind: Option<&str>,
    ) -> Result<Conversation, String> {
        let session_kind = match (bot, session_kind) {
            ("hino", None | Some("hino_personal")) => "hino_personal",
            (_, Some("agent_task")) => "agent_task",
            ("hino", Some("bot_personal")) => return Err("Hino 使用内置个人会话。".into()),
            (_, None | Some("bot_personal")) => "bot_personal",
            (_, Some("hino_personal")) => return Err("只有 Hino 可以创建个人会话。".into()),
            (_, Some(_)) => return Err("无效的会话类型。".into()),
        };
        let agent_model_id = match agent {
            Some(id) => {
                self.validate_agent_target(id)?;
                Some(id.to_owned())
            }
            None if session_kind == "hino_personal" => None,
            None => self.setting("agent_model_id")?,
        };
        let c = Conversation {
            session_kind: session_kind.into(),
            agent_model_id,
            workspace: None,
            id: id(),
            bot_id: bot.into(),
            title: "新对话".into(),
            model_entry_id: model.map(str::to_owned),
            updated_at: now(),
        };
        self.conn
            .execute(
                "INSERT INTO conversations(id,title,model_entry_id,updated_at,bot_id,agent_model_id,session_kind) VALUES(?,?,?,?,?,?,?)",
                params![c.id, c.title, c.model_entry_id, c.updated_at, c.bot_id, c.agent_model_id, c.session_kind],
            )
            .map_err(err)?;
        Ok(c)
    }
    pub fn conversations(&self) -> Result<Vec<Conversation>, String> {
        let mut st = self
            .conn
            .prepare(
                "SELECT c.id,c.title,c.model_entry_id,c.updated_at,c.bot_id,c.agent_model_id,c.session_kind,s.value
                 FROM conversations c
                 LEFT JOIN settings s ON s.key = 'agent_workspace:' || c.id
                 ORDER BY c.updated_at DESC,c.rowid DESC",
            )
            .map_err(err)?;
        let rows = st
            .query_map([], |r| {
                let workspace: Option<String> = r.get(7)?;
                Ok(Conversation {
                    session_kind: r.get(6)?,
                    workspace: workspace.filter(|value| !value.trim().is_empty()),
                    id: r.get(0)?,
                    title: r.get(1)?,
                    model_entry_id: r.get(2)?,
                    agent_model_id: r.get(5)?,
                    updated_at: r.get(3)?,
                    bot_id: r.get(4)?,
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(rows)
    }

    pub fn project_folders(&self) -> Result<Vec<String>, String> {
        let Some(raw) = self.setting("project_folders")? else {
            return Ok(Vec::new());
        };
        let list: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
        Ok(list.into_iter().filter(|p| !p.trim().is_empty()).collect())
    }

    pub fn add_project_folder(&self, path: &str) -> Result<Vec<String>, String> {
        let Some(valid) = Self::validate_workspace_path(Some(path))? else {
            return Err("请选择有效的本地文件夹。".into());
        };
        let normalized = valid.to_string_lossy().into_owned();
        let mut folders = self.project_folders()?;
        let exists = folders.iter().any(|existing| {
            #[cfg(windows)]
            {
                existing.eq_ignore_ascii_case(&normalized)
            }
            #[cfg(not(windows))]
            {
                existing == &normalized
            }
        });
        if !exists {
            folders.push(normalized);
            let encoded = serde_json::to_string(&folders).map_err(|e| e.to_string())?;
            self.set_setting("project_folders", &encoded)?;
        }
        Ok(folders)
    }

    pub fn remove_project_folder(&self, path: &str) -> Result<Vec<String>, String> {
        let target = path.trim();
        let mut folders = self.project_folders()?;
        folders.retain(|existing| {
            #[cfg(windows)]
            {
                !existing.eq_ignore_ascii_case(target)
            }
            #[cfg(not(windows))]
            {
                existing != target
            }
        });
        let encoded = serde_json::to_string(&folders).map_err(|e| e.to_string())?;
        self.set_setting("project_folders", &encoded)?;
        Ok(folders)
    }

    pub fn conversation_usage(
        &self,
        conversation: &str,
    ) -> Result<Option<ConversationUsage>, String> {
        let Some(raw) = self.setting(&format!("conv_usage:{conversation}"))? else {
            return Ok(None);
        };
        Ok(serde_json::from_str(&raw).ok())
    }

    pub fn save_conversation_usage(
        &self,
        conversation: &str,
        usage: &ConversationUsage,
    ) -> Result<(), String> {
        let encoded = serde_json::to_string(usage).map_err(|e| e.to_string())?;
        self.set_setting(&format!("conv_usage:{conversation}"), &encoded)
    }
    pub(crate) fn validate_agent_target(&self, id: &str) -> Result<(), String> {
        let (provider, url, model): (String, String, String) = self.conn.query_row(
            "SELECT provider,base_url,model_id FROM agent_models WHERE id=?", [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional().map_err(err)?.ok_or("模型不存在，请刷新。")?;
        if crate::native::is_native_url(&url) {
            return Err("此连接仅用于原生操作。".into());
        }
        if provider == "magpie" && !self.magpie_model_metadata(&url, &model)?.is_some_and(|m| m.is_chat()) {
            return Err("请从当前 Magpie 目录选择聊天模型。".into());
        }
        Ok(())
    }

    pub fn set_conversation_agent_model(&self, conversation_id: &str, agent_model_id: &str) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        self.set_conversation_agent_model_in(&tx, conversation_id, agent_model_id)?;
        tx.commit().map_err(err)
    }

    pub(crate) fn set_conversation_agent_model_in(
        &self,
        tx: &rusqlite::Transaction<'_>,
        conversation_id: &str,
        agent_model_id: &str,
    ) -> Result<(), String> {
        self.validate_agent_target(agent_model_id)?;
        let changed = self.conversation_agent_model_id(conversation_id)?.as_deref() != Some(agent_model_id);
        if tx.execute("UPDATE conversations SET agent_model_id=? WHERE id=?",
            params![agent_model_id,conversation_id]).map_err(err)? == 0 {
            return Err("对话不存在。".into());
        }
        if changed {
            tx.execute("UPDATE agent_contexts SET pending_cleanup=1 WHERE conversation_id=?", [conversation_id]).map_err(err)?;
            tx.execute("DELETE FROM agent_sessions WHERE conversation_id=?", [conversation_id]).map_err(err)?;
        }
        Ok(())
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
        let mut st=self.conn.prepare(
            "SELECT m.id,m.conversation_id,m.turn_id,m.role,m.content,m.status,m.model_label,m.created_at,m.error,
                    n.parts_json,n.metadata_json
             FROM messages m LEFT JOIN native_message_outputs n ON n.message_id=m.id
             WHERE m.conversation_id=?1 AND m.seq<coalesce((SELECT seq FROM messages WHERE id=?2 AND conversation_id=?1),9223372036854775807)
             ORDER BY m.seq DESC LIMIT 50"
        ).map_err(err)?;
        let rows = st
            .query_map(params![conv, before], |r| {
                let message = Message {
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
                    parts: None,
                    native_metadata: None,
                    blocks: vec![],
                    run_id: None,
                };
                Ok((message, r.get::<_, Option<String>>(9)?, r.get::<_, Option<String>>(10)?))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        let mut messages = Vec::with_capacity(rows.len());
        for (mut message, parts, metadata) in rows.into_iter().rev() {
            if let Some((parts, metadata)) = parts.zip(metadata) {
                if self.native_output_available(conv, &message.id).unwrap_or(false) {
                    message.parts = serde_json::from_str(&parts).ok();
                    message.native_metadata = serde_json::from_str(&metadata).ok();
                }
            }
            messages.push(message);
        }
        self.populate_message_attachments(&mut messages)?;
        self.populate_message_blocks(&mut messages)?;
        Ok(messages)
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
    /// Commit an authorized native turn's text projection into local history.
    pub fn commit_native_turn(
        &self,
        conversation: &str,
        bot: &str,
        label: &str,
        user_text: &str,
        texts: &[String],
    ) -> Result<String, String> {
        self.commit_native_turn_with_assets(conversation, bot, label, user_text, texts, &[])
    }

    /// Keep attachment provenance with the turn and recheck it before
    /// publishing text, in the same transaction as the history revision.
    pub fn commit_native_turn_with_assets(
        &self,
        conversation: &str,
        bot: &str,
        label: &str,
        user_text: &str,
        texts: &[String],
        asset_ids: &[String],
    ) -> Result<String, String> {
        self.commit_native_messages(
            conversation, bot, label, user_text, asset_ids, &texts.join("\n"),
            NativeTurnStatus::Complete, None,
        )
    }

    pub fn commit_native_turn_with_output(
        &self,
        conversation: &str,
        bot: &str,
        label: &str,
        user_text: &str,
        asset_ids: &[String],
        output: &NativeOutput,
    ) -> Result<String, String> {
        let validated = NativeProjection::from_output(output)?;
        self.commit_native_messages(
            conversation, bot, label, user_text, asset_ids, &validated.text,
            output.status, Some(&validated),
        )
    }

    fn commit_native_messages(
        &self,
        conversation: &str,
        bot: &str,
        label: &str,
        user_text: &str,
        asset_ids: &[String],
        content: &str,
        status: NativeTurnStatus,
        output: Option<&NativeProjection<'_>>,
    ) -> Result<String, String> {
        let submission = crate::attachments::AttachmentSubmission {
            ids: asset_ids.to_vec(),
            ..Default::default()
        };
        submission.validate()?;
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        if self.conversation_bot(conversation)? != bot {
            return Err("会话归属校验失败，未提交原生回合。".into());
        }

        let store = self.memory_store();
        let scope = store.scope(bot).map_err(|e| e.to_string())?;
        let restrictions = store.chat_restrictions(&scope).map_err(|e| e.to_string())?;
        if !restrictions.holds.is_empty() {
            return Err("会话存在待处理的隐私限制，未提交原生回合。".into());
        }
        let turn = id();
        let user = id();
        let assistant = id();
        let status = match status {
            NativeTurnStatus::Complete => "complete",
            NativeTurnStatus::Stopped => "stopped",
            NativeTurnStatus::Truncated => "truncated",
        };
        let timestamp = now();
        let title: String = user_text.trim().chars().take(28).collect();
        tx.execute(
            "UPDATE conversations SET updated_at=?1,
             title=CASE WHEN ?3<>'' AND NOT EXISTS(SELECT 1 FROM messages WHERE conversation_id=?2)
                        THEN ?3 ELSE title END WHERE id=?2",
            params![timestamp, conversation, title],
        )
        .map_err(err)?;
        for (mid, role, text, status) in [
            (&user, "user", user_text, "complete"),
            (&assistant, "assistant", content, status),
        ] {
            tx.execute(
                "INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                 params![mid, conversation, turn, role, text, status, label, timestamp],
            )
            .map_err(err)?;
            if crate::memory::remote::contains_credential(text)
                || restrictions.contains_protected_text(text).map_err(|e| e.to_string())?
            {
                tx.execute(
                    "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed) VALUES(?,?,0,0)",
                    params![mid, bot],
                ).map_err(err)?;
            }
        }
        tx.execute(
            "INSERT INTO message_context_links(bot_id,assistant_message_id,kind,source_ref,source_version)
             VALUES(?1,?2,'message',?3,1)",
            params![bot, assistant, user],
        ).map_err(err)?;
        self.attach_user_message(&tx, bot, conversation, &user, &submission)?;
        self.inherit_attachment_dependencies(&tx, bot, conversation, &user, &assistant, &[])?;
        if let Some(output) = output {
            tx.execute(
                "INSERT INTO native_message_outputs(message_id,parts_json,metadata_json) VALUES(?,?,?)",
                params![assistant, output.parts_json, output.metadata_json],
            ).map_err(err)?;
            for asset in &output.assets {
                tx.execute(
                    "INSERT INTO native_message_assets(id,message_id,media_type,bytes) VALUES(?,?,?,?)",
                    params![asset.id, assistant, asset.media_type, asset.bytes],
                ).map_err(err)?;
            }
        }
        self.bump_history_revision(&tx, conversation)?;
        tx.commit().map_err(err)?;
        Ok(assistant)
    }

    pub(crate) fn native_output_available(&self, conversation: &str, message: &str) -> Result<bool, String> {
        let allowed: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages a
               JOIN messages u ON u.conversation_id=a.conversation_id AND u.turn_id=a.turn_id AND u.role='user'
               LEFT JOIN message_ai_state ast ON ast.message_id=a.id
               LEFT JOIN message_ai_state ust ON ust.message_id=u.id
               WHERE a.id=?1 AND a.conversation_id=?2 AND a.role='assistant'
                 AND a.status IN ('complete','stopped','truncated')
                 AND coalesce(ast.ai_allowed,1)=1 AND coalesce(ast.privacy_cancelled,0)=0
                 AND coalesce(ust.ai_allowed,1)=1 AND coalesce(ust.privacy_cancelled,0)=0)",
            params![message, conversation], |row| row.get(0),
        ).map_err(err)?;
        if !allowed || !self.attachment_sources_valid(conversation, message)? {
            return Ok(false);
        }
        let bot = self.conversation_bot(conversation)?;
        let store = self.memory_store();
        let scope = store.scope(&bot).map_err(|e| e.to_string())?;
        let restrictions = store.checked_chat_restrictions(&scope, conversation, None).map_err(|e| e.to_string())?;
        Ok(restrictions.holds.is_empty() && !restrictions.messages.contains(message))
    }

    pub fn native_message_asset(
        &self,
        conversation: &str,
        message: &str,
        asset: &str,
    ) -> Result<NativeMessageAsset, String> {
        let unavailable = "该原生产物不可用，可能已撤回或不属于当前会话。";
        let tx = self.conn.unchecked_transaction().map_err(err)?;
        if !self.native_output_available(conversation, message)? {
            return Err(unavailable.into());
        }
        let output = tx.query_row(
            "SELECT media_type,bytes FROM native_message_assets
             WHERE id=?1 AND message_id=?2 AND length(bytes)<=?3",
            params![asset, message, NATIVE_ASSET_LIMIT as i64],
            |row| Ok(NativeMessageAsset { media_type: row.get(0)?, bytes: row.get(1)? }),
        ).optional().map_err(err)?.ok_or(unavailable)?;
        tx.commit().map_err(err)?;
        Ok(output)
    }
}

const NATIVE_ASSET_LIMIT: usize = 16 * 1024 * 1024;
const NATIVE_OUTPUT_LIMIT: usize = 32 * 1024 * 1024;
const NATIVE_PART_LIMIT: usize = 256;

struct NativeAsset<'a> {
    id: String,
    media_type: &'a str,
    bytes: &'a [u8],
}

struct NativeProjection<'a> {
    text: String,
    parts_json: String,
    metadata_json: String,
    assets: Vec<NativeAsset<'a>>,
}

impl<'a> NativeProjection<'a> {
    fn from_output(output: &'a NativeOutput) -> Result<Self, String> {
        if output.parts.is_empty() || output.parts.len() > NATIVE_PART_LIMIT {
            return Err("原生响应分段缺失或超过上限。".into());
        }
        let mut assets = Vec::new();
        let mut parts = Vec::with_capacity(output.parts.len());
        let mut texts = Vec::new();
        let mut total = 0_usize;
        for part in &output.parts {
            let size = match part {
                NativeOutputPart::Text(text) => text.len(),
                NativeOutputPart::Image { bytes, .. } | NativeOutputPart::Audio { bytes, .. } => bytes.len(),
            };
            total = total.saturating_add(size);
            if total > NATIVE_OUTPUT_LIMIT {
                return Err("原生产物超过保存上限。".into());
            }
            let (media_type, bytes, image) = match part {
                NativeOutputPart::Text(text) => {
                    texts.push(text.as_str());
                    parts.push(MessagePart::Text { text: text.clone() });
                    continue;
                }
                NativeOutputPart::Image { media_type, bytes } => (media_type, bytes, true),
                NativeOutputPart::Audio { media_type, bytes } => (media_type, bytes, false),
            };
            let valid = if image {
                crate::media_gateway::MediaFormat::sniff(bytes).is_some_and(|format| {
                    format != crate::media_gateway::MediaFormat::Mp4 && format.content_type() == media_type
                })
            } else {
                crate::attachments::valid_audio_header(media_type, bytes)
            };
            if bytes.len() > NATIVE_ASSET_LIMIT || !valid {
                return Err("原生产物超过大小限制或媒体类型无效。".into());
            }
            let asset_id = id();
            let byte_size = bytes.len() as u64;
            parts.push(if image {
                MessagePart::Image { asset_id: asset_id.clone(), media_type: media_type.clone(), byte_size }
            } else {
                MessagePart::Audio { asset_id: asset_id.clone(), media_type: media_type.clone(), byte_size }
            });
            assets.push(NativeAsset { id: asset_id, media_type, bytes });
        }
        let mut text = texts.join("\n");
        if text.trim().is_empty() {
            if assets.is_empty() {
                return Err("原生服务没有返回可保存的内容。".into());
            }
            text = "（原生模型生成了媒体产物。）".into();
        }

        let clean_label = |text: &str| -> Option<String> {
            if crate::memory::remote::contains_credential(text) {
                return None;
            }
            let clean = text.chars().filter(|ch| !ch.is_control()).take(300).collect::<String>();
            (!clean.trim().is_empty()).then_some(clean)
        };
        let metadata = NativeMessageMetadata {
            search_queries: output.metadata.search_queries.iter()
                .filter_map(|text| clean_label(text)).take(20).collect(),
            sources: output.metadata.sources.iter().filter_map(|source| {
                if source.url.len() > 2048 || crate::memory::remote::contains_credential(&source.url) {
                    return None;
                }
                let url = reqwest::Url::parse(&source.url).ok()?;
                if url.scheme() != "https" || url.host().is_none()
                    || !url.username().is_empty() || url.password().is_some()
                {
                    return None;
                }
                Some(NativeSource { url: url.into(), title: source.title.as_deref().and_then(clean_label) })
            }).take(20).collect(),
            usage: output.metadata.usage.filter(|usage| usage.input_tokens >= 0 && usage.output_tokens >= 0),
            structured: output.metadata.structured,
        };
        let parts_json = serde_json::to_string(&parts).map_err(|_| "无法保存原生内容。")?;
        let metadata_json = serde_json::to_string(&metadata).map_err(|_| "无法保存原生元数据。")?;
        Ok(Self { text, parts_json, metadata_json, assets })
    }
}

use crate::media_jobs::{MediaJob, MediaJobStatus, StoredMediaJob};
use crate::model_operations::MediaBinding;

const MEDIA_JOB_COLUMNS: &str =
    "id,bot_id,conversation_id,message_id,operation_id,plan_id,model_ref,status,remote_task_id,
     asset_paths,output_path,retry_count,error,created_at,updated_at,approved_at_millis,authorization";

impl Db {
    /// Claim a newly approved action before transport. The unique bound-plan
    /// index coordinates concurrent callers and independent DB connections.
    pub(crate) fn claim_media_job(
        &self,
        job: &MediaJob,
        binding: &MediaBinding,
        payload_hash: &str,
    ) -> Result<(MediaJob, bool), String> {
        let authorization = serde_json::to_string(binding).map_err(|_| "无法保存媒体任务授权。")?;
        let asset_paths = serde_json::to_string(&job.asset_paths).map_err(|_| "无法保存媒体任务附件。")?;
        let inserted = self.conn.execute(
            "INSERT INTO media_jobs(id,bot_id,conversation_id,message_id,operation_id,plan_id,
                 model_ref,recipient,payload_hash,status,asset_paths,created_at,updated_at,
                 approved_at_millis,authorization)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?12,?13,?14)
             ON CONFLICT DO NOTHING",
            params![
                job.id, job.bot_id, job.conversation_id, job.message_id, job.operation_id,
                job.plan_id, job.model_ref, binding.recipient, payload_hash, job.status.as_str(),
                asset_paths, job.created_at, job.approved_at_millis, authorization,
            ],
        ).map_err(err)?;
        if inserted == 1 {
            return Ok((job.clone(), true));
        }
        let existing = self.media_job_for_plan(&job.plan_id)?
            .ok_or("无法保存媒体任务。")?;
        Ok((existing, false))
    }

    pub(crate) fn media_job_for_plan(&self, plan_id: &str) -> Result<Option<MediaJob>, String> {
        self.conn.query_row(
            &format!("SELECT {MEDIA_JOB_COLUMNS} FROM media_jobs WHERE plan_id=? AND authorization IS NOT NULL"),
            [plan_id],
            media_job_row,
        ).optional().map(|row| row.map(|stored| stored.job)).map_err(err)
    }

    pub(crate) fn transition_media_job(
        &self,
        job: &MediaJob,
        status: MediaJobStatus,
        remote_task_id: Option<&str>,
        output_path: Option<&str>,
        error: Option<&str>,
    ) -> Result<bool, String> {
        self.conn.execute(
            "UPDATE media_jobs SET status=?,remote_task_id=COALESCE(?,remote_task_id),
                 output_path=COALESCE(?,output_path),error=?,updated_at=? WHERE id=? AND status=?",
            params![status.as_str(), remote_task_id, output_path, error, now(), job.id, job.status.as_str()],
        ).map(|count| count == 1).map_err(err)
    }

    pub fn media_job(&self, job_id: &str) -> Result<MediaJob, String> {
        self.stored_media_job(job_id).map(|stored| stored.job)
    }

    pub(crate) fn stored_media_job(&self, job_id: &str) -> Result<StoredMediaJob, String> {
        self.conn.query_row(
            &format!("SELECT {MEDIA_JOB_COLUMNS} FROM media_jobs WHERE id=?"),
            [job_id],
            media_job_row,
        ).map_err(err)
    }

    pub fn media_jobs_for_conversation(&self, conversation_id: &str) -> Result<Vec<MediaJob>, String> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {MEDIA_JOB_COLUMNS} FROM media_jobs WHERE conversation_id=? ORDER BY rowid DESC"
        )).map_err(err)?;
        let rows = statement.query_map([conversation_id], media_job_row).map_err(err)?;
        rows.map(|row| row.map(|stored| stored.job)).collect::<Result<Vec<_>, _>>().map_err(err)
    }

    pub(crate) fn pending_media_jobs(&self) -> Result<Vec<StoredMediaJob>, String> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {MEDIA_JOB_COLUMNS} FROM media_jobs
             WHERE status IN ('prepared','submitting','accepted','queued','running','ready','downloading')
             ORDER BY rowid"
        )).map_err(err)?;
        let rows = statement.query_map([], media_job_row).map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }
}

fn media_job_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredMediaJob> {
    fn decode<T: serde::de::DeserializeOwned>(field: usize, json: &str) -> rusqlite::Result<T> {
        serde_json::from_str(json).map_err(|error| rusqlite::Error::FromSqlConversionFailure(
            field, rusqlite::types::Type::Text, Box::new(error),
        ))
    }

    let raw: String = row.get(7)?;
    let binding = row.get::<_, Option<String>>(16)?
        .map(|json| decode(16, &json)).transpose()?;
    Ok(StoredMediaJob {
        job: MediaJob {
            id: row.get(0)?,
            bot_id: row.get(1)?,
            conversation_id: row.get(2)?,
            message_id: row.get(3)?,
            operation_id: row.get(4)?,
            plan_id: row.get(5)?,
            model_ref: row.get(6)?,
            status: MediaJobStatus::from_db(&raw),
            remote_task_id: row.get(8)?,
            asset_paths: decode(9, &row.get::<_, String>(9)?)?,
            output_path: row.get(10)?,
            retry_count: row.get::<_, i64>(11)?.max(0) as u32,
            error: row.get(12)?,
            created_at: row.get(13)?,
            updated_at: row.get(14)?,
            approved_at_millis: row.get(15)?,
        },
        binding,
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
