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
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelEntry {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub base_url: String,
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
    pub id: Option<String>,
    pub name: String,
    pub persona: String,
    pub avatar: AvatarChange,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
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
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatEvent {
    pub permission: Option<crate::tool_permission::Permission>,
    pub control: Option<crate::memory::ControlOperation>,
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
}
pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
