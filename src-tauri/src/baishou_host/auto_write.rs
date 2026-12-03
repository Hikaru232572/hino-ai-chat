use super::{
    extraction::extract_facts,
    pending_writes::PendingWrite,
    provenance::{conversation_tag, list_records, tag_suffix, Record, AUTO, MESSAGE_PREFIX},
    BaiShouHost, HostError, Rpc, State,
};
use crate::agent_models::{messages_url, RuntimeModel};
use serde_json::{json, Value};
use std::collections::HashSet;

const DUPLICATE_SCORE: f64 = 0.92;
const RECORD_LIMIT: usize = 600;
const REPLY_LIMIT: usize = 300;
const FACT_PREFIX: &str = "src:fact:";
const MERGE_SCORE: f64 = 0.70;

pub(super) enum PreparedWrite {
    Skip,
    Summary(String, String),
    Facts(Vec<String>, RuntimeModel),
}

impl BaiShouHost {
    pub(super) async fn prepare_write(
        &self,
        user: String,
        reply: String,
        model: Option<RuntimeModel>,
    ) -> Result<PreparedWrite, HostError> {
        if !matches!(&*self.state.lock().await, State::Running(_)) {
            return Err(session_changed());
        }
        if std::env::var("HINO_BAISHOU_WRITE_MODE").as_deref() == Ok("summary") {
            return Ok(PreparedWrite::Summary(user, reply));
        }
        let Some(model) = model else {
            return Ok(PreparedWrite::Skip);
        };
        tokio::select! {
            biased;
            _ = self.auto_write_stop.cancelled() => Err(session_changed()),
            extracted = extract_facts(&self.http, &model, &user, &reply) => {
                match extracted {
                    Some(facts) if !facts.is_empty() => Ok(PreparedWrite::Facts(facts, model)),
                    Some(_) => Ok(PreparedWrite::Skip),
                    None => {
                        eprintln!("BaiShou write skipped: FACT_EXTRACTION_FAILED");
                        Ok(PreparedWrite::Skip)
                    }
                }
            }
        }
    }

    pub(super) async fn write_completed_turn(
        &self,
        item: &PendingWrite,
        prepared: PreparedWrite,
    ) -> Result<(), HostError> {
        tokio::select! {
            biased;
            _ = self.auto_write_stop.cancelled() =>
                Err(HostError::new("HOST_SHUTDOWN", "BaiShou 宿主正在关闭。")),
            result = async {
                if !self.pending_contains(item)? {
                    return Err(HostError::new("TURN_UNAVAILABLE", "该轮对话已不存在。"));
                }
                match prepared {
                    PreparedWrite::Skip => Ok(()),
                    PreparedWrite::Summary(user, reply) => self.search_and_store_turn(item, user, reply).await,
                    PreparedWrite::Facts(facts, model) => self.store_facts(item, facts, &model).await,
                }
            } => result,
        }
    }

    async fn search_and_store_turn(
        &self,
        item: &PendingWrite,
        user_text: String,
        reply: String,
    ) -> Result<(), HostError> {
        let _active = self
            .manual_calls
            .try_read()
            .map_err(|_| HostError::new("HOST_SHUTDOWN", "BaiShou 宿主正在关闭。"))?;
        let _dialogue = self.store_dialogue.lock().await;
        let (rpc, vault_id) = self.ensure_vault(&item.bot_id, false).await?;
        self.check_pending_session(&rpc).await?;
        let source = conversation_tag(&item.conversation_id);
        let message = format!("{MESSAGE_PREFIX}{}", item.message_id);
        let tags = vec![AUTO.to_owned(), source.clone(), message.clone()];
        let suffix = tag_suffix(&tags);
        let content = turn_record(&user_text, &reply, &suffix);
        let records = list_records(&rpc, &vault_id).await?;
        let same_source = |record: &&super::provenance::Record| {
            record.tags.contains(&source) && record.tags.iter().any(|tag| tag == AUTO)
        };
        // JSONL is authoritative for this task even if the backend crashed
        // before indexing the record or acknowledging its RPC.
        if records
            .iter()
            .filter(same_source)
            .any(|record| record.tags.contains(&message))
        {
            return Ok(());
        }
        let exact = records
            .iter()
            .filter(same_source)
            .find(|record| record.text() == content);
        // An existing copy includes its original message tag in the indexed text.
        let query = exact.map_or_else(
            || format!("{content}{suffix}"),
            |record| record.content.clone(),
        );
        let hits = rpc
            .call(
                "memory_search",
                json!({ "vaultId": vault_id, "query": query, "mode": "vector", "topK": 1 }),
            )
            .await?;
        let invalid_hit =
            || HostError::new("INVALID_RECALL_SCORE", "BaiShou 查重结果缺少向量分数。");
        let vector = hits["vector"].as_array().ok_or_else(invalid_hit)?;
        if let Some(hit) = vector.first() {
            if hit["score"].as_f64().ok_or_else(invalid_hit)? >= DUPLICATE_SCORE
                && (exact.is_some()
                    || records
                        .iter()
                        .filter(same_source)
                        .any(|record| hit["sourceId"] == record.id))
            {
                return Ok(());
            }
        }
        if !self.pending_contains(item)? {
            return Err(HostError::new("TURN_UNAVAILABLE", "待写任务已移除。"));
        }
        // A dropped HTTP future does not cancel the Node mutation. Keep this
        // backend generation fenced until it acknowledges the store or exits.
        self.mark_pending_store(&rpc, true).await?;
        let stored = rpc
            .call(
                "memory_store",
                json!({ "vaultId": vault_id, "content": content, "tags": tags }),
            )
            .await;
        if !matches!(&stored, Err(error) if error.code == "RPC_TRANSPORT_FAILED") {
            self.mark_pending_store(&rpc, false).await?;
        }
        stored.map(|_| ())
    }

    async fn store_facts(
        &self,
        item: &PendingWrite,
        facts: Vec<String>,
        model: &RuntimeModel,
    ) -> Result<(), HostError> {
        let _active = self
            .manual_calls
            .try_read()
            .map_err(|_| session_changed())?;
        let _dialogue = self.store_dialogue.lock().await;
        let (rpc, vault_id) = self.ensure_vault(&item.bot_id, false).await?;
        self.check_pending_session(&rpc).await?;
        let source = conversation_tag(&item.conversation_id);
        let message = format!("{MESSAGE_PREFIX}{}", item.message_id);
        let dialogue = dialogue_config(model);

        for (index, content) in facts.into_iter().enumerate() {
            let fact = format!("{FACT_PREFIX}{}:{index}", item.message_id);
            let records = list_records(&rpc, &vault_id).await?;
            if records.iter().any(|record| {
                record.tags.contains(&source)
                    && (record.tags.contains(&fact)
                        || record.text() == content
                        || (record.tags.contains(&message)
                            && !record.tags.iter().any(|tag| tag.starts_with(FACT_PREFIX))))
            }) {
                continue;
            }
            let mut tags = vec![AUTO.to_owned(), source.clone(), message.clone(), fact];
            let mut use_dialogue = false;
            if dialogue.is_some() {
                let initial = similar_memory_ids(&rpc, &vault_id, &content, &tags).await?;
                if let Some(union) = merged_source_tags(&records, &source, &initial, &tags) {
                    let final_ids = similar_memory_ids(&rpc, &vault_id, &content, &union).await?;
                    if !final_ids.is_empty() && final_ids.is_subset(&initial) {
                        tags = union;
                        use_dialogue = true;
                    }
                }
            }
            self.mark_pending_store(&rpc, true).await?;
            let result = async {
                if use_dialogue {
                    rpc.call("config_set_model", dialogue.clone().unwrap())
                        .await?;
                }
                rpc.call(
                    "memory_store",
                    json!({ "vaultId": vault_id, "content": content, "tags": tags }),
                )
                .await
            }
            .await;
            if use_dialogue {
                rpc.call("config_set_model", json!({ "providerId": "hino-local-dialogue", "dialogue": { "modelId": "off" } })).await?;
            }
            if !matches!(&result, Err(error) if error.code == "RPC_TRANSPORT_FAILED") {
                self.mark_pending_store(&rpc, false).await?;
            }
            result?;
        }
        Ok(())
    }

    pub(super) async fn check_pending_session(&self, rpc: &Rpc) -> Result<(), HostError> {
        let state = self.state.lock().await;
        let State::Running(running) = &*state else {
            return Err(session_changed());
        };
        if running.rpc.token != rpc.token {
            return Err(session_changed());
        }
        if running.pending_store_uncertain {
            return Err(HostError::new(
                "STORE_OUTCOME_UNKNOWN",
                "上次写入未获确认，等待 BaiShou 后端重启后再核对。",
            ));
        }
        Ok(())
    }

    async fn mark_pending_store(&self, rpc: &Rpc, uncertain: bool) -> Result<(), HostError> {
        let mut state = self.state.lock().await;
        let State::Running(running) = &mut *state else {
            return Err(session_changed());
        };
        if running.rpc.token != rpc.token {
            return Err(session_changed());
        }
        running.pending_store_uncertain = uncertain;
        Ok(())
    }
}

fn dialogue_config(model: &RuntimeModel) -> Option<Value> {
    // BaiShou persists provider settings. The local Magpie client marker is
    // suitable here; Hino's private API credentials stay in the host.
    if !crate::magpie::is_loopback(&model.base_url) || model.api_key != crate::magpie::CLIENT_KEY {
        return None;
    }
    let url = messages_url(&model.base_url).ok()?;
    Some(
        json!({ "providerId": "hino-local-dialogue", "type": "anthropic", "baseUrl": url.strip_suffix("/messages")?,
        "apiKey": model.api_key, "models": [model.model], "dialogue": { "modelId": model.model } }),
    )
}

async fn similar_memory_ids(
    rpc: &Rpc,
    vault_id: &str,
    content: &str,
    tags: &[String],
) -> Result<HashSet<String>, HostError> {
    let reply = rpc
        .call(
            "memory_search",
            json!({ "vaultId": vault_id, "query": format!("{content}{}", tag_suffix(tags)),
        "mode": "vector", "topK": 50, "minScore": MERGE_SCORE }),
        )
        .await?;
    Ok(reply["vector"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|hit| {
            hit["sourceType"] == "memory"
                && hit["score"]
                    .as_f64()
                    .is_some_and(|score| score > MERGE_SCORE)
        })
        .filter_map(|hit| hit["sourceId"].as_str().map(str::to_owned))
        .collect())
}

fn merged_source_tags(
    records: &[Record],
    source: &str,
    ids: &HashSet<String>,
    tags: &[String],
) -> Option<Vec<String>> {
    if ids.is_empty() {
        return None;
    }
    let mut union = tags.to_vec();
    for id in ids {
        let record = records.iter().find(|record| &record.id == id)?;
        if !record.tags.iter().any(|tag| tag == source)
            || !record.tags.iter().any(|tag| tag.starts_with(FACT_PREFIX))
            || record.tags.iter().any(|tag| tag.starts_with(MESSAGE_PREFIX) && tags.contains(tag))
        {
            return None;
        }
        for tag in &record.tags {
            if (tag.starts_with(MESSAGE_PREFIX) || tag.starts_with(FACT_PREFIX))
                && !union.contains(tag)
            {
                union.push(tag.clone());
            }
        }
    }
    union.sort();
    Some(union)
}

fn session_changed() -> HostError {
    HostError::new("HOST_UNAVAILABLE", "BaiShou 后端会话已变化。")
}

fn turn_record(user_text: &str, reply: &str, tag: &str) -> String {
    const USER: &str = "用户：";
    const REPLY: &str = "\n助手：";
    let reply: String = reply.trim().chars().take(REPLY_LIMIT).collect();
    let user_limit = RECORD_LIMIT
        - [USER, REPLY, tag, &reply]
            .iter()
            .map(|text| text.chars().count())
            .sum::<usize>();
    let user_text: String = user_text.trim().chars().take(user_limit).collect();
    format!("{USER}{user_text}{REPLY}{reply}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_cannot_consume_an_independent_fact_from_the_current_message() {
        let tags = |slot| vec![
            AUTO.into(),
            conversation_tag("source"),
            "src:message:turn".into(),
            format!("src:fact:turn:{slot}"),
        ];
        let records = [Record {
            id: "first".into(),
            content: "用户从2022年开始玩原神。".into(),
            tags: tags(0),
        }];
        assert!(merged_source_tags(
            &records,
            &conversation_tag("source"),
            &HashSet::from(["first".into()]),
            &tags(1),
        ).is_none());
    }

    #[test]
    fn merge_keeps_same_conversation_lineage_and_rejects_other_conversations() {
        let current = vec![
            AUTO.into(),
            conversation_tag("one"),
            "src:message:new".into(),
            "src:fact:new:0".into(),
        ];
        let record = |id, conv| Record {
            id: String::from(id),
            content: "用户偏好".into(),
            tags: vec![
                AUTO.into(),
                conversation_tag(conv),
                "src:message:old".into(),
                "src:fact:old:0".into(),
            ],
        };
        let records = [record("old", "one"), record("private", "two")];
        let both = HashSet::from([String::from("old"), String::from("private")]);
        assert!(merged_source_tags(&records, &conversation_tag("one"), &both, &current).is_none());
        let same = HashSet::from([String::from("old")]);
        let joined =
            merged_source_tags(&records, &conversation_tag("one"), &same, &current).unwrap();
        assert!(
            joined.contains(&"src:message:new".into())
                && joined.contains(&"src:message:old".into())
        );
        assert!(joined.contains(&"src:fact:old:0".into()));
    }
}
