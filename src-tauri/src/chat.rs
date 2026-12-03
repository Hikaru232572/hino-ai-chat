use crate::{
    attachments::AttachmentSubmission,
    context::PreparedContext,
    db::Db,
    models::*,
};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::ipc::Channel;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct Active {
    pub permission_mode: crate::tool_permission::AgentPermissionMode,
    pub request_id: String,
    pub conversation_id: String,
    pub bot_id: String,
    pub cancel: CancellationToken,
    pub privacy_cancel: CancellationToken,
    pub prepared: Option<Arc<PreparedContext>>,
    pub network_started: Arc<std::sync::atomic::AtomicBool>,
}
pub struct AppState {
    pub(crate) codex: crate::codex_jobs::Runtime,
    pub(crate) tool_permission: Mutex<Option<crate::tool_permission::Pending>>,
    pub db: Arc<Mutex<Result<Db, String>>>,
    pub(crate) embedding: crate::memory::embedding::Runtime,
    pub(crate) magpie: crate::magpie_state::MagpieState,
    pub active: Mutex<Option<Active>>,
    pub index_cancel: CancellationToken,
    pub(crate) background: crate::memory::scheduler::BackgroundState,
    lifecycle: Mutex<Lifecycle>,
}
#[derive(Default)]
struct Lifecycle {
    bots: HashSet<String>,
    conversations: HashSet<String>,
}
#[derive(Clone)]
enum Target {
    Bot(String, i64),
    Conversation(String, bool),
}
struct DeleteGuard<'a> {
    state: &'a AppState,
    target: Target,
}
impl Drop for DeleteGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut gate) = self.state.lifecycle.lock() {
            match &self.target {
                Target::Bot(id, _) => {
                    gate.bots.remove(id);
                }
                Target::Conversation(id, _) => {
                    gate.conversations.remove(id);
                }
            }
        }
    }
}
impl AppState {
    pub fn new(database: Result<Db, String>) -> Self {
        Self {
            codex: crate::codex_jobs::Runtime::default(),
            tool_permission: Mutex::new(None),
            db: Arc::new(Mutex::new(database)),
            embedding: crate::memory::embedding::Runtime::configured(),
            magpie: crate::magpie_state::MagpieState::default(),
            active: Mutex::new(None),
            index_cancel: CancellationToken::new(),
            background: crate::memory::scheduler::BackgroundState::new(),
            lifecycle: Mutex::new(Lifecycle::default()),
        }
    }
    pub fn new_conversation(&self, bot: &str, model: Option<&str>) -> Result<Conversation, String> {
        let gate = self.lifecycle.lock().map_err(|_| "请求状态不可用。")?;
        if gate.bots.contains(bot) {
            return Err("人物正在删除，请稍候。".into());
        }
        self.with_db(|db| db.new_bot_conversation(bot, model))
    }
    pub fn prepare(
        &self,
        request: &str,
        conv: &str,
        model: &str,
        text: &str,
        cancel: CancellationToken,
    ) -> Result<(String, String, Vec<WireMessage>, Endpoint), String> {
        self.begin_submission(request, conv, cancel.clone())?;
        let result = (|| {
            let p = self.with_db(|db| {
                db.prepare_remote_chat(conv, model, text, None)
                    .map_err(|e| e.to_string())
            })?;
            self.register_context(request, Arc::new(p.clone()))?;
            if cancel.is_cancelled() {
                return Err("已取消请求准备。".into());
            }
            let endpoint = self.with_db(|db| db.chat_endpoint(model))?;
            let (assistant, turn) = self.with_db(|db| db.commit_context(&p, &endpoint.label))?;
            Ok((assistant, turn, p.messages().to_vec(), endpoint))
        })();
        if result.is_err() {
            self.release(request);
        }
        result
    }
    pub(crate) fn cleanup_agent_contexts(&self) -> Result<(), String> {
        let guard = self.db.lock().map_err(|_| "本地数据库状态不可用。")?;
        guard.as_ref().map_err(Clone::clone)?.cleanup_agent_contexts()
            .map_err(|e| format!("CLI 本地上下文清理未完成：{e}"))
    }
    pub fn begin_submission(
        &self,
        request: &str,
        conv: &str,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        let gate = self.lifecycle.lock().map_err(|_| "请求状态不可用。")?;
        let bot = self.with_db(|db| db.conversation_bot(conv))?;
        if gate.bots.contains(&bot) || gate.conversations.contains(conv) {
            return Err("这段对话或人物正在删除。".into());
        }
        let mut active = self.active.lock().map_err(|_| "请求状态不可用。")?;
        if active.is_some() {
            return Err("已有一段对话正在生成，请先停止。".into());
        }
        *active = Some(Active {
            permission_mode: Default::default(),
            request_id: request.into(),
            conversation_id: conv.into(),
            bot_id: bot,
            cancel,
            privacy_cancel: CancellationToken::new(),
            prepared: None,
            network_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        self.note_memory_input();
        self.cancel_memory_work();
        Ok(())
    }
    pub fn register_context(&self, request: &str, p: Arc<PreparedContext>) -> Result<(), String> {
        let mut active = self.active.lock().map_err(|_| "请求状态不可用。")?;
        let a = active
            .as_mut()
            .filter(|a| a.request_id == request)
            .ok_or("请求已结束。")?;
        a.prepared = Some(p);
        Ok(())
    }
    pub fn release(&self, request: &str) {
        if let Ok(mut pending) = self.tool_permission.lock() {
            if pending.as_ref().is_some_and(|p| p.request_id == request) {
                *pending = None;
            }
        }
        if let Ok(mut active) = self.active.lock() {
            if active.as_ref().is_some_and(|a| a.request_id == request) {
                *active = None;
            }
        }
    }
    pub async fn remove_bot(&self, bot: String, expected: i64) -> Result<(), String> {
        self.delete(Target::Bot(bot, expected)).await
    }
    pub async fn remove_conversation(&self, conv: String) -> Result<(), String> {
        self.remove_conversation_with_memories(conv, false).await
    }
    pub async fn remove_conversation_with_memories(
        &self,
        conv: String,
        cleanup: bool,
    ) -> Result<(), String> {
        self.delete(Target::Conversation(conv, cleanup)).await
    }
    async fn delete(&self, target: Target) -> Result<(), String> {
        let matches = |a: &Active| match &target {
            Target::Bot(id, _) => a.bot_id == *id,
            Target::Conversation(id, _) => a.conversation_id == *id,
        };
        {
            let mut gate = self.lifecycle.lock().map_err(|_| "请求状态不可用。")?;
            match &target {
                Target::Bot(id, count) => {
                    if id == "hino" {
                        return Err("Hino 是内置默认空间，不能删除。".into());
                    }
                    if gate.bots.contains(id) {
                        return Err("人物正在删除。".into());
                    }
                    if self.with_db(|db| db.bot_conversation_count(id))? != *count {
                        return Err("人物的对话数量已变化，请重新确认删除。".into());
                    }
                    gate.bots.insert(id.clone());
                }
                Target::Conversation(id, _) => {
                    let bot = self.with_db(|db| db.conversation_bot(id))?;
                    if gate.bots.contains(&bot) || !gate.conversations.insert(id.clone()) {
                        return Err("对话或人物正在删除。".into());
                    }
                }
            }
            if let Some(a) = self
                .active
                .lock()
                .map_err(|_| "请求状态不可用。")?
                .as_ref()
                .filter(|a| matches(a))
            {
                a.cancel.cancel();
            }
        }
        let _guard = DeleteGuard {
            state: self,
            target: target.clone(),
        };
        for _ in 0..100 {
            if !self
                .active
                .lock()
                .map_err(|_| "请求状态不可用。")?
                .as_ref()
                .is_some_and(&matches)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if self
            .active
            .lock()
            .map_err(|_| "请求状态不可用。")?
            .as_ref()
            .is_some_and(matches)
        {
            return Err("正在停止生成，请稍后重试删除。".into());
        }
        let _gate = self.lifecycle.lock().map_err(|_| "请求状态不可用。")?;
        match &target {
            Target::Bot(id, count) => self.with_db(|db| db.delete_bot(id, *count)),
            Target::Conversation(id, cleanup) => {
                self.with_db(|db| db.delete_conversation_with_memories(id, *cleanup))
            }
        }
    }
    pub fn with_db<T>(&self, f: impl FnOnce(&Db) -> Result<T, String>) -> Result<T, String> {
        let result = {
            let db = self.db.lock().map_err(|_| "本地数据库状态不可用。")?;
            f(db.as_ref().map_err(Clone::clone)?)
        };
        // Run after releasing the DB mutex. All app mutations use this boundary.
        let active = self.active.lock().map_err(|_| "请求状态不可用。")?.clone();
        if let Some(a) = active {
            if let Some(p) = &a.prepared {
                let db = self.db.lock().map_err(|_| "本地数据库状态不可用。")?;
                let valid = db
                    .as_ref()
                    .map_err(Clone::clone)?
                    .validate_context(p)
                    .is_ok();
                if !valid {
                    a.privacy_cancel.cancel();
                    a.cancel.cancel();
                }
            }
        }
        let background = self
            .background
            .active
            .lock()
            .map_err(|_| "后台状态不可用。")?
            .clone();
        if let Some(a) = background {
            let db = self.db.lock().map_err(|_| "本地数据库状态不可用。")?;
            if db
                .as_ref()
                .map_err(Clone::clone)?
                .validate_memory_job(&a.input)
                .is_err()
            {
                a.cancel.cancel();
            }
        }
        let idle = self.active.lock().map_err(|_| "请求状态不可用。")?.is_none();
        let job = self.codex.active.lock().map_err(|_| "委托任务状态不可用。")?.clone();
        if let Some(job) = job {
            let db = self.db.lock().map_err(|_| "本地数据库状态不可用。")?;
            if !db.as_ref().map_err(Clone::clone)?.codex_task_is_current(&job.id)? {
                job.cancel.cancel();
            }
        }
        if idle {
            self.cleanup_agent_contexts()?;
        }
        result
    }
    pub fn cancel(&self, id: &str) -> Result<(), String> {
        let active = self.active.lock().map_err(|_| "请求状态不可用。")?;
        if let Some(a) = active.as_ref() {
            if a.request_id == id {
                a.cancel.cancel();
            }
        }
        Ok(())
    }
}
struct ActiveGuard<'a> {
    state: &'a AppState,
    id: String,
}
impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.state.release(&self.id);
    }
}
fn privacy_issue(state: &AppState, p: &PreparedContext) -> crate::context::ContextError {
    let operations = state
        .with_db(|db| {
            let store = db.memory_store();
            let scope = store.scope(p.scope.id()).map_err(|e| e.to_string())?;
            store
                .pending_operations(&scope)
                .map(|rows| rows.into_iter().map(|row| row.operation_id).collect())
                .map_err(|e| e.to_string())
        })
        .unwrap_or_default();
    crate::context::ContextError::PrivacyBlocked {
        operations,
        reason: "隐私、来源或模型配置变化，已停止受影响请求".into(),
    }
}

pub(crate) async fn send(
    state: &AppState,
    conversation_id: String,
    _model_entry_id: String,
    text: String,
    compatibility_binding: Option<String>,
    permission_mode: crate::tool_permission::AgentPermissionMode,
    submission: AttachmentSubmission,
    channel: Channel<ChatEvent>,
) -> Result<(), String> {
    send_events_with_permissions(
        state,
        &conversation_id,
        crate::claude::MODEL,
        &text,
        compatibility_binding.as_deref(),
        permission_mode,
        submission,
        &mut ChatEventTarget::Desktop(channel),
        |url, cancel| async move { crate::proxy::client_for_url(&url, &cancel).await },
    )
    .await
}

enum ChatEventTarget<'a> {
    Desktop(Channel<ChatEvent>),
    Callback(&'a mut (dyn FnMut(ChatEvent) -> Result<(), String> + Send)),
}

impl ChatEventTarget<'_> {
    fn emit(&mut self, event: ChatEvent) -> Result<(), String> {
        match self {
            Self::Desktop(channel) => channel.send(event).map_err(|_| "聊天窗口已关闭。".into()),
            Self::Callback(emit) => emit(event),
        }
    }

    fn publish(
        &mut self,
        state: &AppState,
        prepared: &PreparedContext,
        cancel: &CancellationToken,
        event: ChatEvent,
    ) -> Result<(), String> {
        use crate::dispatch::RequestDispatcher;
        match self {
            Self::Desktop(channel) => RequestDispatcher::with_chat_handoff(state, prepared, cancel, |_| {
                channel.send(event).map_err(|_| "聊天窗口已关闭。".into())
            }),
            Self::Callback(emit) => {
                // A host adapter may synchronously re-enter the application.
                // Transfer the event before invoking arbitrary callback code.
                let handoff = RequestDispatcher::with_chat_handoff(
                    state, prepared, cancel, |_| Ok(event),
                )?;
                emit(handoff)
            }
        }
    }
}

/// Shared production coordinator; the resolver and event sink are host adapters.
pub async fn send_events<F, Fut>(
    state: &AppState,
    conversation: &str,
    model: &str,
    text: &str,
    compatibility_binding: Option<&str>,
    emit: &mut (dyn FnMut(ChatEvent) -> Result<(), String> + Send),
    resolve: F,
) -> Result<(), String>
where
    F: FnOnce(String, CancellationToken) -> Fut,
    Fut: std::future::Future<Output = Result<reqwest::Client, String>>,
{
    send_events_with_permissions(
        state, conversation, model, text, compatibility_binding,
        Default::default(), Default::default(), &mut ChatEventTarget::Callback(emit), resolve,
    ).await
}

async fn send_events_with_permissions<F, Fut>(
    state: &AppState,
    conversation: &str,
    model: &str,
    text: &str,
    compatibility_binding: Option<&str>,
    permission_mode: crate::tool_permission::AgentPermissionMode,
    mut submission: AttachmentSubmission,
    target: &mut ChatEventTarget<'_>,
    resolve: F,
) -> Result<(), String>
where
    F: FnOnce(String, CancellationToken) -> Fut,
    Fut: std::future::Future<Output = Result<reqwest::Client, String>>,
{
    use crate::context::ContextError;
    use std::sync::atomic::Ordering;
    let request = id();
    submission.validate()?;
    let retry = submission.retry_user_id.as_deref().map(|user| {
        state.with_db(|db| db.load_retry_turn(conversation, user))
    }).transpose()?;
    let text = if let Some(retry) = &retry {
        submission.ids = retry.attachment_ids.clone();
        submission.draft_id = None;
        submission.submission_id = None;
        retry.text.as_str()
    } else {
        text
    };
    let tracks_commit = submission.tracks_commit();
    // Local controls precede model lookup and foreground registration. A forget
    // request can therefore cancel a reply already being generated.
    let control = if tracks_commit {
        None
    } else {
        state.with_db(|db| {
            let bot = db.conversation_bot(conversation)?;
            db.interpret_memory_control(&bot, Some(conversation), &request, text)
        })?
    };
    if let Some(control) = control {
        target.emit(ChatEvent {
            permission: None,
            kind: "local_control".into(),
            control: Some(control),
            request_id: request,
            conversation_id: conversation.into(),
            message_id: String::new(),
            delta: None,
            status: None,
            error: None,
            messages: None,
            notice: None,
            issue: None,
            submitted: Some(false),
            user_message_id: None,
            network_started: None,
        })?;
        return Ok(());
    }
    let cancel = CancellationToken::new();
    state.begin_submission(&request, conversation, cancel.clone())?;
    let _guard = ActiveGuard {
        state,
        id: request.clone(),
    };
    state.active.lock().map_err(|_| "请求状态不可用。")?
        .as_mut().unwrap().permission_mode = permission_mode;
    let mut event = ChatEvent {
        permission: None,
        control: None,
        kind: "preparing".into(),
        request_id: request.clone(),
        conversation_id: conversation.into(),
        message_id: String::new(),
        delta: None,
        status: None,
        error: None,
        messages: None,
        notice: None,
        issue: None,
        submitted: None,
        user_message_id: None,
        network_started: None,
    };
    if target.emit(event.clone()).is_err() {
        cancel.cancel();
    }
    // Give stop_generation an opportunity before and after CPU-only preparation.
    tokio::task::yield_now().await;
    let agent_model = if model == crate::claude::MODEL && !cancel.is_cancelled() {
        let check = async {
            let selected = state.with_db(|db| db.active_agent_model())?;
            if selected.magpie.is_some() {
                state.confirm_magpie_model(&selected).await?;
            }
            Ok::<_, String>(selected)
        };
        match tokio::select! { biased;
            _ = cancel.cancelled() => Err(ContextError::Cancelled.to_string()),
            result = check => result,
        } {
            Ok(selected) => Some(selected),
            Err(error) => {
                event.kind = "blocked".into();
                event.error = Some(error);
                event.submitted = Some(false);
                let _ = target.emit(event);
                return Ok(());
            }
        }
    } else {
        None
    };
    let bot = state.with_db(|db| db.conversation_bot(conversation))?;
    let dense = if text.trim().is_empty() {
        Default::default()
    } else {
        tokio::select! { biased;
            _ = cancel.cancelled() => Default::default(),
            hits = state.embedding.search(state, &bot, Some(conversation), Some(model), text) => hits,
        }
    };
    let prepared = if cancel.is_cancelled() {
        Err(ContextError::Cancelled)
    } else {
        {
            let guard = state.db.lock().map_err(|_| "本地数据库状态不可用。")?;
            let db = guard.as_ref().map_err(Clone::clone)?;
            if agent_model.as_ref().is_some_and(|selected| {
                !db.active_agent_model().is_ok_and(|active| selected.matches(&active))
            }) {
                Err(ContextError::Stale)
            } else {
                db.prepare_remote_submission(conversation, model, text, compatibility_binding, &dense, submission)
            }
        }
    };
    tokio::task::yield_now().await;
    let prepared = match prepared {
        Ok(p) if !cancel.is_cancelled() => Arc::new(p),
        other => {
            let issue = other.err().unwrap_or(ContextError::Cancelled);
            event.kind = "blocked".into();
            event.error = Some(issue.to_string());
            event.issue = Some(issue);
            event.submitted = Some(false);
            let _ = target.emit(event);
            return Ok(());
        }
    };
    state.register_context(&request, prepared.clone())?;
    event.kind = "notice".into();
    event.notice = Some(prepared.notice.clone());
    if target.emit(event.clone()).is_err() {
        cancel.cancel();
    }
    event.notice = None;
    let active = state
        .active
        .lock()
        .map_err(|_| "请求状态不可用。")?
        .as_ref()
        .cloned()
        .ok_or("请求已结束。")?;
    let endpoint = state.with_db(|db| db.chat_endpoint(model))?;
    if cancel.is_cancelled() {
        event.kind = "blocked".into();
        let issue = if active.privacy_cancel.is_cancelled() {
            privacy_issue(state, &prepared)
        } else {
            ContextError::Cancelled
        };
        event.error = Some(issue.to_string());
        event.issue = Some(issue);
        event.submitted = Some(false);
        let _ = target.emit(event);
        return Ok(());
    }
    let label = agent_model.as_ref()
        .filter(|model| model.magpie.is_some())
        .map(|model| format!("Magpie · {}", model.name))
        .unwrap_or_else(|| endpoint.label.clone());
    let (assistant, turn, user) = match state.with_db(|db| db.commit_submission(&prepared, &label))
    {
        Ok(ids) => ids,
        Err(error) => {
            event.kind = "blocked".into();
            event.error = Some(error);
            event.issue = Some(if active.privacy_cancel.is_cancelled() {
                privacy_issue(state, &prepared)
            } else {
                ContextError::Stale
            });
            event.submitted = Some(false);
            let _ = target.emit(event);
            return Ok(());
        }
    };
    event.message_id = assistant.clone();
    event.kind = "started".into();
    if tracks_commit {
        event.submitted = Some(true);
        event.user_message_id = Some(user);
    }
    event.messages = Some(
        state
            .with_db(|db| db.messages(conversation, None))?
            .into_iter()
            .filter(|m| m.turn_id == turn)
            .collect(),
    );
    if target.emit(event.clone()).is_err() {
        cancel.cancel();
    }
    event.messages = None;
    let mut content = String::new();
    let mut last_save = Instant::now();
    let authorization_timer = prepared.remote.as_ref().and_then(|policy| policy.grant.as_ref())
        .map(|grant| {
            let expires = grant.expires_at.saturating_mul(1000);
            let privacy = active.privacy_cancel.clone();
            let stop = cancel.clone();
            tokio::spawn(async move {
                let delay = expires.saturating_sub(chrono::Utc::now().timestamp_millis()).max(0);
                tokio::time::sleep(Duration::from_millis(delay as u64)).await;
                privacy.cancel();
                stop.cancel();
            })
        });
    let result = crate::dispatch::RequestDispatcher::dispatch(
        state,
        &prepared,
        &endpoint,
        agent_model.as_ref(),
        &cancel,
        resolve,
        &mut |part| {
            let part = match part {
                crate::dispatch::DispatchEvent::Ready => {
                    let mut ready = event.clone();
                    ready.kind = "sending".into();
                    ready.network_started = Some(active.network_started.load(Ordering::SeqCst));
                    return target.emit(ready);
                }
                  crate::dispatch::DispatchEvent::ContextReset => {
                      let mut reset = event.clone();
                      reset.kind = "agent_context_reset".into();
                      reset.status = Some("模型上下文已重新开始；Hino 消息记录保留。".into());
                      return target.emit(reset);
                  }
                crate::dispatch::DispatchEvent::Permission(permission) => {
                    let mut waiting = event.clone();
                    waiting.kind = "tool_permission".into();
                    waiting.permission = Some(permission.clone());
                    return target.publish(state, &prepared, &cancel, waiting);
                }
                crate::dispatch::DispatchEvent::Activity(activity) => {
                    let mut progress = event.clone();
                    progress.kind = "activity".into();
                    progress.status = Some(activity.into());
                    return target.publish(state, &prepared, &cancel, progress);
                }
                crate::dispatch::DispatchEvent::Text(text) => text,
            };
            let mut delta = event.clone();
            delta.kind = "delta".into();
            delta.delta = Some(part.to_owned());
            if let Err(error) = target.publish(state, &prepared, &cancel, delta) {
                cancel.cancel();
                return Err(error);
            }
            content.push_str(part);
            if last_save.elapsed() >= Duration::from_millis(500) {
                state.with_db(|db| db.finish(&assistant, &content, "streaming", None))?;
                last_save = Instant::now();
            }
            Ok(())
        },
    )
    .await;
    if let Some(timer) = authorization_timer {
        timer.abort();
    }
    // Final check, save and privacy qualification share the same short DB lock.
    let (private, status, error) = {
        let guard = state.db.lock().map_err(|_| "本地数据库状态不可用。")?;
        let db = guard.as_ref().map_err(Clone::clone)?;
        let private =
            active.privacy_cancel.is_cancelled() || db.validate_context(&prepared).is_err();
        let (status, error) = if private {
            cancel.cancel();
            (
                "stopped".into(),
                Some("隐私状态或资料已变化，回复已取消且不会用于后续上下文。".into()),
            )
        } else if cancel.is_cancelled() {
            ("stopped".into(), None)
        } else {
            match result {
                Ok(status) => (status, None),
                Err(e) => {
                    let error = match agent_model.as_ref().and_then(|model| model.magpie.as_ref()) {
                        Some(_) => crate::magpie_state::agent_error(&e),
                        None => e,
                    };
                    ("error".into(), Some(error))
                },
            }
        };
        if private {
            db.finish_private(&assistant, &content)?;
        } else {
            db.finish(&assistant, &content, &status, error.as_deref())?;
        }
        // End the in-flight lifetime atomically with final persistence. A later
        // privacy mutation applies to history, not a half-finalized request.
        state.release(&request);
        (private, status, error)
    };
    state.cleanup_agent_contexts()?;
    event.kind = if private {
        "privacy_cancelled"
    } else if status == "stopped" {
        "stopped"
    } else if status == "error" {
        "failed"
    } else {
        "finished"
    }
    .into();
    event.status = Some(status);
    event.error = error;
    let network_started = active.network_started.load(Ordering::SeqCst);
    event.network_started = Some(network_started);
    event.submitted = Some(tracks_commit || network_started);
    if private {
        event.issue = Some(privacy_issue(state, &prepared));
    }
    let _ = target.emit(event);
    Ok(())
}

#[cfg(test)]
mod delivery_tests {
    use super::*;
    use std::sync::mpsc;

    fn turn() -> (AppState, Arc<PreparedContext>, CancellationToken) {
        let db = Db::memory().unwrap();
        let conversation = db.new_conversation(None).unwrap();
        let context = Arc::new(crate::context::ContextAssembler::assemble(
            db.context_input(&conversation.id, crate::claude::MODEL, "合成回合").unwrap(),
            None,
        ).unwrap());
        let state = AppState::new(Ok(db));
        let cancel = CancellationToken::new();
        state.begin_submission("synthetic", &conversation.id, cancel.clone()).unwrap();
        state.register_context("synthetic", context.clone()).unwrap();
        (state, context, cancel)
    }

    fn delta(context: &PreparedContext) -> ChatEvent {
        ChatEvent {
            kind: "delta".into(),
            request_id: "synthetic".into(),
            conversation_id: context.conversation.clone(),
            message_id: "synthetic-reply".into(),
            delta: Some("合成片段".into()),
            status: None,
            error: None,
            messages: None,
            notice: None,
            control: None,
            issue: None,
            permission: None,
            submitted: None,
            user_message_id: None,
            network_started: None,
        }
    }

    #[test]
    fn desktop_stream_handoff_obeys_the_database_order_without_waiting_for_cancel() {
        let (state, context, cancel) = turn();
        let (tx, rx) = mpsc::channel();
        let mut sink = ChatEventTarget::Desktop(Channel::new(move |body| {
            tx.send(body.deserialize::<serde_json::Value>().unwrap()).unwrap();
            Ok(())
        }));
        sink.publish(&state, &context, &cancel, delta(&context)).unwrap();
        {
            let guard = state.db.lock().unwrap();
            let store = guard.as_ref().unwrap().memory_store();
            store.begin_privacy(&context.scope, "hold", vec![], true).unwrap();
        }
        assert!(!cancel.is_cancelled());
        assert!(sink.publish(&state, &context, &cancel, delta(&context)).is_err());
        assert_eq!(rx.try_recv().unwrap()["delta"], "合成片段");
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }
}
