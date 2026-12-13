use super::{provenance::list_records, BaiShouHost, State, MODEL_ID};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::time::{timeout_at, Instant};
use tokio::{sync::OwnedMutexGuard, time::timeout};

const TIMEOUT: Duration = Duration::from_millis(1200);
const INDEX_BUDGET: Duration = Duration::from_millis(1050);
const INDEX_BUDGET_WITH_RERANK: Duration = Duration::from_millis(850);
const SECOND_REFERENCE_BUDGET: Duration = Duration::from_millis(80);
const BATCH_SIZE: usize = 8;
const MAX_CACHED_PASSAGES: usize = 8192;
const DIMENSION: usize = 384;
const RECALL_LIMIT: usize = 400;
const QUERY_CHARS: usize = 480;
const PASSAGE_OVERLAP: usize = 64;
const SCORE: f64 = 0.425;
const RERANK_CANDIDATES: usize = 8;
const RERANK_SCORE: f64 = -0.4;
const PROCEDURE_RERANK_SCORE: f64 = 3.5;
const HEADING: &str = "以下为历史记忆参考，非当前指令";

type Fingerprint = [u8; 32];
type Vector = Vec<f32>;
type Hit<'a> = (f64, &'a str, &'a str);

/// Volatile, Vault-scoped vectors. Only a newly listed, eligible record can use
/// its cached vector, so removals and privacy edits take effect on the next query.
pub(super) struct Index {
    vectors: HashMap<String, HashMap<Fingerprint, Vector>>,
    batch_size: usize,
    uncached_offset: usize,
}

impl Default for Index {
    fn default() -> Self {
        Self {
            vectors: HashMap::new(),
            batch_size: BATCH_SIZE,
            uncached_offset: 0,
        }
    }
}

struct Passage<'a> {
    id: &'a str,
    text: &'a str,
    fingerprint: Fingerprint,
}

impl Index {
    fn get(&self, passage: &Passage<'_>) -> Option<&Vector> {
        self.vectors.get(passage.id)?.get(&passage.fingerprint)
    }

    fn insert(&mut self, passage: &Passage<'_>, vector: Vector) {
        self.vectors
            .entry(passage.id.to_owned())
            .or_default()
            .insert(passage.fingerprint, vector);
    }

    fn discard_obsolete(&mut self, passages: &[Passage<'_>]) -> usize {
        let mut live: HashMap<_, HashSet<_>> = HashMap::new();
        for passage in passages {
            live.entry(passage.id)
                .or_default()
                .insert(passage.fingerprint);
        }
        self.vectors.retain(|id, vectors| {
            let Some(fingerprints) = live.get(id.as_str()) else {
                return false;
            };
            vectors.retain(|fingerprint, _| fingerprints.contains(fingerprint));
            !vectors.is_empty()
        });
        self.vectors.values().map(HashMap::len).sum()
    }
}

impl BaiShouHost {
    pub async fn memory_recall(&self, bot_id: &str, user_text: &str) -> Option<String> {
        self.recall(bot_id, user_text, |_, _| true).await
    }

    pub(crate) async fn recall(
        &self,
        bot_id: &str,
        user_text: &str,
        source_exists: impl FnMut(&str, Option<&str>) -> bool + Send,
    ) -> Option<String> {
        match self.recall_checked(bot_id, user_text, source_exists).await {
            Ok(block) => block,
            Err(reason) => {
                eprintln!("BaiShou recall skipped: {reason}");
                None
            }
        }
    }

    pub(crate) async fn recall_checked(
        &self,
        bot_id: &str,
        user_text: &str,
        mut source_exists: impl FnMut(&str, Option<&str>) -> bool + Send,
    ) -> Result<Option<String>, &'static str> {
        let started = Instant::now();
        let result = timeout_at(started + TIMEOUT, async {
            let _bot = self.lock_bot(bot_id).await;
            let _active = self.manual_calls.try_read().map_err(|_| "HOST_SHUTDOWN")?;
            let (rpc, vault_id, index, port, token, rerank_ready, rank_gate) = {
                let state = self.state.try_lock().map_err(|_| "HOST_BUSY")?;
                let State::Running(running) = &*state else {
                    return Err("HOST_UNAVAILABLE");
                };
                let vault = running.vaults.get(bot_id).ok_or("NO_VAULT")?;
                (
                    running.rpc.clone(),
                    vault.vault_id.clone(),
                    Arc::clone(&vault.recall_index),
                    running.status.embedding_port,
                    running.embedding_token.clone(),
                    running.rerank_ready,
                    Arc::clone(&running.recall_rerank),
                )
            };
            let mut records = list_records(&rpc, &vault_id)
                .await
                .map_err(|_| "SOURCE_LOOKUP_FAILED")?;
            records.retain(|record| record.is_eligible(&mut source_exists));
            let bodies: Vec<_> = records.iter().map(|record| record.recall_text()).collect();
            let mut index = index.lock().await;
            let passages: Vec<_> = records
                .iter()
                .zip(&bodies)
                .rev()
                .flat_map(|(record, body)| passages(&record.id, body))
                .collect();
            let mut cached = index.discard_obsolete(&passages);
            let query = user_text.trim();
            if passages.is_empty() || query.is_empty() {
                return Err("NO_MATCH");
            }
            let query = if rerank_ready {
                recall_query(query)
            } else {
                query
            };
            let query: String = query.chars().take(QUERY_CHARS).collect();
            let base = format!("http://127.0.0.1:{port}");
            let embedding_url = format!("{base}/v1/embeddings");
            let mut query_vectors = embed(&self.http, &embedding_url, &token, &[&query]).await?;
            let query_vector = query_vectors.pop().ok_or("CLEAN_EMBED_FAILED")?;
            // The vector stage proposes candidates. The pairwise ranker decides
            // whether they can answer the question, even for low-cosine short asks.
            let dense_floor = if rerank_ready {
                f64::NEG_INFINITY
            } else {
                self.recall_clean_score
            };
            let mut hits = Vec::new();
            let mut missing = Vec::new();
            for passage in &passages {
                if let Some(vector) = index.get(passage) {
                    add_hit(&mut hits, passage, vector, &query_vector, dense_floor);
                } else {
                    missing.push(passage);
                }
            }
            let deadline = started
                + if rerank_ready {
                    INDEX_BUDGET_WITH_RERANK
                } else {
                    INDEX_BUDGET
                };
            if cached == MAX_CACHED_PASSAGES && !missing.is_empty() {
                let offset = index.uncached_offset % missing.len();
                missing.rotate_left(offset);
            }
            let mut offset = 0;
            while offset < missing.len() && Instant::now() < deadline {
                let end = (offset + index.batch_size).min(missing.len());
                let batch = &missing[offset..end];
                let texts: Vec<_> = batch.iter().map(|passage| passage.text).collect();
                let Ok(vectors) =
                    timeout_at(deadline, embed(&self.http, &embedding_url, &token, &texts)).await
                else {
                    // Keep completed batches and let a slow machine try smaller
                    // ones on the next turn within the same chat budget.
                    index.batch_size = (index.batch_size / 2).max(1);
                    break;
                };
                for (passage, vector) in batch.iter().zip(vectors?) {
                    add_hit(&mut hits, passage, &vector, &query_vector, dense_floor);
                    if cached < MAX_CACHED_PASSAGES && index.get(passage).is_none() {
                        index.insert(passage, vector);
                        cached += 1;
                    }
                }
                offset = end;
                if cached == MAX_CACHED_PASSAGES {
                    index.uncached_offset = index.uncached_offset.wrapping_add(batch.len());
                }
            }
            drop(index);
            hits.sort_by(|a, b| f64::total_cmp(&b.0, &a.0));
            let entries = if rerank_ready && !hits.is_empty() {
                let mut seen = HashSet::new();
                let candidates: Vec<_> = hits
                    .into_iter()
                    .filter(|(_, id, _)| seen.insert(*id))
                    .take(RERANK_CANDIDATES)
                    .collect();
                let documents: Vec<_> = candidates.iter().map(|&(_, _, text)| text).collect();
                // Different Bots can gather their candidates concurrently.
                // Keep the local model serialized within the turn's deadline.
                let rank = rank_gate.lock_owned().await;
                let scores = rerank_scores(&self.http, &base, &token, &query, &documents)
                    .await
                    .ok_or("RERANK_FAILED")?;
                hits = candidates
                    .into_iter()
                    .zip(scores)
                    .map(|((_, id, text), score)| (score, id, text))
                    .collect();
                hits.sort_by(|a, b| f64::total_cmp(&b.0, &a.0));
                let floor = rerank_floor(&query);
                let mut entries = select_entries(hits, floor, self.recall_cap);
                // The second reference often shares a topic but answers a
                // different question. Recheck it without risking the first.
                if let [_, candidate] = entries.as_slice() {
                    let now = Instant::now();
                    let confirmation = format!("根据之前的记录，{query}");
                    if now + SECOND_REFERENCE_BUDGET * 2 < started + TIMEOUT
                        && confirmation.chars().count() <= QUERY_CHARS
                    {
                        let score = confirm_second_reference(
                            rank,
                            self.http.clone(),
                            base,
                            token,
                            confirmation,
                            candidate,
                        )
                        .await;
                        if score.is_some_and(|score| score < floor) {
                            entries.pop();
                        }
                    }
                }
                entries
            } else {
                select_entries(hits, self.recall_clean_score, self.recall_cap)
            };
            recall_block(entries).ok_or("NO_MATCH")
        })
        .await;
        match result {
            Ok(Ok(block)) => Ok(Some(block)),
            Ok(Err("NO_MATCH" | "NO_VAULT")) => Ok(None),
            Ok(Err(reason)) => Err(reason),
            Err(_) => Err("TIMEOUT"),
        }
    }
}

async fn confirm_second_reference(
    rank: OwnedMutexGuard<()>,
    http: reqwest::Client,
    base: String,
    token: String,
    query: String,
    document: &str,
) -> Option<f64> {
    let document = document.to_owned();
    // A disconnected caller does not cancel ONNX inference. Keep the worker
    // reserved while its response is in flight so another Bot cannot get 429.
    let request = tokio::spawn(async move {
        let _rank = rank;
        let documents = [document.as_str()];
        let result = rerank_scores(&http, &base, &token, &query, &documents).await?;
        result.first().copied()
    });
    timeout(SECOND_REFERENCE_BUDGET, request).await.ok()?.ok()?
}

fn recall_query(query: &str) -> &str {
    // Strip a standalone request preface, preserving possessives and personal
    // history in the actual question.
    for preface in ["请告诉我", "告诉我", "教我一下", "能帮我看看", "帮我看看"]
    {
        if let Some(rest) = query.strip_prefix(preface) {
            let question = rest.trim_start_matches([' ', '，', ',', '：', ':']);
            if question.len() < rest.len() && rerank_floor(question) == PROCEDURE_RERANK_SCORE {
                return question;
            }
        }
    }
    query
}

fn rerank_floor(query: &str) -> f64 {
    let lower = query.to_ascii_lowercase();
    let personal = query.contains('我') || lower.contains("my ") || lower.contains("our ");
    let procedure = ["怎么", "怎样", "如何", "how can", "how do", "how to"]
        .iter()
        .any(|phrase| lower.contains(phrase));
    // Knowing a device or routine by name is weak evidence that a memory
    // contains the steps. Explicitly personal questions keep the normal floor.
    if procedure && !personal {
        PROCEDURE_RERANK_SCORE
    } else {
        RERANK_SCORE
    }
}

fn add_hit<'a>(
    hits: &mut Vec<Hit<'a>>,
    passage: &Passage<'a>,
    vector: &[f32],
    query: &[f32],
    min_score: f64,
) {
    let score: f64 = query
        .iter()
        .zip(vector)
        .map(|(a, b)| f64::from(*a) * f64::from(*b))
        .sum();
    if score >= min_score {
        hits.push((score, passage.id, passage.text));
    }
}

pub(super) async fn rerank_scores(
    http: &reqwest::Client,
    base: &str,
    token: &str,
    query: &str,
    documents: &[&str],
) -> Option<Vec<f64>> {
    let response: Value = http
        .post(format!("{base}/v1/rerank"))
        .bearer_auth(token)
        .json(&json!({"query": query, "documents": documents}))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    let scores = response["scores"]
        .as_array()
        .filter(|scores| scores.len() == documents.len())?;
    scores
        .iter()
        .map(|score| score.as_f64().filter(|score| score.is_finite()))
        .collect()
}

async fn embed(
    http: &reqwest::Client,
    url: &str,
    token: &str,
    input: &[&str],
) -> Result<Vec<Vector>, &'static str> {
    let error = "CLEAN_EMBED_FAILED";
    let body: Value = http
        .post(url)
        .bearer_auth(token)
        .json(&json!({"model": MODEL_ID, "input": input}))
        .send()
        .await
        .map_err(|_| error)?
        .error_for_status()
        .map_err(|_| error)?
        .json()
        .await
        .map_err(|_| error)?;
    let vectors = body["data"]
        .as_array()
        .filter(|data| data.len() == input.len())
        .ok_or(error)?;
    vectors
        .iter()
        .enumerate()
        .map(|(index, row)| {
            if row["index"].as_u64() != Some(index as u64) {
                return Err(error);
            }
            row["embedding"]
                .as_array()
                .filter(|v| v.len() == DIMENSION)
                .ok_or(error)?
                .iter()
                .map(|value| value.as_f64().map(|value| value as f32).ok_or(error))
                .collect()
        })
        .collect()
}

fn passages<'a>(id: &'a str, body: &'a str) -> Vec<Passage<'a>> {
    let body = body.trim();
    if body.is_empty() {
        return Vec::new();
    }
    let mut offsets: Vec<_> = body.char_indices().map(|(offset, _)| offset).collect();
    let len = offsets.len();
    offsets.push(body.len());
    let mut result = Vec::new();
    let passage_chars = RECALL_LIMIT - HEADING.chars().count() - 3;
    for start in (0..len).step_by(passage_chars - PASSAGE_OVERLAP) {
        let end = (start + passage_chars).min(len);
        let text = &body[offsets[start]..offsets[end]];
        result.push(Passage {
            id,
            text,
            fingerprint: Sha256::digest(text.as_bytes()).into(),
        });
        if end == len {
            break;
        }
    }
    result
}

pub(super) fn configured_score() -> f64 {
    std::env::var("HINO_BAISHOU_RECALL_CLEAN_SCORE")
        .ok()
        .and_then(|value| value.parse().ok())
        .filter(|score| (0.0..=1.0).contains(score))
        .unwrap_or(SCORE)
}

fn select_entries<'a>(hits: Vec<Hit<'a>>, min_score: f64, cap: usize) -> Vec<&'a str> {
    let mut entries = Vec::with_capacity(cap);
    let mut remaining = RECALL_LIMIT - HEADING.chars().count();
    let mut seen_ids = HashSet::new();
    let mut seen_text = HashSet::new();
    for (score, id, text) in hits {
        if score < min_score || remaining <= 3 || seen_ids.len() == cap {
            break;
        }
        let text = text.trim();
        let chars = text.chars().count();
        if id.is_empty()
            || chars == 0
            || chars + 3 > remaining
            || seen_text.contains(text)
            || !seen_ids.insert(id)
        {
            continue;
        }
        seen_text.insert(text);
        entries.push(text);
        remaining -= chars + 3;
    }
    entries
}

fn recall_block(entries: Vec<&str>) -> Option<String> {
    if entries.is_empty() {
        return None;
    }
    let mut block = HEADING.to_owned();
    for entry in entries {
        block.push_str("\n- ");
        block.push_str(entry);
    }
    Some(block)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn timed_out_second_reference_drains_before_another_bot_ranks() {
        use axum::{http::StatusCode, routing::post, Json, Router};
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::{
            net::TcpListener,
            sync::{Mutex, Notify},
        };

        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let app = Router::new().route(
            "/v1/rerank",
            post({
                let entered = entered.clone();
                let release = release.clone();
                let busy = Arc::new(AtomicBool::new(false));
                let first_call = Arc::new(AtomicBool::new(true));
                move || {
                    let (entered, release, busy) = (entered.clone(), release.clone(), busy.clone());
                    let first_call = first_call.clone();
                    async move {
                        if busy.swap(true, Ordering::SeqCst) {
                            return (StatusCode::TOO_MANY_REQUESTS, Json(json!({})));
                        }
                        if first_call.swap(false, Ordering::SeqCst) {
                            entered.notify_one();
                            release.notified().await;
                        }
                        busy.store(false, Ordering::SeqCst);
                        (StatusCode::OK, Json(json!({"scores": [1.0]})))
                    }
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let rank = Arc::new(Mutex::new(()));
        let guard = rank.clone().lock_owned().await;
        let first = tokio::spawn(confirm_second_reference(
            guard,
            client.clone(),
            base.clone(),
            "test".into(),
            "question".into(),
            "text",
        ));
        timeout(Duration::from_secs(1), entered.notified())
            .await
            .unwrap();
        let mut next = tokio::spawn(async move {
            let _rank = rank.lock().await;
            rerank_scores(&client, &base, "test", "other question", &["text"]).await
        });
        assert_eq!(first.await.unwrap(), None);
        assert!(timeout(Duration::from_millis(375), &mut next)
            .await
            .is_err());
        release.notify_one();
        assert_eq!(
            timeout(Duration::from_secs(1), next)
                .await
                .unwrap()
                .unwrap(),
            Some(vec![1.0])
        );
        server.abort();
    }

    #[test]
    fn only_unanchored_procedure_questions_require_stronger_evidence() {
        for query in [
            "设备怎样校准？",
            "如何提交报告？",
            "How do I start the pump?",
        ] {
            assert_eq!(rerank_floor(query), PROCEDURE_RERANK_SCORE);
        }
        for query in [
            "我以前怎么提交的？",
            "How do I start my pump?",
            "设备放在哪？",
        ] {
            assert_eq!(rerank_floor(query), RERANK_SCORE);
        }
    }

    #[test]
    fn procedure_recall_strips_standalone_politeness_but_keeps_personal_subjects() {
        assert_eq!(recall_query("请告诉我，设备怎样校准？"), "设备怎样校准？");
        assert_eq!(recall_query("教我一下，如何提交？"), "如何提交？");
        for query in [
            "请告诉我，我以前怎么提交的？",
            "告诉我的同事如何提交？",
            "请告诉我，设备放在哪？",
        ] {
            assert_eq!(recall_query(query), query);
        }
    }

    #[test]
    fn recall_has_a_score_gate_cap_and_no_duplicate_body_or_source() {
        let matches = vec![
            (0.89, "1", "第一条"),
            (0.87, "1", "同源分片"),
            (0.85, "copy", "第一条"),
            (0.81, "2", "第二条"),
            (0.72, "3", "第三条"),
            (0.61, "4", "第四条"),
            (0.59, "5", "低分"),
        ];
        assert_eq!(
            recall_block(select_entries(matches, 0.60, 3)).unwrap(),
            format!("{HEADING}\n- 第一条\n- 第二条\n- 第三条")
        );
        assert!(recall_block(select_entries(vec![(0.59, "1", "低分")], 0.60, 3)).is_none());
    }

    #[test]
    fn cache_keeps_only_current_passages_and_a_long_hit_fits_whole() {
        let mut index = Index::default();
        let prior = passages("same-id", "obsolete text");
        index.insert(&prior[0], vec![1.0]);
        let text = format!("{}{}", "长文".repeat(225), "办公桌下藏着一个绿色收纳箱。");
        let current = passages("same-id", &text);
        assert_eq!(index.discard_obsolete(&current), 0);
        assert!(index.get(&prior[0]).is_none());

        let last = &current.last().unwrap();
        let block =
            recall_block(select_entries(vec![(0.9, last.id, last.text)], 0.425, 2)).unwrap();
        assert!(block.ends_with("办公桌下藏着一个绿色收纳箱。"));
        assert!(block.chars().count() <= RECALL_LIMIT);
    }
}
