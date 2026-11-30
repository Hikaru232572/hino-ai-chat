//! One cancellable background worker. DB operations are synchronous and bounded.
use super::*;
use crate::chat::AppState;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) struct BackgroundActive {
    pub input: ExecutionInput,
    pub cancel: CancellationToken,
}
pub(crate) struct BackgroundState {
    pub active: Mutex<Option<BackgroundActive>>,
    pub last_input: Mutex<Instant>,
    pub stopped: CancellationToken,
    pub session: String,
}
impl BackgroundState {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(None),
            last_input: Mutex::new(Instant::now()),
            stopped: CancellationToken::new(),
            session: crate::models::id(),
        }
    }
}
impl AppState {
    pub fn note_memory_input(&self) {
        if let Ok(mut last) = self.background.last_input.lock() {
            *last = Instant::now();
        }
    }
    pub fn register_memory_work(
        &self,
        input: ExecutionInput,
        cancel: CancellationToken,
    ) -> std::result::Result<(), String> {
        let foreground = self.active.lock().map_err(|_| "foreground")?;
        let mut active = self.background.active.lock().map_err(|_| "background")?;
        if foreground.is_some() || active.is_some() || self.background.stopped.is_cancelled() {
            return Err("foreground_or_shutdown".into());
        }
        *active = Some(BackgroundActive { input, cancel });
        Ok(())
    }
    pub fn begin_memory_work(
        &self,
    ) -> std::result::Result<Option<(ExecutionInput, CancellationToken)>, String> {
        if self.background.stopped.is_cancelled()
            || self
                .background
                .last_input
                .lock()
                .map_err(|_| "input")?
                .elapsed()
                < Duration::from_secs(60)
        {
            return Ok(None);
        }
        let foreground = self.active.lock().map_err(|_| "foreground")?;
        let mut active = self.background.active.lock().map_err(|_| "background")?;
        if foreground.is_some() || active.is_some() {
            return Ok(None);
        }
        // Cannot use with_db while holding active: its post-mutation invalidation takes active.
        let guard = self.db.lock().map_err(|_| "database")?;
        let db = guard.as_ref().map_err(Clone::clone)?;
        let unix = chrono::Utc::now().timestamp();
        db.enqueue_memory_jobs(unix)?;
        if let Some(input) = db.claim_memory_job(&self.background.session, unix)? {
            let cancel = CancellationToken::new();
            *active = Some(BackgroundActive {
                input: input.clone(),
                cancel: cancel.clone(),
            });
            Ok(Some((input, cancel)))
        } else {
            Ok(None)
        }
    }
    pub(crate) fn cancel_memory_work(&self) {
        if let Ok(active) = self.background.active.lock() {
            if let Some(a) = active.as_ref() {
                a.cancel.cancel();
            }
        }
    }
    pub fn shutdown_memory_work(&self) -> std::result::Result<(), String> {
        self.background.stopped.cancel();
        self.cancel_memory_work();
        self.with_db(|db| db.pause_memory_jobs_on_exit())
    }
    pub async fn run_memory_work(&self, input: ExecutionInput, cancel: CancellationToken) {
        let result = async {
            let endpoint = self
                .with_db(|db| db.chat_endpoint(&input.model_entry_id))
                .map_err(|_| ExecutionError::Capability)?;
            let executor = ApiMemoryExecutor {
                state: self,
                endpoint: &endpoint,
            };
            let proposal = executor.execute(&input, &cancel).await?;
            if cancel.is_cancelled() {
                return Err(ExecutionError::Cancelled);
            }
            let (plan, diagnostics) = UpdatePolicy::validate_with_diagnostics(&input, proposal);
            self.with_db(|db| db.record_memory_diagnostics(&input, &diagnostics))
                .map_err(|_| ExecutionError::Stale)?;
            let plan = plan.map_err(|_| ExecutionError::InvalidProposal)?;
            self.with_db(|db| {
                db.organizer_permit(&input, &endpoint)?;
                db.commit_memory_job(&input, plan)
            }).map_err(|e| if e == remote::CONSENT_REQUIRED {
                ExecutionError::ConsentRequired
            } else {
                ExecutionError::Stale
            })?;
            Ok::<_, ExecutionError>(())
        }
        .await;
        if let Err(error) = result {
            let _ = self
                .with_db(|db| db.fail_memory_job(&input, error, chrono::Utc::now().timestamp()));
        }
        if let Ok(mut active) = self.background.active.lock() {
            if active
                .as_ref()
                .is_some_and(|a| a.input.job_id == input.job_id)
            {
                *active = None;
            }
        }
    }
}

pub struct ApiMemoryExecutor<'a> {
    pub state: &'a AppState,
    pub endpoint: &'a crate::models::Endpoint,
}
impl MemoryExecutor for ApiMemoryExecutor<'_> {
    fn execute<'a>(
        &'a self,
        input: &'a ExecutionInput,
        cancel: &'a CancellationToken,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = std::result::Result<MemoryProposal, ExecutionError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(crate::dispatch::RequestDispatcher::dispatch_memory(
            self.state,
            input,
            self.endpoint,
            cancel,
            |url, c| async move { crate::proxy::client_for_url(&url, &c).await },
        ))
    }
}
