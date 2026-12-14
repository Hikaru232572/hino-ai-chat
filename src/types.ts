export interface ModelEntry {
  id: string;
  providerId: string;
  modelId: string;
  name: string;
}
export interface MemoryRemoteAuthorization {
  recipient: string;
  model_label: string;
  confirmation: string;
  expires_at: number | null;
}
export interface Provider {
  id: string;
  name: string;
  baseUrl: string;
  hasKey: boolean;
  models: ModelEntry[];
}
export type AgentProvider = "claude" | "deepseek" | "minimax" | "glm" | "kimi" | "openrouter" | "ollama" | "custom";
export type EndpointTier = "anthropic_official" | "custom_gateway" | "openai_experimental";
export type ModelSlot = "opus" | "sonnet" | "haiku" | "subagent" | "smallFast";
export type DeclaredCapability = "vision" | "imageGen" | "thinking";
export interface AgentModelProfile {
  endpointTier?: EndpointTier;
  authMode?: "bearer" | "x-api-key";
  aliases?: Partial<Record<ModelSlot, string>>;
  capabilities?: Partial<Record<DeclaredCapability, boolean>>;
}
export interface AgentModelVerificationReport {
  sdkVersion: string;
  testedAt: string;
  overallStatus: "verified" | "partial" | "failed";
  checks: {
    key: "text_stream" | "tool_use" | "tool_result" | "thinking" | "vision_input";
    status: "verified" | "unsupported" | "untested" | "failed";
    message: string;
    latencyMs: number;
  }[];
}
export interface AgentModel extends AgentModelProfile {
  latestVerification?: AgentModelVerificationReport | null;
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
export interface DiscoveredMagpie {
  url: string;
  version: string | null;
  source: "config" | "saved" | "scan" | string;
  needsKey: boolean;
  isCurrent: boolean;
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
export interface AgentModelInput extends AgentModelProfile {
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
  skillReviews?: Record<string, string>;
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
export type SessionKind = "hino_personal" | "bot_personal" | "agent_task";

export type DelegatedTaskStatus = "queued" | "running" | "complete" | "failed" | "stopped";
export interface DelegatedTaskEntry {
  id: string;
  parentConversationId: string;
  childConversationId: string | null;
  childRunId: string | null;
  title: string;
  workspace: string | null;
  agentModelId: string | null;
  status: DelegatedTaskStatus;
  summaryText: string;
  error: string | null;
  createdAt: string;
  updatedAt: string;
  completedAt: string | null;
}

export type MemoryCandidateStatus = "pending" | "approved" | "dismissed";
export interface MemoryCandidateEntry {
  id: string;
  botId: string;
  sourceTaskId: string | null;
  sourceConversationId: string | null;
  content: string;
  sourceLabel: string;
  status: MemoryCandidateStatus;
  baishouMemoryId: string | null;
  createdAt: string;
  reviewedAt: string | null;
}

export interface DelegatedChatEvent {
  task: DelegatedTaskEntry;
  event: ChatEvent;
}

export interface Conversation {
  sessionKind?: SessionKind;
  agentModelId?: string | null;
  workspace?: string | null;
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
export interface AgentRun {
  id: string;
  conversationId: string;
  botId: string;
  assistantMessageId: string;
  engine: string;
  modelLabel: string;
  status: string;
  planJson?: { id: string; title: string; status: string }[] | null;
  inputTokens?: number | null;
  outputTokens?: number | null;
  error?: string | null;
  startedAt: string;
  finishedAt?: string | null;
}
export type MessageBlockKind =
  | "thinking"
  | "plan"
  | "tool_call"
  | "approval"
  | "text"
  | "artifact_ref"
  | "browser_snapshot"
  | "delegated_task";
export interface MessageBlock {
  id: string;
  messageId: string;
  runId?: string | null;
  seq: number;
  kind: MessageBlockKind | string;
  status: string;
  payload: Record<string, unknown>;
  createdAt: string;
  updatedAt: string;
}
export interface Artifact {
  id: string;
  conversationId: string;
  botId: string;
  runId?: string | null;
  messageId?: string | null;
  kind: string;
  title: string;
  mimeType: string;
  byteSize: number;
  storagePath: string;
  sourceKind: string;
  version: number;
  createdAt: string;
}
export interface WorkspaceFileEntry {
  name: string;
  relPath: string;
  isDir: boolean;
  byteSize: number;
  kind: string;
  mimeType: string;
  modifiedAt?: string | null;
}
export interface SideChatMessage {
  role: "user" | "assistant";
  content: string;
}
export interface SideChatRequest {
  requestId: string;
  conversationId: string | null;
  sourceKind: "artifact" | "workspace_file" | "attachment" | "log_block";
  sourceTitle: string;
  sourceExcerpt: string;
  history: SideChatMessage[];
  question: string;
}
export type SideChatEvent = { requestId: string } & (
  | { kind: "delta"; delta: string }
  | { kind: "finished" | "stopped" }
  | { kind: "failed"; error: string }
);

export type AutomationSchedule = "once" | "interval" | "daily";
export type AutomationStatus = "idle" | "running" | "complete" | "failed" | "stopped";
export interface BotAutomationInput {
  id?: string;
  botId: string;
  name: string;
  prompt: string;
  scheduleKind: AutomationSchedule;
  scheduleValue: string;
  workspace?: string | null;
  agentModelId?: string | null;
  enabled?: boolean;
}
export interface BotAutomation extends BotAutomationInput {
  id: string;
  enabled: boolean;
  nextRunAt: string | null;
  lastRunAt: string | null;
  lastStatus: AutomationStatus;
  lastError: string | null;
  lastConversationId: string | null;
  createdAt: string;
  updatedAt: string;
}
export interface AutomationRun {
  id: string;
  automationId: string;
  conversationId: string | null;
  status: Exclude<AutomationStatus, "idle">;
  summaryText: string;
  error: string | null;
  startedAt: string;
  completedAt: string | null;
}
export interface BackgroundChatEvent {
  task: { title: string; botId: string; agentModelId?: string | null; updatedAt: string };
  event: ChatEvent;
}

export type WorkspaceUndoMode = "git" | "snapshot";
export type WorkspaceUndoStatus = "recording" | "ready" | "reverted" | "conflict" | "unavailable";
export interface WorkspaceUndoConflict {
  relPath: string;
  reason: string;
}
export interface WorkspaceUndoRecord {
  id: string;
  runId: string;
  conversationId: string;
  workspaceRoot: string;
  mode: WorkspaceUndoMode;
  gitHead: string | null;
  status: WorkspaceUndoStatus;
  summary: {
    mode: WorkspaceUndoMode;
    scopeNote: string;
    files: {
      relPath: string;
      changeKind: "created" | "modified" | "deleted";
      beforeHash: string | null;
      afterHash: string | null;
      preSnapshotFile: string | null;
      postSnapshotFile?: string | null;
      postSnapshotNote?: string | null;
      reverted?: boolean;
      revertable: boolean;
      note: string | null;
    }[];
    omittedCount: number;
    conflicts?: WorkspaceUndoConflict[];
  };
  revertedAt: string | null;
  createdAt: string;
  updatedAt: string;
}
export interface WorkspaceRevertOutcome {
  status: "ready" | "reverted" | "conflict";
  revertedFiles: string[];
  conflicts: WorkspaceUndoConflict[];
}
export interface WorkspaceFileDiff {
  runId: string;
  relPath: string;
  changeKind: "created" | "modified" | "deleted";
  isBinary: boolean;
  truncated: boolean;
  currentMatchesAfter: boolean;
  reverted: boolean;
  addedLines: number;
  removedLines: number;
  lines: { kind: "context" | "add" | "remove"; oldLine: number | null; newLine: number | null; text: string }[];
}
export interface WorkspaceListing {
  rootLabel: string;
  relPath: string;
  entries: WorkspaceFileEntry[];
  truncated: boolean;
}
export type FilePreview =
  | { kind: "image"; mime: string; base64: string; pageCount?: number }
  | { kind: "video"; mime: string; base64: string }
  | { kind: "audio"; mime: string; base64: string }
  | { kind: "html"; mime: string; text: string; truncated?: boolean }
  | { kind: "markdown"; mime: string; text: string; truncated?: boolean }
  | {
      kind: "code";
      mime: string;
      language?: string | null;
      text: string;
      truncated?: boolean;
    }
  | { kind: "text"; mime?: string; text: string; truncated?: boolean }
  | { kind: "sheet"; sheets: string[]; sheet: string; rows: string[][] }
  | { kind: "unsupported"; mime: string; byteSize: number; message: string };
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
  blocks?: MessageBlock[];
  runId?: string | null;
}
export type Theme = "system" | "light" | "dark";
export type AgentPermissionMode =
  | "requestApproval"
  | "assistApproval"
  | "fullAccess";
export interface Snapshot {
  bots: Bot[];
  lastBotId: string;
  lastConversations: Record<string, string>;
  providers: Provider[];
  conversations: Conversation[];
  projectFolders?: string[];
  theme: Theme;
  agentPermissionMode?: AgentPermissionMode;
  lastConversationId: string | null;
}
export interface Bot {
  memoryMode?: "baishou" | "session_only";
  workspace?: string | null;
  id: string;
  name: string;
  persona: string;
  hasAvatar: boolean;
  updatedAt: string;
}
export type AvatarChange =
  { kind: "keep" } | { kind: "remove" } | { kind: "replace"; bytes: number[] };
export interface BotInput {
  memoryMode?: "session_only" | "baishou";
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
export type BrowserRisk =
  | "authentication" | "payment" | "account" | "form" | "message"
  | "upload" | "interaction" | "unverified";

export interface BrowserFrame {
  jpeg: string;
  width: number;
  height: number;
}
export interface BrowserViewState {
  control: "dormant" | "agent" | "takeover";
  activeTab: string | null;
  tabs: { id: string; url: string; title: string }[];
  frame: BrowserFrame | null;
  takeoverReason: string | null;
  takeoverRisk: BrowserRisk | null;
  agentBusy: boolean;
  isolatedProfile: boolean;
  filePickerPending: boolean;
  notices: { kind: "blocked" | "completed" | "cancelled" | "isolated"; name: string }[];
  error: string | null;
}
export type BrowserInputEvent =
  | { kind: "pointer"; phase: "down" | "up" | "move"; x: number; y: number; button?: "left" | "middle" | "right"; buttons: number }
  | { kind: "wheel"; x: number; y: number; delta_x: number; delta_y: number }
  | { kind: "key"; key: string; code: string; pressed: boolean; modifiers: number }
  | { kind: "text"; text: string };
export type ToolPermissionAction =
  | { kind: "browser_action"; risk: BrowserRisk; url: string; element: string; require_each_time: true }
  | { kind: "delegate_codex"; task: string; project_path: string }
  | { kind: "media_task"; plan: OperationPlan }
  | { kind: "create_reminder"; message: string; at: string }
  | { kind: "cancel_reminder"; id: string }
  | {
      kind: "native_tool";
      tool_name: string;
      shell_outside_undo_scope?: boolean;
      require_each_time?: boolean;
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
  kind:
    | "preparing"
    | "notice"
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
    | "tool_permission"
    | "block_upsert"
    | "artifact_created"
    | "usage";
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
  block?: MessageBlock | null;
  artifact?: Artifact | null;
  runId?: string | null;
  usage?: ConversationUsage | null;
}
export interface ConversationUsage {
  inputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
  outputTokens: number;
  contextUsed: number;
  contextWindow?: number | null;
  systemTokens?: number | null;
  toolTokens?: number | null;
  messageTokens?: number | null;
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
  kind: "fact" | "episode";
  epistemic: "asserted" | "plan" | "uncertain" | "hypothetical" | "roleplay";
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


export type McpPolicy = "allow" | "ask" | "deny";
export type McpStatus = "untested" | "ok" | "error";
export type McpTransport = "stdio" | "http";
export interface McpTool {
  name: string;
  description: string;
}
export interface McpServer {
  id: string;
  slug: string;
  name: string;
  transport: McpTransport;
  enabled: boolean;
  command: string;
  args: string[];
  cwd: string;
  url: string;
  envKeys: string[];
  headerKeys: string[];
  legacySse?: boolean;
  toolPolicies: Record<string, McpPolicy>;
  cachedTools: McpTool[];
  lastStatus: McpStatus;
  lastError: string | null;
  lastTestedAt: string | null;
}
export type McpServerInput = Pick<McpServer, "slug" | "name" | "transport" | "enabled" | "command" | "args" | "cwd" | "url"> & {
  id?: string;
  setEnv?: Record<string, string>;
  removeEnvKeys?: string[];
  setHeaders?: Record<string, string>;
  removeHeaderKeys?: string[];
};
export interface McpTestReport {
  status: "ok" | "error";
  error: string | null;
  tools: McpTool[];
  testedAt: string;
}
export interface SkillEntry {
  id: string;
  name: string;
  description: string;
  enabled: boolean;
  source: string;
  fileCount: number;
  byteSize: number;
  updatedAt: string;
}
export interface SkillPreview extends SkillEntry {
  sourcePath: string;
  markdown: string;
  files: string[];
  conflict: boolean;
  reviewToken: string;
}
export interface SdkUpdateStatus {
  bundledVersion: string;
  activeVersion: string;
  activeSource: "bundled" | "override" | string;
  installedOverrides: string[];
  latestVersion: string | null;
  hasUpdate: boolean;
  lastCheckedAt: string | null;
  lastFallbackReason: string | null;
}
export interface SdkUpdateProgress {
  stage: "checking" | "downloading" | "verifying" | "ready" | "failed" | string;
  percent: number;
  message: string;
  version: string | null;
}
export interface AppUpdateConfig {
  githubRepo: string;
  mirrorPrefix: string;
  autoCheckOnStart: boolean;
}
export interface AppUpdateCheckResult {
  state: "unconfigured" | "upToDate" | "updateAvailable" | string;
  currentVersion: string;
  latestVersion: string | null;
  releaseName: string | null;
  releaseNotes: string | null;
  publishedAt: string | null;
  releaseUrl: string | null;
  assetName: string | null;
  assetUrl: string | null;
  assetSize: number | null;
  sha256: string | null;
  checkedAt: string | null;
}
export interface AppUpdateDownloadProgress {
  stage: "downloading" | "verifying" | "launching" | "failed" | string;
  downloadedBytes: number;
  totalBytes: number | null;
  percent: number;
  message: string;
}
