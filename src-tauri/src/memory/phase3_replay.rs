//! Replays the same frozen synthetic turns through fixed and adaptive batching.
//! The loopback oracle recognizes fixture facts only and bills simulated usage.
use super::*;
use crate::{
    chat::AppState,
    context::ModelProfile,
    models::{ModelInput, ProviderInput},
};
use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use tokio_util::sync::CancellationToken;

const FIXTURE_REVISION: &str = "phase3-formation-v1";
const STEP: i64 = 15;
const STEPS: i64 = 16;

struct Case {
    key: String,
    bot: &'static str,
    conv: &'static str,
    fact: Option<String>,
    kind: MemoryKind,
    offset: i64,
    body: String,
}

fn workload() -> Vec<Case> {
    let groups = [
        ("a", "a-brief", 12, false, 0),
        ("b", "b-brief", 11, false, 0),
        ("a", "a-dense", 6, true, 60),
        ("b", "b-dense", 5, true, 60),
        ("a", "a-empty", 3, false, 105),
    ];
    let mut cases = Vec::new();
    for (bot, conv, size, dense, offset) in groups {
        for i in 0..size {
            let key = format!("{conv}-{i:02}");
            let kind = if i % 4 == 1 {
                MemoryKind::Episode
            } else {
                MemoryKind::Fact
            };
            let fact = if conv == "a-empty" {
                None
            } else if kind == MemoryKind::Episode {
                Some(format!("我们在合成项目 {key} 的复盘会上完成了分镜审阅"))
            } else {
                Some(format!("合成项目 {key} 的封面主色确定为湖蓝"))
            };
            let mut body = fact
                .clone()
                .unwrap_or_else(|| "你好，今天聊得很开心。".into());
            if dense {
                body.push_str(&"为便于定位原文，附上本次合成夹具的常规项目附件说明。".repeat(14));
            }
            cases.push(Case {
                key,
                bot,
                conv,
                fact,
                kind,
                offset,
                body,
            });
        }
    }
    cases
}

#[derive(Clone)]
struct Oracle(BTreeMap<String, (String, MemoryKind)>);

async fn answer(State(oracle): State<Oracle>, Json(payload): Json<Value>) -> Json<Value> {
    let wire = payload["messages"].as_array().unwrap();
    let request: Value = serde_json::from_str(wire[1]["content"].as_str().unwrap()).unwrap();
    let mut changes = Vec::new();
    for m in request["messages"].as_array().unwrap() {
        let id = m["source"]["id"].as_str().unwrap();
        if let Some((fact, kind)) = oracle.0.get(id) {
            assert_eq!(m["source"]["role"], "user");
            assert!(m["content"].as_str().unwrap().contains(fact));
            let mut draft = MemoryDraft::fact(
                fact,
                vec![SourceInput::Message {
                    message_id: id.into(),
                    support: SupportKind::Full,
                }],
            );
            draft.kind = *kind;
            changes.push(MemoryChange {
                action: ChangeAction::Add,
                target: None,
                draft,
                evidence_quote: Some(fact.clone()),
                reason: if *kind == MemoryKind::Episode {
                    ChangeReason::MeaningfulEpisode
                } else {
                    ChangeReason::Durable
                },
                time_evidence: Default::default(),
            });
        }
    }
    let job_id = request["job_id"].as_str().unwrap().to_string();
    let count = changes.len();
    let reply = serde_json::to_string(&MemoryProposal {
        protocol_version: MEMORY_PROTOCOL_VERSION,
        job_id,
        changes,
    })
    .unwrap();
    let simulated_input = wire
        .iter()
        .map(|v| v["content"].as_str().unwrap().len().div_ceil(4) + 12)
        .sum::<usize>();
    // Per-change compact output cost approximation, identical for both policies.
    let simulated_output = 35 + 100 * count;
    let stop = count <= 8 && simulated_output <= payload["max_tokens"].as_u64().unwrap() as usize;
    Json(json!({
        "choices": [{"message": {"content": reply}, "finish_reason": if stop {"stop"} else {"length"}}],
        "usage": {"prompt_tokens": simulated_input, "completion_tokens": simulated_output}
    }))
}

#[derive(Debug, Serialize)]
struct Metrics {
    policy: &'static str,
    reserved_before_replay: i64,
    calls: i64,
    input: i64,
    output: i64,
    reserved_input: i64,
    reserved_output: i64,
    cost_units: i64,
    valid_empty_windows: usize,
    failed_windows: usize,
    fact_covered: usize,
    fact_expected: usize,
    episode_covered: usize,
    episode_expected: usize,
    evidence_correct: usize,
    searchable_evidence: usize,
    evidence_saved: usize,
    pending_turns: usize,
    seconds_to_eligible_p50: Option<i64>,
    seconds_to_eligible_p95: Option<i64>,
    seconds_to_eligible_max: Option<i64>,
    within_24h: usize,
}

fn configure(db: &Db, endpoint: String, cases: &[Case]) {
    db.conn.execute_batch(
        "INSERT INTO bots(id,name,persona,created_at,updated_at) VALUES ('a','A','A','now','now'),('b','B','B','now','now');"
    ).unwrap();
    let convs = cases
        .iter()
        .map(|c| (c.bot, c.conv))
        .collect::<BTreeSet<_>>();
    for (bot, conv) in convs {
        db.conn
            .execute(
                "INSERT INTO conversations(id,title,bot_id,updated_at) VALUES(?1,?1,?2,'now')",
                params![conv, bot],
            )
            .unwrap();
    }
    let p = db
        .save_provider(ProviderInput {
            id: None,
            name: "phase3-oracle".into(),
            base_url: endpoint,
            api_key: None,
            models: vec![ModelInput {
                model_id: "fixture".into(),
                name: "fixture".into(),
                id: None,
            }],
        })
        .unwrap();
    let model = &p.models[0].id;
    db.save_chat_profile(
        model,
        ModelProfile {
            output_parameter: Some("max_tokens".into()),
            output_limit: Some(1024),
            ..Default::default()
        },
    )
    .unwrap();
    for bot in ["a", "b"] {
        db.configure_memory(bot, Some(model), true).unwrap();
    }
}

async fn replay(
    cases: &[Case],
    anchor: i64,
    endpoint: &str,
    policy: BatchPolicy,
    preused: i64,
) -> Metrics {
    let db = Db::memory().unwrap();
    configure(&db, endpoint.into(), cases);
    let day = memory_budget_day();
    db.conn
        .execute(
            "INSERT INTO memory_daily_budget(budget_day,attempts) VALUES(?,?)",
            params![day, preused],
        )
        .unwrap();
    let state = AppState::new(Ok(db));
    let mut attempts = Vec::new();
    let mut latency = BTreeMap::new();
    let mut empty = 0;
    let mut failure = 0;

    for step in 0..=STEPS {
        let offset = step * STEP;
        let unix = anchor + offset;
        let input = state.with_db(|db| {
            for case in cases.iter().filter(|c| c.offset == offset) {
                let timestamp = chrono::DateTime::from_timestamp(unix, 0).unwrap().to_rfc3339();
                db.conn.execute(
                    "INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at)
                     VALUES(?1,?3,?1,'user',?4,'complete','fixture',?5),
                           (?2,?3,?1,'assistant','收到','complete','fixture',?5)",
                    params![case.key,format!("reply-{}",case.key),case.conv,case.body,timestamp],
                ).map_err(err)?;
            }
            db.enqueue_memory_jobs_with_policy(unix, policy)?;
            db.claim_memory_job("phase3-replay", chrono::Utc::now().timestamp())
        }).unwrap();
        let Some(input) = input else { continue };
        let job = input.job_id.clone();
        attempts.push(job.clone());
        state.run_memory_work(input, CancellationToken::new()).await;
        state
            .with_db(|db| {
                let (status, receipt): (String, Option<String>) = db
                    .conn
                    .query_row(
                        "SELECT status,result_json FROM memory_jobs WHERE job_id=?",
                        [&job],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(err)?;
                if status == "succeeded" {
                    let receipt: JobCommitReceipt = decode(&receipt.unwrap()).map_err(err)?;
                    let diagnostics = receipt.diagnostics.unwrap();
                    if diagnostics.parsed_proposals == 0 {
                        empty += 1;
                    }
                    for memory in receipt.memory_ids {
                        latency.insert(memory, offset + STEP);
                    }
                } else {
                    failure += 1;
                }
                Ok(())
            })
            .unwrap();
    }

    state.with_db(|db| {
        let (calls, input, output, reserved_input, reserved_output): (i64,i64,i64,i64,i64) = db.conn.query_row(
            "SELECT count(*),coalesce(sum(coalesce(used_input,reserved_input)),0),
             coalesce(sum(coalesce(used_output,reserved_output)),0),coalesce(sum(reserved_input),0),coalesce(sum(reserved_output),0)
             FROM memory_attempts", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)),
        ).map_err(err)?;
        assert_eq!(calls, attempts.len() as i64);
        assert!(calls <= 20 - preused && input <= 160_000 && output <= 20_000);
        let audit_calls: i64 = db.conn.query_row("SELECT count(*) FROM memory_remote_deliveries", [], |r| r.get(0)).map_err(err)?;
        assert_eq!(audit_calls, calls);

        let mut evidence_saved = 0;
        let mut evidence_correct = 0;
        let mut searchable_evidence = 0;
        let mut covered = BTreeSet::new();
        let mut elapsed = Vec::new();
        let store = db.memory_store();
        for bot in ["a", "b"] {
            let scope = store.scope(bot).map_err(err)?;
            let restrictions = store.restrictions(&scope).map_err(err)?;
            let ids = db.conn.prepare("SELECT id FROM memory_items WHERE bot_id=? AND status='active'")
                .map_err(err)?.query_map([bot], |r| r.get::<_,String>(0)).map_err(err)?
                .collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
            evidence_saved += ids.len();
            for memory in ids {
                let item = store.inspect(&scope, &memory).map_err(err)?;
                let sources = store.qualified_sources(&scope, &item, &restrictions).map_err(err)?;
                let Some(gold) = cases.iter().find(|c| c.bot == bot && c.fact.as_ref() == Some(&item.content)
                    && c.kind == item.kind && sources.len() == 1 && c.key == sources[0].source_ref) else {
                    continue;
                };
                evidence_correct += 1;
                let recall = MemoryRetriever::search(&store, &scope, &item.content, 5).map_err(err)?;
                if recall.items.iter().any(|hit| hit.memory.id == memory) {
                    searchable_evidence += 1;
                    if covered.insert(gold.key.as_str()) {
                        elapsed.push(latency[&memory] - gold.offset);
                    }
                }
            }
        }
        let pending_turns = cases.iter().filter(|case| {
            let seq: i64 = db.conn.query_row("SELECT seq FROM messages WHERE id=?", [&case.key], |r| r.get(0)).unwrap();
            let covered: bool = db.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM memory_progress WHERE bot_id=? AND conversation_id=? AND lane='live' AND consumed_seq>=?)",
                params![case.bot,case.conv,seq], |r| r.get(0),
            ).unwrap();
            !covered
        }).count();
        elapsed.sort_unstable();
        let percentile = |p: usize| elapsed.len().checked_sub(1).map(|_| elapsed[(elapsed.len() * p).div_ceil(100) - 1]);
        let expected = |kind| cases.iter().filter(|c| c.kind == kind && c.fact.is_some()).count();
        let coverage = |kind| cases.iter().filter(|c| c.kind == kind && covered.contains(c.key.as_str())).count();
        Ok(Metrics {
            policy: match policy { BatchPolicy::Adaptive => "adaptive", BatchPolicy::Fixed(_) => "fixed-four" },
            reserved_before_replay: preused, calls, input, output, reserved_input, reserved_output,
            cost_units: input + 4 * output, valid_empty_windows: empty, failed_windows: failure,
            fact_covered: coverage(MemoryKind::Fact), fact_expected: expected(MemoryKind::Fact),
            episode_covered: coverage(MemoryKind::Episode), episode_expected: expected(MemoryKind::Episode),
            evidence_correct, searchable_evidence, evidence_saved, pending_turns,
            seconds_to_eligible_p50: percentile(50), seconds_to_eligible_p95: percentile(95),
            seconds_to_eligible_max: elapsed.last().copied(), within_24h: elapsed.iter().filter(|&&s| s <= 86400).count(),
        })
    }).unwrap()
}

#[tokio::test]
async fn phase3_fixed_and_adaptive_use_identical_load_and_budget() {
    let cases = workload();
    let oracle = Oracle(
        cases
            .iter()
            .filter_map(|c| Some((c.key.clone(), (c.fact.clone()?, c.kind))))
            .collect(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/v1/chat/completions", post(answer))
                .with_state(oracle),
        )
        .await
        .unwrap()
    });
    let anchor = chrono::Utc::now().timestamp();
    for preused in [0, 16] {
        let fixed = replay(&cases, anchor, &endpoint, BatchPolicy::Fixed(4), preused).await;
        let adaptive = replay(&cases, anchor, &endpoint, BatchPolicy::Adaptive, preused).await;
        println!(
            "PHASE3_REPLAY {}",
            json!({"fixture": FIXTURE_REVISION, "turns":cases.len(), "fixed":fixed, "adaptive":adaptive})
        );
        for m in [fixed, adaptive] {
            assert_eq!(m.evidence_saved, m.evidence_correct, "{m:?}");
            assert_eq!(m.failed_windows, 0, "{m:?}");
            if preused == 0 {
                assert_eq!(m.fact_covered, m.fact_expected, "{m:?}");
                assert_eq!(m.episode_covered, m.episode_expected, "{m:?}");
                assert_eq!(m.within_24h, m.fact_expected + m.episode_expected, "{m:?}");
                assert_eq!(m.pending_turns, 0, "{m:?}");
                assert_eq!(m.valid_empty_windows, 1, "{m:?}");
            } else {
                assert_eq!(m.calls, 4, "{m:?}");
                assert!(m.pending_turns > 0, "{m:?}");
            }
        }
    }
    server.abort();
}
