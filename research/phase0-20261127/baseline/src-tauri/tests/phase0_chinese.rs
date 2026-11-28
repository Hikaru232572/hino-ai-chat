
use hino_chat_core::{db::Db, memory::*};
use serde_json::{json, Value};
use std::{collections::HashMap, fs, path::Path, time::Instant};

fn rows(path: &Path) -> Vec<Value> {
    fs::read_to_string(path).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

#[test]
fn phase0_chinese_retrieval() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let db = Db::memory().unwrap();
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let docs = rows(&root.join("documents.jsonl"));
    let start = Instant::now();
    let mut ids = HashMap::new();
    for doc in docs {
        let id = doc["id"].as_str().unwrap();
        let r = store.apply_user_mutation(&scope, UserMutation::Add {
            operation_id: id.into(),
            draft: MemoryDraft::fact(doc["text"].as_str().unwrap(), vec![]),
        }).unwrap();
        ids.insert(id.to_owned(), r.affected_ids[0].clone());
    }
    let mut n = 0;
    loop {
        n += 1;
        let sample = MemoryRetriever::search(&store, &scope, "校验", 10).unwrap();
        if !sample.index_pending { break; }
        assert!(n < 30, "index coverage could not be established");
    }
    let index_s = start.elapsed().as_secs_f64();
    let mut results = Vec::new();
    for q in rows(&root.join("queries.jsonl")) {
        let mut variants = vec![(q["slice"].as_str().unwrap(), q["query"].as_str().unwrap())];
        if let Some(raw) = q["unbound"].as_str() {
            variants.push(("context_unbound", raw));
        }
        for (slice, query) in variants {
            let id = &ids[q["gold"].as_str().unwrap()];
            let before = Instant::now();
            let recall = MemoryRetriever::search(&store, &scope, query, 10).unwrap();
            let millis = before.elapsed().as_secs_f64() * 1000.0;
            assert!(!recall.index_pending);
            let rank = recall.items.iter().position(|item| item.memory.id == *id).map(|index| index + 1);
            results.push(json!({"id":q["id"], "slice":slice, "rank":rank, "ms":millis}));
        }
    }
    let result = json!({"index_s_with_manual_ingest":index_s, "rows":results});
    fs::write(root.join("results/hino-chinese.json"), serde_json::to_string_pretty(&result).unwrap()).unwrap();
}
