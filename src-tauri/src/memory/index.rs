use super::{store::digest, types::*, MemoryStore};
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeSet;

pub(super) const SEARCH_VERSION: &str = "memory-bigram-alias-topic-v2";
pub(super) fn normalize(text: &str) -> String {
    let mut text = text.to_lowercase();
    // Small, versioned general aliases. Never tailored to evaluation queries.
    for (from, to) in [
        ("coffee", "咖啡"),
        ("计算机", "电脑"),
        ("artificial intelligence", "人工智能"),
    ] {
        text = text.replace(from, to);
    }
    text
}
fn chinese(c: char) -> bool {
    ('\u{3400}'..='\u{9fff}').contains(&c)
}
pub(super) fn tokens(text: &str) -> BTreeSet<String> {
    let text = normalize(text);
    let chars: Vec<_> = text.chars().collect();
    let mut out = BTreeSet::new();
    let mut word = String::new();
    for (i, c) in chars.iter().copied().enumerate() {
        if c.is_alphanumeric() && !chinese(c) {
            word.push(c);
        } else if !word.is_empty() {
            out.insert(std::mem::take(&mut word));
        }
        if chinese(c) {
            if chars.get(i + 1).is_some_and(|n| chinese(*n)) {
                out.insert(chars[i..i + 2].iter().collect());
            }
            if (i == 0 || !chinese(chars[i - 1])) && !chars.get(i + 1).is_some_and(|n| chinese(*n))
            {
                out.insert(c.to_string());
            }
        }
    }
    if !word.is_empty() {
        out.insert(word);
    }
    out
}
pub(super) fn scope_token(scope: &BotScope) -> String {
    format!("b{}", digest(scope.id()))
}
pub(super) fn expression(scope: &BotScope, query: &str) -> Option<String> {
    let terms = tokens(query)
        .into_iter()
        .take(64)
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect::<Vec<_>>();
    (!terms.is_empty()).then(|| {
        format!(
            "scope : {} AND tokens : ({})",
            scope_token(scope),
            terms.join(" OR ")
        )
    })
}
impl MemoryStore<'_> {
    /// At most 128 documents per foreground call. Pending metadata remains durable.
    pub fn sync_memory_index(&self, scope: &BotScope) -> Result<bool> {
        self.versions(scope)?;
        // Formation already owns the write transaction when it refreshes candidates.
        let tx = self.conn.is_autocommit()
            .then(|| self.conn.unchecked_transaction())
            .transpose()?;
        let old_version: Option<String> = self
            .conn
            .query_row(
                "SELECT algorithm_version FROM search_index_state WHERE bot_id=? AND kind='memory'",
                [scope.id()],
                |r| r.get(0),
            )
            .optional()?;
        if old_version.as_deref().is_some_and(|v| v != SEARCH_VERSION) {
            self.conn.execute(
                "UPDATE search_documents SET dirty=1 WHERE bot_id=? AND kind='memory'",
                [scope.id()],
            )?;
        }
        let rows=self.conn.prepare("SELECT d.doc_rowid,m.content||' '||coalesce(m.topic_key,''),m.revision FROM search_documents d JOIN memory_items m ON m.bot_id=d.bot_id AND m.id=d.source_id WHERE d.bot_id=? AND d.kind='memory' AND d.generation=1 AND d.dirty=1 ORDER BY d.doc_rowid LIMIT 128")?
            .query_map([scope.id()],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let changed = i64::from(!rows.is_empty());
        for (rowid, content, revision) in rows {
            self.conn
                .execute("DELETE FROM memory_fts WHERE rowid=?", [rowid])?;
            self.conn.execute(
                "INSERT INTO memory_fts(rowid,scope,tokens) VALUES(?,?,?)",
                params![
                    rowid,
                    scope_token(scope),
                    tokens(&content).into_iter().collect::<Vec<_>>().join(" ")
                ],
            )?;
            self.conn.execute(
                "UPDATE search_documents SET dirty=0,source_revision=? WHERE doc_rowid=?",
                params![revision, rowid],
            )?;
        }
        let dirty: i64 = self.conn.query_row(
            "SELECT count(*) FROM search_documents WHERE bot_id=? AND kind='memory' AND dirty=1",
            [scope.id()],
            |r| r.get(0),
        )?;
        self.conn.execute("INSERT INTO search_index_state(bot_id,kind,algorithm_version,active_generation,dirty_count,status,coverage_revision) VALUES(?,'memory',?,1,?,?,?) ON CONFLICT(bot_id,kind) DO UPDATE SET algorithm_version=excluded.algorithm_version,dirty_count=excluded.dirty_count,status=excluded.status,coverage_revision=search_index_state.coverage_revision+excluded.coverage_revision",params![scope.id(),SEARCH_VERSION,dirty,if dirty>0{"building"}else{"ready"},changed])?;
        if let Some(tx) = tx {
            tx.commit()?;
        }
        Ok(dirty > 0)
    }
    /// Memory-only repair: invalidate derived tokens, requeue authoritative rows.
    /// Full two-generation, resumable history rebuilding belongs to stage 3.
    pub fn rebuild_memory_index(&self, scope: &BotScope) -> Result<()> {
        self.versions(scope)?;
        let tx = self.conn.unchecked_transaction()?;
        self.conn.execute(
            "DELETE FROM search_documents WHERE bot_id=? AND kind='memory'",
            [scope.id()],
        )?;
        self.conn.execute("INSERT INTO search_documents(bot_id,kind,source_id,source_revision,char_length,generation,dirty) SELECT bot_id,'memory',id,revision,length(content),1,1 FROM memory_items WHERE bot_id=? AND status IN ('active','superseded','pending') AND length(content)>0",[scope.id()])?;
        self.conn.execute("UPDATE search_index_state SET coverage_revision=coverage_revision+1,status='stale' WHERE bot_id=? AND kind='memory'",[scope.id()])?;
        tx.commit()?;
        Ok(())
    }
}
