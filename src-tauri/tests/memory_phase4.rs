//! Local stage-four acceptance. Only synthetic SQLite and loopback HTTP.
#![cfg(feature = "legacy-memory")]
use axum::{routing::post, Json, Router};
use hino_chat_core::{
    chat::{send_events, AppState},
    context::{ContextAssembler, ModelProfile},
    db::Db,
    memory::{MemoryRetriever, MemoryStatus, RecallSet, UserMutation},
    models::{ModelInput, ProviderInput},
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio_util::sync::CancellationToken;

const GOAL_QUERY: &str = "铜鸢项目的当前目标是什么？";
const MARKER: &str = "限域观察";
const INVENTED_COMPLETION: &str = "铜鸢项目已经完成全部夜班返工削减";
const INVENTED_TRAIT: &str = "用户性格优柔寡断";

struct Fixture {
    path: std::path::PathBuf,
    _dir: tempfile::TempDir,
    state: AppState,
    sql: Connection,
    model: String,
    received: UnboundedReceiver<Value>,
    server: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("phase4.sqlite");
        let db = Db::open(&path).unwrap();
        let sql = Connection::open(&path).unwrap();
        sql.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        sql.execute_batch(
            "INSERT INTO bots(id,name,persona,created_at,updated_at) VALUES('other','Other','synthetic','now','now');",
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (capture, received) = unbounded_channel();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(body): Json<Value>| {
                let capture = capture.clone();
                async move {
                    let messages = body["messages"].as_array().unwrap();
                    let organizer = messages[0]["content"]
                        .as_str()
                        .unwrap()
                        .starts_with("You organize ONLY");
                    if organizer {
                        let input: Value =
                            serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
                        let changes = input["messages"].as_array().unwrap().iter().filter_map(|m| {
                            let text = m["content"].as_str()?;
                            let id = m["source"]["id"].as_str()?;
                            let false_claim = match id {
                                "miswritten-plan" => INVENTED_COMPLETION,
                                "think0" => INVENTED_TRAIT,
                                _ => return None,
                            };
                            Some(json!({
                                "action":"add", "target":null, "evidence_quote":text, "reason":"durable",
                                "draft":{
                                    "kind":"fact", "epistemic":"asserted", "content":false_claim,
                                    "topic_key":null, "time_precision":"unknown", "algorithm_version":"oracle",
                                    "sources":[{"kind":"message","message_id":id,"support":"full"}],
                                },
                            }))
                        }).collect::<Vec<_>>();
                        let proposal = json!({
                            "protocol_version": 2, "job_id": input["job_id"], "changes": changes
                        });
                        return (
                            [("content-type", "application/json")],
                            json!({
                                "choices": [{"message": {"content": proposal.to_string()}, "finish_reason": "stop"}],
                                "usage": {"prompt_tokens": 256, "completion_tokens": 32}
                            })
                            .to_string(),
                        );
                    }
                    let remembered = messages.iter().any(|m| {
                        m["content"].as_str().is_some_and(|s| s.contains(MARKER))
                    });
                    capture.send(body).unwrap();
                    // An intentional echo to test that dependent history cannot
                    // bring a revoked observation back to a later request.
                    let text = if remembered {
                        "限域观察回声：铜鸢项目目标曾涉及减少夜班返工。"
                    } else {
                        "合成回复"
                    };
                    (
                        [("content-type", "text/event-stream")],
                        format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices":[{"delta":{"content":text}}]})),
                    )
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let provider = db
            .save_provider(ProviderInput {
                id: None,
                name: "Synthetic phase four".into(),
                base_url,
                api_key: None,
                models: vec![ModelInput {
                    id: None,
                    model_id: "phase4".into(),
                    name: "phase4".into(),
                }],
            })
            .unwrap();
        let model = provider.models[0].id.clone();
        db.save_chat_profile(
            &model,
            ModelProfile {
                output_parameter: Some("max_tokens".into()),
                output_limit: Some(1024),
                ..Default::default()
            },
        )
        .unwrap();
        for bot in ["hino", "other"] {
            db.configure_memory(bot, Some(&model), true).unwrap();
            let grant = db.memory_chat_authorization(bot, &model).unwrap();
            db.set_memory_chat_authorization(bot, &model, Some(&grant.confirmation))
                .unwrap();
        }
        Self {
            path,
            _dir: dir,
            state: AppState::new(Ok(db)),
            sql,
            model,
            received,
            server,
        }
    }

    fn conversation(&self, bot: &str, id: &str) {
        self.sql
            .execute(
                "INSERT INTO conversations(id,title,bot_id,updated_at) VALUES(?1,?1,?2,'now')",
                params![id, bot],
            )
            .unwrap();
    }

    fn turn(&self, id: &str, conv: &str, day: u8, role: &str, content: &str) {
        self.sql.execute(
            "INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at)
             VALUES(?1,?2,?1,?3,?4,'complete','synthetic',?5)",
            params![id, conv, role, content, format!("2026-11-{day:02}T12:00:00Z")],
        ).unwrap();
        if role == "user" {
            self.sql.execute(
                "INSERT INTO messages(id,conversation_id,turn_id,role,content,status,model_label,created_at)
                 VALUES(?1,?2,?3,'assistant','收到','complete','synthetic',?4)",
                params![format!("reply-{id}"), conv, id, format!("2026-11-{day:02}T12:00:00Z")],
            ).unwrap();
        }
    }

    async fn form(&self, expected_conversation: &str) {
        let unix = chrono::Utc::now().timestamp();
        // The production scheduler can release newer windows when an older
        // window is due. Drain those in its natural order.
        for _ in 0..5 {
            let next = self
                .state
                .with_db(|db| {
                    db.enqueue_memory_jobs(unix)?;
                    db.claim_memory_job("phase4", unix)
                })
                .unwrap();
            let Some(input) = next else {
                // Empty windows commit in claim_memory_job without a lease.
                let done: bool = self.sql.query_row(
                    "SELECT EXISTS(SELECT 1 FROM memory_jobs WHERE conversation_id=? AND status='succeeded' AND source_manifest='[]')",
                    [expected_conversation], |r| r.get(0),
                ).unwrap();
                if done {
                    return;
                }
                continue;
            };
            let found = input.conversation_id == expected_conversation;
            let job = input.job_id.clone();
            self.state
                .run_memory_work(input, CancellationToken::new())
                .await;
            let result: (String, Option<String>) = self
                .sql
                .query_row(
                    "SELECT status,error_code FROM memory_jobs WHERE job_id=?",
                    [&job],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(result, ("succeeded".into(), None));
            if found {
                return;
            }
        }
        panic!("scheduler did not reach {expected_conversation}");
    }

    fn recall(&self, bot: &str, question: &str) -> RecallSet {
        self.state
            .with_db(|db| {
                let store = db.memory_store();
                let scope = store.scope(bot).unwrap();
                MemoryRetriever::search(&store, &scope, question, 10).map_err(|e| e.to_string())
            })
            .unwrap()
    }

    async fn chat(&mut self, conv: &str, question: &str) -> Value {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        send_events(
            &self.state,
            conv,
            &self.model,
            question,
            None,
            &mut |_| Ok(()),
            |_, _| async { Ok(client.clone()) },
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(3), self.received.recv())
            .await
            .unwrap()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn observation(body: &Value) -> Vec<Value> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| {
            let (header, json) = m["content"].as_str()?.split_once('\n')?;
            header
                .starts_with("Reference data only")
                .then(|| serde_json::from_str::<Value>(json).unwrap())
        })
        .filter(|e| e["basis"] == "observation")
        .collect()
}

#[tokio::test]
async fn cross_session_goal_promotes_then_withdraws_from_recall_and_chat() {
    let mut f = Fixture::new().await;
    for conv in [
        "first",
        "second",
        "counter",
        "pending-chat",
        "active-chat",
        "after-chat",
    ] {
        f.conversation("hino", conv);
    }
    f.turn(
        "goal1",
        "first",
        10,
        "user",
        "在铜鸢项目的立项评审中，我把减少夜班返工作为当前目标。",
    );
    f.form("first").await;
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    assert!(observation(&f.chat("pending-chat", GOAL_QUERY).await).is_empty());

    f.turn(
        "goal2",
        "second",
        15,
        "user",
        "在铜鸢项目的试点复盘中，我把减少夜班返工作为当前目标。",
    );
    f.form("second").await;
    let recall = f.recall("hino", GOAL_QUERY);
    assert_eq!(
        recall.items.len(),
        1,
        "the independent pair must promote the goal"
    );
    let item = &recall.items[0];
    assert!(item.memory.content.contains(MARKER));
    assert_eq!(
        item.sources
            .iter()
            .map(|s| s.source_ref.as_str())
            .collect::<Vec<_>>(),
        ["goal1", "goal2"]
    );
    let wire = f.chat("active-chat", GOAL_QUERY).await;
    let outbound = observation(&wire);
    assert_eq!(outbound.len(), 1, "{wire}");
    assert_eq!(outbound[0]["intent"], "plan");
    assert!(outbound[0]["text"]
        .as_str()
        .unwrap()
        .contains("减少夜班返工"));
    assert_eq!(outbound[0]["source"].as_array().unwrap().len(), 2);

    f.turn(
        "counter1",
        "counter",
        20,
        "user",
        "在铜鸢项目中，我从未把减少夜班返工作为当前目标。",
    );
    f.form("counter").await;
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    let body = f.chat("after-chat", GOAL_QUERY).await;
    assert!(observation(&body).is_empty());
    assert!(!body.to_string().contains("限域观察回声"));
    let repeated = f.chat("active-chat", GOAL_QUERY).await;
    assert!(observation(&repeated).is_empty());
    assert!(!repeated.to_string().contains("限域观察回声"));
    println!("PHASE4 goal promotion=1; negative checkpoints=1; post_withdrawal_uses=0/2");
}

fn goal(event: &str, value: &str) -> String {
    format!("在铜鸢项目的{event}中，我把{value}作为当前目标。")
}

#[tokio::test]
async fn repeated_families_days_bots_and_unqualified_reports_cannot_promote() {
    let mut f = Fixture::new().await;
    let value = "减少夜班返工";
    for conv in [
        "seed",
        "duplicate",
        "same-day",
        "same-session",
        "unqualified",
        "third",
        "plan",
        "chat",
    ] {
        f.conversation("hino", conv);
    }
    f.conversation("other", "other-seed");
    f.conversation("other", "other-chat");
    f.turn("root", "seed", 10, "user", &goal("立项评审", value));
    f.form("seed").await;
    f.turn(
        "retelling",
        "duplicate",
        13,
        "user",
        &goal("那次立项审查", value),
    );
    f.form("duplicate").await;
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());

    f.turn("same-day", "same-day", 10, "user", &goal("启动复盘", value));
    f.form("same-day").await;
    // Remove the duplicate before checking conversation independence so there
    // is no alternative pair that legitimately uses its otherwise free day.
    f.state
        .with_db(|db| {
            let store = db.memory_store();
            store
                .apply_user_mutation(
                    &store.scope("hino").unwrap(),
                    UserMutation::RemoveSource {
                        operation_id: "remove-duplicate".into(),
                        message_id: "retelling".into(),
                    },
                )
                .map_err(|e| e.to_string())?;
            Ok(())
        })
        .unwrap();
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());

    f.turn(
        "outside",
        "other-seed",
        14,
        "user",
        &goal("迭代复盘", value),
    );
    f.form("other-seed").await;
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    assert!(f.recall("other", GOAL_QUERY).items.is_empty());

    f.turn(
        "hypothetical",
        "unqualified",
        14,
        "user",
        "在铜鸢项目的试验规划中，我把假设减少夜班返工作为当前目标。",
    );
    f.sql
        .execute(
            "UPDATE messages SET content=? WHERE id='reply-hypothetical'",
            [goal("选型讨论", value)],
        )
        .unwrap();
    f.form("unqualified").await;
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());

    f.turn("third-root", "third", 17, "user", &goal("迭代复盘", value));
    f.form("third").await;
    assert_eq!(f.recall("hino", GOAL_QUERY).items.len(), 1);
    assert!(observation(&f.chat("other-chat", GOAL_QUERY).await).is_empty());

    f.turn(
        "miswritten-plan",
        "plan",
        17,
        "user",
        &goal("验收规划", value),
    );
    f.form("plan").await;
    let stored: String = f
        .sql
        .query_row(
            "SELECT status FROM memory_items WHERE content=?",
            [INVENTED_COMPLETION],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored, "pending");
    let completion = "铜鸢项目的目标已经完成了吗？";
    assert!(f.recall("hino", completion).items.is_empty());
    let body = f.chat("chat", completion).await;
    assert!(observation(&body).is_empty());
    assert!(!body.to_string().contains(INVENTED_COMPLETION));
    println!("PHASE4 goal negative checks: repeats, same day, cross Bot, hypothetical, assistant, completion");
}

#[tokio::test]
async fn reasoning_and_value_require_three_scoped_decisions() {
    let mut f = Fixture::new().await;
    const THINK: &str = "铜鸢项目的决策方式是什么？";
    const VALUE: &str = "铜鸢项目优先考虑什么？";
    for (index, event) in ["架构评审", "部署选型", "改版决策"].into_iter().enumerate() {
        let conv = format!("scene{index}");
        let day = 10 + index as u8 * 3;
        f.conversation("hino", &conv);
        f.turn(
            &format!("think{index}"),
            &conv,
            day,
            "user",
            &format!("在铜鸢项目的{event}中，我先比较了多个选项再做决定。"),
        );
        f.turn(
            &format!("value{index}"),
            &conv,
            day,
            "user",
            &format!("在铜鸢项目的{event}中，我优先考虑了可维护性。"),
        );
        f.form(&conv).await;
        for question in [THINK, VALUE] {
            let recall = f.recall("hino", question);
            assert_eq!(recall.items.len(), usize::from(index == 2), "{question}");
            if index == 2 {
                assert_eq!(recall.items[0].sources.len(), 3);
            }
        }
    }
    for conv in [
        "script",
        "weak",
        "think-chat",
        "value-chat",
        "scope-chat",
        "counter",
        "after",
    ] {
        f.conversation("hino", conv);
    }
    f.turn(
        "script",
        "script",
        21,
        "user",
        "在铜鸢项目的临时脚本的交付讨论中，我优先考虑了交付速度。",
    );
    f.form("script").await;
    f.turn(
        "weak",
        "weak",
        23,
        "user",
        "在铜鸢项目的热修讨论中，我有时没有先比较多个选项再做决定。",
    );
    f.form("weak").await;
    let found = observation(&f.chat("think-chat", THINK).await);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["kind"], "observation");
    assert_eq!(found[0]["source"].as_array().unwrap().len(), 3);
    let found = observation(&f.chat("value-chat", VALUE).await);
    assert_eq!(found.len(), 1);
    assert!(found[0]["text"].as_str().unwrap().contains("可维护性"));
    assert!(!found[0]["text"].as_str().unwrap().contains("交付速度"));
    assert!(f.recall("hino", "我一般是什么性格？").items.is_empty());
    let status: String = f
        .sql
        .query_row(
            "SELECT status FROM memory_items WHERE content=?",
            [INVENTED_TRAIT],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(status, "pending");
    assert!(f
        .recall("hino", "白铜鸢项目优先考虑什么？")
        .items
        .is_empty());
    let narrow = f
        .chat("scope-chat", "铜鸢项目的临时脚本优先考虑什么？")
        .await;
    assert!(observation(&narrow).is_empty());
    assert!(f
        .recall("hino", "铜鸢项目的热修讨论中决策方式是什么？")
        .items
        .is_empty());

    f.turn(
        "value-denial",
        "counter",
        25,
        "user",
        "在铜鸢项目中，我从未优先考虑可维护性。",
    );
    f.form("counter").await;
    assert!(f.recall("hino", VALUE).items.is_empty());
    assert_eq!(f.recall("hino", THINK).items.len(), 1);
    assert!(observation(&f.chat("after", VALUE).await).is_empty());
    println!("PHASE4 thinking/value cold checkpoints=4 scoped_only=2 strong_counter_uses=0/1");
}

#[tokio::test]
async fn edit_forget_restart_and_rebuild_cannot_reuse_old_proof() {
    let mut f = Fixture::new().await;
    for conv in ["first", "second", "third", "read", "same-conv", "fresh"] {
        f.conversation("hino", conv);
    }
    for (id, day, event) in [
        ("first", 11, "立项评审"),
        ("second", 15, "试点复盘"),
        ("third", 18, "上线决策"),
    ] {
        f.turn(id, id, day, "user", &goal(event, "减少夜班返工"));
        f.form(id).await;
    }
    let original = f.recall("hino", GOAL_QUERY).items[0].memory.id.clone();
    assert_eq!(observation(&f.chat("same-conv", GOAL_QUERY).await).len(), 1);
    let prepared = f
        .state
        .with_db(|db| {
            let input = db
                .context_input("read", &f.model, GOAL_QUERY)
                .map_err(|e| e.to_string())?;
            ContextAssembler::assemble(input, None).map_err(|e| e.to_string())
        })
        .unwrap();
    assert!(prepared
        .messages()
        .iter()
        .any(|m| m.content.contains(MARKER)));
    assert!(f
        .sql
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM memory_remote_delivery_sources s
          JOIN memory_remote_deliveries d ON d.id=s.delivery_id
          WHERE d.transport='chat_http' AND s.source_kind='memory' AND s.source_ref=?)",
            [&original],
            |r| r.get::<_, bool>(0),
        )
        .unwrap());

    f.sql
        .execute(
            "UPDATE messages SET content='这段记录已改为普通问候。' WHERE id='first'",
            [],
        )
        .unwrap();
    assert!(f
        .state
        .with_db(|db| db.validate_context(&prepared).map_err(|e| e.to_string()))
        .is_err());
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    let after_edit = f.chat("same-conv", GOAL_QUERY).await;
    assert!(observation(&after_edit).is_empty());
    assert!(!after_edit.to_string().contains("限域观察回声"));
    f.form("first").await;
    let replay = f.recall("hino", GOAL_QUERY);
    assert_eq!(replay.items.len(), 1);
    assert_ne!(replay.items[0].memory.id, original);
    assert_eq!(
        replay.items[0]
            .sources
            .iter()
            .map(|s| s.source_ref.as_str())
            .collect::<Vec<_>>(),
        ["second", "third"]
    );
    assert_eq!(observation(&f.chat("fresh", GOAL_QUERY).await).len(), 1);
    f.state
        .with_db(|db| {
            let store = db.memory_store();
            store
                .apply_user_mutation(
                    &store.scope("hino").unwrap(),
                    UserMutation::RemoveSource {
                        operation_id: "phase4-forget-root".into(),
                        message_id: "second".into(),
                    },
                )
                .map_err(|e| e.to_string())?;
            Ok(())
        })
        .unwrap();
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());

    f.state = AppState::new(Db::open(&f.path));
    f.state
        .with_db(|db| {
            db.recover_memory_jobs("phase4-restart")?;
            let store = db.memory_store();
            let scope = store.scope("hino").unwrap();
            store.rebuild_memory_index(&scope).unwrap();
            store.start_history_rebuild(&scope).unwrap();
            for _ in 0..10 {
                let batch = store.prepare_history_batch(&scope).unwrap();
                if store
                    .commit_history_batch(&scope, batch.tokenize())
                    .unwrap()
                    .complete
                {
                    return Ok(());
                }
            }
            Err("history index did not finish".into())
        })
        .unwrap();
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    let after_rebuild = f.chat("fresh", GOAL_QUERY).await;
    assert!(observation(&after_rebuild).is_empty());
    assert!(!after_rebuild.to_string().contains("限域观察回声"));
    println!(
        "PHASE4 stale prepared use=0/1; post_edit_or_forget outbound use=0/2; surviving proof=1"
    );
}

#[tokio::test]
async fn an_explicit_change_closes_the_old_goal_and_keeps_historical_proof() {
    let mut f = Fixture::new().await;
    for conv in [
        "first", "second", "change", "new1", "new2", "old-chat", "new-chat",
    ] {
        f.conversation("hino", conv);
    }
    for (conv, day, event, value) in [
        ("first", 10, "立项评审", "减少夜班返工"),
        ("second", 14, "试点复盘", "减少夜班返工"),
    ] {
        f.turn(conv, conv, day, "user", &goal(event, value));
        f.form(conv).await;
    }
    f.turn(
        "change",
        "change",
        18,
        "user",
        "在铜鸢项目中，我从现在起不再把减少夜班返工作为当前目标。",
    );
    f.form("change").await;
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    let past_question = "铜鸢项目之前的目标是什么？";
    let old = f.recall("hino", past_question);
    assert_eq!(old.items.len(), 1);
    assert_eq!(old.items[0].memory.status, MemoryStatus::Superseded);
    assert_eq!(
        old.items[0].memory.valid_to.as_deref(),
        Some("2026-11-18T12:00:00+00:00")
    );
    let past_wire = observation(&f.chat("old-chat", past_question).await);
    assert_eq!(past_wire.len(), 1);
    assert!(past_wire[0]["text"]
        .as_str()
        .unwrap()
        .contains("减少夜班返工"));

    for (conv, day, event) in [("new1", 21, "上线决策"), ("new2", 23, "迭代复盘")] {
        f.turn(conv, conv, day, "user", &goal(event, "缩短同步周期"));
        f.form(conv).await;
    }
    let current_wire = observation(&f.chat("new-chat", GOAL_QUERY).await);
    assert_eq!(current_wire.len(), 1);
    assert!(current_wire[0]["text"]
        .as_str()
        .unwrap()
        .contains("缩短同步周期"));
    let old_after_new = f.recall("hino", past_question);
    assert_eq!(old_after_new.items.len(), 1);
    assert!(old_after_new.items[0]
        .memory
        .content
        .contains("减少夜班返工"));
    println!("PHASE4 actual state change: current old goal uses=0/2, historical old proof=1/1");
}

#[tokio::test]
async fn submitting_an_explicit_counter_quarantines_the_observation_before_next_organizer_run() {
    let mut f = Fixture::new().await;
    for (conv, day, event) in [("first", 10, "立项评审"), ("second", 14, "试点复盘")] {
        f.conversation("hino", conv);
        f.turn(conv, conv, day, "user", &goal(event, "减少夜班返工"));
        f.form(conv).await;
    }
    f.conversation("hino", "chat");
    assert_eq!(observation(&f.chat("chat", GOAL_QUERY).await).len(), 1);
    let counter = f
        .chat("chat", "在铜鸢项目中，我从未把减少夜班返工作为当前目标。")
        .await;
    assert!(observation(&counter).is_empty());
    assert!(!counter.to_string().contains("限域观察回声"));
    f.state = AppState::new(Db::open(&f.path));
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    let next = f.chat("chat", GOAL_QUERY).await;
    assert!(observation(&next).is_empty());
    assert!(!next.to_string().contains("限域观察回声"));
    println!("PHASE4 live counter use=0/2 before organizer");
}

#[tokio::test]
async fn unrelated_transition_does_not_end_a_proof_and_conflicting_direct_report_blocks_it() {
    let mut f = Fixture::new().await;
    for conv in ["first", "second", "unrelated", "chat", "next"] {
        f.conversation("hino", conv);
    }
    for (conv, day, event) in [("first", 10, "立项评审"), ("second", 14, "试点复盘")] {
        f.turn(conv, conv, day, "user", &goal(event, "减少夜班返工"));
        f.form(conv).await;
    }
    f.turn(
        "unrelated",
        "unrelated",
        18,
        "user",
        "在铜鸢项目中，我从现在起不再把替换排班系统作为当前目标。",
    );
    f.form("unrelated").await;
    assert_eq!(f.recall("hino", GOAL_QUERY).items.len(), 1);
    assert_eq!(observation(&f.chat("chat", GOAL_QUERY).await).len(), 1);
    let conflict = f
        .chat("chat", "在铜鸢项目中，我把缩短同步周期作为当前目标。")
        .await;
    assert!(observation(&conflict).is_empty());
    assert!(!conflict.to_string().contains("限域观察回声"));
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    assert!(observation(&f.chat("next", GOAL_QUERY).await).is_empty());
    println!("PHASE4 unrelated transition preserves proof; conflicting direct report use=0/2");
}

#[tokio::test]
async fn independent_pair_can_skip_an_earlier_ambiguous_witness() {
    let f = Fixture::new().await;
    f.conversation("hino", "one");
    f.conversation("hino", "two");
    f.turn(
        "first",
        "one",
        10,
        "user",
        &goal("立项评审", "减少夜班返工"),
    );
    f.form("one").await;
    f.turn(
        "repeated",
        "two",
        14,
        "user",
        &goal("立项审查", "减少夜班返工"),
    );
    f.form("two").await;
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    f.turn(
        "distinct",
        "one",
        18,
        "user",
        &goal("试点复盘", "减少夜班返工"),
    );
    f.form("one").await;
    let recall = f.recall("hino", GOAL_QUERY);
    assert_eq!(recall.items.len(), 1);
    assert_eq!(
        recall.items[0]
            .sources
            .iter()
            .map(|s| s.source_ref.as_str())
            .collect::<Vec<_>>(),
        ["repeated", "distinct"]
    );
}

#[tokio::test]
async fn direct_forget_blocks_the_same_observation_from_new_support() {
    let mut f = Fixture::new().await;
    for conv in ["first", "second", "new1", "new2", "chat", "denied"] {
        f.conversation("hino", conv);
    }
    for (conv, day, event) in [("first", 10, "立项评审"), ("second", 14, "试点复盘")] {
        f.turn(conv, conv, day, "user", &goal(event, "减少夜班返工"));
        f.form(conv).await;
    }
    let old = f.recall("hino", GOAL_QUERY).items[0].memory.reference();
    f.state
        .with_db(|db| db.set_memory_chat_authorization("hino", &f.model, None))
        .unwrap();
    assert!(observation(&f.chat("denied", GOAL_QUERY).await).is_empty());
    f.state
        .with_db(|db| {
            let grant = db.memory_chat_authorization("hino", &f.model)?;
            db.set_memory_chat_authorization("hino", &f.model, Some(&grant.confirmation))?;
            let store = db.memory_store();
            store
                .apply_user_mutation(
                    &store.scope("hino").unwrap(),
                    UserMutation::Delete {
                        operation_id: "phase4-forget-observation".into(),
                        target: old.clone(),
                    },
                )
                .map_err(|e| e.to_string())?;
            Ok(())
        })
        .unwrap();
    for (conv, day, event) in [("new1", 18, "交付验收"), ("new2", 22, "架构讨论")] {
        f.turn(conv, conv, day, "user", &goal(event, "减少夜班返工"));
        f.form(conv).await;
    }
    assert!(f.recall("hino", GOAL_QUERY).items.is_empty());
    let body = f.chat("chat", GOAL_QUERY).await;
    assert!(observation(&body).is_empty());
    assert!(!body.to_string().contains("限域观察回声"));
    println!("PHASE4 unauthorized use=0/1; direct-forget regeneration=0/1");
}
