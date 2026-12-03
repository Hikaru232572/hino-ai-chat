use axum::{extract::State, http::HeaderMap, response::IntoResponse, routing::post, Json, Router};
use hino_chat_core::{
    chat::{send_events, AppState},
    db::Db,
    models::{id, AgentModelInput},
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

const MODEL: &str = "claude-sonnet-4-6";
const CONTENT: &str = "attachment probe: silver paper crane";

struct Observed {
    attachment_id: String,
    leases: Mutex<Vec<PathBuf>>,
    successful_reads: Mutex<usize>,
    source_revoked: AtomicBool,
}

fn result(body: &Value, id: &str) -> Option<Value> {
    body["messages"]
        .as_array()?
        .iter()
        .filter_map(|entry| entry["content"].as_array())
        .flatten()
        .find(|part| part["type"] == "tool_result" && part["tool_use_id"] == id)
        .map(|part| part["content"].clone())
}

fn tool_data(result: &Value) -> Value {
    let text = result
        .as_str()
        .or_else(|| result[0]["text"].as_str())
        .unwrap();
    serde_json::from_str(text.split_once('\n').unwrap().1).unwrap()
}

async fn answer(
    State(observed): State<Arc<Observed>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    assert_eq!(headers["x-api-key"], "attachment-probe-key");
    let revoked = observed.source_revoked.load(Ordering::SeqCst);
    let step = if revoked {
        let wire = body.to_string();
        assert!(!wire.contains(&observed.attachment_id));
        assert!(!wire.contains(CONTENT));
        assert!(!wire.contains("已读到纸鹤。"));
        None
    } else if let Some(content) = result(&body, "toolu_native_attachment") {
        assert!(content.to_string().contains(CONTENT), "{content}");
        *observed.successful_reads.lock().unwrap() += 1;
        None
    } else if let Some(content) = result(&body, "toolu_attachment_path") {
        let data = tool_data(&content);
        let lease = PathBuf::from(data["filePath"].as_str().unwrap());
        assert!(lease.is_file());
        assert!(lease
            .components()
            .any(|part| part.as_os_str() == "attachments-turns"));
        assert_ne!(lease.file_stem().unwrap(), observed.attachment_id.as_str());
        observed.leases.lock().unwrap().push(lease.clone());
        Some((
            "Read",
            "toolu_native_attachment",
            json!({"file_path":lease}),
        ))
    } else if let Some(content) = result(&body, "toolu_attachment_catalog") {
        let data = tool_data(&content);
        assert_eq!(
            data["attachments"][0]["attachment"]["id"],
            observed.attachment_id
        );
        assert!(data["attachments"][0]["attachment"].get("path").is_none());
        Some((
            "mcp__hino_memory__read_chat_attachment",
            "toolu_attachment_path",
            json!({"attachment_id":observed.attachment_id}),
        ))
    } else {
        assert!(body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "mcp__hino_memory__list_chat_attachments"));
        Some((
            "mcp__hino_memory__list_chat_attachments",
            "toolu_attachment_catalog",
            json!({}),
        ))
    };
    let (block, delta, stop) = if let Some((name, id, input)) = step {
        (
            json!({"type":"tool_use","id":id,"name":name,"input":{}}),
            json!({"type":"input_json_delta","partial_json":input.to_string()}),
            "tool_use",
        )
    } else {
        (
            json!({"type":"text","text":""}),
            json!({"type":"text_delta","text":if revoked {"已完成。"} else {"已读到纸鹤。"}}),
            "end_turn",
        )
    };
    let events = [
        json!({"type":"message_start","message":{"id":"msg_attachments","type":"message","role":"assistant","model":MODEL,"content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        json!({"type":"content_block_start","index":0,"content_block":block}),
        json!({"type":"content_block_delta","index":0,"delta":delta}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":stop,"stop_sequence":null},"usage":{"output_tokens":3}}),
        json!({"type":"message_stop"}),
    ];
    let response = events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect::<String>();
    (
        [
            ("content-type", "text/event-stream"),
            ("request-id", "attachment-fixture"),
        ],
        response,
    )
}

struct Fixture<'a> {
    name: &'static str,
    mime: &'static str,
    bytes: &'a [u8],
}

const MEMO: Fixture<'_> = Fixture {
    name: "备忘.md",
    mime: "text/markdown",
    bytes: CONTENT.as_bytes(),
};

fn seed_attachment(
    db: &Db,
    root: &Path,
    conversation: &str,
    attachment_id: &str,
    file: Fixture<'_>,
) -> String {
    let (assistant, _, _, _) = db
        .start_turn(conversation, "claude-code", "留存以前的文件。")
        .unwrap();
    db.finish(&assistant, "知道了。", "complete", None).unwrap();
    let messages = db.messages(conversation, None).unwrap();
    let source = messages
        .iter()
        .find(|message| message.role == "user")
        .unwrap();
    let extension = file.name.rsplit_once('.').unwrap().1;
    let key = format!("{attachment_id}.{extension}");
    let storage = root.join("attachments");
    std::fs::create_dir_all(&storage).unwrap();
    std::fs::write(storage.join(&key), file.bytes).unwrap();
    let sql = rusqlite::Connection::open(root.join("chat.sqlite")).unwrap();
    sql.execute(
        "INSERT INTO attachments(id,bot_id,source_message_id,name,media_type,byte_size,storage_key,created_at)
         VALUES(?1,'hino',?2,?3,?4,?5,?6,0)",
        rusqlite::params![attachment_id, source.id, file.name, file.mime, file.bytes.len() as i64, key],
    ).unwrap();
    sql.execute(
        "INSERT INTO message_attachments(message_id,attachment_id,position) VALUES(?,?,0)",
        rusqlite::params![source.id, attachment_id],
    )
    .unwrap();
    source.id.clone()
}

#[tokio::test]
async fn saved_attachment_reaches_both_bundled_runtimes_after_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("chat.sqlite");
    let observed = Arc::new(Observed {
        attachment_id: id(),
        leases: Mutex::new(vec![]),
        successful_reads: Mutex::new(0),
        source_revoked: AtomicBool::new(false),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new()
        .route("/v1/messages", post(answer))
        .route(
            "/v1/messages/count_tokens",
            post(|| async { Json(json!({"input_tokens":20})) }),
        )
        .with_state(observed.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let db = Db::open(&path).unwrap();
    let model = db
        .save_agent_model(AgentModelInput {
            id: None,
            name: "附件探针".into(),
            provider: "custom".into(),
            base_url: format!("{origin}/v1"),
            model_id: MODEL.into(),
            api_key: Some("attachment-probe-key".into()),
        })
        .unwrap();
    db.activate_agent_model(&model.id).unwrap();
    let conversation = db.new_conversation(None).unwrap().id;
    let source = seed_attachment(
        &db,
        temp.path(),
        &conversation,
        &observed.attachment_id,
        MEMO,
    );
    let config_dir = temp.path().join("claude-config");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("settings.json"),
        r#"{"permissions":{"allow":["Read"]}}"#,
    )
    .unwrap();
    drop(db);
    let mut history_allowed = false;
    for (runtime, allow_history, revoked) in [
        ("sdk", false, false),
        ("print", false, false),
        ("sdk", true, false),
        ("print", true, false),
        ("sdk", true, true),
        ("print", true, true),
    ] {
        let db = Db::open(&path).unwrap();
        assert_eq!(
            db.messages(&conversation, None).unwrap()[0].attachments[0].id,
            observed.attachment_id
        );
        if allow_history && !history_allowed {
            let preview = db.memory_chat_authorization("hino", "claude-code").unwrap();
            db.set_memory_chat_authorization("hino", "claude-code", Some(&preview.confirmation))
                .unwrap();
            history_allowed = true;
        }
        if revoked {
            let sql = rusqlite::Connection::open(&path).unwrap();
            sql.execute(
                "INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed)
                 VALUES(?1,'hino',0,0) ON CONFLICT(message_id) DO UPDATE SET ai_allowed=0",
                [&source],
            )
            .unwrap();
        }
        observed
            .source_revoked
            .store(!allow_history || revoked, Ordering::SeqCst);
        db.set_setting("agent_runtime", runtime).unwrap();
        let state = AppState::new(Ok(db));
        let mut events = Vec::new();
        let result = tokio::time::timeout(
            Duration::from_secs(35),
            send_events(
                &state,
                &conversation,
                "claude-code",
                "请查阅此前那个附件。",
                None,
                &mut |event| {
                    events.push(event);
                    Ok(())
                },
                |_, _| async {
                    reqwest::Client::builder()
                        .no_proxy()
                        .redirect(reqwest::redirect::Policy::none())
                        .build()
                        .map_err(|err| err.to_string())
                },
            ),
        )
        .await;
        let history: Vec<_> = events
            .iter()
            .map(|event| (&event.kind, &event.error))
            .collect();
        assert!(
            result.is_ok_and(|done| done.is_ok()),
            "{runtime}: {history:?}"
        );
        assert_eq!(
            events.last().unwrap().kind,
            "finished",
            "{runtime}: {history:?}"
        );
    }
    assert_eq!(*observed.successful_reads.lock().unwrap(), 2);
    assert!(observed
        .leases
        .lock()
        .unwrap()
        .iter()
        .all(|path| !path.exists()));
    server.abort();
}

#[tokio::test]
#[ignore = "requires the opt-in loopback Magpie service and installed model"]
async fn real_magpie_reads_a_saved_attachment() {
    verify_real_magpie(
        MEMO,
        "请用当前会话的附件工具查找并实际读取已发送的备忘.md，逐字复述附件中的英文原句。",
        CONTENT,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires the opt-in loopback Magpie service, vision model and packaged PDF runtime"]
async fn real_magpie_reads_a_saved_pdf_page_as_an_image() {
    let expected = "violet compass forty seven";
    let stream = format!("BT /F1 26 Tf 55 620 Td ({expected}) Tj ET\n");
    let mut pdf = String::from("%PDF-1.4\n");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let startxref = pdf.len();
    pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{startxref}\n%%EOF\n"
    ));
    verify_real_magpie(
        Fixture {
            name: "验收.pdf",
            mime: "application/pdf",
            bytes: pdf.as_bytes(),
        },
        "请用当前会话附件工具查找并读取验收.pdf。使用工具返回的本轮文件，逐字复述第 1 页上的英文。",
        expected,
    )
    .await;
}

async fn verify_real_magpie(file: Fixture<'_>, question: &str, expected: &str) {
    let address = std::env::var("HINO_ATTACHMENT_LIVE_MAGPIE").unwrap();
    let url = reqwest::Url::parse(&address).unwrap();
    assert!(matches!(
        url.host_str(),
        Some("127.0.0.1" | "localhost" | "[::1]")
    ));
    let model_id = std::env::var("HINO_ATTACHMENT_LIVE_MODEL").unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("chat.sqlite");
    let db = Db::open(&path).unwrap();
    let model = db
        .save_agent_model(AgentModelInput {
            id: None,
            name: "附件验收模型".into(),
            provider: "custom".into(),
            base_url: format!("{}/v1", address.trim_end_matches('/')),
            model_id,
            api_key: Some(hino_chat_core::magpie::CLIENT_KEY.into()),
        })
        .unwrap();
    db.activate_agent_model(&model.id).unwrap();
    let conversation = db.new_conversation(None).unwrap().id;
    seed_attachment(&db, temp.path(), &conversation, &id(), file);
    let config = temp.path().join("claude-config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.json"),
        r#"{"permissions":{"allow":["Read"]}}"#,
    )
    .unwrap();
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute(
        "UPDATE magpie_gateway SET manual_url=? WHERE singleton=1",
        [&address],
    )
    .unwrap();
    sql.execute(
        "UPDATE agent_models SET provider='magpie',base_url=?,effort='low' WHERE id=?",
        rusqlite::params![address, model.id],
    )
    .unwrap();
    drop(sql);
    drop(db);
    let reopened = Db::open(&path).unwrap();
    let preview = reopened
        .memory_chat_authorization("hino", "claude-code")
        .unwrap();
    reopened
        .set_memory_chat_authorization("hino", "claude-code", Some(&preview.confirmation))
        .unwrap();
    let state = AppState::new(Ok(reopened));
    let mut events = Vec::new();
    tokio::time::timeout(
        Duration::from_secs(180),
        send_events(
            &state,
            &conversation,
            "claude-code",
            question,
            None,
            &mut |event| {
                events.push(event);
                Ok(())
            },
            |_, _| async {
                reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .map_err(|err| err.to_string())
            },
        ),
    )
    .await
    .expect("real Magpie timed out")
    .unwrap();
    let terminal = events.last().unwrap();
    assert_eq!(terminal.kind, "finished", "{:?}", terminal.error);
    let messages = state
        .with_db(|db| db.messages(&conversation, None))
        .unwrap();
    assert!(
        messages
            .last()
            .unwrap()
            .content
            .to_lowercase()
            .contains(expected),
        "{:?}",
        messages.last().unwrap()
    );
}
