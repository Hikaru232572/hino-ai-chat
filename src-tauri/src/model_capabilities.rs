//! Host-side resolution of a model selection into effective operations.
//!
//! This is the authority the UI consults and the gate every operation request
//! must pass again: an operation is only shown or executed when its route
//! survives host policy. Resolution never performs network calls, never
//! returns credentials, never invents verification, and never opens an
//! operation from a model name. Catalog evidence is only the *declared*
//! status; runtime verification happens separately and updates the snapshot.
use crate::{agent_models::RuntimeModel, chat::AppState, magpie::MagpieModel};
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

/// Catalog endpoint type -> the single operation it enables (mirrors the
/// front-end mapping and is the only place a new endpoint type is recognized).
fn endpoint_type_operation(endpoint_type: &str) -> Option<&'static str> {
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
        route: OperationRoute::Media,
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
                if is_chat {
                    operations.push(available_agent(TOOL_CALL));
                } else {
                    operations.push(unavailable(TOOL_CALL, "仅聊天模型可参与工具调用。"));
                }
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

fn resolve_manual(model: &RuntimeModel) -> CapabilitySnapshot {
    // Manual (non-Magpie) connections: the model name is weak evidence only.
    // We never open media or native routes from a name; only the Agent chat
    // path and tool-call route are available, marked declared-not-verified.
    let operations = all_operation_ids()
        .iter()
        .map(|operation_id| match *operation_id {
            CHAT_GENERATE => available_agent(CHAT_GENERATE),
            TOOL_CALL => available_agent(TOOL_CALL),
            FILE_UNDERSTAND => unavailable(
                FILE_UNDERSTAND,
                "直连连接未验证文件理解能力，请先在模型设置中验证。",
            ),
            _ => unavailable(*operation_id, "直连模型未声明此操作，需单独验证或选择原生路线。"),
        })
        .collect::<Vec<_>>();
    CapabilitySnapshot {
        model_id: model.model.clone(),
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
        let model = self.with_db(|db| db.agent_model_config(model_id))?;
        if model.magpie.is_some() {
            let status = self.magpie_status()?;
            let url = status
                .url
                .clone()
                .ok_or("Magpie 未返回网关地址，请先测试连接。")?;
            let config = self.with_db(|db| db.magpie_config())?;
            let metadata = self
                .with_db(|db| db.magpie_model_metadata(&url, &model.model))?
                .ok_or("该模型已不在此 Magpie 目录中，请刷新后重试。")?;
            Ok(resolve_magpie(
                &metadata,
                config.revision,
                status.media_error.clone(),
            ))
        } else {
            Ok(resolve_manual(&model))
        }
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
        assert_eq!(synthesize.route, OperationRoute::Media);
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