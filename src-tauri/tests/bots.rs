use hino_chat_core::{db::Db, models::*};

fn input(name: &str) -> BotInput {
    BotInput {
        memory_mode: None,
        id: None,
        name: name.into(),
        persona: "完整人格\n保留换行和空格  ".into(),
        avatar: AvatarChange::Keep,
    }
}
#[test]
fn bot_profile_avatar_and_first_conversation_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bots.sqlite");
    let bot_id;
    {
        let db = Db::open(&path).unwrap();
        let mut i = input("小翩");
        i.avatar = AvatarChange::Replace(include_bytes!("../icons/32x32.png").to_vec());
        let bot = db.save_bot(i).unwrap();
        bot_id = bot.id.clone();
        assert!(bot.has_avatar);
        let c = db.new_bot_conversation(&bot.id, None).unwrap();
        assert_eq!(c.bot_id, bot.id);
        assert_ne!(c.bot_id, "hino");
        let mut bad = input("不应保存");
        bad.id = Some(bot.id.clone());
        bad.avatar = AvatarChange::Replace(vec![0; 10]);
        assert!(db.save_bot(bad).is_err());
        assert_eq!(db.bot(&bot.id).unwrap().name, "小翩");
    }
    let db = Db::open(&path).unwrap();
    let bot = db.bot(&bot_id).unwrap();
    assert_eq!(bot.persona, "完整人格\n保留换行和空格  ");
    assert_eq!(
        db.bot_avatar(&bot_id).unwrap().unwrap(),
        include_bytes!("../icons/32x32.png")
    );
    let mut edit = input("新名");
    edit.id = Some(bot_id.clone());
    edit.avatar = AvatarChange::Remove;
    db.save_bot(edit).unwrap();
    assert!(db.bot_avatar(&bot_id).unwrap().is_none());
}
#[test]
fn deletion_counts_are_rechecked_and_hino_is_protected() {
    let db = Db::memory().unwrap();
    let a = db.save_bot(input("A")).unwrap();
    let b = db.save_bot(input("B")).unwrap();
    let c = db.new_bot_conversation(&a.id, None).unwrap();
    db.new_bot_conversation(&b.id, None).unwrap();
    assert!(db.delete_bot(&a.id, 0).is_err());
    assert!(db.bot(&a.id).is_ok());
    db.delete_bot(&a.id, 1).unwrap();
    assert!(db.bot(&a.id).is_err());
    assert!(!db.conversations().unwrap().iter().any(|x| x.id == c.id));
    assert!(db.bot(&b.id).is_ok());
    assert!(db.delete_bot("hino", 0).is_err());
    let mut h = input("伪装");
    h.id = Some("hino".into());
    assert!(db.save_bot(h).is_err());
    assert!(db.new_bot_conversation(&a.id, None).is_err());
}
#[test]
fn persona_is_frozen_per_request_and_context_never_crosses_conversations() {
    let db = Db::memory().unwrap();
    let p = db
        .save_provider(ProviderInput {
            id: None,
            name: "本机".into(),
            base_url: "http://localhost:18741/v1".into(),
            api_key: None,
            models: vec![ModelInput {
                id: None,
                model_id: "mock".into(),
                name: "mock".into(),
            }],
        })
        .unwrap();
    let model = &p.models[0].id;
    let a = db.save_bot(input("小翩")).unwrap();
    let b = db.save_bot(input("小芙")).unwrap();
    let a1 = db.new_bot_conversation(&a.id, Some(model)).unwrap();
    let a2 = db.new_bot_conversation(&a.id, Some(model)).unwrap();
    let b1 = db.new_bot_conversation(&b.id, Some(model)).unwrap();
    let (msg, _, frozen, _) = db.start_turn(&a1.id, model, "秘密42").unwrap();
    assert_eq!(frozen[0].role, "system");
    assert!(frozen[0].content.contains("小翩"));
    assert_eq!(frozen.len(), 2);
    db.finish(&msg, "旧回复原文", "complete", None).unwrap();
    let mut edit = input("新人物名");
    edit.id = Some(a.id.clone());
    edit.persona = "新设定".into();
    db.save_bot(edit).unwrap();
    assert!(frozen[0].content.contains("完整人格"));
    assert!(!frozen[0].content.contains("新设定"));
    let (_, _, next, _) = db.start_turn(&a1.id, model, "下一轮").unwrap();
    assert_eq!(next.len(), 4);
    assert!(next[0].content.contains("新设定"));
    assert_eq!(db.messages(&a1.id, None).unwrap()[1].content, "旧回复原文");
    for c in [&a2, &b1] {
        let (_, _, wire, _) = db.start_turn(&c.id, model, "独立").unwrap();
        assert_eq!(wire.len(), 2);
        assert!(!wire.iter().any(|x| x.content.contains("秘密42")));
    }
    let h = db.new_conversation(Some(model)).unwrap();
    let (_, _, wire, _) = db.start_turn(&h.id, model, "默认").unwrap();
    assert_eq!(wire.len(), 1);
    assert_eq!(wire[0].role, "user");
}

#[test]
fn session_kind_and_memory_mode_are_validated() {
    let db = Db::memory().unwrap();
    let mut invalid = input("Invalid");
    invalid.memory_mode = Some("unknown".into());
    assert!(db.save_bot(invalid).is_err());
    let mut reserved = input("Reserved");
    reserved.memory_mode = Some("baishou".into());
    assert_eq!(db.save_bot(reserved).unwrap().memory_mode, "baishou");

    let child = db.save_bot(input("Child")).unwrap();
    assert_eq!(child.memory_mode, "session_only");
    assert_eq!(db.bot("hino").unwrap().memory_mode, "baishou");
    assert!(db.new_bot_conversation_with_agent(&child.id, None, None, Some("hino_personal")).is_err());
    assert!(db.new_bot_conversation_with_agent("hino", None, None, Some("unknown")).is_err());
    assert_eq!(db.new_bot_conversation(&child.id, None).unwrap().session_kind, "bot_personal");
    assert_eq!(db.new_conversation(None).unwrap().session_kind, "hino_personal");
}
