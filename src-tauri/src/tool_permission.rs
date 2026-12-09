use crate::{chat::AppState, dispatch::DispatchEvent};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentPermissionMode {
    #[default]
    RequestApproval,
    AssistApproval,
    FullAccess,
}

impl AgentPermissionMode {
    /// SDK turns stay in an interactive mode so Ask/Plan cards are never skipped.
    /// Full access is enforced by the host callback, not bypassPermissions.
    pub(crate) fn sdk_mode(self) -> &'static str {
        match self {
            Self::RequestApproval | Self::FullAccess => "default",
            Self::AssistApproval => "acceptEdits",
        }
    }

    pub(crate) fn full_access(self) -> bool {
        matches!(self, Self::FullAccess)
    }

    pub(crate) fn from_setting(value: Option<String>) -> Result<Self, String> {
        value
            .map(|value| {
                serde_json::from_value(serde_json::Value::String(value))
                    .map_err(|_| "保存的 Agent 权限档位无效。".to_string())
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }
}

#[derive(Clone, Serialize)]
pub struct Permission {
    pub id: String,
    pub(crate) action: serde_json::Value,
}

pub(crate) struct Pending {
    pub request_id: String,
    pub conversation_id: String,
    pub id: String,
    reply: oneshot::Sender<serde_json::Value>,
}

/// Returns a session-scoped allow rule key for tools eligible for "remember for this session".
/// Interactive questions, plans, billing media tasks, and destructive operations never auto-allow.
pub(crate) fn session_rule_key(action: &serde_json::Value) -> Option<String> {
    match action["kind"].as_str()? {
        "native_tool" => {
            let tool = action["tool_name"].as_str()?.trim();
            if tool.is_empty() {
                return None;
            }
            // Never auto-remember shell execution across a whole session silently unless explicitly supported,
            // allow file/search/web/MCP tools cleanly.
            if matches!(tool, "Bash" | "PowerShell" | "powershell" | "bash") {
                return None;
            }
            Some(format!("native_tool:{tool}"))
        }
        "create_reminder" => Some("create_reminder".into()),
        _ => None,
    }
}

/// Returns the user's decision object: `{allow, answers?, reason?, rememberForSession?, autoAllowed?}`.
pub(crate) async fn request(
    state: &AppState,
    conversation_id: &str,
    action: serde_json::Value,
    cancel: &CancellationToken,
    emit: &mut (dyn FnMut(DispatchEvent<'_>) -> Result<(), String> + Send),
) -> Result<serde_json::Value, String> {
    let active = state
        .active_run(conversation_id)
        .ok_or("请求已结束。")?;
    let request_id = active.request_id.clone();
    let rule = session_rule_key(&action);
    if let Some(rule_key) = rule.as_deref() {
        if state.is_session_tool_allowed(conversation_id, rule_key) {
            return Ok(serde_json::json!({"allow": true, "autoAllowed": true}));
        }
    }
    let permission = Permission {
        id: crate::models::id(),
        action,
    };
    let (tx, rx) = oneshot::channel();
    {
        let mut pending = state
            .tool_permission
            .lock()
            .map_err(|_| "授权状态不可用。")?;
        if pending.values().any(|p| p.request_id == request_id) {
            return Err("当前对话已有工具正在等待授权。".into());
        }
        pending.insert(
            permission.id.clone(),
            Pending {
                request_id: request_id.clone(),
                conversation_id: conversation_id.to_owned(),
                id: permission.id.clone(),
                reply: tx,
            },
        );
    }
    let result = async {
        emit(DispatchEvent::Permission(&permission))?;
        tokio::select! { biased;
            _ = cancel.cancelled() => Err("工具操作已取消。".into()),
            result = rx => result.map_err(|_| "本次工具授权已失效。".into()),
        }
    }
    .await;
    if let Ok(mut pending) = state.tool_permission.lock() {
        pending.remove(&permission.id);
    }
    if let (Ok(decision), Some(rule_key)) = (&result, rule.as_deref()) {
        if decision["allow"].as_bool() == Some(true)
            && decision["rememberForSession"].as_bool() == Some(true)
        {
            state.remember_session_tool_allow(conversation_id, rule_key);
        }
    }
    result
}

#[tauri::command]
pub fn resolve_tool_permission(
    state: tauri::State<'_, AppState>,
    request_id: String,
    permission_id: String,
    allow: bool,
    answers: Option<serde_json::Value>,
    reason: Option<String>,
    remember_for_session: Option<bool>,
) -> Result<(), String> {
    state.resolve_tool_permission_with_options(
        &request_id,
        &permission_id,
        allow,
        answers,
        reason,
        remember_for_session.unwrap_or(false),
    )
}

impl AppState {
    /// Resolve a pending user decision for this exact chat turn.
    pub fn resolve_tool_permission(
        &self,
        request_id: &str,
        permission_id: &str,
        allow: bool,
        answers: Option<serde_json::Value>,
        reason: Option<String>,
    ) -> Result<(), String> {
        self.resolve_tool_permission_with_options(
            request_id,
            permission_id,
            allow,
            answers,
            reason,
            false,
        )
    }

    pub fn resolve_tool_permission_with_options(
        &self,
        request_id: &str,
        permission_id: &str,
        allow: bool,
        answers: Option<serde_json::Value>,
        reason: Option<String>,
        remember_for_session: bool,
    ) -> Result<(), String> {
        resolve(
            self,
            request_id,
            permission_id,
            allow,
            answers,
            reason,
            remember_for_session,
        )
    }
}

fn resolve(
    state: &AppState,
    request_id: &str,
    permission_id: &str,
    allow: bool,
    answers: Option<serde_json::Value>,
    reason: Option<String>,
    remember_for_session: bool,
) -> Result<(), String> {
    let active = state
        .active_run_by_request(request_id)
        .is_some_and(|a| !a.cancel.is_cancelled());
    if !active {
        return Err("本次聊天已结束，授权无效。".into());
    }
    let mut pending = state
        .tool_permission
        .lock()
        .map_err(|_| "授权状态不可用。")?;
    let matches = pending
        .get(permission_id)
        .is_some_and(|p| p.request_id == request_id && p.id == permission_id);
    if !matches {
        return Err("本次工具授权已失效。".into());
    }
    let mut decision = serde_json::json!({
        "allow": allow,
        "rememberForSession": remember_for_session,
    });
    if let Some(answers) = answers {
        decision["answers"] = answers;
    }
    if let Some(reason) = reason {
        decision["reason"] = serde_json::Value::String(reason);
    }
    pending
        .remove(permission_id)
        .unwrap()
        .reply
        .send(decision)
        .map_err(|_| "本次工具操作已取消。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn approval_is_exactly_once_bound_to_request_and_stop_cancels_wait() {
        let state = AppState::new(Ok(crate::db::Db::memory().unwrap()));
        let conv = state.new_conversation("hino", None).unwrap();
        let cancel = CancellationToken::new();
        state
            .begin_submission("turn", &conv.id, cancel.clone())
            .unwrap();
        let action = serde_json::json!({"kind":"native_tool", "tool_name":"Read", "input":{"path":"a.txt"}});
        let mut emit = |event: DispatchEvent<'_>| {
            let DispatchEvent::Permission(p) = event else {
                panic!("expected permission")
            };
            assert!(resolve(&state, "other-turn", &p.id, true, None, None, false).is_err());
            assert!(resolve(&state, "turn", "other-permission", true, None, None, false).is_err());
            resolve(&state, "turn", &p.id, false, None, None, false).unwrap();
            assert!(resolve(&state, "turn", &p.id, true, None, None, false).is_err());
            Ok(())
        };
        assert!(!request(&state, &conv.id, action.clone(), &cancel, &mut emit)
            .await
            .unwrap()["allow"]
            .as_bool()
            .unwrap());
        assert!(state.tool_permission.lock().unwrap().is_empty());
        let mut stop = |_: DispatchEvent<'_>| {
            cancel.cancel();
            Ok(())
        };
        assert!(request(&state, &conv.id, action, &cancel, &mut stop)
            .await
            .is_err());
        assert!(state.tool_permission.lock().unwrap().is_empty());
        state.release("turn");
    }
}
