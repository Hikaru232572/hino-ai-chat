use serde::{Deserialize, Serialize};

pub type Result<T> = std::result::Result<T, MemoryError>;
#[derive(Debug, PartialEq, Eq)]
pub enum MemoryError {
    Database,
    NotFound,
    InvalidInput,
    Conflict,
    Restricted,
    RequestBlocked(Vec<String>),
}
impl std::fmt::Display for MemoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "记忆数据操作失败：{self:?}")
    }
}
impl std::error::Error for MemoryError {}
impl From<rusqlite::Error> for MemoryError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Database
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotScope {
    pub(crate) id: String,
}
impl BotScope {
    pub fn id(&self) -> &str {
        &self.id
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Fact,
    Episode,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Epistemic {
    Asserted,
    Plan,
    Uncertain,
    Hypothetical,
    Roleplay,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryStatus {
    Active,
    Superseded,
    Pending,
    Invalid,
    Forgotten,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SupportKind {
    Full,
    Partial,
    Context,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyStatus {
    Locating,
    AwaitingConfirmation,
    BlockedUntilResolution,
    Applying,
    Applied,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryRef {
    pub id: String,
    pub revision: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TargetRef {
    Memory { id: String, revision: i64 },
    Message { id: String, revision: i64 },
}
impl From<MemoryRef> for TargetRef {
    fn from(m: MemoryRef) -> Self {
        Self::Memory {
            id: m.id,
            revision: m.revision,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceInput {
    Message {
        message_id: String,
        support: SupportKind,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryDraft {
    pub kind: MemoryKind,
    pub content: String,
    pub epistemic: Epistemic,
    pub topic_key: Option<String>,
    pub occurred_start: Option<String>,
    pub occurred_end: Option<String>,
    pub time_precision: String,
    pub time_zone: Option<String>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub sources: Vec<SourceInput>,
    pub algorithm_version: String,
}
impl MemoryDraft {
    pub fn fact(text: &str, sources: Vec<SourceInput>) -> Self {
        Self {
            kind: MemoryKind::Fact,
            content: text.into(),
            epistemic: Epistemic::Asserted,
            topic_key: None,
            occurred_start: None,
            occurred_end: None,
            time_precision: "unknown".into(),
            time_zone: None,
            valid_from: None,
            valid_to: None,
            sources,
            algorithm_version: "foundation-v1".into(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: String,
    pub bot_id: String,
    pub kind: MemoryKind,
    pub content: String,
    pub status: MemoryStatus,
    pub epistemic: Epistemic,
    pub topic_key: Option<String>,
    pub revision: i64,
    pub manual_lock: bool,
    pub created_at: String,
    pub updated_at: String,
    pub occurred_start: Option<String>,
    pub occurred_end: Option<String>,
    pub time_precision: String,
    pub time_zone: Option<String>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub origin: String,
    pub algorithm_version: String,
}
impl MemoryItem {
    pub fn reference(&self) -> MemoryRef {
        MemoryRef {
            id: self.id.clone(),
            revision: self.revision,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpectedVersions {
    pub privacy_epoch: i64,
    pub data_revision: i64,
}
#[derive(Debug)]
pub struct ValidatedPlan {
    pub(crate) scope: BotScope,
    pub(crate) draft: MemoryDraft,
    pub(crate) expected: ExpectedVersions,
    pub(crate) source_digests: Vec<(String, i64, String)>,
}
impl ValidatedPlan {
    pub fn expected_versions(&self) -> ExpectedVersions {
        self.expected
    }
}
#[derive(Debug)]
pub struct CommitReceipt {
    pub memory: MemoryItem,
    pub versions: ExpectedVersions,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MutationReceipt {
    pub operation_id: String,
    pub status: PrivacyStatus,
    pub affected_ids: Vec<String>,
    pub versions: ExpectedVersions,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum UserMutation {
    Restore {
        operation_id: String,
        draft: MemoryDraft,
    },
    ConfirmRemember {
        operation_id: String,
        draft: MemoryDraft,
    },
    CorrectSource {
        operation_id: String,
        message_id: String,
        revision: i64,
        draft: MemoryDraft,
    },
    Transition {
        operation_id: String,
        target: MemoryRef,
        draft: MemoryDraft,
        state_change: bool,
    },
    Add {
        operation_id: String,
        draft: MemoryDraft,
    },
    Correct {
        operation_id: String,
        target: MemoryRef,
        content: String,
    },
    Delete {
        operation_id: String,
        target: MemoryRef,
    },
    RemoveSource {
        operation_id: String,
        message_id: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingPrivacyOperation {
    pub operation_id: String,
    pub revision: i64,
    pub status: PrivacyStatus,
    pub candidates: Vec<TargetRef>,
    pub scope_unknown: bool,
    pub failure_code: Option<String>,
}
pub struct ReadRequest {
    pub memory_ids: Vec<String>,
    pub message_ids: Vec<String>,
    pub limit: usize,
}
impl Default for ReadRequest {
    fn default() -> Self {
        Self {
            memory_ids: vec![],
            message_ids: vec![],
            limit: 50,
        }
    }
}
#[derive(Debug)]
pub struct SourceMessage {
    pub id: String,
    pub conversation_id: String,
    pub role: String,
    pub content: String,
    pub revision: i64,
}
/// Provenance only: no duplicate raw message body. Local management may inspect blocked sources.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceRef {
    pub source_ref: String,
    pub source_kind: String,
    pub live_message_id: Option<String>,
    pub conversation_ref: Option<String>,
    pub source_time: String,
    pub support: SupportKind,
    pub state: String,
}
#[derive(Debug)]
pub struct MemoryView {
    pub versions: ExpectedVersions,
    pub memories: Vec<MemoryItem>,
    pub messages: Vec<SourceMessage>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryCursor {
    pub bot_id: String,
    pub query_digest: String,
    pub versions: ExpectedVersions,
    pub before: i64,
    pub index_revision: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryPage {
    pub items: Vec<MemoryItem>,
    pub next: Option<MemoryCursor>,
    pub versions: ExpectedVersions,
    pub index_pending: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecallItem {
    pub memory: MemoryItem,
    pub sources: Vec<SourceRef>,
    pub score: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecallSet {
    pub items: Vec<RecallItem>,
    pub versions: ExpectedVersions,
    pub index_pending: bool,
}
