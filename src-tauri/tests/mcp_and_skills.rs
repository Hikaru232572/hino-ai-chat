use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use hino_chat_core::{
    db::Db,
    mcp_registry::{McpServerInput, ToolPolicy},
    skills_manager::SkillsManager,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

fn input(value: Value) -> McpServerInput {
    serde_json::from_value(value).unwrap()
}

fn stdio(name: &str, script: &Path, key: &str, value: &str) -> McpServerInput {
    let node = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/agent-sdk/node.exe");
    input(
        json!({"slug":name,"name":name,"transport":"stdio","enabled":true,
        "command":node,"args":[script],"setEnv":{(key): value}}),
    )
}

#[test]
fn registry_validates_and_keeps_secrets_out_of_public_entries() {
    let db = Db::memory().unwrap();
    let mut config = json!({
        "slug":"fixture","name":"Fixture","enabled":true,"transport":"http",
        "url":"https://example.test/mcp","setHeaders":{"Authorization":"Bearer synthetic-one"},
    });
    for slug in ["hino_memory", "hino_magpie_probe", "hino_browser"] {
        config["slug"] = json!(slug);
        assert!(db.save_mcp_server(input(config.clone())).is_err());
    }
    config["slug"] = json!("fixture");
    config["url"] = json!("http://example.test/mcp");
    assert!(db.save_mcp_server(input(config.clone())).is_err());
    config["url"] = json!("https://example.test/mcp");
    config["toolPolicies"] = json!({"fixture":"unexpected"});
    assert!(serde_json::from_value::<McpServerInput>(config.clone()).is_err());
    config.as_object_mut().unwrap().remove("toolPolicies");
    let entry = db.save_mcp_server(input(config.clone())).unwrap();
    assert_eq!(entry.header_keys, ["authorization"]);
    config["id"] = json!(entry.id);
    config["setHeaders"] = json!({"X-MCP-Token":"synthetic-two"});
    config["name"] = json!("Renamed");
    db.save_mcp_server(input(config)).unwrap();
    let public = serde_json::to_string(&db.list_mcp_servers().unwrap()).unwrap();
    assert!(public.contains("authorization") && public.contains("x-mcp-token"));
    assert!(!public.contains("synthetic-one") && !public.contains("synthetic-two"));
    let blob: Vec<u8> = db
        .conn()
        .query_row("SELECT secrets_blob FROM mcp_servers", [], |row| row.get(0))
        .unwrap();
    assert!(!String::from_utf8_lossy(&blob).contains("synthetic-"));
    let decoded: Value =
        serde_json::from_str(&hino_chat_core::secrets::unprotect(&blob).unwrap()).unwrap();
    assert_eq!(decoded["headers"]["authorization"], "Bearer synthetic-one");
    assert_eq!(decoded["headers"]["x-mcp-token"], "synthetic-two");
}

#[test]
fn changing_transport_removes_credentials_from_the_encrypted_registry() {
    fn stored_credentials(db: &Db, id: &str) -> Value {
        let blob: Vec<u8> = db
            .conn()
            .query_row(
                "SELECT secrets_blob FROM mcp_servers WHERE id=?",
                [id],
                |row| row.get(0),
            )
            .unwrap();
        serde_json::from_str(&hino_chat_core::secrets::unprotect(&blob).unwrap()).unwrap()
    }

    let db = Db::memory().unwrap();
    let mut config = json!({
        "slug":"fixture","name":"Fixture","enabled":true,"transport":"http",
        "url":"https://example.test/mcp","setHeaders":{"Authorization":"Bearer synthetic-header"},
    });
    let entry = db.save_mcp_server(input(config.clone())).unwrap();
    assert_eq!(
        stored_credentials(&db, &entry.id)["headers"]["authorization"],
        "Bearer synthetic-header"
    );
    config["id"] = json!(entry.id);
    config["transport"] = json!("stdio");
    config["command"] = json!("node");
    config.as_object_mut().unwrap().remove("setHeaders");

    let entry = db.save_mcp_server(input(config.clone())).unwrap();
    assert!(entry.header_keys.is_empty());
    assert_eq!(stored_credentials(&db, &entry.id)["headers"], json!({}));

    config["setEnv"] = json!({"OWN_MCP_TOKEN": "synthetic-env"});
    let entry = db.save_mcp_server(input(config.clone())).unwrap();
    assert_eq!(
        stored_credentials(&db, &entry.id)["env"]["OWN_MCP_TOKEN"],
        "synthetic-env"
    );
    config["transport"] = json!("http");
    config.as_object_mut().unwrap().remove("setEnv");

    let entry = db.save_mcp_server(input(config)).unwrap();
    assert!(entry.env_keys.is_empty());
    assert_eq!(stored_credentials(&db, &entry.id)["env"], json!({}));
}

#[test]
fn both_policy_writes_reject_invalid_tool_names() {
    let db = Db::memory().unwrap();
    let mut config = json!({
        "slug":"fixture","name":"Fixture","enabled":true,"transport":"stdio",
        "command":"node","toolPolicies":{"*":"ask","read_file":"deny"},
    });
    let entry = db.save_mcp_server(input(config.clone())).unwrap();
    config["id"] = json!(entry.id);
    for invalid in ["", "read\nfile", "read\u{0085}file"] {
        config["toolPolicies"] = json!({(invalid): "allow"});
        assert_eq!(
            db.save_mcp_server(input(config.clone())).err().as_deref(),
            Some("Invalid MCP tool name.")
        );
        assert_eq!(
            db.set_mcp_tool_policy(&entry.id, invalid.into(), Some(ToolPolicy::Allow))
                .err()
                .as_deref(),
            Some("Invalid MCP tool name."),
        );
    }
    let current = db.list_mcp_servers().unwrap();
    assert_eq!(
        serde_json::to_value(&current[0].tool_policies).unwrap(),
        json!({"*":"ask","read_file":"deny"})
    );
}

async fn http_fixture(
    State(calls): State<Arc<Mutex<Vec<Value>>>>,
    headers: HeaderMap,
    Json(message): Json<Value>,
) -> Response {
    assert_eq!(headers["authorization"], "Bearer fixture-http");
    assert!(!headers.contains_key("x-other-token"));
    assert_eq!(headers["accept"], "application/json, text/event-stream");
    calls.lock().unwrap().push(message.clone());
    let id = &message["id"];
    match message["method"].as_str().unwrap() {
        "initialize" => (
            [("mcp-session-id", "fixture-session")],
            Json(json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-03-26"}})),
        )
            .into_response(),
        "notifications/initialized" => {
            assert_eq!(headers["mcp-session-id"], "fixture-session");
            StatusCode::ACCEPTED.into_response()
        }
        "tools/list" => {
            assert_eq!(headers["mcp-session-id"], "fixture-session");
            assert_eq!(headers["mcp-protocol-version"], "2025-03-26");
            let data = json!({"jsonrpc":"2.0","id":id,"result":{"tools":[
                {"name":"fixture_http","description":"fixture-http safe description"},
                {"name":"nullable_http","description":null},
                {"name":"no_description"}
            ]}});
            (
                [("content-type", "text/event-stream")],
                format!("data:\n\ndata: \t\n\ndata: {data}\n\n"),
            )
                .into_response()
        }
        method => panic!("Unexpected method {method}"),
    }
}

#[tokio::test]
async fn http_probe_uses_service_headers_session_and_persists_tools() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new()
        .route("/mcp", post(http_fixture))
        .with_state(calls.clone());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let db = Db::memory().unwrap();
    db.save_mcp_server(input(json!({"slug":"other","name":"Other","enabled":true,
        "transport":"http","url":format!("http://{address}/mcp"),"setHeaders":{"X-Other-Token":"other-secret"}}))).unwrap();
    let entry = db.save_mcp_server(input(json!({"slug":"fixture","name":"Fixture","enabled":true,
        "transport":"http","url":format!("http://{address}/mcp"),"setHeaders":{"Authorization":"Bearer fixture-http"}}))).unwrap();
    let result = db.test_mcp_server(&entry.id).await.unwrap();
    assert_eq!(result.status, "ok", "{:?}", result.error);
    let entry = db
        .list_mcp_servers()
        .unwrap()
        .into_iter()
        .find(|e| e.id == entry.id)
        .unwrap();
    assert_eq!(entry.last_status, "ok");
    assert_eq!(entry.cached_tools[0].name, "fixture_http");
    assert_eq!(
        entry.cached_tools[0].description,
        "<redacted> safe description"
    );
    assert_eq!(entry.cached_tools.len(), 3);
    assert_eq!(entry.cached_tools[1].name, "nullable_http");
    assert_eq!(entry.cached_tools[1].description, "");
    assert_eq!(entry.cached_tools[2].name, "no_description");
    assert_eq!(entry.cached_tools[2].description, "");
    assert_eq!(calls.lock().unwrap().len(), 3);
    task.abort();
}

#[tokio::test]
async fn stdio_probe_isolates_environment_and_accepts_content_length_responses() {
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("fixture.cjs");
    fs::write(
        &script,
        r#"
let buffer = Buffer.alloc(0);
process.stdin.on('data', bytes => {
  buffer = Buffer.concat([buffer, bytes]);
  while (buffer.length > 0) {
    const framed = buffer[0] !== 123;
    const end = buffer.indexOf(framed ? '\r\n\r\n' : '\n');
    if (end === -1) return;
    const start = framed ? end + 4 : 0;
    const length = framed ? Number(buffer.subarray(0, end).toString().split(':')[1]) : end;
    if (buffer.length < start + length) return;
    const request = JSON.parse(buffer.subarray(start, start + length));
    buffer = buffer.subarray(framed ? start + length : end + 1);
    if (request.id === undefined) continue;
    const result = request.method === 'initialize' ? {protocolVersion:'2025-03-26'} :
      {tools:[
        {name:'read_file', description:Object.keys(process.env).sort().join(',')},
        {name:'v1_query', description:['DEBUG', 'MODE', 'HOST', 'OWN_MCP_TOKEN'].map(key => process.env[key]).join(' ')},
      ]};
    const msg = JSON.stringify({jsonrpc:'2.0',id:request.id,result});
    process.stdout.write('Content-Length: '+Buffer.byteLength(msg)+'\r\n\r\n'+msg);
  }
});
"#,
    )
    .unwrap();
    let db = Db::memory().unwrap();
    db.save_mcp_server(stdio(
        "other",
        &script,
        "OTHER_MCP_TOKEN",
        "synthetic-other",
    ))
    .unwrap();
    let mut config = stdio("fixture", &script, "OWN_MCP_TOKEN", "synthetic-secret");
    config.set_env.extend(
        [("DEBUG", "1"), ("MODE", "read"), ("HOST", "localhost")]
            .map(|(key, value)| (key.into(), value.into())),
    );
    let entry = db.save_mcp_server(config).unwrap();
    // The test executable's bootstrap runner supplies these host-only fixtures.
    let report = db.test_mcp_server(&entry.id).await.unwrap();
    assert_eq!(report.status, "ok", "{:?}", report.error);
    assert_eq!(report.tools[0].name, "read_file");
    assert_eq!(report.tools[1].name, "v1_query");
    assert_eq!(report.tools[1].description, "1 read localhost <redacted>");
    let names: Vec<_> = report.tools[0].description.split(',').collect();
    assert!(names.contains(&"OWN_MCP_TOKEN"));
    assert!(!names
        .iter()
        .any(|name| name.starts_with("ANTHROPIC_") || name.starts_with("HINO_")));
    assert!(!names.contains(&"OTHER_MCP_TOKEN"));
}

#[tokio::test]
async fn stdio_exit_reports_status_and_real_redacted_stderr_without_survivors() {
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("error.cjs");
    let pid_file = temp.path().join("child.pid");
    fs::write(
        &script,
        r#"
const fs = require('node:fs');
fs.writeFileSync(process.argv[2], String(process.pid));
fs.writeSync(2, 'fixture refused credential ' + process.env.OWN_MCP_TOKEN);
process.exit(9);
"#,
    )
    .unwrap();
    let db = Db::memory().unwrap();
    let mut config = stdio("fixture", &script, "OWN_MCP_TOKEN", "synthetic-secret");
    config.args.push(pid_file.to_string_lossy().into_owned());
    let entry = db.save_mcp_server(config).unwrap();
    let report = db.test_mcp_server(&entry.id).await.unwrap();
    assert_eq!(report.status, "error");
    let error = report.error.unwrap();
    assert!(
        error.contains("fixture refused credential <redacted>"),
        "{error}"
    );
    assert!(
        error.contains('9') && !error.contains("synthetic-secret"),
        "{error}"
    );
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    let pid = fs::read_to_string(pid_file).unwrap().parse().unwrap();
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !handle.is_null() {
            assert_eq!(WaitForSingleObject(handle, 0), WAIT_OBJECT_0);
            assert_ne!(CloseHandle(handle), 0);
        }
    }
    assert_eq!(
        db.list_mcp_servers().unwrap()[0].last_error.as_deref(),
        Some(error.as_str())
    );
}

#[test]
fn skill_review_binds_full_source_and_files_then_allows_lifecycle() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("example");
    let root = temp.path().join("config");
    fs::create_dir_all(source.join("references")).unwrap();
    let markdown = "---\nname: Example\ndescription: Demo\n---\n# Full text\n\nLast line.\n";
    fs::write(source.join("SKILL.md"), markdown).unwrap();
    fs::write(source.join("references/note.txt"), "notes").unwrap();
    let manager = SkillsManager::new(&root);
    assert!(manager.install_skill(&source, true, false, "").is_err());
    let preview = manager
        .preview_skill_source(&source.join("SKILL.md"))
        .unwrap();
    assert_eq!(preview.markdown, markdown);
    assert_eq!(Path::new(&preview.source_path), source);
    assert_eq!(preview.files, ["SKILL.md", "references/note.txt"]);
    fs::write(source.join("references/note.txt"), "changed notes").unwrap();
    assert!(manager
        .install_skill(&source, true, false, &preview.review_token)
        .is_err());
    let preview = manager.preview_skill_source(&source).unwrap();
    let installed = manager
        .install_skill(&source, true, false, &preview.review_token)
        .unwrap();
    assert!(installed.enabled);
    assert!(root.join("skills/example/SKILL.md").is_file());
    assert!(manager
        .install_skill(&source, true, false, &preview.review_token)
        .is_err());
    assert!(
        !manager
            .set_skill_enabled("example", false, None)
            .unwrap()
            .enabled
    );
    assert!(!root.join("skills/example").exists());
    assert!(root.join("skills-disabled/example/SKILL.md").is_file());
    assert!(manager.set_skill_enabled("example", true, None).is_err());
    let preview = manager.read_installed_skill("example").unwrap();
    assert!(
        manager
            .set_skill_enabled("example", true, Some(&preview.review_token))
            .unwrap()
            .enabled
    );
    assert!(root.join("skills/example/SKILL.md").is_file());
    manager.delete_skill("example").unwrap();
    assert!(manager.list_skills().unwrap().is_empty());
    assert!(!root.join("skills/example").exists());
}

#[test]
fn skill_paths_reject_parent_segments_missing_sources_and_windows_junctions() {
    let temp = tempfile::tempdir().unwrap();
    let outside = temp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("SKILL.md"), "# Example").unwrap();
    let root = temp.path().join("config");
    let manager = SkillsManager::new(&root);
    assert!(manager.preview_skill_source(temp.path()).is_err());
    assert!(manager
        .preview_skill_source(&outside.join("..").join("outside"))
        .is_err());
    assert!(manager.delete_skill("../outside").is_err());
    use std::os::windows::process::CommandExt;
    let junction = temp.path().join("junction");
    let command = format!(
        "mklink /J \"{}\" \"{}\"",
        junction.display(),
        outside.display()
    );
    let output = std::process::Command::new("cmd.exe")
        .args(["/D", "/C"])
        .raw_arg(&command)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(manager.preview_skill_source(&junction).is_err());
    assert!(manager
        .preview_skill_source(&junction.join("SKILL.md"))
        .is_err());
    fs::create_dir_all(root.join("skills")).unwrap();
    let installed = root.join("skills/outside");
    let command = format!(
        "mklink /J \"{}\" \"{}\"",
        installed.display(),
        outside.display()
    );
    assert!(std::process::Command::new("cmd.exe")
        .args(["/D", "/C"])
        .raw_arg(&command)
        .status()
        .unwrap()
        .success());
    assert!(manager.delete_skill("outside").is_err());
    assert!(outside.join("SKILL.md").is_file());
    fs::remove_dir(&installed).unwrap();
    fs::remove_dir(&junction).unwrap();
}
