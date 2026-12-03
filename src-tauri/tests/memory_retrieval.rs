#![cfg(feature = "legacy-memory")]
use hino_chat_core::{context::ContextAssembler, db::Db, memory::*, models::*};

#[test]
fn long_basic_chat_input_is_not_rejected_by_optional_retrieval_limits() {
    let (db, _, c, m) = setup();
    let text = "长".repeat(30000);
    let input = db
        .context_input(&c, &m, &text)
        .expect("optional search must not impose a new basic-chat input limit");
    let error = ContextAssembler::assemble(input, None).unwrap_err();
    let hino_chat_core::context::ContextError::CompatibilityChoice { binding, .. } = error else {
        panic!("must preserve the existing one-time compatibility path");
    };
    let p = ContextAssembler::assemble(db.context_input(&c, &m, &text).unwrap(), Some(&binding))
        .unwrap();
    assert_eq!(p.messages().last().unwrap().content, text);
    assert_eq!(p.notice.memory_count, 0);
}

fn setup() -> (Db, String, String, String) {
    let db = Db::memory().unwrap();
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
    let bot = db
        .save_bot(BotInput {
            id: None,
            name: "小翩".into(),
            persona: "温和".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    let conv = db
        .new_bot_conversation(&bot.id, Some(&p.models[0].id))
        .unwrap();
    (db, bot.id, conv.id, p.models[0].id.clone())
}
fn add(db: &Db, bot: &str, text: &str) -> MemoryItem {
    let store = db.memory_store();
    let scope = store.scope(bot).unwrap();
    let receipt = store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: MemoryDraft::fact(text, vec![]),
            },
        )
        .unwrap();
    store.inspect(&scope, &receipt.affected_ids[0]).unwrap()
}

#[test]
fn normalized_time_context_keeps_end_precision_and_source_record_anchor() {
    let (db, bot, conversation, model) = setup();
    let store = db.memory_store();
    let scope = store.scope(&bot).unwrap();
    let mut d = MemoryDraft::fact(
        "博士研究昨天已经结束，原文中的昨天相对于来源记录时间。",
        vec![],
    );
    d.occurred_end = Some("2026-10-23T00:00:00+08:00".into());
    d.time_precision = "day".into();
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: "ended-research".into(),
                draft: d,
            },
        )
        .unwrap();
    let prepared = ContextAssembler::assemble(
        db.context_input(&conversation, &model, "博士研究结束")
            .unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(prepared.notice.memory_count, 1);
    let wire = prepared
        .messages()
        .iter()
        .find(|m| m.content.contains("Reference data only"))
        .unwrap();
    let value: serde_json::Value =
        serde_json::from_str(wire.content.split_once('\n').unwrap().1).unwrap();
    assert_eq!(value["when"]["end"], "2026-10-23T00:00:00+08:00");
    assert_eq!(value["when"]["precision"], "day");
    assert_eq!(value["when"]["start"], serde_json::Value::Null);
    assert_eq!(value["source"][0][0], "manual:ended-research");
    assert!(chrono::DateTime::parse_from_rfc3339(value["source"][0][1].as_str().unwrap()).is_ok());
}

#[test]
fn same_bot_new_session_recalls_manual_memory_without_other_history() {
    let (db, bot, c1, model) = setup();
    let item = add(&db, &bot, "用户喜欢无糖咖啡");
    let (a, _, _, _) = db
        .start_turn(&c1, &model, "这个会话独有的全文秘密")
        .unwrap();
    db.finish(&a, "收到", "complete", None).unwrap();
    let c2 = db.new_bot_conversation(&bot, Some(&model)).unwrap();
    let prepared = ContextAssembler::assemble(
        db.context_input(&c2.id, &model, "咖啡偏好是什么？")
            .unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(
        prepared.notice.memory_count, 1,
        "new session must recall relevant manual memory"
    );
    let wire = serde_json::to_string(prepared.messages()).unwrap();
    assert!(wire.contains(&item.content));
    assert!(!wire.contains("全文秘密"));
    let hino = db.new_conversation(Some(&model)).unwrap();
    let p = ContextAssembler::assemble(
        db.context_input(&hino.id, &model, "咖啡偏好是什么？")
            .unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(p.notice.memory_count, 0);
}

#[test]
fn conversational_filler_does_not_outrank_an_exact_topic_or_supply_missing_details() {
    let (db, bot, c, m) = setup();
    let store = db.memory_store();
    let scope = store.scope(&bot).unwrap();
    let mut d = MemoryDraft::fact("用户通勤地铁改为骑自行车", vec![]);
    d.topic_key = Some("通勤地铁".into());
    let r = store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: d,
            },
        )
        .unwrap();
    let mut d = MemoryDraft::fact("讨论过茶馆聊天的计划", vec![]);
    d.kind = MemoryKind::Episode;
    d.epistemic = Epistemic::Plan;
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: d,
            },
        )
        .unwrap();
    add(&db, &bot, "平时使用铅笔做速写");
    add(&db, &bot, "周末做巧克力蛋糕");
    let p = ContextAssembler::assemble(
        db.context_input(&c, &m, "在另一段聊天会话中问：通勤地铁的记录有哪些？")
            .unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(p.notice.memory_details[0].id, r.affected_ids[0]);
    add(&db, &bot, "用户喜欢无糖咖啡");
    for q in [
        "月球露营使用的帐篷品牌",
        "生日派对蛋糕的精确重量",
        "昨天举行咖啡馆婚礼新娘穿着哪种礼服",
    ] {
        assert!(
            MemoryRetriever::search(&store, &scope, q, 10)
                .unwrap()
                .items
                .is_empty(),
            "{q}"
        );
    }
}

#[test]
fn current_topic_uses_authoritative_new_state_even_when_only_old_body_matches() {
    let (db, bot, _, _) = setup();
    let s = db.memory_store();
    let scope = s.scope(&bot).unwrap();
    let mut old = MemoryDraft::fact("星河项目正在开发", vec![]);
    old.topic_key = Some("星河项目".into());
    old.valid_from = Some("2025-01-01T00:00:00Z".into());
    let before = s
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: old,
            },
        )
        .unwrap()
        .affected_ids[0]
        .clone();
    let mut new = MemoryDraft::fact("现已暂停", vec![]);
    new.topic_key = Some("星河项目".into());
    new.valid_from = Some("2026-01-01T00:00:00Z".into());
    let after = s
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: new,
            },
        )
        .unwrap()
        .affected_ids[0]
        .clone();
    let r = MemoryRetriever::search(&s, &scope, "星河项目进展", 10).unwrap();
    assert_eq!(r.items.len(), 1);
    assert_eq!(r.items[0].memory.id, after);
    assert!(r.items.iter().all(|i| i.memory.id != before));
    let c = db.new_bot_conversation(&bot, None).unwrap();
    // Topic is required evidence when the new body intentionally omits it.
    let model = db.providers().unwrap()[0].models[0].id.clone();
    let p = ContextAssembler::assemble(
        db.context_input(&c.id, &model, "当前星河项目进展").unwrap(),
        None,
    )
    .unwrap();
    assert!(p
        .messages()
        .iter()
        .any(|m| m.content.starts_with("Reference data only")
            && m.content.contains("星河项目")
            && m.content.contains("现已暂停")));
}

#[test]
fn source_metadata_changed_after_assembly_is_rechecked_before_send() {
    let (db, bot, c, m) = setup();
    let (a, _, _, _) = db.start_turn(&c, &m, "喜欢桂花茶").unwrap();
    db.finish(&a, "收到", "complete", None).unwrap();
    let user = db
        .messages(&c, None)
        .unwrap()
        .into_iter()
        .find(|x| x.role == "user")
        .unwrap();
    let s = db.memory_store();
    let scope = s.scope(&bot).unwrap();
    let source_at = user.created_at.clone();
    let source_id = user.id.clone();
    s.apply_user_mutation(
        &scope,
        UserMutation::Add {
            operation_id: id(),
            draft: MemoryDraft::fact(
                "喜欢桂花茶",
                vec![SourceInput::Message {
                    message_id: user.id,
                    support: SupportKind::Full,
                }],
            ),
        },
    )
    .unwrap();
    let c2 = db.new_bot_conversation(&bot, Some(&m)).unwrap();
    let p =
        ContextAssembler::assemble(db.context_input(&c2.id, &m, "桂花茶").unwrap(), None).unwrap();
    assert_eq!(p.notice.memory_count, 1);
    let reference = p
        .messages()
        .iter()
        .find(|w| w.content.starts_with("Reference data only"))
        .unwrap();
    let value: serde_json::Value =
        serde_json::from_str(reference.content.split_once('\n').unwrap().1).unwrap();
    assert!(value["source"]
        .as_array()
        .unwrap()
        .iter()
        .any(|source| source[0] == format!("message:{source_id}") && source[1] == source_at));
    db.delete_conversation(&c).unwrap();
    assert!(
        db.validate_context(&p).is_err(),
        "retained source must be reassembled with truthful metadata"
    );
}

#[test]
fn index_coverage_changes_invalidate_search_pagination() {
    let (db, bot, _, _) = setup();
    for i in 0..256 {
        add(&db, &bot, &format!("coffee record {i}"));
    }
    let s = db.memory_store();
    let scope = s.scope(&bot).unwrap();
    let first = s.list(&scope, "咖啡", None, 20).unwrap();
    assert!(first.index_pending);
    assert!(
        matches!(
            s.list(&scope, "咖啡", first.next.as_ref(), 20),
            Err(MemoryError::Conflict)
        ),
        "index coverage must not silently change a pagination snapshot"
    );
    let mut page = s.list(&scope, "咖啡", None, 20).unwrap();
    assert!(!page.index_pending);
    let mut seen = std::collections::HashSet::new();
    loop {
        for i in page.items {
            assert!(seen.insert(i.id));
        }
        let Some(cursor) = page.next else {
            break;
        };
        page = s.list(&scope, "咖啡", Some(&cursor), 20).unwrap();
    }
    assert_eq!(seen.len(), 256);
}

#[test]
fn chinese_search_correction_deletion_and_rebuild_use_authoritative_rows() {
    let (db, bot, _, _) = setup();
    let item = add(&db, &bot, "喜欢无糖咖啡");
    let store = db.memory_store();
    let scope = store.scope(&bot).unwrap();
    assert_eq!(store.list(&scope, "咖啡", None, 20).unwrap().items.len(), 1);
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Correct {
                operation_id: id(),
                target: item.reference(),
                content: "喜欢茉莉花茶".into(),
            },
        )
        .unwrap();
    assert!(store
        .list(&scope, "咖啡", None, 20)
        .unwrap()
        .items
        .is_empty());
    let corrected = store.inspect(&scope, &item.id).unwrap();
    assert!(corrected.manual_lock);
    assert!(store
        .sources(&scope, &item.id)
        .unwrap()
        .iter()
        .all(|s| s.source_kind == "manual"));
    assert_eq!(
        MemoryRetriever::search(&store, &scope, "花茶", 10)
            .unwrap()
            .items
            .len(),
        1
    );
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Delete {
                operation_id: id(),
                target: corrected.reference(),
            },
        )
        .unwrap();
    store.rebuild_memory_index(&scope).unwrap();
    assert!(MemoryRetriever::search(&store, &scope, "花茶", 10)
        .unwrap()
        .items
        .is_empty());
    assert!(store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: MemoryDraft::fact("喜欢无糖咖啡", vec![])
            }
        )
        .is_err());
}

#[test]
fn pagination_is_bounded_and_stale_cursor_cannot_hide_new_mutations() {
    let (db, bot, _, _) = setup();
    for i in 0..24 {
        add(&db, &bot, &format!("项目记录{i}"));
    }
    let store = db.memory_store();
    let scope = store.scope(&bot).unwrap();
    let first = store.list(&scope, "", None, 20).unwrap();
    assert_eq!(first.items.len(), 20);
    let cursor = first.next.unwrap();
    assert_eq!(
        store
            .list(&scope, "", Some(&cursor), 20)
            .unwrap()
            .items
            .len(),
        4
    );
    add(&db, &bot, "新的项目记录");
    assert!(matches!(
        store.list(&scope, "", Some(&cursor), 20),
        Err(MemoryError::Conflict)
    ));
    assert!(store.list(&scope, "", None, 51).is_err());
    for q in ["\" OR *", "茶", "", "-NEAR()", "喝茶🙂"] {
        store.list(&scope, q, None, 20).unwrap();
    }
}

#[test]
fn no_evidence_hypothesis_and_expired_state_are_not_injected() {
    let (db, bot, _, model) = setup();
    add(&db, &bot, "喜欢无糖咖啡");
    let store = db.memory_store();
    let scope = store.scope(&bot).unwrap();
    let mut d = MemoryDraft::fact("假设我们一起去了火星", vec![]);
    d.epistemic = Epistemic::Hypothetical;
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: d,
            },
        )
        .unwrap();
    let mut d = MemoryDraft::fact("项目当前暂停", vec![]);
    d.valid_to = Some("2025-01-01T00:00:00Z".into());
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: d,
            },
        )
        .unwrap();
    let mut episode = MemoryDraft::fact("讨论过成都茶馆聊天的计划，尚未成行", vec![]);
    episode.kind = MemoryKind::Episode;
    episode.epistemic = Epistemic::Plan;
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft: episode,
            },
        )
        .unwrap();
    for q in [
        "火星旅行",
        "项目当前状态",
        "南极探险",
        "咖啡价格是多少",
        "那次咖啡馆婚礼我们几点到",
        "南极探险当天的船名",
    ] {
        let c = db.new_bot_conversation(&bot, Some(&model)).unwrap();
        let p =
            ContextAssembler::assemble(db.context_input(&c.id, &model, q).unwrap(), None).unwrap();
        assert_eq!(p.notice.memory_count, 0, "{q}");
    }
}

#[test]
fn correction_preserves_topic_and_cannot_be_automatically_overwritten() {
    let (db, bot, c, m) = setup();
    let store = db.memory_store();
    let scope = store.scope(&bot).unwrap();
    let mut draft = MemoryDraft::fact("星河项目正在开发", vec![]);
    draft.topic_key = Some("星河项目".into());
    let r = store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft,
            },
        )
        .unwrap();
    let item = store.inspect(&scope, &r.affected_ids[0]).unwrap();
    let (a, _, _, _) = db.start_turn(&c, &m, "星河项目正在开发").unwrap();
    db.finish(&a, "收到", "complete", None).unwrap();
    let user = db
        .messages(&c, None)
        .unwrap()
        .into_iter()
        .find(|x| x.role == "user")
        .unwrap();
    let plan = store
        .validate_insert(
            &scope,
            MemoryDraft::fact(
                "自动候选",
                vec![SourceInput::Message {
                    message_id: user.id,
                    support: SupportKind::Full,
                }],
            ),
        )
        .unwrap();
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Correct {
                operation_id: id(),
                target: item.reference(),
                content: "星河项目已暂停".into(),
            },
        )
        .unwrap();
    assert!(store.commit(plan.expected_versions(), plan).is_err());
    let corrected = store.inspect(&scope, &item.id).unwrap();
    assert!(corrected.manual_lock);
    assert_eq!(corrected.topic_key.as_deref(), Some("星河项目"));
    assert_eq!(corrected.content, "星河项目已暂停");
    let c2 = db.new_bot_conversation(&bot, Some(&m)).unwrap();
    let (a, _, _, _) = db
        .start_turn(&c2.id, &m, "另一个自动来源声称星河项目已经完成")
        .unwrap();
    db.finish(&a, "收到", "complete", None).unwrap();
    let user = db
        .messages(&c2.id, None)
        .unwrap()
        .into_iter()
        .find(|x| x.role == "user")
        .unwrap();
    let mut candidate = MemoryDraft::fact(
        "星河项目已经完成",
        vec![SourceInput::Message {
            message_id: user.id,
            support: SupportKind::Full,
        }],
    );
    candidate.topic_key = Some("星河项目".into());
    candidate.valid_from = Some("2026-10-01T00:00:00Z".into());
    let plan = store.validate_insert(&scope, candidate).unwrap();
    store.commit(plan.expected_versions(), plan).unwrap();
    let recalled = MemoryRetriever::search(&store, &scope, "星河项目进展", 10).unwrap();
    assert!(recalled.items.iter().any(|i| i.memory.id == item.id));
    assert!(
        recalled.items.iter().all(|i| i.memory.origin == "manual"),
        "automatic candidate must not displace a locked fact of the same topic"
    );
}

#[test]
fn evidence_payload_is_bounded_and_stale_context_is_rejected_after_delete() {
    let (db, bot, c, model) = setup();
    let item = add(&db, &bot, "喜欢清淡的茉莉花茶");
    let prepared = ContextAssembler::assemble(
        db.context_input(&c, &model, "花茶偏好是什么").unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(prepared.notice.memory_count, 1);
    assert!(prepared
        .messages()
        .iter()
        .any(|m| m.content.contains("Reference data only")));
    let store = db.memory_store();
    let scope = store.scope(&bot).unwrap();
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Delete {
                operation_id: id(),
                target: item.reference(),
            },
        )
        .unwrap();
    assert!(db.validate_context(&prepared).is_err());
    add(&db, &bot, &format!("花茶：{}", "超长材料".repeat(600)));
    let p =
        ContextAssembler::assemble(db.context_input(&c, &model, "花茶").unwrap(), None).unwrap();
    assert_eq!(p.notice.memory_count, 0);
    assert!(p.notice.reasons.iter().any(|r| r.contains("预算")));
}

#[test]
fn pending_privacy_cannot_be_bypassed_by_a_search_and_bot_rename_keeps_identity() {
    let (db, bot, _, _) = setup();
    let item = add(&db, &bot, "咖啡偏好为无糖");
    db.save_bot(BotInput {
        id: Some(bot.clone()),
        name: "新名字".into(),
        persona: "温和".into(),
        avatar: AvatarChange::Keep,
    })
    .unwrap();
    let store = db.memory_store();
    let scope = store.scope(&bot).unwrap();
    assert_eq!(
        MemoryRetriever::search(&store, &scope, "咖啡", 10)
            .unwrap()
            .items[0]
            .memory
            .id,
        item.id
    );
    store
        .begin_privacy(&scope, "hold", vec![item.reference().into()], false)
        .unwrap();
    assert!(MemoryRetriever::search(&store, &scope, "咖啡", 10)
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        store.list(&scope, "咖啡", None, 20).unwrap().items.len(),
        1,
        "local management is distinct from AI use"
    );
}

#[test]
fn event_deduplication_preserves_occurrence_and_repeat_suppression_is_limited() {
    let (db, bot, c, m) = setup();
    let store = db.memory_store();
    let scope = store.scope(&bot).unwrap();
    for day in ["2025-01-01T00:00:00Z", "2025-02-01T00:00:00Z"] {
        let mut d = MemoryDraft::fact("一起看过海边日出", vec![]);
        d.kind = MemoryKind::Episode;
        d.occurred_start = Some(day.into());
        store
            .apply_user_mutation(
                &scope,
                UserMutation::Add {
                    operation_id: id(),
                    draft: d,
                },
            )
            .unwrap();
    }
    assert_eq!(
        MemoryRetriever::search(&store, &scope, "海边日出", 10)
            .unwrap()
            .items
            .len(),
        2
    );
    let item = add(&db, &bot, "喜欢无糖咖啡");
    let p = ContextAssembler::assemble(db.context_input(&c, &m, "今天想喝咖啡").unwrap(), None)
        .unwrap();
    assert_eq!(p.notice.memory_count, 1);
    let (a, _) = db.commit_context(&p, "mock").unwrap();
    db.finish(&a, "收到", "complete", None).unwrap();
    let next =
        ContextAssembler::assemble(db.context_input(&c, &m, "又想喝咖啡").unwrap(), None).unwrap();
    assert_eq!(next.notice.memory_count, 0);
    let explicit =
        ContextAssembler::assemble(db.context_input(&c, &m, "记得咖啡偏好吗").unwrap(), None)
            .unwrap();
    assert_eq!(explicit.notice.memory_details[0].id, item.id);
}

#[test]
fn schema3_upgrade_preserves_memory_and_rebuilds_only_derivatives_with_rollback() {
    use rusqlite::Connection;
    for conflict in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic-v3.sqlite");
        let c = Connection::open(&path).unwrap();
        c.execute_batch(include_str!("../migrations/001_initial.sql"))
            .unwrap();
        c.execute_batch(include_str!("../migrations/002_bots.sql"))
            .unwrap();
        c.execute_batch(include_str!("../migrations/003_memory.sql"))
            .unwrap();
        c.pragma_update(None, "user_version", 3).unwrap();
        c.execute_batch("INSERT INTO memory_items(id,bot_id,kind,content,epistemic,content_fingerprint,created_at,updated_at,created_revision,origin,manual_lock,algorithm_version) VALUES('old-memory','hino','fact','喜欢桂花茶','asserted','synthetic','2025-01-01T00:00:00Z','2025-01-01T00:00:00Z',1,'manual',1,'manual-v1'); INSERT INTO memory_sources(bot_id,memory_id,source_kind,source_ref,source_time,support_kind) VALUES('hino','old-memory','manual','original-manual-source','2025-01-01T00:00:00Z','full'); INSERT INTO providers VALUES('opaque','synthetic','http://127.0.0.1:9/v1',X'00FF1122');").unwrap();
        if conflict {
            c.execute("CREATE TABLE memory_fts(conflict TEXT)", [])
                .unwrap();
        }
        drop(c);
        let result = Db::open(&path);
        if conflict {
            assert!(result.is_err());
            let c = Connection::open(&path).unwrap();
            assert_eq!(
                c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                    .unwrap(),
                3
            );
            assert_eq!(
                c.query_row("SELECT content FROM memory_items", [], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                "喜欢桂花茶"
            );
        } else {
            let db = result.unwrap();
            let store = db.memory_store();
            let scope = store.scope("hino").unwrap();
            assert_eq!(
                store.inspect(&scope, "old-memory").unwrap().content,
                "喜欢桂花茶"
            );
            assert_eq!(
                store.sources(&scope, "old-memory").unwrap()[0].source_ref,
                "original-manual-source"
            );
            let baseline = store.read_version_at(&scope, "old-memory", &TemporalRead::default())
                .unwrap().unwrap();
            let old_time = chrono::DateTime::parse_from_rfc3339("2025-01-01T00:00:00Z").unwrap();
            assert_eq!(baseline.reason, RevisionReason::LegacySnapshot);
            assert_eq!(baseline.memory.created_at, "2025-01-01T00:00:00Z");
            assert!(baseline.known_from_us > old_time.timestamp_micros());
            assert!(store.read_version_at(&scope, "old-memory", &TemporalRead {
                known_at_us: Some(old_time.timestamp_micros()),
                effective_at: None,
            }).unwrap().is_none());
            assert_eq!(
                MemoryRetriever::search(&store, &scope, "桂花茶", 10)
                    .unwrap()
                    .items
                    .len(),
                1
            );
            let c = Connection::open(&path).unwrap();
            assert_eq!(
                c.query_row(
                    "SELECT hex(key_blob) FROM providers WHERE id='opaque'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                "00FF1122"
            );
            assert_eq!(
                c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                    .unwrap(),
                26
            );
        }
        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .contains("v3-backup")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        let backup = Connection::open(&backups[0]).unwrap();
        assert_eq!(
            backup
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert_eq!(
            backup
                .query_row("SELECT content FROM memory_items", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "喜欢桂花茶"
        );
    }
}
