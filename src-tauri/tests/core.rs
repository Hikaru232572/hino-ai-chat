use hino_chat_core::{
    api::{normalize_base, parse_chunk, Chunk},
    db::Db,
    models::*,
    secrets,
};

fn provider() -> ProviderInput {
    ProviderInput {
        id: None,
        name: "本地测试".into(),
        base_url: "http://127.0.0.1:11434/v1/".into(),
        api_key: None,
        models: vec![
            ModelInput {
                id: None,
                model_id: "test-chat".into(),
                name: "测试模型".into(),
            },
            ModelInput {
                id: None,
                model_id: "other-chat".into(),
                name: "另一模型".into(),
            },
        ],
    }
}

#[test]
fn endpoint_preserves_prefix_and_does_not_duplicate_completion_suffix() {
    assert_eq!(
        normalize_base(" https://api.example.test/custom/v1/chat/completions/ ").unwrap(),
        "https://api.example.test/custom/v1"
    );
    assert_eq!(
        normalize_base("http://[::1]:11434/v1").unwrap(),
        "http://[::1]:11434/v1"
    );
    for bad in [
        "http://example.test/v1",
        "https://user:password@example.test/v1",
        "https://example.test/v1?secret=1",
        "file:///tmp/api",
    ] {
        assert!(normalize_base(bad).is_err());
    }
}

#[test]
fn chunks_handle_optional_usage_finish_and_api_errors() {
    assert_eq!(
        parse_chunk(r#"{"choices":[{"delta":{"content":"你好"},"index":0}]}"#).unwrap(),
        vec![Chunk::Text("你好".into())]
    );
    assert_eq!(
        parse_chunk(r#"{"choices":[],"usage":{"total_tokens":2}}"#).unwrap(),
        vec![Chunk::Skip]
    );
    assert_eq!(
        parse_chunk(r#"{"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":2}}"#)
            .unwrap(),
        vec![Chunk::Usage {
            prompt: 10,
            completion: 2
        }]
    );
    assert_eq!(
        parse_chunk(r#"{"choices":[{"delta":{},"finish_reason":"length"}]}"#).unwrap(),
        vec![Chunk::End("length".into())]
    );
    assert!(parse_chunk(r#"{"error":{"message":"not authorized"}}"#).is_err());
}

#[test]
fn context_uses_completed_and_stopped_turns_once_but_excludes_failed_turns() {
    let db = Db::memory().unwrap();
    let p = db.save_provider(provider()).unwrap();
    assert_eq!(p.models.len(), 2);
    let c = db.new_conversation(Some(&p.models[0].id)).unwrap();
    let (a, _, wire, _) = db
        .start_turn(&c.id, &p.models[0].id, "记住本会话数字是 42")
        .unwrap();
    assert_eq!(wire.len(), 1);
    db.finish(&a, "数字是42", "complete", None).unwrap();
    let (b, _, wire, _) = db.start_turn(&c.id, &p.models[1].id, "重复数字").unwrap();
    assert_eq!(
        wire.iter().map(|x| x.role.as_str()).collect::<Vec<_>>(),
        vec!["user", "assistant", "user"]
    );
    assert_eq!(wire[0].content, "记住本会话数字是 42");
    db.finish(&b, "无效部分", "error", Some("连接中断"))
        .unwrap();
    let (d, _, wire, _) = db.start_turn(&c.id, &p.models[0].id, "再试一次").unwrap();
    assert_eq!(wire.len(), 3);
    assert!(!wire.iter().any(|x| x.content == "重复数字"));
    db.finish(&d, "半句话", "stopped", None).unwrap();
    let (_, _, wire, _) = db.start_turn(&c.id, &p.models[0].id, "继续").unwrap();
    assert_eq!(wire.len(), 5);
    assert_eq!(wire[3].content, "半句话");
}

#[test]
fn deleting_configuration_preserves_history_and_deleting_conversation_removes_messages() {
    let db = Db::memory().unwrap();
    let p = db.save_provider(provider()).unwrap();
    let c = db.new_conversation(None).unwrap();
    let (a, _, _, _) = db
        .start_turn(&c.id, &p.models[0].id, "保留原文\n第二行")
        .unwrap();
    db.finish(&a, "回复", "complete", None).unwrap();
    db.delete_provider(&p.id).unwrap();
    assert!(db.providers().unwrap().is_empty());
    assert_eq!(
        db.messages(&c.id, None).unwrap()[0].content,
        "保留原文\n第二行"
    );
    assert!(db.conversations().unwrap()[0].model_entry_id.is_none());
    db.delete_conversation(&c.id).unwrap();
    assert!(db.messages(&c.id, None).unwrap().is_empty());
}

#[test]
fn dpapi_roundtrip_rejects_corruption_and_configuration_does_not_expose_key() {
    let sensitive = uuid::Uuid::new_v4().to_string();
    let blob = secrets::protect(&sensitive).unwrap();
    assert!(!blob
        .windows(sensitive.len())
        .any(|x| x == sensitive.as_bytes()));
    assert_eq!(secrets::unprotect(&blob).unwrap(), sensitive);
    let mut damaged = blob;
    damaged[0] ^= 1;
    assert!(secrets::unprotect(&damaged).is_err());
    let db = Db::memory().unwrap();
    let mut input = provider();
    input.api_key = Some(sensitive.clone());
    let p = db.save_provider(input).unwrap();
    assert!(p.has_key);
    assert!(!serde_json::to_string(&db.providers().unwrap())
        .unwrap()
        .contains(&sensitive));
}

#[test]
fn file_database_restores_two_providers_paged_history_and_interrupted_generation() {
    let path = std::env::temp_dir().join(format!("hino-test-{}.sqlite", uuid::Uuid::new_v4()));
    let conversation;
    {
        let db = Db::open(&path).unwrap();
        let first = db.save_provider(provider()).unwrap();
        let mut second = provider();
        second.name = "第二服务商".into();
        let second = db.save_provider(second).unwrap();
        assert_eq!(db.providers().unwrap().len(), 2);
        assert_eq!(second.models.len(), 2);
        conversation = db.new_conversation(Some(&first.models[0].id)).unwrap().id;
        for i in 0..30 {
            let (reply, _, context, _) = db
                .start_turn(&conversation, &first.models[0].id, &format!("问题{i}"))
                .unwrap();
            assert_eq!(context.len(), i * 2 + 1);
            db.finish(&reply, &format!("回答{i}"), "complete", None)
                .unwrap();
        }
        let (reply, _, _, _) = db
            .start_turn(&conversation, &second.models[1].id, "意外退出测试")
            .unwrap();
        db.finish(&reply, "已收到部分", "streaming", None).unwrap();
        db.set_setting("theme", "dark").unwrap();
    }
    {
        let db = Db::open(&path).unwrap();
        assert_eq!(db.setting("theme").unwrap().as_deref(), Some("dark"));
        assert_eq!(db.providers().unwrap().len(), 2);
        let newest = db.messages(&conversation, None).unwrap();
        assert_eq!(newest.len(), 50);
        assert_eq!(newest.last().unwrap().status, "interrupted");
        assert_eq!(newest.last().unwrap().content, "已收到部分");
        let older = db.messages(&conversation, Some(&newest[0].id)).unwrap();
        assert_eq!(older.len(), 12);
        assert_eq!(older[0].content, "问题0");
        assert!(older.iter().all(|m| !newest.iter().any(|n| n.id == m.id)));
        db.delete_conversation(&conversation).unwrap();
        assert!(db.conversations().unwrap().is_empty());
    }
    std::fs::remove_file(path).unwrap();
}
