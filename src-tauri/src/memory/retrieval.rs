use super::{
    cognition_rules::{matches_query, observation},
    index::{self, normalize, tokens},
    types::*,
    MemoryStore,
};
use rusqlite::params;
use std::collections::HashSet;

pub struct MemoryRetriever;
impl MemoryRetriever {
    pub fn search(
        store: &MemoryStore<'_>,
        scope: &BotScope,
        query: &str,
        limit: usize,
    ) -> Result<RecallSet> {
        Self::search_impl(store, scope, query, limit, &[], None, None)
    }

    pub(super) fn search_candidates(
        store: &MemoryStore<'_>, scope: &BotScope, query: &str, limit: usize,
        dense: &[(String, f32)], historical: bool, day: Option<chrono::NaiveDate>,
    ) -> Result<RecallSet> {
        Self::search_impl(store, scope, query, limit, dense, Some(historical), day)
    }

    fn search_impl(
        store: &MemoryStore<'_>, scope: &BotScope, query: &str, limit: usize,
        dense: &[(String, f32)], historical: Option<bool>, day: Option<chrono::NaiveDate>,
    ) -> Result<RecallSet> {
        if limit == 0 || limit > 10 || query.len() > 32768 {
            return Err(MemoryError::InvalidInput);
        }
        let versions = store.versions(scope)?;
        let restrictions = store.restrictions(scope)?;
        if !restrictions.holds.is_empty() {
            return Err(MemoryError::RequestBlocked(restrictions.holds));
        }
        let index_pending = store.sync_memory_index(scope)?;
        let query = normalize(query);
        let historical = historical.unwrap_or_else(|| ["以前", "之前", "当时", "过去", "曾经", "往事", "那天"]
            .iter()
            .any(|s| query.contains(s)));
        let event_question = ["那次", "那天", "当时", "共同经历", "一起去过", "我们去过"]
            .iter()
            .any(|s| query.contains(s));
        let asks_plan = ["计划", "讨论", "安排", "说过"]
            .iter()
            .any(|s| query.contains(s));
        let query_tokens = tokens(&day.map_or_else(|| query.clone(), |date| {
            query.replace(&date.to_string(), "").replace(&date.format("%Y年%-m月%-d日").to_string(), "")
                .replace(&date.format("%Y年%m月%d日").to_string(), "")
        }));
        let generic = [
            "什么", "怎么", "怎样", "记得", "记忆", "我们", "一起", "用户", "喜欢", "偏好", "当前",
            "现在", "状态", "之前", "过去", "时候", "是否", "请问", "告诉", "可以", "我的", "你的",
            "一下", "已经", "还有", "那个", "这次", "上次", "了吗", "的是", "是什", "好是", "有什",
            "聊天", "会话", "记录", "内容", "具体", "先前", "关于", "一段", "另一", "哪些", "使用",
            "进行", "参加", "情况",
        ];
        let meaningful: Vec<_> = query_tokens
            .iter()
            .filter(|t| {
                !generic.contains(&t.as_str()) && !t.chars().any(|c| "的了过在与和地得".contains(c))
            })
            .collect();
        let mut ids = vec![];
        if let Some(expr) = index::expression(scope, &query) {
            ids=store.conn.prepare("SELECT m.id FROM memory_fts CROSS JOIN search_documents d ON d.doc_rowid=memory_fts.rowid CROSS JOIN memory_items m ON m.id=d.source_id AND m.bot_id=d.bot_id WHERE memory_fts MATCH ? AND d.bot_id=? AND d.kind='memory' AND d.generation=1 AND d.dirty=0 AND d.source_revision=m.revision AND (m.status='active' OR (? AND m.status='superseded')) ORDER BY bm25(memory_fts),m.row_id DESC LIMIT 200")?
                .query_map(params![expr,scope.id(),historical],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<_>>()?;
        }
        // Single-character search is literal and scoped, never an unbounded global scan.
        if query.chars().count() == 1 {
            ids=store.conn.prepare("SELECT id FROM memory_items WHERE bot_id=? AND (status='active' OR (? AND status='superseded')) AND instr(content,?)>0 ORDER BY row_id DESC LIMIT 200")?.query_map(params![scope.id(),historical,query],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
        }
        for (id, _) in dense {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        if let Some(day) = day {
            let day = day.to_string();
            let dated = store.conn.prepare(
                "SELECT id FROM memory_items WHERE bot_id=?1 AND status IN ('active','superseded')
                 AND (substr(occurred_start,1,10)=?2 OR substr(occurred_end,1,10)=?2
                 OR substr(valid_from,1,10)=?2 OR (substr(occurred_start,1,10)<?2 AND substr(occurred_end,1,10)>?2))
                 ORDER BY updated_at DESC,id LIMIT 40"
            )?.query_map(params![scope.id(),day], |r| r.get::<_,String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for id in dated {
                if !ids.contains(&id) { ids.push(id); }
            }
        }
        // Determine current state from authoritative rows, including ones not in
        // the lexical candidate set or whose token backfill is still pending.
        let mut current_topics = std::collections::HashMap::new();
        if !historical {
            let mut topics = HashSet::new();
            for id in &ids {
                let item = store.inspect(scope, id)?;
                if item.kind == MemoryKind::Fact && !observation(&item) {
                    if let Some(topic) = item.topic_key {
                        topics.insert(topic);
                    }
                }
            }
            for topic in topics {
                let mut statement=store.conn.prepare("SELECT id FROM memory_items WHERE bot_id=? AND topic_key=? AND kind='fact' AND status='active' AND epistemic IN ('asserted','plan') AND (valid_from IS NULL OR julianday(valid_from)<=julianday('now')) AND (valid_to IS NULL OR julianday(valid_to)>julianday('now')) ORDER BY manual_lock DESC,julianday(valid_from) DESC,julianday(updated_at) DESC,row_id DESC")?;
                let candidates =
                    statement.query_map(params![scope.id(), topic], |r| r.get::<_, String>(0))?;
                for id in candidates {
                    let id = id?;
                    let item = store.inspect(scope, &id)?;
                    if !observation(&item) && store.memory_allowed(scope, &item, &restrictions)? {
                        if !ids.contains(&id) {
                            ids.push(id.clone());
                        }
                        current_topics.insert(topic.clone(), id);
                        break;
                    }
                }
            }
        }
        let mut items = vec![];
        let now = chrono::Utc::now();
        let mut seen = HashSet::new();
        for id in ids {
            let item = store.inspect(scope, &id)?;
            let is_observation = observation(&item);
            if !matches_query(&item, &query, historical) {
                continue;
            }
            if !historical && item.status != MemoryStatus::Active { continue; }
            if !historical
                && item.kind == MemoryKind::Fact && !is_observation
                && item
                    .topic_key
                    .as_ref()
                    .is_some_and(|topic| current_topics.get(topic) != Some(&item.id))
            {
                continue;
            }
            if !matches!(item.epistemic, Epistemic::Asserted | Epistemic::Plan) {
                continue;
            }
            let sources = store.qualified_sources(scope, &item, &restrictions)?;
            if sources.is_empty() {
                continue;
            }
            let from = item
                .valid_from
                .as_ref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
            let to = item
                .valid_to
                .as_ref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
            if !historical && (from.is_some_and(|t| t > now) || to.is_some_and(|t| t <= now)) {
                continue;
            }
            let text = normalize(&item.content);
            if event_question && !is_observation
                && (item.kind != MemoryKind::Episode
                    || (!asks_plan && item.epistemic == Epistemic::Plan))
            {
                continue;
            }
            // Shared topic words are insufficient for a requested detail absent from the evidence.
            let dimensions: &[&[&str]] = &[
                &["价格", "多少钱", "费用", "花费", "元"],
                &["电话", "手机号码", "联系方式"],
                &["密码", "口令"],
                &["身份证", "证件号码"],
                &["重量", "多重", "体重", "千克", "公斤"],
            ];
            if dimensions.iter().any(|terms| {
                terms.iter().any(|t| query.contains(t)) && !terms.iter().any(|t| text.contains(t))
            }) {
                continue;
            }
            let doc_tokens = tokens(&format!(
                "{} {}",
                text,
                item.topic_key.as_deref().unwrap_or("")
            ));
            let overlap = meaningful
                .iter()
                .filter(|t| doc_tokens.contains(t.as_str()))
                .count();
            let semantic_rank = dense.iter().position(|(id, _)| id == &item.id);
            if overlap == 0 && semantic_rank.is_none()
                && !(query.chars().count() == 1 && text.contains(&query)) {
                continue;
            }
            let exact_topic = item
                .topic_key
                .as_ref()
                .is_some_and(|topic| !topic.is_empty() && query.contains(&normalize(topic)));
            let relevance = overlap as f64 / meaningful.len().max(1) as f64;
            if !exact_topic && semantic_rank.is_none() && meaningful.len() > 4 && relevance < 0.15 {
                continue;
            }
            let duplicate = (
                item.kind,
                item.epistemic,
                text.split_whitespace().collect::<String>(),
                item.occurred_start.clone(),
                item.occurred_end.clone(),
                (item.kind == MemoryKind::Episode).then(|| {
                    sources.iter().filter(|source| source.support != SupportKind::Context)
                        .map(|source| source.source_ref.as_str()).collect::<Vec<_>>()
                }),
            );
            if !seen.insert(format!("{duplicate:?}")) {
                continue;
            }
            let evidence = if item.manual_lock { 0.2 } else { 0.1 };
            let age = chrono::DateTime::parse_from_rfc3339(&item.updated_at)
                .map(|t| (now - t.with_timezone(&chrono::Utc)).num_days().max(0) as f64)
                .unwrap_or(365.0);
            let score = relevance
                + if exact_topic { 2.0 } else { 0.0 }
                + if text.contains(query.trim()) {
                    1.0
                } else {
                    0.0
                }
                + semantic_rank.map_or(0.0, |rank| 0.6 * 60.0 / (60 + rank) as f64)
                + evidence
                + 0.05 / (1.0 + age / 365.0);
            items.push(RecallItem {
                memory: item,
                sources,
                score,
            });
        }
        items.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(b.memory.valid_from.cmp(&a.memory.valid_from))
                .then(b.memory.updated_at.cmp(&a.memory.updated_at))
                .then(a.memory.id.cmp(&b.memory.id))
        });
        items.truncate(limit);
        Ok(RecallSet {
            items,
            versions,
            index_pending,
        })
    }
}
