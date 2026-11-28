//! All application requests carrying chat material enter through this dispatcher.
use crate::{api, chat::AppState, context::PreparedContext, models::Endpoint};
use std::future::Future;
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
        use crate::memory::{memory_budget_day, ExecutionError as E};
        state
            .with_db(|db| db.validate_memory_job(input))
            .map_err(|_| E::Stale)?;
        let client = tokio::select! {biased;_=cancel.cancelled()=>return Err(E::Cancelled),r=resolve(endpoint.url.clone(),cancel.clone())=>r.map_err(|_|E::Network)?};
        state
            .with_db(|db| db.validate_memory_job(input))
            .map_err(|_| E::Stale)?;
        let profile = state
            .with_db(|db| {
                db.chat_profile(&input.model_entry_id)
                    .map_err(|e| e.to_string())
            })
            .map_err(|_| E::Capability)?;
        let parameter = profile.output_parameter.ok_or(E::Capability)?;
        let mut payload = serde_json::json!({"model":endpoint.model,"messages":input.wire_messages()?,"stream":false});
        payload[&parameter] = serde_json::json!(input.output_budget);
        let mut request = client.post(&endpoint.url).json(&payload);
        if !endpoint.key.is_empty() {
            request = request.bearer_auth(&endpoint.key);
        }
        let mut attempt: Option<String> = None;
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(180),
            api::checked_send(request, cancel, &mut |poll| {
                state.with_db(|db| {
                    db.validate_memory_job(input)?;
                    if cancel.is_cancelled() {
                        return Err("cancelled".into());
                    }
                    if attempt.is_none() {
                        attempt = Some(db.reserve_memory_attempt(input, &memory_budget_day())?);
                    }
                    Ok(poll())
                })
            }),
        )
        .await;
        let result=async {
            let mut response=match response {
                Ok(Ok(r))=>r,
                _ if cancel.is_cancelled()=>return Err(E::Cancelled),
                Ok(Err(ref s)) if s=="daily_budget"=>return Err(E::Quota),
                _=>return Err(E::Network),
            };
            let status=response.status().as_u16();
            if let Some(a)=&attempt {state.with_db(|db|db.finish_memory_attempt(a,"response_received",None,Some(status))).map_err(|_|E::Stale)?;}
            // Bounded response, cancellation and source checks also apply while reading.
            let mut bytes=vec![];
            loop {
                let chunk=tokio::select!{biased;_=cancel.cancelled()=>return Err(E::Cancelled),r=tokio::time::timeout(std::time::Duration::from_secs(180),response.chunk())=>r.map_err(|_|E::Network)?.map_err(|_|E::Network)?};
                let Some(chunk)=chunk else{break};if bytes.len()+chunk.len()>65536{return Err(E::InvalidProposal)}bytes.extend_from_slice(&chunk);
                state.with_db(|db|db.validate_memory_job(input)).map_err(|_|E::Stale)?;
            }
            if !(200..300).contains(&status) {
                let code=serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|v|v.pointer("/error/code").and_then(|v|v.as_str()).map(str::to_owned));
                return Err(match (status,code.as_deref()) {
                    (_,Some("insufficient_quota"|"quota_exceeded"))| (402,_)=>E::Quota,
                    (401|403,_)=>E::Auth,(404,_)|(_,Some("model_not_found"|"invalid_model"))=>E::Model,
                    (429,_)=>E::RateLimitUnknown,(500..=599,_)=>E::Server,_=>E::Capability,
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
            let usage=if partial.0.is_some()||partial.1.is_some(){Some(partial)}else{None};
            if finish_reason!=Some("stop") {
                if let Some(a)=&attempt {
                    // Only closed metadata is stored; the body and message content are dropped.
                    let _=state.with_db(|db|db.record_memory_response_diagnostics(input,a,finish_reason,finish_reason_state));
                    state.with_db(|db|db.finish_memory_attempt(a,"truncated",usage,Some(status))).map_err(|_|E::Stale)?;
                }
                return Err(E::Truncated)
            }
            let content=value.pointer("/choices/0/message/content").and_then(|v|v.as_str()).ok_or(E::InvalidProposal)?;
            let proposal=serde_json::from_str(content).map_err(|_|E::InvalidProposal)?;
            if let Some(a)=&attempt {state.with_db(|db|db.finish_memory_attempt(a,"success",usage,Some(status))).map_err(|_|E::Stale)?;}
            state.with_db(|db|db.validate_memory_job(input)).map_err(|_|E::Stale)?;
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
        resolve: F,
        on_event: &mut (dyn FnMut(DispatchEvent<'_>) -> Result<(), String> + Send),
    ) -> Result<String, String>
    where
        F: FnOnce(String, CancellationToken) -> Fut,
        Fut: Future<Output = Result<reqwest::Client, String>>,
    {
        state.with_db(|db| db.validate_context(prepared).map_err(|e| e.to_string()))?;
        if prepared.model == crate::claude::MODEL {
            let model = agent_model.ok_or("缺少本轮 Agent 模型配置。")?;
            let runtime = state.with_db(|db| {
                crate::claude_sdk::AgentRuntime::from_setting(db.setting("agent_runtime")?)
            })?;
            return match runtime {
                crate::claude_sdk::AgentRuntime::Sdk => {
                    crate::claude_sdk::dispatch(state, prepared, model, cancel, on_event).await
                }
                crate::claude_sdk::AgentRuntime::Print => {
                    crate::claude::dispatch(state, prepared, model, cancel, on_event).await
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
        let outcome = api::stream_checked_completion(
            endpoint,
            prepared.messages(),
            output,
            cancel,
            client,
            &mut |text| {
                state.with_db(|db| db.validate_context(prepared).map_err(|e| e.to_string()))?;
                if cancel.is_cancelled() {
                    return Err("请求已取消。".into());
                }
                on_event(DispatchEvent::Text(text))
            },
            &mut |poll| {
                state.with_db(|db| {
                    db.validate_context(prepared).map_err(|e| e.to_string())?;
                    if cancel.is_cancelled() {
                        return Err("请求已取消。".into());
                    }
                    if let Some(active) = state
                        .active
                        .lock()
                        .map_err(|_| "请求状态不可用。")?
                        .as_ref()
                    {
                        active
                            .network_started
                            .store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    Ok(poll())
                })
            },
        )
        .await?;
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
