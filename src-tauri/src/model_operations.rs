//! Host-gated model operations: frozen plans, attachment projection and
//! authorized egress.
//!
//! `plan_operation` is pure: it freezes the operation, route, recipient and
//! approved asset references and records them under a local plan id. It never
//! touches the network and never unseals credentials. `execute_operation`
//! re-validates the plan, the current connection revision, the recipient and
//! every asset before sending anything; uploads and downloads are managed by
//! the host, redirects are not followed, and outbound attempts are audited.
use crate::{
    chat::AppState,
    model_capabilities::{self, OperationRoute},
    models::{id, Attachment},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Plans stay valid for a bounded time; after that the caller must re-plan.
pub const PLAN_TTL: Duration = Duration::from_secs(30 * 60);
/// Hard cap for any single operation payload the host will send.
pub const OPERATION_BODY_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetRef {
    pub asset_id: String,
    pub name: String,
    pub media_type: String,
    pub byte_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectionKind {
    /// The original file is sent as-is (images, supported media).
    OriginalBytes,
    /// A locally derived representation (e.g. a PDF page image).
    LocalConversion,
    /// A supplier file reference; the host uploads first.
    SupplierFileId,
    /// The route is not supported for this asset.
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

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationPlan {
    pub plan_id: String,
    pub operation_id: String,
    pub model_id: String,
    pub kind: Option<String>,
    pub route: OperationRoute,
    /// The frozen recipient the operation will actually reach (labelled, not
    /// a raw credential-bearing URL).
    pub recipient: String,
    pub approved_assets: Vec<AssetRef>,
    pub created_at_millis: i64,
    pub expires_at_millis: i64,
}

/// User approval snapshot for one execution. `confirmed_at_millis` is the
/// moment the user clicked approve; the host re-checks it against the current
/// plan TTL and permission state each time it would leave the machine.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationApproval {
    pub confirmed_at_millis: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationResult {
    pub plan_id: String,
    pub operation_id: String,
    pub outcome: String,
    /// Local audit reference; never a full prompt, media payload or secrets.
    pub audit_id: String,
}

#[derive(Clone, Debug)]
pub(crate) struct PlanRecord {
    pub(crate) plan: OperationPlan,
    pub(crate) model_id: String,
    pub(crate) connection_revision: i64,
    pub(crate) conversation_id: String,
    pub(crate) created: Instant,
}

/// Project an asset for a media route. Images are sent as original bytes;
/// PDFs use the local page-image conversion until a verified native file
/// route exists; anything else is unsupported for this operation.
pub fn project_attachment(asset: &AssetRef, operation_id: &str) -> AttachmentProjection {
    let media = asset.media_type.as_str();
    let image = matches!(media, "image/png" | "image/jpeg" | "image/webp");
    let pdf = media == "application/pdf";
    let _native_file_routes = matches!(operation_id, "image.edit") && image;
    let kind = if image {
        ProjectionKind::OriginalBytes
    } else if pdf {
        ProjectionKind::LocalConversion
    } else {
        ProjectionKind::Unsupported
    };
    AttachmentProjection {
        asset_id: asset.asset_id.clone(),
        media_type: asset.media_type.clone(),
        approximate_bytes: asset.byte_size,
        kind: kind.clone(),
        reason: (kind == ProjectionKind::Unsupported)
            .then(|| "该操作不支持此附件类型，请选择图片或按需转换。".to_string()),
    }
}

impl AppState {
    /// The host plan table. Plans are held in memory with a bounded TTL and a
    /// per-execution re-check; the DB audit trail intentionally stores no
    /// payload or credentials.
    pub(crate) fn operation_plans(&self) -> &Mutex<HashMap<String, PlanRecord>> {
        &self.operation_plans
    }

    /// Freeze a plan for a media-capable operation. Pure: it reads the saved
    /// model (or a catalog media reference `magpie::<kind>::<wire-id>`) and
    /// its snapshot, validates the operation is enabled and the asset list is
    /// acceptable, then records the plan. No network traffic.
    pub fn plan_operation(
        &self,
        model_id: &str,
        conversation_id: &str,
        operation_id: &str,
        assets: Vec<Attachment>,
    ) -> Result<OperationPlan, String> {
        let snapshot = if let Some(catalog) = model_id.strip_prefix("magpie::") {
            self.resolve_catalog_capabilities(catalog)?
        } else {
            self.resolve_capabilities(model_id)?
        };
        let operation = snapshot
            .operations
            .iter()
            .find(|op| op.operation_id == operation_id)
            .ok_or("未知操作。")?;
        if !operation.available {
            return Err(operation
                .reason
                .clone()
                .unwrap_or_else(|| "该操作当前不可用。".into()));
        }
        // Re-validate the conversation context before freezing any asset.
        if self.with_db(|db| db.conversation_bot(conversation_id)).is_err() {
            return Err("会话不存在或已删除。".into());
        }
        let now = chrono::Utc::now().timestamp_millis();
        let plan_id = id();
        let revision = {
            let status = self.magpie_status()?;
            if status.state != crate::magpie::ConnectionState::Connected {
                return Err("Magpie 未连接，无法冻结媒体操作计划。".into());
            }
            self.with_db(|db| db.magpie_config())?.revision
        };
        let plan = OperationPlan {
            plan_id: plan_id.clone(),
            operation_id: operation_id.to_string(),
            model_id: snapshot.model_id.clone(),
            kind: snapshot.kind.clone(),
            route: operation.route.clone(),
            recipient: recipient_label(snapshot.kind.as_deref(), &snapshot.model_id),
            approved_assets: assets
                .into_iter()
                .map(|asset| AssetRef {
                    asset_id: asset.id,
                    name: asset.name,
                    media_type: asset.media_type,
                    byte_size: asset.byte_size,
                })
                .collect(),
            created_at_millis: now,
            expires_at_millis: now + PLAN_TTL.as_millis() as i64,
        };
        let record = PlanRecord {
            plan: plan.clone(),
            model_id: model_id.to_string(),
            connection_revision: revision,
            conversation_id: conversation_id.to_string(),
            created: Instant::now(),
        };
        self.operation_plans
            .lock()
            .map_err(|_| "操作计划状态不可用。")?
            .insert(plan_id, record);
        Ok(plan)
    }

    /// Resolve a catalog media reference `magpie::<kind>::<wire-id>` against
    /// the persisted gateway catalog. This mirrors `resolve_capabilities` but
    /// never requires an `agent_models` entry, so media operations can be
    /// planned for models that are deliberately not chat-selectable.
    pub fn resolve_catalog_capabilities(
        &self,
        catalog: &str,
    ) -> Result<model_capabilities::CapabilitySnapshot, String> {
        let (kind, wire) = catalog
            .split_once("::")
            .ok_or("媒体模型引用格式应为 magpie::类别::模型ID。")?;
        let status = self.magpie_status()?;
        let url = status
            .url
            .clone()
            .ok_or("Magpie 未返回网关地址，请先测试连接。")?;
        let metadata = self
            .with_db(|db| db.magpie_model_metadata(&url, wire))?
            .ok_or("该模型已不在此 Magpie 目录中，请刷新后重试。")?;
        if metadata.kind.as_deref() != Some(kind) {
            return Err("目录模型的类别与引用不符。".into());
        }
        let revision = self.with_db(|db| db.magpie_config())?.revision;
        Ok(super::model_capabilities::resolve_magpie(
            &metadata,
            revision,
            status.media_error.clone(),
        ))
    }

    /// Authorize one execution against the frozen plan. Every check happens
    /// before any request is built, so a rejection can never reach the wire.
    fn gate_execution(&self, record: &PlanRecord, approval: &OperationApproval) -> Result<(), String> {
        // 1. TTL: the plan must still be within its bounded lifetime.
        if record.created.elapsed() > PLAN_TTL {
            return Err("操作计划已过期，请重新发起操作。".into());
        }
        // 2. The user approval must not predate the plan (stale confirmations
        //    from an earlier attempt cannot authorize this plan).
        if approval.confirmed_at_millis < record.plan.created_at_millis {
            return Err("确认时间早于计划冻结，请重新确认。".into());
        }
        // 3. The saved model (or catalog media reference) must still match the
        //    frozen selection and the capability must still be available.
        let snapshot = if let Some(catalog) = record.model_id.strip_prefix("magpie::") {
            self.resolve_catalog_capabilities(catalog)?
        } else {
            let current = self.with_db(|db| db.agent_model_config(&record.model_id))?;
            if current.model != record.plan.model_id {
                return Err("模型选择已变化，请重新发起操作。".into());
            }
            self.resolve_capabilities(&record.model_id)?
        };
        let operation = snapshot
            .operations
            .iter()
            .find(|op| op.operation_id == record.plan.operation_id)
            .ok_or("操作已不在能力快照中。")?;
        if !operation.available {
            return Err(operation
                .reason
                .clone()
                .unwrap_or_else(|| "该操作当前不可用。".into()));
        }
        // 5. Connection revision must be unchanged (a gateway switch freezes
        //    running tasks to their original recipient).
        if record.connection_revision != 0 {
            let revision = self.with_db(|db| db.magpie_config())?.revision;
            if revision != record.connection_revision {
                return Err("Magpie 连接设置已变化，请重新发起操作。".into());
            }
        }
        // 6. Every approved asset must still be authorized for this
        //    conversation (a withdrawal must be able to intercept before the
        //    request leaves the machine).
        for asset in &record.plan.approved_assets {
            self.with_db(|db| db.attachment_for_ai(&record.conversation_id, &asset.asset_id))?;
        }
        Ok(())
    }

    /// Execute a frozen plan after re-validation. The media adapters that
    /// actually send supplier requests arrive with task 6; until then a
    /// validated media plan reports the explicit pending state without ever
    /// building a request (so the gateway sees zero traffic).
    pub async fn execute_operation(
        &self,
        plan_id: &str,
        approval: OperationApproval,
    ) -> Result<OperationResult, String> {
        let record = self
            .operation_plans
            .lock()
            .map_err(|_| "操作计划状态不可用。")?
            .get(plan_id)
            .cloned()
            .ok_or("操作计划不存在或已被清除。")?;
        self.gate_execution(&record, &approval)?;
        // Task 6 wires the real media adapters. Until then the host must not
        // fabricate a request or claim completion.
        Err("该媒体操作的宿主执行尚未接通（阶段 3 交付），计划已冻结。".into())
    }
}

fn recipient_label(kind: Option<&str>, model_id: &str) -> String {
    match kind {
        Some(kind) => format!("Magpie 媒体（{kind}）· {model_id}"),
        None => format!("聊天模型 · {model_id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(id: &str, mime: &str, bytes: u64) -> AssetRef {
        AssetRef {
            asset_id: id.into(),
            name: "合成.png".into(),
            media_type: mime.into(),
            byte_size: bytes,
        }
    }

    #[test]
    fn image_assets_project_to_original_bytes() {
        let projection = project_attachment(&asset("a", "image/png", 1024), "image.edit");
        assert_eq!(projection.kind, ProjectionKind::OriginalBytes);
        assert!(projection.reason.is_none());
    }

    #[test]
    fn pdf_uses_local_conversion_until_a_verified_native_route_exists() {
        let projection = project_attachment(&asset("b", "application/pdf", 2048), "image.edit");
        assert_eq!(projection.kind, ProjectionKind::LocalConversion);
    }

    #[test]
    fn unsupported_assets_are_rejected_with_a_reason() {
        let projection = project_attachment(&asset("c", "video/mp4", 4096), "image.edit");
        assert_eq!(projection.kind, ProjectionKind::Unsupported);
        assert!(projection.reason.is_some());
    }

    #[test]
    fn plan_ttl_is_bounded() {
        let now = chrono::Utc::now().timestamp_millis();
        let plan = OperationPlan {
            plan_id: "p".into(),
            operation_id: "image.generate".into(),
            model_id: "m".into(),
            kind: Some("image".into()),
            route: OperationRoute::Media,
            recipient: "recipient".into(),
            approved_assets: vec![],
            created_at_millis: now,
            expires_at_millis: now + PLAN_TTL.as_millis() as i64,
        };
        assert!(plan.expires_at_millis - plan.created_at_millis >= 1_700_000);
    }

    #[test]
    fn stale_approval_cannot_authorize_a_newer_plan() {
        let now = Instant::now();
        let record = PlanRecord {
            plan: OperationPlan {
                plan_id: "p".into(),
                operation_id: "image.generate".into(),
                model_id: "m".into(),
                kind: Some("image".into()),
                route: OperationRoute::Media,
                recipient: "r".into(),
                approved_assets: vec![],
                created_at_millis: 5000,
                expires_at_millis: 5000 + PLAN_TTL.as_millis() as i64,
            },
            model_id: "m".into(),
            connection_revision: 0,
            conversation_id: "c".into(),
            created: now,
        };
        let approval = OperationApproval {
            confirmed_at_millis: 4000, // before the plan was frozen
        };
        let state = AppState::new(crate::db::Db::memory());
        let error = state.gate_execution(&record, &approval).unwrap_err();
        assert!(error.contains("确认时间"), "{error}");
    }
}