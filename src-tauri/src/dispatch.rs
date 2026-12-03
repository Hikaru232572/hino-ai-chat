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
    Permission(&'a crate::tool_permission::Permission),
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
        let active = state.active.lock().map_err(|_| "请求状态不可用。")?;
        let active = active
            .as_ref()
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
        Self::send_agent_tool_reply(state, prepared, cancel, "", reply, result)
    }

    pub(crate) fn send_agent_tool_reply(
        state: &AppState,
        prepared: &PreparedContext,
        cancel: &CancellationToken,
        tool: &str,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
        result: Result<serde_json::Value, String>,
    ) -> Result<(), String> {
        Self::with_chat_handoff_db(state, prepared, cancel, |active, db| {
            let audit = match (tool, &result) {
                ("search_hino_memory", Ok(value)) => db.record_memory_tool_delivery(prepared, &active.request_id, value)?,
                _ => None,
            };
            let output = reply.send(result);
            if let Some(id) = audit {
                let outcome = if output.is_ok() { "handed_to_runtime" } else { "interrupted" };
                db.mark_memory_delivery(&id, outcome, None)?;
            }
            output.map_err(|_| "本轮记忆检索连接已取消。".into())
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

    pub async fn dispatch_memory<F, Fut>(
        state: &AppState,
        input: &crate::memory::ExecutionInput,
        endpoint: &Endpoint,
        cancel: &CancellationToken,
        resolve: F,
    ) -> Result<crate::memory::MemoryProposal, crate::memory::ExecutionError>
    where
        F: FnOnce(String, CancellationToken) -> Fut,
        Fut: Future<Output = Result<reqwest::Client, String>>,
    {
        use crate::memory::{
            memory_budget_day, next_memory_budget_day,
            remote::{CONSENT_REQUIRED, PROTECTED_PAYLOAD}, ExecutionError as E,
        };
        let admission_error = |reason: &str| match reason {
            CONSENT_REQUIRED => E::ConsentRequired,
            PROTECTED_PAYLOAD => E::ProtectedPayload,
            "daily_budget" => E::DailyBudget,
            "backfill_reserve" => E::BackfillReserve,
            "route_backoff" => E::RouteBackoff,
            _ => E::Stale,
        };
        let (permit, disclosed) = state.with_db(|db| {
            db.validate_memory_job(input)?;
            let permit = db.organizer_permit(input, endpoint)?;
            let disclosed = db.organizer_disclosure(input, &permit)?;
            if let Some((reason, _)) = db.memory_attempt_wait(&permit, &disclosed, chrono::Utc::now().timestamp())? {
                return Err(reason.code().into());
            }
            Ok((permit, disclosed))
        }).map_err(|e| admission_error(&e))?;
        let verify = |db: &crate::db::Db| {
            db.validate_memory_job(input)?;
            if db.organizer_permit(input, endpoint)?.grant != permit.grant {
                return Err(CONSENT_REQUIRED.into());
            }
            let current = db.organizer_disclosure(input, &permit)?;
            if current.messages.iter().map(|m| &m.source.id).ne(disclosed.messages.iter().map(|m| &m.source.id))
                || current.candidates.iter().map(|m| &m.id).ne(disclosed.candidates.iter().map(|m| &m.id))
            {
                return Err(CONSENT_REQUIRED.into());
            }
            Ok(())
        };
        let expiry = tokio::time::sleep(std::time::Duration::from_millis(
            (permit.grant.expires_at.saturating_mul(1000) - chrono::Utc::now().timestamp_millis()).max(0) as u64,
        ));
        tokio::pin!(expiry);
        let client = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(E::Cancelled),
            _ = &mut expiry => return Err(E::ConsentRequired),
            r = resolve(endpoint.url.clone(),cancel.clone()) => r.map_err(|_|E::Network)?,
        };
        state.with_db(verify).map_err(|e| if e == CONSENT_REQUIRED { E::ConsentRequired } else { E::Stale })?;
        let profile = state
            .with_db(|db| {
                db.chat_profile(&input.model_entry_id)
                    .map_err(|e| e.to_string())
            })
            .map_err(|_| E::Capability)?;
        let parameter = profile.output_parameter.ok_or(E::Capability)?;
        let mut payload = serde_json::json!({"model":endpoint.model,"messages":disclosed.wire_messages()?,"stream":false});
        payload[&parameter] = serde_json::json!(input.output_budget);
        let wire = serde_json::to_vec(&payload).map_err(|_| E::InvalidProposal)?;
        let mut request = client.post(&endpoint.url)
            .header(reqwest::header::CONTENT_TYPE, "application/json").body(wire.clone());
        if !endpoint.key.is_empty() {
            request = request.bearer_auth(&endpoint.key);
        }
        let mut attempt: Option<String> = None;
        let response = {
            let mut gate = |poll: &mut dyn FnMut() -> api::SendPoll| {
                state.with_db(|db| {
                    verify(db)?;
                    if cancel.is_cancelled() {
                        return Err("cancelled".into());
                    }
                    if attempt.is_none() {
                        attempt = Some(db.reserve_memory_attempt_with_audit(
                            input, &memory_budget_day(), Some((&permit, &wire, &disclosed)),
                        )?);
                    }
                    Ok(poll())
                })
            };
            tokio::select! {
                biased;
                _ = &mut expiry => Ok(Err(CONSENT_REQUIRED.into())),
                result = tokio::time::timeout(
                    std::time::Duration::from_secs(180),
                    api::checked_send(request, cancel, &mut gate)
                ) => result,
            }
        };
        let result=async {
            let mut response=match response {
                Ok(Ok(r))=>r,
                _ if cancel.is_cancelled()=>return Err(E::Cancelled),
                Ok(Err(ref s)) if matches!(s.as_str(), CONSENT_REQUIRED | PROTECTED_PAYLOAD
                    | "daily_budget" | "backfill_reserve" | "route_backoff") => return Err(admission_error(s)),
                _=>return Err(E::Network),
            };
            let status=response.status().as_u16();
            let mut rate_limit = E::RateLimitUnknown;
            if status == 429 {
                let unix = chrono::Utc::now().timestamp();
                let until = response.headers().get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| {
                        v.parse::<u32>().ok().map(|delay| unix.saturating_add(i64::from(delay)))
                            .or_else(|| chrono::DateTime::parse_from_rfc2822(v).ok().map(|t| t.timestamp()))
                    }).map(|until| until.max(unix.saturating_add(60)));
                let resume = until.unwrap_or_else(|| next_memory_budget_day(unix));
                state.with_db(|db| db.record_memory_rate_limit(&permit.route_digest, resume))
                    .map_err(|_| E::Stale)?;
                if let Some(until) = until {
                    rate_limit = E::RateLimitedUntil(until);
                }
            }
            if let Some(a)=&attempt {
                let ack = response.headers().get("x-request-id").map(|value| value.as_bytes());
                state.with_db(|db| {
                    db.finish_memory_attempt(a, "response_received", None, Some(status))?;
                    db.mark_memory_delivery(a, "response_received", ack)
                }).map_err(|_|E::Stale)?;
            }
            // Bounded response, cancellation and source checks also apply while reading.
            let mut bytes=vec![];
            loop {
                let chunk=tokio::select!{biased;_=cancel.cancelled()=>return Err(E::Cancelled),_=&mut expiry=>return Err(E::ConsentRequired),r=tokio::time::timeout(std::time::Duration::from_secs(180),response.chunk())=>r.map_err(|_|E::Network)?.map_err(|_|E::Network)?};
                let Some(chunk)=chunk else{break};if bytes.len()+chunk.len()>65536{return Err(E::InvalidProposal)}bytes.extend_from_slice(&chunk);
                state.with_db(verify).map_err(|e| if e == CONSENT_REQUIRED { E::ConsentRequired } else { E::Stale })?;
            }
            if !(200..300).contains(&status) {
                let code=serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|v|v.pointer("/error/code").and_then(|v|v.as_str()).map(str::to_owned));
                return Err(match (status,code.as_deref()) {
                    (_,Some("insufficient_quota"|"quota_exceeded"))| (402,_)=>E::Quota,
                    (401|403,_)=>E::Auth,(404,_)|(_,Some("model_not_found"|"invalid_model"))=>E::Model,
                    (429,_)=>rate_limit,(500..=599,_)=>E::Server,_=>E::Capability,
                })
            }
            let value:serde_json::Value=serde_json::from_slice(&bytes).map_err(|_|E::InvalidProposal)?;
            let finish=value.pointer("/choices/0/finish_reason");
            let (finish_reason,finish_reason_state)=match finish {
                None=>(None,"missing"),
                Some(serde_json::Value::Null)=>(None,"null"),
                Some(serde_json::Value::String(s))=>(Some(s.as_str()),"present"),
                Some(_)=>(None,"invalid_type"),
            };
            // Usage is collected before the stop check so a rejected but billable
            // response still records whatever the provider reported.
            let partial=(value.pointer("/usage/prompt_tokens").and_then(|v|v.as_i64()),value.pointer("/usage/completion_tokens").and_then(|v|v.as_i64()));
            if let Some(a) = &attempt {
                state.with_db(|db| db.finish_memory_attempt(a, "response_received", Some(partial), Some(status)))
                    .map_err(|_| E::Stale)?;
            }
            if finish_reason!=Some("stop") {
                if let Some(a)=&attempt {
                    // Only closed metadata is stored; the body and message content are dropped.
                    let _=state.with_db(|db|db.record_memory_response_diagnostics(input,a,finish_reason,finish_reason_state));
                    state.with_db(|db|db.finish_memory_attempt(a,"truncated",None,Some(status))).map_err(|_|E::Stale)?;
                }
                return Err(E::Truncated)
            }
            let content=value.pointer("/choices/0/message/content").and_then(|v|v.as_str()).ok_or(E::InvalidProposal)?;
            let proposal: crate::memory::MemoryProposal = serde_json::from_str(content).map_err(|_|E::InvalidProposal)?;
            let sent_message = |id: &str| disclosed.messages.iter().any(|message| message.source.id == id);
            if proposal.changes.iter().any(|change| {
                change.target.as_ref().is_some_and(|target| {
                    !disclosed.candidates.iter().any(|candidate| candidate.reference() == *target)
                }) || change.draft.sources.iter().any(|source| match source {
                    crate::memory::SourceInput::Message { message_id, .. } => !sent_message(message_id),
                }) || change.time_evidence.values().any(|evidence| !sent_message(&evidence.message_id))
            }) {
                return Err(E::InvalidProposal);
            }
            if let Some(a)=&attempt {state.with_db(|db|db.finish_memory_attempt(a,"success",None,Some(status))).map_err(|_|E::Stale)?;}
            state.with_db(verify).map_err(|e| if e == CONSENT_REQUIRED { E::ConsentRequired } else { E::Stale })?;
            Ok(proposal)
        }.await;
        if let (Some(a), Err(e)) = (&attempt, &result) {
            let _ = state.with_db(|db| db.finish_memory_attempt(a, e.code(), None, None));
        }
        result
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
                let active = db.active_agent_model()?;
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
            let runtime = state.with_db(|db| {
                crate::claude_sdk::AgentRuntime::from_setting(db.setting("agent_runtime")?)
            })?;
            let mut egress = crate::agent_egress::AgentEgress::listen().await?;
            let local_url = egress.url.clone();
            let local_token = egress.token.clone();
            let transport_cancel = cancel.child_token();
            let submitted_prompt = reference.map(|_| std::sync::OnceLock::new());
            let agent = async {
                match runtime {
                    crate::claude_sdk::AgentRuntime::Sdk => {
                        crate::claude_sdk::dispatch(state, prepared, model, (&local_url, &local_token), &transport_cancel, submitted_prompt.as_ref(), on_event).await
                    }
                    crate::claude_sdk::AgentRuntime::Print => {
                        crate::claude::dispatch(state, prepared, model, (&local_url, &local_token), &transport_cancel, submitted_prompt.as_ref(), on_event).await
                    }
                }
            };
            tokio::pin!(agent);
            return tokio::select! {
                biased;
                result = &mut agent => result,
                result = egress.run(state, prepared, model, &transport_cancel, reference.zip(submitted_prompt.as_ref()), resolve) => {
                    transport_cancel.cancel();
                    let _ = agent.await;
                    result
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
            .active
            .lock()
            .unwrap()
            .as_ref()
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
