//! Frozen host-owned plans and explicit approval for independent media operations.
use crate::{
    agent_models::RuntimeModel,
    chat::AppState,
    magpie::ConnectionState,
    magpie_state::{MagpieConfig, MagpieStatus},
    db::Db,
    media_jobs::{IMAGE_EDIT, IMAGE_GENERATION, VIDEO_GENERATE},
    model_capabilities::{self, OperationRoute},
    models::{id, Attachment},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

const NO_IMAGE_ROUTE: &str = "当前对话模型未开启图像生成能力，且未连接可用的 Magpie 媒体通道。请在「模型与网关 → 高级选项」为支持标准生图接口的模型勾选「图像生成」，或配置 Magpie 媒体通道。";
const NO_VIDEO_ROUTE: &str = "未连接可用的 Magpie 视频通道。请在「模型与网关」连接支持视频生成的 Magpie 模型。";

pub const PLAN_TTL: Duration = Duration::from_secs(30 * 60);
pub const OPERATION_BODY_LIMIT: u64 = 64 * 1024 * 1024;
pub(crate) const MEDIA_INPUT_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetRef {
    pub asset_id: String,
    pub name: String,
    pub media_type: String,
    pub byte_size: u64,
}

impl From<&Attachment> for AssetRef {
    fn from(asset: &Attachment) -> Self {
        Self {
            asset_id: asset.id.clone(),
            name: asset.name.clone(),
            media_type: asset.media_type.clone(),
            byte_size: asset.byte_size,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectionKind {
    OriginalBytes,
    LocalConversion,
    SupplierFileId,
    Unsupported,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentProjection {
    pub asset_id: String,
    pub kind: ProjectionKind,
    pub media_type: String,
    pub approximate_bytes: u64,
    pub reason: Option<String>,
}

/// Preview the existing direct media projection. Media-job adapters currently
/// accept original image bytes only and reject unimplemented conversions.
pub fn project_attachment(asset: &AssetRef, operation_id: &str) -> AttachmentProjection {
    let kind = match (operation_id, asset.media_type.as_str(), asset.byte_size) {
        (
            IMAGE_EDIT | VIDEO_GENERATE,
            "image/png" | "image/jpeg" | "image/webp",
            1..=MEDIA_INPUT_LIMIT,
        ) => ProjectionKind::OriginalBytes,
        (_, "application/pdf", _) => ProjectionKind::LocalConversion,
        _ => ProjectionKind::Unsupported,
    };
    AttachmentProjection {
        asset_id: asset.asset_id.clone(),
        media_type: asset.media_type.clone(),
        approximate_bytes: asset.byte_size,
        reason: (kind == ProjectionKind::Unsupported)
            .then(|| "该操作不支持此附件类型或大小。".to_string()),
        kind,
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationPlan {
    pub plan_id: String,
    pub operation_id: String,
    pub model_id: String,
    pub kind: Option<String>,
    pub route: OperationRoute,
    pub recipient: String,
    pub prompt: String,
    pub approved_assets: Vec<AssetRef>,
    pub created_at_millis: i64,
    pub expires_at_millis: i64,
}

/// Opaque grant issued only by the trusted host consent path.
#[derive(Clone, Debug)]
pub struct OperationApproval {
    plan_id: String,
    token: String,
    pub(crate) confirmed_at_millis: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct PlanRecord {
    pub(crate) plan: OperationPlan,
    pub(crate) binding: MediaBinding,
    conversation_id: String,
    created: Instant,
    approval: Option<OperationApproval>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct MediaBinding {
    pub(crate) recipient: String,
    pub(crate) connection_revision: i64,
    pub(crate) kind: String,
    pub(crate) assets: Vec<FrozenAsset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    direct: Option<DirectBinding>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DirectBinding {
    entry_id: String,
    account: String,
    auth_mode: String,
}

pub(crate) enum MediaAccount {
    Magpie(MagpieConfig),
    Direct(RuntimeModel),
}

impl MediaAccount {
    pub(crate) async fn endpoint(
        self,
        recipient: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<crate::media_gateway::MediaEndpoint, String> {
        use crate::media_gateway::MediaEndpoint;
        match self {
            Self::Magpie(config) => MediaEndpoint::new(recipient, config.agent_key(recipient)?),
            Self::Direct(model) => MediaEndpoint::direct(model, cancel).await,
        }
    }
}

fn supports_media(model: &crate::magpie::MagpieModel, revision: i64, operation: &str) -> bool {
    model_capabilities::resolve_magpie(model, revision, None).operations.iter().any(|op| {
        op.operation_id == operation && op.available && op.route == OperationRoute::Media
    })
}

fn image_operation(operation: &str) -> bool {
    matches!(operation, IMAGE_GENERATION | IMAGE_EDIT)
}

fn direct_model(db: &Db, conversation: &str) -> Result<Option<RuntimeModel>, String> {
    let Some(entry) = db.conversation_agent_model_id(conversation)? else { return Ok(None) };
    let model = db.resolve_runtime_model(&entry)?;
    Ok((model.provider != "magpie" && !model.base_url.is_empty()
        && !crate::native::is_native_url(&model.base_url)
        && model.profile.capabilities.image_gen).then_some(model))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct FrozenAsset {
    metadata: AssetRef,
    source_message_id: String,
    digest: String,
}

impl MediaBinding {
    pub(crate) fn authorize(
        &self,
        db: &Db,
        conversation_id: &str,
        operation_id: &str,
        model: &str,
    ) -> Result<MediaAccount, String> {
        if let Some(direct) = &self.direct {
            let selected = direct_model(db, conversation_id)?
                .ok_or("当前对话模型已不支持此直连媒体操作。")?;
            if !image_operation(operation_id)
                || selected.entry_id != direct.entry_id || selected.model != model
                || crate::media_gateway::direct_image_recipient(&selected.base_url, operation_id)? != self.recipient
                || selected.profile.auth_mode != direct.auth_mode
                || db.agent_operation_binding(&direct.entry_id)? != direct.account
            {
                return Err("直连媒体模型或接收方已经变化，请重新发起并确认。".into());
            }
            self.authorize_assets(db, conversation_id)?;
            return Ok(MediaAccount::Direct(selected));
        }
        let config = db.magpie_config()?;
        if config.revision != self.connection_revision {
            return Err("Magpie 连接设置已变化，请重新发起操作。".into());
        }
        let metadata = db
            .magpie_model_metadata(&self.recipient, model)?
            .ok_or("该模型已不在原 Magpie 网关目录中。")?;
        if metadata.kind.as_deref() != Some(&self.kind) {
            return Err("目录模型的类别发生变化。".into());
        }
        if !supports_media(&metadata, config.revision, operation_id) {
            return Err("该媒体目录模型未声明此操作。".into());
        }
        self.authorize_assets(db, conversation_id)?;
        Ok(MediaAccount::Magpie(config))
    }

    pub(crate) fn authorize_assets(
        &self,
        db: &Db,
        conversation_id: &str,
    ) -> Result<Vec<crate::attachments::ScopedAttachment>, String> {
        db.conversation_bot(conversation_id)?;
        self.assets
            .iter()
            .map(|asset| {
                let item = db.attachment_for_ai(conversation_id, &asset.metadata.asset_id)?;
                if AssetRef::from(&item.metadata) != asset.metadata
                    || item.source_message_id != asset.source_message_id
                {
                    return Err("已批准附件发生变化。".into());
                }
                Ok(item)
            })
            .collect()
    }

    pub(crate) fn load_input(
        &self,
        db: &Db,
        conversation_id: &str,
    ) -> Result<Option<crate::media_gateway::MediaInput>, String> {
        let items = self.authorize_assets(db, conversation_id)?;
        let Some((asset, item)) = self.assets.first().zip(items.first()) else {
            return Ok(None);
        };
        let bytes = read_frozen_file(item)?;
        if format!("{:x}", Sha256::digest(&bytes)) != asset.digest {
            return Err("已批准附件内容发生变化。".into());
        }
        Ok(Some(crate::media_gateway::MediaInput {
            media_type: asset.metadata.media_type.clone(),
            bytes,
        }))
    }
}

fn read_frozen_file(item: &crate::attachments::ScopedAttachment) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let file = std::fs::File::open(&item.path).map_err(|_| "无法读取已批准附件。")?;
    let mut bytes = Vec::new();
    file.take(MEDIA_INPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取已批准附件。")?;
    if bytes.len() as u64 != item.metadata.byte_size
        || bytes.len() as u64 > MEDIA_INPUT_LIMIT
        || crate::media_gateway::MediaFormat::sniff(&bytes).map(|format| format.content_type())
            != Some(item.metadata.media_type.as_str())
    {
        return Err("附件大小或实际媒体格式与批准的素材不符。".into());
    }
    Ok(bytes)
}

impl AppState {
    async fn media_magpie_status(&self) -> Result<MagpieStatus, String> {
        let status = self.magpie_status()?;
        if status.state == ConnectionState::Unchecked && status.url.is_some() {
            self.refresh_magpie().await
        } else {
            Ok(status)
        }
    }

    pub(crate) async fn media_guidance(&self, conversation: &str) -> Result<Option<String>, String> {
        let direct = self.with_db(|db| direct_model(db, conversation))?.is_some();
        let status = if direct { self.magpie_status()? } else { self.media_magpie_status().await? };
        let mut routes = Vec::new();
        for (operation, label) in [(IMAGE_GENERATION, "生图"), (IMAGE_EDIT, "改图"), (VIDEO_GENERATE, "生视频")] {
            if direct && image_operation(operation) {
                routes.push(format!("{label}走当前对话模型"));
            } else if status.state == ConnectionState::Connected
                && status.models.iter().any(|model| supports_media(model, status.connection_revision, operation))
            {
                routes.push(format!("{label}走 Magpie"));
            }
        }
        Ok((!routes.is_empty()).then(|| routes.join("，")))
    }

    pub async fn select_media_operation_model(
        &self,
        conversation: &str,
        operation: &str,
        requested: Option<&str>,
    ) -> Result<String, String> {
        if !matches!(operation, IMAGE_GENERATION | IMAGE_EDIT | VIDEO_GENERATE) {
            return Err("不支持的媒体操作。".into());
        }
        if requested.is_none() || requested.is_some_and(|value| value.starts_with("direct::")) {
            if image_operation(operation) {
                if let Some(model) = self.with_db(|db| direct_model(db, conversation))? {
                    let reference = format!("direct::{}", model.entry_id);
                    if requested.is_none_or(|value| value == reference) {
                        return Ok(reference);
                    }
                }
            }
            if requested.is_some() {
                return Err("指定的直连模型必须是当前对话模型，并已声明所需图像能力。".into());
            }
        }
        if requested.is_some_and(|value| !value.starts_with("magpie::")) {
            return Err("媒体模型引用必须使用 direct:: 或 magpie::。".into());
        }
        let status = self.media_magpie_status().await?;
        if status.state == ConnectionState::Connected {
            for model in &status.models {
                if let Some(kind) = &model.kind {
                    let reference = format!("magpie::{kind}::{}", model.id);
                    if requested.is_none_or(|value| value == reference)
                        && supports_media(model, status.connection_revision, operation)
                    {
                        return Ok(reference);
                    }
                }
            }
            if requested.is_some() {
                return Err("指定的 Magpie 模型不在目录中或不支持此操作。".into());
            }
        }
        Err(if operation == VIDEO_GENERATE { NO_VIDEO_ROUTE } else { NO_IMAGE_ROUTE }.into())
    }

    pub fn plan_operation(
        &self,
        model_ref: &str,
        conversation_id: &str,
        operation_id: &str,
        prompt: &str,
        asset_ids: Vec<String>,
    ) -> Result<OperationPlan, String> {
        let target = model_ref.strip_prefix("direct::");
        let magpie = match target {
            Some(_) => None,
            None => {
                let route = model_ref.strip_prefix("magpie::")
                    .and_then(|value| value.split_once("::"))
                    .filter(|(_, model)| !model.is_empty())
                    .ok_or("请选择支持此操作的直连模型或 Magpie 媒体模型。")?;
                let status = self.magpie_status()?;
                let recipient = status.url.ok_or("Magpie 未返回网关地址，请先刷新目录。")?;
                Some((route, recipient))
            }
        };
        let valid_count = match operation_id {
            IMAGE_GENERATION => asset_ids.is_empty(),
            IMAGE_EDIT => asset_ids.len() == 1,
            VIDEO_GENERATE => asset_ids.len() <= 1,
            _ => return Err("不支持的媒体操作。".into()),
        };
        if !valid_count {
            return Err("图像编辑需要一张图片，视频生成最多接受一张参考图。".into());
        }
        if prompt.trim().is_empty() || prompt.chars().count() > 2000 || prompt.contains('\0') {
            return Err("媒体提示词需为 1–2000 个字符。".into());
        }
        let (binding, model) = self.with_db(|db| {
            let (mut binding, model) = if let Some(entry) = target {
                let model = direct_model(db, conversation_id)?
                    .filter(|model| model.entry_id == entry && image_operation(operation_id))
                    .ok_or("指定的直连模型必须是当前对话模型，并已声明所需图像能力。")?;
                (MediaBinding {
                    recipient: crate::media_gateway::direct_image_recipient(&model.base_url, operation_id)?,
                    connection_revision: 0,
                    kind: "image".into(),
                    assets: Vec::new(),
                    direct: Some(DirectBinding {
                        entry_id: model.entry_id,
                        account: db.agent_operation_binding(entry)?,
                        auth_mode: model.profile.auth_mode,
                    }),
                }, model.model)
            } else {
                let ((kind, model), recipient) = magpie.ok_or("缺少 Magpie 媒体模型。")?;
                (MediaBinding {
                    recipient, connection_revision: db.magpie_config()?.revision,
                    kind: kind.into(), assets: Vec::new(), direct: None,
                }, model.to_owned())
            };
            binding.authorize(db, conversation_id, operation_id, &model)?;
            for asset_id in asset_ids {
                let item = db.attachment_for_ai(conversation_id, &asset_id)?;
                let metadata = AssetRef::from(&item.metadata);
                if project_attachment(&metadata, operation_id).kind != ProjectionKind::OriginalBytes
                {
                    return Err("此媒体操作只接受有权使用的 PNG、JPEG 或 WebP 图片。".into());
                }
                binding.assets.push(FrozenAsset {
                    metadata,
                    source_message_id: item.source_message_id.clone(),
                    digest: format!("{:x}", Sha256::digest(read_frozen_file(&item)?)),
                });
            }
            Ok((binding, model))
        })?;
        let now = chrono::Utc::now().timestamp_millis();
        let plan = OperationPlan {
            plan_id: id(),
            operation_id: operation_id.to_string(),
            model_id: model,
            kind: Some(binding.kind.clone()),
            route: OperationRoute::Media,
            recipient: binding.recipient.clone(),
            prompt: prompt.to_string(),
            approved_assets: binding
                .assets
                .iter()
                .map(|item| item.metadata.clone())
                .collect(),
            created_at_millis: now,
            expires_at_millis: now + PLAN_TTL.as_millis() as i64,
        };
        let mut plans = self
            .operation_plans
            .lock()
            .map_err(|_| "操作计划状态不可用。")?;
        plans.retain(|_, record| record.created.elapsed() < PLAN_TTL);
        plans.insert(
            plan.plan_id.clone(),
            PlanRecord {
                plan: plan.clone(),
                binding,
                conversation_id: conversation_id.to_string(),
                created: Instant::now(),
                approval: None,
            },
        );
        Ok(plan)
    }

    pub fn media_plan(
        &self,
        plan_id: &str,
        conversation_id: &str,
    ) -> Result<OperationPlan, String> {
        let plans = self
            .operation_plans
            .lock()
            .map_err(|_| "操作计划状态不可用。")?;
        let record = plans.get(plan_id).ok_or("操作计划不存在或已被清除。")?;
        record.check_context(conversation_id)?;
        Ok(record.plan.clone())
    }

    pub fn confirm_media_plan(
        &self,
        plan_id: &str,
        conversation_id: &str,
    ) -> Result<OperationApproval, String> {
        let mut plans = self
            .operation_plans
            .lock()
            .map_err(|_| "操作计划状态不可用。")?;
        let record = plans.get_mut(plan_id).ok_or("操作计划不存在或已被清除。")?;
        record.check_context(conversation_id)?;
        let approval = record.approval.get_or_insert_with(|| OperationApproval {
            plan_id: plan_id.to_string(),
            token: id(),
            confirmed_at_millis: chrono::Utc::now().timestamp_millis(),
        });
        Ok(approval.clone())
    }

    pub(crate) fn approved_media_plan(
        &self,
        plan_id: &str,
        approval: &OperationApproval,
    ) -> Result<PlanRecord, String> {
        let plans = self
            .operation_plans
            .lock()
            .map_err(|_| "操作计划状态不可用。")?;
        let record = plans.get(plan_id).ok_or("操作计划不存在或已被清除。")?;
        if record.created.elapsed() >= PLAN_TTL {
            return Err("操作计划已过期，请重新发起操作。".into());
        }
        if approval.plan_id != plan_id
            || !record
                .approval
                .as_ref()
                .is_some_and(|grant| grant.token == approval.token)
        {
            return Err("媒体操作缺少此计划的确认。".into());
        }
        Ok(record.clone())
    }
}

impl PlanRecord {
    pub(crate) fn conversation_id(&self) -> &str {
        &self.conversation_id
    }

    fn check_context(&self, conversation_id: &str) -> Result<(), String> {
        if self.created.elapsed() >= PLAN_TTL {
            return Err("操作计划已过期，请重新发起操作。".into());
        }
        if self.conversation_id != conversation_id {
            return Err("媒体操作计划不属于此会话。".into());
        }
        Ok(())
    }
}
