//! Host-side resolution of a model selection into effective operations.
//!
//! This is the authority the UI consults and the gate every operation request
//! must pass again: an operation is only shown or executed when its route
//! survives host policy. Resolution never performs network calls, never
//! returns credentials, never invents verification, and never opens an
//! operation from a model name. Catalog evidence is only the *declared*
//! status; runtime verification happens separately and updates the snapshot.
use crate::{chat::AppState, magpie::MagpieModel, models::AgentModelEntry};
use serde::Serialize;
use std::collections::BTreeSet;

/// Operation ids defined by the architecture (first batch). Speech uses the
/// `speech.synthesize` name; other ids follow the report's §3.3 list.
pub const CHAT_GENERATE: &str = "chat.generate";
pub const IMAGE_GENERATE: &str = "image.generate";
pub const IMAGE_EDIT: &str = "image.edit";
pub const VIDEO_GENERATE: &str = "video.generate";
pub const VIDEO_UNDERSTAND: &str = "video.understand";
pub const SPEECH_SYNTHESIZE: &str = "speech.synthesize";
pub const SPEECH_TRANSCRIBE: &str = "speech.transcribe";
pub const REALTIME_SESSION: &str = "realtime.session";
pub const FILE_UNDERSTAND: &str = "file.understand";
pub const SEARCH_NATIVE: &str = "search.native";
pub const TOOL_CALL: &str = "tool.call";
pub const NATIVE_GENERATE: &str = "native.generate";
pub const CHAT_STRUCTURED: &str = "chat.structured";
pub const EXTERNAL_MCP: &str = "mcp.external";
pub const NATIVE_IMAGE_OUTPUT: &str = "native.imageOutput";
pub const NATIVE_REASONING: &str = "native.reasoning";

pub(crate) const MEDIA_OPERATIONS: [&str; 3] = [IMAGE_GENERATE, IMAGE_EDIT, VIDEO_GENERATE];

/// Catalog endpoint type -> the single operation it enables (mirrors the
/// front-end mapping and is the only place a new endpoint type is recognized).
pub(crate) fn endpoint_type_operation(endpoint_type: &str) -> Option<&'static str> {
    match endpoint_type {
        "image-generation" => Some(IMAGE_GENERATE),
        "image-edit" => Some(IMAGE_EDIT),
        "openai-video" => Some(VIDEO_GENERATE),
        "speech-transcription" | "audio-transcription" => Some(SPEECH_TRANSCRIBE),
        "speech-generation" | "audio-generation" | "text-to-speech" => Some(SPEECH_SYNTHESIZE),
        "realtime" | "realtime-session" => Some(REALTIME_SESSION),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OperationState {
    /// The host has verified this exact connection/model/operation/load.
    Verified,
    /// The catalog or adapter declares it, not yet runtime-verified.
    Declared,
    /// Explicitly not available for this selection with a user-facing reason.
    Unavailable,
    /// The model exists but no route can be derived; never auto-enabled.
    Unknown,
    /// Restricted by configuration or quota; the reason explains it.
    Restricted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OperationRoute {
    Agent,
    Media,
    Native,
    Speech,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OperationOrigin {
    /// The model itself performs the operation natively.
    Model,
    /// Supplier-hosted tool or media service.
    Provider,
    /// Hino-local or SDK built-in tool.
    Local,
    /// External MCP or another service.
    External,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationCapability {
    pub operation_id: String,
    pub available: bool,
    pub status: OperationState,
    pub route: OperationRoute,
    pub origin: OperationOrigin,
    /// User-facing reason when unavailable or restricted.
    pub reason: Option<String>,
    /// Catalog endpoint types that map to this operation (media entries).
    pub declared_endpoint_types: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitySnapshot {
    pub model_id: String,
    pub kind: Option<String>,
    pub is_chat: bool,
    pub operations: Vec<OperationCapability>,
    /// Magpie gateway revision this snapshot was resolved against; the UI and
    /// calls use it to reject stale snapshots.
    pub connection_revision: i64,
    /// Media discovery gap on this connection (chat stays available).
    pub media_error: Option<String>,
}

fn unavailable(operation_id: &str, reason: impl Into<String>) -> OperationCapability {
    OperationCapability {
        operation_id: operation_id.to_string(),
        available: false,
        status: OperationState::Unavailable,
        route: OperationRoute::None,
        origin: OperationOrigin::Model,
        reason: Some(reason.into()),
        declared_endpoint_types: Vec::new(),
    }
}

fn unknown(operation_id: &str, reason: impl Into<String>) -> OperationCapability {
    OperationCapability {
        operation_id: operation_id.to_string(),
        available: false,
        status: OperationState::Unknown,
        route: OperationRoute::None,
        origin: OperationOrigin::Model,
        reason: Some(reason.into()),
        declared_endpoint_types: Vec::new(),
    }
}

fn available_agent(operation_id: &str) -> OperationCapability {
    OperationCapability {
        operation_id: operation_id.to_string(),
        available: true,
        status: OperationState::Declared,
        route: OperationRoute::Agent,
        origin: OperationOrigin::Model,
        reason: None,
        declared_endpoint_types: Vec::new(),
    }
}

fn available_media(operation_id: &str, types: &[String]) -> OperationCapability {
    OperationCapability {
        operation_id: operation_id.to_string(),
        available: true,
        status: OperationState::Declared,
        route: if matches!(operation_id, SPEECH_SYNTHESIZE | SPEECH_TRANSCRIBE | REALTIME_SESSION) {
            OperationRoute::Speech
        } else {
            OperationRoute::Media
        },
        origin: OperationOrigin::Provider,
        reason: None,
        declared_endpoint_types: types.to_vec(),
    }
}

/// The fixed full operation list for this release, in display order.
fn all_operation_ids() -> &'static [&'static str; 11] {
    &[
        CHAT_GENERATE,
        IMAGE_GENERATE,
        IMAGE_EDIT,
        VIDEO_GENERATE,
        VIDEO_UNDERSTAND,
        SPEECH_SYNTHESIZE,
        SPEECH_TRANSCRIBE,
        REALTIME_SESSION,
        FILE_UNDERSTAND,
        SEARCH_NATIVE,
        TOOL_CALL,
    ]
}

pub(crate) fn resolve_magpie(
    model: &MagpieModel,
    connection_revision: i64,
    media_error: Option<String>,
) -> CapabilitySnapshot {
    let is_chat = model.is_chat();
    let kind = model.kind.clone();
    let declared: BTreeSet<&str> = model
        .supported_endpoint_types
        .iter()
        .map(String::as_str)
        .collect();
    let unknown_types: Vec<String> = declared
        .iter()
        .filter(|t| endpoint_type_operation(t).is_none())
        .map(|t| (*t).to_string())
        .collect();
    let unknown_kind = !is_chat
        && kind.as_deref() != Some("image")
        && kind.as_deref() != Some("video")
        && kind.as_deref() != Some("audio");

    let mut operations = Vec::new();
    for operation_id in all_operation_ids() {
        if unknown_kind {
            operations.push(unknown(
                operation_id,
                format!(
                    "目录类别“{}”尚未映射任何操作，请等待适配或选择已支持的模型。",
                    kind.as_deref().unwrap_or("未知")
                ),
            ));
            continue;
        }
        match *operation_id {
            CHAT_GENERATE => {
                if is_chat {
                    operations.push(available_agent(CHAT_GENERATE));
                } else {
                    operations.push(unavailable(
                        CHAT_GENERATE,
                        "该目录条目不是聊天模型，不能用于 Agent 对话。",
                    ));
                }
            }
            TOOL_CALL => {
                operations.push(match (is_chat, model.routing_group, model.tool_call) {
                    (false, _, _) => unavailable(TOOL_CALL, "仅聊天模型可参与工具调用。"),
                    (_, _, Some(false)) => unavailable(TOOL_CALL, "此目录条目未开放工具调用。"),
                    (true, false, Some(true)) => available_agent(TOOL_CALL),
                    _ => unknown(TOOL_CALL, "当前接收方的工具调用能力尚未确认。"),
                });
            }
            FILE_UNDERSTAND => {
                operations.push(unavailable(
                    FILE_UNDERSTAND,
                    "文件理解按当前连接与模型实际声明开放，本目录未单独声明。",
                ));
            }
            SEARCH_NATIVE => {
                operations.push(unavailable(
                    SEARCH_NATIVE,
                    "原生搜索只有在供应商实际执行并返回来源时才开放。",
                ));
            }
            VIDEO_UNDERSTAND => {
                operations.push(unavailable(
                    VIDEO_UNDERSTAND,
                    "视频直接理解需要当前模型、传输入口和文件引用同时可用，目录未声明。",
                ));
            }
            IMAGE_GENERATE | IMAGE_EDIT | VIDEO_GENERATE
            | SPEECH_SYNTHESIZE | SPEECH_TRANSCRIBE | REALTIME_SESSION => {
                if is_chat {
                    operations.push(unavailable(
                        operation_id,
                        "聊天模型不承担独立媒体与语音操作，请选择专用模型。",
                    ));
                    continue;
                }
                let mapped: Vec<String> = declared
                    .iter()
                    .filter(|t| endpoint_type_operation(t) == Some(*operation_id))
                    .map(|t| (*t).to_string())
                    .collect();
                if mapped.is_empty() {
                    operations.push(unavailable(
                        operation_id,
                        "该媒体模型未声明此操作。",
                    ));
                } else {
                    operations.push(available_media(operation_id, &mapped));
                }
            }
            _ => {
                operations.push(unknown(operation_id, "该操作尚未在宿主注册。"));
            }
        }
    }
    // Unmapped declared endpoint types surface as explicit unknown operations.
    for endpoint_type in unknown_types {
        operations.push(OperationCapability {
            operation_id: format!("endpoint.{endpoint_type}"),
            available: false,
            status: OperationState::Unknown,
            route: OperationRoute::None,
            origin: OperationOrigin::Provider,
            reason: Some(format!(
                "已声明端点类型 {endpoint_type}，但 Hino 尚未映射对应操作。"
            )),
            declared_endpoint_types: vec![endpoint_type],
        });
    }
    CapabilitySnapshot {
        model_id: model.id.clone(),
        kind,
        is_chat,
        operations,
        connection_revision,
        media_error,
    }
}

fn resolve_manual(model: &AgentModelEntry) -> CapabilitySnapshot {
    if model.provider == "custom" && crate::native::is_native_url(&model.base_url) {
        let operations = [
            NATIVE_GENERATE, CHAT_STRUCTURED, SEARCH_NATIVE, "image.understand", "audio.understand",
            VIDEO_UNDERSTAND, FILE_UNDERSTAND, NATIVE_IMAGE_OUTPUT, NATIVE_REASONING,
        ].into_iter().map(|operation| {
            let mut capability = available_agent(operation);
            capability.route = OperationRoute::Native;
            capability
        }).collect();
        return CapabilitySnapshot {
            model_id: model.model_id.clone(),
            kind: Some("native".into()),
            is_chat: false,
            operations,
            connection_revision: 0,
            media_error: None,
        };
    }
    // Manual (non-Magpie) connections: the model name is weak evidence only.
    // We never open media or native routes from a name; only the Agent chat
    // path and tool-call route are available, marked declared-not-verified.
    let operations = all_operation_ids()
        .iter()
        .map(|operation_id| match *operation_id {
            CHAT_GENERATE => available_agent(CHAT_GENERATE),
            TOOL_CALL if model.verified => available_agent(TOOL_CALL),
            TOOL_CALL => unknown(TOOL_CALL, "当前连接的工具调用能力尚未确认。"),
            FILE_UNDERSTAND => unavailable(
                FILE_UNDERSTAND,
                "直连连接未验证文件理解能力，请先在模型设置中验证。",
            ),
            _ => unavailable(*operation_id, "直连模型未声明此操作，需单独验证或选择原生路线。"),
        })
        .collect::<Vec<_>>();
    CapabilitySnapshot {
        model_id: model.model_id.clone(),
        kind: None,
        is_chat: true,
        operations,
        connection_revision: 0,
        media_error: None,
    }
}

impl AppState {
    /// Resolve the effective capabilities for a model selection.
    ///
    /// `model_id` is the `agent_models.id` (entry) of a saved model. This
    /// never sends network traffic; it reads the persisted catalog cache and
    /// the connection revision that the caller must re-validate before any
    /// operation actually ships.
    pub fn resolve_capabilities(&self, model_id: &str) -> Result<CapabilitySnapshot, String> {
        let model = self.with_db(|db| db.agent_models())?.into_iter()
            .find(|entry| entry.id == model_id)
            .ok_or("模型不存在，请刷新。")?;
        if model.provider == "magpie" {
            self.resolve_magpie_entry(&model.model_id, Some(&model.base_url))
        } else {
            Ok(resolve_manual(&model))
        }
    }

    pub(crate) fn resolve_magpie_entry(
        &self,
        model_id: &str,
        saved_url: Option<&str>,
    ) -> Result<CapabilitySnapshot, String> {
        let status = self.magpie_status()?;
        if saved_url.is_some() && saved_url != status.url.as_deref() {
            return Err("Magpie 网关地址已变化，请重新选择模型。".into());
        }
        let model = status.models.iter().find(|model| model.id == model_id)
            .ok_or("该模型已不在此 Magpie 目录中，请刷新后重试。")?;
        Ok(resolve_magpie(model, status.connection_revision, status.media_error))
    }

    pub(crate) fn operation_enabled(&self, operation: &str) -> bool {
        cfg!(debug_assertions) && std::env::var("HINO_MODEL_OPERATIONS").is_ok_and(|value| {
            value.split(',').any(|enabled| enabled.trim() == operation)
        })
    }

    pub(crate) fn media_operations_enabled(&self) -> bool {
        MEDIA_OPERATIONS.iter().any(|operation| self.operation_enabled(operation))
    }

    pub(crate) fn desktop_capabilities(&self, mut snapshot: CapabilitySnapshot) -> CapabilitySnapshot {
        for operation in &mut snapshot.operations {
            if matches!(operation.route, OperationRoute::Media | OperationRoute::Native | OperationRoute::Speech)
                && (!self.operation_enabled(&operation.operation_id)
                    || operation.route == OperationRoute::Native && !self.operation_enabled(NATIVE_GENERATE)
                    || operation.operation_id == REALTIME_SESSION && !crate::realtime_operations::enabled(self))
            {
                operation.available = false;
                operation.status = OperationState::Restricted;
                operation.reason = Some("此实验性操作未在当前运行环境启用。".into());
            }
        }
        snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::magpie::MagpieModel;

    fn chat_model() -> MagpieModel {
        MagpieModel {
            id: "auto/chat-flash".into(),
            name: "Chat Flash".into(),
            provider: Some("vendor".into()),
            routing_group: true,
            reasoning: Some(true),
            supported_efforts: vec!["low".into(), "high".into()],
            available_efforts: vec!["low".into(), "high".into()],
            input_modalities: vec!["text".into(), "image".into()],
            output_modalities: vec!["text".into()],
            context_window: Some(200_000),
            max_output_tokens: Some(16_000),
            tool_call: Some(true),
            kind: None,
            native_endpoints: Some(true),
            supported_endpoint_types: Vec::new(),
        }
    }

    fn image_model() -> MagpieModel {
        let mut model = chat_model();
        model.id = "workbuddy/hunyuan-image-alpha".into();
        model.name = "Hunyuan Image Alpha".into();
        model.kind = Some("image".into());
        model.routing_group = false;
        model.input_modalities = vec!["text".into(), "image".into()];
        model.output_modalities = vec!["image".into()];
        model.tool_call = None;
        model.reasoning = None;
        model.supported_endpoint_types = vec!["image-generation".into(), "image-edit".into()];
        model
    }

    fn video_model() -> MagpieModel {
        let mut model = chat_model();
        model.id = "workbuddy/kling-video-v3".into();
        model.name = "Kling Video V3".into();
        model.kind = Some("video".into());
        model.routing_group = false;
        model.output_modalities = vec!["video".into()];
        model.tool_call = None;
        model.reasoning = None;
        model.supported_endpoint_types = vec!["openai-video".into()];
        model
    }

    fn find<'a>(snapshot: &'a CapabilitySnapshot, id: &str) -> &'a OperationCapability {
        snapshot
            .operations
            .iter()
            .find(|op| op.operation_id == id)
            .unwrap_or_else(|| panic!("operation {id} missing"))
    }

    #[test]
    fn chat_model_never_advertises_media_routes() {
        let snapshot = resolve_magpie(&chat_model(), 3, None);
        assert!(find(&snapshot, CHAT_GENERATE).available);
        assert_eq!(find(&snapshot, CHAT_GENERATE).route, OperationRoute::Agent);
        assert!(!find(&snapshot, IMAGE_GENERATE).available);
        assert!(
            find(&snapshot, IMAGE_GENERATE)
                .reason
                .as_deref()
                .unwrap()
                .contains("媒体")
        );
        assert!(!find(&snapshot, VIDEO_UNDERSTAND).available);
        assert_eq!(snapshot.connection_revision, 3);
    }

    #[test]
    fn image_model_maps_declared_endpoints_and_keeps_chat_closed() {
        let snapshot = resolve_magpie(&image_model(), 1, None);
        assert!(find(&snapshot, IMAGE_GENERATE).available);
        assert_eq!(
            find(&snapshot, IMAGE_GENERATE).declared_endpoint_types,
            ["image-generation"]
        );
        assert!(find(&snapshot, IMAGE_EDIT).available);
        assert!(!find(&snapshot, VIDEO_GENERATE).available);
        assert!(!find(&snapshot, CHAT_GENERATE).available);
        assert!(
            find(&snapshot, CHAT_GENERATE)
                .reason
                .as_deref()
                .unwrap()
                .contains("聊天模型")
        );
    }

    #[test]
    fn video_model_and_unmapped_endpoint_types_stay_explicit() {
        let snapshot = resolve_magpie(&video_model(), 1, None);
        assert!(find(&snapshot, VIDEO_GENERATE).available);
        let mut unknown = video_model();
        unknown.supported_endpoint_types = vec!["something-future".into()];
        let snapshot = resolve_magpie(&unknown, 1, None);
        assert!(!find(&snapshot, VIDEO_GENERATE).available);
        let endpoint_op = snapshot
            .operations
            .iter()
            .find(|op| op.operation_id == "endpoint.something-future")
            .expect("unmapped endpoint type surfaces explicitly");
        assert_eq!(endpoint_op.status, OperationState::Unknown);
    }

    #[test]
    fn audio_model_without_declarations_reports_unavailable_not_fabricated() {
        let mut audio = image_model();
        audio.kind = Some("audio".into());
        audio.supported_endpoint_types = Vec::new();
        let snapshot = resolve_magpie(&audio, 1, None);
        assert!(!find(&snapshot, SPEECH_SYNTHESIZE).available);
        assert_eq!(
            find(&snapshot, SPEECH_SYNTHESIZE).status,
            OperationState::Unavailable
        );
        assert_eq!(
            find(&snapshot, SPEECH_TRANSCRIBE).status,
            OperationState::Unavailable
        );
    }

    #[test]
    fn speech_endpoint_types_map_to_speech_operations() {
        let mut audio = image_model();
        audio.kind = Some("audio".into());
        audio.supported_endpoint_types = vec![
            "speech-transcription".into(),
            "speech-generation".into(),
        ];
        let snapshot = resolve_magpie(&audio, 1, None);
        let synthesize = find(&snapshot, SPEECH_SYNTHESIZE);
        assert!(synthesize.available);
        assert_eq!(synthesize.status, OperationState::Declared);
        assert_eq!(synthesize.route, OperationRoute::Speech);
        let transcribe = find(&snapshot, SPEECH_TRANSCRIBE);
        assert!(transcribe.available);
        assert_eq!(
            find(&snapshot, REALTIME_SESSION).status,
            OperationState::Unavailable
        );
    }

    #[test]
    fn realtime_endpoint_type_maps_to_realtime_session() {
        let mut audio = image_model();
        audio.kind = Some("audio".into());
        audio.supported_endpoint_types = vec!["realtime".into()];
        let snapshot = resolve_magpie(&audio, 1, None);
        let realtime = find(&snapshot, REALTIME_SESSION);
        assert!(realtime.available);
        assert_eq!(realtime.declared_endpoint_types, vec!["realtime"]);
    }

    #[test]
    fn media_gap_is_reported_without_failing_chat() {
        let snapshot = resolve_magpie(&chat_model(), 1, Some("旧网关不支持媒体目录".into()));
        assert!(find(&snapshot, CHAT_GENERATE).available);
        assert_eq!(
            snapshot.media_error.as_deref(),
            Some("旧网关不支持媒体目录")
        );
        let media = find(&snapshot, IMAGE_GENERATE);
        assert!(media.reason.as_deref().unwrap().contains("媒体"));
    }

    #[test]
    fn resolution_uses_declarations_not_names() {
        let a = resolve_magpie(&image_model(), 1, None);
        let mut renamed = image_model();
        renamed.id = "gemini-native-image".into();
        let b = resolve_magpie(&renamed, 1, None);
        let key = |s: &CapabilitySnapshot| {
            s.operations
                .iter()
                .map(|op| {
                    (
                        op.operation_id.clone(),
                        op.available,
                        format!("{:?}", op.route),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(key(&a), key(&b));
    }
}
