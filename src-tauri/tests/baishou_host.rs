#![cfg(not(feature = "legacy-memory"))]

use hino_chat_core::{
    baishou_host::{BaiShouHost, Config},
    db::Db,
    models::{AvatarChange, BotInput},
};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    process::{Command, Stdio},
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

fn bot_input(id: Option<String>, name: &str) -> BotInput {
    BotInput {
        id,
        name: name.into(),
        persona: String::new(),
        avatar: AvatarChange::Keep,
    }
}

fn process(pid: u32) -> OwnedHandle {
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid) };
    assert!(!handle.is_null());
    unsafe { OwnedHandle::from_raw_handle(handle) }
}

fn wait_for_exit(handle: &OwnedHandle) {
    assert_eq!(
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 5000) },
        0
    );
}

fn contains_id(rows: &Value, id: &str) -> bool {
    rows.as_array().unwrap().iter().any(|row| {
        ["id", "sourceId", "messageId"]
            .iter()
            .any(|key| row[key] == id)
    })
}

fn mapping(data_root: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(data_root.join("bot-vaults.json")).unwrap()).unwrap()
}

#[test]
fn release_config_simplifies_tauri_resource_paths_for_node() {
    let config = Config::release(
        Path::new(r"\\?\C:\Program Files\Hino"),
        Path::new(r"C:\Test Profile"),
    )
    .unwrap();
    assert_eq!(
        config.node,
        Path::new(r"C:\Program Files\Hino\resources\agent-sdk\node.exe")
    );
    assert_eq!(
        config.bundle,
        Path::new(r"C:\Program Files\Hino\resources\baishou\runtime\dist\index.cjs")
    );
    assert_eq!(
        config.runtime_support.as_deref(),
        Some(Path::new(r"C:\Program Files\Hino\resources\baishou\runtime\support"))
    );
}

#[tokio::test]
#[ignore = "requires the built BaiShou bundle and local ONNX files"]
async fn shutdown_immediately_after_startup_releases_the_backend_lock() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::development(temp.path()).unwrap();
    for _ in 0..4 {
        let host = BaiShouHost::new(config.clone()).unwrap();
        host.status().await.unwrap();
        host.shutdown().await.unwrap();
        assert!(!config.data_root.join(".bmb.lock").exists());
    }
}

#[tokio::test]
#[ignore = "requires the built BaiShou bundle and local ONNX files"]
async fn real_embedding_manual_memory_lifecycle() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::development(temp.path()).unwrap();
    // Hold the configured port to exercise the single collision fallback.
    let occupied = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let config = Config {
        embed_port: occupied.local_addr().unwrap().port(),
        ..config
    };
    let data_root = config.data_root.clone();
    let host = BaiShouHost::new(config.clone()).unwrap();
    let status = host.status().await.unwrap();
    assert_ne!(status.embedding_port, config.embed_port);
    assert_ne!(status.port, status.embedding_port);
    let backend = process(status.pid);
    let embedding = process(status.embedding_pid);
    let unauthenticated = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("http://127.0.0.1:{}/rpc", status.port))
        .json(&serde_json::json!({"method":"ping","params":{}}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthenticated.status().as_u16(), 401);

    let db = Db::memory().unwrap();
    let a = db.save_bot(bot_input(None, "Synthetic A")).unwrap();
    let b = db.save_bot(bot_input(None, "Synthetic B")).unwrap();
    let a_text = "Synthetic record A: the amethyst telescope tracks Saturn.";
    let b_text = "Synthetic record B: the copper kettle boils water.";
    let (a_store, a_list, b_store) = tokio::join!(
        host.store(&a.id, a_text, Some(vec!["synthetic".into()])),
        host.list(&a.id),
        host.store(&b.id, b_text, None),
    );
    a_list.unwrap();
    let a_store = a_store.unwrap();
    let b_store = b_store.unwrap();
    assert_eq!(a_store["action"], "stored");
    assert_eq!(b_store["action"], "stored");
    let a_id = a_store["id"].as_str().unwrap();
    let b_id = b_store["id"].as_str().unwrap();
    let initial_mapping = mapping(&data_root);
    assert_eq!(initial_mapping.as_object().unwrap().len(), 2);
    assert_eq!(initial_mapping[&a.id]["vaultName"], a.id);
    assert_eq!(initial_mapping[&b.id]["vaultName"], b.id);
    assert_ne!(
        initial_mapping[&a.id]["vaultId"],
        initial_mapping[&b.id]["vaultId"]
    );
    let registry = std::fs::read_to_string(data_root.join("Vaults/vault_registry.json")).unwrap();
    assert_eq!(
        registry
            .matches(&format!(
                r#""{}""#,
                initial_mapping[&a.id]["vaultId"].as_str().unwrap()
            ))
            .count(),
        1
    );

    for (bot_id, query, own, other) in [(&a.id, a_text, a_id, b_id), (&b.id, b_text, b_id, a_id)] {
        let list = host.list(bot_id).await.unwrap();
        assert!(contains_id(&list["records"], own));
        assert!(!contains_id(&list["records"], other));
        let result = host.search(bot_id, query, Some(5)).await.unwrap();
        for branch in ["vector", "keyword"] {
            assert!(contains_id(&result[branch], own), "{branch}: {result}");
            assert!(!contains_id(&result[branch], other), "{branch}: {result}");
        }
    }
    // Searching for the other bot's exact text cannot cross the vault boundary.
    let cross = host.search(&b.id, a_text, None).await.unwrap();
    assert!(!contains_id(&cross["vector"], a_id));
    assert!(!contains_id(&cross["keyword"], a_id));

    let renamed = db
        .save_bot(bot_input(Some(a.id.clone()), "Renamed Synthetic A"))
        .unwrap();
    assert_eq!(renamed.id, a.id);
    assert!(contains_id(
        &host.list(&renamed.id).await.unwrap()["records"],
        a_id
    ));
    assert_eq!(mapping(&data_root), initial_mapping);
    assert_eq!(host.delete(&a.id, a_id).await.unwrap()["deleted"], true);
    assert!(!contains_id(
        &host.list(&a.id).await.unwrap()["records"],
        a_id
    ));
    let deleted = host.search(&a.id, a_text, None).await.unwrap();
    assert!(!contains_id(&deleted["vector"], a_id));
    assert!(!contains_id(&deleted["keyword"], a_id));
    host.shutdown().await.unwrap();
    wait_for_exit(&backend);
    wait_for_exit(&embedding);
    assert!(!data_root.join(".bmb.lock").exists());
    assert!(!data_root.join("Vaults/.bmb.lock").exists());

    let restarted = BaiShouHost::new(config).unwrap();
    assert!(contains_id(
        &restarted.list(&b.id).await.unwrap()["records"],
        b_id
    ));
    assert!(!contains_id(
        &restarted.list(&a.id).await.unwrap()["records"],
        a_id
    ));
    assert_eq!(mapping(&data_root), initial_mapping);
    let (stored_while_closing, shutdown) = tokio::join!(
        restarted.store(&b.id, "Synthetic final record: a granite compass.", None),
        restarted.shutdown()
    );
    let stored_while_closing = stored_while_closing.unwrap();
    shutdown.unwrap();
    assert_eq!(stored_while_closing["action"], "stored");
    assert!(!data_root.join(".bmb.lock").exists());
}

#[tokio::test]
#[ignore = "requires the built BaiShou bundle and local ONNX files"]
async fn recall_finds_tagged_short_facts_by_body_and_drops_revoked_sources() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config {
        embed_port: 0,
        ..Config::development(temp.path()).unwrap()
    };
    let host = BaiShouHost::new(config).unwrap();
    host.status().await.unwrap();
    let source = "2cee1a71-8eaa-447a-8317-35c49de44b50";
    let message = "eefae78d-4d75-420a-98c2-a180d6e47084";
    let tags = vec![
        "auto".into(),
        format!("src:conversation:{source}"),
        format!("src:message:{message}"),
        format!("src:fact:{message}:1"),
    ];
    let stored = host
        .store("synthetic-a", "用户喜欢玩原神。", Some(tags))
        .await
        .unwrap();
    host.store("synthetic-b", "用户喜欢玩星露谷物语。", None)
        .await
        .unwrap();

    let recall = host.memory_recall("synthetic-a", "我喜欢玩什么").await;
    let recall = recall.expect("tagged short fact should be found on the first cross-session query");
    assert!(recall.contains("原神"));
    assert!(!recall.contains("星露谷物语"));
    assert!(!recall.contains("src:"));
    assert!(host
        .memory_recall("synthetic-a", "怎么更换笔记本硬盘？")
        .await
        .is_none());
    let id = stored["id"].as_str().unwrap();
    assert_eq!(host.delete("synthetic-a", id).await.unwrap()["deleted"], true);
    assert!(host.memory_recall("synthetic-a", "我喜欢玩什么").await.is_none());
    assert!(host
        .memory_recall("synthetic-b", "用户喜欢玩星露谷物语。")
        .await
        .unwrap()
        .contains("星露谷物语"));

    let tail = "The registration cabinet has the numbered brass latch Fjord 87. It is used to open the model railway control panel.";
    let text = format!("{}{tail}", "The monthly bulletin describes curtains and paper. ".repeat(7));
    host.store("synthetic-a", &text, None).await.unwrap();
    let block = host.memory_recall("synthetic-a", tail).await.unwrap();
    assert!(block.contains(tail), "{block}");
    assert!(block.chars().count() <= 400);
    host.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the built BaiShou bundle and an explicitly configured local pairwise ONNX model"]
async fn local_reranker_rejects_topic_overlap_and_keeps_answerable_memory() {
    let temp = tempfile::tempdir().unwrap();
    let config = if let Some(resources) = std::env::var_os("HINO_BAISHOU_TEST_RELEASE_DIR") {
        Config::release(Path::new(&resources), temp.path()).unwrap()
    } else {
        Config { embed_port: 0, ..Config::development(temp.path()).unwrap() }
    };
    assert!(config.rerank_model.is_some());
    let host = BaiShouHost::new(config).unwrap();
    host.status().await.unwrap();
    let own = host.store("synthetic-a", "用户的交通票据收在黑色袋子里。", None).await.unwrap();
    host.store("synthetic-b", "用户的交通票据收在黄色盒子里。", None).await.unwrap();

    assert!(host.memory_recall("synthetic-a", "交通票据怎样报销？").await.is_none());
    host.store(
        "synthetic-c",
        "用户的海星影印仪通过右侧按钮长按六秒进入校准。",
        None,
    )
    .await
    .unwrap();
    for query in ["海星影印仪怎么拆后盖？", "教我一下，海星影印仪怎么拆后盖？"] {
        assert!(host.memory_recall("synthetic-c", query).await.is_none());
    }
    for query in ["海星影印仪怎么校准？", "请告诉我，海星影印仪怎么校准？"] {
        assert!(host.memory_recall("synthetic-c", query).await.unwrap().contains("长按六秒"));
    }
    host.store(
        "synthetic-d",
        "用户周三固定在白塔公交站接南南。",
        None,
    )
    .await
    .unwrap();
    host.store(
        "synthetic-d",
        "用户接南南的时间是下午六点十分。",
        None,
    )
    .await
    .unwrap();
    let location_only = host.memory_recall("synthetic-d", "我在哪接南南？").await.unwrap();
    assert!(location_only.contains("白塔公交站"));
    assert!(!location_only.contains("六点十分"), "{location_only}");
    let both = host.memory_recall("synthetic-d", "我接南南去哪儿，几点到？").await.unwrap();
    assert!(both.contains("白塔公交站") && both.contains("六点十分"), "{both}");

    let question = "我出行的票据放哪里？";
    let (recall, other) = tokio::join!(
        host.memory_recall("synthetic-a", question),
        host.memory_recall("synthetic-b", question),
    );
    let recall = recall.unwrap();
    assert!(recall.contains("黑色袋子"));
    assert!(!recall.contains("黄色盒子"));
    let other = other.unwrap();
    assert!(other.contains("黄色盒子"));
    assert!(!other.contains("黑色袋子"));
    assert_eq!(host.delete("synthetic-a", own["id"].as_str().unwrap()).await.unwrap()["deleted"], true);
    assert!(host.memory_recall("synthetic-a", question).await.is_none());
    assert!(host.memory_recall("synthetic-b", question).await.unwrap().contains("黄色盒子"));
    host.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the built BaiShou bundle and local ONNX files"]
async fn killed_backend_reports_stale_lock_and_requires_explicit_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config {
        embed_port: 0,
        ..Config::development(temp.path()).unwrap()
    };
    let host = BaiShouHost::new(config.clone()).unwrap();
    let status = host.status().await.unwrap();
    let stored = host
        .store(
            "synthetic-stale",
            "Synthetic recovery record: basalt.",
            None,
        )
        .await
        .unwrap();
    let competing = BaiShouHost::new(config.clone()).unwrap();
    assert_eq!(
        competing.status().await.unwrap_err().code,
        "DATA_ROOT_IN_USE"
    );
    let backend = process(status.pid);
    assert_ne!(unsafe { TerminateProcess(backend.as_raw_handle(), 1) }, 0);
    wait_for_exit(&backend);
    let exited = host.list("synthetic-stale").await.unwrap_err();
    assert_eq!(exited.code, "BACKEND_EXITED");
    let stale = host.status().await.unwrap_err();
    assert_eq!(stale.code, "STALE_LOCK");
    assert_eq!(stale.pid, Some(status.pid));
    assert_eq!(stale.data_dir.as_deref(), Some(config.data_root.as_path()));
    assert_eq!(host.status().await.unwrap_err().code, "STALE_LOCK");
    assert!(config.data_root.join(".bmb.lock").exists());
    assert!(host.clear_stale_lock_and_restart(false).await.is_err());
    assert!(config.data_root.join(".bmb.lock").exists());
    host.clear_stale_lock_and_restart(true).await.unwrap();
    let list = host.list("synthetic-stale").await.unwrap();
    assert!(contains_id(
        &list["records"],
        stored["id"].as_str().unwrap()
    ));
    host.shutdown().await.unwrap();
    assert!(!config.data_root.join(".bmb.lock").exists());
    competing.status().await.unwrap();
    competing.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "requires the built BaiShou bundle and local ONNX files"]
async fn missing_embedding_server_and_model_are_errors() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::development(temp.path()).unwrap();
    let missing = BaiShouHost::new(Config {
        embed_server: temp.path().join("missing.cjs"),
        ..config.clone()
    })
    .unwrap();
    assert_eq!(
        missing
            .store("synthetic-missing", "Synthetic text", None)
            .await
            .unwrap_err()
            .code,
        "EMBED_SERVER_MISSING"
    );
    let script = temp.path().join("embed-server.cjs");
    std::fs::copy(&config.embed_server, &script).unwrap();
    let no_model = BaiShouHost::new(Config {
        embed_server: script,
        ..config
    })
    .unwrap();
    assert_eq!(
        no_model
            .search("synthetic-missing", "Synthetic text", None)
            .await
            .unwrap_err()
            .code,
        "EMBED_MODEL_MISSING"
    );
}

#[tokio::test]
#[ignore = "requires the built BaiShou bundle and local ONNX files"]
async fn killed_embedding_invalidates_readiness() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config {
        embed_port: 0,
        ..Config::development(temp.path()).unwrap()
    };
    let root = config.data_root.clone();
    let host = BaiShouHost::new(config).unwrap();
    let status = host.status().await.unwrap();
    let backend = process(status.pid);
    let embedding = process(status.embedding_pid);
    assert_ne!(unsafe { TerminateProcess(embedding.as_raw_handle(), 1) }, 0);
    wait_for_exit(&embedding);
    assert_eq!(host.status().await.unwrap_err().code, "EMBED_EXITED");
    wait_for_exit(&backend);
    assert!(!root.join(".bmb.lock").exists());
    host.status().await.unwrap();
    host.shutdown().await.unwrap();
}

#[test]
#[ignore = "requires the built BaiShou bundle and local ONNX files"]
fn host_crash_reaps_both_children() {
    let temp = tempfile::tempdir().unwrap();
    let mut host = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_host_child", "--nocapture"])
        .env("HINO_BAISHOU_TEST_CRASH_HOST", temp.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let children = BufReader::new(host.stdout.take().unwrap())
        .lines()
        .find_map(|line| {
            let line = line.unwrap();
            let (backend, embedding) =
                line.strip_prefix("CRASH_FIXTURE_READY ")?.split_once(' ')?;
            Some((
                process(backend.parse().unwrap()),
                process(embedding.parse().unwrap()),
            ))
        });
    let killed = host.kill();
    let _ = host.wait();
    killed.unwrap();
    let (backend, embedding) = children.expect("fixture failed to start both children");
    wait_for_exit(&backend);
    wait_for_exit(&embedding);
}

#[tokio::test]
async fn crash_host_child() {
    let Some(path) = std::env::var_os("HINO_BAISHOU_TEST_CRASH_HOST") else {
        return;
    };
    let config = Config {
        embed_port: 0,
        ..Config::development(Path::new(&path)).unwrap()
    };
    let host = BaiShouHost::new(config).unwrap();
    let status = host.status().await.unwrap();
    println!(
        "CRASH_FIXTURE_READY {} {}",
        status.pid, status.embedding_pid
    );
    // A deadline keeps the fixture from hanging if its test parent dies.
    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    host.shutdown().await.unwrap();
}
