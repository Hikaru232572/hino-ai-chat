//! Durable media actions. A unique local plan claim precedes the first POST.
//! Only a persisted remote task ID and its original authorization can be polled.
use crate::{
    chat::AppState,
    db::Db,
    media_gateway::{ImageResponse, MediaEndpoint, MediaOutput, VideoProgress},
    model_operations::{MediaBinding, OperationApproval},
    models::{id, now},
};
use futures_util::{stream, StreamExt};
use serde::Serialize;
use std::{
    collections::HashMap,
    future::{poll_fn, Future},
    io::Write,
    path::PathBuf,
    sync::Mutex,
    task::Poll,
    time::Duration,
};
use tokio_util::sync::CancellationToken;

pub const IMAGE_GENERATION: &str = "image.generate";
pub const IMAGE_EDIT: &str = "image.edit";
pub const VIDEO_GENERATE: &str = "video.generate";
const POLL_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaJobStatus {
    Prepared,
    Submitting,
    Accepted,
    Queued,
    Running,
    Ready,
    Downloading,
    Committed,
    Failed,
    Cancelled,
    SubmissionUnknown,
    StoppedLocally,
    CancelledUpstream,
    Expired,
    Revoked,
}

impl MediaJobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::Submitting => "submitting",
            Self::Accepted => "accepted",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Ready => "ready",
            Self::Downloading => "downloading",
            Self::Committed => "committed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::SubmissionUnknown => "submission_unknown",
            Self::StoppedLocally => "stopped_locally",
            Self::CancelledUpstream => "cancelled_upstream",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
        }
    }

    pub(crate) fn from_db(value: &str) -> Self {
        match value {
            "prepared" => Self::Prepared,
            "submitting" => Self::Submitting,
            "accepted" => Self::Accepted,
            "queued" => Self::Queued,
            "running" => Self::Running,
            "ready" => Self::Ready,
            "downloading" => Self::Downloading,
            "committed" => Self::Committed,
            "cancelled" => Self::Cancelled,
            "submission_unknown" => Self::SubmissionUnknown,
            "stopped_locally" => Self::StoppedLocally,
            "cancelled_upstream" => Self::CancelledUpstream,
            "expired" => Self::Expired,
            "revoked" => Self::Revoked,
            _ => Self::Failed,
        }
    }

    fn recoverable(self) -> bool {
        matches!(
            self,
            Self::Accepted | Self::Queued | Self::Running | Self::Ready | Self::Downloading
        )
    }

    pub fn terminal(self) -> bool {
        !matches!(self, Self::Prepared | Self::Submitting) && !self.recoverable()
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaJob {
    pub id: String,
    pub bot_id: String,
    pub conversation_id: String,
    pub message_id: Option<String>,
    pub operation_id: String,
    pub plan_id: String,
    pub model_ref: String,
    pub status: MediaJobStatus,
    pub remote_task_id: Option<String>,
    pub asset_paths: Vec<String>,
    pub output_path: Option<String>,
    pub retry_count: u32,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub approved_at_millis: i64,
}

pub struct MediaJobRequest {
    pub plan_id: String,
    pub approval: OperationApproval,
}

pub(crate) struct StoredMediaJob {
    pub(crate) job: MediaJob,
    pub(crate) binding: Option<MediaBinding>,
}

#[derive(Default)]
pub(crate) struct MediaJobs {
    active: Mutex<HashMap<String, CancellationToken>>,
}

struct ActiveMediaIo<'a> {
    state: &'a MediaJobs,
    job_id: String,
    cancel: CancellationToken,
}

impl MediaJobs {
    fn try_start(&self, job_id: &str) -> Result<Option<ActiveMediaIo<'_>>, String> {
        use std::collections::hash_map::Entry;
        let mut active = self.active.lock().map_err(|_| "媒体任务状态不可用。")?;
        match active.entry(job_id.to_string()) {
            Entry::Occupied(_) => Ok(None),
            Entry::Vacant(entry) => {
                let cancel = CancellationToken::new();
                entry.insert(cancel.clone());
                Ok(Some(ActiveMediaIo {
                    state: self,
                    job_id: job_id.to_string(),
                    cancel,
                }))
            }
        }
    }

    fn stop(&self, job_id: &str) -> Result<(), String> {
        let active = self.active.lock().map_err(|_| "媒体任务状态不可用。")?;
        if let Some(cancel) = active.get(job_id) {
            cancel.cancel();
        }
        Ok(())
    }
}

impl Drop for ActiveMediaIo<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.state.active.lock() {
            active.remove(&self.job_id);
        }
    }
}

struct GuardFailure {
    message: String,
    entered_transport: bool,
}

impl AppState {
    pub async fn submit_media_job(&self, request: MediaJobRequest) -> Result<MediaJob, String> {
        self.submit_media_job_cancellable(request, None, &CancellationToken::new())
            .await
    }

    pub(crate) async fn submit_media_job_cancellable(
        &self,
        request: MediaJobRequest,
        message_id: Option<&str>,
        external_cancel: &CancellationToken,
    ) -> Result<MediaJob, String> {
        let record = self.approved_media_plan(&request.plan_id, &request.approval)?;
        let plan = &record.plan;
        let binding = &record.binding;
        let conversation = record.conversation_id();
        let job_id = id();
        let io = self
            .media_jobs
            .try_start(&job_id)?
            .ok_or("媒体任务已在提交。")?;
        let claimed = self.with_media_db(|db| {
            if let Some(existing) = db.media_job_for_plan(&plan.plan_id)? {
                return Ok((existing, None));
            }
            if external_cancel.is_cancelled() {
                return Err("媒体提交已取消。".into());
            }
            let config = binding.authorize(db, conversation, &plan.operation_id, &plan.model_id)?;
            let input = binding.load_input(db, conversation)?;
            let endpoint =
                MediaEndpoint::new(&binding.recipient, config.agent_key(&binding.recipient)?)?;
            let stamp = now();
            let job = MediaJob {
                id: job_id,
                bot_id: db.conversation_bot(conversation)?,
                conversation_id: conversation.to_string(),
                message_id: message_id.map(str::to_owned),
                operation_id: plan.operation_id.clone(),
                plan_id: plan.plan_id.clone(),
                model_ref: plan.model_id.clone(),
                status: MediaJobStatus::Submitting,
                remote_task_id: None,
                asset_paths: plan
                    .approved_assets
                    .iter()
                    .map(|asset| asset.asset_id.clone())
                    .collect(),
                output_path: None,
                retry_count: 0,
                error: None,
                created_at: stamp.clone(),
                updated_at: stamp,
                approved_at_millis: request.approval.confirmed_at_millis,
            };
            let payload = serde_json::to_string(&(plan, binding))
                .map_err(|_| "无法记录媒体任务请求摘要。")?;
            let (job, claimed) =
                db.claim_media_job(&job, binding, &crate::memory::content_digest(&payload))?;
            Ok((job, claimed.then_some((endpoint, input))))
        })?;
        let (job, Some((endpoint, input))) = claimed else {
            return Ok(claimed.0);
        };
        let cancel = (&io.cancel, external_cancel);
        if job.operation_id == VIDEO_GENERATE {
            let response = self
                .media_io(
                    &job,
                    binding,
                    cancel,
                    endpoint.submit_video(&plan.model_id, &plan.prompt, input),
                )
                .await;
            return match response {
                Ok(Ok(task_id)) => {
                    self.transition_media(&job, MediaJobStatus::Accepted, Some(&task_id), None)
                }
                Ok(Err(error)) => self.fail_submission(&job, error.unknown, &error.message),
                Err(error) => self.fail_submission_guard(&job, error),
            };
        }

        let response = self
            .media_io(
                &job,
                binding,
                cancel,
                endpoint.submit_image(&plan.model_id, &plan.prompt, input),
            )
            .await;
        let output = match response {
            Ok(Ok(ImageResponse::Inline(output))) => output,
            Ok(Ok(ImageResponse::Url(url))) => {
                match self
                    .media_io(&job, binding, cancel, endpoint.download(url, false))
                    .await
                {
                    Ok(Ok(output)) => output,
                    Ok(Err(error)) => {
                        return self.transition_media(
                            &job,
                            MediaJobStatus::Failed,
                            None,
                            Some(&error),
                        )
                    }
                    Err(error) => {
                        return self.transition_media(
                            &job,
                            MediaJobStatus::Revoked,
                            None,
                            Some(&error.message),
                        )
                    }
                }
            }
            Ok(Err(error)) => return self.fail_submission(&job, error.unknown, &error.message),
            Err(error) => return self.fail_submission_guard(&job, error),
        };
        self.publish_media_output(&job, binding, cancel, output)
    }

    fn fail_submission(
        &self,
        job: &MediaJob,
        unknown: bool,
        error: &str,
    ) -> Result<MediaJob, String> {
        if unknown {
            let message = format!("{error} 远端是否受理尚不明确，未重复提交。");
            self.transition_media(job, MediaJobStatus::SubmissionUnknown, None, Some(&message))
        } else {
            self.transition_media(job, MediaJobStatus::Failed, None, Some(error))
        }
    }

    fn fail_submission_guard(
        &self,
        job: &MediaJob,
        error: GuardFailure,
    ) -> Result<MediaJob, String> {
        if error.entered_transport {
            self.fail_submission(job, true, &error.message)
        } else {
            self.transition_media(job, MediaJobStatus::Revoked, None, Some(&error.message))
        }
    }

    fn with_media_db<T>(&self, f: impl FnOnce(&Db) -> Result<T, String>) -> Result<T, String> {
        let guard = self.db.lock().map_err(|_| "本地数据库状态不可用。")?;
        f(guard.as_ref().map_err(Clone::clone)?)
    }

    /// Check the frozen binding and current DB state while handing the
    /// transport future bytes. Revocation and status transitions use this
    /// same DB mutex. A started remote submission can still be ambiguous.
    async fn media_io<T>(
        &self,
        job: &MediaJob,
        binding: &MediaBinding,
        cancel: (&CancellationToken, &CancellationToken),
        request: impl Future<Output = T>,
    ) -> Result<T, GuardFailure> {
        tokio::pin!(request);
        let mut entered_transport = false;
        let guarded = poll_fn(|cx| {
            let checked = self.with_media_db(|db| {
                if cancel.0.is_cancelled()
                    || cancel.1.is_cancelled()
                    || db.media_job(&job.id)?.status != job.status
                {
                    return Err("媒体任务已停止。".into());
                }
                binding.authorize(db, &job.conversation_id, &job.operation_id, &job.model_ref)?;
                entered_transport = true;
                Ok(request.as_mut().poll(cx))
            });
            match checked {
                Ok(Poll::Ready(value)) => Poll::Ready(Ok(value)),
                Ok(Poll::Pending) => Poll::Pending,
                Err(error) => Poll::Ready(Err(error)),
            }
        });
        // The two tokens cover the durable local stop and any SDK turn stop.
        let result = tokio::select! {
            biased;
            _ = cancel.0.cancelled() => Err("媒体任务已停止。".into()),
            _ = cancel.1.cancelled() => Err("媒体请求已取消。".into()),
            result = guarded => result,
        };
        result.map_err(|message| GuardFailure {
            message,
            entered_transport,
        })
    }

    fn transition_media(
        &self,
        job: &MediaJob,
        status: MediaJobStatus,
        remote_id: Option<&str>,
        error: Option<&str>,
    ) -> Result<MediaJob, String> {
        self.with_media_db(|db| {
            db.transition_media_job(job, status, remote_id, None, error)?;
            db.media_job(&job.id)
        })
    }

    fn publish_media_output(
        &self,
        job: &MediaJob,
        binding: &MediaBinding,
        cancel: (&CancellationToken, &CancellationToken),
        output: MediaOutput,
    ) -> Result<MediaJob, String> {
        let dir = self.with_media_db(Db::media_output_dir)?;
        let mut temp = tempfile::Builder::new()
            .prefix(".media-")
            .tempfile_in(&dir)
            .map_err(|_| "无法准备媒体产物存储。")?;
        temp.write_all(&output.bytes)
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|_| "无法完整保存媒体产物。")?;
        let filename = format!("{}.{}", job.id, output.format.extension());
        let path = dir.join(&filename);
        self.with_media_db(|db| {
            let current = db.media_job(&job.id)?;
            if current.status != job.status {
                return Ok(current);
            }
            if cancel.0.is_cancelled() || cancel.1.is_cancelled() {
                db.transition_media_job(
                    job,
                    MediaJobStatus::StoppedLocally,
                    None,
                    None,
                    Some("已停止保存媒体产物。"),
                )?;
                return db.media_job(&job.id);
            }
            if let Err(error) =
                binding.authorize(db, &job.conversation_id, &job.operation_id, &job.model_ref)
            {
                db.transition_media_job(job, MediaJobStatus::Revoked, None, None, Some(&error))?;
                return db.media_job(&job.id);
            }
            temp.persist(&path).map_err(|_| "无法完成媒体产物保存。")?;
            let committed = db.transition_media_job(
                job,
                MediaJobStatus::Committed,
                None,
                Some(&filename),
                None,
            );
            if !matches!(committed, Ok(true)) {
                let _ = std::fs::remove_file(&path);
                committed?;
            } else {
                let (kind, mime_type, _) = crate::artifacts::classify_file(&path);
                let title = match job.operation_id.as_str() {
                    VIDEO_GENERATE => format!("生成视频 · {}", filename),
                    IMAGE_EDIT => format!("编辑图片 · {}", filename),
                    _ => format!("生成图片 · {}", filename),
                };
                if let Ok(artifact) = db.register_artifact(
                    &job.conversation_id,
                    &job.bot_id,
                    None,
                    job.message_id.as_deref(),
                    kind,
                    &title,
                    mime_type,
                    output.bytes.len() as u64,
                    &filename,
                    "media",
                ) {
                    if let Some(message_id) = job.message_id.as_deref() {
                        if let Ok(seq) = db.next_block_seq(message_id) {
                            let stamp = now();
                            let block = crate::models::MessageBlock {
                                id: id(),
                                message_id: message_id.to_owned(),
                                run_id: None,
                                seq,
                                kind: "artifact_ref".into(),
                                status: "done".into(),
                                payload: serde_json::json!({
                                    "artifactId": artifact.id,
                                    "kind": artifact.kind,
                                    "title": artifact.title,
                                    "mimeType": artifact.mime_type,
                                    "byteSize": artifact.byte_size,
                                    "mediaJobId": job.id,
                                }),
                                created_at: stamp.clone(),
                                updated_at: stamp,
                            };
                            let _ = db.upsert_message_block(&block);
                        }
                    }
                }
            }
            db.media_job(&job.id)
        })
    }

    pub fn get_media_job(&self, job_id: &str) -> Result<MediaJob, String> {
        self.with_media_db(|db| db.media_job(job_id))
    }

    pub fn list_media_jobs(&self, conversation_id: &str) -> Result<Vec<MediaJob>, String> {
        self.with_media_db(|db| {
            db.conversation_bot(conversation_id)?;
            let mut jobs = db.media_jobs_for_conversation(conversation_id)?;
            for job in jobs
                .iter_mut()
                .filter(|job| job.status == MediaJobStatus::Committed)
            {
                let stored = db.stored_media_job(&job.id)?;
                if Self::authorize_media_output(db, &stored).is_err() {
                    job.status = MediaJobStatus::Revoked;
                    job.output_path = None;
                    job.error = Some("媒体产物的来源附件已不可使用。".into());
                }
            }
            Ok(jobs)
        })
    }

    fn authorize_media_output(db: &Db, stored: &StoredMediaJob) -> Result<(), String> {
        db.conversation_bot(&stored.job.conversation_id)?;
        if let Some(binding) = &stored.binding {
            binding.authorize_assets(db, &stored.job.conversation_id)?;
        } else {
            for asset in &stored.job.asset_paths {
                db.attachment_for_ai(&stored.job.conversation_id, asset)?;
            }
        }
        Ok(())
    }

    pub fn media_output_path(
        &self,
        conversation_id: &str,
        job_id: &str,
    ) -> Result<PathBuf, String> {
        self.with_media_db(|db| {
            let stored = db.stored_media_job(job_id)?;
            let job = &stored.job;
            if job.conversation_id != conversation_id || job.status != MediaJobStatus::Committed {
                return Err("该媒体产物不属于此会话或尚未完成。".into());
            }
            Self::authorize_media_output(db, &stored)?;
            let output = job
                .output_path
                .as_deref()
                .filter(|value| {
                    ["png", "jpg", "webp", "mp4"]
                        .iter()
                        .any(|ext| *value == format!("{job_id}.{ext}"))
                })
                .ok_or("媒体产物文件名无效。")?;
            let path = db.media_output_dir()?.join(output);
            if !std::fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
                return Err("媒体产物文件不存在或已被清理。".into());
            }
            Ok(path)
        })
    }

    pub async fn poll_media_job(&self, job_id: &str) -> Result<MediaJob, String> {
        self.poll_media_job_cancellable(job_id, &CancellationToken::new())
            .await
    }

    async fn poll_media_job_cancellable(
        &self,
        job_id: &str,
        external_cancel: &CancellationToken,
    ) -> Result<MediaJob, String> {
        let stored = self.with_media_db(|db| db.stored_media_job(job_id))?;
        let job = stored.job;
        if job.operation_id != VIDEO_GENERATE || !job.status.recoverable() {
            return Ok(job);
        }
        let Some(io) = self.media_jobs.try_start(job_id)? else {
            return Ok(job);
        };
        let Some((binding, task_id)) = stored.binding.as_ref().zip(job.remote_task_id.as_deref())
        else {
            return self.transition_media(
                &job,
                MediaJobStatus::StoppedLocally,
                None,
                Some("视频任务缺少原接收方授权或远端任务 ID。"),
            );
        };
        let endpoint = self.with_media_db(|db| {
            let config =
                binding.authorize(db, &job.conversation_id, &job.operation_id, &job.model_ref)?;
            MediaEndpoint::new(&binding.recipient, config.agent_key(&binding.recipient)?)
        });
        let endpoint = match endpoint {
            Ok(endpoint) => endpoint,
            Err(error) => {
                return self.transition_media(&job, MediaJobStatus::Revoked, None, Some(&error))
            }
        };
        let cancel = (&io.cancel, external_cancel);
        let progress = self
            .media_io(&job, binding, cancel, endpoint.poll_video(task_id))
            .await;
        match progress {
            Ok(Ok(VideoProgress::Queued)) => {
                self.transition_media(&job, MediaJobStatus::Queued, None, None)
            }
            Ok(Ok(VideoProgress::Running)) => {
                self.transition_media(&job, MediaJobStatus::Running, None, None)
            }
            Ok(Ok(VideoProgress::Failed)) => self.transition_media(
                &job,
                MediaJobStatus::Failed,
                None,
                Some("供应商报告视频任务失败。"),
            ),
            Ok(Ok(VideoProgress::Cancelled)) => self.transition_media(
                &job,
                MediaJobStatus::CancelledUpstream,
                None,
                Some("供应商已取消视频任务。"),
            ),
            Ok(Ok(VideoProgress::Expired)) => self.transition_media(
                &job,
                MediaJobStatus::Expired,
                None,
                Some("供应商视频任务已到期。"),
            ),
            Ok(Ok(VideoProgress::Ready(Ok(url)))) => {
                let job = self.transition_media(&job, MediaJobStatus::Downloading, None, None)?;
                if job.status != MediaJobStatus::Downloading {
                    return Ok(job);
                }
                match self
                    .media_io(&job, binding, cancel, endpoint.download(url, true))
                    .await
                {
                    Ok(Ok(output)) => self.publish_media_output(&job, binding, cancel, output),
                    Ok(Err(error)) => self.transition_media(&job, job.status, None, Some(&error)),
                    Err(error) if external_cancel.is_cancelled() => Err(error.message),
                    Err(error) => self.transition_media(
                        &job,
                        MediaJobStatus::Revoked,
                        None,
                        Some(&error.message),
                    ),
                }
            }
            Ok(Ok(VideoProgress::Ready(Err(error)))) => {
                self.transition_media(&job, MediaJobStatus::Failed, None, Some(&error))
            }
            Ok(Err(error)) => self.transition_media(&job, job.status, None, Some(&error)),
            Err(error) if external_cancel.is_cancelled() => Err(error.message),
            Err(error) => {
                self.transition_media(&job, MediaJobStatus::Revoked, None, Some(&error.message))
            }
        }
    }

    pub fn stop_media_job(&self, job_id: &str) -> Result<MediaJob, String> {
        let current = self.with_media_db(|db| {
            let job = db.media_job(job_id)?;
            if !job.status.terminal() {
                db.transition_media_job(
                    &job,
                    MediaJobStatus::StoppedLocally,
                    None,
                    None,
                    Some("已停止本地等待，供应商侧可能继续运行。"),
                )?;
            }
            db.media_job(job_id)
        })?;
        self.media_jobs.stop(job_id)?;
        Ok(current)
    }

    pub fn recover_media_jobs(&self) -> Result<usize, String> {
        self.with_media_db(|db| {
            let pending = db.pending_media_jobs()?;
            let active = self
                .media_jobs
                .active
                .lock()
                .map_err(|_| "媒体任务状态不可用。")?;
            let mut resumable = 0;
            for stored in pending {
                let job = stored.job;
                if active.contains_key(&job.id) {
                    continue;
                }
                let (status, error) = match job.status {
                    MediaJobStatus::Prepared => (MediaJobStatus::Failed, "任务在发送前中断。"),
                    MediaJobStatus::Submitting => (
                        MediaJobStatus::SubmissionUnknown,
                        "任务受理结果未知，未重新提交。",
                    ),
                    _ if stored.binding.is_none() || job.remote_task_id.is_none() => (
                        MediaJobStatus::StoppedLocally,
                        "任务缺少原接收方授权或远端任务 ID。",
                    ),
                    _ => {
                        resumable += 1;
                        continue;
                    }
                };
                db.transition_media_job(&job, status, None, None, Some(error))?;
            }
            Ok(resumable)
        })
    }

    pub async fn run_media_jobs(&self, cancel: &CancellationToken) -> Result<(), String> {
        let mut clock = tokio::time::interval(POLL_INTERVAL);
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(()),
                _ = clock.tick() => {}
            }
            self.recover_media_jobs()?;
            let jobs = self.with_media_db(Db::pending_media_jobs)?;
            stream::iter(
                jobs.into_iter()
                    .filter(|stored| stored.job.status.recoverable()),
            )
            .for_each_concurrent(4, |stored| async move {
                let _ = self
                    .poll_media_job_cancellable(&stored.job.id, cancel)
                    .await;
            })
            .await;
        }
    }
}
