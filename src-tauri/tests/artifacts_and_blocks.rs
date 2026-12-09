use hino_chat_core::{
    artifacts::{preview_file, valid_rel_path},
    db::Db,
    models::{id, now, MessageBlock},
};
use rusqlite::Connection;
use serde_json::json;

#[test]
fn migration_032_creates_runs_blocks_and_artifacts_preserving_legacy_messages() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("chat.sqlite");
    let db = Db::open(&db_path).unwrap();
    let conv = db.new_conversation(None).unwrap();
    let (assistant_id, _turn, _, _) = db.start_turn(&conv.id, "claude-code", "老消息").unwrap();
    db.finish(&assistant_id, "老回答正文", "complete", None).unwrap();

    // Legacy message without blocks loads cleanly with empty blocks.
    let msgs = db.messages(&conv.id, None).unwrap();
    let assistant = msgs.iter().find(|m| m.id == assistant_id).unwrap();
    assert!(assistant.blocks.is_empty());
    assert!(assistant.run_id.is_none());

    // Create a run and ordered blocks, then verify persistence and upsert.
    let run_id = id();
    let run = db
        .create_agent_run(&run_id, &conv.id, "hino", &assistant_id, "claude_sdk", "Claude")
        .unwrap();
    assert_eq!(run.status, "running");

    let stamp = now();
    let b1 = MessageBlock {
        id: id(),
        message_id: assistant_id.clone(),
        run_id: Some(run_id.clone()),
        seq: db.next_block_seq(&assistant_id).unwrap(),
        kind: "thinking".into(),
        status: "done".into(),
        payload: json!({"text": "分析需求中"}),
        created_at: stamp.clone(),
        updated_at: stamp.clone(),
    };
    db.upsert_message_block(&b1).unwrap();

    let tool_block_id = id();
    let b2 = MessageBlock {
        id: tool_block_id.clone(),
        message_id: assistant_id.clone(),
        run_id: Some(run_id.clone()),
        seq: db.next_block_seq(&assistant_id).unwrap(),
        kind: "tool_call".into(),
        status: "running".into(),
        payload: json!({"toolName": "Read", "input": {"file": "README.md"}}),
        created_at: stamp.clone(),
        updated_at: stamp.clone(),
    };
    db.upsert_message_block(&b2).unwrap();

    // Upsert updates existing block in place without duplicating seq.
    let b2_done = MessageBlock {
        status: "done".into(),
        payload: json!({"toolName": "Read", "input": {"file": "README.md"}, "output": "ok", "durationMs": 42}),
        updated_at: now(),
        ..b2
    };
    db.upsert_message_block(&b2_done).unwrap();

    db.finish_agent_run(&run_id, "complete", None, Some(120), Some(80))
        .unwrap();

    let loaded = db.messages(&conv.id, None).unwrap();
    let loaded_assistant = loaded.iter().find(|m| m.id == assistant_id).unwrap();
    assert_eq!(loaded_assistant.run_id.as_deref(), Some(run_id.as_str()));
    assert_eq!(loaded_assistant.blocks.len(), 2);
    assert_eq!(loaded_assistant.blocks[0].kind, "thinking");
    assert_eq!(loaded_assistant.blocks[1].id, tool_block_id);
    assert_eq!(loaded_assistant.blocks[1].status, "done");
    assert_eq!(loaded_assistant.blocks[1].payload["durationMs"], 42);

    let runs = db.list_agent_runs(&conv.id).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, "complete");
    assert_eq!(runs[0].input_tokens, Some(120));
    assert_eq!(runs[0].output_tokens, Some(80));
}

#[tokio::test]
async fn workspace_listing_artifacts_and_path_traversal_guards_work() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("project");
    std::fs::create_dir_all(workspace.join("sub")).unwrap();
    std::fs::write(workspace.join("report.md"), "# 调研报告\n内容").unwrap();
    std::fs::write(workspace.join("demo.html"), "<h1>Hello</h1>").unwrap();
    std::fs::write(workspace.join("sub").join("data.json"), "{\"ok\":true}").unwrap();
    std::fs::write(dir.path().join("outside.txt"), "secret").unwrap();

    let db = Db::open(&dir.path().join("chat.sqlite")).unwrap();
    let conv = db.new_conversation(None).unwrap();
    // Set workspace via setting
    db.set_setting(
        &format!("agent_workspace:{}", conv.id),
        &workspace.to_string_lossy(),
    )
    .unwrap();

    // Relative path traversal must be rejected.
    assert!(valid_rel_path("../outside.txt").is_err());
    assert!(valid_rel_path("sub/../../outside.txt").is_err());
    assert!(db.resolve_workspace_file(&conv.id, "../outside.txt").is_err());

    // Listing root returns sub folder first, then files.
    let listing = db.list_workspace_files(&conv.id, None).unwrap();
    assert_eq!(listing.root_label, "project");
    assert!(listing.entries[0].is_dir);
    assert_eq!(listing.entries[0].name, "sub");
    assert!(listing.entries.iter().any(|e| e.name == "report.md" && e.kind == "markdown"));
    assert!(listing.entries.iter().any(|e| e.name == "demo.html" && e.kind == "html"));

    // Preview markdown, html, and code files.
    let md_path = db.resolve_workspace_file(&conv.id, "report.md").unwrap();
    let md_preview = preview_file(&md_path, None, None, None).await.unwrap();
    assert_eq!(md_preview["kind"], "markdown");
    assert!(md_preview["text"].as_str().unwrap().contains("调研报告"));

    let html_path = db.resolve_workspace_file(&conv.id, "demo.html").unwrap();
    let html_preview = preview_file(&html_path, None, None, None).await.unwrap();
    assert_eq!(html_preview["kind"], "html");

    let json_path = db.resolve_workspace_file(&conv.id, "sub/data.json").unwrap();
    let json_preview = preview_file(&json_path, None, None, None).await.unwrap();
    assert_eq!(json_preview["kind"], "code");
    assert_eq!(json_preview["language"], "json");

    // Registering the same workspace path twice increments version.
    let a1 = db
        .register_artifact(
            &conv.id,
            "hino",
            None,
            None,
            "markdown",
            "report.md",
            "text/markdown",
            20,
            "report.md",
            "workspace",
        )
        .unwrap();
    let a2 = db
        .register_artifact(
            &conv.id,
            "hino",
            None,
            None,
            "markdown",
            "report.md",
            "text/markdown",
            25,
            "report.md",
            "workspace",
        )
        .unwrap();
    assert_eq!(a1.version, 1);
    assert_eq!(a2.version, 2);
    assert_eq!(db.list_artifacts(&conv.id).unwrap().len(), 2);

    // Schema version is 32.
    let conn = Connection::open(dir.path().join("chat.sqlite")).unwrap();
    let ver: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(ver, 32);
}
