//! Optional local BGE projection. Capture under the DB mutex, embed and score
//! outside it, then accept only still-current and requalified rows.
use super::{query::QueryPlan, *};
use crate::{chat::AppState, db::Db};
use rusqlite::params;
use std::{
    collections::HashMap,
    future::poll_fn,
    io,
    path::PathBuf,
    pin::Pin,
    process::Stdio,
    sync::{Arc, Mutex as DbMutex, Weak},
    task::Poll,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWrite, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{oneshot, Mutex},
};

pub(crate) const SPACE: &str = "bge-m3-int8-469da05-cls-512-q8-v2";
const DIMENSION: usize = 1024;
const PACKED_BYTES: usize = DIMENSION + size_of::<f32>();
const MAX_DOCUMENTS: usize = 100_000;
const BATCH: usize = 8;
const QUERY_WAIT: Duration = Duration::from_millis(115);
const WORKER_WAIT: Duration = Duration::from_secs(8);
const RETRY_DELAY: Duration = Duration::from_secs(30);

pub(super) struct HistoryHit {
    pub(super) id: String,
    pub(super) revision: i64,
    pub(super) offset: i64,
    pub(super) length: i64,
}
#[derive(Default)]
pub(crate) struct DenseHits {
    pub(super) memory: Vec<(String, f32)>,
    pub(super) history: Vec<HistoryHit>,
    source: Option<(String, ExpectedVersions)>,
}
impl DenseHits {
    #[cfg(test)]
    pub(super) fn for_test(memory_id: String) -> Self {
        Self {
            memory: vec![(memory_id, 0.95)],
            ..Self::default()
        }
    }

    pub(super) fn has_history(&self) -> bool {
        !self.history.is_empty()
    }
    pub(crate) fn checked<'a>(
        &'a self,
        scope: &BotScope,
        versions: ExpectedVersions,
        empty: &'a Self,
    ) -> &'a Self {
        if self
            .source
            .as_ref()
            .is_some_and(|(bot, stamp)| bot == scope.id() && *stamp == versions)
        {
            self
        } else {
            empty
        }
    }
}

#[derive(Clone)]
struct Document {
    row: i64,
    source: String,
    memory: bool,
    revision: i64,
    offset: i64,
    length: i64,
}
struct Snapshot {
    scope: BotScope,
    versions: ExpectedVersions,
    query: Vec<String>,
    indexed: Vec<(Document, Vec<u8>)>,
    pending: Vec<(Document, String)>,
    scan_next: i64,
}
fn document(row: &rusqlite::Row<'_>) -> rusqlite::Result<Document> {
    Ok(Document {
        row: row.get(0)?,
        source: row.get(1)?,
        memory: row.get::<_, String>(2)? == "memory",
        revision: row.get(3)?,
        offset: row.get(4)?,
        length: row.get(5)?,
    })
}

fn text(
    store: &MemoryStore<'_>,
    scope: &BotScope,
    d: &Document,
    rules: &privacy::Restrictions,
) -> Option<String> {
    let body = if d.memory {
        let m = store.inspect(scope, &d.source).ok()?;
        if m.revision != d.revision
            || !matches!(m.status, MemoryStatus::Active | MemoryStatus::Superseded)
            || !matches!(m.epistemic, Epistemic::Asserted | Epistemic::Plan)
            || !store.memory_allowed(scope, &m, rules).ok()?
        {
            return None;
        }
        format!("{} {}", m.topic_key.unwrap_or_default(), m.content)
    } else {
        let h = store
            .history_excerpt(scope, &d.source, d.offset, d.length)
            .ok()?;
        if h.revision != d.revision || h.role != "user" {
            return None;
        }
        h.text
    };
    (!body.trim().is_empty() && !remote::contains_credential(&body))
        .then(|| body.chars().take(512).collect())
}

fn capture(
    store: &MemoryStore<'_>,
    scope: BotScope,
    query: Vec<String>,
    scan_after: i64,
) -> Result<Snapshot> {
    let versions = store.versions(&scope)?;
    let rules = store.restrictions(&scope)?;
    if !rules.holds.is_empty() {
        return Err(MemoryError::RequestBlocked(rules.holds));
    }
    let generation = store.history_index_status(&scope)?;
    let generation = generation
        .active_generation
        .or(generation.building_generation);
    let indexed = if query.is_empty() {
        vec![]
    } else {
        store.conn.prepare(
            "SELECT d.doc_rowid,d.source_id,d.kind,d.source_revision,d.char_offset,d.char_length,e.vector
             FROM memory_embeddings e INDEXED BY memory_embeddings_bot CROSS JOIN search_documents d ON d.doc_rowid=e.doc_rowid
             WHERE e.bot_id=?1 AND d.bot_id=?1 AND e.space=?2 AND d.dirty=0
             AND (d.kind='memory' OR d.generation=?3) ORDER BY e.doc_rowid LIMIT ?4"
        )?.query_map(params![scope.id(), SPACE, generation, MAX_DOCUMENTS as i64], |r| Ok((document(r)?,r.get(6)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let candidates = store.conn.prepare(
        "SELECT d.doc_rowid,d.source_id,d.kind,d.source_revision,d.char_offset,d.char_length
         FROM search_documents d
         LEFT JOIN memory_embeddings e ON e.doc_rowid=d.doc_rowid
         LEFT JOIN history_eligible h ON d.kind='message' AND h.id=d.source_id AND h.bot_id=d.bot_id
         LEFT JOIN memory_items m ON d.kind='memory' AND m.id=d.source_id AND m.bot_id=d.bot_id
         WHERE d.bot_id=?1 AND d.dirty=0 AND e.doc_rowid IS NULL AND d.doc_rowid>?4
         AND ((d.kind='message' AND d.generation=?2 AND h.role='user' AND h.revision=d.source_revision)
          OR (d.kind='memory' AND m.status IN ('active','superseded') AND m.epistemic IN ('asserted','plan') AND m.revision=d.source_revision))
         AND (SELECT count(*) FROM memory_embeddings WHERE bot_id=?1)<?3
         ORDER BY d.doc_rowid LIMIT 40"
    )?.query_map(params![scope.id(),generation, MAX_DOCUMENTS as i64, scan_after],document)?
    .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut pending = Vec::new();
    let mut scan_next = 0;
    for d in candidates {
        scan_next = d.row;
        if let Some(body) = text(store, &scope, &d, &rules) {
            pending.push((d, body));
            if pending.len() == BATCH {
                break;
            }
        }
    }
    Ok(Snapshot {
        scope,
        versions,
        query,
        indexed,
        pending,
        scan_next,
    })
}

fn persist(
    db: &Db,
    scope: &BotScope,
    versions: ExpectedVersions,
    docs: &[(Document, String)],
    vectors: Vec<Vec<f32>>,
) -> Result<()> {
    let store = db.memory_store();
    if store.versions(scope)?.privacy_epoch != versions.privacy_epoch {
        return Ok(());
    }
    let rules = store.restrictions(scope)?;
    if !rules.holds.is_empty() {
        return Ok(());
    }
    let tx = store.conn.unchecked_transaction()?;
    for ((d, body), vector) in docs.iter().zip(vectors) {
        if text(&store, scope, d, &rules).as_ref() != Some(body) {
            continue;
        }
        let Some(bytes) = pack_vector(&vector) else {
            continue;
        };
        tx.execute(
            "INSERT OR IGNORE INTO memory_embeddings(doc_rowid,bot_id,space,vector)
             SELECT doc_rowid,bot_id,?1,?2 FROM search_documents WHERE doc_rowid=?3
             AND bot_id=?4 AND source_id=?5 AND source_revision=?6 AND char_offset=?7 AND char_length=?8 AND dirty=0",
            params![SPACE,bytes,d.row,scope.id(),d.source,d.revision,d.offset,d.length]
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Per-vector scale keeps the encoding independent of the corpus and the row
/// version. Invalid derived rows can be rebuilt from the authoritative source.
fn pack_vector(values: &[f32]) -> Option<Vec<u8>> {
    if values.len() != DIMENSION || values.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let maximum = values.iter().map(|value| value.abs()).fold(0.0, f32::max);
    let scale = maximum / 127.0;
    if scale < f32::MIN_POSITIVE {
        return None;
    }
    let mut packed = Vec::with_capacity(PACKED_BYTES);
    packed.extend_from_slice(&scale.to_le_bytes());
    packed.extend(
        values
            .iter()
            .map(|value| (value / scale).round() as i8 as u8),
    );
    Some(packed)
}

fn packed_parts(bytes: &[u8]) -> Option<(f32, &[u8])> {
    if bytes.len() != PACKED_BYTES {
        return None;
    }
    let (header, values) = bytes.split_at(size_of::<f32>());
    let scale = f32::from_le_bytes(header.try_into().ok()?);
    (scale.is_finite() && scale >= f32::MIN_POSITIVE).then_some((scale, values))
}

pub(crate) fn compact_v20_vectors(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let mut select = conn.prepare("SELECT doc_rowid,bot_id,vector FROM memory_embeddings_v20")?;
    let mut rows = select.query([])?;
    let mut insert = conn.prepare(
        "INSERT INTO memory_embeddings(doc_rowid,bot_id,space,vector) VALUES(?1,?2,?3,?4)",
    )?;
    while let Some(row) = rows.next()? {
        let blob = row
            .get_ref(2)?
            .as_blob()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        if blob.len() != DIMENSION * size_of::<f32>() {
            continue;
        }
        let value = blob
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().expect("four bytes")))
            .collect::<Vec<_>>();
        if let Some(packed) = pack_vector(&value) {
            insert.execute(params![
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                SPACE,
                packed
            ])?;
        }
    }
    drop(rows);
    drop(select);
    drop(insert);
    conn.execute_batch("DROP TABLE memory_embeddings_v20")
}

fn rank(
    corpus: Vec<(Document, Vec<u8>)>,
    queries: Vec<Vec<f32>>,
    bot: String,
    versions: ExpectedVersions,
) -> DenseHits {
    let encoded = queries
        .iter()
        .filter_map(|q| pack_vector(q))
        .collect::<Vec<_>>();
    let queries = encoded
        .iter()
        .filter_map(|q| packed_parts(q))
        .collect::<Vec<_>>();
    let mut scored = Vec::new();
    for (doc, blob) in corpus {
        let Some((scale, values)) = packed_parts(&blob) else {
            continue;
        };
        let score = queries
            .iter()
            .map(|(query_scale, query)| {
                // 127² × 1024 fits i32. Saturation is applied only at serialization.
                let dot: i32 = values
                    .iter()
                    .zip(*query)
                    .map(|(&a, &b)| i32::from(a as i8) * i32::from(b as i8))
                    .sum();
                dot as f32 * scale * query_scale
            })
            .max_by(f32::total_cmp)
            .unwrap_or(0.0);
        if score.is_finite() && score >= 0.55 {
            scored.push((doc, score));
        }
    }
    scored.sort_by(|(a, score), (b, other)| other.total_cmp(score).then(a.row.cmp(&b.row)));
    let best = scored.first().map_or(0.0, |(_, s)| *s);
    let mut out = DenseHits {
        source: Some((bot, versions)),
        ..DenseHits::default()
    };
    for (doc, score) in scored
        .into_iter()
        .take_while(|(_, score)| *score >= best - 0.09)
        .take(40)
    {
        if doc.memory {
            out.memory.push((doc.source, score));
        } else if !out.history.iter().any(|prior| prior.id == doc.source) {
            out.history.push(HistoryHit {
                id: doc.source,
                revision: doc.revision,
                offset: doc.offset,
                length: doc.length,
            });
        }
    }
    out
}

struct Worker {
    _child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
impl Worker {
    async fn start(python: PathBuf, root: PathBuf) -> io::Result<Self> {
        let mut child = Command::new(python);
        child
            .args(["-I", "-B", "-u", "-c", include_str!("embed_worker.py")])
            .arg(&root)
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .env_clear();
        for name in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
            if let Some(value) = std::env::var_os(name) {
                child.env(name, value);
            }
        }
        #[cfg(windows)]
        child.creation_flags(0x08000000); // CREATE_NO_WINDOW
        let mut child = child.spawn()?;
        let input = child.stdin.take().ok_or_else(invalid_response)?;
        let output = BufReader::new(child.stdout.take().ok_or_else(invalid_response)?);
        let mut worker = Self {
            _child: child,
            input,
            output,
        };
        if worker.line(16).await? != b"ready" {
            return Err(invalid_response());
        }
        Ok(worker)
    }

    async fn line(&mut self, max: usize) -> io::Result<Vec<u8>> {
        let mut line = Vec::new();
        loop {
            let current = self.output.fill_buf().await?;
            if current.is_empty() {
                return Err(invalid_response());
            }
            let end = current.iter().position(|b| *b == b'\n');
            let take = end.unwrap_or(current.len());
            if line.len() + take > max {
                return Err(invalid_response());
            }
            line.extend_from_slice(&current[..take]);
            self.output.consume(take + usize::from(end.is_some()));
            if end.is_some() {
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(line);
            }
        }
    }

    async fn embed(
        &mut self,
        texts: &[String],
        db: &Weak<DbMutex<std::result::Result<Db, String>>>,
        scope: &BotScope,
        epoch: i64,
    ) -> io::Result<Vec<Vec<f32>>> {
        let mut bytes = serde_json::to_vec(texts).map_err(io::Error::other)?;
        bytes.push(b'\n');
        let mut sent = 0;
        while sent < bytes.len() {
            let n = poll_fn(|cx| {
                let Some(db) = db.upgrade() else {
                    return Poll::Ready(Err(invalid_response()));
                };
                let Ok(locked) = db.lock() else {
                    return Poll::Ready(Err(invalid_response()));
                };
                let valid = locked.as_ref().is_ok_and(|db| {
                    db.memory_store()
                        .versions(scope)
                        .is_ok_and(|versions| versions.privacy_epoch == epoch)
                });
                if !valid {
                    return Poll::Ready(Err(invalid_response()));
                }
                Pin::new(&mut self.input).poll_write(cx, &bytes[sent..])
            })
            .await?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            sent += n;
        }
        let values: Vec<Vec<f32>> =
            serde_json::from_slice(&self.line(300_000).await?).map_err(io::Error::other)?;
        if values.len() != texts.len()
            || values.iter().any(|row| {
                row.len() != DIMENSION
                    || row.iter().any(|x| !x.is_finite())
                    || !(0.98..=1.02).contains(&row.iter().map(|x| x * x).sum::<f32>())
            })
        {
            return Err(invalid_response());
        }
        Ok(values)
    }
}
fn invalid_response() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "local embedding protocol")
}

#[derive(Default)]
struct WorkerSlot {
    worker: Option<Worker>,
    retry: Option<Instant>,
    cursors: HashMap<String, i64>,
}
#[derive(Default)]
pub(crate) struct Runtime {
    bundle: Option<(PathBuf, PathBuf)>,
    slot: Arc<Mutex<WorkerSlot>>,
}
impl Runtime {
    pub(crate) fn configured() -> Self {
        let bundle = std::env::var_os("HINO_MEMORY_EMBEDDING_DIR")
            .map(PathBuf::from)
            .zip(std::env::var_os("HINO_MEMORY_EMBEDDING_PYTHON").map(PathBuf::from))
            .filter(|(root, python)| {
                root.is_absolute() && root.is_dir() && python.is_absolute() && python.is_file()
            });
        Self {
            bundle,
            ..Self::default()
        }
    }

    pub(crate) async fn search(
        &self,
        state: &AppState,
        bot: &str,
        conversation: Option<&str>,
        model: Option<&str>,
        query: &str,
    ) -> DenseHits {
        let Some((root, python)) = self.bundle.clone() else {
            return DenseHits::default();
        };
        if query.trim().is_empty() || query.len() > 4096 {
            return DenseHits::default();
        }
        let Ok(mut slot) = self.slot.clone().try_lock_owned() else {
            return DenseHits::default();
        };
        if slot.retry.is_some_and(|retry| Instant::now() < retry) {
            return DenseHits::default();
        }
        let ready = slot.worker.is_some();
        let scan_after = slot.cursors.get(bot).copied().unwrap_or_default();
        let snap = state.with_db(|db| {
            let store = db.memory_store();
            let scope = store.scope(bot).map_err(|e| e.to_string())?;
            if let Some(model) = model {
                if db
                    .remote_chat_policy(bot, model)
                    .map_err(|e| e.to_string())?
                    .grant
                    .is_none()
                {
                    return Ok(None);
                }
            }
            let focus = conversation
                .filter(|_| super::query::missing_subject(query))
                .map(|c| super::query::recent_user_focus(&store, &scope, c))
                .transpose()
                .map_err(|e| e.to_string())?
                .unwrap_or_default();
            let plan =
                QueryPlan::build(&store, &scope, query, &focus).map_err(|e| e.to_string())?;
            let variants = plan.semantic_queries();
            if variants.is_empty() {
                return Ok(None);
            }
            store.sync_memory_index(&scope).map_err(|e| e.to_string())?;
            let snap = capture(
                &store,
                scope,
                if ready { variants } else { vec![] },
                scan_after,
            )
            .map_err(|e| e.to_string())?;
            Ok(Some(snap))
        });
        let Ok(Some(snap)) = snap else {
            return DenseHits::default();
        };
        slot.cursors.insert(bot.to_owned(), snap.scan_next);
        let weak = Arc::downgrade(&state.db);
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            if slot.worker.is_none() {
                match tokio::time::timeout(WORKER_WAIT, Worker::start(python, root)).await {
                    Ok(Ok(worker)) => slot.worker = Some(worker),
                    _ => {
                        slot.retry = Some(Instant::now() + RETRY_DELAY);
                        return;
                    }
                }
            }
            let worker = slot.worker.as_mut().expect("worker started");
            if snap.query.is_empty() || snap.indexed.is_empty() {
                let _ = tx.send(DenseHits::default());
            } else {
                let result = tokio::time::timeout(
                    WORKER_WAIT,
                    worker.embed(&snap.query, &weak, &snap.scope, snap.versions.privacy_epoch),
                )
                .await;
                let Ok(Ok(vectors)) = result else {
                    slot.worker = None;
                    slot.retry = Some(Instant::now() + RETRY_DELAY);
                    return;
                };
                let bot = snap.scope.id().to_owned();
                let versions = snap.versions;
                let corpus = snap.indexed;
                let _ = tokio::task::spawn_blocking(move || {
                    tx.send(rank(corpus, vectors, bot, versions))
                })
                .await;
            }
            if !snap.pending.is_empty() {
                let eligible = weak.upgrade().is_some_and(|db| {
                    db.lock()
                        .ok()
                        .and_then(|locked| {
                            locked.as_ref().ok().map(|db| {
                                db.memory_store()
                                    .versions(&snap.scope)
                                    .is_ok_and(|v| v.privacy_epoch == snap.versions.privacy_epoch)
                            })
                        })
                        .unwrap_or(false)
                });
                if !eligible {
                    return;
                }
                let batch = snap
                    .pending
                    .iter()
                    .map(|(_, txt)| txt.clone())
                    .collect::<Vec<_>>();
                match tokio::time::timeout(
                    WORKER_WAIT,
                    worker.embed(&batch, &weak, &snap.scope, snap.versions.privacy_epoch),
                )
                .await
                {
                    Ok(Ok(vectors)) => {
                        if let Some(db) = weak.upgrade() {
                            if let Ok(locked) = db.lock() {
                                if let Ok(db) = locked.as_ref() {
                                    let _ = persist(
                                        db,
                                        &snap.scope,
                                        snap.versions,
                                        &snap.pending,
                                        vectors,
                                    );
                                }
                            }
                        }
                    }
                    _ => {
                        slot.worker = None;
                        slot.retry = Some(Instant::now() + RETRY_DELAY);
                    }
                }
            }
        });
        if !ready {
            return DenseHits::default();
        }
        tokio::time::timeout(QUERY_WAIT, rx)
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::id;

    fn add(db: &Db, topic: &str, body: &str) -> String {
        let store = db.memory_store();
        let scope = store.scope("hino").unwrap();
        let mut draft = MemoryDraft::fact(body, vec![]);
        draft.topic_key = Some(topic.into());
        store
            .apply_user_mutation(
                &scope,
                UserMutation::Add {
                    operation_id: id(),
                    draft,
                },
            )
            .unwrap()
            .affected_ids
            .remove(0)
    }

    #[test]
    fn vector_projection_rejects_inflight_revisions_and_cleans_revoked_vectors() {
        let db = Db::memory().unwrap();
        let item = add(&db, "Hino", "Hino 因为时间不足而搁置。");
        let store = db.memory_store();
        let scope = store.scope("hino").unwrap();
        store.sync_memory_index(&scope).unwrap();
        let snap = capture(&store, scope.clone(), vec![], 0).unwrap();
        assert_eq!(snap.pending.len(), 1);
        let vector = || {
            let mut v = vec![0.0; DIMENSION];
            v[0] = 1.0;
            v
        };
        persist(&db, &scope, snap.versions, &snap.pending, vec![vector()]).unwrap();
        let count = || {
            store
                .conn
                .query_row("SELECT count(*) FROM memory_embeddings", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap()
        };
        assert_eq!(count(), 1);
        let stored_bytes: i64 = store
            .conn
            .query_row("SELECT length(vector) FROM memory_embeddings", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored_bytes as usize, DIMENSION + size_of::<f32>());
        let m = store.inspect(&scope, &item).unwrap();
        store
            .apply_user_mutation(
                &scope,
                UserMutation::Delete {
                    operation_id: id(),
                    target: m.reference(),
                },
            )
            .unwrap();
        assert_eq!(count(), 0);
        persist(&db, &scope, snap.versions, &snap.pending, vec![vector()]).unwrap();
        assert_eq!(count(), 0);
    }

    #[tokio::test]
    #[ignore = "requires a configured local Python interpreter"]
    async fn warm_worker_timeout_preserves_dated_lexical_evidence() {
        let python = PathBuf::from(std::env::var_os("HINO_MEMORY_EMBEDDING_PYTHON").unwrap());
        let mut command = Command::new(&python);
        command
            .args([
                "-I",
                "-B",
                "-u",
                "-c",
                "import sys, time; print('ready'); sys.stdin.buffer.readline(); time.sleep(5)",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        let mut child = command.spawn().unwrap();
        let mut worker = Worker {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            _child: child,
        };
        assert_eq!(worker.line(16).await.unwrap(), b"ready");

        let db = Db::memory().unwrap();
        let store = db.memory_store();
        let scope = store.scope("hino").unwrap();
        let mut expected = None;
        for (day, body) in [(18, "云桥展览从铜门入场。"), (19, "云桥展览从银门入场。")]
        {
            let mut draft = MemoryDraft::fact(body, vec![]);
            draft.topic_key = Some("云桥展览".into());
            draft.occurred_start = Some(format!("2030-07-{day}T08:00:00+08:00"));
            let receipt = store
                .apply_user_mutation(
                    &scope,
                    UserMutation::Add {
                        operation_id: id(),
                        draft,
                    },
                )
                .unwrap();
            if day == 19 {
                expected = receipt.affected_ids.into_iter().next();
            }
        }
        store.sync_memory_index(&scope).unwrap();
        let indexed = capture(&store, scope, vec![], 0).unwrap();
        assert_eq!(indexed.pending.len(), 2);
        let mut vector = vec![0.0; DIMENSION];
        vector[0] = 1.0;
        persist(
            &db,
            &indexed.scope,
            indexed.versions,
            &indexed.pending,
            vec![vector; 2],
        )
        .unwrap();
        let mut state = AppState::new(Ok(db));
        state.embedding = Runtime {
            bundle: Some((std::env::current_dir().unwrap(), python)),
            ..Runtime::default()
        };
        state.embedding.slot.lock().await.worker = Some(worker);

        let question = "2030-07-19 云桥展览在哪里入场？";
        let start = Instant::now();
        let hits = state
            .embedding
            .search(&state, "hino", None, None, question)
            .await;
        let elapsed = start.elapsed();
        assert!(
            elapsed >= QUERY_WAIT && elapsed < Duration::from_secs(2),
            "{elapsed:?}"
        );
        assert!(hits.memory.is_empty() && hits.history.is_empty());
        state
            .with_db(|db| {
                let store = db.memory_store();
                let scope = store.scope("hino").unwrap();
                let plan = QueryPlan::build(&store, &scope, question, &[]).unwrap();
                let result = query::recall(&store, &scope, &plan, &hits).unwrap();
                let recalled = result
                    .memory
                    .items
                    .iter()
                    .map(|i| i.memory.id.clone())
                    .collect::<Vec<_>>();
                assert_eq!(recalled, [expected.unwrap()]);
                Ok(())
            })
            .unwrap();
        println!("Dated lexical recall after warm local embedding timeout: {elapsed:?}");
    }

    #[tokio::test]
    #[ignore = "requires pinned local BGE and Python runtime"]
    async fn pinned_bge_cold_fallback_then_dense_hits() {
        use std::time::Instant;
        let db = Db::memory().unwrap();
        let item = add(&db, "Hino", "Hino 项目上次搁置是因为维护时间不足。");
        add(&db, "Mori", "Mori 项目的状态是已经启动。");
        let address = add(&db, "日常变动", "我搬到河畔新公寓，每天步行上学。");
        let state = AppState::new(Ok(db));
        assert!(state.embedding.bundle.is_some());
        let question = "Hino 之前为什么中止了？";
        let start = Instant::now();
        let cold = state
            .embedding
            .search(&state, "hino", None, None, question)
            .await;
        let cold_elapsed = start.elapsed();
        assert!(cold.memory.is_empty() && cold.history.is_empty());
        assert!(
            cold_elapsed < Duration::from_millis(250),
            "{cold_elapsed:?}"
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut first = None;
        while Instant::now() < deadline {
            let t = Instant::now();
            let hits = state
                .embedding
                .search(&state, "hino", None, None, question)
                .await;
            if hits.memory.first().is_some_and(|(id, _)| id == &item) {
                first = Some(t.elapsed());
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        let warm = first.expect("pinned BGE did not return exact scoped evidence");
        let samples = state
            .with_db(|db| {
                let count = db
                    .conn
                    .query_row("SELECT count(*) FROM memory_embeddings", [], |row| {
                        row.get::<_, i64>(0)
                    })
                    .map_err(|error| error.to_string())?;
                Ok(count)
            })
            .unwrap();
        assert_eq!(samples, 3);
        let address_question = "我的住所在哪里？";
        let first_hit_elapsed = start.elapsed();
        // The previous lookup can yield its hits while the worker is still
        // holding the lease. A concurrent lookup is allowed to fall back.
        let deadline = Instant::now() + Duration::from_secs(3);
        let (semantic, semantic_ms) = loop {
            let t = Instant::now();
            let hits = state
                .embedding
                .search(&state, "hino", None, None, address_question)
                .await;
            if hits.memory.iter().any(|(id, _)| id == &address) || Instant::now() >= deadline {
                break (hits, t.elapsed());
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        };
        assert!(
            semantic.memory.iter().any(|(id, _)| id == &address),
            "expected current dense-only result, got {:?}",
            semantic.memory
        );
        state
            .with_db(|db| {
                let store = db.memory_store();
                let scope = store.scope("hino").unwrap();
                let plan = QueryPlan::build(&store, &scope, address_question, &[]).unwrap();
                let empty = DenseHits::default();
                let lexical = query::recall(&store, &scope, &plan, &empty).unwrap();
                assert!(!lexical.memory.items.iter().any(|i| i.memory.id == address));
                let hits = semantic.checked(&scope, store.versions(&scope).unwrap(), &empty);
                let hybrid = query::recall(&store, &scope, &plan, hits).unwrap();
                assert_eq!(
                    hybrid.memory.items.first().map(|i| i.memory.id.as_str()),
                    Some(address.as_str())
                );
                Ok(())
            })
            .unwrap();
        println!("BGE paraphrase through query plan and qualified recall: {semantic_ms:?}");
        println!("BGE app cold fallback {cold_elapsed:?}, first usable dense hit after {first_hit_elapsed:?}, dense query {warm:?}, indexed {samples}");
    }
}

#[cfg(test)]
#[path = "phase2_formal.rs"]
mod phase2_formal;
