use hino_chat_core::{
    artifacts::{preview_file, valid_rel_path},
    claude::SdkBlockTracker,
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

    // Schema version is 33.
    let conn = Connection::open(dir.path().join("chat.sqlite")).unwrap();
    let ver: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(ver, 34);
}

#[test]
fn sdk_block_tracker_persists_redacted_blocks_and_workspace_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("ws");
    std::fs::create_dir_all(workspace.join("notes")).unwrap();
    let target_file = workspace.join("notes").join("plan.md");
    std::fs::write(&target_file, "# 计划\n步骤一").unwrap();
    let outside_file = dir.path().join("escaped.txt");
    std::fs::write(&outside_file, "should-not-register").unwrap();

    let db = Db::open(&dir.path().join("chat.sqlite")).unwrap();
    let conv = db.new_conversation(None).unwrap();
    let (assistant_id, _, _, _) = db.start_turn(&conv.id, "claude-code", "写个计划").unwrap();
    let run_id = id();
    db.create_agent_run(&run_id, &conv.id, "hino", &assistant_id, "claude_sdk", "Claude")
        .unwrap();

    let secrets = vec!["TOP_SECRET_API_KEY_999".to_string()];
    let mut tracker = SdkBlockTracker::new(
        &db,
        assistant_id.clone(),
        Some(run_id.clone()),
        conv.id.clone(),
        "hino".into(),
        workspace.clone(),
    )
    .unwrap();

    // 1. Streaming thinking delta with secret must be redacted.
    let (b_think, a_think) = tracker
        .handle_sdk_event(
            &db,
            &json!({
                "type": "stream_event",
                "event": {
                    "type": "content_block_delta",
                    "delta": { "type": "thinking_delta", "thinking": "Checking key TOP_SECRET_API_KEY_999..." }
                }
            }),
            &secrets,
        )
        .unwrap();
    assert_eq!(b_think.len(), 1);
    assert!(a_think.is_empty());
    assert_eq!(b_think[0].kind, "thinking");
    assert_eq!(b_think[0].status, "running");
    assert!(!b_think[0].payload["text"].as_str().unwrap().contains("TOP_SECRET_API_KEY_999"));
    assert!(b_think[0].payload["text"].as_str().unwrap().contains("<redacted>"));

    // 2. Approval event recorded.
    let approval = tracker
        .record_approval(&db, "native_tool", "工具授权：Write", Some("Write"), true, false)
        .unwrap();
    assert_eq!(approval.kind, "approval");
    assert_eq!(approval.payload["allow"], true);

    // 3. Assistant tool_use finalizes thinking and records running tool_call.
    let (b_use, _) = tracker
        .handle_sdk_event(
            &db,
            &json!({
                "type": "assistant",
                "message": {
                    "content": [
                        {
                            "type": "tool_use",
                            "id": "tu-1",
                            "name": "Write",
                            "input": {
                                "file_path": target_file.to_string_lossy(),
                                "content": "secret TOP_SECRET_API_KEY_999"
                            }
                        },
                        {
                            "type": "tool_use",
                            "id": "tu-outside",
                            "name": "Write",
                            "input": {
                                "file_path": outside_file.to_string_lossy(),
                                "content": "outside"
                            }
                        }
                    ]
                }
            }),
            &secrets,
        )
        .unwrap();
    assert!(b_use.iter().any(|b| b.kind == "thinking" && b.status == "done"));
    let write_block = b_use
        .iter()
        .find(|b| b.kind == "tool_call" && b.payload["toolUseId"] == "tu-1")
        .unwrap();
    assert_eq!(write_block.status, "running");
    assert!(!write_block.payload["input"]["content"]
        .as_str()
        .unwrap()
        .contains("TOP_SECRET_API_KEY_999"));

    // 4. User tool_result completes tool_call, redacts output, registers workspace artifact, and ignores outside file.
    let (b_res, artifacts) = tracker
        .handle_sdk_event(
            &db,
            &json!({
                "type": "user",
                "message": {
                    "content": [
                        {
                            "type": "tool_result",
                            "tool_use_id": "tu-1",
                            "is_error": false,
                            "content": "Wrote file with TOP_SECRET_API_KEY_999"
                        },
                        {
                            "type": "tool_result",
                            "tool_use_id": "tu-outside",
                            "is_error": false,
                            "content": "ok"
                        }
                    ]
                }
            }),
            &secrets,
        )
        .unwrap();
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0].title, "plan.md");
    assert_eq!(artifacts[0].kind, "markdown");
    assert_eq!(artifacts[0].storage_path, "notes/plan.md");
    assert_eq!(artifacts[0].source_kind, "workspace");

    let done_tool = b_res
        .iter()
        .find(|b| b.kind == "tool_call" && b.payload["toolUseId"] == "tu-1")
        .unwrap();
    assert_eq!(done_tool.status, "done");
    assert!(!done_tool.payload["output"]
        .as_str()
        .unwrap()
        .contains("TOP_SECRET_API_KEY_999"));
    assert!(b_res.iter().any(|b| b.kind == "artifact_ref" && b.payload["artifactId"] == artifacts[0].id));

    // Reload message from SQLite and verify ordered blocks are hydrated.
    let loaded = db.messages(&conv.id, None).unwrap();
    let msg = loaded.iter().find(|m| m.id == assistant_id).unwrap();
    assert_eq!(msg.blocks.len(), 5); // thinking, approval, tu-1, tu-outside, artifact_ref
    assert_eq!(msg.blocks[0].kind, "thinking");
    assert_eq!(msg.blocks[0].status, "done");
    assert_eq!(msg.blocks[1].kind, "approval");
    assert_eq!(msg.blocks[4].kind, "artifact_ref");
}

fn plan_fixture() -> (Db, SdkBlockTracker, String) {
    let db = Db::memory().unwrap();
    let conversation = db.new_conversation(None).unwrap().id;
    let (assistant, _, _, _) = db.start_turn(&conversation, "claude-code", "Plan fixture").unwrap();
    let run = "plan-fixture";
    db.create_agent_run(run, &conversation, "hino", &assistant, "claude", "Fixture").unwrap();
    let tracker = SdkBlockTracker::new(&db, assistant, Some(run.into()), conversation.clone(), "hino".into(), std::env::temp_dir()).unwrap();
    (db, tracker, conversation)
}

fn plan_use(name: &str, id: &str, input: serde_json::Value) -> serde_json::Value {
    json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":id,"name":name,"input":input}]}})
}

fn plan_result(id: &str, value: serde_json::Value) -> serde_json::Value {
    json!({"type":"user","tool_use_result":value,"message":{"content":[{"type":"tool_result","tool_use_id":id,"content":"done"}]}})
}

#[test]
fn todo_write_updates_one_redacted_plan_block_and_the_run() {
    let (db, mut tracker, conversation) = plan_fixture();
    let secrets = ["fixture-secret".to_string()];
    let first = tracker.handle_sdk_event(&db, &plan_use("TodoWrite", "first", json!({"todos":[
        {"content":"Step A","status":"in_progress","activeForm":"Working on A"},
        {"content":"Step B","status":"pending"},
        {"content":"Step C","status":"pending"}
    ]})), &secrets).unwrap().0;
    assert_eq!(first.len(), 1);
    let second = tracker.handle_sdk_event(&db, &plan_use("TodoWrite", "second", json!({"todos":[
        {"content":"Step A","status":"completed"},
        {"content":"Step B","status":"completed"},
        {"content":"Step C fixture-secret","status":"in_progress","activeForm":"Working on fixture-secret"}
    ]})), &secrets).unwrap().0;
    assert_eq!(second.len(), 1);
    assert_eq!(first[0].id, second[0].id);
    let plan = &second[0];
    assert_eq!(plan.payload["todos"][2]["activeForm"], "Working on <redacted>");
    assert!(!plan.payload.to_string().contains("fixture-secret"));
    assert_eq!(db.list_agent_runs(&conversation).unwrap()[0].plan_json.as_ref(), Some(&plan.payload));
    let row = db.messages(&conversation, None).unwrap().pop().unwrap();
    assert_eq!(row.blocks.len(), 1);
    assert_eq!(row.blocks[0].payload, plan.payload);
    let finished = tracker.handle_sdk_event(&db, &json!({"type":"result","subtype":"success"}), &[]).unwrap().0;
    assert_eq!(finished[0].status, "done");
    assert_eq!(finished[0].id, plan.id);
}

#[test]
fn task_updates_follow_the_assigned_id_through_deletion() {
    let (db, mut tracker, _) = plan_fixture();
    let call = plan_use("TaskCreate", "create", json!({"subject":"Run tests","activeForm":"Running tests"}));
    let initial = tracker.handle_sdk_event(&db, &call, &[]).unwrap().0;
    assert_eq!(initial[0].payload["todos"][0]["status"], "pending");
    let assigned = tracker.handle_sdk_event(&db, &plan_result("create", json!({"task":{"id":"42"}})), &[]).unwrap().0;
    assert_eq!(assigned[0].payload["todos"][0]["id"], "42");
    for status in ["in_progress", "completed", "deleted"] {
        let call = plan_use("TaskUpdate", status, json!({"taskId":"42","status":status,"subject":"Run suite"}));
        assert!(tracker.handle_sdk_event(&db, &call, &[]).unwrap().0.is_empty());
        let updates = tracker.handle_sdk_event(&db, &plan_result(status, json!({})), &[]).unwrap().0;
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].id, initial[0].id);
        if status == "deleted" {
            assert_eq!(updates[0].payload["todos"], json!([]));
        } else {
            assert_eq!(updates[0].payload["todos"][0]["content"], "Run suite");
            assert_eq!(updates[0].payload["todos"][0]["status"], status);
        }
    }
}

#[test]
fn exit_plan_mode_markdown_upgrades_to_structured_steps() {
    let (db, mut tracker, _) = plan_fixture();
    let first = tracker.handle_sdk_event(&db, &plan_use("ExitPlanMode", "exit",
        json!({"plan":"- Test fixture-secret\n- Build"})), &["fixture-secret".into()]).unwrap().0;
    assert_eq!(first[0].kind, "plan");
    assert_eq!(first[0].payload, json!({"source":"exit_plan_mode","plan":"- Test <redacted>\n- Build"}));
    let second = tracker.handle_sdk_event(&db, &plan_use("TodoWrite", "todos",
        json!({"todos":[{"content":"Build","status":"pending"}]})), &[]).unwrap().0;
    assert_eq!(second[0].id, first[0].id);
    assert_eq!(second[0].payload["todos"][0]["content"], "Build");
}


#[test]
fn malformed_plan_calls_are_visible_without_replacing_the_plan() {
    let (db, mut tracker, conversation) = plan_fixture();
    let original = tracker
        .handle_sdk_event(
            &db,
            &plan_use("TodoWrite", "original", json!({
                "todos":[{"id":"7","content":"Keep this step","status":"in_progress"}]
            })),
            &[],
        )
        .unwrap().0.remove(0);

    for (call_id, name, input) in [
        ("bad-todo", "TodoWrite", json!({"todos":[
            {"content":"Do not publish this step","status":"completed"},
            {"content":"Invalid status","status":"waiting"}
        ]})),
        ("missing-todos", "TodoWrite", json!({})),
        ("bad-create", "TaskCreate", json!({"activeForm":"Missing subject"})),
        ("missing-id", "TaskUpdate", json!({"status":"completed"})),
        ("bad-update", "TaskUpdate", json!({"taskId":"7","status":"waiting"})),
    ] {
        let (blocks, _) = tracker
            .handle_sdk_event(&db, &plan_use(name, call_id, input.clone()), &[])
            .unwrap();
        assert_eq!(blocks.len(), 1);
        let call = &blocks[0];
        assert_eq!(call.kind, "tool_call");
        assert_eq!(call.status, "running");
        assert_eq!(call.payload["toolName"], name);
        assert_eq!(call.payload["input"], input);

        let (result, _) = tracker.handle_sdk_event(&db, &json!({
            "type":"user",
            "message":{"content":[{
                "type":"tool_result","tool_use_id":call_id,"is_error":true,
                "content":"SDK rejected malformed arguments"
            }]}
        }), &[]).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].id, call.id);
        assert_eq!(result[0].status, "error");
        assert_eq!(result[0].payload["isError"], true);
        assert_eq!(result[0].payload["output"], "SDK rejected malformed arguments");
    }

    let assistant = db.messages(&conversation, None).unwrap().pop().unwrap();
    assert_eq!(assistant.blocks.len(), 6);
    let plans: Vec<_> = assistant.blocks.iter().filter(|block| block.kind == "plan").collect();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].id, original.id);
    assert_eq!(plans[0].payload, original.payload);
    assert_eq!(db.list_agent_runs(&conversation).unwrap()[0].plan_json.as_ref(), Some(&original.payload));
    assert!(assistant.blocks.iter().filter(|block| block.kind == "tool_call").all(|block| block.status == "error"));
}

#[test]
fn concurrent_task_create_results_without_external_ids_keep_call_ids() {
    let (db, mut tracker, conversation) = plan_fixture();
    for (id, subject) in [("create-a", "First task"), ("create-b", "Second task")] {
        tracker.handle_sdk_event(
            &db,
            &plan_use("TaskCreate", id, json!({"subject":subject})),
            &[],
        ).unwrap();
    }
    let (blocks, _) = tracker.handle_sdk_event(&db, &json!({
        "type":"user",
        "tool_use_result":{"task":{"id":"not-associated-with-an-individual-result"}},
        "message":{"content":[
            {"type":"tool_result","tool_use_id":"create-a","content":"Created"},
            {"type":"tool_result","tool_use_id":"create-b","content":[{"type":"text","text":"Task saved"}]}
        ]}
    }), &[]).unwrap();
    assert!(blocks.is_empty());

    let assistant = db.messages(&conversation, None).unwrap().pop().unwrap();
    assert_eq!(assistant.blocks.len(), 1);
    let plan = &assistant.blocks[0];
    assert_eq!(plan.kind, "plan");
    assert_eq!(plan.payload["todos"][0]["id"], "create-a");
    assert_eq!(plan.payload["todos"][1]["id"], "create-b");
    assert_eq!(plan.payload["todos"][0]["content"], "First task");
    assert_eq!(plan.payload["todos"][1]["content"], "Second task");
    assert_eq!(db.list_agent_runs(&conversation).unwrap()[0].plan_json.as_ref(), Some(&plan.payload));

    let (blocks, _) = tracker.handle_sdk_event(&db, &json!({"type":"result","subtype":"success"}), &[]).unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].id, plan.id);
    assert_eq!(blocks[0].status, "done");
}
