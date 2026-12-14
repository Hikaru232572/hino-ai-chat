//! All application requests carrying chat material enter through this dispatcher.
use crate::{
    api,
    chat::{Active, AppState},
    context::PreparedContext,
    models::Endpoint,
};
use std::{
    future::{poll_fn, Future},
    sync::atomic::Ordering,
    task::Poll,
};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt},
    sync::oneshot,
};
use tokio_util::sync::CancellationToken;

pub struct RequestDispatcher;
pub enum DispatchEvent<'a> {
    Ready,
    ContextReset,
    Text(&'a str),
    Activity(&'a str),
    AgentConclusion(&'a str),
    Permission(&'a crate::tool_permission::Permission),
    BlockUpsert(&'a crate::models::MessageBlock),
    ArtifactCreated(&'a crate::models::Artifact),
    Usage(&'a crate::models::ConversationUsage),
}
impl RequestDispatcher {
    pub(crate) fn with_chat_handoff<T>(
        state: &AppState,
        prepared: &PreparedContext,
        cancel: &CancellationToken,
        handoff: impl FnOnce(&Active) -> Result<T, String>,
    ) -> Result<T, String> {
        Self::with_chat_handoff_db(state, prepared, cancel, |active, _| handoff(active))
    }

    pub(crate) fn with_chat_handoff_db<T>(
        state: &AppState,
        prepared: &PreparedContext,
        cancel: &CancellationToken,
        handoff: impl FnOnce(&Active, &crate::db::Db) -> Result<T, String>,
    ) -> Result<T, String> {
        // Called by the foreground coordinator before it enters final
        // persistence. Match the scheduler's active -> DB order, and never
        // retain a permit across a Pending poll.
        let runs = state.runs.lock().map_err(|_| "请求状态不可用。")?;
        let active = runs
            .get(&prepared.conversation)
            .filter(|turn| {
                turn.prepared
                    .as_deref()
                    .is_some_and(|p| std::ptr::eq(p, prepared))
            })
            .ok_or("请求已结束或上下文已变化。")?;
        let db = state.db.lock().map_err(|_| "本地数据库状态不可用。")?;
        let db = db.as_ref().map_err(Clone::clone)?;
        db.validate_context(prepared).map_err(|e| e.to_string())?;
        if cancel.is_cancelled() || active.cancel.is_cancelled() {
            return Err("请求已取消。".into());
        }
        handoff(active, db)
    }

    #[cfg(test)]
    fn start_chat_handoff<T>(
        state: &AppState,
        prepared: &PreparedContext,
        cancel: &CancellationToken,
        handoff: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        Self::with_chat_handoff(state, prepared, cancel, |active| {
            let result = handoff()?;
            // A transport poll can hand off the current input before it
            // reports Ready. This flag controls draft restoration.
            active.network_started.store(true, Ordering::SeqCst);
            Ok(result)
        })
    }

    #[cfg(test)]
    pub(crate) fn send_tool_reply(
        state: &AppState,
        prepared: &PreparedContext,
        cancel: &CancellationToken,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
        result: Result<serde_json::Value, String>,
    ) -> Result<(), String> {
        Self::send_agent_tool_reply(state, prepared, cancel, reply, result)
    }

    pub(crate) fn send_agent_tool_reply(
        state: &AppState,
        prepared: &PreparedContext,
        cancel: &CancellationToken,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
        result: Result<serde_json::Value, String>,
    ) -> Result<(), String> {
        Self::with_chat_handoff_db(state, prepared, cancel, |_, _| {
            reply.send(result).map_err(|_| "本轮工具连接已取消。".into())
        })
    }

    pub(crate) async fn write_agent_input(
        state: &AppState,
        prepared: &PreparedContext,
        cancel: &CancellationToken,
        writer: &mut (impl AsyncWrite + Unpin),
        bytes: &[u8],
    ) -> Result<(), String> {
        let writing = writer.write_all(bytes);
        tokio::pin!(writing);
        let checked = poll_fn(|cx| {
            match Self::with_chat_handoff(state, prepared, cancel, |active| {
                let result = writing.as_mut().poll(cx);
                if prepared.remote.is_none() {
                    active.network_started.store(true, Ordering::SeqCst);
                }
                Ok(result)
            }) {
                Ok(Poll::Ready(result)) => {
                    Poll::Ready(result.map_err(|e| format!("无法提交 Agent 输入：{e}")))
                }
                Ok(Poll::Pending) => Poll::Pending,
                Err(error) => Poll::Ready(Err(error)),
            }
        });
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err("请求已取消。".into()),
            result = checked => result,
        }
    }

    pub async fn dispatch<F, Fut>(
        state: &AppState,
        prepared: &PreparedContext,
        endpoint: &Endpoint,
        agent_model: Option<&crate::agent_models::RuntimeModel>,
        cancel: &CancellationToken,
        reference: Option<&crate::models::WireMessage>,
        resolve: F,
        on_event: &mut (dyn FnMut(DispatchEvent<'_>) -> Result<(), String> + Send),
    ) -> Result<String, String>
    where
        F: FnOnce(String, CancellationToken) -> Fut,
        Fut: Future<Output = Result<reqwest::Client, String>>,
    {
        state.with_db(|db| {
            db.validate_context(prepared).map_err(|e| e.to_string())?;
            if prepared.remote.is_none() {
                return Err("缺少本轮出站用途确认。".into());
            }
            if prepared.model == crate::claude::MODEL {
                let active = if prepared.remote.as_ref().is_some_and(|policy| policy.hino_core) {
                    db.resolve_hino_core_model(&prepared.conversation)?
                } else {
                    db.conversation_agent_model(&prepared.conversation)?
                };
                if !agent_model.is_some_and(|selected| selected.matches(&active)) {
                    return Err("本轮 Agent 接收方已变化。".into());
                }
            } else {
                let current = db.chat_endpoint(&prepared.model)?;
                if current.url != endpoint.url || current.model != endpoint.model || current.key != endpoint.key {
                    return Err("本轮回答接收方已变化。".into());
                }
            }
            Ok(())
        })?;
        if prepared.model == crate::claude::MODEL {
            let model = agent_model.ok_or("缺少本轮 Agent 模型配置。")?;
            if prepared.remote.as_ref().is_some_and(|policy| policy.hino_core) {
                return crate::hino_core::dispatch(state, prepared, model, cancel, reference, resolve, on_event).await;
            }
            let mut egress = crate::agent_egress::AgentEgress::listen().await?;
            let local_url = egress.url.clone();
            let local_token = egress.token.clone();
            let transport_cancel = cancel.child_token();
            let submitted_prompt = reference.map(|_| std::sync::OnceLock::new());
            let agent = crate::claude_sdk::dispatch(
                state, prepared, model, (&local_url, &local_token), &transport_cancel,
                submitted_prompt.as_ref(), on_event,
            );
            tokio::pin!(agent);
            return tokio::select! {
                biased;
                result = &mut agent => result,
                result = egress.run(state, prepared, model, &transport_cancel, reference.zip(submitted_prompt.as_ref()), resolve) => {
                    transport_cancel.cancel();
                    match (result, agent.await) {
                        (result, Ok(_)) => result,
                        (Ok(_), Err(agent)) => Err(agent),
                        (Err(egress), Err(agent)) => Err(format!("{egress}；{agent}")),
                    }
                }
            };
        }
        let client = tokio::select! {biased;_=cancel.cancelled()=>return Ok("stopped".into()),r=resolve(endpoint.url.clone(),cancel.clone())=>r?};
        state.with_db(|db| db.validate_context(prepared).map_err(|e| e.to_string()))?;
        let output = prepared
            .profile
            .output_parameter
            .as_deref()
            .map(|p| (p, prepared.profile.output_limit.unwrap_or(2048)));
        on_event(DispatchEvent::Ready)?;
        let messages = prepared.messages();
        let mut with_reference;
        let messages = if let Some((reference, index)) = reference.and_then(|reference| {
            messages.iter().rposition(|message| message.role == "user").map(|index| (reference, index))
        }) {
            with_reference = messages.to_vec();
            with_reference.insert(index, reference.clone());
            &with_reference
        } else {
            messages
        };
        let payload = api::chat_payload(endpoint, messages, output)?;
        let mut audit = None;
        let result = api::stream_checked_completion(
            endpoint,
            payload.clone(),
            cancel,
            client,
            &mut |text| {
                state.with_db(|db| db.validate_context(prepared).map_err(|e| e.to_string()))?;
                if cancel.is_cancelled() {
                    return Err("请求已取消。".into());
                }
                on_event(DispatchEvent::Text(text))
            },
            &mut |poll| Self::with_chat_handoff_db(state, prepared, cancel, |active, db| {
                if audit.is_none() {
                    audit = db.record_chat_delivery(prepared, &active.request_id, "chat_http", &payload)?;
                }
                let result = poll();
                active.network_started.store(true, Ordering::SeqCst);
                Ok(result)
            }),
        )
        .await;
        if let Some(id) = audit {
            let outcome = result.as_ref().map(|value| value.status.as_str()).unwrap_or("interrupted");
            let provider_ack = result.as_ref().ok().and_then(|value| value.provider_ack.as_deref());
            state.with_db(|db| db.mark_memory_delivery(&id, outcome, provider_ack))?;
        }
        let outcome = result?;
        if let Some((prompt, _)) = outcome.usage {
            state.with_db(|db| {
                db.record_usage_calibration(
                    &prepared.model,
                    prepared.notice.estimated_input,
                    prompt,
                )
            })?;
        }
        Ok(outcome.status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{context::ContextAssembler, db::Db};
    use std::{sync::Arc, task::Poll};
    use tokio::{
        io::AsyncReadExt,
        net::TcpListener,
        sync::oneshot,
        time::{timeout, Duration},
    };

    fn turn() -> (AppState, Arc<PreparedContext>, CancellationToken) {
        let db = Db::memory().unwrap();
        let conversation = db.new_conversation(None).unwrap();
        let prepared = Arc::new(
            ContextAssembler::assemble(
                db.context_input(&conversation.id, crate::claude::MODEL, "合成测试")
                    .unwrap(),
                None,
            )
            .unwrap(),
        );
        let state = AppState::new(Ok(db));
        let cancel = CancellationToken::new();
        state
            .begin_submission("synthetic", &conversation.id, cancel.clone())
            .unwrap();
        state
            .register_context("synthetic", Arc::clone(&prepared))
            .unwrap();
        (state, prepared, cancel)
    }

    fn revoke_before_cancellation_notification(state: &AppState, prepared: &PreparedContext) {
        let guard = state.db.lock().unwrap();
        let store = guard.as_ref().unwrap().memory_store();
        store
            .begin_privacy(&prepared.scope, "hold", vec![], true)
            .unwrap();
    }

    #[test]
    fn stale_or_cancelled_tool_result_never_enters_reply_channel() {
        for revoke in [false, true] {
            let (state, prepared, cancel) = turn();
            let (reply, mut received) = oneshot::channel();
            let result = Ok(serde_json::json!({"content": "synthetic evidence"}));
            if revoke {
                revoke_before_cancellation_notification(&state, &prepared);
                assert!(!cancel.is_cancelled());
            } else {
                cancel.cancel();
            }
            assert!(RequestDispatcher::send_tool_reply(&state, &prepared, &cancel, reply, result)
                .is_err());
            assert_eq!(
                received.try_recv(),
                Err(oneshot::error::TryRecvError::Closed)
            );
        }
    }

    #[test]
    fn tool_handoff_before_revocation_survives_but_no_new_handoff_is_allowed() {
        let (state, prepared, cancel) = turn();
        let (reply, mut received) = oneshot::channel();
        let result = Ok(serde_json::json!({"content": "synthetic evidence"}));
        RequestDispatcher::send_tool_reply(&state, &prepared, &cancel, reply, result.clone())
            .unwrap();
        revoke_before_cancellation_notification(&state, &prepared);
        assert_eq!(received.try_recv(), Ok(result.clone()));
        let (late, mut not_received) = oneshot::channel();
        assert!(RequestDispatcher::send_tool_reply(&state, &prepared, &cancel, late, result)
            .is_err());
        assert_eq!(
            not_received.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        );
    }

    #[test]
    fn another_turn_cannot_authorize_the_handoff() {
        let (state, prepared, _cancel) = turn();
        let other = state
            .with_db(|db| {
                let conversation = db.new_conversation(None)?;
                ContextAssembler::assemble(
                    db.context_input(&conversation.id, crate::claude::MODEL, "另一个合成对话")
                        .map_err(|e| e.to_string())?,
                    None,
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();
        let cancel = CancellationToken::new();
        let handed_off: Result<(), String> =
            RequestDispatcher::with_chat_handoff(&state, &other, &cancel, |_| {
                panic!("another conversation must not cross this turn's handoff")
            });
        assert!(handed_off.is_err());
        assert_eq!(prepared.scope.id(), other.scope.id());
    }

    #[tokio::test]
    async fn agent_pipe_rechecks_after_partial_write_before_finishing() {
        let (state, prepared, cancel) = turn();
        let (mut pipe, mut child) = tokio::io::duplex(1);
        {
            let writing = RequestDispatcher::write_agent_input(
                &state,
                &prepared,
                &cancel,
                &mut pipe,
                b"synthetic\n",
            );
            tokio::pin!(writing);
            assert!(matches!(futures_util::poll!(writing.as_mut()), Poll::Pending));
            revoke_before_cancellation_notification(&state, &prepared);
            assert!(!cancel.is_cancelled());
            let mut prefix = [0; 1];
            child.read_exact(&mut prefix).await.unwrap();
            assert_eq!(&prefix, b"s");
            assert!(writing.await.is_err());
        }
        drop(pipe);
        let mut rest = Vec::new();
        child.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty());
    }

    #[test]
    fn agent_launch_and_concurrent_revocation_share_the_handoff_order() {
        use std::{
            sync::{mpsc, TryLockError},
            thread,
            time::Duration,
        };

        let (state, prepared, cancel) = turn();
        let (entered, entering) = mpsc::channel();
        let (release, releasing) = mpsc::channel();
        let (revoking, waiting) = mpsc::channel();
        thread::scope(|scope| {
            let launch = scope.spawn(|| {
                RequestDispatcher::with_chat_handoff(&state, &prepared, &cancel, move |_| {
                    entered.send(()).unwrap();
                    releasing.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok(())
                })
            });
            entering.recv_timeout(Duration::from_secs(5)).unwrap();
            let holds_db = matches!(state.db.try_lock(), Err(TryLockError::WouldBlock));
            let revoke = scope.spawn(|| {
                revoking.send(()).unwrap();
                revoke_before_cancellation_notification(&state, &prepared);
            });
            waiting.recv_timeout(Duration::from_secs(5)).unwrap();
            release.send(()).unwrap();
            launch.join().unwrap().unwrap();
            revoke.join().unwrap();
            assert!(holds_db);
        });
        assert!(!state
            .active_run(&prepared.conversation)
            .unwrap()
            .network_started
            .load(Ordering::SeqCst));
        let late: Result<(), String> = RequestDispatcher::with_chat_handoff(
            &state,
            &prepared,
            &cancel,
            |_| panic!("a late CLI launch must never receive a stale system prompt"),
        );
        assert!(late.is_err());
    }

    #[tokio::test]
    async fn agent_permission_input_preserves_the_answer_and_suppresses_a_cancelled_reply() {
        let decision = "{\"type\":\"decision\",\"allow\":true,\"answers\":{\"question\":\"合成答复\"}}\n";
        for cancelled in [false, true] {
            let (state, prepared, cancel) = turn();
            let (mut pipe, mut child) = tokio::io::duplex(256);
            if cancelled {
                cancel.cancel();
            }
            let write = RequestDispatcher::write_agent_input(
                &state, &prepared, &cancel, &mut pipe, decision.as_bytes(),
            )
            .await;
            drop(pipe);
            let mut received = String::new();
            child.read_to_string(&mut received).await.unwrap();
            if cancelled {
                assert!(write.is_err());
                assert!(received.is_empty());
            } else {
                write.unwrap();
                assert_eq!(received, decision);
            }
        }
    }

    #[tokio::test]
    async fn http_transport_never_opens_when_the_first_gate_is_revoked() {
        let (state, prepared, cancel) = turn();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        revoke_before_cancellation_notification(&state, &prepared);
        let result = api::checked_send(
            client.post(url).body("synthetic"),
            &cancel,
            &mut |poll| RequestDispatcher::start_chat_handoff(&state, &prepared, &cancel, || Ok(poll())),
        )
        .await;
        assert!(result.is_err());
        assert!(!cancel.is_cancelled());
        assert!(timeout(Duration::from_millis(100), listener.accept()).await.is_err());
    }

    #[tokio::test]
    async fn pending_http_transport_rechecks_even_if_cancellation_notification_is_late() {
        let (state, prepared, cancel) = turn();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mut gate = |poll: &mut dyn FnMut() -> api::SendPoll| {
            RequestDispatcher::start_chat_handoff(&state, &prepared, &cancel, || Ok(poll()))
        };
        let sending = api::checked_send(client.post(url).body("synthetic"), &cancel, &mut gate);
        let provider = async {
            let (mut peer, _) = listener.accept().await.unwrap();
            let mut data = [0; 4096];
            assert!(peer.read(&mut data).await.unwrap() > 0);
            revoke_before_cancellation_notification(&state, &prepared);
            peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await.unwrap();
        };
        let (result, ()) = timeout(Duration::from_secs(5), async { tokio::join!(sending, provider) })
            .await.unwrap();
        assert!(result.is_err());
        assert!(!cancel.is_cancelled());
    }
}
