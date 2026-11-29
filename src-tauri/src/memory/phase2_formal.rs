use super::*;
use crate as hino_chat_core;
use crate::{chat::send_events, context::PreparedContext, models::id};
use serde_json::{json, Value};
use std::{env, fs};

#[path = "../../tests/support/phase2_formal.rs"]
mod fixtures;

const LOOPBACK_QUESTION: &str = "记得松柳剧团夜班交接约定是什么吗？";

fn authorize(db: &Db, model: &str) {
    let authorization = db.memory_chat_authorization("hino", model).unwrap();
    db.set_memory_chat_authorization("hino", model, Some(&authorization.confirmation))
        .unwrap();
}

fn marker(phase: &str) {
    println!("FORMAL_PHASE {phase}");
}

fn ms(elapsed: Duration) -> f64 {
    elapsed.as_secs_f64() * 1000.0
}

async fn prime_worker(state: &AppState) -> f64 {
    let (root, python) = state.embedding.bundle.clone().expect("pinned model bundle");
    let start = Instant::now();
    let worker = tokio::time::timeout(Duration::from_secs(30), Worker::start(python, root))
        .await
        .expect("BGE did not become ready")
        .expect("BGE worker failed");
    state.embedding.slot.lock().await.worker = Some(worker);
    ms(start.elapsed())
}

async fn fill_small_projection(state: &AppState) -> (usize, f64) {
    let start = Instant::now();
    let snapshot = state
        .with_db(|db| {
            let store = db.memory_store();
            let scope = store.scope("hino").map_err(|e| e.to_string())?;
            store.sync_memory_index(&scope).map_err(|e| e.to_string())?;
            capture(&store, scope, vec![], 0).map_err(|e| e.to_string())
        })
        .unwrap();
    if snapshot.pending.is_empty() {
        return (0, ms(start.elapsed()));
    }
    let texts: Vec<_> = snapshot
        .pending
        .iter()
        .map(|(_, body)| body.clone())
        .collect();
    let mut slot = state.embedding.slot.lock().await;
    let vectors = slot
        .worker
        .as_mut()
        .unwrap()
        .embed(
            &texts,
            &Arc::downgrade(&state.db),
            &snapshot.scope,
            snapshot.versions.privacy_epoch,
        )
        .await
        .unwrap();
    state
        .with_db(|db| {
            persist(
                db,
                &snapshot.scope,
                snapshot.versions,
                &snapshot.pending,
                vectors,
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    (texts.len(), ms(start.elapsed()))
}

#[tokio::test]
#[ignore = "requires frozen synthetic cases and the pinned local embedding worker"]
async fn phase2_formal_dense_replay() {
    replay(true).await;
}

#[tokio::test]
#[ignore = "requires frozen synthetic cases and the shipped lexical default"]
async fn phase2_formal_default_replay() {
    replay(false).await;
}

fn prepare(
    state: &AppState,
    conversation: &str,
    model: &str,
    question: &str,
    dense: &DenseHits,
) -> PreparedContext {
    state
        .with_db(|db| {
            db.prepare_remote_chat_ranked(conversation, model, question, None, dense)
                .map_err(|e| format!("{e:?}"))
        })
        .unwrap()
}

async fn replay(use_dense: bool) {
    let audit = env::var_os("HINO_DEV_LEXICAL_AUDIT").is_some();
    let state = AppState::new(Db::memory());
    assert_eq!(state.embedding.bundle.is_some(), use_dense);
    let (capture, mut received) = tokio::sync::mpsc::unbounded_channel();
    let (url, server) = loopback_server(Some(capture)).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    if use_dense {
        prime_worker(&state).await;
    }
    let mut rows = Vec::new();
    for case in fixtures::cases() {
        let replay = fixtures::seed(&case, &url);
        for [text, reply] in &case.focus_turns {
            let prior = replay
                .db
                .prepare_remote_chat(&replay.conversation, &replay.model, text, None)
                .unwrap();
            assert!(!prior.allows_remote_history() && prior.sources.is_empty());
            let (assistant, _) = replay.db.commit_context(&prior, "Synthetic setup").unwrap();
            replay
                .db
                .finish(&assistant, reply, "complete", None)
                .unwrap();
        }
        if !case.focus_turns.is_empty() {
            let store = replay.db.memory_store();
            let scope = store.scope("hino").unwrap();
            let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
            assert!(store.commit_history_batch(&scope, batch).unwrap().complete);
        }
        let unauthorized = if use_dense {
            None
        } else {
            let context = replay
                .db
                .prepare_remote_chat(&replay.conversation, &replay.model, &case.question, None)
                .unwrap();
            assert!(!context.allows_remote_history());
            assert!(
                context.sources.is_empty(),
                "unauthorized sources for {}",
                case.id
            );
            let record = fixtures::record(&case, &replay.sources, context, Duration::ZERO);
            Some(record["evidence"].clone())
        };
        authorize(&replay.db, &replay.model);
        let planning = (audit || case.focus.is_some()).then(|| {
            let store = replay.db.memory_store();
            let scope = store.scope("hino").unwrap();
            let recent = query::recent_user_focus(&store, &scope, &replay.conversation).unwrap();
            let plan = QueryPlan::build(&store, &scope, &case.question, &recent).unwrap();
            let candidates = audit.then(|| {
                std::iter::once(&case.question)
                    .chain(plan.rewrite.iter())
                    .map(|text| {
                        let found = MemoryRetriever::search_candidates(
                            &store,
                            &scope,
                            text,
                            10,
                            &[],
                            plan.historical,
                            None,
                        )
                        .unwrap();
                        json!({"query": text, "sources": found.items.iter().map(|item| {
                        replay.sources.get(&item.memory.id)
                    }).collect::<Vec<_>>()})
                    })
                    .collect::<Vec<_>>()
            });
            json!({"entity_candidates": plan.entity_candidates, "anchor": plan.anchor,
                   "rewrite": plan.rewrite, "semantic_queries": plan.semantic_queries(),
                   "lexical_candidates": candidates, "recent_user_turns": recent.len()})
        });
        *state.db.lock().unwrap() = Ok(replay.db);
        if use_dense {
            state.embedding.slot.lock().await.cursors.clear();
            fill_small_projection(&state).await;
        }
        let start = Instant::now();
        let dense = state
            .embedding
            .search(
                &state,
                "hino",
                Some(&replay.conversation),
                Some(&replay.model),
                &case.question,
            )
            .await;
        let context = prepare(
            &state,
            &replay.conversation,
            &replay.model,
            &case.question,
            &dense,
        );
        let notes = context.notice.reasons.clone();
        let mut row = fixtures::record(&case, &replay.sources, context, start.elapsed());
        row["planning"] = json!(planning);
        row["notes"] = json!(notes);
        if audit || case.slice == "ambiguous" {
            let mut reply = String::new();
            send_events(
                &state,
                &replay.conversation,
                &replay.model,
                &case.question,
                None,
                &mut |event| {
                    if let Some(delta) = event.delta {
                        reply.push_str(&delta);
                    }
                    Ok(())
                },
                |_, _| async { Ok(client.clone()) },
            )
            .await
            .unwrap();
            assert!(!reply.is_empty(), "no loopback reply for {}", case.id);
            let ids = received.try_recv().expect("captured loopback request");
            let prepared_ids = row["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            assert_eq!(
                ids, prepared_ids,
                "loopback evidence differed for {}",
                case.id
            );
            row["answer_evidence"] = json!(ids
                .iter()
                .map(|id| replay.sources.get(id))
                .collect::<Vec<_>>());
            row["preflight_clarify"] = row["clarify"].clone();
            row["clarify"] = json!(reply == "clarify");
            row["loopback_reply"] = json!(reply);
        }
        if use_dense {
            row["dense_completed"] = json!(dense.source.is_some());
        } else {
            assert!(dense.source.is_none());
            row["without_grant_evidence"] = json!(unauthorized);
        }
        rows.push(row);
    }
    server.abort();
    fixtures::write(&rows);
}

fn filler_bytes() -> Vec<u8> {
    let mut seed = 20261128u32;
    let magnitude = 1.0 / (DIMENSION as f32).sqrt();
    let values = (0..DIMENSION)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            if seed & 1 == 0 {
                magnitude
            } else {
                -magnitude
            }
        })
        .collect::<Vec<_>>();
    pack_vector(&values).unwrap()
}

fn add_fact(db: &Db, topic: &str, body: &str) -> String {
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let mut draft = super::super::MemoryDraft::fact(body, vec![]);
    draft.topic_key = Some(topic.to_owned());
    store
        .apply_user_mutation(
            &scope,
            super::super::UserMutation::Add {
                operation_id: id(),
                draft,
            },
        )
        .unwrap()
        .affected_ids
        .remove(0)
}

fn seed_filler(db: &Db, from: usize, to: usize) {
    if from > to {
        return;
    }
    db.conn
        .execute(
            "WITH RECURSIVE ordinal(n) AS (SELECT ?1 UNION ALL SELECT n+1 FROM ordinal WHERE n<?2)
         INSERT INTO memory_items
         (id,bot_id,kind,content,epistemic,content_fingerprint,created_at,updated_at,
          created_revision,origin,algorithm_version,known_from_us)
         SELECT printf('scale-filler-%06d',n),'hino','fact',
         printf('合成压力填充资料第%06d项',n),'asserted',printf('fill-%06d',n),
         '2025-01-01T00:00:00Z','2025-01-01T00:00:00Z',1,'manual','formal-scale',1
         FROM ordinal",
            params![from as i64, to as i64],
        )
        .unwrap();
}

fn populate(db: &Db, n: usize, project_vectors: bool) -> (Vec<(usize, String, String)>, f64) {
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    store.sync_memory_index(&scope).unwrap();
    let mut previous = 0;
    let mut sentinels = Vec::new();
    for (ordinal, entity, answer) in [
        (1, "松柳剧团", "朱砂纸盒"),
        (
            if n > 20_000 { 20_000 } else { n / 2 },
            "海盐车站",
            "蜡笔木牌",
        ),
        (n, "雾岩茶舍", "菱形铜铃"),
    ] {
        seed_filler(db, previous + 1, ordinal - 1);
        let topic = format!("{entity}夜班交接");
        let body = format!("{entity}夜班交接约定是在门边放上{answer}。");
        let sentinel = add_fact(db, &topic, &body);
        sentinels.push((ordinal, sentinel, format!("{entity}夜班交接约定是什么？")));
        previous = ordinal;
    }
    let rebuild = Instant::now();
    while store.sync_memory_index(&scope).unwrap() {}
    let lexical_build_ms = ms(rebuild.elapsed());
    let lexical_rows: i64 = db
        .conn
        .query_row("SELECT count(*) FROM memory_fts", [], |row| row.get(0))
        .unwrap();
    assert_eq!(lexical_rows, n as i64);
    if project_vectors {
        db.conn
            .execute(
                "INSERT INTO memory_embeddings(doc_rowid,bot_id,space,vector)
         SELECT doc_rowid,bot_id,?1,?2 FROM search_documents WHERE bot_id='hino' AND dirty=0",
                params![SPACE, filler_bytes()],
            )
            .unwrap();
    }
    (sentinels, lexical_build_ms)
}

async fn encode_sentinels(state: &AppState, ids: &[(usize, String, String)]) {
    let (scope, versions, sources) = state
        .with_db(|db| {
            let store = db.memory_store();
            let scope = store.scope("hino").unwrap();
            let versions = store.versions(&scope).unwrap();
            let rules = store.restrictions(&scope).unwrap();
            let documents = ids
                .iter()
                .map(|(ordinal, id, _)| {
                    let doc = store.conn.query_row(
                "SELECT doc_rowid,source_id,kind,source_revision,char_offset,char_length
                 FROM search_documents WHERE source_id=?1", [id], document,
            ).unwrap();
                    assert_eq!(doc.row as usize, *ordinal);
                    let body = text(&store, &scope, &doc, &rules).unwrap();
                    (doc, body)
                })
                .collect::<Vec<_>>();
            Ok((scope, versions, documents))
        })
        .unwrap();
    let bodies: Vec<_> = sources.iter().map(|(_, body)| body.clone()).collect();
    let mut slot = state.embedding.slot.lock().await;
    let vectors = slot
        .worker
        .as_mut()
        .unwrap()
        .embed(
            &bodies,
            &Arc::downgrade(&state.db),
            &scope,
            versions.privacy_epoch,
        )
        .await
        .unwrap();
    state
        .with_db(|db| {
            let tx = db.conn.unchecked_transaction().unwrap();
            for ((doc, _), vector) in sources.iter().zip(vectors) {
                let bytes = pack_vector(&vector).unwrap();
                tx.execute(
                    "UPDATE memory_embeddings SET vector=?1 WHERE doc_rowid=?2",
                    params![bytes, doc.row],
                )
                .unwrap();
            }
            tx.commit().unwrap();
            Ok(())
        })
        .unwrap();
}

async fn loopback_server(
    capture: Option<tokio::sync::mpsc::UnboundedSender<Vec<String>>>,
) -> (String, tokio::task::JoinHandle<()>) {
    use axum::{routing::post, Json, Router};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let capture = capture.clone();
            async move {
                let messages = body["messages"].as_array().unwrap();
                if let Some(capture) = capture {
                    let ids = messages
                        .iter()
                        .filter_map(|message| {
                            let (header, body) = message["content"].as_str()?.split_once('\n')?;
                            (header.starts_with("Reference data only")
                                || header.starts_with("History data;"))
                            .then(|| {
                                let item: Value = serde_json::from_str(body).unwrap();
                                item["id"].as_str().unwrap().to_owned()
                            })
                        })
                        .collect();
                    capture.send(ids).unwrap();
                }
                let clarify = messages.iter().any(|message| {
                    message["role"] == "system"
                        && message["content"]
                            .as_str()
                            .is_some_and(|content| content.contains(query::AMBIGUOUS))
                });
                let content = if clarify { "clarify" } else { "synthetic" };
                let delta = json!({"choices": [{"delta": {"content": content}}]});
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {delta}\n\ndata: [DONE]\n\n"),
                )
            }
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base_url, task)
}

async fn first_tokens(state: &AppState, model: &str, samples: usize) -> Vec<f64> {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut times = Vec::new();
    for _ in 0..samples {
        let conversation = state
            .with_db(|db| db.new_conversation(Some(model)))
            .unwrap();
        let start = Instant::now();
        let mut first = None;
        send_events(
            state,
            &conversation.id,
            model,
            LOOPBACK_QUESTION,
            None,
            &mut |event| {
                if event.delta.as_ref().is_some_and(|delta| !delta.is_empty()) && first.is_none() {
                    first = Some(ms(start.elapsed()));
                }
                Ok(())
            },
            |_, _| async { Ok(client.clone()) },
        )
        .await
        .unwrap();
        times.push(first.expect("loopback first token"));
    }
    times
}

fn db_path() -> PathBuf {
    PathBuf::from(env::var_os("HINO_FORMAL_DB").unwrap())
}

fn output(value: Value) {
    fs::write(
        env::var_os("HINO_FORMAL_SCALE_OUT").unwrap(),
        serde_json::to_vec_pretty(&value).unwrap(),
    )
    .unwrap();
}

fn assert_target(context: &PreparedContext, target: &str) {
    assert!(
        context.messages().iter().any(|message| {
            message.content.starts_with("Reference data only") && message.content.contains(target)
        }),
        "prepared outbound context missed sentinel {target}",
    );
}

#[tokio::test]
#[ignore = "requires a fresh isolated SQLite path, scale output and the shipped lexical default"]
async fn phase2_formal_default_scale() {
    let path = db_path();
    assert!(!path.exists(), "the scale database must be new");
    marker("seed");
    let db = Db::open(&path).unwrap();
    let n = 20_000;
    let (sentinels, lexical_build_ms) = populate(&db, n, false);
    let (url, server) = loopback_server(None).await;
    let model = fixtures::mock_model(&db, &url);
    authorize(&db, &model);
    let conversation = db.new_conversation(Some(&model)).unwrap().id;
    let state = AppState::new(Ok(db));
    assert!(state.embedding.bundle.is_none());
    marker("lexical_baseline");
    tokio::time::sleep(Duration::from_millis(600)).await;
    marker("warm_queries");
    let mut samples = Vec::new();
    for _ in 0..40 {
        for (ordinal, id, question) in &sentinels {
            let start = Instant::now();
            let dense = state
                .embedding
                .search(&state, "hino", Some(&conversation), Some(&model), question)
                .await;
            let context = prepare(&state, &conversation, &model, question, &dense);
            let elapsed = ms(start.elapsed());
            assert!(dense.source.is_none());
            assert_target(&context, id);
            samples.push(json!({"context_ms": elapsed, "target_ordinal": ordinal}));
        }
    }
    marker("lexical_loopback");
    let ttft = first_tokens(&state, &model, 60).await;
    server.abort();
    drop(state);
    output(json!({
        "kind": "shipped_default", "scale": n, "vector_rows": 0,
        "lexical_rows": n, "lexical_index_build_ms": lexical_build_ms,
        "warm_samples": samples, "lexical_ttft_ms": ttft,
        "sqlite_bytes": fs::metadata(path).unwrap().len(),
    }));
}

#[tokio::test]
#[ignore = "requires a fresh isolated SQLite path, local BGE and scale output"]
async fn phase2_formal_app_scale() {
    let path = db_path();
    assert!(!path.exists(), "the scale database must be new");
    let n: usize = env::var("HINO_FORMAL_SCALE").unwrap().parse().unwrap();
    // Give both 20k complete-context configurations the same sample count.
    let (lexical_samples, vector_per_target, context_per_target, ttft_samples) = match n {
        2_000 => (40, 20, 20, 20),
        20_000 => (3, 40, 40, 60),
        100_000 => (0, 20, 0, 0),
        _ => panic!("Unsupported scale: {n}"),
    };
    marker("seed");
    let db = Db::open(&path).unwrap();
    let seed_start = Instant::now();
    let (sentinels, lexical_build_ms) = populate(&db, n, true);
    let fixture_build_ms = ms(seed_start.elapsed());
    let (url, server) = loopback_server(None).await;
    let model = fixtures::mock_model(&db, &url);
    authorize(&db, &model);
    let conversation = db.new_conversation(Some(&model)).unwrap().id;
    let mut state = AppState::new(Ok(db));
    marker("lexical_baseline");
    tokio::time::sleep(Duration::from_millis(600)).await;
    let lexical = (0..lexical_samples)
        .map(|_| {
            let start = Instant::now();
            state
                .with_db(|db| {
                    db.prepare_remote_chat(&conversation, &model, LOOPBACK_QUESTION, None)
                        .map_err(|e| format!("{e:?}"))
                })
                .unwrap();
            ms(start.elapsed())
        })
        .collect::<Vec<_>>();
    marker("cold_start");
    let start = Instant::now();
    let cold = state
        .embedding
        .search(
            &state,
            "hino",
            Some(&conversation),
            Some(&model),
            LOOPBACK_QUESTION,
        )
        .await;
    let cold_dense_ms = ms(start.elapsed());
    assert!(cold.source.is_none());
    let cold_context_ms = if context_per_target > 0 {
        state
            .with_db(|db| {
                db.prepare_remote_chat_ranked(&conversation, &model, LOOPBACK_QUESTION, None, &cold)
                    .map_err(|e| format!("{e:?}"))
            })
            .unwrap();
        Some(ms(start.elapsed()))
    } else {
        None
    };
    let worker = tokio::time::timeout(Duration::from_secs(12), state.embedding.slot.lock())
        .await
        .unwrap();
    assert!(worker.worker.is_some(), "cold startup failed");
    drop(worker);
    let worker_ready_ms = ms(start.elapsed());
    encode_sentinels(&state, &sentinels).await;
    let mut samples = Vec::new();
    let mut targets = Vec::new();
    marker("warm_queries");
    for (ordinal, id, query) in &sentinels {
        let mut completed = 0;
        let mut hit = 0;
        for sample in 0..vector_per_target {
            let now = Instant::now();
            let dense = state
                .embedding
                .search(&state, "hino", Some(&conversation), Some(&model), query)
                .await;
            let dense_ms = ms(now.elapsed());
            completed += usize::from(dense.source.is_some());
            let dense_target_hit = dense.memory.iter().any(|(source, _)| source == id);
            hit += usize::from(dense_target_hit);
            let context_ms = if sample < context_per_target {
                let context = prepare(&state, &conversation, &model, query, &dense);
                let context_ms = ms(now.elapsed());
                assert_target(&context, id);
                Some(context_ms)
            } else {
                None
            };
            samples.push(json!({"context_ms": context_ms, "dense_ms": dense_ms,
                "dense_completed": dense.source.is_some(), "dense_target_hit": dense_target_hit,
                "target_ordinal": ordinal}));
            drop(state.embedding.slot.lock().await);
        }
        targets.push(json!({"ordinal": ordinal, "id": id, "question": query,
            "completed": completed, "hits": hit}));
    }
    marker("warm_loopback");
    let hybrid_ttft = first_tokens(&state, &model, ttft_samples).await;
    marker("projection_coverage");
    let coverage = state.with_db(|db| {
        let store = db.memory_store();
        let scope = store.scope("hino").unwrap();
        let now = Instant::now();
        let snap = capture(&store, scope, vec![LOOPBACK_QUESTION.into()], 0).unwrap();
        let capture_ms = ms(now.elapsed());
        let stored: i64 = db.conn.query_row("SELECT count(*) FROM memory_embeddings",
            [], |row| row.get(0)).unwrap();
        assert_eq!(stored, n as i64);
        assert_eq!(snap.indexed.len(), n.min(MAX_DOCUMENTS));
        Ok(json!({"stored": stored, "read": snap.indexed.len(),
            "first": snap.indexed.first().unwrap().0.row, "last": snap.indexed.last().unwrap().0.row,
            "bytes": snap.indexed.iter().map(|(_, blob)| blob.len()).sum::<usize>(),
            "capture_ms": capture_ms}))
    }).unwrap();
    state.embedding = Runtime::default();
    marker("lexical_loopback");
    let lexical_ttft = first_tokens(&state, &model, ttft_samples).await;
    server.abort();
    drop(state);
    output(
        json!({"kind": "application", "scale": n, "fixture_build_ms": fixture_build_ms,
        "lexical_index_build_ms": lexical_build_ms, "lexical_rows": n, "coverage": coverage, "sentinels": targets, "cold_dense_ms": cold_dense_ms,
        "cold_context_ms": cold_context_ms, "worker_ready_ms": worker_ready_ms,
        "warm_samples": samples, "lexical_context_ms": lexical, "lexical_ttft_ms": lexical_ttft,
        "hybrid_ttft_ms": hybrid_ttft, "sqlite_bytes": fs::metadata(path).unwrap().len()}),
    );
}

#[test]
#[ignore = "requires the synthetic SQLite built by phase2_formal_app_scale"]
fn phase2_formal_full_scan() {
    let db = Db::open(&db_path()).unwrap();
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let versions = store.versions(&scope).unwrap();
    let (last, sentinel, vector): (i64, String, Vec<u8>) = db
        .conn
        .query_row(
            "SELECT d.doc_rowid,d.source_id,e.vector FROM memory_embeddings e
         JOIN search_documents d ON d.doc_rowid=e.doc_rowid ORDER BY e.doc_rowid DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let (scale, values) = packed_parts(&vector).unwrap();
    let query = values
        .iter()
        .map(|&value| f32::from(value as i8) * scale)
        .collect::<Vec<_>>();
    marker("baseline");
    std::thread::sleep(Duration::from_millis(600));
    marker("storage_scan");
    let mut samples = Vec::new();
    for _ in 0..21 {
        let now = Instant::now();
        let mut statement = db.conn.prepare(
            "SELECT d.doc_rowid,d.source_id,d.kind,d.source_revision,d.char_offset,d.char_length,e.vector
             FROM memory_embeddings e JOIN search_documents d ON d.doc_rowid=e.doc_rowid
             WHERE e.bot_id='hino' AND d.bot_id='hino' AND e.space=?1 AND d.dirty=0 AND d.kind='memory'
             ORDER BY e.doc_rowid").unwrap();
        let rows = statement
            .query_map([SPACE], |row| Ok((document(row)?, row.get(6)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<(Document, Vec<u8>)>>>()
            .unwrap();
        assert_eq!(rows.len(), last as usize);
        let read_ms = ms(now.elapsed());
        let score_start = Instant::now();
        let hits = rank(rows, vec![query.clone()], scope.id().into(), versions);
        let rank_ms = ms(score_start.elapsed());
        assert_eq!(hits.memory.first().map(|(id, _)| id), Some(&sentinel));
        samples.push(json!({"read_ms":read_ms,"rank_ms":rank_ms,"total_ms":ms(now.elapsed())}));
    }
    output(
        json!({"kind": "uncapped_sqlite_scan", "read": last, "last_sentinel_first": true,
        "replicates": samples}),
    );
}

#[tokio::test]
#[ignore = "requires a pinned model and corpus-free local worker"]
async fn phase2_formal_backfill_sample() {
    let mut state = AppState::new(Db::memory());
    let model = state
        .with_db(|db| {
            let model = fixtures::mock_model(db, "http://127.0.0.1:9/v1");
            authorize(db, &model);
            Ok(model)
        })
        .unwrap();
    marker("model_start");
    let startup_ms = prime_worker(&state).await;
    let mut samples = Vec::new();
    marker("backfill");
    for batch in 0..8 {
        state.with_db(|db| {
            for i in 0..8 {
                add_fact(db, &format!("松影书屋维护第{batch}批第{i}段"),
                    &format!("松影书屋的第{batch}组维护议程，第{i}项需要换掉西侧木柜的旧锁。施工安排在周四，邻近阅览室仍照常开放。"));
            }
            Ok(())
        }).unwrap();
        let (filled, elapsed) = fill_small_projection(&state).await;
        assert_eq!(filled, BATCH);
        samples.push(elapsed);
    }
    state
        .with_db(|db| {
            let indexed: i64 = db
                .conn
                .query_row("SELECT count(*) FROM memory_embeddings", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(indexed, 64);
            Ok(())
        })
        .unwrap();
    marker("concurrent_foreground");
    state
        .with_db(|db| {
            add_fact(
                db,
                "松柳剧团夜班交接",
                "松柳剧团夜班交接约定是在门边放上朱砂纸盒。",
            );
            Ok(())
        })
        .unwrap();
    let mut contention = Vec::new();
    for step in 0..6 {
        state.with_db(|db| {
            for i in 0..BATCH {
                add_fact(db, &format!("北堤阅览舱第{step}批第{i}段"),
                    &format!("北堤阅览舱第{step}次交接清单第{i}项登记了备用电缆、木架和灯座，安排在当天检查窗锁。"));
            }
            Ok(())
        }).unwrap();
        let first = state
            .embedding
            .search(&state, "hino", None, Some(&model), LOOPBACK_QUESTION)
            .await;
        let second_start = Instant::now();
        let second = state
            .embedding
            .search(&state, "hino", None, Some(&model), LOOPBACK_QUESTION)
            .await;
        contention.push(json!({"first_dense": first.source.is_some(),
            "concurrent_dense": second.source.is_some(), "concurrent_ms": ms(second_start.elapsed())}));
        drop(state.embedding.slot.lock().await);
    }
    state.embedding = Runtime::default();
    output(
        json!({"kind": "backfill", "startup_ms":startup_ms,"batch_documents":8,
        "batch_ms":samples,"foreground_while_worker_busy":contention}),
    );
}

#[tokio::test]
#[ignore = "profiles the existing isolated 20k benchmark database with the pinned BGE worker"]
async fn phase2_formal_resource_breakdown() {
    let state = AppState::new(Db::open(&db_path()));
    let (conversation, model) = state
        .with_db(|db| {
            let model = fixtures::mock_model(db, "http://127.0.0.1:9/v1");
            authorize(db, &model);
            Ok((db.new_conversation(Some(&model)).unwrap().id, model))
        })
        .unwrap();
    marker("worker");
    prime_worker(&state).await;
    let mut runs = Vec::new();
    for run in 0..8 {
        let x = state
            .with_db(|db| {
                let store = db.memory_store();
                let scope = store.scope("hino").unwrap();
                let start = Instant::now();
                let plan = QueryPlan::build(&store, &scope, LOOPBACK_QUESTION, &[]).unwrap();
                let plan_ms = ms(start.elapsed());
                let start = Instant::now();
                let snapshot = capture(&store, scope.clone(), plan.semantic_queries(), 0).unwrap();
                let read_ms = ms(start.elapsed());
                let start = Instant::now();
                let mut lexical_ms = None;
                let mut context_ms = None;
                if run < 2 {
                    super::super::MemoryRetriever::search(&store, &scope, LOOPBACK_QUESTION, 6)
                        .unwrap();
                    lexical_ms = Some(ms(start.elapsed()));
                    let start = Instant::now();
                    db.prepare_remote_chat(&conversation, &model, LOOPBACK_QUESTION, None)
                        .unwrap();
                    context_ms = Some(ms(start.elapsed()));
                }
                // Use the real, preassembled local input so the serialization
                // and budget work is measured separately from SQLite recall.
                let input = db
                    .context_input(&conversation, &model, LOOPBACK_QUESTION)
                    .unwrap();
                let start = Instant::now();
                let assembled = crate::context::ContextAssembler::assemble(input, None).unwrap();
                let assembly_ms = ms(start.elapsed());
                assert!(
                    assembled.notice.memory_count > 0,
                    "probe must assemble evidence"
                );
                Ok((
                    snapshot,
                    plan_ms,
                    read_ms,
                    lexical_ms,
                    context_ms,
                    assembly_ms,
                ))
            })
            .unwrap();
        let (snapshot, plan_ms, read_ms, lexical_ms, context_ms, assembly_ms) = x;
        let documents = snapshot.indexed.len();
        let start = Instant::now();
        let vectors = state
            .embedding
            .slot
            .lock()
            .await
            .worker
            .as_mut()
            .unwrap()
            .embed(
                &snapshot.query,
                &Arc::downgrade(&state.db),
                &snapshot.scope,
                snapshot.versions.privacy_epoch,
            )
            .await
            .unwrap();
        let encode_ms = ms(start.elapsed());
        let start = Instant::now();
        rank(
            snapshot.indexed,
            vectors,
            snapshot.scope.id().into(),
            snapshot.versions,
        );
        let rank_ms = ms(start.elapsed());
        runs.push(json!({"documents": documents, "query_plan_ms": plan_ms, "sqlite_capture_ms": read_ms,
            "encode_ms": encode_ms, "rank_ms": rank_ms, "lexical_retrieval_ms": lexical_ms, "context_ms": context_ms, "evidence_assembly_ms": assembly_ms}));
    }
    output(json!({"samples": runs}));
}
