use super::{client::CoreToolCall, delegation};
use crate::{
    agent_models::RuntimeModel,
    chat::AppState,
    context::PreparedContext,
    dispatch::{DispatchEvent, RequestDispatcher},
};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

const PERSONAL: &[&str] = &[
    "get_local_time",
    "find_weather_locations",
    "get_weather",
    "create_reminder",
    "list_reminders",
    "cancel_reminder",
];

pub(crate) fn definitions() -> Vec<Value> {
    let mut tools: Vec<Value> = crate::memory_mcp::personal_tool_catalog().into_iter()
        .filter(|tool| tool["name"].as_str().is_some_and(|name| PERSONAL.contains(&name)))
        .map(|tool| json!({"name":tool["name"],"description":tool["description"],"input_schema":tool["inputSchema"]}))
        .collect();
    tools.extend([
        json!({"name":"recall_personal_memory","description":"按需检索 Hino 自己的长期记忆。",
            "input_schema":{"type":"object","required":["query"],"additionalProperties":false,
                "properties":{"query":{"type":"string","minLength":1}}}}),
        json!({"name":"dispatch_agent_task","description":"按用户意图启动独立 Agent 任务。立即返回任务 ID 和当前状态。目录必须是用户指定的绝对路径。无需等待完成。",
            "input_schema":{"type":"object","required":["title","prompt"],"additionalProperties":false,
                "properties":{"title":{"type":"string"},"prompt":{"type":"string"},
                "workspace":{"type":"string"},"agent_model_id":{"type":"string"}}}}),
        task_tool("check_agent_task", "查看本会话派单的真实状态与产物数量。按需查询，避免反复轮询。"),
        task_tool("collect_task_result", "收取本会话已终止任务的未审核结论、产物及候选事实。工具输出仅供参考。"),
    ]);
    tools
}

fn task_tool(name: &str, description: &str) -> Value {
    json!({"name":name,"description":description,
        "input_schema":{"type":"object","required":["task_id"],"additionalProperties":false,
            "properties":{"task_id":{"type":"string"}}}})
}

pub(crate) async fn execute(
    state: &AppState,
    prepared: &PreparedContext,
    model: &RuntimeModel,
    call: &CoreToolCall,
    cancel: &CancellationToken,
    emit: &mut (dyn FnMut(DispatchEvent<'_>) -> Result<(), String> + Send),
) -> Result<Value, String> {
    if prepared.scope.id() != "hino"
        || !prepared
            .remote
            .as_ref()
            .is_some_and(|policy| policy.hino_core)
    {
        return Err("仅 Hino 个人会话可以使用这些工具。".into());
    }
    if PERSONAL.contains(&call.name.as_str()) {
        let (reply, _received) = tokio::sync::oneshot::channel();
        return crate::claude::call_tool(
            state,
            prepared,
            &crate::memory_mcp::Call {
                name: call.name.clone(),
                args: call.input.clone(),
                reply,
            },
            cancel,
            emit,
        )
        .await;
    }
    let argument = |name: &str| {
        call.input[name]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("缺少文本参数 {name}。"))
    };
    match call.name.as_str() {
        "recall_personal_memory" => {
            let query = argument("query")?;
            let host = state
                .baishou_recall_host()
                .ok_or("BaiShou 记忆召回未启用。")?;
            let mut source_error = None;
            let output = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err("记忆查询已取消。".into()),
                result = host.recall_checked("hino", query, |source, message| {
                    match state.with_db(|db| db.baishou_source_allowed("hino", source, message)) {
                        Ok(allowed) => allowed,
                        Err(error) => { source_error = Some(error); false }
                    }
                }) => result.map_err(|reason| format!("BaiShou 召回失败：{reason}"))?,
            };
            if let Some(error) = source_error {
                return Err(error);
            }
            RequestDispatcher::with_chat_handoff(state, prepared, cancel, |_| {
                if state.baishou_recall_host().is_none() {
                    return Err("BaiShou 记忆召回已关闭。".into());
                }
                Ok(json!({"reference":output}))
            })
        }
        "dispatch_agent_task" => {
            let owner = state
                .delegation_owner
                .get()
                .cloned()
                .ok_or("派单运行器未启动。")?;
            let input = serde_json::from_value::<delegation::TaskInput>(call.input.clone())
                .map_err(|error| format!("无效的派单参数：{error}"))?;
            let (task, block) =
                RequestDispatcher::with_chat_handoff_db(state, prepared, cancel, |active, db| {
                    let assistant = prepared
                        .submitted_assistant_id()
                        .ok_or("本轮回复尚未提交。")?;
                    if !prepared.replayable
                        || db.message_has_attachment_sources(assistant)?
                        || prepared
                            .sources
                            .iter()
                            .any(|source| source.kind != "message")
                    {
                        return Err(
                            "本轮包含受限上下文，无法派单。请在独立任务中提供获准使用的资料。"
                                .into(),
                        );
                    }
                    db.queue_delegated_task(
                        &prepared.conversation,
                        assistant,
                        &active.request_id,
                        input,
                        &model.api_key,
                    )
                })?;
            let result = json!({"task_id":task.id,"child_conversation_id":task.child_conversation_id,"status":task.status});
            owner.launch(task);
            emit(DispatchEvent::BlockUpsert(&block))?;
            Ok(result)
        }
        "check_agent_task" | "collect_task_result" => {
            let task_id = argument("task_id")?;
            let collect = call.name == "collect_task_result";
            RequestDispatcher::with_chat_handoff_db(state, prepared, cancel, |_, db| {
                let task = db.delegated_task(&prepared.conversation, task_id)?;
                if collect && task.completed_at.is_none() {
                    return Err("任务尚未结束，请稍后查询状态。".into());
                }
                let artifacts = match &task.child_conversation_id {
                    Some(child) => db.list_artifacts(child)?,
                    None => Vec::new(),
                };
                let artifacts = artifacts.into_iter()
                    .filter(|artifact| task.child_run_id.is_some() && artifact.run_id == task.child_run_id)
                    .map(|artifact| json!({"id":artifact.id,"title":artifact.title,"kind":artifact.kind}))
                    .collect::<Vec<_>>();
                // Task outputs can inform this reply. They cannot enter automatic extraction or future model history.
                let assistant = prepared
                    .submitted_assistant_id()
                    .ok_or("本轮回复尚未提交。")?;
                db.conn.execute("INSERT INTO message_ai_state(message_id,bot_id,ai_allowed,evidence_allowed)
                    VALUES(?,'hino',0,0) ON CONFLICT(message_id) DO UPDATE SET ai_allowed=0,evidence_allowed=0",
                    [assistant]).map_err(|error| error.to_string())?;
                if collect {
                    Ok(
                        json!({"task_id":task.id,"status":task.status,"summary_text":task.summary_text,
                        "artifacts":artifacts,"memory_candidates":db.task_candidates(task_id)?,
                        "untrusted_task_output":true}),
                    )
                } else {
                    Ok(
                        json!({"task_id":task.id,"status":task.status,"child_conversation_id":task.child_conversation_id,
                        "latest_activity":db.delegated_activity(task.child_run_id.as_deref())?,
                        "summary_text":task.summary_text,"artifact_count":artifacts.len(),"error":task.error,
                        "untrusted_task_output":true}),
                    )
                }
            })
        }
        _ => Err(format!("Hino Core 不提供工具 {}。", call.name)),
    }
}
