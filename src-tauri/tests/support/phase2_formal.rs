use super::hino_chat_core::{context::PreparedContext, db::Db, memory::*, models::*};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, env, fs, time::Duration};

#[derive(Deserialize)]
pub struct Case {
    pub id: String,
    pub slice: String,
    pub question: String,
    pub focus: Option<String>,
    #[serde(default)]
    pub focus_turns: Vec<[String; 2]>,
    sources: Vec<Source>,
}

#[derive(Deserialize)]
struct Source {
    key: String,
    topic: String,
    text: String,
    placement: String,
    occurred_start: Option<String>,
    valid_from: Option<String>,
    valid_to: Option<String>,
}

pub struct Replay {
    pub db: Db,
    pub conversation: String,
    pub model: String,
    pub sources: BTreeMap<String, String>,
}

pub fn mock_model(db: &Db, base_url: &str) -> String {
    db.save_provider(ProviderInput {
        id: None,
        name: "Synthetic loopback".into(),
        base_url: base_url.into(),
        api_key: None,
        models: vec![ModelInput {
            id: None,
            model_id: "synthetic-local".into(),
            name: "Synthetic local".into(),
        }],
    })
    .unwrap()
    .models[0]
        .id
        .clone()
}

pub fn cases() -> Vec<Case> {
    let corpus = fs::read_to_string(env::var_os("HINO_FORMAL_CASES").unwrap()).unwrap();
    let rows: Vec<_> = corpus
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    if env::var_os("HINO_DEV_LEXICAL_AUDIT").is_none() {
        assert_eq!(rows.len(), 400);
    }
    rows
}

pub fn turn(db: &Db, conversation: &str, model: &str, text: &str, reply: &str) -> String {
    let (assistant, _, _, _) = db.start_turn(conversation, model, text).unwrap();
    db.finish(&assistant, reply, "complete", None).unwrap();
    db.messages(conversation, None)
        .unwrap()
        .into_iter()
        .find(|m| m.role == "user" && m.content == text)
        .unwrap()
        .id
}

pub fn seed(case: &Case, base_url: &str) -> Replay {
    let db = Db::memory().unwrap();
    let model = mock_model(&db, base_url);
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let mut sources = BTreeMap::new();
    for source in &case.sources {
        let source_id = match source.placement.as_str() {
            "historical" | "withdrawn" => {
                let conversation = db.new_conversation(Some(&model)).unwrap();
                let message_id = turn(&db, &conversation.id, &model, &source.text, "收到。");
                if source.placement == "withdrawn" {
                    store
                        .apply_user_mutation(
                            &scope,
                            UserMutation::RemoveSource {
                                operation_id: id(),
                                message_id: message_id.clone(),
                            },
                        )
                        .unwrap();
                }
                message_id
            }
            "memory" | "other_bot" => {
                let owner = if source.placement == "other_bot" {
                    db.save_bot(BotInput {
                        id: None,
                        name: "合成隔离 Bot".into(),
                        persona: String::new(),
                        avatar: AvatarChange::Keep,
                    })
                    .unwrap()
                    .id
                } else {
                    "hino".into()
                };
                let mut draft = MemoryDraft::fact(&source.text, vec![]);
                draft.topic_key = Some(source.topic.clone());
                draft.occurred_start = source.occurred_start.clone();
                draft.valid_from = source.valid_from.clone();
                draft.valid_to = source.valid_to.clone();
                store
                    .apply_user_mutation(
                        &store.scope(&owner).unwrap(),
                        UserMutation::Add {
                            operation_id: id(),
                            draft,
                        },
                    )
                    .unwrap()
                    .affected_ids
                    .remove(0)
            }
            placement => panic!("Unknown source placement: {placement}"),
        };
        assert!(sources.insert(source_id, source.key.clone()).is_none());
    }
    let conversation = db.new_conversation(Some(&model)).unwrap().id;
    if let Some(text) = &case.focus {
        turn(
            &db,
            &conversation,
            &model,
            text,
            "我猜可能是另一个事项，手头没有依据。",
        );
    }
    let mut indexed = false;
    for _ in 0..8 {
        let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
        if store.commit_history_batch(&scope, batch).unwrap().complete {
            indexed = true;
            break;
        }
    }
    assert!(indexed, "history index incomplete for {}", case.id);
    Replay {
        db,
        conversation,
        model,
        sources,
    }
}

pub fn record(
    case: &Case,
    sources: &BTreeMap<String, String>,
    context: PreparedContext,
    elapsed: Duration,
) -> Value {
    let evidence: Vec<_> = context
        .messages()
        .iter()
        .filter_map(|message| {
            let (header, body) = message.content.split_once('\n')?;
            if !header.starts_with("Reference data only") && !header.starts_with("History data;") {
                return None;
            }
            let mut wire: Value = serde_json::from_str(body).unwrap();
            let evidence_id = wire["id"].as_str().unwrap();
            wire["source_key"] = json!(sources.get(evidence_id));
            Some(wire)
        })
        .collect();
    let clarify = context
        .notice
        .reasons
        .iter()
        .any(|reason| reason.contains("先确认"));
    json!({
        "id": case.id, "slice": case.slice, "evidence": evidence, "clarify": clarify,
        "elapsed_us": elapsed.as_micros(),
    })
}

pub fn write(rows: &[Value]) {
    if env::var_os("HINO_DEV_LEXICAL_AUDIT").is_none() {
        assert_eq!(rows.len(), 400);
    }
    fs::write(
        env::var_os("HINO_FORMAL_REPLAY").unwrap(),
        serde_json::to_vec_pretty(rows).unwrap(),
    )
    .unwrap();
}
