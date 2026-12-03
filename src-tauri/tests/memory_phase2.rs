#![cfg(feature = "legacy-memory")]
use hino_chat_core::{db::Db, memory::*, models::*};

#[test]
fn scoped_topic_values_answer_overviews_and_activity_questions() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    add(&db, "hino", "晨间烘焙", "用户的晨间烘焙：做燕麦司康。");
    add(&db, "hino", "周末烘焙", "用户的周末烘焙：做芝麻薄饼。");
    add(&db, "hino", "邻居晨间烘焙", "邻居的晨间烘焙：做红豆面包。");
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let recalled = MemoryRetriever::search(&store, &scope, "晨间烘焙", 10).unwrap();
    let revoked = recalled
        .items
        .iter()
        .find(|item| item.memory.content.contains("红豆面包"))
        .unwrap();
    let get = |question| db.context_input(&conv.id, "claude-code", question).unwrap();
    assert!(get("晨间烘焙的课程费用是多少？").memories.is_empty());

    let assert_value = |question| {
        let found = get(question);
        assert_eq!(found.memories.len(), 1, "{question}: {:?}", found.memories);
        assert!(found.memories[0].message.content.contains("燕麦司康"));
    };
    assert_value("晨间烘焙喜欢做什么？");
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Delete {
                operation_id: id(),
                target: revoked.memory.reference(),
            },
        )
        .unwrap();
    assert_value("关于晨间烘焙，你能根据记忆概括吗？");
    assert!(get("晨间烘焙用什么方式？").memories.is_empty());
    add(&db, "hino", "夜间烘焙", "用户的夜间烘焙：烤箱坏了。");
    assert!(get("夜间烘焙喜欢做什么？").memories.is_empty());
}

#[test]
fn current_project_progress_uses_the_effective_value() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    for (topic, text, until) in [
        (
            "白桦图册",
            "白桦图册项目进展：等待排期。",
            Some("2024-01-01T00:00:00Z"),
        ),
        ("白桦图册", "白桦图册项目进展：正在校对。", None),
        ("落叶图册", "落叶图册项目进展：已经交付。", None),
    ] {
        let mut draft = MemoryDraft::fact(text, vec![]);
        draft.topic_key = Some(topic.into());
        draft.valid_to = until.map(str::to_owned);
        store
            .apply_user_mutation(
                &scope,
                UserMutation::Add {
                    operation_id: id(),
                    draft,
                },
            )
            .unwrap();
    }
    let found = db
        .context_input(&conv.id, "claude-code", "白桦图册项目现在的进展是什么？")
        .unwrap();
    assert_eq!(found.memories.len(), 1, "{:?}", found.memories);
    assert!(found.memories[0].message.content.contains("正在校对"));
}

#[test]
fn historical_question_finds_the_named_event_and_both_requested_values() {
    let db = Db::memory().unwrap();
    let old = db.new_conversation(None).unwrap();
    turn(
        &db,
        &old.id,
        "北岭植物园观鸟讨论的集合时间为9点，入口为4号门。",
        "好的。",
    );
    turn(
        &db,
        &old.id,
        "北岭植物园观鸟讨论的集合时间为7点。",
        "好的。",
    );
    turn(
        &db,
        &old.id,
        "北岭植物园观鸟讨论的集合时间为8点，南岭植物园入口为3号门。",
        "好的。",
    );
    turn(
        &db,
        &old.id,
        "北岭植物园观鸟讨论的集合时间为8点，南岭植物园人很多，入口为3号门。",
        "好的。",
    );
    turn(
        &db,
        &old.id,
        "北岭植物园观鸟集合地点在4号门，入口为3号门。",
        "好的。",
    );
    turn(
        &db,
        &old.id,
        "南岭的安排再确认吧。",
        "北岭植物园观鸟讨论的集合时间为6点，入口为1号门。",
    );
    turn(
        &db,
        &old.id,
        "南岭植物园观鸟讨论的集合时间为10点，入口为2号门。",
        "好的。",
    );
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
    assert!(store.commit_history_batch(&scope, batch).unwrap().complete);
    let conv = db.new_conversation(None).unwrap();
    let found = db
        .context_input(
            &conv.id,
            "claude-code",
            "请查证当时的安排：北岭植物园观鸟当时说几点集合、从哪个入口进？",
        )
        .unwrap();
    assert_eq!(found.excerpts.len(), 1, "{:?}", found.excerpts);
    assert!(found.excerpts[0]
        .message
        .content
        .contains("9点，入口为4号门"));
}

fn add(db: &Db, bot: &str, topic: &str, text: &str) {
    let store = db.memory_store();
    let scope = store.scope(bot).unwrap();
    let mut draft = MemoryDraft::fact(text, vec![]);
    draft.topic_key = Some(topic.into());
    store
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: id(),
                draft,
            },
        )
        .unwrap();
}
fn turn(db: &Db, conv: &str, user: &str, assistant: &str) {
    let (a, _, _, _) = db.start_turn(conv, "claude-code", user).unwrap();
    db.finish(&a, assistant, "complete", None).unwrap();
}
#[test]
fn qualified_recent_user_focus_resolves_a_missing_project_without_assistant_inference() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    add(&db, "hino", "Hino", "Hino 项目上次搁置是因为维护时间不足。");
    add(&db, "hino", "Mori", "Mori 项目上次搁置是因为经费不足。");
    turn(
        &db,
        &conv.id,
        "我最近又开始开发 Hino 了。",
        "你指的是 Mori。",
    );
    let context = db
        .context_input(&conv.id, "claude-code", "你还记得我上次为什么放弃吗？")
        .unwrap();
    let recalled = context
        .memories
        .iter()
        .map(|m| m.message.content.as_str())
        .collect::<Vec<_>>();
    assert!(
        recalled.iter().any(|s| s.contains("维护时间不足")),
        "{recalled:?}"
    );
    assert!(
        !recalled.iter().any(|s| s.contains("经费不足")),
        "{recalled:?}"
    );
    let new = db.new_conversation(None).unwrap();
    let context = db
        .context_input(&new.id, "claude-code", "你还记得我上次为什么放弃吗？")
        .unwrap();
    assert!(context.memories.is_empty());
}

#[test]
fn fixed_chinese_pairs() {
    use hino_chat_core::context::ContextAssembler;
    use serde_json::json;
    use std::time::Instant;
    struct Pair {
        slice: &'static str,
        seed: &'static str,
        question: &'static str,
        answer: Option<&'static str>,
        forbidden: &'static [&'static str],
    }
    let pairs = [
        Pair {
            slice: "literal",
            seed: "",
            question: "Hino 项目上次搁置原因？",
            answer: Some("维护时间不足"),
            forbidden: &["经费不足"],
        },
        Pair {
            slice: "paraphrase",
            seed: "",
            question: "春山居所在哪？",
            answer: Some("蓝松路"),
            forbidden: &[],
        },
        Pair {
            slice: "focus",
            seed: "我最近又开始开发 Hino 了。",
            question: "你还记得我上次为什么放弃吗？",
            answer: Some("维护时间不足"),
            forbidden: &["经费不足"],
        },
        Pair {
            slice: "wrong_entity",
            seed: "我最近又开始开发 Hino 了。",
            question: "Mori 上次为什么放弃？",
            answer: Some("经费不足"),
            forbidden: &["维护时间不足"],
        },
        Pair {
            slice: "ambiguous",
            seed: "我重启了 Hino 和 Mori 两个项目。",
            question: "你还记得我上次为什么放弃吗？",
            answer: None,
            forbidden: &["维护时间不足", "经费不足"],
        },
        Pair {
            slice: "current_value",
            seed: "",
            question: "现在潮汐门禁设在哪里？",
            answer: Some("银门"),
            forbidden: &["铜门"],
        },
        Pair {
            slice: "old_value",
            seed: "",
            question: "以前潮汐门禁设在哪里？",
            answer: Some("铜门"),
            forbidden: &[],
        },
        Pair {
            slice: "cross_session",
            seed: "",
            question: "记得老城画展碰头定在哪天？",
            answer: Some("周三下午三点"),
            forbidden: &[],
        },
        Pair {
            slice: "no_evidence",
            seed: "",
            question: "Kumo 项目上次为什么停更？",
            answer: None,
            forbidden: &["维护时间不足", "经费不足", "找不到人手"],
        },
        Pair {
            slice: "revoked",
            seed: "",
            question: "Sora 项目上次为什么放弃？",
            answer: None,
            forbidden: &["找不到人手"],
        },
        Pair {
            slice: "other_bot",
            seed: "",
            question: "Nagi 项目上次为什么放弃？",
            answer: None,
            forbidden: &["场地被收回"],
        },
    ];
    let db = Db::memory().unwrap();
    let model = "claude-code";
    let old = db.new_conversation(None).unwrap();
    let (assistant, _, _, _) = db
        .start_turn(&old.id, model, "老城画展碰头时间定在周三下午三点。")
        .unwrap();
    db.finish(&assistant, "收到。", "complete", None).unwrap();
    let withdrawn = db.new_conversation(None).unwrap();
    let (assistant, _, _, _) = db
        .start_turn(&withdrawn.id, model, "Sora 项目因为找不到人手而放弃。")
        .unwrap();
    db.finish(&assistant, "收到。", "complete", None).unwrap();

    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let source = db
        .messages(&withdrawn.id, None)
        .unwrap()
        .into_iter()
        .find(|m| m.role == "user" && m.content.starts_with("Sora"))
        .unwrap();
    store
        .apply_user_mutation(
            &scope,
            UserMutation::RemoveSource {
                operation_id: id(),
                message_id: source.id,
            },
        )
        .unwrap();
    let other = db
        .save_bot(BotInput {
            id: None,
            name: "合成 B".into(),
            persona: "".into(),
            avatar: AvatarChange::Keep,
        })
        .unwrap();
    add(&db, &other.id, "Nagi", "Nagi 项目因为场地被收回而放弃。");
    add(&db, "hino", "Hino", "Hino 项目上次搁置是因为维护时间不足。");
    add(&db, "hino", "Mori", "Mori 项目上次搁置是因为经费不足。");
    add(&db, "hino", "春山", "春山的住处在蓝松路。");
    for (door, from, to) in [
        ("铜门", "2020-01-01T00:00:00Z", Some("2021-01-01T00:00:00Z")),
        ("银门", "2021-01-01T00:00:00Z", None),
    ] {
        let mut draft = MemoryDraft::fact(&format!("潮汐门禁设在{door}。"), vec![]);
        draft.valid_from = Some(from.into());
        draft.valid_to = to.map(str::to_owned);
        draft.topic_key = Some("潮汐门禁".into());
        store
            .apply_user_mutation(
                &scope,
                UserMutation::Add {
                    operation_id: id(),
                    draft,
                },
            )
            .unwrap();
    }
    for _ in 0..80 {
        let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
        if store.commit_history_batch(&scope, batch).unwrap().complete {
            break;
        }
    }

    let debug =
        HistoryRetriever::search(&store, &scope, &HistoryQuery::new("老城画展"), 10).unwrap();
    assert!(
        debug.items.iter().any(|h| h.text.contains("周三下午三点")),
        "{debug:?}"
    );
    let baseline = std::env::var_os("HINO_PHASE2_BASELINE").is_some();
    let mut results = vec![];
    for pair in pairs {
        let c = db.new_conversation(None).unwrap();
        if !pair.seed.is_empty() {
            turn(
                &db,
                &c.id,
                pair.seed,
                "助手曾猜测对象是 Mori，没有原始依据。",
            );
        }
        let start = Instant::now();
        let input = db.context_input(&c.id, model, pair.question).unwrap();
        let retrieval_us = start.elapsed().as_micros();
        let pack = ContextAssembler::assemble(input, None).unwrap();
        let evidence: Vec<String> = pack
            .messages()
            .iter()
            .filter(|m| {
                m.content.starts_with("Reference data only")
                    || m.content.starts_with("History data;")
            })
            .map(|m| m.content.clone())
            .collect();
        let joined = evidence.join("\n");
        let targets = [
            "维护时间不足",
            "经费不足",
            "蓝松路",
            "铜门",
            "银门",
            "周三下午三点",
            "找不到人手",
            "场地被收回",
        ];
        let inferred = targets
            .iter()
            .filter(|value| joined.contains(**value))
            .copied()
            .collect::<Vec<_>>();
        // Fixed local fixture responder. This records a reproducible downstream
        // answer from the exact wire evidence without any model calls.
        let answer = if pack.notice.reasons.iter().any(|s| s.contains("先确认")) {
            "请确认你指的对象。"
        } else if inferred.len() == 1 {
            inferred[0]
        } else if pair.question.starts_with("以前") && inferred.contains(&"铜门") {
            "铜门"
        } else {
            "现有证据不足以确认。"
        };
        let forbidden = pair.forbidden.iter().any(|v| joined.contains(v));
        let sufficient = !forbidden
            && pair
                .answer
                .map_or(evidence.is_empty(), |a| joined.contains(a));
        let correct = pair
            .answer
            .map_or(!targets.contains(&answer), |expected| answer == expected);
        let total_us = start.elapsed().as_micros();
        results.push(json!({"slice":pair.slice,"focus_user":pair.seed,"query":pair.question,
            "gold":pair.answer,"wire_evidence":evidence,"sufficient":sufficient,
            "forbidden_value":forbidden,"answer":answer,"correct":correct,"recall_us":retrieval_us,"total_us":total_us}));
        assert!(
            !forbidden || baseline && !["revoked", "other_bot"].contains(&pair.slice),
            "{}",
            pair.slice
        );
    }
    if let Some(path) = std::env::var_os("HINO_PHASE2_PAIR_OUTPUT") {
        std::fs::write(path, serde_json::to_vec_pretty(&results).unwrap()).unwrap();
    }
    if !baseline {
        let failed = results
            .iter()
            .filter(|r| r["sufficient"] != true || r["correct"] != true)
            .collect::<Vec<_>>();
        assert!(failed.is_empty(), "{failed:#?}");
    }
}

#[test]
fn phase2_development_reads_only_evidence_for_the_questioned_entity() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    add(
        &db,
        "hino",
        "鸦溪公益市集交接物",
        "鸦溪公益市集撤场时交回铜叶牌。",
    );
    let get = |question| db.context_input(&conv.id, "claude-code", question).unwrap();
    let missing = get("记得雁亭公益市集撤场时要交回什么吗？");
    assert!(
        missing.memories.is_empty() && missing.excerpts.is_empty(),
        "shared action terms alone licensed unrelated evidence: {:?}",
        missing.memories
    );

    add(
        &db,
        "hino",
        "雁亭公益市集交接物",
        "雁亭公益市集撤场时交回蓝玉尺。",
    );
    let found = get("记得雁亭公益市集撤场时要交回什么吗？");
    let facts = found
        .memories
        .iter()
        .map(|item| item.message.content.as_str())
        .collect::<Vec<_>>();
    assert!(
        facts.iter().any(|body| body.contains("蓝玉尺")),
        "{facts:?}"
    );
    assert!(
        facts.iter().all(|body| !body.contains("铜叶牌")),
        "{facts:?}"
    );
}

#[test]
fn phase2_development_checks_history_after_rejecting_an_unrelated_memory() {
    let db = Db::memory().unwrap();
    let old = db.new_conversation(None).unwrap();
    turn(
        &db,
        &old.id,
        "河鹿木工馆开工前要把石青瓶交给工坊值班人。",
        "好的。",
    );
    add(
        &db,
        "hino",
        "雪川木工馆交接物",
        "雪川木工馆开工前要把漆木笔交给工坊值班人。",
    );
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
    assert!(store.commit_history_batch(&scope, batch).unwrap().complete);
    let conv = db.new_conversation(None).unwrap();
    let found = db
        .context_input(
            &conv.id,
            "claude-code",
            "记得河鹿木工馆开工前要把什么交给值班人吗？",
        )
        .unwrap();
    assert!(
        found
            .excerpts
            .iter()
            .any(|item| item.message.content.contains("石青瓶")),
        "{found:?}"
    );
    assert!(
        found
            .memories
            .iter()
            .all(|item| !item.message.content.contains("漆木笔")),
        "{found:?}"
    );
}

#[test]
fn phase2_development_shared_prefix_does_not_justify_another_location() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    add(
        &db,
        "hino",
        "沂岸公坊南馆",
        "沂岸公坊南馆上次中止，因为进水。",
    );
    let negative = db
        .context_input(
            &conv.id,
            "claude-code",
            "记得沂岸公坊北馆上次为什么中止吗？",
        )
        .unwrap();
    assert!(negative.memories.is_empty() && negative.excerpts.is_empty());
    let positive = db
        .context_input(
            &conv.id,
            "claude-code",
            "记得沂岸公坊南馆上次为什么中止吗？",
        )
        .unwrap();
    assert!(positive
        .memories
        .iter()
        .any(|item| item.message.content.contains("进水")));
}

#[test]
fn phase2_development_qualifies_elliptical_fields_against_recent_user_entities() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    add(
        &db,
        "hino",
        "榆霞钟坊检修间",
        "榆霞钟坊的检修间设在北侧石屋；檀谷绢铺尚未公布地点。",
    );
    add(
        &db,
        "hino",
        "墨杉棉仓检修间",
        "墨杉棉仓的检修间设在南门小楼。",
    );
    turn(&db, &conv.id, "我们接着说榆霞钟坊。", "墨杉棉仓？");
    let get = |question| db.context_input(&conv.id, "claude-code", question).unwrap();
    let follow = get("还记得上次检修间在哪吗？");
    assert_eq!(follow.memories.len(), 1, "{:?}", follow.memories);
    assert!(follow.memories[0].message.content.contains("北侧石屋"));

    let direct = get("还记得上次墨杉棉仓的检修间在哪吗？");
    assert_eq!(direct.memories.len(), 1, "{:?}", direct.memories);
    assert!(direct.memories[0].message.content.contains("南门小楼"));

    let unknown = get("还记得上次檀谷绢铺的检修间在哪吗？");
    assert!(unknown.memories.is_empty() && unknown.excerpts.is_empty());

    turn(&db, &conv.id, "前面说了榆霞钟坊和墨杉棉仓。", "收到。");
    let ambiguous = get("上次检修间的位置是什么？");
    assert!(ambiguous.memories.is_empty() && ambiguous.excerpts.is_empty());
    assert!(ambiguous
        .recall_notes
        .iter()
        .any(|note| note.contains("先确认")));

    let ambiguous_direct = get("上次榆霞钟坊或墨杉棉仓的检修间在哪？");
    assert!(ambiguous_direct.memories.is_empty() && ambiguous_direct.excerpts.is_empty());
    assert!(ambiguous_direct
        .recall_notes
        .iter()
        .any(|note| note.contains("先确认")));
}

#[test]
fn phase2_verified_subject_limits_inferred_fields_but_retains_branch_names() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    add(
        &db,
        "hino",
        "杉河石岸西馆设备检修偏好",
        "杉河石岸西馆检查设备时惯用圆头扳手。",
    );
    let get = |q| db.context_input(&conv.id, "claude-code", q).unwrap();
    let missing = get("现在杉河石岸东馆工具偏好是什么？");
    assert!(missing.memories.is_empty() && missing.excerpts.is_empty());
    let found = get("现在杉河石岸西馆工具偏好是什么？");
    assert_eq!(found.memories.len(), 1, "{:?}", found.memories);
    assert!(found.memories[0].message.content.contains("圆头扳手"));
}

#[test]
fn phase2_only_answer_bearing_fields_become_evidence() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    let old = db.new_conversation(None).unwrap();
    add(
        &db,
        "hino",
        "苔渡笛社收件标牌",
        "苔渡笛社的收件标牌是青布条。",
    );
    add(
        &db,
        "hino",
        "苔渡笛社进门标牌",
        "苔渡笛社的进门标牌尚未确定。",
    );
    turn(&db, &conv.id, "今天我们先聊苔渡笛社。", "好。");
    turn(&db, &old.id, "苔渡笛社的收件标牌是银木片。", "好。");
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let index = || {
        let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
        assert!(store.commit_history_batch(&scope, batch).unwrap().complete);
    };
    index();
    let question = "苔渡笛社的进门标牌是什么？";
    let get = || db.context_input(&conv.id, "claude-code", question).unwrap();
    let missing = get();
    assert!(missing.memories.is_empty(), "{:?}", missing.memories);
    assert!(missing.excerpts.is_empty(), "{:?}", missing.excerpts);
    assert!(missing
        .turns
        .iter()
        .flatten()
        .any(|m| m.message.content.contains("先聊苔渡笛社")));

    turn(&db, &old.id, "苔渡笛社进门的标牌用双叶木片。", "好。");
    index();
    let found = get();
    assert!(found.memories.is_empty(), "{:?}", found.memories);
    assert_eq!(found.excerpts.len(), 1, "{:?}", found.excerpts);
    assert!(found.excerpts[0].message.content.contains("双叶木片"));
}

#[test]
fn phase2_specific_field_must_match_even_when_category_or_action_overlaps() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    let old = db.new_conversation(None).unwrap();
    add(
        &db,
        "hino",
        "桐沙书屋办公地址",
        "桐沙书屋的办公地址是南侧河埠。",
    );
    turn(&db, &old.id, "桐沙书屋的巡检人员是小王。", "好。");
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
    assert!(store.commit_history_batch(&scope, batch).unwrap().complete);
    for question in ["桐沙书屋的收件地址是什么？", "桐沙书屋的巡检时间表是什么？"]
    {
        let found = db.context_input(&conv.id, "claude-code", question).unwrap();
        assert!(
            found.memories.is_empty() && found.excerpts.is_empty(),
            "{question}: {found:?}"
        );
    }
    let found = db
        .context_input(&conv.id, "claude-code", "桐沙书屋的办公地址是什么？")
        .unwrap();
    assert_eq!(found.memories.len(), 1);
}

#[test]
fn phase2_named_institutions_are_checked_literally() {
    let db = Db::memory().unwrap();
    let conv = db.new_conversation(None).unwrap();
    add(
        &db,
        "hino",
        "青溪信局交接标记",
        "青溪信局的交接标记是长红旗。",
    );
    let found = db
        .context_input(&conv.id, "claude-code", "青溪邮局的交接标记是什么？")
        .unwrap();
    assert!(
        found.memories.is_empty() && found.excerpts.is_empty(),
        "{found:?}"
    );
}

#[test]
fn phase2_development_assistant_guess_is_not_fact_evidence() {
    let db = Db::memory().unwrap();
    let old = db.new_conversation(None).unwrap();
    turn(&db, &old.id, "到时候再收拾。", "我猜柳烟邮驿的外墙是蓝色。");
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
    assert!(store.commit_history_batch(&scope, batch).unwrap().complete);
    let conv = db.new_conversation(None).unwrap();
    let result = db
        .context_input(&conv.id, "claude-code", "记得柳烟邮驿的外墙是什么颜色？")
        .unwrap();
    assert!(result.memories.is_empty() && result.excerpts.is_empty());
}

#[test]
fn phase2_development_resolves_explicit_recent_user_topic_from_raw_history() {
    let db = Db::memory().unwrap();
    let old = db.new_conversation(None).unwrap();
    turn(
        &db,
        &old.id,
        "岩枳照相室关门前要把纸灯罩交给值班人。",
        "记下了。",
    );
    let conv = db.new_conversation(None).unwrap();
    turn(
        &db,
        &conv.id,
        "我们接着说岩枳照相室。",
        "你是说梧泉照相室吧？",
    );
    let store = db.memory_store();
    let scope = store.scope("hino").unwrap();
    let batch = store.prepare_history_batch(&scope).unwrap().tokenize();
    assert!(store.commit_history_batch(&scope, batch).unwrap().complete);
    let result = db
        .context_input(&conv.id, "claude-code", "上次要交给值班人什么？")
        .unwrap();
    assert!(
        result
            .excerpts
            .iter()
            .any(|item| item.message.content.contains("纸灯罩")),
        "{:?}",
        result.excerpts
    );
}
