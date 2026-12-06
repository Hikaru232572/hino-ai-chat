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
        value.map(|value| serde_json::from_value(serde_json::Value::String(value))
            .map_err(|_| "保存的 Agent 权限档位无效。".to_string()))
            .transpose().map(Option::unwrap_or_default)
    }
}

#[derive(Clone, Serialize)]
pub struct Permission {
    pub id: String,
    pub(crate) action: serde_json::Value,
}
pub(crate) struct Pending {
    pub request_id: String,
    id: String,
    reply: oneshot::Sender<serde_json::Value>,
}

/// Returns the user's decision object: `{allow, answers?, reason?}`.
pub(crate) async fn request(
    state: &AppState,
    action: serde_json::Value,
    cancel: &CancellationToken,
    emit: &mut (dyn FnMut(DispatchEvent<'_>) -> Result<(), String> + Send),
) -> Result<serde_json::Value, String> {
    let request_id = state
        .active
        .lock()
        .map_err(|_| "请求状态不可用。")?
        .as_ref()
        .ok_or("请求已结束。")?
        .request_id
        .clone();
    let permission = Permission {
        id: crate::models::id(),
        action,
    };
    let (tx, rx) = oneshot::channel();
    {
        let mut pending = state.tool_permission.lock().map_err(|_| "授权状态不可用。")?;
        if pending.is_some() {
            return Err("已有工具正在等待授权。".into());
        }
        *pending = Some(Pending { request_id, id: permission.id.clone(), reply: tx });
    }
    let result = async {
        emit(DispatchEvent::Permission(&permission))?;
        tokio::select! { biased;
            _ = cancel.cancelled() => Err("工具操作已取消。".into()),
            result = rx => result.map_err(|_| "本次工具授权已失效。".into()),
        }
    }
    .await;
    let mut pending = state
        .tool_permission
        .lock()
        .map_err(|_| "授权状态不可用。")?;
    if pending.as_ref().is_some_and(|p| p.id == permission.id) {
        *pending = None;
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
) -> Result<(), String> {
    state.resolve_tool_permission(&request_id, &permission_id, allow, answers, reason)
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
        resolve(self, request_id, permission_id, allow, answers, reason)
    }
}

fn resolve(
    state: &AppState,
    request_id: &str,
    permission_id: &str,
    allow: bool,
    answers: Option<serde_json::Value>,
    reason: Option<String>,
) -> Result<(), String> {
    let active = state
        .active
        .lock()
        .map_err(|_| "请求状态不可用。")?
        .as_ref()
        .is_some_and(|a| a.request_id == request_id && !a.cancel.is_cancelled());
    if !active {
        return Err("本次聊天已结束，授权无效。".into());
    }
    let mut pending = state
        .tool_permission
        .lock()
        .map_err(|_| "授权状态不可用。")?;
    if !pending
        .as_ref()
        .is_some_and(|p| p.request_id == request_id && p.id == permission_id)
    {
        return Err("本次工具授权已失效。".into());
    }
    let mut decision = serde_json::json!({"allow": allow});
    if let Some(answers) = answers {
        decision["answers"] = answers;
    }
    if let Some(reason) = reason {
        decision["reason"] = serde_json::Value::String(reason);
    }
    pending
        .take()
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
        let action = serde_json::json!({"kind":"read_file", "path":std::env::temp_dir().join("hino-approval.txt")});
        let mut emit = |event: DispatchEvent<'_>| {
            let DispatchEvent::Permission(p) = event else {
                panic!("expected permission")
            };
            assert!(resolve(&state, "other-turn", &p.id, true, None, None).is_err());
            assert!(resolve(&state, "turn", "other-permission", true, None, None).is_err());
            resolve(&state, "turn", &p.id, false, None, None).unwrap();
            assert!(resolve(&state, "turn", &p.id, true, None, None).is_err());
            Ok(())
        };
        assert!(!request(&state, action.clone(), &cancel, &mut emit)
            .await
            .unwrap()["allow"]
            .as_bool()
            .unwrap());
        assert!(state.tool_permission.lock().unwrap().is_none());
        let mut stop = |_: DispatchEvent<'_>| {
            cancel.cancel();
            Ok(())
        };
        assert!(request(&state, action, &cancel, &mut stop).await.is_err());
        assert!(state.tool_permission.lock().unwrap().is_none());
        state.release("turn");
    }
}
