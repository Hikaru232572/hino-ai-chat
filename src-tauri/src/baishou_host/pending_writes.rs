use super::{
    provenance::{conversation_tag, MESSAGE_PREFIX},
    BaiShouHost, HostError,
};
use crate::db::Db;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::Mutex,
};

const FILE: &str = "pending-writes.json";
const LIMIT: usize = 500;

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct PendingWrite {
    pub(super) bot_id: String,
    pub(super) conversation_id: String,
    pub(super) message_id: String,
    created_at: String,
}

impl PendingWrite {
    pub(crate) fn new(bot: &str, conversation: &str, message: &str) -> Self {
        Self {
            bot_id: bot.into(),
            conversation_id: conversation.into(),
            message_id: message.into(),
            created_at: chrono::Utc::now().to_rfc3339(),
        }
    }

    fn same_key(&self, other: &Self) -> bool {
        self.bot_id == other.bot_id
            && self.conversation_id == other.conversation_id
            && self.message_id == other.message_id
    }
}

fn queue_error(code: &str, error: impl std::fmt::Display) -> HostError {
    HostError::new(code, format!("BaiShou 待写队列操作失败（{error}）。"))
}

fn read_queue(path: &Path) -> Result<Vec<PendingWrite>, HostError> {
    match fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|error| queue_error("QUEUE_INVALID", error))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(queue_error("QUEUE_READ_FAILED", error)),
    }
}

impl BaiShouHost {
    pub(crate) fn scrub_pending_text(&self) -> Result<(), HostError> {
        let path = self.config.data_root.join(FILE);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(queue_error("QUEUE_READ_FAILED", error)),
        };
        let items: Vec<serde_json::Value> =
            serde_json::from_slice(&bytes).map_err(|error| queue_error("QUEUE_INVALID", error))?;
        if items
            .iter()
            .any(|item| item.get("user_text").is_some() || item.get("reply").is_some())
        {
            self.update_queue(|_| (true, ()))?;
        }
        Ok(())
    }

    fn update_queue<T>(
        &self,
        update: impl FnOnce(&mut Vec<PendingWrite>) -> (bool, T),
    ) -> Result<T, HostError> {
        let write_error = |error| queue_error("QUEUE_WRITE_FAILED", error);
        let _io = self
            .pending_io
            .lock()
            .map_err(|_| HostError::new("QUEUE_LOCK_FAILED", "BaiShou 待写队列锁不可用。"))?;
        let root = &self.config.data_root;
        fs::create_dir_all(root).map_err(write_error)?;
        // Also guard read/replace when two development hosts share a path.
        let _exclusive = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(root.join(".pending-writes.lock"))
            .map_err(write_error)?;
        let path = root.join(FILE);
        let mut items = read_queue(&path)?;
        let (changed, result) = update(&mut items);
        if changed {
            let mut temp = tempfile::NamedTempFile::new_in(root).map_err(write_error)?;
            serde_json::to_writer(&mut temp, &items)
                .map_err(io::Error::other)
                .map_err(write_error)?;
            temp.write_all(b"\n").map_err(write_error)?;
            temp.as_file().sync_all().map_err(write_error)?;
            temp.persist(path)
                .map_err(|error| write_error(error.error))?;
        }
        Ok(result)
    }

    pub(crate) fn enqueue_write(&self, item: PendingWrite) -> Result<bool, HostError> {
        let (added, dropped) = self.update_queue(|items| {
            if items.iter().any(|existing| existing.same_key(&item)) {
                return (false, (false, 0));
            }
            items.push(item);
            let dropped = items.len().saturating_sub(LIMIT);
            items.drain(..dropped);
            (true, (true, dropped))
        })?;
        if dropped > 0 {
            eprintln!("BaiShou pending write limit: dropped {dropped} oldest item(s)");
        }
        Ok(added)
    }

    pub(crate) fn discard_pending_source(
        &self,
        bot: &str,
        conversation: Option<&str>,
    ) -> Result<(), HostError> {
        let path = self.config.data_root.join(FILE);
        if !path
            .try_exists()
            .map_err(|error| queue_error("QUEUE_READ_FAILED", error))?
        {
            return Ok(());
        }
        self.remove_pending(|item| {
            item.bot_id == bot && conversation.is_none_or(|id| item.conversation_id == id)
        })
    }

    pub(crate) async fn discard_pending_record(
        &self,
        bot: &str,
        memory: &str,
    ) -> Result<(), HostError> {
        // The manual command holds the Bot gate. Look up provenance only when
        // a lost acknowledgement could otherwise recreate this record.
        if !read_queue(&self.config.data_root.join(FILE))?
            .iter()
            .any(|item| item.bot_id == bot)
        {
            return Ok(());
        }
        let list = self.list(bot).await?;
        let tags = list["records"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|record| record["id"] == memory)
            .and_then(|record| record["tags"].as_array());
        if let Some(tags) = tags {
            self.remove_pending(|item| {
                item.bot_id == bot
                    && tags
                        .iter()
                        .any(|tag| tag == &conversation_tag(&item.conversation_id))
                    && tags
                        .iter()
                        .any(|tag| tag == &format!("{MESSAGE_PREFIX}{}", item.message_id))
            })?;
        }
        Ok(())
    }

    fn remove_pending(&self, remove: impl Fn(&PendingWrite) -> bool) -> Result<(), HostError> {
        self.update_queue(|items| {
            let before = items.len();
            items.retain(|item| !remove(item));
            (before != items.len(), ())
        })
    }

    pub(super) fn pending_contains(&self, key: &PendingWrite) -> Result<bool, HostError> {
        Ok(read_queue(&self.config.data_root.join(FILE))?
            .iter()
            .any(|item| item.same_key(key)))
    }

    pub(crate) async fn replay_pending_writes(
        &self,
        db: &Mutex<Result<Db, String>>,
        enabled: impl Fn() -> bool + Send,
    ) -> Result<(), HostError> {
        let _replay = self.pending_replay.lock().await;
        let mut first_item_error = None;
        for item in read_queue(&self.config.data_root.join(FILE))? {
            if !enabled() {
                return Ok(());
            }
            let source = {
                let guard = db
                    .lock()
                    .map_err(|error| queue_error("SOURCE_LOOKUP_FAILED", error))?;
                let db = guard
                    .as_ref()
                    .map_err(|error| queue_error("SOURCE_LOOKUP_FAILED", error))?;
                let text = db.baishou_pending_text(&item.bot_id, &item.conversation_id, &item.message_id)
                    .map_err(|error| queue_error("SOURCE_LOOKUP_FAILED", error))?;
                if let Some((user, reply)) = text {
                    let model = db.conversation_agent_model_id(&item.conversation_id)
                        .and_then(|id| id.map(|id| db.resolve_runtime_model(&id)).transpose())
                        .map_err(|error| queue_error("SOURCE_LOOKUP_FAILED", error))?;
                    Some((user, reply, model))
                } else {
                    None
                }
            };
            // The model call runs outside the Bot gate so recall and revocation
            // can continue while the next turn's memories are being extracted.
            let prepared = match source {
                Some((user, reply, model)) => Some(self.prepare_write(user, reply, model).await?),
                None => None,
            };
            // Keep the successful store and its durable acknowledgement inside
            // the same gate used by all manual mutations and source revocation.
            let _bot = self.lock_bot(&item.bot_id).await;
            if !enabled() {
                return Ok(());
            }
            let still_allowed = {
                let guard = db
                    .lock()
                    .map_err(|error| queue_error("SOURCE_LOOKUP_FAILED", error))?;
                guard
                    .as_ref()
                    .map_err(|error| queue_error("SOURCE_LOOKUP_FAILED", error))?
                    .baishou_source_allowed(
                        &item.bot_id,
                        &item.conversation_id,
                        Some(&item.message_id),
                    )
                    .map_err(|error| queue_error("SOURCE_LOOKUP_FAILED", error))?
            };
            let result = match prepared {
                Some(prepared) if still_allowed => self.write_completed_turn(&item, prepared).await,
                _ => Ok(()),
            };
            // A deleted or unfinished source is terminal. Service or disk
            // failures leave this and subsequent items for a later pass.
            if let Err(error) = result {
                if matches!(
                    error.code.as_str(),
                    "VAULT_NOT_FOUND" | "INVALID_RECALL_SCORE"
                ) {
                    first_item_error.get_or_insert(error);
                    continue;
                }
                if error.code != "TURN_UNAVAILABLE" {
                    return Err(error);
                }
            }
            self.remove_pending(|pending| pending.same_key(&item))?;
        }
        first_item_error.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::baishou_host::Config;

    #[test]
    fn pending_capacity_retains_newest_and_duplicate_keys_do_not_evict() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::development(dir.path()).unwrap();
        let queue = config.data_root.join(FILE);
        let host = BaiShouHost::new(config).unwrap();
        host.update_queue(|items| {
            items.extend((0..LIMIT).map(|n| {
                PendingWrite::new(
                    "synthetic-bot",
                    "synthetic-conversation",
                    &format!("message-{n}"),
                )
            }));
            (true, ())
        })
        .unwrap();

        assert!(!host
            .enqueue_write(PendingWrite::new(
                "synthetic-bot",
                "synthetic-conversation",
                "message-0",
            ))
            .unwrap());
        assert_eq!(read_queue(&queue).unwrap()[0].message_id, "message-0");
        assert!(host
            .enqueue_write(PendingWrite::new(
                "synthetic-bot",
                "synthetic-conversation",
                "message-new",
            ))
            .unwrap());
        let items = read_queue(&queue).unwrap();
        assert_eq!(items.len(), LIMIT);
        assert_eq!(items.first().unwrap().message_id, "message-1");
        assert_eq!(items.last().unwrap().message_id, "message-new");
    }

    #[tokio::test]
    async fn shutdown_drain_leaves_pending_items_after_its_budget() {
        use crate::chat::AppState;
        use std::{
            sync::Arc,
            time::{Duration, Instant},
        };

        let dir = tempfile::tempdir().unwrap();
        let config = Config::development(dir.path()).unwrap();
        let queue = config.data_root.join(FILE);
        let host = Arc::new(BaiShouHost::new(config).unwrap());
        host.enqueue_write(PendingWrite::new(
            "synthetic-bot",
            "synthetic-conversation",
            "synthetic-message",
        ))
        .unwrap();
        let _in_flight = host.pending_replay.lock().await;
        let app = AppState::new(Db::memory()).with_baishou_write(host.clone());
        let started = Instant::now();
        tokio::time::timeout(Duration::from_secs(7), app.drain_baishou_writes())
            .await
            .unwrap();
        assert!(started.elapsed() >= Duration::from_secs(5));
        assert_eq!(read_queue(&queue).unwrap().len(), 1);
    }

    #[test]
    fn migration_removes_s5_text_while_preserving_the_pending_key() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::development(dir.path()).unwrap();
        let queue = config.data_root.join(FILE);
        fs::create_dir_all(&config.data_root).unwrap();
        fs::write(&queue, r#"[{"bot_id":"bot","conversation_id":"conv","message_id":"message","user_text":"synthetic user","reply":"synthetic reply","created_at":"2026-12-02T00:00:00Z"}]"#).unwrap();
        BaiShouHost::new(config)
            .unwrap()
            .scrub_pending_text()
            .unwrap();
        let data = fs::read_to_string(queue).unwrap();
        let rows: Vec<PendingWrite> = serde_json::from_str(&data).unwrap();
        assert_eq!(rows[0].message_id, "message");
        assert!(!data.contains("synthetic"));
    }
}
