//! Stage 3: synthetic databases only. No real API or installed application.
use hino_chat_core::{context::ContextAssembler, db::Db, memory::*, models::*};
use rusqlite::{params, Connection};

struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    db: Db,
    sql: Connection,
    model: String,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic-history.sqlite");
        let db = Db::open(&path).unwrap();
        let sql = Connection::open(&path).unwrap();
        sql.execute_batch("PRAGMA foreign_keys=ON; INSERT INTO bots(id,name,persona,created_at,updated_at) VALUES('a','小翩','温和','now','now'),('b','小芙','活泼','now','now'); INSERT INTO conversations(id,title,bot_id,updated_at) VALUES('old','旧聊天','a','now'),('other','其他','b','now'),('new','新聊天','a','now');").unwrap();
        let p = db
            .save_provider(ProviderInput {
                id: None,
                name: "synthetic".into(),
                base_url: "http://127.0.0.1:9/v1".into(),
                api_key: None,
                models: vec![ModelInput {
                    id: None,
                    model_id: "mock".into(),
                    name: "mock".into(),
                }],
            })
            .unwrap();
        Self {
            _dir: dir,
            path,
            db,
            sql,
            model: p.models[0].id.clone(),
        }
    }
    fn message(&self, id: &str, conv: &str, text: &str) {
        self.sql.execute("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES(?,?,?,'user',?,'complete','synthetic','2025-03-12T10:30:00+08:00')",params![id,conv,id,text]).unwrap();
    }
    fn finish_index(&self) {
        let s = self.db.memory_store();
        let scope = s.scope("a").unwrap();
        for _ in 0..2000 {
            let batch = s.prepare_history_batch(&scope).unwrap();
            let indexed = batch.tokenize();
            let status = s.commit_history_batch(&scope, indexed).unwrap();
            if status.complete {
                return;
            }
        }
        panic!("history index never completed");
    }
    fn search(&self, text: &str) -> HistoryRecall {
        let s = self.db.memory_store();
        HistoryRetriever::search(&s, &s.scope("a").unwrap(), &HistoryQuery::new(text), 10).unwrap()
    }
    fn memory(&self, text: &str, sources: Vec<(&str, SupportKind)>) -> String {
        let s = self.db.memory_store();
        let scope = s.scope("a").unwrap();
        let d = MemoryDraft::fact(
            text,
            sources
                .into_iter()
                .map(|(id, support)| SourceInput::Message {
                    message_id: id.into(),
                    support,
                })
                .collect(),
        );
        let p = s.validate_insert(&scope, d).unwrap();
        s.commit(s.versions(&scope).unwrap(), p).unwrap().memory.id
    }
}

#[cfg(not(feature = "legacy-memory"))]
#[test]
fn paused_history_rebuild_keeps_legacy_vectors_by_rowid() {
    let f = Fixture::new();
    f.message("archived", "old", "蓝色明信片");
    f.finish_index();
    let vector = vec![42_u8; 1028];
    f.sql.execute(
        "INSERT INTO memory_embeddings(doc_rowid,bot_id,space,vector)
         SELECT doc_rowid,bot_id,'bge-m3-int8-469da05-cls-512-q8-v2',? FROM search_documents
         WHERE kind='message' AND source_id='archived'",
        [&vector],
    ).unwrap();
    let rowid: i64 = f.sql.query_row("SELECT doc_rowid FROM memory_embeddings", [], |row| row.get(0)).unwrap();
    f.message("new_message", "new", "红色明信片");
    let store = f.db.memory_store();
    let scope = store.scope("a").unwrap();
    store.start_history_rebuild(&scope).unwrap();
    f.finish_index();
    assert!(f.search("红色明信片").items.iter().any(|message| message.message_id == "new_message"));
    assert!(f.search("蓝色明信片").items.iter().any(|message| message.message_id == "archived"));
    let after: Vec<u8> = f.sql.query_row(
        "SELECT vector FROM memory_embeddings WHERE doc_rowid=?", [rowid], |row| row.get(0),
    ).unwrap();
    assert_eq!(after, vector);
}

#[test]
fn old_event_recording_date_and_event_date_are_distinct_and_bot_scoped() {
    let f = Fixture::new();
    f.message(
        "event",
        "old",
        "2024-12-08 我们一起去海边灯塔，买了蓝色明信片。",
    );
    f.message("foreign", "other", "我们一起去海边灯塔，买了红色明信片。");
    f.finish_index();
    let r = f.search("以前海边灯塔买了什么");
    assert!(r.complete);
    assert_eq!(r.items.len(), 1);
    let m = &r.items[0];
    assert_eq!(m.message_id, "event");
    assert_eq!(m.recorded_at, "2025-03-12T10:30:00+08:00");
    assert!(m.text.contains("2024-12-08"));
    assert_eq!(m.conversation_id, "old");
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let mut q = HistoryQuery::new("海边灯塔");
    q.from = Some("2025-03-12T00:00:00+08:00".into());
    q.to = Some("2025-03-13T00:00:00+08:00".into());
    assert_eq!(
        HistoryRetriever::search(&s, &scope, &q, 10)
            .unwrap()
            .items
            .len(),
        1
    );
    q.to = Some("2025-03-12T00:00:00+08:00".into());
    assert!(HistoryRetriever::search(&s, &scope, &q, 10).is_err());
    assert!(f
        .search("2024-12-08 灯塔")
        .items
        .iter()
        .any(|m| m.message_id == "event"));
}

#[test]
fn more_than_128_messages_backfill_resumes_and_never_claims_partial_coverage_complete() {
    let mut f = Fixture::new();
    for i in 0..270 {
        f.message(&format!("m{i}"), "old", &format!("第{i}项 合成档案标识"));
    }
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let batch = s.prepare_history_batch(&scope).unwrap();
    assert!(
        !s.commit_history_batch(&scope, batch.tokenize())
            .unwrap()
            .complete
    );
    assert!(!f.search("合成档案标识").complete);
    f.db = Db::open(&f.path).unwrap();
    f.finish_index();
    assert!(f
        .search("第269项")
        .items
        .iter()
        .any(|m| m.message_id == "m269"));
    assert!(f.search("合成档案标识").complete);
}

#[test]
fn unicode_long_messages_are_bounded_and_search_crosses_chunk_boundaries() {
    let f = Fixture::new();
    f.message(
        "long",
        "old",
        &format!("{}鲸鱼灯塔纪念册{}", "🙂无".repeat(35), "远".repeat(10000)),
    );
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let batch = s.prepare_history_batch(&scope).unwrap();
    assert!(batch.text_bytes() <= 32 * 80 * 4);
    s.commit_history_batch(&scope, batch.tokenize()).unwrap();
    f.finish_index();
    let r = f.search("鲸鱼灯塔纪念册");
    assert!(!r.items.is_empty());
    assert!(r.items[0].text.contains("鲸鱼灯塔纪念册"));
    assert!(r.items[0].text.chars().count() <= 80);
    assert_eq!(r.items.iter().filter(|m| m.message_id == "long").count(), 1);
}

#[test]
fn rebuild_keeps_active_generation_rejects_stale_batches_and_tracks_concurrent_mutations() {
    let f = Fixture::new();
    f.message("edit", "old", "旧航海计划");
    f.message("delete", "old", "消失的椰林");
    f.finish_index();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let active = s.history_index_status(&scope).unwrap().active_generation;
    s.start_history_rebuild(&scope).unwrap();
    assert_eq!(
        s.history_index_status(&scope).unwrap().active_generation,
        active
    );
    let old = s.prepare_history_batch(&scope).unwrap().tokenize();
    f.sql
        .execute(
            "UPDATE messages SET content='新航海决定' WHERE id='edit'",
            [],
        )
        .unwrap();
    f.sql
        .execute("DELETE FROM messages WHERE id='delete'", [])
        .unwrap();
    f.message("late", "old", "新到的萤火虫约定");
    assert!(matches!(
        s.commit_history_batch(&scope, old),
        Err(MemoryError::Conflict)
    ));
    assert!(f.search("旧航海计划").items.is_empty());
    assert!(f.search("消失的椰林").items.is_empty());
    f.finish_index();
    assert!(f
        .search("新航海决定")
        .items
        .iter()
        .any(|m| m.message_id == "edit"));
    assert!(f
        .search("萤火虫约定")
        .items
        .iter()
        .any(|m| m.message_id == "late"));
    assert_ne!(
        s.history_index_status(&scope).unwrap().active_generation,
        active
    );
}

#[test]
fn coverage_holes_are_repaired_before_switch_and_privacy_changes_cannot_resurrect_sources() {
    let f = Fixture::new();
    f.message("private", "old", "隐私蓝鲸日记");
    f.finish_index();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    s.start_history_rebuild(&scope).unwrap();
    let b = s.prepare_history_batch(&scope).unwrap().tokenize();
    let op = s
        .begin_privacy(
            &scope,
            "hold",
            vec![TargetRef::Message {
                id: "private".into(),
                revision: 1,
            }],
            false,
        )
        .unwrap();
    assert!(s.commit_history_batch(&scope, b).is_err());
    assert!(f.search("隐私蓝鲸日记").items.is_empty());
    s.cancel_privacy(&scope, &op.operation_id).unwrap();
    f.finish_index();
    assert_eq!(f.search("隐私蓝鲸日记").items.len(), 1);
    s.apply_user_mutation(
        &scope,
        UserMutation::RemoveSource {
            operation_id: "forget".into(),
            message_id: "private".into(),
        },
    )
    .unwrap();
    s.start_history_rebuild(&scope).unwrap();
    f.finish_index();
    assert!(f.search("隐私蓝鲸日记").items.is_empty());
}

#[cfg(feature = "legacy-memory")]
#[test]
fn conversation_delete_preserves_retained_memory_or_cleans_insufficient_multi_source() {
    let f = Fixture::new();
    f.message("m1", "old", "我们选择湖边木屋");
    f.message("m2", "new", "再次确认我们选择湖边木屋");
    let full = f.memory(
        "我们选择湖边木屋",
        vec![("m1", SupportKind::Full), ("m2", SupportKind::Full)],
    );
    let partial = f.memory(
        "湖边木屋和周日行程",
        vec![("m1", SupportKind::Partial), ("m2", SupportKind::Partial)],
    );
    f.finish_index();
    f.db.delete_conversation_with_memories("old", true).unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    assert_eq!(
        s.inspect(&scope, &full).unwrap().status,
        MemoryStatus::Active
    );
    assert_eq!(s.inspect(&scope, &partial).unwrap().content, "");
    assert!(f
        .search("湖边木屋")
        .items
        .iter()
        .all(|m| m.message_id != "m1"));
    f.db.delete_conversation("new").unwrap();
    assert!(s
        .sources(&scope, &full)
        .unwrap()
        .iter()
        .any(|x| x.source_kind == "retained"));
    assert!(MemoryRetriever::search(&s, &scope, "湖边木屋", 10)
        .unwrap()
        .items
        .iter()
        .any(|m| m.memory.id == full));
    s.start_history_rebuild(&scope).unwrap();
    f.finish_index();
    assert!(f.search("湖边木屋").items.is_empty());
}

#[cfg(feature = "legacy-memory")]
#[test]
fn history_context_uses_budget_source_time_and_rejects_deleted_or_edited_evidence() {
    let f = Fixture::new();
    f.message("event", "old", "2024-12-08 海边灯塔买了蓝色明信片");
    f.finish_index();
    let p = ContextAssembler::assemble(
        f.db.context_input("new", &f.model, "以前海边灯塔买了什么")
            .unwrap(),
        None,
    )
    .unwrap();
    assert!(p.notice.excerpt_count > 0);
    let wire = serde_json::to_string(p.messages()).unwrap();
    assert!(wire.contains("蓝色明信片"));
    assert!(wire.contains("2025-03-12"));
    assert!(wire.contains("2024-12-08"));
    assert!(f.db.validate_context(&p).is_ok());
    f.sql
        .execute(
            "UPDATE messages SET content='海边灯塔买了绿色明信片' WHERE id='event'",
            [],
        )
        .unwrap();
    assert!(f.db.validate_context(&p).is_err());
    f.finish_index();
    let p = ContextAssembler::assemble(
        f.db.context_input("new", &f.model, "以前海边灯塔买了什么")
            .unwrap(),
        None,
    )
    .unwrap();
    f.db.delete_conversation("old").unwrap();
    assert!(f.db.validate_context(&p).is_err());
}

#[test]
fn no_evidence_and_current_state_do_not_inject_unrelated_or_historical_fragments() {
    let f = Fixture::new();
    f.message("event", "old", "过去我们安排海边灯塔旅行");
    f.finish_index();
    let p = ContextAssembler::assemble(
        f.db.context_input("new", &f.model, "海边灯塔门票价格多少钱")
            .unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(p.notice.excerpt_count, 0);
    let p = ContextAssembler::assemble(
        f.db.context_input("new", &f.model, "现在项目状态是什么")
            .unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(p.notice.excerpt_count, 0);
}

#[test]
fn coverage_gap_in_building_generation_cannot_switch_until_repaired() {
    let f = Fixture::new();
    for n in 0..35 {
        f.message(
            &format!("source-{n:02}"),
            "old",
            &format!("银杏剧场第{n}张票根"),
        );
    }
    f.finish_index();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let active = s.history_index_status(&scope).unwrap().active_generation;
    s.start_history_rebuild(&scope).unwrap();
    let batch = s.prepare_history_batch(&scope).unwrap();
    let first = s.commit_history_batch(&scope, batch.tokenize()).unwrap();
    assert!(!first.complete);
    assert_eq!(first.active_generation, active);
    let building = first.building_generation.unwrap();
    f.sql.execute("DELETE FROM search_documents WHERE kind='message' AND source_id='source-00' AND generation=?",[building]).unwrap();
    let batch = s.prepare_history_batch(&scope).unwrap();
    let gap = s.commit_history_batch(&scope, batch.tokenize()).unwrap();
    assert!(!gap.complete);
    assert_eq!(gap.active_generation, active);
    assert_eq!(gap.building_generation, Some(building));
    assert!(gap.pending > 0);
    f.finish_index();
    assert_eq!(
        s.history_index_status(&scope).unwrap().active_generation,
        Some(building)
    );
    assert!(f
        .search("银杏剧场第0张票根")
        .items
        .iter()
        .any(|m| m.message_id == "source-00"));
}

#[cfg(feature = "legacy-memory")]
#[test]
fn neighboring_messages_provide_only_small_legal_context_and_unknown_dates_remain_unknown() {
    let f = Fixture::new();
    f.message("a-question", "old", "那次选择的纪念品是什么颜色？");
    f.message("b-answer", "old", "灯塔纪念品是蓝色的。");
    f.finish_index();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let r = f.search("以前灯塔纪念品");
    let neighbors = s.history_neighbors(&scope, &r.items[0]).unwrap();
    assert!(neighbors.iter().any(|m| m.message_id == "a-question"));
    assert!(neighbors.len() <= 2);
    let p = ContextAssembler::assemble(
        f.db.context_input("new", &f.model, "以前不存在的极光旅行哪天发生")
            .unwrap(),
        None,
    )
    .unwrap();
    let wire = serde_json::to_string(p.messages()).unwrap();
    assert!(wire.contains("不得编造"));
    assert_eq!(p.notice.excerpt_count, 0);
}

#[test]
fn edited_source_cannot_keep_supporting_stale_derived_memory() {
    let f = Fixture::new();
    f.message("source", "old", "选择金色羽毛笔");
    let mid = f.memory("选择金色羽毛笔", vec![("source", SupportKind::Full)]);
    f.finish_index();
    f.sql
        .execute(
            "UPDATE messages SET content='选择银色钢笔，之前说错了' WHERE id='source'",
            [],
        )
        .unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    assert!(!MemoryRetriever::search(&s, &scope, "金色羽毛笔", 10)
        .unwrap()
        .items
        .iter()
        .any(|m| m.memory.id == mid));
}

#[cfg(feature = "legacy-memory")]
#[test]
fn historical_verification_prioritizes_raw_detail_within_shared_budget() {
    let f = Fixture::new();
    f.message(
        "source",
        "old",
        "湖畔书展讨论的集合时间为9点，入口为2号门。",
    );
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    s.apply_user_mutation(
        &scope,
        UserMutation::Add {
            operation_id: "manual".into(),
            draft: MemoryDraft::fact("湖畔书展讨论过筹备计划，尚未确认具体安排。", vec![]),
        },
    )
    .unwrap();
    f.finish_index();
    let p = ContextAssembler::assemble(
        f.db.context_input("new", &f.model, "以前湖畔书展讨论几点集合、哪个入口")
            .unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(p.notice.excerpt_count, 1);
    assert!(serde_json::to_string(p.messages())
        .unwrap()
        .contains("2号门"));
}

#[cfg(feature = "legacy-memory")]
#[test]
fn cleanup_of_root_then_default_delete_of_echo_never_resurrects_derived_memory() {
    let f = Fixture::new();
    f.message("root", "old", "秘密海盐约定");
    f.message("echo", "new", "我们有秘密海盐约定");
    f.sql
        .execute("UPDATE messages SET role='assistant' WHERE id='echo'", [])
        .unwrap();
    f.sql.execute("INSERT INTO message_context_links(bot_id,assistant_message_id,kind,source_ref,source_version) VALUES('a','echo','message','root',1)",[]).unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let mut draft = MemoryDraft::fact(
        "我们有秘密海盐约定",
        vec![SourceInput::Message {
            message_id: "echo".into(),
            support: SupportKind::Full,
        }],
    );
    draft.kind = MemoryKind::Episode;
    let p = s.validate_insert(&scope, draft).unwrap();
    let mid = s.commit(s.versions(&scope).unwrap(), p).unwrap().memory.id;
    f.db.delete_conversation_with_memories("old", true).unwrap();
    f.db.delete_conversation("new").unwrap();
    assert!(!MemoryRetriever::search(&s, &scope, "秘密海盐约定", 10)
        .unwrap()
        .items
        .iter()
        .any(|m| m.memory.id == mid));
    s.rebuild_memory_index(&scope).unwrap();
    assert!(!MemoryRetriever::search(&s, &scope, "秘密海盐约定", 10)
        .unwrap()
        .items
        .iter()
        .any(|m| m.memory.id == mid));
}

#[test]
fn single_character_search_is_scoped_and_notice_fields_match_frontend_contract() {
    let f = Fixture::new();
    f.message("sea", "old", "我们一起去海边灯塔");
    f.message("foreign-sea", "other", "海边红色秘密");
    f.finish_index();
    assert_eq!(
        f.search("海")
            .items
            .iter()
            .map(|m| m.message_id.as_str())
            .collect::<Vec<_>>(),
        vec!["sea"]
    );
    let p = ContextAssembler::assemble(
        f.db.context_input("new", &f.model, "以前海边灯塔").unwrap(),
        None,
    )
    .unwrap();
    let wire = serde_json::to_value(&p.notice).unwrap();
    assert!(wire["history_details"].is_array());
    assert!(wire["memory_details"].is_array());
}

#[cfg(feature = "legacy-memory")]
#[test]
fn verification_includes_adjacent_answer_or_explicitly_omits_insufficient_group() {
    let f = Fixture::new();
    f.message("topic", "old", "旧城画展碰头安排");
    f.message("answer", "old", "时间定在周三下午三点，入口是南门。");
    f.finish_index();
    let p = ContextAssembler::assemble(
        f.db.context_input("new", &f.model, "以前旧城画展碰头定在哪天")
            .unwrap(),
        None,
    )
    .unwrap();
    let wire = serde_json::to_string(p.messages()).unwrap();
    assert!(wire.contains("周三下午三点"));
    assert!(p
        .notice
        .history_details
        .iter()
        .any(|h| h.message_id == "answer"));
}

#[cfg(feature = "legacy-memory")]
#[test]
fn recursive_cleanup_covers_recent_ranges_and_multiple_memory_echo_hops() {
    let f = Fixture::new();
    f.message("root", "old", "琥珀盒子暗号");
    f.message("echo", "new", "琥珀盒子暗号的复述");
    f.sql
        .execute("UPDATE messages SET role='assistant' WHERE id='echo'", [])
        .unwrap();
    f.sql.execute("INSERT INTO message_context_links(bot_id,assistant_message_id,kind,conversation_ref,from_seq,to_seq) SELECT 'a','echo','recent_range','old',seq,seq FROM messages WHERE id='root'",[]).unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let mut d = MemoryDraft::fact(
        "琥珀盒子暗号复述经历",
        vec![SourceInput::Message {
            message_id: "echo".into(),
            support: SupportKind::Full,
        }],
    );
    d.kind = MemoryKind::Episode;
    let p = s.validate_insert(&scope, d).unwrap();
    let mid = s.commit(s.versions(&scope).unwrap(), p).unwrap().memory.id;
    f.db.delete_conversation_with_memories("old", true).unwrap();
    f.db.delete_conversation("new").unwrap();
    assert!(!MemoryRetriever::search(&s, &scope, "琥珀盒子暗号", 10)
        .unwrap()
        .items
        .iter()
        .any(|m| m.memory.id == mid));
}

#[cfg(feature = "legacy-memory")]
#[test]
fn over_budget_neighbor_evidence_is_omitted_as_a_group() {
    let f = Fixture::new();
    f.message("topic", "old", "旧城画展碰头安排");
    f.message(
        "answer",
        "old",
        &"时间定在周三下午三点，入口是南门。".repeat(5),
    );
    f.finish_index();
    let p = ContextAssembler::assemble(
        f.db.context_input("new", &f.model, "以前旧城画展碰头定在哪天")
            .unwrap(),
        None,
    )
    .unwrap();
    // The topic plus a needed answer must not silently degrade to just the topic.
    if !p
        .notice
        .history_details
        .iter()
        .any(|h| h.message_id == "answer")
    {
        assert!(!p
            .notice
            .history_details
            .iter()
            .any(|h| h.message_id == "topic"));
        assert!(p.notice.reasons.iter().any(|r| r.contains("整组省略")));
    }
}

#[test]
fn algorithm_upgrade_restarts_build_generation_and_keeps_a_safe_active_generation() {
    let f = Fixture::new();
    f.message("old", "old", "珊瑚灯台笔记");
    f.finish_index();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let active = s.history_index_status(&scope).unwrap().active_generation;
    f.sql.execute("UPDATE search_index_state SET algorithm_version='retired-v0' WHERE bot_id='a' AND kind='message'",[]).unwrap();
    assert!(!s.history_index_status(&scope).unwrap().complete);
    let batch = s.prepare_history_batch(&scope).unwrap();
    s.commit_history_batch(&scope, batch.tokenize()).unwrap();
    f.finish_index();
    assert_ne!(
        s.history_index_status(&scope).unwrap().active_generation,
        active
    );
    assert_eq!(f.search("珊瑚灯台").items.len(), 1);
}

#[cfg(feature = "legacy-memory")]
#[test]
fn default_delete_echo_then_cleanup_root_blocks_retained_derived_memory() {
    let f = Fixture::new();
    f.message("root", "old", "不能复活的月桂约定");
    f.message("echo", "new", "月桂约定复述");
    f.sql
        .execute("UPDATE messages SET role='assistant' WHERE id='echo'", [])
        .unwrap();
    f.sql.execute("INSERT INTO message_context_links(bot_id,assistant_message_id,kind,source_ref,source_version) VALUES('a','echo','message','root',1)",[]).unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let mut d = MemoryDraft::fact(
        "月桂约定复述",
        vec![SourceInput::Message {
            message_id: "echo".into(),
            support: SupportKind::Full,
        }],
    );
    d.kind = MemoryKind::Episode;
    let p = s.validate_insert(&scope, d).unwrap();
    let mid = s.commit(s.versions(&scope).unwrap(), p).unwrap().memory.id;
    f.db.delete_conversation("new").unwrap();
    assert!(MemoryRetriever::search(&s, &scope, "月桂约定", 10)
        .unwrap()
        .items
        .iter()
        .any(|m| m.memory.id == mid));
    f.db.delete_conversation_with_memories("old", true).unwrap();
    s.rebuild_memory_index(&scope).unwrap();
    assert!(!MemoryRetriever::search(&s, &scope, "月桂约定", 10)
        .unwrap()
        .items
        .iter()
        .any(|m| m.memory.id == mid));
}

#[test]
fn bot_deletion_cleans_both_generations_and_dependency_tombstones_without_affecting_other_bots() {
    let f = Fixture::new();
    f.message("root", "old", "初夏湖畔的纸船");
    f.message("echo", "new", "初夏湖畔的纸船复述");
    f.message("foreign", "other", "别的人物原文");
    f.sql
        .execute("UPDATE messages SET role='assistant' WHERE id='echo'", [])
        .unwrap();
    f.sql.execute("INSERT INTO message_context_links(bot_id,assistant_message_id,kind,source_ref,source_version) VALUES('a','echo','message','root',1)",[]).unwrap();
    f.finish_index();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    s.start_history_rebuild(&scope).unwrap();
    f.db.delete_bot("a", 2).unwrap();
    assert!(s.scope("a").is_err());
    for table in [
        "search_documents",
        "search_index_state",
        "history_work",
        "retained_context_links",
        "deleted_message_coordinates",
    ] {
        assert_eq!(
            f.sql
                .query_row(
                    &format!("SELECT count(*) FROM {table} WHERE bot_id='a'"),
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            0,
            "{table}"
        );
    }
    assert_eq!(
        f.sql
            .query_row("SELECT content FROM messages WHERE id='foreign'", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "别的人物原文"
    );
}

#[test]
fn conversation_cascade_preserves_range_coordinates_for_later_retained_forgetting() {
    let f = Fixture::new();
    f.message("root", "old", "紫藤花灯约定");
    f.message("echo", "new", "紫藤花灯约定复述");
    f.sql
        .execute("UPDATE messages SET role='assistant' WHERE id='echo'", [])
        .unwrap();
    f.sql.execute("INSERT INTO message_context_links(bot_id,assistant_message_id,kind,conversation_ref,from_seq,to_seq) SELECT 'a','echo','recent_range','old',seq,seq FROM messages WHERE id='root'",[]).unwrap();
    let root_memory = f.memory("紫藤花灯约定", vec![("root", SupportKind::Full)]);
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let mut d = MemoryDraft::fact(
        "紫藤花灯约定复述",
        vec![SourceInput::Message {
            message_id: "echo".into(),
            support: SupportKind::Full,
        }],
    );
    d.kind = MemoryKind::Episode;
    let p = s.validate_insert(&scope, d).unwrap();
    let echo_memory = s.commit(s.versions(&scope).unwrap(), p).unwrap().memory.id;
    f.db.delete_conversation("new").unwrap();
    f.db.delete_conversation("old").unwrap();
    assert_eq!(
        f.sql
            .query_row(
                "SELECT count(*) FROM deleted_message_coordinates WHERE bot_id='a'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
    assert!(MemoryRetriever::search(&s, &scope, "紫藤花灯约定", 10)
        .unwrap()
        .items
        .iter()
        .any(|m| m.memory.id == echo_memory));
    s.apply_user_mutation(
        &scope,
        UserMutation::Delete {
            operation_id: "forget-retained".into(),
            target: s.inspect(&scope, &root_memory).unwrap().reference(),
        },
    )
    .unwrap();
    assert!(!MemoryRetriever::search(&s, &scope, "紫藤花灯约定", 10)
        .unwrap()
        .items
        .iter()
        .any(|m| m.memory.id == echo_memory));
}
