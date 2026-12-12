use super::{BaiShouHost, HostError, Rpc, State};
use serde::Deserialize;
use serde_json::json;
use std::{borrow::Cow, sync::Arc};
use tokio::sync::OwnedMutexGuard;

pub(super) const AUTO: &str = "auto";
const CONVERSATION_PREFIX: &str = "src:conversation:";
pub(super) const MESSAGE_PREFIX: &str = "src:message:";

pub(super) fn conversation_tag(id: &str) -> String {
    format!("{CONVERSATION_PREFIX}{id}")
}

pub(super) fn tag_suffix(tags: &[String]) -> String {
    format!("\n[标签: {}]", tags.join(","))
}

#[derive(Deserialize)]
pub(super) struct Record {
    pub(super) id: String,
    pub(super) content: String,
    #[serde(default)]
    pub(super) tags: Vec<String>,
}

impl Record {
    pub(super) fn text(&self) -> &str {
        self.content
            .strip_suffix(&tag_suffix(&self.tags))
            .unwrap_or(&self.content)
    }

    pub(super) fn is_eligible(&self, source_exists: &mut impl FnMut(&str, Option<&str>) -> bool) -> bool {
        let mut conversations = self.tags.iter().filter_map(|tag| tag.strip_prefix(CONVERSATION_PREFIX));
        let Some(conversation) = conversations.next() else {
            return !self.tags.iter().any(|tag| tag == AUTO || tag.starts_with(MESSAGE_PREFIX));
        };
        if conversations.any(|source| source != conversation) {
            return false;
        }
        let mut messages = self.tags.iter().filter_map(|tag| tag.strip_prefix(MESSAGE_PREFIX)).peekable();
        if messages.peek().is_some() {
            messages.all(|message| source_exists(conversation, Some(message)))
        } else {
            source_exists(conversation, None)
        }
    }

    pub(super) fn recall_text(&self) -> Cow<'_, str> {
        let text = self.text();
        let internal_tag_line = |line: &str| line.starts_with("[标签: ") && line.contains("src:");
        if text.lines().any(internal_tag_line) {
            Cow::Owned(text.lines().filter(|line| !internal_tag_line(line)).collect::<Vec<_>>().join("\n"))
        } else {
            Cow::Borrowed(text)
        }
    }
}

pub(super) async fn list_records(rpc: &Rpc, vault_id: &str) -> Result<Vec<Record>, HostError> {
    let mut reply = rpc
        .call("memory_list", json!({ "vaultId": vault_id }))
        .await?;
    serde_json::from_value(reply["records"].take())
        .map_err(|_| HostError::new("INVALID_MEMORY_LIST", "BaiShou 返回了无效的记忆列表。"))
}

impl BaiShouHost {
    pub(crate) async fn lock_bot(&self, bot_id: &str) -> OwnedMutexGuard<()> {
        let gate = Arc::clone(
            self.bot_gates
                .lock()
                .await
                .entry(bot_id.to_owned())
                .or_default(),
        );
        gate.lock_owned().await
    }

    // The caller holds the Bot gate until the corresponding Hino deletion commits.
    pub(crate) async fn revoke(
        &self,
        bot_id: &str,
        conversation: Option<&str>,
    ) -> Result<(), HostError> {
        let _active = self.manual_calls.read().await;
        let (rpc, vault_id) = {
            let mut state = self.state.lock().await;
            if !matches!(&*state, State::Running(_)) && !self.load_vaults()?.contains_key(bot_id) {
                return Ok(());
            }
            let running = match &mut *state {
                // Revocation uses the backend even when its embedding child is down.
                State::Running(running) => running,
                _ => self.running(&mut state).await?,
            };
            let Some(vault) = running.vaults.get(bot_id) else {
                return Ok(());
            };
            (running.rpc.clone(), vault.vault_id.clone())
        };
        revoke_records(&rpc, &vault_id, conversation).await?;
        if conversation.is_none() {
            let mut state = self.state.lock().await;
            let State::Running(running) = &mut *state else {
                return Err(HostError::new("HOST_UNAVAILABLE", "BaiShou 宿主已停止。"));
            };
            if let Some(vault) = running.vaults.remove(bot_id) {
                if let Err(error) = self.save_vaults(&running.vaults) {
                    running.vaults.insert(bot_id.to_owned(), vault);
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

async fn revoke_records(
    rpc: &Rpc,
    vault_id: &str,
    conversation: Option<&str>,
) -> Result<(), HostError> {
    let records = match list_records(rpc, vault_id).await {
        Ok(records) => records,
        Err(error) if error.code == "VAULT_NOT_FOUND" => return Ok(()),
        Err(error) => return Err(error),
    };
    let source = conversation.map(conversation_tag);
    let mut first_error = None;
    for record in records {
        if source
            .as_ref()
            .is_some_and(|tag| !record.tags.contains(tag))
        {
            continue;
        }
        if let Err(error) = rpc
            .call(
                "memory_delete",
                json!({ "vaultId": vault_id, "memoryId": record.id }),
            )
            .await
        {
            eprintln!("BaiShou memory revoke failed: {}", error.code);
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::State, routing::post, Json, Router};
    use serde_json::Value;
    use std::sync::Mutex;

    #[tokio::test]
    async fn revoke_attempts_remaining_records_after_one_delete_fails() {
        let attempted = Arc::new(Mutex::new(Vec::<String>::new()));
        let app = Router::new()
            .route("/rpc", post(|State(calls): State<Arc<Mutex<Vec<String>>>>, Json(request): Json<Value>| async move {
                if request["method"] == "memory_list" {
                    return Json(json!({"ok":true,"result":{"records":[
                        {"id":"fail","content":"synthetic","tags":["src:conversation:target"]},
                        {"id":"pass","content":"synthetic","tags":["src:conversation:other","src:conversation:target"]},
                        {"id":"other","content":"synthetic","tags":["src:conversation:other"]}
                    ]}}));
                }
                let id = request["params"]["memoryId"].as_str().unwrap();
                calls.lock().unwrap().push(id.into());
                if id == "fail" {
                    Json(json!({"ok":false,"code":"SYNTHETIC_FAILURE"}))
                } else {
                    Json(json!({"ok":true,"result":{"deleted":true}}))
                }
            }))
            .with_state(attempted.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let rpc = Rpc {
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            port,
            token: "synthetic".into(),
        };
        let error = revoke_records(&rpc, "synthetic-vault", Some("target"))
            .await
            .unwrap_err();
        assert_eq!(error.code, "SYNTHETIC_FAILURE");
        assert_eq!(*attempted.lock().unwrap(), ["fail", "pass"]);
        server.abort();
    }
}
