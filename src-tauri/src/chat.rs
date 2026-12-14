use crate::{
    attachments::AttachmentSubmission,
    context::PreparedContext,
    db::Db,
    models::*,
};
use std::{
    collections::{HashMap, HashSet},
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
    pub(crate) browser: Arc<crate::browser::BrowserManager>,
    pub(crate) codex: crate::codex_jobs::Runtime,
    pub(crate) tool_permission: Mutex<HashMap<String, crate::tool_permission::Pending>>,
    pub(crate) session_tool_allows: Mutex<HashMap<String, HashSet<String>>>,
    pub db: Arc<Mutex<Result<Db, String>>>,
    pub(crate) operation_plans: Mutex<std::collections::HashMap<String, crate::model_operations::PlanRecord>>,
    pub(crate) media_jobs: crate::media_jobs::MediaJobs,
    pub(crate) media_shutdown: CancellationToken,
    pub(crate) automations: crate::automations::Runtime,
    pub(crate) side_chats: Mutex<HashMap<String, CancellationToken>>,
    pub(crate) realtime: crate::realtime_operations::LiveRealtime,
    pub(crate) native_continuations: crate::interactive_operations::NativeContinuations,
    pub(crate) magpie: crate::magpie_state::MagpieState,
    baishou_recall: Option<Arc<crate::baishou_host::BaiShouHost>>,
    baishou_write: Option<Arc<crate::baishou_host::BaiShouHost>>,
    baishou_lifecycle: Option<crate::baishou_host::commands::ManagedHost>,
    baishou_policy: Arc<std::sync::atomic::AtomicU8>,
    pub(crate) baishou_admin: tokio::sync::Mutex<()>,
    pub(crate) delegation_owner: std::sync::OnceLock<crate::hino_core::delegation::Owner>,
    pub runs: Mutex<HashMap<String, Active>>,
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
    Conversation(String),
}
struct DeleteGuard<'a> {
    state: &'a AppState,
    target: Target,
    blocked_bot: Option<String>,
}
impl Drop for DeleteGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut gate) = self.state.lifecycle.lock() {
            match &self.target {
                Target::Bot(id, _) => {
                    gate.bots.remove(id);
                }
                Target::Conversation(id) => {
                    gate.conversations.remove(id);
                    if let Some(bot) = &self.blocked_bot {
                        gate.bots.remove(bot);
                    }
                }
            }
        }
    }
}
impl AppState {
    pub fn new(database: Result<Db, String>) -> Self {
        Self {
            browser: crate::browser::BrowserManager::unconfigured(),
            codex: crate::codex_jobs::Runtime::default(),
            tool_permission: Mutex::new(HashMap::new()),
            session_tool_allows: Mutex::new(HashMap::new()),
            db: Arc::new(Mutex::new(database)),
            operation_plans: Mutex::new(std::collections::HashMap::new()),
            media_jobs: crate::media_jobs::MediaJobs::default(),
            media_shutdown: CancellationToken::new(),
            side_chats: Default::default(),
            automations: Default::default(),
            realtime: Default::default(),
            native_continuations: Default::default(),
            magpie: crate::magpie_state::MagpieState::default(),
            baishou_recall: None,
            baishou_write: None,
            baishou_lifecycle: None,
            baishou_policy: Default::default(),
            baishou_admin: Default::default(),
            delegation_owner: Default::default(),
            runs: Mutex::new(HashMap::new()),
            lifecycle: Mutex::new(Lifecycle::default()),
        }
    }
    pub(crate) fn with_browser_root(mut self, root: std::path::PathBuf) -> Self {
        self.browser = crate::browser::BrowserManager::new(root, Duration::from_secs(300));
        self
    }
    pub fn with_baishou_recall(mut self, host: Arc<crate::baishou_host::BaiShouHost>) -> Self {
        self.baishou_recall = Some(host);
        self.set_baishou_flags(self.baishou_flags() | crate::baishou_host::settings::RECALL);
        self
    }

    pub fn with_baishou_write(mut self, host: Arc<crate::baishou_host::BaiShouHost>) -> Self {
        self.baishou_write = Some(host);
        self.set_baishou_flags(self.baishou_flags() | crate::baishou_host::settings::WRITE);
        self
    }

    pub(crate) fn baishou_flags(&self) -> u8 {
        self.baishou_policy.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn set_baishou_flags(&self, flags: u8) {
        self.baishou_policy.store(flags, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn baishou_recall_host(&self) -> Option<&Arc<crate::baishou_host::BaiShouHost>> {
        self.baishou_recall.as_ref().filter(|_| self.baishou_flags() & crate::baishou_host::settings::RECALL != 0)
    }

    fn baishou_write_host(&self) -> Option<&Arc<crate::baishou_host::BaiShouHost>> {
        self.baishou_write.as_ref().filter(|_| self.baishou_flags() & crate::baishou_host::settings::WRITE != 0)
    }

    pub async fn replay_baishou_writes(&self) {
        if let Some(host) = self.baishou_write_host() {
            log_baishou_replay(host, &self.db, &self.baishou_policy).await;
        }
    }

    pub async fn drain_baishou_writes(&self) {
        if tokio::time::timeout(Duration::from_secs(5), self.replay_baishou_writes())
            .await.is_err()
        {
            eprintln!("BaiShou pending writes: shutdown budget elapsed; pending items retained");
        }
    }

    pub(crate) fn schedule_baishou_replay(&self) {
        if let Some(host) = self.baishou_write_host().cloned() {
            let db = self.db.clone();
            let policy = self.baishou_policy.clone();
            tokio::spawn(async move { log_baishou_replay(&host, &db, &policy).await });
        }
    }

    pub fn with_baishou_lifecycle(mut self, host: crate::baishou_host::commands::ManagedHost) -> Self {
        self.baishou_lifecycle = Some(host);
        self
    }

    pub fn new_conversation(&self, bot: &str, model: Option<&str>) -> Result<Conversation, String> {
        self.new_conversation_with_agent(bot, model, None, None)
    }

    pub fn new_conversation_with_agent(&self, bot: &str, model: Option<&str>, agent: Option<&str>, session_kind: Option<&str>) -> Result<Conversation, String> {
        let gate = self.lifecycle.lock().map_err(|_| "请求状态不可用。")?;
        if gate.bots.contains(bot) {
            return Err("人物正在删除，请稍候。".into());
        }
        self.with_db(|db| db.new_bot_conversation_with_agent(bot, model, agent, session_kind))
    }

    pub fn set_conversation_agent_model(&self, conv: &str, entry: &str) -> Result<(), String> {
        self.with_model_selection(Some(conv), |db| db.set_conversation_agent_model(conv, entry))
    }

    pub(crate) fn with_model_selection<T>(&self, conversation: Option<&str>, select: impl FnOnce(&Db) -> Result<T, String>) -> Result<T, String> {
        // Serialize against begin_submission. with_db rechecks active runs, so
        // release the runs lock before entering it.
        let _gate = self.lifecycle.lock().map_err(|_| "请求状态不可用。")?;
        if let Some(id) = conversation {
            if self.runs.lock().map_err(|_| "请求状态不可用。")?.contains_key(id) {
                return Err("当前对话正在生成，请先停止。".into());
            }
        }
        self.with_db(select)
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
    pub fn active_runs(&self) -> Vec<Active> {
        self.runs
            .lock()
            .map(|runs| runs.values().cloned().collect())
            .unwrap_or_default()
    }
    pub fn active_run(&self, conversation_id: &str) -> Option<Active> {
        self.runs
            .lock()
            .ok()
            .and_then(|runs| runs.get(conversation_id).cloned())
    }
    pub fn active_run_by_request(&self, request_id: &str) -> Option<Active> {
        self.runs
            .lock()
            .ok()
            .and_then(|runs| runs.values().find(|a| a.request_id == request_id).cloned())
    }
    pub fn has_active_runs(&self) -> bool {
        self.runs.lock().map(|runs| !runs.is_empty()).unwrap_or(false)
    }
    pub fn is_conversation_active(&self, conversation_id: &str) -> bool {
        self.runs
            .lock()
            .map(|runs| runs.contains_key(conversation_id))
            .unwrap_or(false)
    }
    pub fn cancel_all(&self) {
        if let Ok(runs) = self.runs.lock() {
            for run in runs.values() {
                run.cancel.cancel();
            }
        }
    }
    pub(crate) fn remember_session_tool_allow(&self, conversation_id: &str, rule: &str) {
        if let Ok(mut allows) = self.session_tool_allows.lock() {
            allows
                .entry(conversation_id.to_owned())
                .or_default()
                .insert(rule.to_owned());
        }
    }
    pub(crate) fn is_session_tool_allowed(&self, conversation_id: &str, rule: &str) -> bool {
        self.session_tool_allows
            .lock()
            .ok()
            .and_then(|allows| allows.get(conversation_id).map(|set| set.contains(rule)))
            .unwrap_or(false)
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
        let mut runs = self.runs.lock().map_err(|_| "请求状态不可用。")?;
        if runs.contains_key(conv) {
            return Err("当前对话正在生成，请先停止。".into());
        }
        runs.insert(
            conv.into(),
            Active {
                permission_mode: Default::default(),
                request_id: request.into(),
                conversation_id: conv.into(),
                bot_id: bot,
                cancel,
                privacy_cancel: CancellationToken::new(),
                prepared: None,
                network_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            },
        );
        Ok(())
    }
    pub fn register_context(&self, request: &str, p: Arc<PreparedContext>) -> Result<(), String> {
        let mut runs = self.runs.lock().map_err(|_| "请求状态不可用。")?;
        let a = runs
            .values_mut()
            .find(|a| a.request_id == request)
            .ok_or("请求已结束。")?;
        a.prepared = Some(p);
        Ok(())
    }
    pub fn release(&self, request: &str) {
        if let Ok(mut pending) = self.tool_permission.lock() {
            pending.retain(|_, p| p.request_id != request);
        }
        if let Ok(mut runs) = self.runs.lock() {
            runs.retain(|_, a| a.request_id != request);
        }
    }
    pub async fn remove_bot(&self, bot: String, expected: i64) -> Result<(), String> {
        self.delete(Target::Bot(bot, expected)).await
    }
    pub async fn remove_conversation(&self, conv: String) -> Result<(), String> {
        self.delete(Target::Conversation(conv)).await
    }
    async fn delete(&self, target: Target) -> Result<(), String> {
        let bot_id = if self.baishou_lifecycle.is_some() {
            let bot = self.with_db(|db| match &target {
                Target::Bot(id, _) => Ok(db.bots()?.into_iter().find(|bot| bot.id == *id).map(|bot| bot.id)),
                Target::Conversation(id) => db.find_conversation_bot(id),
            })?;
            let Some(bot) = bot else { return Ok(()) };
            match &target {
                Target::Conversation(id) if !self.with_db(|db| db.conversation_allows_baishou(id))? => None,
                // Child profiles may still have manually stored or legacy memories.
                Target::Bot(_, _) | Target::Conversation(_) => Some(bot),
            }
        } else {
            None
        };
        let matches = |a: &Active| match &target {
            Target::Bot(id, _) => a.bot_id == *id,
            Target::Conversation(id) => {
                // A turn in another conversation of this Bot might already hold
                // a recalled reference from the source about to be withdrawn.
                if self.baishou_recall_host().is_some() && bot_id.as_deref() == Some(a.bot_id.as_str()) {
                    return true;
                }
                a.conversation_id == *id
            }
        };
        let mut blocked_bot = None;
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
                Target::Conversation(id) => {
                    let bot = self.with_db(|db| db.conversation_bot(id))?;
                    if gate.bots.contains(&bot) || !gate.conversations.insert(id.clone()) {
                        return Err("对话或人物正在删除。".into());
                    }
                    if self.baishou_recall_host().is_some() && bot_id.is_some() {
                        gate.bots.insert(bot.clone());
                        blocked_bot = Some(bot);
                    }
                }
            }
            for a in self
                .runs
                .lock()
                .map_err(|_| "请求状态不可用。")?
                .values()
                .filter(|a| matches(a))
            {
                a.cancel.cancel();
            }
        }
        let _guard = DeleteGuard {
            state: self,
            target: target.clone(),
            blocked_bot,
        };
        for _ in 0..100 {
            if !self
                .runs
                .lock()
                .map_err(|_| "请求状态不可用。")?
                .values()
                .any(&matches)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if self
            .runs
            .lock()
            .map_err(|_| "请求状态不可用。")?
            .values()
            .any(matches)
        {
            return Err("正在停止生成，请稍后重试删除。".into());
        }
        let _baishou_admin = if bot_id.is_some() {
            Some(self.baishou_admin.lock().await)
        } else {
            None
        };
        let _baishou_gate = if let Some((host, bot_id)) = self.baishou_lifecycle.as_ref().zip(bot_id.as_deref()) {
            let revoke_error = |error: &crate::baishou_host::HostError| {
                format!("BaiShou 记忆撤回未完成（{}）。请重试删除。", error.code)
            };
            let host = host.as_ref().map_err(revoke_error)?;
            let permit = host.lock_bot(bot_id).await;
            let conversation = match &target {
                Target::Bot(id, count) => {
                    if self.with_db(|db| db.bot_conversation_count(id))? != *count {
                        return Err("人物的对话数量已变化，请重新确认删除。".into());
                    }
                    None
                }
                Target::Conversation(id) => {
                    if self.with_db(|db| db.find_conversation_bot(id))?.is_none() {
                        return Ok(());
                    }
                    Some(id.as_str())
                }
            };
            let temporary_service = self.baishou_flags() == 0 && host.health().await.0 != "ready";
            host.revoke(bot_id, conversation).await.map_err(|error| revoke_error(&error))?;
            host.discard_pending_source(bot_id, conversation)
                .map_err(|error| revoke_error(&error))?;
            if temporary_service {
                if let Err(error) = host.pause().await {
                    eprintln!("BaiShou pause after revocation: {}", error.code);
                }
            }
            Some(permit)
        } else {
            None
        };
        let _gate = self.lifecycle.lock().map_err(|_| "请求状态不可用。")?;
        match &target {
            Target::Bot(id, count) => self.with_db(|db| db.delete_bot(id, *count)),
            Target::Conversation(id) => {
                if let Ok(mut allows) = self.session_tool_allows.lock() {
                    allows.remove(id);
                }
                self.with_db(|db| db.delete_conversation(id))
            }
        }
    }
    pub fn with_db<T>(&self, f: impl FnOnce(&Db) -> Result<T, String>) -> Result<T, String> {
        let result = {
            let db = self.db.lock().map_err(|_| "本地数据库状态不可用。")?;
            f(db.as_ref().map_err(Clone::clone)?)
        };
        // Run after releasing the DB mutex. All app mutations use this boundary.
        let active_list: Vec<Active> = self
            .runs
            .lock()
            .map_err(|_| "请求状态不可用。")?
            .values()
            .cloned()
            .collect();
        for a in &active_list {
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
        let idle = self.runs.lock().map_err(|_| "请求状态不可用。")?.is_empty();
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
        let runs = self.runs.lock().map_err(|_| "请求状态不可用。")?;
        for a in runs.values() {
            if a.request_id == id || a.conversation_id == id {
                a.cancel.cancel();
            }
        }
        Ok(())
    }
}

async fn log_baishou_replay(
    host: &crate::baishou_host::BaiShouHost, db: &Mutex<Result<Db, String>>,
    policy: &std::sync::atomic::AtomicU8,
) {
    if let Err(error) = host.replay_pending_writes(db, || {
        policy.load(std::sync::atomic::Ordering::Acquire) & crate::baishou_host::settings::WRITE != 0
    }).await {
        eprintln!("BaiShou pending writes deferred: {}", error.code);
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

pub async fn send(
    state: &AppState,
    conversation_id: String,
    model_entry_id: String,
    text: String,
    compatibility_binding: Option<String>,
    permission_mode: crate::tool_permission::AgentPermissionMode,
    channel: Channel<ChatEvent>,
) -> Result<(), String> {
    send_with_attachments(
        state, conversation_id, model_entry_id, text, compatibility_binding,
        permission_mode, AttachmentSubmission::default(), false, channel,
    ).await
}

pub(crate) async fn send_with_attachments(
    state: &AppState,
    conversation_id: String,
    _model_entry_id: String,
    text: String,
    compatibility_binding: Option<String>,
    permission_mode: crate::tool_permission::AgentPermissionMode,
    submission: AttachmentSubmission,
    legacy_attachment_agent: bool,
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
        legacy_attachment_agent,
        CancellationToken::new(),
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
        Default::default(), Default::default(), false, CancellationToken::new(), &mut ChatEventTarget::Callback(emit), resolve,
    ).await
}

pub(crate) async fn send_automation_events(
    state: &AppState, conversation: &str, text: &str, cancel: CancellationToken,
    emit: &mut (dyn FnMut(ChatEvent) -> Result<(), String> + Send),
) -> Result<(), String> {
    send_events_with_permissions(
        state, conversation, crate::claude::MODEL, text, None,
        crate::tool_permission::AgentPermissionMode::RequestApproval,
        AttachmentSubmission::default(), false, cancel, &mut ChatEventTarget::Callback(emit),
        |url, cancel| async move { crate::proxy::client_for_url(&url, &cancel).await },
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
    legacy_attachment_agent: bool,
    cancel: CancellationToken,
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
    state.begin_submission(&request, conversation, cancel.clone())?;
    let _guard = ActiveGuard {
        state,
        id: request.clone(),
    };
    state
        .runs
        .lock()
        .map_err(|_| "请求状态不可用。")?
        .get_mut(conversation)
        .ok_or("请求已结束。")?
        .permission_mode = permission_mode;
    let mut event = ChatEvent {
        permission: None,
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
        seq: None,
        block: None,
        artifact: None,
        run_id: None,
        usage: None,
    };
    if target.emit(event.clone()).is_err() {
        cancel.cancel();
    }
    // Give stop_generation an opportunity before and after CPU-only preparation.
    tokio::task::yield_now().await;
    let hino_core = state.with_db(|db| {
        if !db.is_hino_core_chat(model, Some(conversation))? {
            return Ok(false);
        }
        let has_attachments = !submission.ids.is_empty()
            || (legacy_attachment_agent && db.conversation_has_attachment_sources(conversation)?);
        Ok(!(legacy_attachment_agent && has_attachments))
    })?;
    let agent_model = if model == crate::claude::MODEL && !cancel.is_cancelled() {
        let check = async {
            let selected = state.with_db(|db| {
                if hino_core {
                    let selected = db.resolve_hino_core_model(conversation)?;
                    let files = db.submission_attachments(conversation, "hino", &submission)?;
                    if files.iter().any(|file| !matches!(file.media_type.as_str(), "image/jpeg" | "image/png" | "image/gif" | "image/webp")) {
                        return Err("Hino 伴侣模型只接收图片附件。请用 Agent 处理此文件。".into());
                    }
                    if !files.is_empty() && !selected.profile.capabilities.vision {
                        return Err("Hino 伴侣模型未开启视觉能力。请选用支持视觉的模型，或用 Agent 处理图片。".into());
                    }
                    return Ok(selected);
                }
                let selected = db.conversation_agent_model(conversation)?;
                // Pin an inherited selection at first use so a default change cannot
                // retarget a legacy conversation while this turn is running.
                if !db.is_hino_core_chat(model, Some(conversation))? {
                    db.conn.execute(
                        "UPDATE conversations SET agent_model_id=? WHERE id=? AND agent_model_id IS NULL",
                        rusqlite::params![selected.entry_id, conversation],
                    ).map_err(|error| format!("无法绑定本轮模型：{error}"))?;
                }
                Ok(selected)
            })?;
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
    let prepared = if cancel.is_cancelled() {
        Err(ContextError::Cancelled)
    } else {
        {
            let guard = state.db.lock().map_err(|_| "本地数据库状态不可用。")?;
            let db = guard.as_ref().map_err(Clone::clone)?;
            let route_matches = if let Some(selected) = &agent_model {
                let active = if hino_core { db.resolve_hino_core_model(conversation) }
                    else { db.conversation_agent_model(conversation) }?;
                selected.matches(&active)
            } else {
                true
            };
            if !route_matches {
                Err(ContextError::Stale)
            } else {
                db.prepare_remote_submission_for(conversation, model, text, compatibility_binding, submission, hino_core)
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
        .active_run(conversation)
        .filter(|a| a.request_id == request)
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
    let label = if hino_core {
        agent_model.as_ref().ok_or("缺少 Hino 伴侣模型。")?.name.clone()
    } else { agent_model.as_ref()
        .filter(|model| model.magpie.is_some())
        .map(|model| format!("Magpie · {}", model.name))
        .unwrap_or_else(|| endpoint.label.clone()) };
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
    event.run_id = Some(request.clone());
    let engine_name = if hino_core {
        "hino_core"
    } else if model == crate::claude::MODEL {
        "claude_sdk"
    } else {
        "http"
    };
    state.with_db(|db| {
        db.create_agent_run(
            &request,
            conversation,
            prepared.scope.id(),
            &assistant,
            engine_name,
            &label,
        )
    })?;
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
    let recall = async {
        if !state.with_db(|db| db.conversation_allows_baishou(conversation))? {
            return Ok(None);
        }
        let Some(host) = state.baishou_recall_host() else { return Ok(None) };
        let mut source_error = None;
        let block = tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            block = host.recall(prepared.scope.id(), text, |source, message| {
                match state.db.lock().map_err(|e| e.to_string()).and_then(|guard| {
                    guard.as_ref().map_err(Clone::clone)?.baishou_source_allowed(prepared.scope.id(), source, message)
                }) {
                    Ok(allowed) => allowed,
                    Err(error) => { source_error = Some(error); false }
                }
            }) => block,
        };
        if let Some(error) = source_error { return Err(error); }
        let enabled = state.baishou_recall_host().is_some()
            && state.with_db(|db| db.conversation_allows_baishou(conversation))?;
        Ok(block.filter(|_| enabled).map(|content| WireMessage {
            role: "user".into(), content,
        }))
    }.await;
    let mut echo_seq: u64 = 0;
    let result = match recall {
        Err(error) => Err(error),
        Ok(reference) => crate::dispatch::RequestDispatcher::dispatch(
        state,
        &prepared,
        &endpoint,
        agent_model.as_ref(),
        &cancel,
        reference.as_ref(),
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
                crate::dispatch::DispatchEvent::AgentConclusion(conclusion) => {
                    let mut result = event.clone();
                    result.kind = "agent_conclusion".into();
                    result.delta = Some(conclusion.into());
                    return target.publish(state, &prepared, &cancel, result);
                }
                crate::dispatch::DispatchEvent::Activity(activity) => {
                    let mut progress = event.clone();
                    progress.kind = "activity".into();
                    progress.status = Some(activity.into());
                    return target.publish(state, &prepared, &cancel, progress);
                }
                crate::dispatch::DispatchEvent::BlockUpsert(block) => {
                    let mut blk = event.clone();
                    blk.kind = "block_upsert".into();
                    blk.block = Some(block.clone());
                    return target.publish(state, &prepared, &cancel, blk);
                }
                crate::dispatch::DispatchEvent::ArtifactCreated(artifact) => {
                    let mut art = event.clone();
                    art.kind = "artifact_created".into();
                    art.artifact = Some(artifact.clone());
                    return target.publish(state, &prepared, &cancel, art);
                }
                crate::dispatch::DispatchEvent::Usage(usage) => {
                    let _ = state.with_db(|db| {
                        db.save_conversation_usage(&prepared.conversation, usage)
                    });
                    let mut u = event.clone();
                    u.kind = "usage".into();
                    u.usage = Some(usage.clone());
                    return target.publish(state, &prepared, &cancel, u);
                }
                crate::dispatch::DispatchEvent::Text(text) => text,
            };
            let mut delta = event.clone();
            delta.kind = "delta".into();
            delta.delta = Some(part.to_owned());
            echo_seq += 1;
            delta.seq = Some(echo_seq);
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
    .await,
    };
    if let Some(timer) = authorization_timer {
        timer.abort();
    }
    // Final check, save and privacy qualification share the same short DB lock.
    let mut queued = false;
    let (private, status, error) = {
        let mut runs = state.runs.lock().map_err(|_| "请求状态不可用。")?;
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
            if status == "complete" && error.is_none()
                && db.conversation_allows_baishou(conversation)?
                && !db.message_has_attachment_sources(&assistant)?
                && !db.conn.query_row("SELECT EXISTS(SELECT 1 FROM message_ai_state
                    WHERE message_id=? AND (ai_allowed=0 OR evidence_allowed=0))",
                    [&assistant], |row| row.get::<_, bool>(0)).map_err(|e| e.to_string())?
            {
                if let Some(host) = state.baishou_write_host() {
                    use crate::baishou_host::pending_writes::PendingWrite;
                    // Persist the intent before making completion visible. A
                    // crash between the two writes leaves an ineligible task.
                    let item = PendingWrite::new(prepared.scope.id(), conversation, &assistant);
                    match host.enqueue_write(item) {
                        Ok(added) => queued = added,
                        Err(error) => {
                            let error = format!("BaiShou {}: {}", error.code, error.message);
                            db.finish(&assistant, &content, "error", Some(&error))?;
                            db.finish_agent_run(&request, "error", Some(&error), None, None)?;
                            return Err(error);
                        }
                    }
                }
            }
            db.finish(&assistant, &content, &status, error.as_deref())?;
        }
        db.finish_agent_run(&request, &status, error.as_deref(), None, None)?;
        // End the in-flight lifetime atomically with final persistence. A later
        // privacy mutation applies to history, not a half-finalized request.
        runs.retain(|_, active| active.request_id != request);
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
    if queued {
        state.schedule_baishou_replay();
    }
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
            issue: None,
            permission: None,
            submitted: None,
            user_message_id: None,
            network_started: None,
            seq: None,
            block: None,
            artifact: None,
            run_id: None,
            usage: None,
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
