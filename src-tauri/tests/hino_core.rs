use axum::{
    body::Body,
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use hino_chat_core::{
    baishou_host::{BaiShouHost, Config},
    chat::{send_events, AppState},
    db::Db,
    hino_core::{client::ChatModelClient, delegation},
    models::{AgentModelInput, AgentModelProfile, AvatarChange, BotInput},
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const KEY: &str = "synthetic-stage-e1-key";

async fn serve(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, server)
}

fn model(db: &Db, url: &str, name: &str, tier: &str, auth: &str) -> String {
    db.save_agent_model(AgentModelInput {
        profile: AgentModelProfile {
            endpoint_tier: tier.into(),
            auth_mode: auth.into(),
            ..Default::default()
        },
        id: None,
        name: name.into(),
        provider: "custom".into(),
        base_url: url.into(),
        model_id: name.into(),
        api_key: Some(KEY.into()),
    })
    .unwrap()
    .id
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn anthropic(model: &str, mut block: Value, input: Option<&str>, stop: &str) -> Response {
    let text = block["text"].as_str().map(str::to_owned);
    if text.is_some() {
        block["text"] = json!("");
    }
    let mut events = vec![
        json!({"type":"message_start","message":{"role":"assistant","id":"msg_fixture","model":model,
            "type":"message","content":[],"stop_reason":null,"stop_sequence":null,
            "usage":{"input_tokens":7,"output_tokens":0}}}),
        json!({"type":"content_block_start","index":0,"content_block":block}),
    ];
    if let Some(text) = text {
        events.push(json!({"type":"content_block_delta","index":0,
            "delta":{"type":"text_delta","text":text}}));
    }
    if let Some(input) = input {
        for chunk in [&input[..input.len() / 2], &input[input.len() / 2..]] {
            events.push(json!({"type":"content_block_delta","index":0,
                "delta":{"type":"input_json_delta","partial_json":chunk}}));
        }
    }
    events.extend([
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":stop,"stop_sequence":null},
            "usage":{"output_tokens":3}}),
        json!({"type":"message_stop"}),
    ]);
    let body = events
        .iter()
        .map(|v| format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap()))
        .collect::<String>();
    ([("content-type", "text/event-stream")], body).into_response()
}

fn openai(events: Vec<Value>) -> Response {
    let mut stream = "data: \n\n".to_owned();
    for event in events {
        stream.push_str(&format!("data: {event}\n\n"));
    }
    stream.push_str("data: [DONE]\n\n");
    ([("content-type", "text/event-stream")], stream).into_response()
}

async fn protocol(
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let name = body["model"].as_str().unwrap();
    let chat_completions = uri.path() == "/v1/chat/completions";
    if name == "xkey" {
        assert_eq!(headers["x-api-key"], KEY);
        assert!(!headers.contains_key("authorization"));
    } else {
        assert_eq!(headers["authorization"], format!("Bearer {KEY}"));
        assert!(!headers.contains_key("x-api-key"));
    }
    assert_eq!(body["stream"], true);
    if !chat_completions {
        assert_eq!(headers["anthropic-version"], "2023-06-01");
        assert_eq!(body["system"], "synthetic system");
    }
    if name == "error" {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error":{"message":format!("fixture quota for {KEY}")},"message":"secondary"
            })),
        )
            .into_response();
    }
    if name == "cancel" {
        let body =
            Body::from_stream(futures_util::stream::pending::<Result<&str, std::io::Error>>());
        return ([("content-type", "text/event-stream")], body).into_response();
    }
    let tool_answer = body["messages"].to_string().contains("tool reply fixture");
    match (chat_completions, tool_answer) {
        (true, true) => {
            assert_eq!(body["messages"][3]["role"], "tool");
            openai(vec![
                json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}),
                json!({"choices":[],"usage":{"prompt_tokens":7,"completion_tokens":3}}),
            ])
        }
        (true, false) => {
            assert_eq!(body["tools"][0]["function"]["name"], "lookup");
            openai(vec![
                json!({"choices":[{"delta":{"content":"part ","tool_calls":[
                    {"index":0,"id":"call_1","function":{"name":"lookup","arguments":"{\"n\":"}}]}}]}),
                json!({"choices":[{"delta":{"tool_calls":[
                    {"index":0,"id":"call_1","function":{"name":"lookup","arguments":"7}"}}]},"finish_reason":"tool_calls"}]}),
            ])
        }
        (false, true) => {
            assert_eq!(body["messages"][2]["content"][0]["tool_use_id"], "call_1");
            anthropic(name, json!({"type":"text","text":"done"}), None, "end_turn")
        }
        (false, false) => anthropic(
            name,
            json!({"type":"tool_use","id":"call_1","name":"lookup","input":{}}),
            Some(r#"{"n":7}"#),
            "tool_use",
        ),
    }
}

#[tokio::test]
async fn protocols_auth_tools_diagnostics_and_cancellation() {
    let (url, server) = serve(
        Router::new()
            .route("/v1/messages", post(protocol))
            .route("/v1/chat/completions", post(protocol)),
    )
    .await;
    let db = Db::memory().unwrap();
    let cancel = CancellationToken::new();
    let tools = [json!({"name":"lookup","input_schema":{"type":"object"}})];
    for (name, tier, auth) in [
        ("xkey", "anthropic_official", "x-api-key"),
        ("bearer", "custom_gateway", "bearer"),
        ("openai", "openai_experimental", "bearer"),
    ] {
        let id = model(&db, &url, name, tier, auth);
        let model = db.resolve_runtime_model(&id).unwrap();
        let client = ChatModelClient::new(&model, http());
        let mut messages = vec![json!({"role":"user","content":"lookup"})];
        let mut text = String::new();
        let result = client
            .turn(
                "synthetic system",
                &messages,
                &tools,
                &cancel,
                &mut |part| {
                    text.push_str(part);
                    Ok(())
                },
            )
            .await
            .unwrap();
        assert_eq!(result.text, text);
        let [call] = result.tool_calls.as_slice() else {
            panic!("{result:?}")
        };
        assert_eq!(call.id, "call_1");
        assert_eq!(call.name, "lookup");
        assert_eq!(call.input, json!({"n":7}));
        messages.push(json!({"role":"assistant","content":[
            {"type":"tool_use","id":call.id,"name":call.name,"input":call.input}
        ]}));
        messages.push(json!({"role":"user","content":[
            {"type":"tool_result","tool_use_id":call.id,"content":"tool reply fixture"}
        ]}));
        let final_turn = client
            .turn("synthetic system", &messages, &tools, &cancel, &mut |_| {
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(final_turn.text, "done");
        assert_eq!(final_turn.usage.input_tokens, Some(7));
        assert_eq!(final_turn.usage.output_tokens, Some(3));
    }

    let messages = [json!({"role":"user","content":"synthetic"})];
    let id = model(&db, &url, "error", "openai_experimental", "bearer");
    let model_error = db.resolve_runtime_model(&id).unwrap();
    let error = ChatModelClient::new(&model_error, http())
        .turn("synthetic system", &messages, &tools, &cancel, &mut |_| {
            Ok(())
        })
        .await
        .unwrap_err();
    assert!(error.contains("429") && error.contains("fixture quota for <redacted>"));
    assert!(!error.contains(KEY) && !error.contains("secondary"));

    let id = model(&db, &url, "cancel", "openai_experimental", "bearer");
    let model = db.resolve_runtime_model(&id).unwrap();
    let client = ChatModelClient::new(&model, http());
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        stop.cancel();
    });
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        client.turn("synthetic system", &messages, &tools, &cancel, &mut |_| {
            Ok(())
        }),
    )
    .await
    .unwrap();
    assert_eq!(result.unwrap_err(), "cancelled");
    server.abort();
}

#[derive(Default)]
struct TaskMock {
    child_seen: Notify,
    release: Notify,
}

async fn task_model(State(state): State<Arc<TaskMock>>, Json(body): Json<Value>) -> Response {
    let model = body["model"].as_str().unwrap();
    if model != "companion" {
        // The child is the real bundled SDK process, with this local model as its only upstream.
        assert!(body["messages"]
            .to_string()
            .contains("synthetic project research"));
        assert!(body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "Bash"));
        state.child_seen.notify_one();
        state.release.notified().await;
        let conclusion = json!({"summary":"Synthetic project complete","memory_candidates":[
            "The project uses jasmine tea.", "The project uses copper kettles.",
            "API_KEY: do-not-save", "line one\nstack trace"
        ]});
        let fenced = format!("```json\n{}\n```", conclusion);
        return anthropic(
            model,
            json!({"type":"text","text":fenced}),
            None,
            "end_turn",
        );
    }
    let tools: Vec<_> = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(tools.len(), 10);
    assert!(tools.contains(&"dispatch_agent_task"));
    assert!(tools.iter().all(|name| !matches!(
        *name,
        "Bash" | "PowerShell" | "Read" | "Write" | "Edit"
    ) && !name.starts_with("browser_")));
    if body["messages"]
        .to_string()
        .contains("child_conversation_id")
    {
        anthropic(
            model,
            json!({"type":"text","text":"Task started"}),
            None,
            "end_turn",
        )
    } else {
        anthropic(
            model,
            json!({"type":"tool_use","id":"dispatch","name":"dispatch_agent_task","input":{}}),
            Some(r#"{"title":"Tea research","prompt":"synthetic project research"}"#),
            "tool_use",
        )
    }
}

#[derive(Default)]
struct MemoryMock {
    records: Mutex<Vec<Value>>,
}
async fn memory_rpc(
    State(state): State<Arc<MemoryMock>>,
    Json(request): Json<Value>,
) -> Json<Value> {
    let params = &request["params"];
    let mut records = state.records.lock().unwrap();
    let result = match request["method"].as_str().unwrap() {
        "ping" => json!({"ok":true}),
        "config_set_model" => json!({}),
        "vault_create" => json!({"id":params["name"],"name":params["name"]}),
        "memory_store" => {
            let entry = json!({"id":format!("memory-{}",records.len()+1),"content":params["content"],
                "tags":params["tags"],"vault":params["vaultId"]});
            records.push(entry.clone());
            entry
        }
        "memory_list" => {
            json!({"records":records.iter().filter(|record| record["vault"] == params["vaultId"])
            .collect::<Vec<_>>()})
        }
        other => panic!("unexpected memory method {other}"),
    };
    Json(json!({"ok":true,"result":result}))
}

fn memory_host(root: &std::path::Path, url: &str) -> Arc<BaiShouHost> {
    let data = root.join("memory");
    std::fs::create_dir(&data).unwrap();
    let model = root.join("embed-model/Xenova/paraphrase-multilingual-MiniLM-L12-v2");
    std::fs::create_dir_all(model.join("onnx")).unwrap();
    for file in [
        "config.json",
        "tokenizer.json",
        "tokenizer_config.json",
        "onnx/model.onnx",
    ] {
        std::fs::write(model.join(file), b"fixture").unwrap();
    }
    let bundle = root.join("memory.cjs");
    std::fs::write(&bundle, format!(r#"
const http = require('node:http');
const server = http.createServer(async (req, res) => {{
  if (req.headers.authorization !== 'Bearer ' + process.env.BMB_TOKEN) {{
    res.writeHead(401).end('{{}}'); return;
  }}
  let body = '';
  for await (const chunk of req) body += chunk;
  const reply = await fetch('{url}/rpc', {{method: 'POST', headers: {{'Content-Type': 'application/json'}}, body}});
  res.writeHead(reply.status, {{'Content-Type': 'application/json'}}).end(await reply.text());
}});
server.listen(0, '127.0.0.1', () => console.log('BACKEND_READY port=' + server.address().port));
process.stdin.resume();
process.stdin.on('end', () => server.close());
"#)).unwrap();
    let embed_server = root.join("embed.cjs");
    std::fs::write(&embed_server, r#"
const http = require('node:http');
const port = Number(process.argv[2]);
http.createServer(async (req, res) => {
  if (req.headers.authorization !== 'Bearer ' + process.env.HINO_EMBED_TOKEN) {
    res.writeHead(401).end('{}'); return;
  }
  let result = {ok:true,model:process.env.EMBED_MODEL_ID};
  if (req.url === '/v1/embeddings') {
    let body = '';
    for await (const chunk of req) body += chunk;
    const {input} = JSON.parse(body);
    const items = Array.isArray(input) ? input : [input];
    result = {data:items.map((_, index) => ({index,embedding:[1, ...Array(383).fill(0)]}))};
  }
  res.setHeader('Content-Type','application/json');
  res.end(JSON.stringify(result));
}).listen(port, '127.0.0.1', () => console.log('[embed-server] listening on http://127.0.0.1:' + port + ' fixture'));
"#).unwrap();
    Arc::new(
        BaiShouHost::new(Config {
            node: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("resources/agent-sdk/node.exe"),
            bundle,
            embed_server,
            rerank_model: None,
            data_root: data,
            embed_port: 0,
            startup_timeout: Duration::from_secs(10),
            runtime_support: None,
        })
        .unwrap(),
    )
}

#[tokio::test]
async fn delegation_uses_the_agent_path_and_requires_explicit_review() {
    let root = tempfile::tempdir().unwrap();
    let mock = Arc::new(TaskMock::default());
    let memory = Arc::new(MemoryMock::default());
    let (url, server) = serve(
        Router::new()
            .route("/v1/messages", post(task_model))
            .route(
                "/v1/messages/count_tokens",
                post(|| async { Json(json!({"input_tokens":20})) }),
            )
            .with_state(mock.clone())
            .route("/rpc", post(memory_rpc).with_state(memory.clone())),
    )
    .await;
    let host = memory_host(root.path(), &url);
    let db = Db::open(&root.path().join("chat.sqlite")).unwrap();
    let worker = model(
        &db,
        &url,
        "claude-sonnet-4-6",
        "custom_gateway",
        "x-api-key",
    );
    let companion = model(&db, &url, "companion", "custom_gateway", "x-api-key");
    db.activate_agent_model(&worker).unwrap();
    db.set_hino_core_model(Some(&companion)).unwrap();
    let parent = db.new_conversation(None).unwrap();
    let explicitly_bound = db
        .new_bot_conversation_with_agent("hino", None, Some(&worker), None)
        .unwrap();
    assert_eq!(
        ChatModelClient::url(&db.resolve_hino_core_model(&explicitly_bound.id).unwrap()).unwrap(),
        format!("{url}/v1/messages")
    );
    let app = Arc::new(AppState::new(Ok(db)).with_baishou_recall(host.clone()));
    app.attach_shared_delegation().unwrap();
    let mut events = Vec::new();
    tokio::time::timeout(
        Duration::from_secs(10),
        send_events(
            &app,
            &parent.id,
            "claude-code",
            "Please delegate this check.",
            None,
            &mut |event| {
                events.push(event);
                Ok(())
            },
            |_, _| async { Ok(http()) },
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        events.last().unwrap().kind,
        "finished",
        "{:?}",
        events.last().unwrap().error
    );
    assert!(events.iter().any(|event| event
        .block
        .as_ref()
        .is_some_and(|block| block.kind == "delegated_task")));
    let get_task = || {
        app.with_db(|db| Ok(db.list_delegated_tasks(&parent.id)?.remove(0)))
            .unwrap()
    };
    tokio::time::timeout(Duration::from_secs(25), mock.child_seen.notified())
        .await
        .unwrap_or_else(|_| {
            let task = get_task();
            let active = app.active_run(task.child_conversation_id.as_deref().unwrap());
            panic!(
                "SDK never reached the local model, task {task:?}, active={}",
                active.is_some()
            );
        });
    let task = get_task();
    assert_eq!(task.status, "running");
    assert_eq!(task.agent_model_id.as_deref(), Some(worker.as_str()));
    let child = task.child_conversation_id.unwrap();
    app.with_db(|db| {
        assert!(db
            .conversations()?
            .iter()
            .any(|conversation| conversation.id == child
                && conversation.bot_id == "hino"
                && conversation.session_kind == "agent_task"));
        assert!(!db.conversation_allows_baishou(&child)?);
        assert_eq!(db.list_agent_runs(&parent.id)?[0].engine, "hino_core");
        assert_eq!(db.list_agent_runs(&child)?[0].engine, "claude_sdk");
        Ok(())
    })
    .unwrap();
    assert_eq!(
        serde_json::to_value(app.active_run(&child).unwrap().permission_mode).unwrap(),
        "requestApproval"
    );
    assert!(memory.records.lock().unwrap().is_empty());
    mock.release.notify_one();
    tokio::time::timeout(Duration::from_secs(25), async {
        while get_task().status == "running" {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let task = get_task();
    assert_eq!(task.status, "complete", "{task:?}");
    assert_eq!(task.summary_text, "Synthetic project complete");
    let facts = app
        .with_db(|db| db.list_memory_candidates("hino", Some("pending")))
        .unwrap();
    assert_eq!(facts.len(), 2, "{facts:?}");
    assert!(facts.iter().all(
        |fact| fact.source_task_id.as_deref() == Some(task.id.as_str())
            && fact.source_conversation_id.as_deref() == Some(child.as_str())
    ));
    assert!(memory.records.lock().unwrap().is_empty());
    assert_eq!(
        delegation::dismiss(&app, &facts[0].id)
            .await
            .unwrap()
            .status,
        "dismissed"
    );
    assert!(memory.records.lock().unwrap().is_empty());
    let (first, second) = tokio::join!(
        delegation::approve(&app, &host, &facts[1].id),
        delegation::approve(&app, &host, &facts[1].id)
    );
    assert_ne!(first.is_ok(), second.is_ok(), "{first:?} {second:?}");
    let stored = first.or(second).unwrap();
    assert_eq!(stored.status, "approved");
    assert_eq!(stored.baishou_memory_id.as_deref(), Some("memory-1"));
    {
        let records = memory.records.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["vault"], "hino");
    }
    host.shutdown().await.unwrap();
    server.abort();
}

#[test]
fn ordinary_sub_bot_memory_sources_are_strictly_isolated() {
    let db = Db::memory().unwrap();
    let bot = |id, name: &str, mode: Option<&str>| {
        db.save_bot(BotInput {
            id,
            name: name.into(),
            persona: String::new(),
            avatar: AvatarChange::Keep,
            memory_mode: mode.map(str::to_owned),
        })
        .unwrap()
    };
    let a = bot(None, "A", None);
    let b = bot(None, "B", Some("baishou"));
    let ca = db.new_bot_conversation(&a.id, None).unwrap();
    let cb = db.new_bot_conversation(&b.id, None).unwrap();
    let hino = db.new_conversation(None).unwrap();
    let task = db
        .new_bot_conversation_with_agent("hino", None, None, Some("agent_task"))
        .unwrap();
    assert_eq!(ca.session_kind, "bot_personal");
    assert!(!db.conversation_allows_baishou(&ca.id).unwrap());
    bot(Some(a.id.clone()), "A", Some("baishou"));
    assert!(db.baishou_source_allowed(&a.id, &ca.id, None).unwrap());
    assert!(db.baishou_source_allowed(&b.id, &cb.id, None).unwrap());
    for (bot, other) in [
        ("hino", &ca.id),
        (&a.id, &hino.id),
        (&a.id, &cb.id),
        (&b.id, &ca.id),
        ("hino", &task.id),
    ] {
        assert!(!db.baishou_source_allowed(bot, other, None).unwrap());
    }
}
