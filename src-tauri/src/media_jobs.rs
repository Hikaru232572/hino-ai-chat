//! Host-owned Magpie media jobs: durable submission, polling, download and
//! recovery.
//!
//! A job row is written BEFORE the first outbound request, so an interrupted
//! submission can never be silently retried (which would double-charge).
//! Accepted jobs carry the remote task id; after a restart they resume
//! polling exactly that task and never re-POST. Downloads are managed by the
//! host: redirects are refused and content lands in the local media store.
use crate::{
    chat::AppState,
    model_operations::{OperationApproval, OperationPlan, PlanRecord},
    models::id,
};
use serde::{Deserialize, Serialize};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

pub const IMAGE_GENERATION: &str = "image.generate";
pub const IMAGE_EDIT: &str = "image.edit";
pub const VIDEO_GENERATE: &str = "video.generate";

const POLL_INTERVAL: Duration = Duration::from_secs(3);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
}

impl MediaJobStatus {
    pub fn as_str(&self) -> &'static str {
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
        }
    }

    pub fn recoverable(&self) -> bool {
        matches!(
            self,
            Self::Accepted | Self::Queued | Self::Running | Self::Downloading
        )
    }

    pub fn terminal(&self) -> bool {
        matches!(self, Self::Committed | Self::Failed | Self::Cancelled)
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

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaJobRequest {
    pub plan_id: String,
    pub approval: OperationApproval,
}

pub(crate) struct MediaJobs {
    /// Jobs currently being polled/downloaded in the background, with the
    /// timestamp of their last activity (for idle reaping).
    pub(crate) active: Mutex<std::collections::HashMap<String, Instant>>,
}

impl Default for MediaJobs {
    fn default() -> Self {
        Self {
            active: Mutex::new(std::collections::HashMap::new()),
        }
    }
}

impl AppState {
    fn create_media_job(
        &self,
        plan: &OperationPlan,
        bot_id: &str,
        conversation_id: &str,
        message_id: Option<String>,
        model_ref: &str,
        asset_paths: Vec<String>,
        payload_hash: &str,
        approved_at_millis: i64,
    ) -> Result<MediaJob, String> {
        let now = crate::models::now();
        let job = MediaJob {
            id: id(),
            bot_id: bot_id.into(),
            conversation_id: conversation_id.into(),
            message_id,
            operation_id: plan.operation_id.clone(),
            plan_id: plan.plan_id.clone(),
            model_ref: model_ref.into(),
            status: MediaJobStatus::Prepared,
            remote_task_id: None,
            asset_paths,
            output_path: None,
            retry_count: 0,
            error: None,
            created_at: now.clone(),
            updated_at: now,
            approved_at_millis,
        };
        self.with_db(|db| db.insert_media_job(&job, payload_hash))?;
        Ok(job)
    }

    /// Submit a frozen plan as a durable media job. This is the single host
    /// entry point that may leave the machine; everything before it is pure.
    pub async fn submit_media_job(
        &self,
        request: MediaJobRequest,
    ) -> Result<MediaJob, String> {
        let record = self
            .operation_plans
            .lock()
            .map_err(|_| "操作计划状态不可用。")?
            .get(&request.plan_id)
            .cloned()
            .ok_or("操作计划不存在或已被清除。")?;
        // Re-validate authorization and assets (a withdrawal can still stop
        // the job before the first request).
        self.gate_public(&record, &request.approval)?;
        let bot_id = self
            .with_db(|db| db.conversation_bot(&record.conversation_id))?;
        let asset_paths: Vec<String> = record
            .plan
            .approved_assets
            .iter()
            .map(|a| a.asset_id.clone())
            .collect();
        // The payload hash covers operation + model + approved asset ids; a
        // duplicate submission with identical inputs must not POST twice.
        let payload_hash = crate::memory::content_digest(&format!(
            "{}::{}::{}",
            record.plan.operation_id,
            record.model_id,
            asset_paths.join(",")
        ));
        // An identical job that already exists (same conversation+model+hash)
        // returns the existing one instead of POSTing again.
        if let Some(existing) = self
            .with_db(|db| db.find_media_job_by_hash(&record.conversation_id, &payload_hash))?
        {
            return Ok(existing);
        }
        let job = self.create_media_job(
            &record.plan,
            &bot_id,
            &record.conversation_id,
            None,
            &record.model_id,
            asset_paths,
            &payload_hash,
            request.approval.confirmed_at_millis,
        )?;
        self.set_media_job_status(&job.id, MediaJobStatus::Submitting, None, None, None)?;
        match self.execute_media_roundtrip(&record, &job, &request.approval).await {
            Ok(output) => {
                self.with_db(|db| db.commit_media_job(&job.id, MediaJobStatus::Committed, &output))?;
                self.media_jobs.active.lock().unwrap().remove(&job.id);
                self.get_media_job(&job.id)
            }
            Err(error) => {
                self.with_db(|db| {
                    db.update_media_job_status(
                        &job.id,
                        MediaJobStatus::Failed,
                        None,
                        None,
                        Some(&error),
                    )
                })?;
                self.media_jobs.active.lock().unwrap().remove(&job.id);
                Err(error)
            }
        }
    }

    /// The host-owned media round-trip: resolve the gateway, submit the
    /// operation, and (for async video) store the remote task id before
    /// returning. Downloads land in the local media store.
    async fn execute_media_roundtrip(
        &self,
        record: &crate::model_operations::PlanRecord,
        job: &MediaJob,
        _approval: &OperationApproval,
    ) -> Result<String, String> {
        use crate::media_gateway::MediaEndpoint;
        let status = self.magpie_status()?;
        let url = status
            .url
            .clone()
            .ok_or("Magpie 未返回网关地址，请先测试连接。")?;
        // Re-check at send time: a gateway switch freezes running tasks to the
        // original recipient.
        let revision = self.with_db(|db| db.magpie_config())?.revision;
        if revision != record.connection_revision {
            return Err("Magpie 连接设置已变化，请重新发起操作。".into());
        }
        let config = self.with_db(|db| db.magpie_config())?;
        let key = config.agent_key(&url)?;
        let endpoint = MediaEndpoint {
            base_url: url.trim_end_matches('/').to_string(),
            key,
        };
        let model_wire = record
            .model_id
            .rsplit_once("::")
            .map(|(_, wire)| wire)
            .unwrap_or(&record.model_id)
            .to_string();
        let prompt = format!(
            "Hino 媒体操作 {} 于会话 {}",
            record.plan.operation_id, record.plan.plan_id
        );
        match record.plan.operation_id.as_str() {
            crate::media_jobs::IMAGE_GENERATION | crate::media_jobs::IMAGE_EDIT => {
                let image = endpoint
                    .submit_image(
                        &record.plan.operation_id,
                        &model_wire,
                        &prompt,
                        None,
                    )
                    .await?;
                let bytes = match (image.url, image.b64_json) {
                    (Some(url), _) if !endpoint.refuses_cross_host(&url) => {
                        endpoint.download(&url, crate::model_operations::OPERATION_BODY_LIMIT).await?
                    }
                    (_, Some(b64)) => base64::Engine::decode(
                        &base64::engine::general_purpose::STANDARD,
                        &b64,
                    )
                    .map_err(|_| "媒体返回的图片数据无效。".to_string())?,
                    _ => return Err("媒体服务没有返回可下载图片。".into()),
                };
                let output = self.save_media_output(&job.id, "png", &bytes)?;
                Ok(output)
            }
            crate::media_jobs::VIDEO_GENERATE => {
                let task_id = endpoint.submit_video(&model_wire, &prompt).await?;
                self.with_db(|db| {
                    db.update_media_job_status(
                        &job.id,
                        MediaJobStatus::Accepted,
                        Some(&task_id),
                        None,
                        None,
                    )
                })?;
                Ok(format!("video-task:{task_id}"))
            }
            other => Err(format!("暂不支持的操作：{other}")),
        }
    }

    fn save_media_output(&self, job_id: &str, ext: &str, bytes: &[u8]) -> Result<String, String> {
        let dir = self.with_db(|db| db.media_output_dir())?;
        let key = format!("{job_id}.{ext}");
        std::fs::write(dir.join(&key), bytes).map_err(|_| "无法保存媒体产物。".to_string())?;
        Ok(key)
    }

    pub fn get_media_job(&self, job_id: &str) -> Result<MediaJob, String> {
        self.with_db(|db| db.media_job(job_id))
    }

    pub fn list_media_jobs(&self, conversation_id: &str) -> Result<Vec<MediaJob>, String> {
        self.with_db(|db| db.media_jobs_for_conversation(conversation_id))
    }

    /// Poll an accepted async video task and download it when ready. This is
    /// the non-blocking follow-up half of the media lifecycle: the job keeps
    /// its remote task id (never re-submitted) and only transitions to Ready
    /// once the supplier reports completion.
    pub async fn poll_media_job(&self, job_id: &str) -> Result<MediaJob, String> {
        use crate::media_gateway::MediaEndpoint;
        let job = self.with_db(|db| db.media_job(job_id))?;
        if job.operation_id != crate::media_jobs::VIDEO_GENERATE {
            return Err("只有视频任务需要轮询。".into());
        }
        if job.status == MediaJobStatus::Committed || job.status == MediaJobStatus::Ready {
            return Ok(job);
        }
        let task_id = job
            .remote_task_id
            .clone()
            .ok_or("视频任务缺少远端任务 ID，无法轮询。")?;
        let _entered = self.media_jobs.active.lock().unwrap().insert(job_id.to_string(), Instant::now());
        let result = (|| async {
            let status = self.magpie_status()?;
            let url = status
                .url
                .clone()
                .ok_or("Magpie 未返回网关地址，请先测试连接。")?;
            let config = self.with_db(|db| db.magpie_config())?;
            let key = config.agent_key(&url)?;
            let endpoint = MediaEndpoint {
                base_url: url.trim_end_matches('/').to_string(),
                key,
            };
            endpoint.poll_video(&task_id).await
        })()
        .await;
        let (state, result_url) = result?;
        match state.as_str() {
            "succeeded" | "completed" | "ready" | "done" => {
                let url = result_url.ok_or("视频完成但没有给出下载地址。")?;
                self.with_db(|db| {
                    db.update_media_job_status(
                        job_id,
                        MediaJobStatus::Downloading,
                        None,
                        None,
                        None,
                    )
                })?;
                let status = self.magpie_status()?;
                let base = status
                    .url
                    .clone()
                    .ok_or("Magpie 未返回网关地址，请先测试连接。")?;
                let config = self.with_db(|db| db.magpie_config())?;
                let key = config.agent_key(&base)?;
                let endpoint = MediaEndpoint {
                    base_url: base.trim_end_matches('/').to_string(),
                    key,
                };
                if endpoint.refuses_cross_host(&url) {
                    return Err("媒体下载地址不在同一网关，已拒绝。".into());
                }
                let bytes = endpoint
                    .download(&url, crate::model_operations::OPERATION_BODY_LIMIT)
                    .await?;
                let key = self.save_media_output(job_id, "mp4", &bytes)?;
                self.with_db(|db| {
                    db.update_media_job_status(
                        job_id,
                        MediaJobStatus::Ready,
                        None,
                        Some(&key),
                        None,
                    )
                })?;
                self.media_jobs.active.lock().unwrap().remove(job_id);
                self.get_media_job(job_id)
            }
            "failed" | "error" => {
                self.with_db(|db| {
                    db.update_media_job_status(
                        job_id,
                        MediaJobStatus::Failed,
                        None,
                        None,
                        Some("视频任务在供应商侧失败。"),
                    )
                })?;
                self.media_jobs.active.lock().unwrap().remove(job_id);
                self.get_media_job(job_id)
            }
            other => {
                // queued/running/processing: stay recoverable, keep task id.
                self.with_db(|db| {
                    db.update_media_job_status(
                        job_id,
                        match other {
                            "queued" => MediaJobStatus::Queued,
                            _ => MediaJobStatus::Running,
                        },
                        Some(&task_id),
                        None,
                        None,
                    )
                })?;
                self.get_media_job(job_id)
            }
        }
    }

    pub fn stop_media_job(&self, job_id: &str) -> Result<MediaJob, String> {
        let job = self.with_db(|db| db.media_job(job_id))?;
        if job.status.terminal() {
            return Ok(job);
        }
        self.with_db(|db| {
            db.update_media_job_status(job_id, MediaJobStatus::Cancelled, None, None, None)
        })?;
        self.media_jobs.active.lock().unwrap().remove(job_id);
        self.get_media_job(job_id)
    }

    /// Recover interrupted work at startup.
    /// - `prepared`/`submitting` without a remote id: mark failed, never
    ///   re-submit (the original acceptance is unknown).
    /// - `accepted`/`queued`/`running`/`downloading`: resume the exact remote
    ///   task; never re-POST.
    pub fn recover_media_jobs(&self) -> Result<usize, String> {
        let pending = self.with_db(|db| db.pending_media_jobs())?;
        let mut resumed = 0;
        for job in pending {
            if job.status.recoverable() {
                self.media_jobs
                    .active
                    .lock()
                    .unwrap()
                    .insert(job.id.clone(), Instant::now());
                resumed += 1;
            } else {
                self.with_db(|db| {
                    db.update_media_job_status(
                        &job.id,
                        MediaJobStatus::Failed,
                        None,
                        None,
                        Some("提交在远端受理前中断，未重发以避免重复计费。".into()),
                    )
                })?;
            }
        }
        Ok(resumed)
    }
}

impl AppState {
    fn set_media_job_status(
        &self,
        job_id: &str,
        status: MediaJobStatus,
        remote_task_id: Option<&str>,
        output_path: Option<&str>,
        error: Option<&str>,
    ) -> Result<(), String> {
        self.with_db(|db| {
            db.update_media_job_status(job_id, status, remote_task_id, output_path, error)
        })
    }
}

// Silence unused-import warnings for helpers referenced by later commits in
// the same stage (downloader wiring).
#[allow(dead_code)]
const _REF: (Duration, Duration) = (POLL_INTERVAL, DOWNLOAD_TIMEOUT);
#[allow(dead_code)]
fn _phantom(_: &PlanRecord, _: Instant) {}