//! G-4: isolated SQLite + controlled proposals. Never accesses installed data.
#![cfg(feature = "legacy-memory")]
use hino_chat_core::{db::Db, memory::*, models::*};
use rusqlite::{params, Connection};
fn count(sql: &Connection, table: &str) -> i64 {
    sql.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    db: Db,
    sql: Connection,
    model: String,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.sqlite");
        let db = Db::open(&path).unwrap();
        let sql = Connection::open(&path).unwrap();
        sql.execute_batch("PRAGMA foreign_keys=ON; INSERT INTO bots(id,name,persona,created_at,updated_at) VALUES('a','A','A','now','now'),('b','B','B','now','now'); INSERT INTO conversations(id,title,bot_id,updated_at) VALUES('c','C','a','now'),('b-c','B','b','now');").unwrap();
        let p = db
            .save_provider(ProviderInput {
                id: None,
                name: "mock".into(),
                base_url: "http://127.0.0.1:9/v1".into(),
                api_key: None,
                models: vec![ModelInput {
                    id: None,
                    model_id: "organizer".into(),
                    name: "organizer".into(),
                }],
            })
            .unwrap();
        let model = p.models[0].id.clone();
        db.save_chat_profile(
            &model,
            hino_chat_core::context::ModelProfile {
                output_parameter: Some("max_tokens".into()),
                output_limit: Some(1024),
                ..Default::default()
            },
        )
        .unwrap();
        Self {
            _dir: dir,
            path,
            db,
            sql,
            model,
        }
    }
    fn enable(&self) {
        self.db
            .configure_memory("a", Some(&self.model), true)
            .unwrap();
    }
    fn turn(&self, n: i64, text: &str, status: &str) {
        self.sql.execute("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES(?,'c',?,'user',?,'complete','','2026-10-24T00:00:00+08:00')",params![format!("u{n}"),format!("t{n}"),text]).unwrap();
        self.sql.execute("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES(?,'c',?,'assistant','收到',?,'','2026-10-24T00:00:00+08:00')",params![format!("a{n}"),format!("t{n}"),status]).unwrap();
    }
    fn claim(&self) -> ExecutionInput {
        self.db.enqueue_memory_jobs(1_793_000_000).unwrap();
        self.db
            .claim_memory_job("session", chrono::Utc::now().timestamp())
            .unwrap()
            .unwrap()
    }
    fn count(&self, table: &str) -> i64 {
        self.sql
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
}
fn proposal(input: &ExecutionInput, text: &str) -> MemoryProposal {
    MemoryProposal {
        protocol_version: 1,
        job_id: input.job_id.clone(),
        changes: vec![MemoryChange {
            action: ChangeAction::Add,
            target: None,
            draft: MemoryDraft::fact(
                text,
                vec![SourceInput::Message {
                    message_id: "u1".into(),
                    support: SupportKind::Full,
                }],
            ),
            evidence_quote: Some("喜欢无糖咖啡".into()),
            reason: ChangeReason::Durable,
            time_evidence: Default::default(),
        }],
    }
}

fn timed_proposal(input: &ExecutionInput, quote: &str, content: &str) -> MemoryProposal {
    let mut p = proposal(input, content);
    p.changes[0].evidence_quote = Some(quote.into());
    p.changes[0].draft.occurred_start = Some("2026-10-24T13:14:15+08:00".into());
    p.changes[0].draft.time_precision = "instant".into();
    p.changes[0].draft.time_zone = Some("+08:00".into());
    p
}

#[tokio::test]
async fn legacy_organizer_settings_do_not_authorize_remote_content() {
    let f = Fixture::new();
    f.sql.execute("INSERT INTO memory_settings(bot_id,model_entry_id,enabled) VALUES('a',?,1)", [&f.model]).unwrap();
    f.sql.execute("UPDATE bot_memory_state SET auto_from_seq=0 WHERE bot_id='a'", []).unwrap();
    f.turn(1, "只允许本地保存的合成正文", "complete");
    let input = f.claim();
    let endpoint = f.db.chat_endpoint(&input.model_entry_id).unwrap();
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    let result = hino_chat_core::dispatch::RequestDispatcher::dispatch_memory(
        &state, &input, &endpoint, &tokio_util::sync::CancellationToken::new(),
        |_, _| async { panic!("legacy configuration is not a content grant") },
    ).await;
    assert!(matches!(result, Err(ExecutionError::ConsentRequired)));
    assert_eq!(count(&f.sql, "memory_attempts"), 0);
}

#[tokio::test]
async fn live_organizer_authorization_neither_rebinds_the_target_nor_includes_backfill() {
    let f = Fixture::new();
    f.turn(1, "仅用于旧范围验证的合成正文", "complete");
    f.enable();
    f.sql.execute("INSERT INTO memory_backfill_consent(consent_id,bot_id,conversation_id,from_seq,to_seq,consumed_seq,created_at)
                  VALUES('legacy-range','a','c',0,2,0,'2025-01-01T00:00:00Z')", []).unwrap();
    let input = f.claim();
    let endpoint = f.db.chat_endpoint(&input.model_entry_id).unwrap();
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    let backfill = hino_chat_core::dispatch::RequestDispatcher::dispatch_memory(
        &state, &input, &endpoint, &tokio_util::sync::CancellationToken::new(),
        |_, _| async { panic!("live purpose must not release old history") },
    ).await;
    assert!(matches!(backfill, Err(ExecutionError::ConsentRequired)));
    state.with_db(|db| db.authorize_memory_backfill("a", "c", 0, 2)).unwrap();
    let mut other_endpoint = endpoint;
    other_endpoint.url = "http://127.0.0.1:7/v1/chat/completions".into();
    let other = hino_chat_core::dispatch::RequestDispatcher::dispatch_memory(
        &state, &input, &other_endpoint, &tokio_util::sync::CancellationToken::new(),
        |_, _| async { panic!("authorizing a range must not rebind the destination") },
    ).await;
    assert!(matches!(other, Err(ExecutionError::ConsentRequired)));
    assert_eq!(count(&f.sql, "memory_attempts"), 0);
}

fn stored_diagnostics(f: &Fixture, job: &str) -> serde_json::Value {
    let json: String = f
        .sql
        .query_row(
            "SELECT result_json FROM memory_jobs WHERE job_id=?",
            [job],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str::<serde_json::Value>(&json).unwrap()["diagnostics"].clone()
}

#[test]
fn j_diagnostics_model_empty_is_distinct_from_policy_empty() {
    for filtered in [false, true] {
        let f = Fixture::new();
        f.enable();
        f.turn(1, "喜欢无糖咖啡", "complete");
        let input = f.claim();
        let mut p = proposal(&input, "喜欢无糖咖啡");
        if filtered {
            p.changes[0].reason = ChangeReason::Ordinary;
        } else {
            p.changes.clear();
        }
        // Synthetic parsed model response; no API client or real configuration.
        let response = serde_json::to_string(&p).unwrap();
        let parsed = serde_json::from_str(&response).unwrap();
        let plan = UpdatePolicy::validate(&input, parsed).unwrap();
        f.db.commit_memory_job(&input, plan).unwrap();
        let d = stored_diagnostics(&f, &input.job_id);
        assert_eq!(d["parsed_proposals"], if filtered { 1 } else { 0 });
        assert_eq!(d["effective_proposals"], 0);
        assert_eq!(d["saved_or_linked_memories"], 0);
        assert_eq!(d["job_id"], input.job_id);
        assert_eq!(
            d["filtered"],
            if filtered {
                serde_json::json!({"ordinary":1})
            } else {
                serde_json::json!({})
            }
        );
        assert_eq!(f.count("memory_items"), 0);
        assert!(!d.to_string().contains("咖啡"));
        assert!(!d.to_string().contains("recorded_at"));
    }
}

#[test]
fn j_diagnostics_counts_every_existing_skip_and_saved_or_linked_memory() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let mut p = proposal(&input, "喜欢无糖咖啡");
    p.changes.push(p.changes[0].clone());
    let mut ordinary = p.changes[0].clone();
    ordinary.reason = ChangeReason::Ordinary;
    p.changes.push(ordinary);
    let mut episode = p.changes[0].clone();
    episode.draft.kind = MemoryKind::Episode;
    p.changes.push(episode);
    let parsed = serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap();
    let receipt =
        f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, parsed).unwrap())
            .unwrap();
    let d = stored_diagnostics(&f, &input.job_id);
    assert_eq!(d["parsed_proposals"], 4);
    assert_eq!(
        d["filtered"],
        serde_json::json!({"ordinary":1,"episode_reason":1,"duplicate_in_proposal":1})
    );
    assert_eq!(d["effective_proposals"], 1);
    assert_eq!(d["saved_or_linked_memories"], 1);
    assert_eq!(f.count("memory_items"), 1);
    assert!(!d.to_string().contains("咖啡"));
    // Linking an existing fact is still counted, without inventing a new row.
    f.turn(2, "喜欢无糖咖啡", "complete");
    let next = f.claim();
    let mut p = proposal(&next, "喜欢无糖咖啡");
    p.changes[0].draft.sources = vec![SourceInput::Message {
        message_id: "u2".into(),
        support: SupportKind::Full,
    }];
    let linked =
        f.db.commit_memory_job(&next, UpdatePolicy::validate(&next, p).unwrap())
            .unwrap();
    assert_eq!(linked.memory_ids, receipt.memory_ids);
    assert_eq!(
        stored_diagnostics(&f, &next.job_id)["saved_or_linked_memories"],
        1
    );
    assert_eq!(f.count("memory_items"), 1);
}

#[tokio::test]
async fn j_diagnostics_production_worker_persists_counts_and_field_downgrade_without_text() {
    use std::io::{Read, Write};
    for case in [
        "empty",
        "ordinary",
        "valid",
        "time_downgraded",
        "windows",
        "watercolor",
        "forged",
    ] {
        let f = Fixture::new();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        f.sql
            .execute(
                "UPDATE providers SET base_url=?",
                [format!("http://127.0.0.1:{port}/v1")],
            )
            .unwrap();
        f.enable();
        let quote = match case {
            "windows" => "我长期使用 Windows 电脑开发软件，这是我一直以来的使用习惯。",
            "watercolor" => {
                "我计划长期学习水彩画，希望以后能独立画出风景作品，不过目前还没有正式开始学习。"
            }
            _ => "喜欢无糖咖啡",
        };
        let content = match case {
            "windows" => "用户长期使用 Windows 电脑开发软件，这是一直以来的使用习惯。",
            "watercolor" => {
                "用户计划长期学习水彩画，希望以后能独立画出风景作品，目前尚未正式开始学习。"
            }
            _ => quote,
        };
        f.turn(1, quote, "complete");
        let input = f.claim();
        let mut p = proposal(&input, content);
        p.changes[0].evidence_quote = Some(quote.into());
        match case {
            "empty" => p.changes.clear(),
            "ordinary" => p.changes[0].reason = ChangeReason::Ordinary,
            "time_downgraded" | "windows" | "watercolor" => {
                p.protocol_version = 2;
                p.changes[0].draft.occurred_start =
                    Some(input.messages[0].source.recorded_at.clone());
                p.changes[0].draft.time_precision = "instant".into();
                if case == "watercolor" {
                    p.changes[0].draft.epistemic = Epistemic::Plan;
                }
            }
            "forged" => p.changes[0].evidence_quote = Some("invented quote".into()),
            _ => {}
        }
        let body=serde_json::json!({"choices":[{"message":{"content":serde_json::to_string(&p).unwrap()},"finish_reason":"stop"}],"usage":{"prompt_tokens":80,"completion_tokens":30}}).to_string();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < std::time::Duration::from_secs(5) =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(10))
                    }
                    Err(e) => panic!("local mock accept: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut raw = vec![];
            let mut buf = [0; 8192];
            loop {
                let n = socket.read(&mut buf).unwrap();
                assert!(n > 0);
                raw.extend_from_slice(&buf[..n]);
                if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&raw[..i]);
                    let len: usize = headers
                        .lines()
                        .find_map(|line| {
                            line.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap();
                    if raw.len() >= i + 4 + len {
                        break;
                    }
                }
            }
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        });
        let state = hino_chat_core::chat::AppState::new(Ok(f.db));
        let cancel = tokio_util::sync::CancellationToken::new();
        state
            .register_memory_work(input.clone(), cancel.clone())
            .unwrap();
        state.run_memory_work(input.clone(), cancel).await;
        server.join().unwrap();
        let (status, result): (String, String) = f
            .sql
            .query_row(
                "SELECT status,result_json FROM memory_jobs WHERE job_id=?",
                [&input.job_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let d = serde_json::from_str::<serde_json::Value>(&result).unwrap()["diagnostics"].clone();
        let should_save = !["empty", "ordinary", "forged"].contains(&case);
        assert_eq!(d["parsed_proposals"], if case == "empty" { 0 } else { 1 });
        assert_eq!(d["effective_proposals"], if should_save { 1 } else { 0 });
        if case == "forged" {
            assert_eq!(status, "paused");
            assert_eq!(d["policy_error"], "validation_rejected");
            assert_eq!(d["saved_or_linked_memories"], serde_json::Value::Null);
            assert_eq!(count(&f.sql, "memory_progress"), 0);
        } else {
            assert_eq!(status, "succeeded");
            assert_eq!(d["policy_error"], serde_json::Value::Null);
            assert_eq!(
                d["saved_or_linked_memories"],
                if should_save { 1 } else { 0 }
            );
        }
        assert_eq!(
            count(&f.sql, "memory_items"),
            if should_save { 1 } else { 0 }
        );
        if should_save {
            let (saved, epistemic, occurred): (String, String, Option<String>) = f
                .sql
                .query_row(
                    "SELECT content,epistemic,occurred_start FROM memory_items",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(saved, content);
            assert_eq!(
                epistemic,
                if case == "watercolor" {
                    "plan"
                } else {
                    "asserted"
                }
            );
            assert_eq!(occurred, None);
            assert_eq!(
                d["time_fields_cleared"],
                if case == "valid" { 0 } else { 1 }
            );
        }
        assert_eq!(count(&f.sql, "memory_attempts"), 1);
        assert!(!result.contains("咖啡"));
        assert!(!result.contains("messages"));
        assert!(!result.contains("api_key"));
        assert!(!result.contains("Windows"));
        assert!(!result.contains("水彩"));
    }
}

#[test]
fn j_diagnostics_old_receipts_replay_unchanged_and_stale_worker_cannot_overwrite() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let legacy =
        serde_json::json!({"job_id":input.job_id,"memory_ids":[],"consumed_seq":2}).to_string();
    f.sql
        .execute(
            "UPDATE memory_jobs SET status='succeeded',result_json=? WHERE job_id=?",
            params![legacy, input.job_id],
        )
        .unwrap();
    let (plan, d) =
        UpdatePolicy::validate_with_diagnostics(&input, proposal(&input, "喜欢无糖咖啡"));
    assert!(f.db.record_memory_diagnostics(&input, &d).is_err());
    let receipt = f.db.commit_memory_job(&input, plan.unwrap()).unwrap();
    assert!(receipt.diagnostics.is_none());
    assert_eq!(
        f.sql
            .query_row(
                "SELECT result_json FROM memory_jobs WHERE job_id=?",
                [input.job_id],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        legacy
    );
    assert_eq!(f.count("memory_items"), 0);
}

#[test]
fn j_diagnostics_pending_duplicate_does_not_claim_a_saved_or_linked_memory() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let first =
        f.db.commit_memory_job(
            &input,
            UpdatePolicy::validate(&input, proposal(&input, "喜欢无糖咖啡")).unwrap(),
        )
        .unwrap();
    f.turn(2, "喜欢无糖咖啡", "complete");
    let next = f.claim();
    let mut p = proposal(&next, "喜欢无糖咖啡");
    p.changes[0].reason = ChangeReason::Uncertain;
    p.changes[0].draft.sources = vec![SourceInput::Message {
        message_id: "u2".into(),
        support: SupportKind::Full,
    }];
    let second =
        f.db.commit_memory_job(&next, UpdatePolicy::validate(&next, p).unwrap())
            .unwrap();
    assert_eq!(second.memory_ids, first.memory_ids);
    assert_eq!(f.count("memory_sources"), 1);
    assert_eq!(
        stored_diagnostics(&f, &next.job_id)["effective_proposals"],
        1
    );
    assert_eq!(
        stored_diagnostics(&f, &next.job_id)["saved_or_linked_memories"],
        0
    );
}

#[test]
fn j_diagnostics_rollback_never_claims_a_saved_memory_or_advances_cursor() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let (plan, diagnostics) =
        UpdatePolicy::validate_with_diagnostics(&input, proposal(&input, "喜欢无糖咖啡"));
    f.db.record_memory_diagnostics(&input, &diagnostics)
        .unwrap();
    f.sql.execute_batch("CREATE TRIGGER reject_commit BEFORE UPDATE OF result_json ON memory_jobs WHEN NEW.status='succeeded' BEGIN SELECT RAISE(ABORT,'synthetic transaction failure'); END;").unwrap();
    assert!(f.db.commit_memory_job(&input, plan.unwrap()).is_err());
    f.db.fail_memory_job(
        &input,
        ExecutionError::Stale,
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    let d = stored_diagnostics(&f, &input.job_id);
    assert_eq!(d["parsed_proposals"], 1);
    assert_eq!(d["effective_proposals"], 1);
    assert_eq!(d["saved_or_linked_memories"], serde_json::Value::Null);
    assert_eq!(f.count("memory_items"), 0);
    assert_eq!(f.count("memory_progress"), 0);
}

#[test]
fn j_consent_duplicate_pending_and_completed_never_enqueue_twice() {
    let f = Fixture::new();
    f.turn(1, "喜欢无糖咖啡", "complete");
    f.enable();
    let consent = f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap();
    assert_eq!(
        f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap(),
        consent
    );
    assert_eq!(f.count("memory_backfill_consent"), 1);
    let input = f.claim();
    assert_eq!(
        f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap(),
        consent
    );
    let p = MemoryProposal {
        protocol_version: 1,
        job_id: input.job_id.clone(),
        changes: vec![],
    };
    f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
        .unwrap();
    let historical = f
        .sql
        .query_row(
            "SELECT result_json FROM memory_jobs WHERE job_id=?",
            [&input.job_id],
            |r| r.get::<_, String>(0),
        )
        .unwrap();
    assert_eq!(
        f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap(),
        consent
    );
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert!(f
        .db
        .claim_memory_job("next", chrono::Utc::now().timestamp())
        .unwrap()
        .is_none());
    assert_eq!(f.count("memory_jobs"), 1);
    assert_eq!(f.count("memory_backfill_consent"), 1);
    assert_eq!(
        f.sql
            .query_row(
                "SELECT result_json FROM memory_jobs WHERE job_id=?",
                [&input.job_id],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        historical
    );
}

#[test]
fn j_consent_concurrent_submissions_share_one_authorization() {
    let f = Fixture::new();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let connections = (0..8)
        .map(|_| Db::open(&f.path).unwrap())
        .collect::<Vec<_>>();
    let handles = connections
        .into_iter()
        .map(|db| {
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                db.authorize_memory_backfill("a", "c", 0, 2).unwrap()
            })
        })
        .collect::<Vec<_>>();
    let ids = handles
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 1);
    assert_eq!(f.count("memory_backfill_consent"), 1);
}

#[test]
fn j_consent_different_ranges_and_explicit_failed_job_retry_still_work() {
    let f = Fixture::new();
    f.turn(1, "喜欢无糖咖啡", "complete");
    f.turn(2, "另一个长期习惯", "complete");
    f.enable();
    let first = f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap();
    let second = f.db.authorize_memory_backfill("a", "c", 2, 4).unwrap();
    assert_ne!(first, second);
    let input = f.claim();
    f.db.fail_memory_job(
        &input,
        ExecutionError::InvalidProposal,
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    assert_eq!(
        f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap(),
        first
    );
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert!(f
        .db
        .claim_memory_job("no-implicit-retry", chrono::Utc::now().timestamp())
        .unwrap()
        .is_none());
    assert_eq!(f.count("memory_jobs"), 1);
    f.db.retry_memory_job("a", &input.job_id).unwrap();
    let retry = f.claim();
    assert_eq!((retry.from_seq, retry.to_seq), (0, 2));
    let p = MemoryProposal {
        protocol_version: 1,
        job_id: retry.job_id.clone(),
        changes: vec![],
    };
    f.db.commit_memory_job(&retry, UpdatePolicy::validate(&retry, p).unwrap())
        .unwrap();
    let other = f.claim();
    assert_eq!((other.from_seq, other.to_seq), (2, 4));
    assert_eq!(f.count("memory_backfill_consent"), 2);
}

fn saved_time_fact(f: &Fixture, input: &ExecutionInput, p: MemoryProposal) -> MemoryItem {
    let receipt =
        f.db.commit_memory_job(input, UpdatePolicy::validate(input, p).unwrap())
            .unwrap();
    let s = f.db.memory_store();
    s.inspect(&s.scope("a").unwrap(), &receipt.memory_ids[0])
        .unwrap()
}

// Controlled serialized extractor output, through the real policy and commit.
// These cases catch loss of otherwise usable facts due to optional time fields.
fn phase1_proposal(
    input: &ExecutionInput,
    quote: &str,
    content: &str,
    epistemic: Epistemic,
    evidence: serde_json::Value,
) -> MemoryProposal {
    let mut p = timed_proposal(input, quote, content);
    p.changes[0].draft.epistemic = epistemic;
    let mut wire = serde_json::to_value(p).unwrap();
    wire["protocol_version"] = serde_json::json!(2);
    wire["changes"][0]["time_evidence"] = evidence;
    serde_json::from_value(wire).unwrap()
}

#[test]
fn j_phase1_durable_facts_and_unstarted_plan_survive_unbound_times() {
    for (quote, content, epistemic) in [
        (
            "我长期使用 Windows 电脑开发软件，这是我一直以来的使用习惯。",
            "用户长期使用 Windows 电脑开发软件，这是一直以来的使用习惯。",
            Epistemic::Asserted,
        ),
        (
            "我计划长期学习水彩画，希望以后能独立画出风景作品，不过目前还没有正式开始学习。",
            "用户计划长期学习水彩画，希望以后能独立画出风景作品，目前尚未正式开始学习。",
            Epistemic::Plan,
        ),
        (
            "我的母语是斯瓦希里语。",
            "用户的母语是斯瓦希里语。",
            Epistemic::Asserted,
        ),
    ] {
        let f = Fixture::new();
        f.enable();
        f.turn(1, quote, "complete");
        let input = f.claim();
        let mut p = phase1_proposal(&input, quote, content, epistemic, serde_json::json!({}));
        let d = &mut p.changes[0].draft;
        d.occurred_end = Some("bad date".into());
        d.valid_from = d.occurred_start.clone();
        d.valid_to = Some("2038-01-01T00:00:00Z".into());
        let m = saved_time_fact(&f, &input, p);
        assert_eq!(m.content, content);
        assert_eq!(m.epistemic, epistemic);
        assert_eq!(m.status, MemoryStatus::Active);
        assert_eq!(
            (m.occurred_start, m.occurred_end, m.valid_from, m.valid_to),
            (None, None, None, None)
        );
        assert_eq!(m.time_precision, "unknown");
        assert_eq!(m.time_zone, None);
        assert_eq!(f.count("memory_sources"), 1);
        assert_eq!(f.count("memory_progress"), 1);
        let diag = stored_diagnostics(&f, &input.job_id);
        assert_eq!(diag["saved_or_linked_memories"], 1);
        assert_eq!(diag["time_fields_cleared"], 4);
        let s = f.db.memory_store();
        assert!(s
            .list(&s.scope("b").unwrap(), "", None, 50)
            .unwrap()
            .items
            .is_empty());
    }
}

#[test]
fn j_phase1_history_keeps_supported_end_and_drops_only_invented_start() {
    let f = Fixture::new();
    f.enable();
    let quote = "我已经在2026年10月23日结束了那份工作，目前还没有开始新工作。";
    f.turn(1, quote, "complete");
    let input = f.claim();
    let mut p = phase1_proposal(
        &input,
        quote,
        quote,
        Epistemic::Asserted,
        serde_json::json!({"occurred_end":{"message_id":"u1","expression":"2026年10月23日"}}),
    );
    p.changes[0].draft.occurred_end = Some("2026-10-23T12:34:56+08:00".into());
    let m = saved_time_fact(&f, &input, p);
    assert_eq!(m.content, quote);
    assert_eq!(m.occurred_start, None);
    assert_eq!(m.occurred_end.as_deref(), Some("2026-10-23T00:00:00+08:00"));
    assert_eq!(m.valid_from, None);
    assert_eq!(m.valid_to, None);
    assert_eq!(m.time_precision, "day");
    assert_eq!(
        stored_diagnostics(&f, &input.job_id)["time_fields_cleared"],
        1
    );
}

#[test]
fn j_phase1_unsupported_year_keeps_original_relation_without_a_fabricated_day() {
    let f = Fixture::new();
    f.enable();
    let quote = "我从2024年开始学日语，目前还在学习。";
    f.turn(1, quote, "complete");
    let input = f.claim();
    let mut p = phase1_proposal(
        &input,
        quote,
        quote,
        Epistemic::Asserted,
        serde_json::json!({"occurred_start":{"message_id":"u1","expression":"2024年"}}),
    );
    p.changes[0].draft.occurred_start = Some("2024-01-01T00:00:00Z".into());
    p.changes[0].draft.time_precision = "year".into();
    let m = saved_time_fact(&f, &input, p);
    assert_eq!(m.content, quote);
    assert_eq!(m.occurred_start, None);
    assert_eq!(m.time_precision, "unknown");
}

#[test]
fn j_phase1_bound_range_is_field_specific_and_wrong_value_does_not_erase_valid_start() {
    for wrong_end in [false, true] {
        let f = Fixture::new();
        f.enable();
        let quote = "我在2026-10-20入职，在2026-10-23离职，这份工作已经结束。";
        f.turn(1, quote, "complete");
        let input = f.claim();
        let mut p = phase1_proposal(
            &input,
            quote,
            quote,
            Epistemic::Asserted,
            serde_json::json!({
                "occurred_start":{"message_id":"u1","expression":"2026-10-20"},
                "occurred_end":{"message_id":"u1","expression":"2026-10-23"}
            }),
        );
        p.changes[0].draft.occurred_start = Some("2026-10-20T14:00:00+08:00".into());
        p.changes[0].draft.occurred_end = Some(
            if wrong_end {
                "2026-10-22T14:00:00+08:00"
            } else {
                "2026-10-23T14:00:00+08:00"
            }
            .into(),
        );
        p.changes[0].draft.time_precision = "range".into();
        let m = saved_time_fact(&f, &input, p);
        assert_eq!(m.content, quote);
        assert_eq!(
            m.occurred_start.as_deref(),
            Some("2026-10-20T00:00:00+08:00")
        );
        assert_eq!(
            m.occurred_end.as_deref(),
            if wrong_end {
                None
            } else {
                Some("2026-10-23T00:00:00+08:00")
            }
        );
    }
}

#[test]
fn j_phase1_time_binding_cannot_borrow_context_or_unquoted_dates() {
    for message_id in ["a1", "u2", "forged"] {
        let f = Fixture::new();
        f.enable();
        let quote = "2026-10-24我开始使用 Windows 电脑开发软件。";
        f.turn(1, quote, "complete");
        f.turn(2, quote, "complete");
        let input = f.claim();
        let mut p = phase1_proposal(
            &input,
            quote,
            quote,
            Epistemic::Asserted,
            serde_json::json!({"occurred_start":{"message_id":message_id,"expression":"2026-10-24"}}),
        );
        p.changes[0].draft.sources.push(SourceInput::Message {
            message_id: "u2".into(),
            support: SupportKind::Context,
        });
        let m = saved_time_fact(&f, &input, p);
        assert_eq!(m.occurred_start, None);
    }
    let f = Fixture::new();
    f.enable();
    f.turn(1, "用户长期使用 Windows 开发软件。", "complete");
    let input = f.claim();
    let p = phase1_proposal(
        &input,
        "用户长期使用 Windows 开发软件。",
        "用户长期使用 Windows 开发软件。",
        Epistemic::Asserted,
        serde_json::json!({"occurred_start":{"message_id":"u1","expression":"2026-10-24"}}),
    );
    assert_eq!(saved_time_fact(&f, &input, p).occurred_start, None);
}

#[test]
fn j_phase1_invalid_transition_boundary_never_retires_old_fact_or_advances_progress() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let first = f.claim();
    let mut old_proposal = proposal(&first, "喜欢无糖咖啡");
    old_proposal.changes[0].draft.topic_key = Some("咖啡偏好".into());
    let old = saved_time_fact(&f, &first, old_proposal);
    let quote = "从2026-10-26起我喜欢加糖咖啡";
    f.turn(2, quote, "complete");
    let input = f.claim();
    let mut p = phase1_proposal(
        &input,
        quote,
        quote,
        Epistemic::Asserted,
        serde_json::json!({}),
    );
    p.changes[0].action = ChangeAction::StateChange;
    p.changes[0].target = Some(old.reference());
    p.changes[0].draft.sources = vec![SourceInput::Message {
        message_id: "u2".into(),
        support: SupportKind::Full,
    }];
    p.changes[0].draft.topic_key = Some("咖啡偏好".into());
    p.changes[0].draft.valid_from = Some("2026-10-26T00:00:00+08:00".into());
    assert!(UpdatePolicy::validate(&input, p).is_err());
    let s = f.db.memory_store();
    assert_eq!(
        s.inspect(&s.scope("a").unwrap(), &old.id).unwrap().status,
        MemoryStatus::Active
    );
    assert_eq!(f.count("memory_items"), 1);
    let consumed:i64=f.sql.query_row("SELECT consumed_seq FROM memory_progress WHERE bot_id='a' AND conversation_id='c' AND lane='live'",[],|r|r.get(0)).unwrap();
    assert_eq!(consumed, first.to_seq);
}

#[test]
fn j_phase1_downgrade_does_not_promote_a_plan_to_asserted_completion() {
    let f = Fixture::new();
    f.enable();
    let quote = "我计划长期学习水彩画，目前尚未开始。";
    f.turn(1, quote, "complete");
    let input = f.claim();
    // The existing source warning must still quarantine a model's asserted reality.
    let p = phase1_proposal(
        &input,
        quote,
        "用户已经完成水彩画学习。",
        Epistemic::Asserted,
        serde_json::json!({}),
    );
    let m = saved_time_fact(&f, &input, p);
    assert_eq!(m.status, MemoryStatus::Pending);
    let s = f.db.memory_store();
    assert!(
        MemoryRetriever::search(&s, &s.scope("a").unwrap(), "水彩画", 10)
            .unwrap()
            .items
            .is_empty()
    );
}

#[test]
fn j_phase1_supplement_downgrade_never_replaces_a_supported_existing_time() {
    let f = Fixture::new();
    f.enable();
    let quote = "从2026-10-20起我使用 Windows 开发软件。";
    f.turn(1, quote, "complete");
    let first = f.claim();
    let mut p = phase1_proposal(
        &first,
        quote,
        quote,
        Epistemic::Asserted,
        serde_json::json!({"occurred_start":{"message_id":"u1","expression":"2026-10-20"}}),
    );
    p.changes[0].draft.occurred_start = Some("2026-10-20T00:00:00+08:00".into());
    p.changes[0].draft.topic_key = Some("开发平台".into());
    let old = saved_time_fact(&f, &first, p);
    let quote = "我一直使用 Windows 开发软件。";
    f.turn(2, quote, "complete");
    let input = f.claim();
    let mut p = phase1_proposal(
        &input,
        quote,
        quote,
        Epistemic::Asserted,
        serde_json::json!({}),
    );
    p.changes[0].action = ChangeAction::Supplement;
    p.changes[0].target = Some(old.reference());
    p.changes[0].draft.topic_key = Some("开发平台".into());
    p.changes[0].draft.sources = vec![SourceInput::Message {
        message_id: "u2".into(),
        support: SupportKind::Full,
    }];
    let new = saved_time_fact(&f, &input, p);
    assert_eq!(new.status, MemoryStatus::Pending);
    let s = f.db.memory_store();
    let old = s.inspect(&s.scope("a").unwrap(), &old.id).unwrap();
    assert_eq!(old.status, MemoryStatus::Active);
    assert_eq!(
        old.occurred_start.as_deref(),
        Some("2026-10-20T00:00:00+08:00")
    );
}

#[test]
fn j_time_gate_request_02_keeps_native_language_without_invented_time() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "我的母语是葡萄牙语", "complete");
    let input = f.claim();
    let mut p = timed_proposal(&input, "我的母语是葡萄牙语", "用户的母语是葡萄牙语");
    p.protocol_version = 2;
    let d = &mut p.changes[0].draft;
    d.occurred_start = Some(input.messages[0].source.recorded_at.clone());
    // Clear the whole group, including alternate channels for fabricated times.
    d.occurred_end = d.occurred_start.clone();
    d.valid_from = d.occurred_start.clone();
    d.valid_to = d.occurred_start.clone();
    let m = saved_time_fact(&f, &input, p);
    assert_eq!(m.content, "用户的母语是葡萄牙语");
    assert_eq!(m.status, MemoryStatus::Active);
    assert_eq!(
        (m.occurred_start, m.occurred_end, m.valid_from, m.valid_to),
        (None, None, None, None)
    );
    assert_eq!(m.time_precision, "unknown");
    assert_eq!(m.time_zone, None);
}

fn bind_time(change: &mut MemoryChange, field: TimeField, message: &str, expression: &str) {
    change.time_evidence.insert(
        field,
        TimeEvidence {
            message_id: message.into(),
            expression: expression.into(),
        },
    );
}

#[test]
fn j_time_fields_explicit_dates_and_relative_days_are_saved_as_days() {
    for (expression, day) in [
        ("2026-10-23", "2026-10-23"),
        ("2026年10月23日", "2026-10-23"),
        ("今天", "2026-10-24"),
        ("昨天", "2026-10-23"),
        ("明天", "2026-10-25"),
    ] {
        let f = Fixture::new();
        f.enable();
        let quote = format!("我参加毕业典礼的日期是{expression}，这次经历对我很重要。");
        f.turn(1, &quote, "complete");
        let input = f.claim();
        let mut p = timed_proposal(&input, &quote, &quote);
        p.protocol_version = 2;
        bind_time(
            &mut p.changes[0],
            TimeField::OccurredStart,
            "u1",
            expression,
        );
        p.changes[0].draft.occurred_start = Some(format!("{day}T13:14:15+08:00"));
        let m = saved_time_fact(&f, &input, p);
        assert_eq!(m.content, quote);
        assert_eq!(m.occurred_start, Some(format!("{day}T00:00:00+08:00")));
        assert_eq!(m.time_precision, "day");
        assert_eq!(m.time_zone, None);
    }
}

#[test]
fn j_time_fields_ongoing_observation_does_not_invent_start_instant() {
    let f = Fixture::new();
    f.enable();
    let quote = "我现在正在参加毕业典礼";
    f.turn(1, quote, "complete");
    let input = f.claim();
    let mut p = timed_proposal(&input, quote, quote);
    p.protocol_version = 2;
    bind_time(&mut p.changes[0], TimeField::OccurredStart, "u1", "现在");
    p.changes[0].draft.occurred_start = Some(input.messages[0].source.recorded_at.clone());
    let m = saved_time_fact(&f, &input, p);
    assert_eq!(m.content, quote);
    assert_eq!(m.occurred_start, None);
    assert_eq!(m.time_precision, "unknown");
}

#[test]
fn j_time_fields_unbound_dates_preserve_historical_content_and_negation() {
    for quote in [
        "上周三我参加了毕业典礼",
        "我现在不在参加毕业典礼",
        "我的母语是葡萄牙语，去年搬家",
        "截至今天我仍然喜欢无糖咖啡",
    ] {
        let f = Fixture::new();
        f.enable();
        f.turn(1, quote, "complete");
        let input = f.claim();
        let mut p = timed_proposal(&input, quote, quote);
        p.changes[0].draft.valid_to = p.changes[0].draft.occurred_start.clone();
        let m = saved_time_fact(&f, &input, p);
        assert_eq!(m.content, quote);
        assert_eq!(m.epistemic, Epistemic::Asserted);
        assert_eq!((m.occurred_start, m.valid_to), (None, None));
    }
}

#[test]
fn j_time_fields_utc_recording_uses_local_calendar_for_today() {
    use chrono::{Local, TimeZone, Utc};
    let quote = "今天我参加了毕业典礼";
    let f = Fixture::new();
    f.enable();
    f.turn(1, quote, "complete");
    let local = Local
        .with_ymd_and_hms(2026, 10, 24, 0, 30, 0)
        .single()
        .unwrap();
    f.sql
        .execute(
            "UPDATE messages SET created_at=? WHERE id='u1'",
            [local.with_timezone(&Utc).to_rfc3339()],
        )
        .unwrap();
    let input = f.claim();
    let mut p = timed_proposal(&input, quote, quote);
    p.protocol_version = 2;
    bind_time(&mut p.changes[0], TimeField::OccurredStart, "u1", "今天");
    p.changes[0].draft.occurred_start = Some(local.to_rfc3339());
    let m = saved_time_fact(&f, &input, p);
    assert!(m.occurred_start.unwrap().starts_with("2026-10-24T00:00:00"));
    assert_eq!(m.time_precision, "day");
    assert_eq!(m.time_zone, None);
}

#[test]
fn j_time_fields_explicit_end_and_state_start_keep_supported_boundaries() {
    for (quote, field) in [
        ("我在2026-10-24结束了毕业典礼", TimeField::OccurredEnd),
        ("从2026-10-24起我喜欢无糖咖啡", TimeField::ValidFrom),
    ] {
        let f = Fixture::new();
        f.enable();
        f.turn(1, quote, "complete");
        let input = f.claim();
        let mut p = timed_proposal(&input, quote, quote);
        p.protocol_version = 2;
        bind_time(&mut p.changes[0], field, "u1", "2026-10-24");
        let d = &mut p.changes[0].draft;
        let at = d.occurred_start.take();
        if field == TimeField::OccurredEnd {
            d.occurred_end = at;
        } else {
            d.valid_from = at;
        }
        let m = saved_time_fact(&f, &input, p);
        assert_eq!(m.occurred_start, None);
        assert_eq!(
            if field == TimeField::OccurredEnd {
                m.occurred_end
            } else {
                m.valid_from
            },
            Some("2026-10-24T00:00:00+08:00".into())
        );
        assert_eq!(m.time_precision, "day");
    }
}

#[test]
fn j_time_fields_completion_binding_only_supports_its_end_field() {
    let quote = "今天我完成了为期三年的博士研究";
    let f = Fixture::new();
    f.enable();
    f.turn(1, quote, "complete");
    let input = f.claim();
    let mut p = timed_proposal(&input, quote, quote);
    p.protocol_version = 2;
    bind_time(&mut p.changes[0], TimeField::OccurredEnd, "u1", "今天");
    p.changes[0].draft.occurred_end = p.changes[0].draft.occurred_start.clone();
    let m = saved_time_fact(&f, &input, p);
    assert_eq!(m.content, quote);
    assert_eq!(m.occurred_start, None);
    assert_eq!(m.occurred_end.as_deref(), Some("2026-10-24T00:00:00+08:00"));
}

#[test]
fn j_time_fields_explicit_instant_accepts_equivalent_offsets() {
    let quote = "2026-10-24T00:00:00+08:00我参加了毕业典礼";
    let f = Fixture::new();
    f.enable();
    f.turn(1, quote, "complete");
    let input = f.claim();
    let mut p = timed_proposal(&input, quote, quote);
    p.protocol_version = 2;
    bind_time(
        &mut p.changes[0],
        TimeField::OccurredStart,
        "u1",
        "2026-10-24T00:00:00+08:00",
    );
    p.changes[0].draft.occurred_start = Some("2026-10-23T16:00:00Z".into());
    p.changes[0].draft.time_zone = Some("invented zone".into());
    let m = saved_time_fact(&f, &input, p);
    assert_eq!(
        m.occurred_start.as_deref(),
        Some("2026-10-24T00:00:00+08:00")
    );
    assert_eq!(m.time_zone.as_deref(), Some("+08:00"));
    assert_eq!(m.time_precision, "instant");
}

#[test]
fn j_time_fields_normalization_happens_before_deduplication() {
    let quote = "我的母语是葡萄牙语";
    let f = Fixture::new();
    f.enable();
    f.turn(1, quote, "complete");
    let input = f.claim();
    let mut p = timed_proposal(&input, quote, quote);
    let mut other = p.changes[0].clone();
    other.draft.occurred_start = Some("2000-01-01T00:00:00Z".into());
    p.changes.push(other);
    let receipt =
        f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
            .unwrap();
    assert_eq!(receipt.memory_ids.len(), 1);
    assert_eq!(f.count("memory_items"), 1);
}

#[test]
fn j_phase1_protocol_compatibility_and_forged_main_evidence() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "用户曾在2026-10-23参加毕业典礼。", "complete");
    let input = f.claim();
    let quote = "用户曾在2026-10-23参加毕业典礼。";
    let p = timed_proposal(&input, quote, quote);
    // Legacy v1 has no field bindings: keep the full text, never trust its times.
    let m = saved_time_fact(&f, &input, p);
    assert_eq!(m.content, quote);
    assert_eq!(m.occurred_start, None);
    assert_eq!(
        m.status,
        MemoryStatus::Pending,
        "legacy timed content has no v2 fidelity contract"
    );
    let store = f.db.memory_store();
    assert!(
        MemoryRetriever::search(&store, &store.scope("a").unwrap(), "毕业典礼", 10)
            .unwrap()
            .items
            .is_empty()
    );
    let mut p = proposal(&input, quote);
    p.changes[0].evidence_quote = Some("forged evidence".into());
    assert!(UpdatePolicy::validate(&input, p).is_err());
    for version in [0, 3] {
        let mut p = proposal(&input, quote);
        p.protocol_version = version;
        assert!(UpdatePolicy::validate(&input, p).is_err());
    }
    let mut p = timed_proposal(&input, quote, quote);
    bind_time(
        &mut p.changes[0],
        TimeField::OccurredStart,
        "u1",
        "2026-10-23",
    );
    assert!(
        UpdatePolicy::validate(&input, p).is_err(),
        "v1 cannot smuggle v2 evidence"
    );
}

#[test]
fn j_pause_preserves_invalidated_and_paused_history_on_repeated_pause() {
    let f = Fixture::new();
    f.turn(1, "喜欢无糖咖啡", "complete");
    f.enable();
    f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap();
    let first = f.claim();
    f.db.fail_memory_job(&first, ExecutionError::InvalidProposal, 1_793_000_000)
        .unwrap();
    f.db.retry_memory_job("a", &first.job_id).unwrap();
    let second = f.claim();
    f.db.fail_memory_job(&second, ExecutionError::InvalidProposal, 1_793_000_000)
        .unwrap();
    assert_eq!(first.conversation_id, second.conversation_id);
    assert_eq!(
        (first.from_seq, first.to_seq),
        (second.from_seq, second.to_seq)
    );
    let history = || {
        f.sql
            .prepare(
                "SELECT job_id,lane,status,error_code,result_json FROM memory_jobs ORDER BY rowid",
            )
            .unwrap()
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    let before = history();
    assert_eq!(before.len(), 2);
    assert_eq!((&*before[0].1, &*before[0].2), ("backfill", "invalidated"));
    assert_eq!(before[0].3.as_deref(), Some("user_retry"));
    assert_eq!((&*before[1].1, &*before[1].2), ("backfill", "paused"));
    assert_eq!(before[1].3.as_deref(), Some("invalid_proposal"));
    for _ in 0..2 {
        f.db.configure_memory("a", Some(&f.model), false).unwrap();
        assert_eq!(
            f.sql
                .query_row(
                    "SELECT enabled FROM memory_settings WHERE bot_id='a'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(history(), before);
    }
    let reopened = Db::open(&f.path).unwrap();
    assert!(!reopened.memory_settings("a").unwrap().enabled);
    reopened.recover_memory_jobs("after-pause").unwrap();
    // Eligible new live work and the unconsumed backfill grant must both stay idle.
    f.turn(2, "另一个长期习惯", "complete");
    let later = chrono::Utc::now().timestamp() + 172800;
    reopened.enqueue_memory_jobs(later).unwrap();
    assert!(reopened
        .claim_memory_job("after-pause", later)
        .unwrap()
        .is_none());
    assert_eq!(history(), before);
    assert_eq!(f.count("memory_attempts"), 0);
}

#[test]
fn j_pause_stops_active_jobs_and_explicit_resume_rebuilds_without_touching_success() {
    for status in ["pending", "running", "retry_wait"] {
        let f = Fixture::new();
        f.enable();
        f.turn(1, "喜欢无糖咖啡", "complete");
        let completed = f.claim();
        let empty = MemoryProposal {
            protocol_version: 1,
            job_id: completed.job_id.clone(),
            changes: vec![],
        };
        f.db.commit_memory_job(
            &completed,
            UpdatePolicy::validate(&completed, empty).unwrap(),
        )
        .unwrap();
        let receipt = || {
            f.sql
                .query_row(
                    "SELECT status,result_json FROM memory_jobs WHERE job_id=?",
                    [&completed.job_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .unwrap()
        };
        let succeeded = receipt();
        assert_eq!(succeeded.0, "succeeded");
        f.turn(2, "另一个长期习惯", "complete");
        f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
        let input = if status == "pending" {
            None
        } else {
            let input =
                f.db.claim_memory_job("active", chrono::Utc::now().timestamp())
                    .unwrap()
                    .unwrap();
            if status == "retry_wait" {
                f.db.fail_memory_job(
                    &input,
                    ExecutionError::Network,
                    chrono::Utc::now().timestamp(),
                )
                .unwrap();
            }
            Some(input)
        };
        let active = f.db.memory_settings("a").unwrap().jobs.remove(0);
        assert_eq!(active.status, status);
        f.db.configure_memory("a", Some(&f.model), false).unwrap();
        let paused: (String, String, Option<String>, Option<String>) = f
            .sql
            .query_row(
                "SELECT status,error_code,lease_owner,lease_until FROM memory_jobs WHERE job_id=?",
                [&active.job_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(paused, ("paused".into(), "user_paused".into(), None, None));
        if let Some(input) = input {
            assert!(f.db.validate_memory_job(&input).is_err());
        }
        assert!(!f.db.memory_settings("a").unwrap().enabled);
        assert!(f
            .db
            .claim_memory_job("paused", i64::MAX / 2)
            .unwrap()
            .is_none());
        assert_eq!(receipt(), succeeded);
        f.enable();
        let rebuilt = f.claim();
        assert_ne!(rebuilt.job_id, active.job_id);
        assert_eq!((rebuilt.from_seq, rebuilt.to_seq), (2, 4));
        assert!(f.db.validate_memory_job(&rebuilt).is_ok());
        assert_eq!(receipt(), succeeded);
    }
}

#[test]
fn j_consent_old_history_is_not_queued_and_pause_does_not_reset_baseline() {
    let f = Fixture::new();
    f.turn(0, "旧历史", "complete");
    f.enable();
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert_eq!(count(&f.sql, "memory_jobs"), 0);
    f.db.configure_memory("a", Some(&f.model), false).unwrap();
    f.turn(1, "喜欢无糖咖啡", "complete");
    f.enable();
    let input = f.claim();
    assert!(input.sources.iter().all(|s| s.id != "u0" && s.id != "a0"));
    assert_eq!(input.model_entry_id, f.model);
}

#[test]
fn j_cross_session_global_watermark_three_bots_pause_and_scoped_backfill() {
    let f = Fixture::new();
    f.sql.execute_batch("INSERT INTO conversations(id,title,bot_id,updated_at) VALUES('short','short','a','now'),('h','H','hino','now');").unwrap();
    let turn = |conv: &str, tag: &str, text: &str| {
        for (role, suffix) in [("user", "u"), ("assistant", "a")] {
            f.sql.execute("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES(?,?,?,?,?,'complete','','2026-10-24T00:00:00+08:00')",params![format!("{tag}{suffix}"),conv,tag,role,text]).unwrap();
        }
    };
    for i in 0..11 {
        turn("c", &format!("old-long{i}"), &"旧".repeat(10 + i));
    }
    turn("short", "old-short", "旧短会话");
    turn("b-c", "old-b", "另一个Bot");
    turn("h", "old-h", "Hino旧消息");
    f.enable();
    for bot in ["b", "hino"] {
        f.db.configure_memory(bot, Some(&f.model), true).unwrap();
    }
    let baseline = f.db.memory_settings("a").unwrap().auto_from_seq.unwrap();
    assert_eq!(baseline, 24); // global seq, not short conversation's message count (2)
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert_eq!(f.count("memory_jobs"), 0);
    for bot in ["a", "b", "hino"] {
        f.db.configure_memory(bot, Some(&f.model), false).unwrap();
    }
    for (conv, tag) in [
        ("short", "new-short"),
        ("b-c", "new-b"),
        ("c", "new-long"),
        ("h", "new-h"),
    ] {
        turn(conv, tag, "新消息");
    }
    for bot in ["a", "b", "hino"] {
        f.db.configure_memory(bot, Some(&f.model), true).unwrap();
    }
    assert_eq!(f.db.memory_settings("a").unwrap().auto_from_seq, Some(24));
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..4 {
        f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
        let input =
            f.db.claim_memory_job("watermark", chrono::Utc::now().timestamp())
                .unwrap()
                .unwrap();
        assert!(input.sources.iter().all(|s| s.id.starts_with("new-")));
        assert_eq!(
            f.db.conversation_bot(&input.conversation_id).unwrap(),
            input.bot_id
        );
        for s in &input.sources {
            assert!(seen.insert(s.id.clone()), "duplicate consumption");
        }
        let p = MemoryProposal {
            protocol_version: 1,
            job_id: input.job_id.clone(),
            changes: vec![],
        };
        f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
            .unwrap();
    }
    assert_eq!(seen.len(), 8);
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert!(f
        .db
        .claim_memory_job("watermark", chrono::Utc::now().timestamp())
        .unwrap()
        .is_none());
    assert!(f.db.authorize_memory_backfill("b", "short", 0, 24).is_err());
    f.db.authorize_memory_backfill("a", "short", 0, 24).unwrap();
    let old = f.claim();
    assert_eq!(old.conversation_id, "short");
    assert_eq!(
        old.sources
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        vec!["old-shortu", "old-shorta"]
    );
    let p = MemoryProposal {
        protocol_version: 1,
        job_id: old.job_id.clone(),
        changes: vec![],
    };
    f.db.commit_memory_job(&old, UpdatePolicy::validate(&old, p).unwrap())
        .unwrap();
    assert_eq!(f.sql.query_row("SELECT consumed_seq FROM memory_progress WHERE bot_id='a' AND conversation_id='short' AND lane='live'",[],|r|r.get::<_,i64>(0)).unwrap(),30);
}

#[test]
fn l_control_forget_cancels_mock_worker_rejects_late_result_and_allows_later_legal_turns() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "private coffee fact", "complete");
    let input = f.claim();
    let cancel = tokio_util::sync::CancellationToken::new();
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    state
        .register_memory_work(input.clone(), cancel.clone())
        .unwrap();
    let op = state
        .with_db(|db| db.interpret_memory_control("a", Some("c"), "local-forget", "忘记coffee"))
        .unwrap()
        .unwrap();
    assert!(cancel.is_cancelled());
    state
        .with_db(|db| {
            db.resolve_memory_control(
                "a",
                &op.operation_id,
                op.revision,
                ControlResolution::Confirm {
                    selected: vec![TargetRef::Message {
                        id: "u1".into(),
                        revision: 1,
                    }],
                    content: None,
                    epistemic: None,
                },
            )
        })
        .unwrap();
    let proposal = MemoryProposal {
        protocol_version: 1,
        job_id: input.job_id.clone(),
        changes: vec![],
    };
    assert!(state
        .with_db(
            |db| db.commit_memory_job(&input, UpdatePolicy::validate(&input, proposal).unwrap())
        )
        .is_err());
    for (mid, role) in [("u2", "user"), ("a2", "assistant")] {
        f.sql.execute("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES(?,'c','t2',?,'画画新事实','complete','','2026-10-24T00:00:00+08:00')",params![mid,role]).unwrap();
    }
    f.sql.execute_batch("INSERT INTO message_context_links(bot_id,assistant_message_id,kind,source_ref,source_version) VALUES('a','a2','message','u2',1);").unwrap();
    let next = state
        .with_db(|db| {
            db.enqueue_memory_jobs(1_793_000_000)?;
            db.claim_memory_job("next", chrono::Utc::now().timestamp())
        })
        .unwrap()
        .expect("permanently excluded old turns must not wedge future legal work");
    assert_eq!(
        next.sources
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        vec!["u2", "a2"]
    );
    assert_eq!(next.from_seq, 0);
    assert_eq!(next.to_seq, 4);
}

#[test]
fn l_permanently_excluded_range_commits_local_noop_without_paid_request() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "private coffee fact", "complete");
    let op =
        f.db.interpret_memory_control("a", Some("c"), "forget", "忘记coffee")
            .unwrap()
            .unwrap();
    f.db.resolve_memory_control(
        "a",
        "forget",
        op.revision,
        ControlResolution::Confirm {
            selected: vec![TargetRef::Message {
                id: "u1".into(),
                revision: 1,
            }],
            content: None,
            epistemic: None,
        },
    )
    .unwrap();
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert!(f
        .db
        .claim_memory_job("noop", chrono::Utc::now().timestamp())
        .unwrap()
        .is_none());
    assert_eq!(
        f.sql
            .query_row("SELECT consumed_seq FROM memory_progress", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(f.count("memory_attempts"), 0);
}

#[tokio::test]
async fn l_bot_deletion_cancels_mock_background_and_late_commit_cannot_recreate_it() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let cancel = tokio_util::sync::CancellationToken::new();
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    state
        .register_memory_work(input.clone(), cancel.clone())
        .unwrap();
    state.remove_bot("a".into(), 1).await.unwrap();
    assert!(cancel.is_cancelled());
    let p = proposal(&input, "喜欢无糖咖啡");
    assert!(state
        .with_db(|db| db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap()))
        .is_err());
    assert_eq!(count(&f.sql, "memory_jobs"), 0);
    assert!(state.with_db(|db| db.bot("b")).is_ok());
}
#[test]
fn j_tx_atomic_noop_and_replay_do_not_duplicate_or_skip() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let p = UpdatePolicy::validate(&input, proposal(&input, "喜欢无糖咖啡")).unwrap();
    let receipt = f.db.commit_memory_job(&input, p).unwrap();
    assert_eq!(receipt.memory_ids.len(), 1);
    assert_eq!(count(&f.sql, "memory_items"), 1);
    let p = UpdatePolicy::validate(&input, proposal(&input, "喜欢无糖咖啡")).unwrap();
    assert_eq!(
        f.db.commit_memory_job(&input, p).unwrap().memory_ids,
        receipt.memory_ids
    );
    f.turn(2, "你好", "complete");
    let next = f.claim();
    let empty = MemoryProposal {
        protocol_version: 1,
        job_id: next.job_id.clone(),
        changes: vec![],
    };
    let plan = UpdatePolicy::validate(&next, empty).unwrap();
    f.db.commit_memory_job(&next, plan).unwrap();
    assert_eq!(f.sql.query_row("SELECT consumed_seq FROM memory_progress WHERE bot_id='a' AND conversation_id='c' AND lane='live'",[],|r|r.get::<_,i64>(0)).unwrap(),4);
}
#[test]
fn j_scan_streaming_and_oversize_block_later_ranges() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "streaming");
    f.turn(2, "后来消息", "complete");
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert_eq!(count(&f.sql, "memory_jobs"), 0);
    f.sql
        .execute("UPDATE messages SET status='complete' WHERE id='a1'", [])
        .unwrap();
    let input = f.claim();
    assert_eq!(input.from_seq, 0);
    assert_eq!(input.to_seq, 4);
    let g = Fixture::new();
    g.enable();
    g.turn(1, &"大".repeat(9000), "complete");
    g.turn(2, "后来", "complete");
    g.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert!(g.db.claim_memory_job("s", 1_793_000_000).unwrap().is_none());
    assert_eq!(
        g.sql
            .query_row("SELECT status FROM memory_jobs", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "paused"
    );
    assert_eq!(g.count("memory_progress"), 0);
}
#[test]
fn j_budget_every_attempt_survives_restart_model_change_and_bot_deletion() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    for _ in 0..19 {
        f.db.reserve_memory_attempt(&input, "2026-10-26").unwrap();
    }
    assert!(f.db.reserve_memory_attempt(&input, "2026-10-26").is_err()); // 19*1024=19456; output budget first
    let reopened = Db::open(&f.path).unwrap();
    assert_eq!(reopened.memory_budget("2026-10-26").unwrap().attempts, 19);
    f.sql.execute("DELETE FROM bots WHERE id='a'", []).unwrap();
    assert_eq!(reopened.memory_budget("2026-10-26").unwrap().attempts, 19);
}
#[test]
fn j_priv_late_result_and_transaction_failure_do_not_advance() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let p = UpdatePolicy::validate(&input, proposal(&input, "喜欢无糖咖啡")).unwrap();
    f.sql.execute_batch("CREATE TRIGGER fail_job BEFORE UPDATE OF result_json ON memory_jobs WHEN NEW.result_json IS NOT NULL BEGIN SELECT RAISE(ABORT,'injected crash'); END;").unwrap();
    assert!(f.db.commit_memory_job(&input, p).is_err());
    assert_eq!(count(&f.sql, "memory_items"), 0);
    assert_eq!(count(&f.sql, "memory_progress"), 0);
    f.sql.execute_batch("DROP TRIGGER fail_job; UPDATE message_ai_state SET revision=revision+1 WHERE message_id='u1'; UPDATE messages SET content='已经改了' WHERE id='u1';").unwrap();
    let p = UpdatePolicy::validate(&input, proposal(&input, "喜欢无糖咖啡")).unwrap();
    assert!(f.db.commit_memory_job(&input, p).is_err());
    assert_eq!(count(&f.sql, "memory_items"), 0);
}

#[test]
fn j_err_retry_is_limited_and_hard_errors_pause_without_advancing() {
    for error in [ExecutionError::Network, ExecutionError::Server] {
        let f = Fixture::new();
        f.enable();
        f.turn(1, "喜欢无糖咖啡", "complete");
        let mut input = f.claim();
        let start = chrono::Utc::now().timestamp();
        f.db.fail_memory_job(&input, error, start).unwrap();
        let waiting = f.db.memory_settings("a").unwrap().jobs.remove(0);
        assert_eq!(waiting.status, "retry_wait");
        assert_eq!(waiting.retry_count, 1);
        assert!((start + 60..start + 75).contains(&waiting.next_run));
        assert!(f.db.claim_memory_job("session", start).unwrap().is_none());
        input = f.db.claim_memory_job("session", waiting.next_run).unwrap().unwrap();
        f.db.fail_memory_job(&input, error, start).unwrap();
        assert_eq!(f.db.memory_settings("a").unwrap().jobs[0].status, "paused");
        assert_eq!(count(&f.sql, "memory_progress"), 0);
    }
    for error in [
        ExecutionError::Auth,
        ExecutionError::Model,
        ExecutionError::Quota,
        ExecutionError::InvalidProposal,
        ExecutionError::Truncated,
    ] {
        let f = Fixture::new();
        f.enable();
        f.turn(1, "喜欢无糖咖啡", "complete");
        let input = f.claim();
        f.db.fail_memory_job(&input, error, chrono::Utc::now().timestamp())
            .unwrap();
        let status = f.db.memory_settings("a").unwrap().jobs.remove(0);
        assert_eq!(status.status, "paused");
        assert_eq!(status.retry_count, 0);
    }
}

#[test]
fn j_policy_rejects_assistant_fact_forged_quote_and_preserves_uncertainty() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "假如我喜欢无糖咖啡", "complete");
    let input = f.claim();
    let p = proposal(&input, "喜欢无糖咖啡");
    // Quote must include its epistemic context; clipping the condition is unsafe.
    assert!(UpdatePolicy::validate(&input, p).is_err());
    let mut p = proposal(&input, "喜欢无糖咖啡");
    p.changes[0].evidence_quote = Some("假如我喜欢无糖咖啡".into());
    let plan = UpdatePolicy::validate(&input, p).unwrap();
    let receipt = f.db.commit_memory_job(&input, plan).unwrap();
    let s = f.db.memory_store();
    let m = s
        .inspect(&s.scope("a").unwrap(), &receipt.memory_ids[0])
        .unwrap();
    assert_eq!(m.status, MemoryStatus::Pending);
    let mut p = proposal(&input, "用户已经完成旅行");
    p.changes[0].draft.sources = vec![SourceInput::Message {
        message_id: "a1".into(),
        support: SupportKind::Full,
    }];
    p.changes[0].evidence_quote = Some("收到".into());
    assert!(UpdatePolicy::validate(&input, p).is_err());
}

#[test]
fn j_policy_state_change_keeps_history_correction_invalidates_and_manual_lock_wins() {
    for action in [ChangeAction::StateChange, ChangeAction::Correction] {
        let f = Fixture::new();
        f.enable();
        f.turn(1, "喜欢无糖咖啡", "complete");
        let first = f.claim();
        let mut p = proposal(&first, "喜欢无糖咖啡");
        p.changes[0].draft.topic_key = Some("咖啡偏好".into());
        let old =
            f.db.commit_memory_job(&first, UpdatePolicy::validate(&first, p).unwrap())
                .unwrap()
                .memory_ids
                .remove(0);
        f.turn(2, "从2026-10-26起我喜欢加糖咖啡", "complete");
        let next = f.claim();
        assert!(next.candidates.iter().any(|m| m.id == old));
        let mut p = proposal(&next, "喜欢加糖咖啡");
        let c = &mut p.changes[0];
        c.action = action;
        c.target = Some(MemoryRef {
            id: old.clone(),
            revision: 1,
        });
        c.evidence_quote = Some("从2026-10-26起我喜欢加糖咖啡".into());
        c.draft.sources = vec![SourceInput::Message {
            message_id: "u2".into(),
            support: SupportKind::Full,
        }];
        c.draft.topic_key = Some("咖啡偏好".into());
        c.draft.valid_from = Some("2026-10-26T00:00:00+08:00".into());
        bind_time(c, TimeField::ValidFrom, "u2", "2026-10-26");
        p.protocol_version = 2;
        f.db.commit_memory_job(&next, UpdatePolicy::validate(&next, p).unwrap())
            .unwrap();
        let s = f.db.memory_store();
        let m = s.inspect(&s.scope("a").unwrap(), &old).unwrap();
        assert_eq!(
            m.status,
            if action == ChangeAction::Correction {
                MemoryStatus::Invalid
            } else {
                MemoryStatus::Superseded
            }
        );
    }
    let f = Fixture::new();
    f.enable();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let mut d = MemoryDraft::fact("咖啡偏好是无糖", vec![]);
    d.topic_key = Some("咖啡偏好".into());
    let old = s
        .apply_user_mutation(
            &scope,
            UserMutation::Add {
                operation_id: "manual".into(),
                draft: d,
            },
        )
        .unwrap()
        .affected_ids
        .remove(0);
    f.turn(1, "咖啡偏好现在喜欢加糖咖啡", "complete");
    let input = f.claim();
    let mut p = proposal(&input, "咖啡偏好现在喜欢加糖咖啡");
    p.changes[0].action = ChangeAction::Correction;
    p.changes[0].target = Some(MemoryRef {
        id: old.clone(),
        revision: 1,
    });
    p.changes[0].evidence_quote = Some("咖啡偏好现在喜欢加糖咖啡".into());
    p.changes[0].draft.topic_key = Some("咖啡偏好".into());
    p.protocol_version = 2;
    p.changes[0].draft.occurred_start = Some(input.messages[0].source.recorded_at.clone());
    let receipt =
        f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
            .unwrap();
    assert_eq!(s.inspect(&scope, &old).unwrap().content, "咖啡偏好是无糖");
    assert!(s.inspect(&scope, &old).unwrap().manual_lock);
    assert_eq!(
        s.inspect(&scope, &receipt.memory_ids[0]).unwrap().status,
        MemoryStatus::Pending
    );
}

#[test]
fn j_life_recovery_rechecks_receipt_lease_and_keeps_reservations() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    f.db.reserve_memory_attempt(&input, "2026-10-26").unwrap();
    let reopened = Db::open(&f.path).unwrap();
    reopened.recover_memory_jobs("new-session").unwrap();
    let next = reopened
        .claim_memory_job("new-session", chrono::Utc::now().timestamp())
        .unwrap()
        .unwrap();
    assert!(reopened.validate_memory_job(&input).is_err());
    assert_eq!(reopened.memory_budget("2026-10-26").unwrap().attempts, 1);
    reopened
        .commit_memory_job(
            &next,
            UpdatePolicy::validate(&next, proposal(&next, "喜欢无糖咖啡")).unwrap(),
        )
        .unwrap();
    reopened.recover_memory_jobs("third-session").unwrap();
    assert!(reopened
        .claim_memory_job("third-session", chrono::Utc::now().timestamp())
        .unwrap()
        .is_none());
    assert_eq!(count(&f.sql, "memory_items"), 1);
}

#[tokio::test]
async fn j_http_real_adapter_reserves_before_post_and_commits_noop() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let f = Fixture::new();
    f.sql
        .execute(
            "UPDATE providers SET base_url=?",
            [format!("http://127.0.0.1:{port}/v1")],
        )
        .unwrap();
    f.turn(0, "组织授权之前的旧原文", "complete");
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    f.turn(2, "另一个现在的兴趣", "complete");
    f.sql.execute_batch("INSERT INTO message_context_links(bot_id,assistant_message_id,kind,source_ref,source_version)
        VALUES('a','a1','message','u1',1),('a','a2','message','u2',1),('a','a2','message','u0',1);
        UPDATE messages SET content='旧原文的跨用途回声' WHERE id='a2';").unwrap();
    let input = f.claim();
    let job = input.job_id.clone();
    let path = f.path.clone();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut bytes = vec![];
        let mut buf = [0; 4096];
        let (payload, payload_bytes) = loop {
            let n = socket.read(&mut buf).unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&buf[..n]);
            if let Some(i) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                let h = String::from_utf8_lossy(&bytes[..i]);
                let len: usize = h
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length: ")
                            .map(str::to_owned)
                    })
                    .unwrap()
                    .parse()
                    .unwrap();
                if bytes.len() >= i + 4 + len {
                    break (serde_json::from_slice::<serde_json::Value>(&bytes[i + 4..i + 4 + len])
                        .unwrap(), len);
                }
            }
        };
        let sql = Connection::open(path).unwrap();
        assert_eq!(
            sql.query_row("SELECT count(*) FROM memory_attempts", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(payload["max_tokens"], 1024);
        assert_eq!(payload["stream"], false);
        assert_eq!(payload["model"], "organizer");
        let audit: (String, String, i64, String, i64) = sql.query_row(
            "SELECT purpose,outcome,payload_bytes,payload_mac,source_count
             FROM memory_remote_deliveries WHERE job_or_turn_id=?",
            [&job], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)),
        ).unwrap();
        assert_eq!((audit.0.as_str(), audit.1.as_str(), audit.2), ("live", "started", payload_bytes as i64));
        assert_eq!(audit.3.len(), 64);
        assert_eq!(audit.4, 3);
        let body=serde_json::json!({"choices":[{"message":{"content":serde_json::json!({"protocol_version":1,"job_id":job,"changes":[]}).to_string()},"finish_reason":"stop"}],"usage":{"prompt_tokens":70,"completion_tokens":20}}).to_string();
        write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Request-Id: synthetic-request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
        payload
    });
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    let endpoint = state
        .with_db(|db| db.chat_endpoint(&input.model_entry_id))
        .unwrap();
    let executor = ApiMemoryExecutor {
        state: &state,
        endpoint: &endpoint,
    };
    let p = executor
        .execute(&input, &tokio_util::sync::CancellationToken::new())
        .await
        .unwrap();
    state
        .with_db(|db| db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap()))
        .unwrap();
    let payload = server.join().unwrap();
    assert!(!payload.to_string().contains("b-c"));
    assert!(!payload.to_string().contains("digest"));
    assert!(!payload.to_string().contains("旧原文的跨用途回声"));
    assert_eq!(
        f.sql.query_row("SELECT outcome,length(provider_ack_mac) FROM memory_remote_deliveries",
            [], |r| Ok((r.get::<_, String>(0)?,r.get::<_, i64>(1)?))).unwrap(),
        ("success".into(), 64),
    );
    assert_eq!(
        f.sql
            .query_row("SELECT outcome FROM memory_attempts", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "success"
    );
    state.with_db(|db| {
        let operation = db.interpret_memory_control("a", Some("c"), "audit-forget", "忘记无糖咖啡")?.unwrap();
        db.resolve_memory_control("a", &operation.operation_id, operation.revision,
            ControlResolution::Confirm {
                selected: vec![TargetRef::Message { id:"u1".into(), revision:1 }],
                content: None, epistemic: None,
            })?;
        Ok(())
    }).unwrap();
    assert_eq!(f.sql.query_row(
        "SELECT count(*) FROM memory_remote_delivery_sources WHERE source_ref IN ('u1','a1')", [],
        |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert_eq!(count(&f.sql, "memory_remote_deliveries"), 1);
}

#[tokio::test]
async fn backfill_authorization_runs_without_live_and_blocks_recognized_credentials() {
    let f = Fixture::new();
    f.turn(0, "Authorization: Bearer synthetic-token", "complete");
    f.db.configure_memory("a", Some(&f.model), false).unwrap();
    f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap();
    let input = f.claim();
    assert!(!f.db.memory_settings("a").unwrap().enabled);
    assert_eq!((input.from_seq, input.to_seq), (0, 2));
    let endpoint = f.db.chat_endpoint(&f.model).unwrap();
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    let result = hino_chat_core::dispatch::RequestDispatcher::dispatch_memory(
        &state, &input, &endpoint, &tokio_util::sync::CancellationToken::new(),
        |_, _| async { panic!("recognized credentials must never reach proxy resolution") },
    ).await;
    assert!(matches!(result, Err(ExecutionError::ProtectedPayload)));
    assert_eq!(count(&f.sql, "memory_attempts"), 0);
    assert_eq!(count(&f.sql, "memory_remote_deliveries"), 0);
}

#[tokio::test]
async fn expired_organizer_grant_cannot_resolve_proxy_or_charge_budget() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "合成事实已授权但授权过期", "complete");
    let input = f.claim();
    let before = chrono::Utc::now().timestamp();
    f.sql.execute("UPDATE memory_remote_grants SET approved_at=?1,expires_at=?2 WHERE purpose='live'",
        params![before-2,before-1]).unwrap();
    let endpoint = f.db.chat_endpoint(&f.model).unwrap();
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    let result = hino_chat_core::dispatch::RequestDispatcher::dispatch_memory(
        &state, &input, &endpoint, &tokio_util::sync::CancellationToken::new(),
        |_, _| async { panic!("expired grant must stop before proxy resolution") },
    ).await;
    assert!(matches!(result, Err(ExecutionError::ConsentRequired)));
    assert_eq!(count(&f.sql, "memory_attempts"), 0);
    assert_eq!(count(&f.sql, "memory_remote_deliveries"), 0);
}

#[tokio::test]
async fn j_life_foreground_preempts_without_waiting_and_typing_defers_claim() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    assert!(state.begin_memory_work().unwrap().is_none()); // startup input idle <60s
    state.note_memory_input();
    assert!(state.begin_memory_work().unwrap().is_none());
    let input = state
        .with_db(|db| {
            db.enqueue_memory_jobs(1_793_000_000)?;
            db.claim_memory_job("s", chrono::Utc::now().timestamp())
        })
        .unwrap()
        .unwrap();
    let cancel = tokio_util::sync::CancellationToken::new();
    state.register_memory_work(input, cancel.clone()).unwrap();
    let start = std::time::Instant::now();
    state
        .begin_submission("front", "c", tokio_util::sync::CancellationToken::new())
        .unwrap();
    assert!(cancel.is_cancelled());
    assert!(start.elapsed() < std::time::Duration::from_millis(200));
    state.shutdown_memory_work().unwrap();
    assert_eq!(
        f.sql
            .query_row("SELECT status FROM memory_jobs", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "pending"
    );
}

#[test]
fn j_live_trigger_needs_three_complete_turns_and_tail_age_is_bot_scoped() {
    let f = Fixture::new();
    f.enable();
    let unix = chrono::Utc::now().timestamp();
    for n in 1..3 {
        f.turn(n, "你好", "complete");
    }
    f.sql
        .execute(
            "UPDATE messages SET created_at=?",
            [chrono::Utc::now().to_rfc3339()],
        )
        .unwrap();
    f.db.enqueue_memory_jobs(unix).unwrap();
    assert_eq!(count(&f.sql, "memory_jobs"), 0);
    f.turn(3, "第三轮", "streaming");
    f.sql
        .execute(
            "UPDATE messages SET created_at=?",
            [chrono::Utc::now().to_rfc3339()],
        )
        .unwrap();
    f.db.enqueue_memory_jobs(unix).unwrap();
    assert_eq!(count(&f.sql, "memory_jobs"), 0);
    f.sql
        .execute("UPDATE messages SET status='complete' WHERE id='a3'", [])
        .unwrap();
    f.db.enqueue_memory_jobs(unix).unwrap();
    assert_eq!(count(&f.sql, "memory_jobs"), 1);
    let g = Fixture::new();
    g.enable();
    g.turn(1, "尾部", "complete");
    g.sql
        .execute(
            "UPDATE messages SET created_at=?",
            [chrono::DateTime::from_timestamp(unix - (23 * 3600 + 45 * 60 - 1), 0)
                .unwrap()
                .to_rfc3339()],
        )
        .unwrap();
    g.db.enqueue_memory_jobs(unix).unwrap();
    assert_eq!(g.count("memory_jobs"), 0);
    g.db.enqueue_memory_jobs(unix + 1).unwrap();
    assert_eq!(g.count("memory_jobs"), 1);
}

#[test]
fn j_consent_backfill_requires_bot_and_complete_fixed_range() {
    let f = Fixture::new();
    f.turn(1, "旧的喜欢无糖咖啡", "complete");
    f.enable();
    assert!(f.db.authorize_memory_backfill("b", "c", 0, 2).is_err());
    assert!(f.db.authorize_memory_backfill("a", "c", 0, 1).is_err());
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert_eq!(count(&f.sql, "memory_jobs"), 0);
    f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap();
    let input = f.claim();
    assert_eq!(input.to_seq, 2);
    assert_eq!(input.sources.len(), 2);
    f.turn(2, "新增消息", "complete");
    assert_eq!(input.to_seq, 2);
    let empty = MemoryProposal {
        protocol_version: 1,
        job_id: input.job_id.clone(),
        changes: vec![],
    };
    f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, empty).unwrap())
        .unwrap();
    assert_eq!(
        f.sql
            .query_row(
                "SELECT consumed_seq FROM memory_backfill_consent",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
    assert_eq!(count(&f.sql, "memory_progress"), 0);
}

#[test]
fn j_budget_all_three_caps_unknown_usage_and_model_edits_preserve_ledger() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let attempt = f.db.reserve_memory_attempt(&input, "2026-10-26").unwrap();
    let before = f.db.memory_budget("2026-10-26").unwrap();
    f.db.finish_memory_attempt(&attempt, "cancelled", None, None)
        .unwrap();
    assert_eq!(
        f.db.memory_budget("2026-10-26").unwrap().input_reserved,
        before.input_reserved
    );
    for (day, attempts, i, o) in [
        ("2026-10-27", 20, 0, 0),
        ("2026-10-28", 0, 159999, 0),
        ("2026-10-29", 0, 0, 19999),
    ] {
        f.sql
            .execute(
                "INSERT INTO memory_daily_budget VALUES(?,?,?,?)",
                params![day, attempts, i, o],
            )
            .unwrap();
        assert!(f.db.reserve_memory_attempt(&input, day).is_err());
    }
    f.db.finish_memory_attempt(
        &attempt,
        "success",
        Some((Some(200000), Some(25000))),
        Some(200),
    )
    .unwrap();
    assert_eq!(
        f.db.memory_budget("2026-10-26").unwrap().input_reserved,
        200000
    );
    let p = f.db.chat_profile(&f.model).unwrap();
    f.db.save_chat_profile(&f.model, p).unwrap();
    assert!(f.db.validate_memory_job(&input).is_err());
    assert_eq!(f.db.memory_budget("2026-10-26").unwrap().attempts, 1);
    f.db.configure_memory("a", Some(&f.model), true).unwrap();
    assert_eq!(
        f.db.memory_budget("2026-10-26").unwrap().output_reserved,
        25000
    );
}

#[test]
fn j_policy_duplicate_fact_ordinary_day_and_distinct_meaningful_episodes() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let mut p = proposal(&input, "喜欢无糖咖啡");
    p.changes.push(p.changes[0].clone());
    let r =
        f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
            .unwrap();
    assert_eq!(r.memory_ids.len(), 1);
    assert_eq!(count(&f.sql, "memory_items"), 1);
    f.turn(2, "今天吃了早餐", "complete");
    f.turn(3, "2026-10-26我共同确定十年项目的名字", "complete");
    f.turn(4, "2026-10-27我共同确定十年项目的名字", "complete");
    let input = f.claim();
    let mut p = proposal(&input, "今天吃了早餐");
    p.changes[0].draft.sources = vec![SourceInput::Message {
        message_id: "u2".into(),
        support: SupportKind::Full,
    }];
    p.changes[0].evidence_quote = Some("今天吃了早餐".into());
    p.changes[0].reason = ChangeReason::Ordinary;
    let mut meaningful = p.changes[0].clone();
    meaningful.reason = ChangeReason::MeaningfulEpisode;
    meaningful.draft.kind = MemoryKind::Episode;
    meaningful.draft.content = "共同确定十年项目的名字".into();
    meaningful.evidence_quote = Some("2026-10-26我共同确定十年项目的名字".into());
    meaningful.draft.sources = vec![SourceInput::Message {
        message_id: "u3".into(),
        support: SupportKind::Full,
    }];
    meaningful.draft.occurred_start = Some("2026-10-26T00:00:00+08:00".into());
    bind_time(
        &mut meaningful,
        TimeField::OccurredStart,
        "u3",
        "2026-10-26",
    );
    let mut later = meaningful.clone();
    later.evidence_quote = Some("2026-10-27我共同确定十年项目的名字".into());
    later.draft.sources = vec![SourceInput::Message {
        message_id: "u4".into(),
        support: SupportKind::Full,
    }];
    later.draft.occurred_start = Some("2026-10-27T00:00:00+08:00".into());
    bind_time(&mut later, TimeField::OccurredStart, "u4", "2026-10-27");
    p.protocol_version = 2;
    p.changes.extend([meaningful, later]);
    let r =
        f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
            .unwrap();
    assert_eq!(r.memory_ids.len(), 2);
    assert_eq!(count(&f.sql, "memory_items"), 3);
}

#[test]
fn j_priv_pending_corrected_forgotten_and_deleted_bot_cannot_write_back() {
    for mode in ["pending", "forget", "delete_bot"] {
        let f = Fixture::new();
        f.enable();
        f.turn(1, "喜欢无糖咖啡", "complete");
        let input = f.claim();
        let mut p = proposal(&input, "喜欢无糖咖啡");
        p.protocol_version = 2;
        p.changes[0].draft.occurred_start = Some(input.messages[0].source.recorded_at.clone());
        let plan = UpdatePolicy::validate(&input, p).unwrap();
        let s = f.db.memory_store();
        let scope = s.scope("a").unwrap();
        match mode {
            "pending" => {
                s.begin_privacy(
                    &scope,
                    "pending",
                    vec![TargetRef::Message {
                        id: "u1".into(),
                        revision: 1,
                    }],
                    false,
                )
                .unwrap();
            }
            "forget" => {
                s.apply_user_mutation(
                    &scope,
                    UserMutation::RemoveSource {
                        operation_id: "forget".into(),
                        message_id: "u1".into(),
                    },
                )
                .unwrap();
            }
            _ => {
                f.sql.execute("DELETE FROM bots WHERE id='a'", []).unwrap();
            }
        }
        assert!(f.db.commit_memory_job(&input, plan).is_err());
        assert_eq!(count(&f.sql, "memory_items"), 0);
        assert!(f.db.memory_settings("b").is_ok());
    }
}

#[tokio::test]
async fn j_priv_change_during_proxy_resolution_never_posts_or_reserves() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    let endpoint = state
        .with_db(|db| db.chat_endpoint(&input.model_entry_id))
        .unwrap();
    let result = hino_chat_core::dispatch::RequestDispatcher::dispatch_memory(
        &state,
        &input,
        &endpoint,
        &tokio_util::sync::CancellationToken::new(),
        |_, _| async {
            state.with_db(|db| {
                let s = db.memory_store();
                let scope = s.scope("a").unwrap();
                s.begin_privacy(
                    &scope,
                    "race",
                    vec![TargetRef::Message {
                        id: "u1".into(),
                        revision: 1,
                    }],
                    false,
                )
                .map_err(|e| e.to_string())
            })?;
            Ok(reqwest::Client::builder().no_proxy().build().unwrap())
        },
    )
    .await;
    assert_eq!(result.unwrap_err(), ExecutionError::Stale);
    assert_eq!(count(&f.sql, "memory_attempts"), 0);
}

#[tokio::test]
async fn j_life_stalled_http_is_preempted_without_db_lock_and_restarts_safely() {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (sent, received) = tokio::sync::oneshot::channel();
    let f = Fixture::new();
    f.sql
        .execute(
            "UPDATE providers SET base_url=?",
            [format!("http://127.0.0.1:{port}/v1")],
        )
        .unwrap();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut b = [0; 8192];
        let n = socket.read(&mut b).unwrap();
        assert!(n > 0);
        sent.send(()).unwrap();
        loop {
            match socket.read(&mut b) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => panic!("request was not cancelled"),
            }
        }
    });
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    let cancel = tokio_util::sync::CancellationToken::new();
    state
        .register_memory_work(input.clone(), cancel.clone())
        .unwrap();
    let work = state.run_memory_work(input, cancel);
    let foreground = async {
        received.await.unwrap();
        let start = std::time::Instant::now();
        state.with_db(|db| db.memory_settings("a")).unwrap();
        state
            .begin_submission("front", "c", tokio_util::sync::CancellationToken::new())
            .unwrap();
        assert!(start.elapsed() < std::time::Duration::from_millis(200));
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(work, foreground);
    })
    .await
    .unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        tokio::task::spawn_blocking(move || server.join().unwrap()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(count(&f.sql, "memory_attempts"), 1);
    assert_eq!(count(&f.sql, "memory_progress"), 0);
    assert_eq!(
        f.sql
            .query_row("SELECT status FROM memory_jobs", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "pending"
    );
}

#[test]
fn j_revision_own_commit_does_not_pause_other_conversation_ranges() {
    let f = Fixture::new();
    f.sql.execute("INSERT INTO conversations(id,title,bot_id,updated_at) VALUES('second','second','a','now')",[]).unwrap();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    f.sql.execute_batch("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES('u-second','second','second','user','喜欢水彩','complete','','2026-10-24T00:00:00+08:00'),('a-second','second','second','assistant','收到','complete','','2026-10-24T00:00:00+08:00');").unwrap();
    let input = f.claim();
    f.db.commit_memory_job(
        &input,
        UpdatePolicy::validate(&input, proposal(&input, "喜欢无糖咖啡")).unwrap(),
    )
    .unwrap();
    let next =
        f.db.claim_memory_job("session", chrono::Utc::now().timestamp())
            .unwrap();
    assert!(next.is_some());
    assert_eq!(next.unwrap().conversation_id, "second");
}

#[test]
fn j_exact_duplicate_keeps_new_independent_source_after_old_cleanup() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let input = f.claim();
    let mid =
        f.db.commit_memory_job(
            &input,
            UpdatePolicy::validate(&input, proposal(&input, "喜欢无糖咖啡")).unwrap(),
        )
        .unwrap()
        .memory_ids
        .remove(0);
    f.sql.execute_batch("INSERT INTO conversations(id,title,bot_id,updated_at) VALUES('second','second','a','now'); INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES('u2','second','second','user','喜欢无糖咖啡','complete','','2026-10-24T00:00:00+08:00'),('a2','second','second','assistant','收到','complete','','2026-10-24T00:00:00+08:00');").unwrap();
    let input = f.claim();
    let mut p = proposal(&input, "喜欢无糖咖啡");
    p.changes[0].draft.sources = vec![SourceInput::Message {
        message_id: "u2".into(),
        support: SupportKind::Full,
    }];
    f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
        .unwrap();
    f.db.delete_conversation_with_memories("c", true).unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    let view = s
        .read_view(
            &scope,
            &ReadRequest {
                memory_ids: vec![mid.clone()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(view.memories.len(), 1);
    assert_eq!(count(&f.sql, "memory_items"), 1);
    assert!(s
        .sources(&scope, &mid)
        .unwrap()
        .iter()
        .any(|s| s.source_ref == "u2"));
}

#[test]
fn j_duplicate_drafts_preserve_distinct_complete_partial_cohorts() {
    let f = Fixture::new();
    f.enable();
    let store = f.db.memory_store();
    let scope = store.scope("a").unwrap();
    let mut saved = Vec::new();
    let mut first_known = None;
    for pair in [[1, 2], [3, 4]] {
        f.turn(pair[0], "喜欢无糖咖啡", "complete");
        f.turn(pair[1], "平时我也喜欢无糖咖啡", "complete");
        let input = f.claim();
        let mut candidate = proposal(&input, "平时喜欢无糖咖啡");
        candidate.changes[0].draft.sources = pair
            .into_iter()
            .map(|n| SourceInput::Message {
                message_id: format!("u{n}"),
                support: SupportKind::Partial,
            })
            .collect();
        let receipt = f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, candidate).unwrap())
            .unwrap();
        if first_known.is_none() {
            first_known = Some(store.read_version_at(&scope, &receipt.memory_ids[0], &TemporalRead::default())
                .unwrap().unwrap().known_from_us);
        }
        saved.extend(receipt.memory_ids);
    }
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0], saved[1]);
    let earlier = TemporalRead { known_at_us: first_known, effective_at: None };
    assert!(store.read_version_at(&scope, &saved[0], &earlier).unwrap().is_some());
    let remove = |source: &str| {
        store.apply_user_mutation(
            &scope,
            UserMutation::RemoveSource {
                operation_id: format!("remove-{source}"),
                message_id: source.into(),
            },
        ).unwrap();
    };
    remove("u1");
    let recall = MemoryRetriever::search(&store, &scope, "平时喜欢无糖咖啡", 5).unwrap();
    assert_eq!(recall.items.len(), 1);
    let eligible: Vec<_> = recall.items[0].sources.iter().map(|source| source.source_ref.as_str()).collect();
    assert_eq!(eligible, ["u3", "u4"]);
    assert!(store.read_version_at(&scope, &saved[0], &earlier).unwrap().is_none());
    let archives: i64 = f.sql.query_row(
        "SELECT count(*) FROM memory_item_history WHERE bot_id='a' AND memory_id=?",
        [&saved[0]], |row| row.get(0),
    ).unwrap();
    assert_eq!(archives, 0, "later evidence must not preserve an earlier revoked body");
    remove("u3");
    assert!(MemoryRetriever::search(&store, &scope, "平时喜欢无糖咖啡", 5).unwrap().items.is_empty());
}

#[tokio::test]
async fn j_http_finish_metadata_and_usage_survive_incomplete_responses() {
    use std::io::{Read, Write};
    for finish in [
        Some(serde_json::json!("stop")),
        Some(serde_json::json!("length")),
        None,
        Some(serde_json::Value::Null),
        Some(serde_json::json!({"private":"RAW_RESPONSE_MUST_NOT_BE_SAVED"})),
    ] {
        for usage in [
            Some(serde_json::json!({"prompt_tokens":9000,"completion_tokens":1024})),
            None,
            Some(serde_json::json!({"completion_tokens":1536})),
        ] {
            let f = Fixture::new();
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            f.sql
                .execute(
                    "UPDATE providers SET base_url=?",
                    [format!("http://127.0.0.1:{port}/v1")],
                )
                .unwrap();
            f.enable();
            f.turn(1, "喜欢无糖咖啡", "complete");
            let input = f.claim();
            let mut response = serde_json::json!({"choices":[{"message":{"content":serde_json::json!({"protocol_version":2,"job_id":input.job_id,"changes":[]}).to_string()}}],"private":"RAW_RESPONSE_MUST_NOT_BE_SAVED"});
            if let Some(reason) = &finish {
                response["choices"][0]["finish_reason"] = reason.clone();
            }
            if let Some(tokens) = &usage {
                response["usage"] = tokens.clone();
            }
            let body = response.to_string();
            listener.set_nonblocking(true).unwrap();
            let server = std::thread::spawn(move || {
                let start = std::time::Instant::now();
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && start.elapsed() < std::time::Duration::from_secs(5) =>
                        {
                            std::thread::sleep(std::time::Duration::from_millis(10))
                        }
                        Err(e) => panic!("local HTTP accept: {e}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let mut raw = vec![];
                let mut buffer = [0; 8192];
                loop {
                    let n = socket.read(&mut buffer).unwrap();
                    assert!(n > 0);
                    raw.extend_from_slice(&buffer[..n]);
                    if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&raw[..i]);
                        let length: usize = headers
                            .lines()
                            .find_map(|line| {
                                line.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap())
                            })
                            .unwrap();
                        if raw.len() >= i + 4 + length {
                            break;
                        }
                    }
                }
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            });
            let state = hino_chat_core::chat::AppState::new(Ok(f.db));
            let cancel = tokio_util::sync::CancellationToken::new();
            state
                .register_memory_work(input.clone(), cancel.clone())
                .unwrap();
            state.run_memory_work(input.clone(), cancel).await;
            server.join().unwrap();
            let (status,error,retry,result):(String,Option<String>,i64,Option<String>)=f.sql.query_row("SELECT status,error_code,retry_count,result_json FROM memory_jobs WHERE job_id=?",[&input.job_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
            let (actual_input, actual_output, http, outcome): (
                Option<i64>,
                Option<i64>,
                Option<i64>,
                String,
            ) = f
                .sql
                .query_row(
                    "SELECT used_input,used_output,http_status,outcome FROM memory_attempts",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            let expected_input = usage
                .as_ref()
                .and_then(|v| v.get("prompt_tokens"))
                .and_then(|v| v.as_i64());
            let expected_output = usage
                .as_ref()
                .and_then(|v| v.get("completion_tokens"))
                .and_then(|v| v.as_i64());
            assert_eq!(
                (actual_input, actual_output),
                (expected_input, expected_output)
            );
            assert_eq!(http, Some(200));
            assert_eq!(retry, 0);
            assert_eq!(count(&f.sql, "memory_attempts"), 1);
            assert_eq!(count(&f.sql, "memory_items"), 0);
            let result = result.expect("response outcome must be recorded");
            assert!(!result.contains("RAW_RESPONSE_MUST_NOT_BE_SAVED"));
            assert!(!result.contains("咖啡"));
            let result: serde_json::Value = serde_json::from_str(&result).unwrap();
            if finish.as_ref().and_then(|v| v.as_str()) == Some("stop") {
                assert_eq!(status, "succeeded");
                assert_eq!(error, None);
                assert_eq!(outcome, "success");
                assert_eq!(count(&f.sql, "memory_progress"), 1);
                assert_eq!(result["diagnostics"]["parsed_proposals"], 0);
            } else {
                assert_eq!(status, "paused");
                assert_eq!(error.as_deref(), Some("truncated"));
                assert_eq!(outcome, "truncated");
                assert_eq!(count(&f.sql, "memory_progress"), 0);
                let d = &result["response_diagnostics"];
                assert_eq!(d["failure_stage"], "response_finish_reason");
                assert_eq!(
                    d["finish_reason"],
                    finish
                        .as_ref()
                        .and_then(|v| v.as_str())
                        .map_or(serde_json::Value::Null, |v| serde_json::json!(v))
                );
                assert_eq!(
                    d["finish_reason_state"],
                    match &finish {
                        None => "missing",
                        Some(serde_json::Value::Null) => "null",
                        Some(serde_json::Value::String(_)) => "present",
                        _ => "invalid_type",
                    }
                );
                assert!(
                    result.get("diagnostics").is_none(),
                    "proposal parsing was not reached"
                );
                assert!(d["attempt_id"].as_str().is_some());
            }
            if expected_input == Some(9000) {
                assert_eq!(
                    state
                        .with_db(|db| db.memory_budget(&memory_budget_day()))
                        .unwrap()
                        .input_reserved,
                    9000,
                    "usage must not be double charged"
                );
            }
        }
    }
}

#[tokio::test]
async fn j_http_error_classification_invalid_and_truncated_outputs_never_commit() {
    use std::io::{Read, Write};
    for (status, body, expected) in [
        (401, "{}", ExecutionError::Auth),
        (403, "{}", ExecutionError::Auth),
        (404, "{}", ExecutionError::Model),
        (429, "{}", ExecutionError::RateLimitUnknown),
        (
            429,
            r#"{"error":{"code":"insufficient_quota"}}"#,
            ExecutionError::Quota,
        ),
        (503, "{}", ExecutionError::Server),
        (200, "not-json", ExecutionError::InvalidProposal),
        (
            200,
            r#"{"choices":[{"message":{"content":"{}"},"finish_reason":"length"}]}"#,
            ExecutionError::Truncated,
        ),
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let f = Fixture::new();
        f.sql
            .execute(
                "UPDATE providers SET base_url=?",
                [format!("http://127.0.0.1:{port}/v1")],
            )
            .unwrap();
        f.enable();
        f.turn(1, "喜欢无糖咖啡", "complete");
        let input = f.claim();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut b = [0; 8192];
            let mut raw = vec![];
            loop {
                let n = socket.read(&mut b).unwrap();
                assert!(n > 0);
                raw.extend_from_slice(&b[..n]);
                if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let header = String::from_utf8_lossy(&raw[..i]);
                    let len: usize = header
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|s| s.trim().to_owned())
                        })
                        .unwrap()
                        .parse()
                        .unwrap();
                    if raw.len() >= i + 4 + len {
                        break;
                    }
                }
            }
            write!(
                socket,
                "HTTP/1.1 {status} Status\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let state = hino_chat_core::chat::AppState::new(Ok(f.db));
        let endpoint = state
            .with_db(|db| db.chat_endpoint(&input.model_entry_id))
            .unwrap();
        let error = ApiMemoryExecutor {
            state: &state,
            endpoint: &endpoint,
        }
        .execute(&input, &tokio_util::sync::CancellationToken::new())
        .await
        .unwrap_err();
        assert_eq!(error, expected);
        state
            .with_db(|db| db.fail_memory_job(&input, error, chrono::Utc::now().timestamp()))
            .unwrap();
        server.join().unwrap();
        assert_eq!(count(&f.sql, "memory_attempts"), 1);
        assert_eq!(count(&f.sql, "memory_progress"), 0);
        assert_eq!(count(&f.sql, "memory_items"), 0);
        let (used, mode): (Option<i64>, String) = f
            .sql
            .query_row(
                "SELECT used_input,counting_mode FROM memory_attempts",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(used, None);
        assert_eq!(mode, "utf8_conservative");
    }
}

#[test]
fn j_correction_matching_existing_fact_still_retires_wrong_target() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "住在上海，也在成都工作", "complete");
    let input = f.claim();
    let mut p = proposal(&input, "住在上海");
    p.changes[0].evidence_quote = Some("住在上海，也在成都工作".into());
    let wrong =
        f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
            .unwrap()
            .memory_ids
            .remove(0);
    f.turn(2, "我一直住在成都", "complete");
    let input = f.claim();
    let mut p = proposal(&input, "住在成都");
    p.changes[0].draft.sources = vec![SourceInput::Message {
        message_id: "u2".into(),
        support: SupportKind::Full,
    }];
    p.changes[0].evidence_quote = Some("我一直住在成都".into());
    f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
        .unwrap();
    f.turn(3, "住在上海是我之前说错了，我一直住在成都", "complete");
    let input = f.claim();
    assert!(
        input.candidates.iter().any(|m| m.id == wrong),
        "missing explicit old fact: {:?}",
        input.candidates
    );
    let mut p = proposal(&input, "住在成都");
    p.changes[0].action = ChangeAction::Correction;
    p.changes[0].target = Some(MemoryRef {
        id: wrong.clone(),
        revision: 1,
    });
    p.changes[0].draft.sources = vec![SourceInput::Message {
        message_id: "u3".into(),
        support: SupportKind::Full,
    }];
    p.changes[0].evidence_quote = Some("住在上海是我之前说错了，我一直住在成都".into());
    f.db.commit_memory_job(&input, UpdatePolicy::validate(&input, p).unwrap())
        .unwrap();
    let s = f.db.memory_store();
    let scope = s.scope("a").unwrap();
    assert_eq!(
        s.inspect(&scope, &wrong).unwrap().status,
        MemoryStatus::Invalid
    );
    assert_eq!(count(&f.sql, "memory_items"), 2);
    assert!(s
        .read_view(
            &scope,
            &ReadRequest {
                message_ids: vec!["u1".into()],
                ..Default::default()
            }
        )
        .unwrap()
        .messages
        .is_empty());
}

#[test]
fn j_consent_ranges_are_paged_and_never_cross_bot() {
    let f = Fixture::new();
    for n in 0..55 {
        let conv = format!("history-{n}");
        f.sql
            .execute(
                "INSERT INTO conversations(id,title,bot_id,updated_at) VALUES(?,?,'a','now')",
                params![conv, conv],
            )
            .unwrap();
        f.sql.execute("INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at) VALUES(?,?,?,'user','旧资料','complete','','2026-10-24T00:00:00+08:00')",params![conv,conv,conv]).unwrap();
    }
    let first = f.db.memory_history_ranges("a", None).unwrap();
    assert_eq!(first.len(), 50);
    let second =
        f.db.memory_history_ranges("a", Some(first.last().unwrap().position))
            .unwrap();
    assert_eq!(second.len(), 5);
    assert!(second.iter().any(|r| r.conversation_id == "history-0"));
    assert!(f.db.memory_history_ranges("b", None).unwrap().is_empty());
    assert_eq!(count(&f.sql, "memory_backfill_consent"), 0);
}

#[tokio::test]
async fn j_network_disconnect_consumes_two_attempts_then_pauses() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let f = Fixture::new();
    f.sql
        .execute(
            "UPDATE providers SET base_url=?",
            [format!("http://127.0.0.1:{port}/v1")],
        )
        .unwrap();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let mut input = f.claim();
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    for n in 1..=2 {
        let endpoint = state
            .with_db(|db| db.chat_endpoint(&input.model_entry_id))
            .unwrap();
        let e = ApiMemoryExecutor {
            state: &state,
            endpoint: &endpoint,
        }
        .execute(&input, &tokio_util::sync::CancellationToken::new())
        .await
        .unwrap_err();
        assert_eq!(e, ExecutionError::Network);
        state
            .with_db(|db| db.fail_memory_job(&input, e, chrono::Utc::now().timestamp()))
            .unwrap();
        assert_eq!(count(&f.sql, "memory_attempts"), n);
        if n < 2 {
            let next = f
                .sql
                .query_row("SELECT next_run FROM memory_jobs", [], |r| r.get(0))
                .unwrap();
            input = state
                .with_db(|db| db.claim_memory_job("session", next))
                .unwrap()
                .unwrap();
        }
    }
    assert_eq!(
        f.sql
            .query_row("SELECT status FROM memory_jobs", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "paused"
    );
    assert_eq!(count(&f.sql, "memory_progress"), 0);
    assert_eq!(count(&f.sql, "memory_items"), 0);
}

#[test]
fn j_capabilities_unknown_output_never_enables_and_known_window_does_not_bypass() {
    let f = Fixture::new();
    let mut p = f.db.chat_profile(&f.model).unwrap();
    p.output_parameter = None;
    f.db.save_chat_profile(&f.model, p).unwrap();
    assert!(f.db.configure_memory("a", Some(&f.model), true).is_err());
    let mut p = f.db.chat_profile(&f.model).unwrap();
    p.output_parameter = Some("max_tokens".into());
    p.window = Some(2048);
    p.manual_window = Some(2048);
    f.db.save_chat_profile(&f.model, p).unwrap();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert!(f
        .db
        .claim_memory_job("session", chrono::Utc::now().timestamp())
        .unwrap()
        .is_none());
    assert_eq!(count(&f.sql, "memory_attempts"), 0);
    assert_eq!(count(&f.sql, "memory_progress"), 0);
}

fn phase3_commit_empty(db: &Db, input: &ExecutionInput) -> JobCommitReceipt {
    let p = MemoryProposal {
        protocol_version: MEMORY_PROTOCOL_VERSION,
        job_id: input.job_id.clone(),
        changes: vec![],
    };
    db.commit_memory_job(input, UpdatePolicy::validate(input, p).unwrap())
        .unwrap()
}

#[test]
fn phase3_batches_never_exceed_eight_new_turns_and_keep_the_tail() {
    let f = Fixture::new();
    f.enable();
    for n in 1..=11 {
        f.turn(n, "a distinct durable fact", "complete");
    }
    let first = f.claim();
    assert_eq!((first.from_seq, first.to_seq), (0, 16));
    phase3_commit_empty(&f.db, &first);
    let second = f.claim();
    assert_eq!((second.from_seq, second.to_seq), (16, 22));
}

#[test]
fn phase3_edit_reopens_only_the_completed_window_containing_the_source() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let first = f.claim();
    let plan = UpdatePolicy::validate(&first, proposal(&first, "喜欢无糖咖啡")).unwrap();
    let old = f.db.commit_memory_job(&first, plan).unwrap();
    f.turn(2, "另一会话内容", "complete");
    let second = f.claim();
    phase3_commit_empty(&f.db, &second);
    f.sql
        .execute("UPDATE messages SET content='喜欢燕麦茶' WHERE id='u1'", [])
        .unwrap();
    let store = f.db.memory_store();
    let scope = store.scope("a").unwrap();
    assert!(MemoryRetriever::search(&store, &scope, "喜欢无糖咖啡", 5)
        .unwrap()
        .items
        .is_empty());
    let repair = f.claim();
    assert_ne!(repair.job_id, first.job_id);
    assert_eq!((repair.from_seq, repair.to_seq), (0, 2));
    assert_eq!(repair.sources[0].revision, first.sources[0].revision + 1);
    let mut p = proposal(&repair, "喜欢燕麦茶");
    p.changes[0].evidence_quote = Some("喜欢燕麦茶".into());
    let plan = UpdatePolicy::validate(&repair, p).unwrap();
    let saved = f.db.commit_memory_job(&repair, plan).unwrap();
    assert_ne!(old.memory_ids, saved.memory_ids);
    assert_eq!(
        f.sql
            .query_row("SELECT consumed_seq FROM memory_progress", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        4
    );
    f.db.enqueue_memory_jobs(1_793_000_000).unwrap();
    assert_eq!(f.count("memory_jobs"), 3);
    assert_eq!(
        f.db.commit_memory_job(
            &first,
            UpdatePolicy::validate(&first, proposal(&first, "喜欢无糖咖啡")).unwrap()
        )
        .unwrap()
        .memory_ids,
        old.memory_ids
    );
}

#[test]
fn phase3_round_robin_survives_reopen_and_serves_a_second_bot() {
    let f = Fixture::new();
    f.enable();
    f.db.configure_memory("b", Some(&f.model), true).unwrap();
    let mut convs = vec!["c".to_string()];
    for n in 1..=4 {
        let conv = format!("extra-{n}");
        f.sql
            .execute(
                "INSERT INTO conversations(id,title,bot_id,updated_at) VALUES(?,'Extra','a','now')",
                [&conv],
            )
            .unwrap();
        convs.push(conv);
    }
    convs.push("b-c".into());
    for (n, conv) in convs.iter().enumerate() {
        f.turn(n as i64, "Synthetic fact", "complete");
        f.sql
            .execute(
                "UPDATE messages SET conversation_id=? WHERE turn_id=?",
                params![conv, format!("t{n}")],
            )
            .unwrap();
    }
    let first = f.claim();
    assert_eq!(first.bot_id, "a");
    phase3_commit_empty(&f.db, &first);
    let reopened = Db::open(&f.path).unwrap();
    let second = reopened
        .claim_memory_job("new-session", chrono::Utc::now().timestamp())
        .unwrap()
        .unwrap();
    assert_eq!(second.bot_id, "b");
}

#[test]
fn phase3_daily_budget_keeps_the_window_pending_without_a_paid_attempt() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "Synthetic fact", "complete");
    let day = memory_budget_day();
    f.sql
        .execute(
            "INSERT INTO memory_daily_budget(budget_day,attempts) VALUES(?,20)",
            [&day],
        )
        .unwrap();

    let unix = chrono::Utc::now().timestamp();
    f.db.enqueue_memory_jobs(unix).unwrap();
    assert!(f
        .db
        .claim_memory_job("before-reset", unix)
        .unwrap()
        .is_none());
    let jobs = f.db.memory_settings("a").unwrap().jobs;
    let waiting = &jobs[0];
    assert_eq!(waiting.status, "retry_wait");
    assert_eq!(waiting.error_code.as_deref(), Some("daily_budget"));
    assert_eq!(waiting.retry_count, 0);
    assert!(waiting.next_run > unix);
    assert_eq!(f.count("memory_attempts"), 0);
    assert_eq!(f.count("memory_progress"), 0);

    let reopened = Db::open(&f.path).unwrap();
    assert!(reopened
        .claim_memory_job("after-restart", waiting.next_run - 1)
        .unwrap()
        .is_none());
    let input = reopened
        .claim_memory_job("after-reset", waiting.next_run)
        .unwrap()
        .unwrap();
    assert_eq!(input.job_id, waiting.job_id);
    assert_eq!(reopened.memory_budget(&day).unwrap().attempts, 20);
}

#[tokio::test]
async fn phase3_unknown_429_defers_other_bots_on_the_route_until_the_next_day() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let f = Fixture::new();
    f.sql
        .execute(
            "UPDATE providers SET base_url=?",
            [format!("http://{}/v1", listener.local_addr().unwrap())],
        )
        .unwrap();
    f.enable();
    f.db.configure_memory("b", Some(&f.model), true).unwrap();
    f.turn(1, "Synthetic first fact", "complete");
    f.turn(2, "Synthetic second fact", "complete");
    f.sql
        .execute(
            "UPDATE messages SET conversation_id='b-c' WHERE turn_id='t2'",
            [],
        )
        .unwrap();
    let input = f.claim();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut request = [0; 8192];
        assert!(socket.read(&mut request).unwrap() > 0);
        write!(
            socket,
            "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        )
        .unwrap();
    });
    let state = hino_chat_core::chat::AppState::new(Ok(f.db));
    state
        .run_memory_work(input.clone(), tokio_util::sync::CancellationToken::new())
        .await;
    server.join().unwrap();
    let first = state
        .with_db(|db| db.memory_settings("a"))
        .unwrap()
        .jobs
        .remove(0);
    assert_eq!(first.status, "retry_wait");
    assert_eq!(first.error_code.as_deref(), Some("rate_limit_unknown"));
    assert_eq!(first.retry_count, 1);
    assert!(first.next_run > chrono::Utc::now().timestamp());

    let reopened = Db::open(&f.path).unwrap();
    assert!(reopened
        .claim_memory_job("same-day", first.next_run - 1)
        .unwrap()
        .is_none());
    let other = reopened.memory_settings("b").unwrap().jobs.remove(0);
    assert_eq!(other.error_code.as_deref(), Some("route_backoff"));
    assert_eq!(other.next_run, first.next_run);
    assert_eq!(count(&f.sql, "memory_attempts"), 1);
    assert_eq!(count(&f.sql, "memory_remote_deliveries"), 1);
    assert_eq!(count(&f.sql, "memory_progress"), 0);
    let ready = reopened
        .claim_memory_job("next-day", first.next_run)
        .unwrap()
        .unwrap();
    assert_eq!(ready.bot_id, "b");
}

#[test]
fn phase3_same_fact_from_edited_text_regains_current_evidence_without_a_duplicate() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let old = f.claim();
    let draft = proposal(&old, "喜欢无糖咖啡");
    let original =
        f.db.commit_memory_job(&old, UpdatePolicy::validate(&old, draft).unwrap())
            .unwrap();

    f.sql
        .execute(
            "UPDATE messages SET content='我一直喜欢无糖咖啡' WHERE id='u1'",
            [],
        )
        .unwrap();
    let repair = f.claim();
    let mut draft = proposal(&repair, "喜欢无糖咖啡");
    draft.changes[0].evidence_quote = Some("我一直喜欢无糖咖啡".into());
    let receipt =
        f.db.commit_memory_job(&repair, UpdatePolicy::validate(&repair, draft).unwrap())
            .unwrap();
    assert_eq!(original.memory_ids, receipt.memory_ids);
    assert_eq!(
        receipt.diagnostics.unwrap().saved_or_linked_memories,
        Some(1)
    );
    let store = f.db.memory_store();
    let scope = store.scope("a").unwrap();
    let hits = MemoryRetriever::search(&store, &scope, "喜欢无糖咖啡", 5)
        .unwrap()
        .items;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].memory.id, original.memory_ids[0]);
    assert_eq!(f.count("memory_items"), 1);
}

#[test]
fn phase3_restart_only_replays_the_uncommitted_window_and_keeps_its_unknown_charge() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "喜欢无糖咖啡", "complete");
    let first = f.claim();
    let completed =
        f.db.commit_memory_job(
            &first,
            UpdatePolicy::validate(&first, proposal(&first, "喜欢无糖咖啡")).unwrap(),
        )
        .unwrap();
    f.turn(2, "你好", "complete");

    let unix = chrono::Utc::now().timestamp();
    let pending = f.claim();
    let error = MemoryProposal {
        protocol_version: MEMORY_PROTOCOL_VERSION,
        job_id: "other".into(),
        changes: vec![],
    };
    assert!(UpdatePolicy::validate(&pending, error).is_err());
    f.db.fail_memory_job(&pending, ExecutionError::Network, unix)
        .unwrap();
    let next = f.db.memory_settings("a").unwrap().jobs[0].next_run;
    assert!(f
        .db
        .claim_memory_job("too-early", next - 1)
        .unwrap()
        .is_none());
    let interrupted = f.db.claim_memory_job("crashing", next).unwrap().unwrap();
    let day = memory_budget_day();
    f.db.reserve_memory_attempt(&interrupted, &day).unwrap();
    let reserved = f.db.memory_budget(&day).unwrap();
    drop(f.db);

    let reopened = Db::open(&f.path).unwrap();
    reopened.recover_memory_jobs("reopened").unwrap();
    let resumed = reopened
        .claim_memory_job("reopened", next)
        .unwrap()
        .unwrap();
    assert_eq!(resumed.job_id, pending.job_id);
    assert_eq!((resumed.from_seq, resumed.to_seq), (2, 4));
    assert_ne!(resumed.lease_owner, interrupted.lease_owner);
    assert!(reopened.validate_memory_job(&interrupted).is_err());
    assert_eq!(
        reopened.memory_budget(&day).unwrap().input_reserved,
        reserved.input_reserved
    );
    let empty = phase3_commit_empty(&reopened, &resumed);
    assert_eq!(empty.diagnostics.unwrap().parsed_proposals, 0);
    let jobs = reopened.memory_settings("a").unwrap().jobs;
    assert_eq!(jobs.len(), 2);
    assert!(jobs.iter().all(|job| job.status == "succeeded"));
    assert_eq!(
        count(&f.sql, "memory_items"),
        completed.memory_ids.len() as i64
    );
}

#[test]
fn phase3_concurrent_live_enqueue_and_claim_share_one_window() {
    let f = Fixture::new();
    f.enable();
    f.turn(1, "合成事实", "complete");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|n| {
                let barrier = barrier.clone();
                let path = &f.path;
                scope.spawn(move || {
                    let db = Db::open(path).unwrap();
                    let unix = chrono::Utc::now().timestamp();
                    barrier.wait();
                    db.enqueue_memory_jobs(unix).unwrap();
                    db.claim_memory_job(&format!("worker-{n}"), unix).unwrap()
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(results.len(), 1);
    assert_eq!(f.count("memory_jobs"), 1);
    phase3_commit_empty(&f.db, &results[0]);
    f.db.enqueue_memory_jobs(chrono::Utc::now().timestamp())
        .unwrap();
    assert_eq!(f.count("memory_jobs"), 1);
}

#[test]
fn phase3_identical_episode_text_keeps_independent_occurrences() {
    let f = Fixture::new();
    f.enable();
    let text = "我们一起完成了布景彩排";
    f.turn(1, text, "complete");
    f.turn(2, text, "complete");
    let first = f.claim();
    let episode = |input: &ExecutionInput, key: &str| {
        let mut change = proposal(input, text).changes.remove(0);
        change.draft.kind = MemoryKind::Episode;
        change.draft.sources = vec![SourceInput::Message {
            message_id: key.into(),
            support: SupportKind::Full,
        }];
        change.evidence_quote = Some(text.into());
        change.reason = ChangeReason::MeaningfulEpisode;
        change
    };
    let receipt = f.db.commit_memory_job(&first, UpdatePolicy::validate(&first, MemoryProposal {
        protocol_version: MEMORY_PROTOCOL_VERSION, job_id: first.job_id.clone(),
        changes: vec![episode(&first, "u1"), episode(&first, "u2")],
    }).unwrap()).unwrap();
    assert_eq!(receipt.memory_ids.len(), 2);
    assert_ne!(receipt.memory_ids[0], receipt.memory_ids[1]);

    f.turn(3, text, "complete");
    let next = f.claim();
    let next_receipt = f.db.commit_memory_job(&next, UpdatePolicy::validate(&next, MemoryProposal {
        protocol_version: MEMORY_PROTOCOL_VERSION, job_id: next.job_id.clone(),
        changes: vec![episode(&next, "u3")],
    }).unwrap()).unwrap();
    assert!(!receipt.memory_ids.contains(&next_receipt.memory_ids[0]));
    assert_eq!(f.count("memory_items"), 3);
    let store = f.db.memory_store();
    let scope = store.scope("a").unwrap();
    assert_eq!(MemoryRetriever::search(&store, &scope, text, 5).unwrap().items.len(), 3);
}

#[test]
fn phase3_backfill_reserves_capacity_for_live_until_evening() {
    use chrono::{Local, TimeZone};
    let f = Fixture::new();
    f.turn(0, "合成旧史", "complete");
    f.enable();
    f.db.authorize_memory_backfill("a", "c", 0, 2).unwrap();
    f.turn(1, "合成新来源", "complete");

    let day = Local::now().date_naive().succ_opt().unwrap();
    let unix = Local.from_local_datetime(&day.and_hms_opt(10, 0, 0).unwrap()).earliest().unwrap().timestamp();
    f.sql.execute("INSERT INTO memory_daily_budget(budget_day,attempts) VALUES(?,10)", [day.to_string()]).unwrap();
    f.db.enqueue_memory_jobs(unix).unwrap();
    let live = f.db.claim_memory_job("morning", unix).unwrap().unwrap();
    assert_eq!((live.from_seq, live.to_seq), (2, 4));
    phase3_commit_empty(&f.db, &live);
    assert!(f.db.claim_memory_job("morning", unix).unwrap().is_none());
    let backfill = f.db.memory_settings("a").unwrap().jobs.into_iter().find(|j| j.lane == "backfill").unwrap();
    assert_eq!(backfill.error_code.as_deref(), Some("backfill_reserve"));
    let evening = Local.from_local_datetime(&day.and_hms_opt(20, 0, 0).unwrap()).earliest().unwrap().timestamp();
    assert_eq!(backfill.next_run, evening);
    let resumed = f.db.claim_memory_job("evening", evening).unwrap().unwrap();
    assert_eq!(resumed.job_id, backfill.job_id);
}

#[test]
fn phase3_eligible_backfill_of_an_unserved_bot_is_not_starved_by_live_work() {
    let f = Fixture::new();
    f.enable();
    f.turn(0, "合成旧史", "complete");
    f.sql.execute("UPDATE messages SET conversation_id='b-c' WHERE turn_id='t0'", []).unwrap();
    f.db.configure_memory("b", Some(&f.model), true).unwrap();
    f.db.authorize_memory_backfill("b", "b-c", 0, 2).unwrap();
    f.turn(1, "合成新来源", "complete");
    let first = f.claim();
    assert_eq!(first.bot_id, "a");
    phase3_commit_empty(&f.db, &first);
    f.turn(2, "持续进入的新来源", "complete");
    let second = f.claim();
    assert_eq!(second.bot_id, "b");
    assert_eq!(second.conversation_id, "b-c");
}
