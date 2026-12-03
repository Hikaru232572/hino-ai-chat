//! Local raw-history search. Durable bounded work; tokenization is a lock-free step.
use super::{index, types::*, MemoryStore};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const VERSION: &str = "history-bigram-80-overlap16-v1";
const CHARS: i64 = 80;
const STRIDE: i64 = 64;
const BATCH: usize = 32;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryQuery {
    pub text: String,
    /// Explicit message recording-time interval [from,to), never inferred event dates.
    pub from: Option<String>,
    pub to: Option<String>,
}
impl HistoryQuery {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.into(),
            from: None,
            to: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryExcerpt {
    pub message_id: String,
    pub conversation_id: String,
    pub recorded_at: String,
    pub role: String,
    pub revision: i64,
    pub char_offset: i64,
    pub char_length: i64,
    pub text: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryRecall {
    pub items: Vec<HistoryExcerpt>,
    pub complete: bool,
    pub versions: ExpectedVersions,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryIndexStatus {
    pub active_generation: Option<i64>,
    pub building_generation: Option<i64>,
    pub scan_cursor: i64,
    pub scan_high_water: i64,
    pub pending: i64,
    pub complete: bool,
}
#[derive(Debug)]
struct Piece {
    id: String,
    revision: i64,
    generation: i64,
    offset: i64,
    text: String,
    next: Option<i64>,
}
/// Private fields prevent callers from forging batch identities or progress.
#[derive(Debug)]
pub struct HistoryBatch {
    bot: String,
    epoch: i64,
    pieces: Vec<Piece>,
}
pub struct IndexedHistoryBatch {
    batch: HistoryBatch,
    tokens: Vec<String>,
}
impl HistoryBatch {
    pub fn text_bytes(&self) -> usize {
        self.pieces.iter().map(|p| p.text.len()).sum()
    }
    pub fn tokenize(self) -> IndexedHistoryBatch {
        let tokens = self
            .pieces
            .iter()
            .map(|p| {
                index::tokens(&p.text)
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        IndexedHistoryBatch {
            batch: self,
            tokens,
        }
    }
}

impl MemoryStore<'_> {
    pub fn history_index_status(&self, scope: &BotScope) -> Result<HistoryIndexStatus> {
        self.versions(scope)?;
        let row=self.conn.query_row("SELECT active_generation,building_generation,scan_cursor,scan_high_water,status,algorithm_version FROM search_index_state WHERE bot_id=? AND kind='message'",[scope.id()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?))).optional()?;
        let pending = self.conn.query_row(
            "SELECT count(*) FROM history_work WHERE bot_id=?",
            [scope.id()],
            |r| r.get(0),
        )?;
        Ok(match row {
            Some((active, building, cursor, high, status, version)) => HistoryIndexStatus {
                active_generation: active,
                building_generation: building,
                scan_cursor: cursor,
                scan_high_water: high,
                pending,
                complete: active.is_some()
                    && building.is_none()
                    && cursor >= high
                    && pending == 0
                    && status == "ready"
                    && version == VERSION,
            },
            None => HistoryIndexStatus {
                active_generation: None,
                building_generation: None,
                scan_cursor: 0,
                scan_high_water: 0,
                pending,
                complete: false,
            },
        })
    }
    pub fn start_history_rebuild(&self, scope: &BotScope) -> Result<()> {
        self.versions(scope)?;
        let tx = self.conn.unchecked_transaction()?;
        let state = self.history_index_status(scope)?;
        // Repeated start resumes the existing generation, never strands a third one.
        if state.building_generation.is_some()
            && (super::LEGACY_MEMORY_ENABLED || !self.history_generation_has_vectors(scope, state.building_generation)?)
        {
            return Ok(());
        }
        let next = state.building_generation.or(state.active_generation).unwrap_or(0) + 1;
        let high:i64=self.conn.query_row("SELECT coalesce(max(seq),0) FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE c.bot_id=?",[scope.id()],|r|r.get(0))?;
        self.conn.execute("INSERT INTO search_index_state(bot_id,kind,algorithm_version,building_generation,scan_high_water,status) VALUES(?,'message',?,?,?,'building') ON CONFLICT(bot_id,kind) DO UPDATE SET algorithm_version=excluded.algorithm_version,building_generation=excluded.building_generation,scan_high_water=excluded.scan_high_water,scan_cursor=0,status='building',coverage_revision=search_index_state.coverage_revision+1",params![scope.id(),VERSION,next,high])?;
        tx.commit()?;
        Ok(())
    }
    fn history_generation_has_vectors(&self, scope: &BotScope, generation: Option<i64>) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM memory_embeddings e
             JOIN search_documents d ON d.doc_rowid=e.doc_rowid
             WHERE e.bot_id=? AND d.kind='message' AND d.generation=?)",
            params![scope.id(), generation],
            |row| row.get(0),
        )?)
    }
    /// Reads at most 128 IDs and 32*80 Unicode characters, regardless of corpus size.
    pub fn prepare_history_batch(&self, scope: &BotScope) -> Result<HistoryBatch> {
        let algorithm:Option<String>=self.conn.query_row("SELECT algorithm_version FROM search_index_state WHERE bot_id=? AND kind='message'",[scope.id()],|r|r.get(0)).optional()?;
        if algorithm.as_deref().is_some_and(|v| v != VERSION) {
            let tx = self.conn.unchecked_transaction()?;
            // Discard only the incompatible building generation; preserve active data.
            self.conn.execute("DELETE FROM search_documents WHERE bot_id=?1 AND kind='message' AND generation=(SELECT building_generation FROM search_index_state WHERE bot_id=?1 AND kind='message') AND generation<>coalesce((SELECT active_generation FROM search_index_state WHERE bot_id=?1 AND kind='message'),0) AND (?2 OR doc_rowid NOT IN (SELECT doc_rowid FROM memory_embeddings))",params![scope.id(),super::LEGACY_MEMORY_ENABLED])?;
            self.conn.execute("DELETE FROM history_work WHERE bot_id=? AND generation=(SELECT building_generation FROM search_index_state WHERE bot_id=? AND kind='message')",params![scope.id(),scope.id()])?;
            self.conn.execute("UPDATE search_index_state SET building_generation=NULL,status='stale' WHERE bot_id=? AND kind='message'",[scope.id()])?;
            tx.commit()?;
            self.start_history_rebuild(scope)?;
        }
        let state = self.history_index_status(scope)?;
        let generation = state.building_generation.or(state.active_generation);
        // Reuse lexical work when possible. Replacing a document row would
        // otherwise cascade into its archived vector.
        if generation.is_none()
            || (!super::LEGACY_MEMORY_ENABLED && !state.complete && self.history_generation_has_vectors(scope, generation)?)
        {
            self.start_history_rebuild(scope)?;
        }
        let tx = self.conn.unchecked_transaction()?;
        let state = self.history_index_status(scope)?;
        if let Some(generation) = state.building_generation {
            if state.scan_cursor < state.scan_high_water {
                let ids=self.conn.prepare("SELECT m.id,m.seq FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE c.bot_id=? AND m.seq>? AND m.seq<=? ORDER BY m.seq LIMIT 128")?.query_map(params![scope.id(),state.scan_cursor,state.scan_high_water],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
                for (id, _) in &ids {
                    self.conn.execute("INSERT OR IGNORE INTO history_work(bot_id,generation,source_id) VALUES(?,?,?)",params![scope.id(),generation,id])?;
                }
                let cursor = if ids.len() < 128 {
                    state.scan_high_water
                } else {
                    ids.last().unwrap().1
                };
                self.conn.execute(
                    "UPDATE search_index_state SET scan_cursor=? WHERE bot_id=? AND kind='message'",
                    params![cursor, scope.id()],
                )?;
            }
        }
        let generation = state.building_generation.or(state.active_generation);
        let work=self.conn.prepare("SELECT source_id,generation,next_offset FROM history_work WHERE bot_id=? AND (? OR generation=?) ORDER BY generation,source_id LIMIT 32")?.query_map(params![scope.id(),super::LEGACY_MEMORY_ENABLED,generation],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut pieces = vec![];
        for (id, generation, mut offset) in work {
            if offset == 0 {
                self.conn.execute("DELETE FROM search_documents WHERE bot_id=? AND kind='message' AND source_id=? AND generation=?",params![scope.id(),id,generation])?;
            }
            let meta: Option<(i64, i64)> = self
                .conn
                .query_row(
                    "SELECT revision,length(content) FROM history_eligible WHERE id=? AND bot_id=?",
                    params![id, scope.id()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((revision, length)) = meta {
                while pieces.len() < BATCH {
                    let text = self.conn.query_row(
                        "SELECT substr(content,?,?) FROM history_eligible WHERE id=? AND bot_id=?",
                        params![offset + 1, CHARS, id, scope.id()],
                        |r| r.get::<_, String>(0),
                    )?;
                    let next = (offset + CHARS < length).then_some(offset + STRIDE);
                    pieces.push(Piece {
                        id: id.clone(),
                        revision,
                        generation,
                        offset,
                        text,
                        next,
                    });
                    if next.is_none() {
                        break;
                    }
                    offset += STRIDE;
                }
            } else {
                self.conn.execute("DELETE FROM search_documents WHERE bot_id=? AND kind='message' AND source_id=? AND generation=?",params![scope.id(),id,generation])?;
                self.conn.execute(
                    "DELETE FROM history_work WHERE bot_id=? AND source_id=? AND generation=?",
                    params![scope.id(), id, generation],
                )?;
            }
            if pieces.len() == BATCH {
                break;
            }
        }
        let epoch = self.versions(scope)?.privacy_epoch;
        tx.commit()?;
        Ok(HistoryBatch {
            bot: scope.id().into(),
            epoch,
            pieces,
        })
    }
    /// Short write transaction. Caller must tokenize after releasing the Db mutex.
    pub fn commit_history_batch(
        &self,
        scope: &BotScope,
        indexed: IndexedHistoryBatch,
    ) -> Result<HistoryIndexStatus> {
        let IndexedHistoryBatch { batch, tokens } = indexed;
        if batch.bot != scope.id() || self.versions(scope)?.privacy_epoch != batch.epoch {
            return Err(MemoryError::Conflict);
        }
        let tx = self.conn.unchecked_transaction()?;
        let state = self.history_index_status(scope)?;
        for (p, terms) in batch.pieces.iter().zip(tokens) {
            if Some(p.generation) != state.active_generation
                && Some(p.generation) != state.building_generation
            {
                return Err(MemoryError::Conflict);
            }
            let current:Option<(i64,String)>=self.conn.query_row("SELECT revision,substr(content,?,?) FROM history_eligible WHERE bot_id=? AND id=?",params![p.offset+1,CHARS,scope.id(),p.id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            let offset:Option<i64>=self.conn.query_row("SELECT next_offset FROM history_work WHERE bot_id=? AND generation=? AND source_id=?",params![scope.id(),p.generation,p.id],|r|r.get(0)).optional()?;
            if current != Some((p.revision, p.text.clone())) || offset != Some(p.offset) {
                return Err(MemoryError::Conflict);
            }
            self.conn.execute("DELETE FROM search_documents WHERE bot_id=? AND kind='message' AND source_id=? AND generation=? AND chunk_index=?",params![scope.id(),p.id,p.generation,p.offset/STRIDE])?;
            self.conn.execute("INSERT INTO search_documents(bot_id,kind,source_id,source_revision,chunk_index,char_offset,char_length,generation,dirty) VALUES(?,'message',?,?,?,?,?,?,0)",params![scope.id(),p.id,p.revision,p.offset/STRIDE,p.offset,p.text.chars().count() as i64,p.generation])?;
            let row = self.conn.last_insert_rowid();
            self.conn.execute(
                "INSERT INTO history_fts(rowid,scope,tokens) VALUES(?,?,?)",
                params![row, index::scope_token(scope), terms],
            )?;
            if let Some(next) = p.next {
                self.conn.execute("UPDATE history_work SET next_offset=? WHERE bot_id=? AND generation=? AND source_id=?",params![next,scope.id(),p.generation,p.id])?;
            } else {
                self.conn.execute(
                    "DELETE FROM history_work WHERE bot_id=? AND generation=? AND source_id=?",
                    params![scope.id(), p.generation, p.id],
                )?;
            }
        }
        self.conn.execute("UPDATE search_index_state SET coverage_revision=coverage_revision+1 WHERE bot_id=? AND kind='message'",[scope.id()])?;
        self.finish_history_coverage(scope)?;
        let result = self.history_index_status(scope)?;
        tx.commit()?;
        Ok(result)
    }
    fn finish_history_coverage(&self, scope: &BotScope) -> Result<()> {
        let state = self.history_index_status(scope)?;
        if (super::LEGACY_MEMORY_ENABLED && state.pending > 0) || state.scan_cursor < state.scan_high_water {
            return Ok(());
        }
        let Some(generation) = state.building_generation.or(state.active_generation) else {
            return Ok(());
        };
        // SQL coverage over authoritative eligible sources, not an in-memory "done" flag.
        // Missing, stale, malformed offsets and missing FTS rows all requeue the source.
        self.conn.execute("INSERT OR IGNORE INTO history_work(bot_id,generation,source_id) SELECT m.bot_id,?2,m.id FROM history_eligible m LEFT JOIN search_documents d ON d.bot_id=m.bot_id AND d.kind='message' AND d.source_id=m.id AND d.generation=?2 LEFT JOIN history_fts f ON f.rowid=d.doc_rowid WHERE m.bot_id=?1 GROUP BY m.id HAVING count(d.doc_rowid)<>1+max(0,(length(m.content)-80+63)/64) OR count(f.rowid)<>count(d.doc_rowid) OR min(d.chunk_index)<>0 OR max(d.chunk_index)<>max(0,(length(m.content)-80+63)/64) OR min(d.source_revision)<>m.revision OR max(d.source_revision)<>m.revision OR sum(CASE WHEN d.char_offset<>d.chunk_index*64 OR d.char_length<>min(80,length(m.content)-d.char_offset) OR d.dirty<>0 THEN 1 ELSE 0 END)>0",params![scope.id(),generation])?;
        let pending: i64 = self.conn.query_row(
            "SELECT count(*) FROM history_work WHERE bot_id=? AND (? OR generation=?)",
            params![scope.id(), super::LEGACY_MEMORY_ENABLED, generation],
            |r| r.get(0),
        )?;
        if pending != 0 {
            return Ok(());
        }
        self.conn.execute("DELETE FROM search_documents WHERE bot_id=? AND kind='message' AND (generation<>? OR NOT EXISTS(SELECT 1 FROM history_eligible m WHERE m.id=source_id AND m.bot_id=search_documents.bot_id)) AND (? OR doc_rowid NOT IN (SELECT doc_rowid FROM memory_embeddings))",params![scope.id(),generation,super::LEGACY_MEMORY_ENABLED])?;
        if !super::LEGACY_MEMORY_ENABLED {
            self.conn.execute("DELETE FROM history_work WHERE bot_id=? AND generation<>?", params![scope.id(), generation])?;
        }
        self.conn.execute("UPDATE search_index_state SET active_generation=?,building_generation=NULL,status='ready',dirty_count=0,coverage_revision=coverage_revision+1 WHERE bot_id=? AND kind='message'",params![generation,scope.id()])?;
        Ok(())
    }
    pub fn history_excerpt(
        &self,
        scope: &BotScope,
        id: &str,
        offset: i64,
        length: i64,
    ) -> Result<HistoryExcerpt> {
        if offset < 0 || !(1..=CHARS).contains(&length) {
            return Err(MemoryError::InvalidInput);
        }
        let r = self.chat_restrictions(scope)?;
        if !r.holds.is_empty() {
            return Err(MemoryError::RequestBlocked(r.holds));
        }
        if r.messages.contains(id) {
            return Err(MemoryError::Restricted);
        }
        let m=self.conn.query_row("SELECT id,conversation_id,created_at,role,revision,substr(content,?,?) FROM history_eligible WHERE bot_id=? AND id=? AND length(content)>=?",params![offset+1,length,scope.id(),id,offset+length],|r|Ok(HistoryExcerpt {message_id:r.get(0)?,conversation_id:r.get(1)?,recorded_at:r.get(2)?,role:r.get(3)?,revision:r.get(4)?,char_offset:offset,char_length:length,text:r.get(5)?})).optional()?.ok_or(MemoryError::Restricted)?;
        self.check_chat_privacy(scope, &m.conversation_id, None)?;
        Ok(m)
    }
    /// At most one adjacent message on either side, within the same conversation.
    /// Revalidates the anchor and each neighbor; no full-conversation loads.
    pub fn history_neighbors(
        &self,
        scope: &BotScope,
        anchor: &HistoryExcerpt,
    ) -> Result<Vec<HistoryExcerpt>> {
        if self.history_excerpt(
            scope,
            &anchor.message_id,
            anchor.char_offset,
            anchor.char_length,
        )? != *anchor
        {
            return Err(MemoryError::Conflict);
        }
        let mut out = vec![];
        for before in [true, false] {
            let sql = if before {
                "SELECT id,max(0,length(content)-40),min(40,length(content)) FROM history_eligible WHERE bot_id=? AND conversation_id=? AND seq<(SELECT seq FROM messages WHERE id=?) ORDER BY seq DESC LIMIT 1"
            } else {
                "SELECT id,0,min(40,length(content)) FROM history_eligible WHERE bot_id=? AND conversation_id=? AND seq>(SELECT seq FROM messages WHERE id=?) ORDER BY seq LIMIT 1"
            };
            let neighbor: Option<(String, i64, i64)> = self
                .conn
                .query_row(
                    sql,
                    params![scope.id(), anchor.conversation_id, anchor.message_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            if let Some((id, offset, len)) = neighbor {
                match self.history_excerpt(scope, &id, offset, len) {
                    Ok(m) => out.push(m),
                    Err(MemoryError::Restricted) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(out)
    }
}

pub struct HistoryRetriever;
impl HistoryRetriever {
    pub(super) fn dense(
        store: &MemoryStore<'_>, scope: &BotScope, hits: &[super::embedding::HistoryHit],
    ) -> Result<Vec<HistoryExcerpt>> {
        hits.iter().filter_map(|hit| {
            match store.history_excerpt(scope, &hit.id, hit.offset, hit.length) {
                Ok(h) if h.revision == hit.revision => Some(Ok(h)),
                Ok(_) | Err(MemoryError::Restricted) => None,
                Err(error) => Some(Err(error)),
            }
        }).collect()
    }

    pub fn search(
        store: &MemoryStore<'_>,
        scope: &BotScope,
        q: &HistoryQuery,
        limit: usize,
    ) -> Result<HistoryRecall> {
        if limit == 0 || limit > 10 || q.text.len() > 4096 {
            return Err(MemoryError::InvalidInput);
        }
        let from = q
            .from
            .as_ref()
            .map(|s| chrono::DateTime::parse_from_rfc3339(s).map_err(|_| MemoryError::InvalidInput))
            .transpose()?;
        let to = q
            .to
            .as_ref()
            .map(|s| chrono::DateTime::parse_from_rfc3339(s).map_err(|_| MemoryError::InvalidInput))
            .transpose()?;
        if matches!((from,to),(Some(a),Some(b)) if a>=b) {
            return Err(MemoryError::InvalidInput);
        }
        let versions = store.versions(scope)?;
        let restrictions = store.chat_restrictions(scope)?;
        if !restrictions.holds.is_empty() {
            return Err(MemoryError::RequestBlocked(restrictions.holds));
        }
        let status = store.history_index_status(scope)?;
        let generation = status.active_generation.or(status.building_generation);
        let expr = index::expression(scope, &q.text);
        let mut items = vec![];
        let mut seen = HashSet::new();
        if q.text.trim().chars().count() == 1 {
            let rows=store.conn.prepare("SELECT id,max(0,instr(content,?2)-31),min(80,length(content)-max(0,instr(content,?2)-31)) FROM history_eligible WHERE bot_id=?1 AND instr(content,?2)>0 AND (?3 IS NULL OR julianday(created_at)>=julianday(?3)) AND (?4 IS NULL OR julianday(created_at)<julianday(?4)) ORDER BY seq DESC LIMIT 200")?.query_map(params![scope.id(),q.text.trim(),q.from,q.to],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            for (id, offset, len) in rows {
                match store.history_excerpt(scope, &id, offset, len) {
                    Ok(m) => {
                        items.push(m);
                        if items.len() == limit {
                            break;
                        }
                    }
                    Err(MemoryError::Restricted) => {}
                    Err(e) => return Err(e),
                }
            }
            return Ok(HistoryRecall {
                items,
                complete: status.complete,
                versions,
            });
        }
        // Broad lexical candidates are filtered before final Top-K. No query-specific aliases.
        if let (Some(generation), Some(expr)) = (generation, expr) {
            let rows=store.conn.prepare("SELECT m.id,d.char_offset,d.char_length FROM history_fts CROSS JOIN search_documents d ON d.doc_rowid=history_fts.rowid CROSS JOIN history_eligible m ON m.id=d.source_id AND m.bot_id=d.bot_id WHERE history_fts MATCH ?1 AND d.bot_id=?2 AND d.kind='message' AND d.generation=?3 AND d.dirty=0 AND d.source_revision=m.revision AND (?4 IS NULL OR julianday(m.created_at)>=julianday(?4)) AND (?5 IS NULL OR julianday(m.created_at)<julianday(?5)) ORDER BY bm25(history_fts),m.seq DESC,d.chunk_index LIMIT 200")?.query_map(params![expr,scope.id(),generation,q.from,q.to],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            for (id, offset, len) in rows {
                if seen.contains(&id) {
                    continue;
                }
                match store.history_excerpt(scope, &id, offset, len) {
                    Ok(m) if relevant(&q.text, &m.text) => {
                        seen.insert(id);
                        items.push(m);
                        if items.len() == limit {
                            break;
                        }
                    }
                    Ok(_) | Err(MemoryError::Restricted) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        // Date-only range searches are explicit local filters, never an inferred event date.
        if expr_is_empty(&q.text) && (q.from.is_some() || q.to.is_some()) {
            let ids=store.conn.prepare("SELECT id,min(80,length(content)) FROM history_eligible WHERE bot_id=? AND (? IS NULL OR julianday(created_at)>=julianday(?)) AND (? IS NULL OR julianday(created_at)<julianday(?)) ORDER BY seq DESC LIMIT 200")?.query_map(params![scope.id(),q.from,q.from,q.to,q.to],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            for (id, len) in ids {
                if let Ok(m) = store.history_excerpt(scope, &id, 0, len) {
                    items.push(m);
                    if items.len() == limit {
                        break;
                    }
                }
            }
        }
        Ok(HistoryRecall {
            items,
            complete: status.complete,
            versions,
        })
    }
}
fn expr_is_empty(q: &str) -> bool {
    index::tokens(q).is_empty()
}
fn relevant(q: &str, text: &str) -> bool {
    let q = index::normalize(q);
    let text = index::normalize(text);
    if q.trim().is_empty() {
        return false;
    }
    for dimension in [
        ["价格", "多少钱", "费用", "花费"].as_slice(),
        ["电话", "手机号码", "联系方式"].as_slice(),
        ["密码", "口令"].as_slice(),
    ] {
        if dimension.iter().any(|s| q.contains(s)) && !dimension.iter().any(|s| text.contains(s)) {
            return false;
        }
    }
    let generic = [
        "什么", "怎么", "我们", "一起", "以前", "之前", "过去", "记得", "当时", "那天", "那次",
        "上次", "现在", "当前", "状态", "聊天", "记录", "说过", "买了", "去了", "有什", "是什",
        "了吗", "时候", "具体",
    ];
    let terms: Vec<_> = index::tokens(&q)
        .into_iter()
        .filter(|s| {
            !generic.contains(&s.as_str()) && !s.chars().any(|c| "的了过在与和地得".contains(c))
        })
        .collect();
    let doc = index::tokens(&text);
    let overlap = terms.iter().filter(|s| doc.contains(*s)).count();
    overlap > 0 && (terms.len() <= 4 || overlap as f64 / terms.len() as f64 >= 0.25)
}
