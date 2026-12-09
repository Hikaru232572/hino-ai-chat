export interface ModelEntry {
  id: string;
  providerId: string;
  modelId: string;
  name: string;
}
export interface MemorySettingsStatus {
  bot_id: string;
  enabled: boolean;
  model_entry_id: string | null;
  auto_from_seq: number | null;
  budget_day: string;
  budget: { attempts: number; input_reserved: number; output_reserved: number };
  jobs: MemoryJobStatus[];
  ranges?: {
    position?: number;
    conversation_id: string;
    title: string;
    first_seq: number;
    last_seq: number;
    message_count: number;
  }[];
  paused_reason?: string | null;
  live_expires_at?: number | null;
}
export interface MemoryRemoteAuthorization {
  recipient: string;
  model_label: string;
  confirmation: string;
  expires_at: number | null;
}
export interface MemoryJobStatus {
  job_id: string;
  conversation_id: string;
  lane: string;
  from_seq: number;
  to_seq: number;
  status: string;
  error_code: string | null;
  retry_count: number;
  next_run: number;
}
export interface Provider {
  id: string;
  name: string;
  baseUrl: string;
  hasKey: boolean;
  models: ModelEntry[];
}
export type AgentProvider = "claude" | "deepseek" | "ollama" | "custom";
export interface AgentModel {
  id: string;
  name: string;
  provider: AgentProvider | "magpie";
  baseUrl: string;
  agentCompatible: boolean;
  modelId: string;
  hasKey: boolean;
  verified: boolean;
  active: boolean;
  updatedAt: string;
  effort: string | null;
}
export interface MagpieModel {
  id: string;
  name: string;
  provider: string | null;
  routingGroup: boolean;
  reasoning: boolean | null;
  supportedEfforts: string[];
  availableEfforts: string[];
  inputModalities: string[];
  outputModalities: string[];
  contextWindow: number | null;
  maxOutputTokens: number | null;
  toolCall: boolean | null;
  /** Operation category reported by the gateway (`image`, `video`, …); absent = chat model. */
  kind: string | null;
  /** Explicit pass-through declaration; null = unknown. */
  nativeEndpoints: boolean | null;
  /** Operation endpoint types declared for media entries. */
  supportedEndpointTypes: string[];
  /** Whether this entry may be used as the chat Agent model. */
  isChat: boolean;
}
export interface MagpieStatus {
  manualUrl: string | null;
  hasKey: boolean;
  state: "unchecked" | "offline" | "wrongService" | "unauthorized" | "unavailable" | "connected";
  url: string | null;
  version: string | null;
  error: string | null;
  models: MagpieModel[];
  refreshedAt: string | null;
  connectionRevision: number;
  /** Present when the gateway answered chat but media discovery is unavailable. */
  mediaError?: string | null;
}
export type OperationState =
  | "verified"
  | "declared"
  | "unavailable"
  | "unknown"
  | "restricted";
export type OperationRoute = "agent" | "media" | "native" | "speech" | "none";
export type OperationOrigin = "model" | "provider" | "local" | "external";
export interface OperationCapability {
  operationId: string;
  available: boolean;
  status: OperationState;
  route: OperationRoute;
  origin: OperationOrigin;
  reason: string | null;
  declaredEndpointTypes: string[];
}
export interface CapabilitySnapshot {
  modelId: string;
  kind: string | null;
  isChat: boolean;
  operations: OperationCapability[];
  connectionRevision: number;
  mediaError: string | null;
}
export type MediaJobStatus =
  | "prepared"
  | "submitting"
  | "accepted"
  | "queued"
  | "running"
  | "ready"
  | "downloading"
  | "committed"
  | "submissionUnknown"
  | "stoppedLocally"
  | "cancelledUpstream"
  | "expired"
  | "revoked"
  | "failed"
  | "cancelled";
export interface MediaJob {
  id: string;
  botId: string;
  conversationId: string;
  messageId: string | null;
  operationId: string;
  planId: string;
  modelRef: string;
  status: MediaJobStatus;
  remoteTaskId: string | null;
  assetPaths: string[];
  outputPath: string | null;
  retryCount: number;
  error: string | null;
  createdAt: string;
  updatedAt: string;
  approvedAtMillis: number;
}
export const mediaJobLabels: Record<MediaJobStatus, string> = {
  prepared: "准备中",
  submitting: "提交中",
  accepted: "已受理",
  queued: "排队中",
  running: "生成中",
  ready: "已完成",
  downloading: "下载中",
  committed: "已保存",
  submissionUnknown: "受理情况未知",
  stoppedLocally: "已停止本地等待",
  cancelledUpstream: "供应商已取消",
  expired: "已过期",
  revoked: "素材授权已撤回",
  failed: "失败",
  cancelled: "已取消",
};
export interface OperationPlan {
  planId: string;
  operationId: string;
  modelId: string;
  recipient: string;
  prompt: string;
  approvedAssets: { assetId: string; name: string }[];
  expiresAtMillis: number;
}
export interface MediaRouteOption {
  modelRef: string;
  modelName: string;
  operationId: string;
}
export interface InteractiveRoute extends MediaRouteOption {
  search: boolean;
  structured: boolean;
  imageOutput: boolean;
  reasoning: boolean;
  continuation: boolean;
  inlineMimes: string[];
}
export interface RealtimeRoute {
  modelRef: string;
  modelName: string;
}
export type RealtimeEvent =
  | { kind: "ready" | "closed" }
  | { kind: "audio"; bytes: number[] }
  | { kind: "transcript"; role: "user" | "assistant"; delta: string }
  | { kind: "error"; message: string };
export interface InteractiveOperation {
  conversationId: string;
  modelRef: string;
  operationId: string;
  prompt: string;
  assetIds: string[];
  search: boolean;
  schema: unknown;
  imageOutput: boolean;
  reasoning: string | null;
  continueNative: boolean;
  language: string | null;
  voice: string | null;
}
export type MessagePart =
  | { kind: "text"; text: string }
  | { kind: "image" | "audio"; assetId: string; mediaType: string; byteSize: number };
export interface NativeMessageMetadata {
  searchQueries: string[];
  sources: { url: string; title?: string | null }[];
  usage?: { inputTokens: number; outputTokens: number } | null;
  structured?: "valid" | "invalidSchema" | "partial" | "malformedJson" | "schemaMismatch" | "textInstead" | null;
}
export interface AgentModelInput {
  id?: string;
  name: string;
  provider: AgentProvider;
  baseUrl: string;
  modelId: string;
  apiKey?: string;
}
export interface ImportItem {
  name: string;
  source: string;
  target: string;
  conflict: boolean;
  kind: "file" | "dir" | "merge" | "copy";
}
export interface ImportCategory {
  id: string;
  label: string;
  items: ImportItem[];
}
export interface ImportSkip {
  path: string;
  reason: string;
}
export interface ImportPreview {
  sourceRoot: string;
  categories: ImportCategory[];
  skipped: ImportSkip[];
}
export interface ImportSelection {
  categories: string[];
  overwrite: boolean;
}
export interface ImportResult {
  category: string;
  name: string;
  action: "imported" | "overwritten" | "merged";
  target: string;
}
export interface WrittenInventory {
  skills: number;
  agents: number;
  commands: number;
  plugins: number;
  rules: number;
  claudeMd: boolean;
  hooks: number;
  mcp: number;
}
export interface ImportReport {
  imported: ImportResult[];
  skipped: ImportSkip[];
  written: WrittenInventory;
}
export interface ProviderInput {
  id?: string;
  name: string;
  baseUrl: string;
  apiKey?: string;
  models: { id?: string; modelId: string; name: string }[];
}
export interface Conversation {
  id: string;
  botId: string;
  title: string;
  modelEntryId: string | null;
  updatedAt: string;
}
export interface Attachment {
  id: string;
  name: string;
  mediaType: string;
  byteSize: number;
}
export interface AttachmentLocation {
  botId: string;
  attachmentId: string;
  conversationId?: string;
  draftId?: string;
}
export type AttachmentPreview =
  | { kind: "image"; mime: string; base64: string; pageCount?: number }
  | { kind: "text"; text: string }
  | { kind: "sheet"; sheets: string[]; sheet: string; rows: string[][] };
export interface AttachmentImportResult {
  path: string;
  attachment?: Attachment;
  error?: string;
}
export interface AttachmentSubmission {
  attachmentIds?: string[];
  attachmentDraftId?: string;
  attachmentSubmissionId?: string;
  retryTurnId?: string;
}
export interface Message {
  parts?: MessagePart[];
  nativeMetadata?: NativeMessageMetadata | null;
  id: string;
  conversationId: string;
  turnId: string;
  role: "user" | "assistant";
  content: string;
  status: string;
  modelLabel: string;
  createdAt: string;
  error: string | null;
  attachments?: Attachment[];
}
export type Theme = "system" | "light" | "dark";
export type AgentPermissionMode =
  | "requestApproval"
  | "assistApproval"
  | "fullAccess";
export interface Snapshot {
  legacyMemoryEnabled?: boolean;
  bots: Bot[];
  lastBotId: string;
  lastConversations: Record<string, string>;
  providers: Provider[];
  conversations: Conversation[];
  theme: Theme;
  agentPermissionMode?: AgentPermissionMode;
  lastConversationId: string | null;
}
export interface Bot {
  id: string;
  name: string;
  persona: string;
  hasAvatar: boolean;
  updatedAt: string;
}
export type AvatarChange =
  { kind: "keep" } | { kind: "remove" } | { kind: "replace"; bytes: number[] };
export interface BotInput {
  id?: string;
  name: string;
  persona: string;
  avatar: AvatarChange;
}
export interface AskQuestion {
  question: string;
  header?: string;
  options: { label: string; description?: string }[];
  multiSelect?: boolean;
}
export type ToolPermissionAction =
  | { kind: "delegate_codex"; task: string; project_path: string }
  | { kind: "media_task"; plan: OperationPlan }
  | { kind: "create_reminder"; message: string; at: string }
  | { kind: "cancel_reminder"; id: string }
  | {
      kind: "native_tool";
      tool_name: string;
      input: Record<string, unknown>;
      tool_use_id?: string;
    }
  | { kind: "ask"; questions: AskQuestion[]; tool_use_id?: string }
  | { kind: "plan"; plan: string | null; tool_use_id?: string };
export interface ToolPermission {
  id: string;
  action: ToolPermissionAction;
}
export type CodexTaskStatus =
  | "queued"
  | "running"
  | "completed"
  | "failed"
  | "interrupted"
  | "cancelled";
export interface CodexTask {
  id: string;
  botId: string;
  conversationId: string;
  task: string;
  projectPath: string;
  status: CodexTaskStatus;
  createdAt: string;
  updatedAt: string;
  result: string | null;
  report: string | null;
  error: string | null;
  messageId: string | null;
}
export interface CodexTaskChanged {
  taskId: string;
  botId: string;
  conversationId: string;
  status: CodexTaskStatus;
}
export type ReminderStatus =
  | "creating"
  | "scheduled"
  | "fired"
  | "cancelled"
  | "failed";
export interface Reminder {
  id: string;
  botId: string;
  conversationId: string;
  message: string;
  at: string;
  status: ReminderStatus;
  createdAt: string;
  updatedAt: string;
  error: string | null;
}
export interface ChatEvent {
  control?: ControlOperation | null;
  kind:
    | "preparing"
    | "notice"
    | "local_control"
    | "blocked"
    | "started"
    | "sending"
    | "delta"
    | "activity"
    | "agent_context_reset"
    | "finished"
    | "stopped"
    | "failed"
    | "privacy_cancelled"
    | "tool_permission";
  requestId: string;
  conversationId: string;
  messageId: string;
  delta: string | null;
  status: string | null;
  error: string | null;
  messages?: Message[];
  notice?: ContextNotice | null;
  issue?: ContextIssue | null;
  submitted?: boolean | null;
  userMessageId?: string | null;
  networkStarted?: boolean | null;
  permission?: ToolPermission | null;
  /** Monotonic per-run stream sequence; the store uses it to drop duplicates. */
  seq?: number;
}
export interface ContextNotice {
  mode: "known" | "unknown" | "claudeCode";
  estimatedInput: number;
  inputLimit: number;
  windowTokens: number;
  windowSource: string;
  softLimit: number;
  historyTurns: number;
  memoryCount: number;
  excerptCount: number;
  omittedTurns: number;
  filteredTurns: number;
  reasons: string[];
  memory_details?: MemoryEvidence[];
  history_details?: HistoryExcerpt[];
}

export interface HistoryQuery {
  text: string;
  from: string | null;
  to: string | null;
}
export interface HistoryExcerpt {
  message_id: string;
  conversation_id: string;
  recorded_at: string;
  role: string;
  revision: number;
  char_offset: number;
  char_length: number;
  text: string;
}
export interface HistoryRecall {
  items: HistoryExcerpt[];
  complete: boolean;
  versions: MemoryVersions;
}
export interface HistoryIndexStatus {
  active_generation: number | null;
  building_generation: number | null;
  scan_cursor: number;
  scan_high_water: number;
  pending: number;
  complete: boolean;
}

export interface MemoryVersions {
  privacy_epoch: number;
  data_revision: number;
}
export interface MemoryItem {
  id: string;
  bot_id: string;
  kind: "fact" | "episode";
  content: string;
  status: "active" | "superseded" | "pending" | "invalid" | "forgotten";
  epistemic: "asserted" | "plan" | "uncertain" | "hypothetical" | "roleplay";
  topic_key: string | null;
  revision: number;
  manual_lock: boolean;
  created_at: string;
  updated_at: string;
  occurred_start: string | null;
  occurred_end: string | null;
  time_precision: string;
  time_zone: string | null;
  valid_from: string | null;
  valid_to: string | null;
  origin: string;
  algorithm_version: string;
}
export interface MemorySource {
  source_ref: string;
  source_kind: "manual" | "message" | "retained";
  live_message_id: string | null;
  conversation_ref: string | null;
  source_time: string;
  support: "full" | "partial" | "context";
  state: string;
}
export interface MemoryEvidence {
  id: string;
  revision: number;
  kind: MemoryItem["kind"];
  epistemic: MemoryItem["epistemic"];
  observation?: boolean;
  topic_key?: string | null;
  occurred_start: string | null;
  occurred_end?: string | null;
  time_precision?: string;
  time_zone?: string | null;
  valid_from: string | null;
  valid_to: string | null;
  sources: MemorySource[];
}
export interface MemoryCursor {
  bot_id: string;
  query_digest: string;
  versions: MemoryVersions;
  before: number;
  index_revision: number;
}
export interface MemoryPage {
  items: MemoryItem[];
  next: MemoryCursor | null;
  versions: MemoryVersions;
  index_pending: boolean;
}
export interface MemoryDraft {
  kind: MemoryItem["kind"];
  content: string;
  epistemic: MemoryItem["epistemic"];
  topic_key: string | null;
  occurred_start: string | null;
  occurred_end: string | null;
  time_precision: string;
  time_zone: string | null;
  valid_from: string | null;
  valid_to: string | null;
  sources: {
    kind: "message";
    message_id: string;
    support: MemorySource["support"];
  }[];
  algorithm_version: string;
}
export type MemoryMutation =
  | { Add: { operation_id: string; draft: MemoryDraft } }
  | {
      Correct: {
        operation_id: string;
        target: { id: string; revision: number };
        content: string;
      };
    }
  | {
      Delete: {
        operation_id: string;
        target: { id: string; revision: number };
      };
    };
export interface MemoryReceipt {
  operation_id: string;
  status: string;
  affected_ids: string[];
  versions: MemoryVersions;
}
export interface ModelProfile {
  window: number | null;
  manual_window: number | null;
  window_source: string;
  input_limit: number | null;
  output_limit: number | null;
  output_parameter: "max_tokens" | "max_completion_tokens" | null;
  error_margin_percent: number;
  framework_overhead: number;
  calibration_milli: number;
  revision: number;
}
export interface BudgetDefaults {
  unknownWindow: number;
  frameworkOverhead: number;
  errorMarginPercent: number;
}
export type ContextIssue =
  | { kind: "knownLimit"; estimated: number; limit: number }
  | {
      kind: "compatibilityChoice";
      estimated: number;
      limit: number;
      binding: string;
    }
  | { kind: "privacyBlocked"; operations: string[]; reason: string }
  | { kind: "stale" | "cancelled" | "invalid" };
export interface PendingPrivacyOperation {
  operation_id: string;
  revision: number;
  status: string;
  candidates: { kind: "memory" | "message"; id: string; revision: number }[];
  scope_unknown: boolean;
  failure_code: string | null;
}

export type MemoryTarget = {
  kind: "memory" | "message";
  id: string;
  revision: number;
};
export interface ControlOperation {
  applied_targets?: MemoryTarget[];
  restoration_required?: boolean;
  operation_id: string;
  bot_id: string;
  intent: "remember" | "correct" | "forget" | "state_change";
  body: string;
  status: string;
  revision: number;
  scope_unknown: boolean;
  candidates: {
    target: MemoryTarget;
    content: string;
    sources: MemorySource[];
    conversation_id: string | null;
    changed: boolean;
  }[];
  receipt: MemoryReceipt | null;
  failure_code: string | null;
}
export type ControlResolution =
  | { action: "restore"; content: string; epistemic: MemoryItem["epistemic"] }
  | {
      action: "confirm";
      selected: MemoryTarget[];
      content: string | null;
      epistemic: MemoryItem["epistemic"] | null;
    }
  | { action: "relocate"; query: string }
  | { action: "cancel" };

export interface BaiShouHostError {
  code: string;
  message: string;
  pid?: number;
  dataDir?: string;
}

export interface BaiShouMemoryStatus {
  enabled: boolean;
  recall: boolean;
  write: boolean;
  status: "disabled" | "stopped" | "starting" | "ready" | "stale_lock" | "unavailable";
  error: BaiShouHostError | null;
}

export interface BaiShouMemoryRecord {
  id: string;
  content: string;
  tags?: string[];
  createdAt?: number;
}

export interface BaiShouMemoryListResult {
  records: BaiShouMemoryRecord[];
}

export interface BaiShouMemorySearchHit {
  messageId: string;
  sessionId?: string | null;
  chunkText: string;
  score: number;
  source: "fts" | "vector";
  createdAt?: number | null;
  sourceType?: string | null;
  sourceId?: string;
}

export interface BaiShouMemorySearchResult {
  keyword: BaiShouMemorySearchHit[];
  vector: BaiShouMemorySearchHit[];
  embeddingModel: string;
}

export type BaiShouMemoryStoreResult =
  | { action: "stored"; id: string; relativePath: string; contentHash: string; preview: string }
  | { action: "skipped"; reason: "duplicate"; highestSimilarity: number };

export interface BaiShouMemoryDeleteResult {
  deleted: true;
  memoryId: string;
}
