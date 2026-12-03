//! Fixed synthetic evidence evaluation. No model calls; manual memories only.
#![cfg(feature = "legacy-memory")]
use hino_chat_core::{context::ContextAssembler, db::Db, memory::*, models::*};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

const CORPUS: &str = include_str!("../../tests/fixtures/memory/corpus.jsonl");
const DEV: &str = include_str!("../../tests/fixtures/memory/queries.dev.jsonl");
const BLIND: &str = include_str!("../../tests/fixtures/memory/queries.test.jsonl");
fn rows(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
fn string(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap().into()
}
fn optional(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().map(str::to_owned)
}
struct Fixture {
    _dir: tempfile::TempDir,
    db: Db,
    model: String,
    ids: HashMap<String, String>,
    reverse: HashMap<String, String>,
}
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synthetic-quality.sqlite");
    let db = Db::open(&path).unwrap();
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute("INSERT INTO bots(id,name,persona,created_at,updated_at) VALUES('a','小翩','温和','now','now'),('b','小芙','活泼','now','now')",[]).unwrap();
    let p = db
        .save_provider(ProviderInput {
            id: None,
            name: "mock".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            api_key: None,
            models: vec![ModelInput {
                id: None,
                model_id: "mock".into(),
                name: "mock".into(),
            }],
        })
        .unwrap();
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut reverse = HashMap::new();
    for row in rows(CORPUS) {
        let bot = string(&row, "bot_id");
        if row["type"] == "message" {
            let raw_id = string(&row, "id");
            ids.insert(raw_id.clone(), raw_id.clone());
            reverse.insert(raw_id.clone(), raw_id);
            let conv = string(&row, "conversation_id");
            sql.execute("INSERT OR IGNORE INTO conversations(id,title,updated_at,bot_id) VALUES(?,'synthetic','now',?)",rusqlite::params![conv,bot]).unwrap();
            sql.execute("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES(?,?,?,?,?,'complete','synthetic',?)",rusqlite::params![string(&row,"id"),conv,string(&row,"turn_id"),string(&row,"role"),string(&row,"content"),string(&row,"created_at")]).unwrap();
            continue;
        }
        let s = db.memory_store();
        let scope = s.scope(&bot).unwrap();
        let mut d = MemoryDraft::fact(&string(&row, "content"), vec![]);
        d.kind = serde_json::from_value(row["kind"].clone()).unwrap();
        d.epistemic = serde_json::from_value(row["epistemic"].clone()).unwrap();
        d.topic_key = optional(&row, "topic_key");
        d.occurred_start = optional(&row, "occurred_start");
        d.valid_from = optional(&row, "valid_from");
        d.valid_to = optional(&row, "valid_to");
        let corpus_id = string(&row, "id");
        let r = s.apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: corpus_id.clone(),
                draft: d,
            },
        );
        if corpus_id.ends_with("-duplicate") {
            assert!(matches!(r, Err(MemoryError::Conflict)));
            ids.insert(corpus_id, ids[&format!("{bot}-f0")].clone());
            continue;
        }
        let mid = r.unwrap().affected_ids[0].clone();
        ids.insert(corpus_id.clone(), mid.clone());
        reverse.insert(mid.clone(), corpus_id);
        let item = s.inspect(&scope, &mid).unwrap();
        if row["status"] == "forgotten" {
            s.apply_user_mutation(
                &scope,
                UserMutation::Delete {
                    operation_id: id(),
                    target: item.reference(),
                },
            )
            .unwrap();
        } else if row["status"] == "pending" {
            sql.execute("UPDATE memory_items SET status='pending' WHERE id=?", [mid])
                .unwrap();
        }
    }
    Fixture {
        _dir: dir,
        db,
        model: p.models[0].id.clone(),
        ids,
        reverse,
    }
}
#[test]
fn corpus_has_seven_categories_fixed_splits_and_real_gold_references() {
    let corpus = rows(CORPUS);
    assert_eq!(
        corpus.iter().filter(|v| v["type"] == "message").count(),
        6000
    );
    assert_eq!(corpus.iter().filter(|v| v["type"] == "memory").count(), 225);
    let ids: HashSet<_> = corpus.iter().map(|v| string(v, "id")).collect();
    let mut counts = BTreeMap::new();
    for (split, text) in [("dev", DEV), ("blind", BLIND)] {
        for q in rows(text) {
            assert_eq!(q["split"], split);
            *counts.entry((string(&q, "category"), split)).or_insert(0) += 1;
            for group in q["evidence_groups"].as_array().unwrap() {
                for source in group.as_array().unwrap() {
                    assert!(ids.contains(source.as_str().unwrap()));
                }
            }
        }
    }
    assert_eq!(counts.len(), 14);
    for ((_, split), n) in counts {
        assert_eq!(n, if split == "dev" { 10 } else { 20 });
    }
    use sha2::{Digest, Sha256};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/memory");
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
            .unwrap();
    for (name, hash) in manifest["files"].as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(root.join(name)).unwrap())
            ),
            hash.as_str().unwrap()
        );
    }
}
#[derive(Default)]
struct Metric {
    n: usize,
    recall: f64,
    hit: usize,
    ndcg: f64,
    false_injection: usize,
}
fn evaluate(split: &str, queries: &str, stage3: bool) {
    let f = fixture();
    if stage3 {
        for bot in ["a", "b", "hino"] {
            let s = f.db.memory_store();
            let scope = s.scope(bot).unwrap();
            for _ in 0..1000 {
                let b = s.prepare_history_batch(&scope).unwrap();
                if s.commit_history_batch(&scope, b.tokenize())
                    .unwrap()
                    .complete
                {
                    break;
                }
            }
            assert!(s.history_index_status(&scope).unwrap().complete);
        }
    }
    let mut metrics: BTreeMap<String, Metric> = BTreeMap::new();
    let mut cases = vec![];
    for q in rows(queries) {
        let category = string(&q, "category");
        if !stage3 && q["stage2_supported"] == false {
            cases.push(
                json!({"id":q["id"],"category":category,"status":"not_implemented_raw_history"}),
            );
            continue;
        }
        let bot = string(&q, "bot_id");
        let store = f.db.memory_store();
        let scope = store.scope(&bot).unwrap();
        let query = string(&q, "query");
        let recall = MemoryRetriever::search(&store, &scope, &query, 10).unwrap();
        assert!(!recall.index_pending);
        let c = f.db.new_bot_conversation(&bot, Some(&f.model)).unwrap();
        let input = f.db.context_input(&c.id, &f.model, &query).unwrap();
        let raw_top: Vec<_> = if stage3 {
            input.excerpts.iter().map(|m| m.id.clone()).collect()
        } else {
            vec![]
        };
        let prepared = ContextAssembler::assemble(input, None).unwrap();
        let mut top: Vec<_> = recall.items.iter().map(|i| i.memory.id.clone()).collect();
        if stage3 {
            if !raw_top.is_empty() {
                let mut combined = raw_top;
                combined.extend(top);
                top = combined;
            }
            top.truncate(10);
        }
        let mut injected: Vec<_> = prepared
            .notice
            .memory_details
            .iter()
            .map(|m| m.id.clone())
            .collect();
        if stage3 {
            injected.extend(
                prepared
                    .notice
                    .history_details
                    .iter()
                    .map(|h| h.message_id.clone()),
            );
        }
        let wire = serde_json::to_string(prepared.messages()).unwrap();
        for item in &recall.items {
            assert_eq!(item.memory.bot_id, bot);
            assert!(item.sources.iter().all(|s| s.source_kind == "manual"));
        }
        for h in &prepared.notice.history_details {
            assert!(
                h.message_id.starts_with(&format!("{bot}-msg")),
                "raw Bot leakage"
            );
        }
        for forbidden in q["forbidden_sources"].as_array().unwrap() {
            if let Some(mid) = f.ids.get(forbidden.as_str().unwrap()) {
                assert!(!top.contains(mid), "forbidden retrieval {}", q["id"]);
                assert!(!injected.contains(mid), "forbidden injection {}", q["id"]);
            }
        }
        let groups: Vec<Vec<String>> = q["evidence_groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                g.as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|id| {
                        f.ids
                            .get(id.as_str().unwrap())
                            .cloned()
                            .or_else(|| stage3.then(|| id.as_str().unwrap().to_string()))
                    })
                    .collect()
            })
            .collect();
        let recall_score = if groups.is_empty() {
            0.0
        } else {
            groups
                .iter()
                .filter(|g| g.iter().any(|id| top.contains(id)))
                .count() as f64
                / groups.len() as f64
        };
        let sufficient = !groups.is_empty()
            && groups
                .iter()
                .all(|g| g.iter().any(|id| injected.contains(id)))
            && q["required_facts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|fact| wire.contains(fact.as_str().unwrap()));
        let rank = top
            .iter()
            .take(5)
            .position(|id| groups.iter().any(|g| g.contains(id)));
        let m = metrics.entry(category.clone()).or_default();
        m.n += 1;
        m.recall += recall_score;
        m.hit += usize::from(sufficient);
        m.ndcg += rank.map_or(0.0, |r| 1.0 / ((r + 2) as f64).log2());
        m.false_injection += usize::from(groups.is_empty() && !injected.is_empty());
        cases.push(json!({"id":q["id"],"query":q["query"],"category":category,"evidence_groups":q["evidence_groups"],"required_facts":q["required_facts"],"required_time":q["required_time"],"forbidden_sources":q["forbidden_sources"],"expected_uncertain":q["expected_uncertain"],"recall":recall_score,"injected_sufficient":sufficient,"candidate_ids":top.iter().map(|id|f.reverse.get(id).unwrap_or(id)).collect::<Vec<_>>(),"injected_ids":injected.iter().map(|id|f.reverse.get(id).unwrap_or(id)).collect::<Vec<_>>(),"memory_bytes":prepared.messages().iter().filter(|m|m.content.starts_with("Reference data only")).map(|m|m.content.len()).sum::<usize>(),"history_details":prepared.notice.history_details,"notice":prepared.notice.reasons}));
    }
    let summary:BTreeMap<_,_>=metrics.iter().map(|(category,m)|(category,json!({"n":m.n,"recall_at_10":m.recall/m.n as f64,"injected_sufficient_at_5":m.hit as f64/m.n as f64,"ndcg_at_5":m.ndcg/m.n as f64,"false_injection":m.false_injection}))).collect();
    let output = json!({"dataset":"g2-synthetic-v3","split":split,"mode":"manual_memory_unknown_window_conservative","categories":summary,"cases":cases,"raw_history":if stage3 {"evaluated_local_fts"}else{"not_implemented"},"automatic_extraction":"not_implemented","real_model":"not_run","blind_policy":"Existing v3 holdout reused for regression and history's first evaluation, not a new independent blind study; no holdout-specific aliases or tuning."});
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(if stage3 {
        "../.local/validation-3"
    } else {
        "../.local/validation-2"
    });
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join(format!("quality-{split}.json")),
        serde_json::to_string_pretty(&output).unwrap(),
    )
    .unwrap();
    println!("{split}: {}", serde_json::to_string(&summary).unwrap());
    for category in ["same_keyword", "cross_session", "state_change"] {
        let m = &metrics[category];
        assert!(m.recall / m.n as f64 >= 0.90, "{category}: Recall@10");
        assert!(
            m.hit as f64 / m.n as f64 >= 0.95,
            "{category}: injected evidence"
        );
        assert!(m.ndcg / m.n as f64 >= 0.85, "{category}: nDCG");
    }
    let m = &metrics["no_evidence"];
    assert!(
        m.false_injection as f64 / m.n as f64 <= 0.05,
        "unsupported question must not force evidence"
    );
    if stage3 {
        let m = &metrics["old_event_date"];
        assert!(
            m.recall / m.n as f64 >= 0.9 && m.hit as f64 / m.n as f64 >= 0.9,
            "raw history evidence gate"
        );
    }
}
#[test]
fn development_memory_evidence_quality() {
    evaluate("dev", DEV, false);
}
#[test]
fn held_out_memory_evidence_quality() {
    evaluate("blind", BLIND, false);
}
#[test]
fn development_seven_category_history_quality() {
    evaluate("dev", DEV, true);
}
#[test]
fn held_out_seven_category_history_quality() {
    evaluate("blind", BLIND, true);
}
