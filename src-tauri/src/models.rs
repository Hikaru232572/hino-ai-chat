use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntry {
    pub id: String,
    pub provider_id: String,
    pub model_id: String,
    pub name: String,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub has_key: bool,
    pub models: Vec<ModelEntry>,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ModelInput {
    pub id: Option<String>,
    pub model_id: String,
    pub name: String,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInput {
    pub id: Option<String>,
    pub name: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub models: Vec<ModelInput>,
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelAliases {
    pub opus: String,
    pub sonnet: String,
    pub haiku: String,
    pub subagent: String,
    pub small_fast: String,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelCapabilities {
    pub vision: bool,
    pub image_gen: bool,
    pub thinking: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationCheck {
    pub key: String,
    pub status: String,
    pub message: String,
    pub latency_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelVerificationReport {
    pub sdk_version: String,
    pub overall_status: String,
    pub tested_at: String,
    pub checks: Vec<VerificationCheck>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AgentModelProfile {
    pub endpoint_tier: String,
    pub auth_mode: String,
    pub aliases: ModelAliases,
    pub capabilities: ModelCapabilities,
}

impl Default for AgentModelProfile {
    fn default() -> Self {
        Self {
            endpoint_tier: "anthropic_official".into(),
            auth_mode: "x-api-key".into(),
            aliases: ModelAliases::default(),
            capabilities: ModelCapabilities::default(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelEntry {
    #[serde(flatten)]
    pub profile: AgentModelProfile,
    pub latest_verification: Option<AgentModelVerificationReport>,
    pub id: String,
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub agent_compatible: bool,
    pub model_id: String,
    pub has_key: bool,
    pub verified: bool,
    pub active: bool,
    pub updated_at: String,
    pub effort: Option<String>,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelInput {
    #[serde(flatten)]
    pub profile: AgentModelProfile,
    pub id: Option<String>,
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub model_id: String,
    /// Absent keeps the stored key; an empty string explicitly stores no key.
    pub api_key: Option<String>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Bot {
    #[serde(default)]
    pub memory_mode: String,
    #[serde(default)]
    pub workspace: Option<String>,
    pub id: String,
    pub name: String,
    pub persona: String,
    pub has_avatar: bool,
    pub updated_at: String,
}
#[derive(Deserialize)]
#[serde(tag = "kind", content = "bytes", rename_all = "camelCase")]
pub enum AvatarChange {
    Keep,
    Remove,
    Replace(Vec<u8>),
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotInput {
    #[serde(default)]
    pub memory_mode: Option<String>,
    pub id: Option<String>,
    pub name: String,
    pub persona: String,
    pub avatar: AvatarChange,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    #[serde(default)]
    pub session_kind: String,
    #[serde(default)]
    pub agent_model_id: Option<String>,
    #[serde(default)]
    pub workspace: Option<String>,
    pub id: String,
    pub bot_id: String,
    pub title: String,
    pub model_entry_id: Option<String>,
    pub updated_at: String,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub media_type: String,
    pub byte_size: u64,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentRun {
    pub id: String,
    pub conversation_id: String,
    pub bot_id: String,
    pub assistant_message_id: String,
    pub engine: String,
    pub model_label: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_json: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MessageBlock {
    pub id: String,
    pub message_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub seq: i64,
    pub kind: String,
    pub status: String,
    pub payload: serde_json::Value,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub id: String,
    pub conversation_id: String,
    pub bot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    pub kind: String,
    pub title: String,
    pub mime_type: String,
    pub byte_size: u64,
    pub storage_path: String,
    pub source_kind: String,
    pub version: i64,
    pub created_at: String,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    pub turn_id: String,
    pub role: String,
    pub content: String,
    pub status: String,
    pub model_label: String,
    pub created_at: String,
    pub error: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<MessagePart>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_metadata: Option<NativeMessageMetadata>,
    #[serde(default)]
    pub blocks: Vec<MessageBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum MessagePart {
    Text { text: String },
    Image { asset_id: String, media_type: String, byte_size: u64 },
    Audio { asset_id: String, media_type: String, byte_size: u64 },
}

#[derive(Clone, Default, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NativeMessageMetadata {
    pub search_queries: Vec<String>,
    pub sources: Vec<NativeSource>,
    pub usage: Option<NativeUsage>,
    pub structured: Option<NativeStructuredStatus>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NativeSource {
    pub url: String,
    pub title: Option<String>,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NativeUsage {
    pub input_tokens: i64,
    pub output_tokens: i64,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NativeStructuredStatus {
    Valid,
    InvalidSchema,
    Partial,
    MalformedJson,
    SchemaMismatch,
    TextInstead,
}

pub enum NativeOutputPart {
    Text(String),
    Image { media_type: String, bytes: Vec<u8> },
    Audio { media_type: String, bytes: Vec<u8> },
}

#[derive(Clone, Copy, Default)]
pub enum NativeTurnStatus {
    #[default]
    Complete,
    Stopped,
    Truncated,
}

#[derive(Default)]
pub struct NativeOutput {
    pub parts: Vec<NativeOutputPart>,
    pub metadata: NativeMessageMetadata,
    pub status: NativeTurnStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMessageAsset {
    pub media_type: String,
    pub bytes: Vec<u8>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct WireMessage {
    pub role: String,
    pub content: String,
}
#[derive(Clone)]
pub struct Endpoint {
    pub url: String,
    pub model: String,
    pub key: String,
    pub label: String,
}
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConversationUsage {
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub output_tokens: u64,
    pub context_used: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_tokens: Option<u64>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatEvent {
    pub permission: Option<crate::tool_permission::Permission>,
    pub kind: String,
    pub request_id: String,
    pub conversation_id: String,
    pub message_id: String,
    pub delta: Option<String>,
    pub status: Option<String>,
    pub error: Option<String>,
    pub messages: Option<Vec<Message>>,
    pub notice: Option<crate::context::ContextNotice>,
    pub issue: Option<crate::context::ContextError>,
    pub submitted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network_started: Option<bool>,
    /// Monotonic per-run event sequence. The front end uses it to reject
    /// duplicated or out-of-order deliveries of the same stream event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<MessageBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<Artifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<ConversationUsage>,
}
pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
