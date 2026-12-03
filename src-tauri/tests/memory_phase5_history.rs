//! Isolated synthetic history fact and literal transcript acceptance.
#![cfg(feature = "legacy-memory")]
use hino_chat_core::{
    chat::AppState,
    context::ContextAssembler,
    db::Db,
    memory::{
        Epistemic, HistoryQuery, HistoryRecall, HistoryRetriever, MemoryDraft, MemoryKind,
        UserMutation,
    },
    models::{id, ModelInput, ProviderInput, WireMessage},
};
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
struct Message {
    id: String,
    bot_id: String,
    conversation_id: String,
    turn_id: String,
    role: String,
    content: String,
    created_at: String,
}

#[derive(Deserialize)]
struct UserOriginal {
    id: String,
    created_at: String,
    content: String,
}

#[derive(Deserialize)]
struct FactSource {
    #[serde(flatten)]
    message: UserOriginal,
    required_facts: [String; 2],
}

#[derive(Deserialize)]
struct Pilot {
    subject: String,
    question: String,
    assistant: Message,
    user: FactSource,
    insufficient: Vec<UserOriginal>,
}

const FIXTURE: &str = include_str!("../../tests/fixtures/memory/history-facts-v1/cases.json");
const MANIFEST: &str = include_str!("../../tests/fixtures/memory/history-facts-v1/manifest.json");
const CORPUS: &str = include_str!("../../tests/fixtures/memory/corpus.jsonl");
const DEV: &str = include_str!("../../tests/fixtures/memory/queries.dev.jsonl");
const HELD_OUT: &str = include_str!("../../tests/fixtures/memory/queries.test.jsonl");

#[derive(Deserialize)]
struct HistoryCase {
    case_id: String,
    subject: String,
    assistant_id: String,
    adjacent_id: String,
    plan_id: String,
    user: FactSource,
}

#[derive(Deserialize)]
struct Cases {
    pilot: Pilot,
    dev: Vec<HistoryCase>,
    held_out: Vec<HistoryCase>,
}

fn cases() -> Cases {
    serde_json::from_str(FIXTURE).unwrap()
}

fn rows_by_id(text: &str) -> HashMap<String, Value> {
    text.lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            (row["id"].as_str().unwrap().into(), row)
        })
        .collect()
}

struct Fixture {
    app: AppState,
    sql: Connection,
    _dir: tempfile::TempDir,
    model: String,
    bot: String,
}

impl Fixture {
    fn new(bot: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic-history.sqlite");
        let db = Db::open(&path).unwrap();
        let sql = Connection::open(&path).unwrap();
        sql.execute_batch(
            "PRAGMA foreign_keys=ON;
             INSERT INTO bots(id,name,persona,created_at,updated_at)
             VALUES('a','小翩','温和','now','now'),('b','小芙','活泼','now','now');",
        )
        .unwrap();
        let p = db
            .save_provider(ProviderInput {
                id: None,
                name: "synthetic".into(),
                base_url: "http://127.0.0.1:9/v1".into(),
                api_key: None,
                models: vec![ModelInput {
                    id: None,
                    model_id: "synthetic-history".into(),
                    name: "synthetic".into(),
                }],
            })
            .unwrap();
        Self {
            _dir: dir,
            app: AppState::new(Ok(db)),
            sql,
            model: p.models[0].id.clone(),
            bot: bot.into(),
        }
    }

    fn message(&self, m: &Message) {
        self.sql
            .execute(
                "INSERT OR IGNORE INTO conversations(id,title,updated_at,bot_id)
             VALUES(?,'synthetic','now',?)",
                params![m.conversation_id, m.bot_id],
            )
            .unwrap();
        self.sql.execute(
            "INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at)
             VALUES(?,?,?,?,?,'complete','synthetic',?)",
            params![m.id, m.conversation_id, m.turn_id, m.role, m.content, m.created_at],
        ).unwrap();
    }

    fn user(&self, source: &UserOriginal) {
        self.message(&Message {
            id: source.id.clone(),
            bot_id: self.bot.clone(),
            conversation_id: "synthetic-organizer-notes".into(),
            turn_id: source.id.clone(),
            role: "user".into(),
            content: source.content.clone(),
            created_at: source.created_at.clone(),
        });
    }

    fn original_plan(&self, plan: &Value) {
        let mut draft = MemoryDraft::fact(plan["content"].as_str().unwrap(), vec![]);
        draft.kind = MemoryKind::Episode;
        draft.epistemic = Epistemic::Plan;
        draft.occurred_start = plan["occurred_start"].as_str().map(str::to_owned);
        self.app
            .with_db(|db| {
                let store = db.memory_store();
                let scope = store.scope(&self.bot).unwrap();
                store
                    .apply_user_mutation(
                        &scope,
                        UserMutation::Add {
                            operation_id: plan["id"].as_str().unwrap().into(),
                            draft,
                        },
                    )
                    .map_err(|e| e.to_string())
            })
            .unwrap();
    }

    fn index(&self, bot: &str) {
        assert!(self.app.index_history_step(bot).unwrap().complete);
    }

    fn authorize(&self) {
        self.app
            .with_db(|db| {
                let grant = db.memory_chat_authorization(&self.bot, &self.model)?;
                db.set_memory_chat_authorization(&self.bot, &self.model, Some(&grant.confirmation))
            })
            .unwrap();
    }

    fn revoke_grant(&self) {
        self.app
            .with_db(|db| db.set_memory_chat_authorization(&self.bot, &self.model, None))
            .unwrap();
    }

    fn remove_source(&self, message_id: &str) {
        self.app
            .with_db(|db| {
                let store = db.memory_store();
                let scope = store.scope(&self.bot).unwrap();
                store
                    .apply_user_mutation(
                        &scope,
                        UserMutation::RemoveSource {
                            operation_id: id(),
                            message_id: message_id.into(),
                        },
                    )
                    .map_err(|e| e.to_string())
            })
            .unwrap();
    }

    fn lookup(&self, bot: &str, query: &HistoryQuery) -> HistoryRecall {
        self.app
            .with_db(|db| {
                let store = db.memory_store();
                let scope = store.scope(bot).unwrap();
                // The date-bounded UI route delegates to this exact lexical call.
                HistoryRetriever::search(&store, &scope, query, 10).map_err(|e| e.to_string())
            })
            .unwrap()
    }

    fn recall_and_assemble(&self, question: &str) -> (Vec<String>, Vec<WireMessage>) {
        let conv = self
            .app
            .new_conversation(&self.bot, Some(&self.model))
            .unwrap();
        self.app
            .with_db(|db| {
                let input = db.context_input(&conv.id, &self.model, question).unwrap();
                let top = input
                    .excerpts
                    .iter()
                    .take(10)
                    .map(|m| m.id.clone())
                    .collect();
                let prepared = ContextAssembler::assemble(input, None).unwrap();
                db.validate_context(&prepared).unwrap();
                Ok((top, prepared.messages().to_vec()))
            })
            .unwrap()
    }

    fn outbound(&self, question: &str) -> Vec<WireMessage> {
        let conv = self
            .app
            .new_conversation(&self.bot, Some(&self.model))
            .unwrap();
        let request = id();
        let (_, _, messages, endpoint) = self
            .app
            .prepare(
                &request,
                &conv.id,
                &self.model,
                question,
                CancellationToken::new(),
            )
            .unwrap();
        self.app.release(&request);
        assert_eq!(endpoint.url, "http://127.0.0.1:9/v1/chat/completions");
        messages
    }
}

fn history_packets(messages: &[WireMessage]) -> Vec<Value> {
    messages
        .iter()
        .filter_map(|message| {
            let (header, body) = message.content.split_once('\n')?;
            header
                .starts_with("History data;")
                .then(|| serde_json::from_str(body).unwrap())
        })
        .collect()
}

fn sufficient(messages: &[WireMessage], source: &FactSource) -> bool {
    let packets = history_packets(messages);
    packets.len() == 1
        && packets.iter().all(|packet| {
            packet["id"] == source.message.id
                && packet["role"] == "user"
                && packet["at"] == source.message.created_at
                && packet["text"] == source.message.content
                && source
                    .required_facts
                    .iter()
                    .all(|fact| packet["text"].as_str().unwrap().contains(fact))
        })
}

fn assert_no_evidence(messages: &[WireMessage], assistant: &Message) {
    assert!(history_packets(messages).is_empty(), "{messages:?}");
    assert!(
        messages.iter().all(|m| {
            !m.content.contains(&assistant.content) && !m.content.starts_with("Reference data only")
        }),
        "{messages:?}"
    );
}

fn assert_assistant_excluded(messages: &[WireMessage], assistant: &Message) {
    assert!(
        messages
            .iter()
            .all(|m| !m.content.contains(&assistant.content)),
        "{messages:?}"
    );
    assert!(history_packets(messages)
        .iter()
        .all(|p| p["id"] != assistant.id && p["role"] == "user"));
}

fn recording_range(subject: &str, message: &Message, days: i64) -> HistoryQuery {
    let recorded = chrono::DateTime::parse_from_rfc3339(&message.created_at).unwrap();
    let from = recorded + chrono::Duration::days(days);
    HistoryQuery {
        text: subject.into(),
        from: Some(from.to_rfc3339()),
        to: Some((from + chrono::Duration::days(1)).to_rfc3339()),
    }
}

fn assert_literal_quote(fixture: &Fixture, subject: &str, message: &Message) {
    let found = fixture.lookup(&fixture.bot, &recording_range(subject, message, 0));
    assert!(found.complete);
    let excerpt = found
        .items
        .iter()
        .find(|item| item.message_id == message.id)
        .unwrap_or_else(|| panic!("missing literal quote {}: {:?}", message.id, found.items));
    assert_eq!(excerpt.role, "assistant");
    assert_eq!(excerpt.conversation_id, message.conversation_id);
    assert_eq!(excerpt.recorded_at, message.created_at);
    assert_eq!(excerpt.char_offset, 0);
    assert_eq!(excerpt.char_length, message.content.chars().count() as i64);
    assert_eq!(excerpt.text, message.content);
}

#[test]
fn pilot_history_fact_requires_same_subject_both_fields_and_authorization() {
    let p = cases().pilot;
    let ungranted = Fixture::new(&p.assistant.bot_id);
    ungranted.message(&p.assistant);
    ungranted.user(&p.user.message);
    ungranted.index(&ungranted.bot);
    assert_no_evidence(&ungranted.outbound(&p.question), &p.assistant);

    let f = Fixture::new(&p.assistant.bot_id);
    f.message(&p.assistant);
    f.index(&f.bot);
    f.authorize();
    assert_no_evidence(&f.outbound(&p.question), &p.assistant);
    for source in &p.insufficient {
        f.user(source);
        f.index(&f.bot);
        assert_no_evidence(&f.outbound(&p.question), &p.assistant);
        f.remove_source(&source.id);
    }
    f.user(&p.user.message);
    f.index(&f.bot);
    let (top, wire) = f.recall_and_assemble(&p.question);
    assert_eq!(top, [p.user.message.id.clone()]);
    assert!(sufficient(&wire, &p.user), "{wire:?}");
    let authorized = f.outbound(&p.question);
    assert!(sufficient(&authorized, &p.user), "{authorized:?}");
    assert_assistant_excluded(&authorized, &p.assistant);

    f.revoke_grant();
    assert_no_evidence(&f.outbound(&p.question), &p.assistant);
    f.authorize();
    f.remove_source(&p.user.message.id);
    f.index(&f.bot);
    let (top, wire) = f.recall_and_assemble(&p.question);
    assert!(top.is_empty(), "{top:?}");
    assert_no_evidence(&wire, &p.assistant);
    assert_no_evidence(&f.outbound(&p.question), &p.assistant);
}

#[test]
fn fixture_and_original_inputs_match_frozen_hashes() {
    let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
    assert_eq!(manifest["version"], "history-facts-v1");
    let files = manifest["sha256"].as_object().unwrap();
    let contents = [
        ("cases.json", FIXTURE),
        ("../corpus.jsonl", CORPUS),
        ("../queries.dev.jsonl", DEV),
        ("../queries.test.jsonl", HELD_OUT),
    ];
    assert_eq!(files.len(), contents.len());
    for (name, content) in contents {
        let digest = format!("{:x}", Sha256::digest(content.as_bytes()));
        assert_eq!(files[name], digest, "{name}");
    }
}

#[test]
fn pilot_dated_quote_returns_the_assistant_words_with_live_scope() {
    let p = cases().pilot;
    let f = Fixture::new(&p.assistant.bot_id);
    f.message(&p.assistant);
    f.index(&f.bot);
    f.index("b");
    assert_literal_quote(&f, &p.subject, &p.assistant);
    let date = recording_range(&p.subject, &p.assistant, 0);
    assert!(f.lookup("b", &date).items.is_empty());
    // The purported event day is one day after the message was recorded.
    assert!(f
        .lookup(&f.bot, &recording_range(&p.subject, &p.assistant, 1))
        .items
        .is_empty());
    f.remove_source(&p.assistant.id);
    assert!(f.lookup(&f.bot, &date).items.is_empty());
    f.index(&f.bot);
    assert!(f.lookup(&f.bot, &date).items.is_empty());
}

fn historical_facts(split: &str, cases: &[HistoryCase], original_queries: &str, count: usize) {
    let corpus = rows_by_id(CORPUS);
    let queries = rows_by_id(original_queries);
    let original_blockers: HashSet<_> = queries
        .values()
        .filter_map(|row| {
            if row["category"] != "old_event_date" {
                return None;
            }
            let gold = row["evidence_groups"][0][0].as_str().unwrap();
            (corpus[gold]["role"] == "assistant").then(|| row["id"].as_str().unwrap())
        })
        .collect();
    assert_eq!(cases.len(), count);
    assert_eq!(
        cases
            .iter()
            .map(|c| c.case_id.as_str())
            .collect::<HashSet<_>>(),
        original_blockers
    );

    let mut recalls = 0;
    let mut sufficient_local = 0;
    let mut sufficient_outbound = 0;
    for case in cases {
        let query = &queries[&case.case_id];
        assert_eq!(
            query["evidence_groups"],
            serde_json::json!([[case.assistant_id]])
        );
        assert!(query["required_time"].is_null());
        let question = query["query"].as_str().unwrap();
        assert!(question.contains(&case.subject));
        let assistant: Message =
            serde_json::from_value(corpus[&case.assistant_id].clone()).unwrap();
        let adjacent: Message = serde_json::from_value(corpus[&case.adjacent_id].clone()).unwrap();
        let plan = &corpus[&case.plan_id];
        assert_eq!(assistant.role, "assistant");
        assert_eq!(query["bot_id"], assistant.bot_id);
        assert_eq!(adjacent.role, "user");
        assert_eq!(assistant.turn_id, adjacent.turn_id);
        assert_eq!(assistant.conversation_id, adjacent.conversation_id);
        assert_eq!(assistant.bot_id, adjacent.bot_id);
        assert!(!adjacent.content.contains(&case.subject));
        assert_eq!(plan["bot_id"], assistant.bot_id);
        assert_eq!(plan["epistemic"], "plan");
        let plan_text = plan["content"].as_str().unwrap();
        assert!(plan_text.contains(&case.subject));
        assert!(!plan_text.contains("集合时间") && !plan_text.contains("入口"));
        let event =
            chrono::DateTime::parse_from_rfc3339(plan["occurred_start"].as_str().unwrap()).unwrap();
        let recorded = chrono::DateTime::parse_from_rfc3339(&case.user.message.created_at).unwrap();
        assert!(
            recorded.date_naive() < event.date_naive(),
            "{}",
            case.case_id
        );
        let dated_subject = format!("{} {}", event.date_naive(), case.subject);
        assert!(
            case.user.message.content.contains(&dated_subject),
            "{}",
            case.case_id
        );
        assert!(!corpus.contains_key(&case.user.message.id));
        assert!(case
            .user
            .required_facts
            .iter()
            .all(|fact| !assistant.content.contains(fact)));

        let f = Fixture::new(&assistant.bot_id);
        f.message(&adjacent);
        f.message(&assistant);
        f.original_plan(plan);
        f.index(&f.bot);
        f.authorize();
        let (top, wire) = f.recall_and_assemble(question);
        assert!(top.is_empty(), "{}: {top:?}", case.case_id);
        assert_no_evidence(&wire, &assistant);
        assert_no_evidence(&f.outbound(question), &assistant);

        f.user(&case.user.message);
        f.index(&f.bot);
        let (top, wire) = f.recall_and_assemble(question);
        let outbound = f.outbound(question);
        assert!(!top.contains(&assistant.id));
        assert_assistant_excluded(&wire, &assistant);
        assert_assistant_excluded(&outbound, &assistant);
        let hit = top.contains(&case.user.message.id);
        let assembled = sufficient(&wire, &case.user);
        let prepared = sufficient(&outbound, &case.user);
        println!(
            "{} {} gold={} candidates={top:?} recall={hit} sufficient={assembled} authorized={prepared}",
            split, case.case_id, case.user.message.id
        );
        if !assembled || !prepared {
            println!("{} local={wire:?} outbound={outbound:?}", case.case_id);
        }
        recalls += usize::from(hit);
        sufficient_local += usize::from(assembled);
        sufficient_outbound += usize::from(prepared);
    }
    println!(
        "{split} history facts: Recall@10 {recalls}/{count}, evidence sufficiency {sufficient_local}/{count}, authorized preparation {sufficient_outbound}/{count}, assistant-only false injections 0/{count}"
    );
    // Same 90% Recall@10 and evidence sufficiency gate as memory_quality.
    assert!(recalls * 10 >= count * 9 && sufficient_local * 10 >= count * 9);
    assert!(sufficient_outbound * 10 >= count * 9);
}

#[test]
fn development_history_fact_acceptance() {
    historical_facts("dev", &cases().dev, DEV, 4);
}

#[test]
fn held_out_history_fact_acceptance() {
    historical_facts("held-out", &cases().held_out, HELD_OUT, 11);
}

#[test]
fn dated_assistant_transcript_acceptance() {
    let corpus = rows_by_id(CORPUS);
    let cases = cases();
    for (split, set) in [("dev", cases.dev), ("held-out", cases.held_out)] {
        for case in &set {
            let assistant: Message =
                serde_json::from_value(corpus[&case.assistant_id].clone()).unwrap();
            let f = Fixture::new(&assistant.bot_id);
            f.message(&assistant);
            f.index(&f.bot);
            assert_literal_quote(&f, &case.subject, &assistant);
        }
        println!("{split} dated assistant quotes: {0}/{0}", set.len());
    }
}
