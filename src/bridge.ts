import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  Attachment,
  AttachmentImportResult,
  AttachmentLocation,
  AttachmentPreview,
  AttachmentSubmission,
  CapabilitySnapshot,
  ChatEvent,
  MediaJob,
  InteractiveOperation,
  InteractiveRoute,
  RealtimeEvent,
  RealtimeRoute,
  Conversation,
  Message,
  Provider,
  ProviderInput,
  AgentModel,
  AgentModelInput,
  MagpieStatus,
  ImportPreview,
  ImportSelection,
  ImportReport,
  Snapshot,
  Theme,
  AgentPermissionMode,
  Bot,
  BotInput,
  PendingPrivacyOperation,
  ModelProfile,
  BudgetDefaults,
  MemoryPage,
  MemoryCursor,
  MemoryItem,
  MemorySource,
  MemoryMutation,
  MemoryReceipt,
  HistoryQuery,
  HistoryExcerpt,
  HistoryRecall,
  HistoryIndexStatus,
  MemorySettingsStatus,
  MemoryRemoteAuthorization,
  ControlOperation,
  ControlResolution,
  CodexTask,
  CodexTaskChanged,
  Reminder,
  BaiShouMemoryDeleteResult,
  BaiShouMemoryListResult,
  BaiShouMemorySearchResult,
  BaiShouMemoryStatus,
  BaiShouMemoryStoreResult,
} from "./types";

export const desktop = isTauri();
export function baishouErrorText(error: unknown): string {
  if (typeof error === "object" && error && "message" in error && typeof error.message === "string") {
    return error.message;
  }
  return String(error);
}

const memoryRequest = <T>(botId: string, request: Promise<T>) =>
  request.finally(() => window.dispatchEvent(new CustomEvent("hino-memory-changed", { detail: botId })));
const preview: Snapshot = {
  bots: [
    { id: "hino", name: "Hino", persona: "", hasAvatar: false, updatedAt: "" },
  ],
  lastBotId: "hino",
  lastConversations: {},
  providers: [],
  conversations: [],
  theme: "system",
  agentPermissionMode: "requestApproval",
  lastConversationId: null,
};
export const bridge = {
  baishouMemoryStatus: () => invoke<BaiShouMemoryStatus>("baishou_memory_status"),
  setBaiShouMemoryEnabled: (enabled: boolean) =>
    invoke<BaiShouMemoryStatus>("set_baishou_memory_enabled", { enabled }),
  startBaiShou: () => invoke("baishou_status"),
  recoverBaiShou: () => invoke("clear_stale_lock_and_restart", { confirmedExclusive: true }),
  baishouMemoryList: (botId: string) =>
    invoke<BaiShouMemoryListResult>("memory_list", { botId }),
  baishouMemorySearch: (botId: string, query: string, topK?: number) =>
    invoke<BaiShouMemorySearchResult>("memory_search", { botId, query, topK }),
  baishouMemoryStore: (botId: string, content: string, tags?: string[]) =>
    invoke<BaiShouMemoryStoreResult>("memory_store", { botId, content, tags }),
  baishouMemoryDelete: (botId: string, memoryId: string) =>
    invoke<BaiShouMemoryDeleteResult>("memory_delete", { botId, memoryId }),
  interpretMemoryControl: (
    botId: string,
    conversationId: string | null,
    operationId: string,
    text: string,
  ) =>
    memoryRequest(botId, invoke<ControlOperation | null>("interpret_memory_control", {
      botId,
      conversationId,
      operationId,
      text,
    })),
  listMemoryControls: (botId: string) =>
    invoke<ControlOperation[]>("list_memory_controls", { botId }),
  resolveMemoryControl: (
    botId: string,
    operationId: string,
    revision: number,
    resolution: ControlResolution,
  ) =>
    memoryRequest(botId, invoke<ControlOperation>("resolve_memory_control", {
      botId,
      operationId,
      revision,
      resolution,
    })),
  memoryHistoryRanges: (botId: string, before: number) =>
    invoke<NonNullable<MemorySettingsStatus["ranges"]>>(
      "memory_history_ranges",
      { botId, before },
    ),
  memorySettings: (botId: string) =>
    invoke<MemorySettingsStatus>("memory_settings", { botId }),
  memoryRemoteAuthorization: (botId: string, modelEntryId: string, organizer: boolean) =>
    invoke<MemoryRemoteAuthorization>("memory_remote_authorization", { botId, modelEntryId, organizer }),
  setMemoryChatAuthorization: (botId: string, modelEntryId: string, confirmation: string | null) =>
    invoke<void>("set_memory_chat_authorization", { botId, modelEntryId, confirmation }),
  revokeMemoryOrganizerAuthorization: (botId: string, lane: "live" | "backfill") =>
    invoke<void>("revoke_memory_organizer_authorization", { botId, lane }),
  configureMemory: (
    botId: string,
    modelEntryId: string | null,
    enabled: boolean,
    confirmation?: string,
  ) =>
    invoke<MemorySettingsStatus>("configure_memory", {
      botId,
      modelEntryId,
      enabled,
      confirmation,
    }),
  retryMemoryJob: (botId: string, jobId: string) =>
    invoke<void>("retry_memory_job", { botId, jobId }),
  authorizeMemoryBackfill: (
    botId: string,
    conversationId: string,
    fromSeq: number,
    toSeq: number,
    confirmation: string,
  ) =>
    invoke<string>("authorize_memory_backfill", {
      botId,
      conversationId,
      fromSeq,
      toSeq,
      confirmation,
    }),
  memoryInputActivity: () =>
    desktop ? invoke<void>("memory_input_activity") : Promise.resolve(),
  history: (botId: string, query: HistoryQuery) =>
    invoke<HistoryRecall>("search_history", { botId, query }),
  historyStatus: (botId: string) =>
    invoke<HistoryIndexStatus>("history_index_status", { botId }),
  indexHistory: (botId: string, rebuild: boolean) =>
    invoke<HistoryIndexStatus>("index_history_step", { botId, rebuild }),
  historyNeighbors: (botId: string, anchor: HistoryExcerpt) =>
    invoke<HistoryExcerpt[]>("history_neighbors", { botId, anchor }),
  historySource: (botId: string, messageId: string) =>
    invoke<HistoryExcerpt>("history_source", { botId, messageId }),
  memories: (botId: string, query: string, cursor: MemoryCursor | null) =>
    desktop
      ? invoke<MemoryPage>("list_memories", { botId, query, cursor, limit: 20 })
      : Promise.resolve({
          items: [],
          next: null,
          versions: { privacy_epoch: 0, data_revision: 0 },
          index_pending: false,
        }),
  mutateMemory: (botId: string, command: MemoryMutation) =>
    memoryRequest(botId, invoke<MemoryReceipt>("mutate_memory", { botId, command })),
  memorySources: (botId: string, target: Pick<MemoryItem, "id" | "revision">) =>
    invoke<MemorySource[]>("memory_sources", { botId, target }),
  bootstrap: () =>
    desktop ? invoke<Snapshot>("bootstrap") : Promise.resolve(preview),
  conversations: () =>
    desktop
      ? invoke<Conversation[]>("list_conversations")
      : Promise.resolve(preview.conversations),
  messages: (conversationId: string, before?: string) =>
    desktop
      ? invoke<Message[]>("read_messages", {
          conversationId,
          before: before ?? null,
        })
      : Promise.resolve([]),
  newConversation: (botId: string, modelEntryId: string | null) =>
    desktop
      ? invoke<Conversation>("new_conversation", { botId, modelEntryId })
      : Promise.resolve({
          id: crypto.randomUUID(),
          botId,
          title: "新对话",
          modelEntryId,
          updatedAt: new Date().toISOString(),
        }),
  deleteConversation: (conversationId: string, cleanupMemories = false) =>
    invoke<void>("delete_conversation", { conversationId, cleanupMemories }),
  agentWorkspace: (conversationId: string) =>
    desktop
      ? invoke<string | null>("get_agent_workspace", { conversationId })
      : Promise.resolve(null),
  chooseWorkspaceDirectory: () =>
    desktop ? invoke<string | null>("choose_workspace_directory") : Promise.resolve(null),
  setAgentWorkspace: (conversationId: string, path: string | null) =>
    desktop
      ? invoke<string | null>("set_agent_workspace", { conversationId, path })
      : Promise.resolve(path),
  selectModel: (conversationId: string, modelEntryId: string) =>
    desktop
      ? invoke<void>("select_model", { conversationId, modelEntryId })
      : Promise.resolve(),
  setAgentPermissionMode: (mode: AgentPermissionMode) =>
    desktop
      ? invoke<void>("set_agent_permission_mode", { mode })
      : Promise.resolve(),
  rememberConversation: (botId: string, conversationId: string | null) =>
    desktop
      ? invoke<void>("remember_conversation", { botId, conversationId })
      : Promise.resolve(),
  saveProvider: (input: ProviderInput) =>
    invoke<Provider>("save_provider", { input }),
  deleteProvider: (providerId: string) =>
    invoke<void>("delete_provider", { providerId }),
  listAgentModels: () => invoke<AgentModel[]>("list_agent_models"),
  getMagpieStatus: () => desktop ? invoke<MagpieStatus>("get_magpie_status") : Promise.resolve(null),
  refreshMagpie: () => desktop ? invoke<MagpieStatus>("refresh_magpie") : Promise.resolve(null),
  saveMagpieGateway: (input: { manualUrl: string | null; gatewayKey?: string }) =>
    invoke<MagpieStatus>("save_magpie_gateway", { input }),
  selectMagpieModel: (modelId: string, effort: string | null = null) =>
    invoke<AgentModel>("select_magpie_model", { modelId, effort }),
  testMagpieModel: (modelId: string) => invoke<string>("test_magpie_model", { modelId }),
  getModelCapabilities: (modelId: string) =>
    invoke<CapabilitySnapshot>("get_model_capabilities", { modelId }),
  getMagpieModelCapabilities: (modelId: string, connectionRevision: number) =>
    invoke<CapabilitySnapshot>("get_magpie_model_capabilities", { modelId, connectionRevision }),
  stopMediaOperation: (conversationId: string, jobId: string) =>
    invoke<MediaJob>("stop_media_operation", { conversationId, jobId }),
  interactiveModelRoutes: () => invoke<InteractiveRoute[]>("interactive_model_routes"),
  runInteractiveOperation: (operation: InteractiveOperation) =>
    invoke<string>("run_interactive_model_operation", { operation }),
  getNativeOutput: (conversationId: string, messageId: string, assetId: string) =>
    invoke<{ mediaType: string; bytes: number[] }>("get_native_output", { conversationId, messageId, assetId }),
  realtimeModelRoutes: () => invoke<RealtimeRoute[]>("realtime_model_routes"),
  startRealtime: (conversationId: string, modelRef: string, onEvent: (event: RealtimeEvent) => void) => {
    const events = new Channel<RealtimeEvent>();
    events.onmessage = onEvent;
    return invoke<string>("start_realtime", { conversationId, modelRef, events });
  },
  sendRealtime: (sessionId: string, frame: number[]) =>
    invoke<void>("send_realtime", { sessionId, frame }),
  stopRealtime: (sessionId: string) => invoke<void>("stop_realtime", { sessionId }),
  listMediaJobs: (conversationId: string) =>
    invoke<MediaJob[]>("list_media_jobs", { conversationId }),
  openMediaOutput: (conversationId: string, jobId: string) =>
    invoke<void>("open_media_output", { conversationId, jobId }),
  saveAgentModel: (input: AgentModelInput) =>
    invoke<AgentModel>("save_agent_model", { input }),
  deleteAgentModel: (modelId: string) =>
    invoke<void>("delete_agent_model", { modelId }),
  activateAgentModel: (modelId: string) =>
    invoke<void>("activate_agent_model", { modelId }),
  testAgentModel: (modelId: string) =>
    invoke<string>("test_agent_model", { modelId }),
  previewClaudeImport: (source: string | null) =>
    invoke<ImportPreview>("preview_claude_import", { source }),
  importClaudeExtensions: (source: string | null, selection: ImportSelection) =>
    invoke<ImportReport>("import_claude_extensions", { source, selection }),
  theme: (theme: Theme) =>
    desktop ? invoke<void>("set_theme", { theme }) : Promise.resolve(),
  stop: (requestId: string) => invoke<void>("stop_generation", { requestId }),
  resolveToolPermission: (
    requestId: string,
    permissionId: string,
    allow: boolean,
    answers?: Record<string, string | string[]>,
    reason?: string,
  ) =>
    invoke<void>("resolve_tool_permission", {
      requestId,
      permissionId,
      allow,
      answers: answers ?? null,
      reason: reason ?? null,
    }),
  listCodexTasks: (botId: string) =>
    invoke<CodexTask[]>("list_codex_tasks", { botId }),
  listenCodexTaskChanged: (onChanged: (payload: CodexTaskChanged) => void) =>
    desktop
      ? listen<CodexTaskChanged>("codex_task_changed", (event) =>
          onChanged(event.payload),
        )
      : Promise.resolve(() => {}),
  listReminders: (botId: string) =>
    desktop
      ? invoke<Reminder[]>("list_reminders", { botId })
      : Promise.resolve([]),
  cancelReminder: (botId: string, id: string) =>
    invoke<Reminder>("cancel_reminder", { botId, id }),
  saveBot: (input: BotInput) => invoke<Bot>("save_bot", { input }),
  avatar: (botId: string) =>
    desktop
      ? invoke<number[] | null>("read_bot_avatar", { botId })
      : Promise.resolve(null),
  botConversationCount: (botId: string) =>
    invoke<number>("bot_conversation_count", { botId }),
  deleteBot: (botId: string, expectedCount: number) =>
    invoke<void>("delete_bot", { botId, expectedCount }),
  privacyStatus: (botId: string) =>
    invoke<PendingPrivacyOperation[]>("chat_privacy_status", { botId }),
  cancelPrivacy: (botId: string, operationId: string) =>
    invoke<void>("cancel_chat_privacy", { botId, operationId }),
  chatProfile: (model: string) =>
    invoke<ModelProfile>("chat_model_profile", { model }),
  saveChatProfile: (model: string, profile: ModelProfile) =>
    invoke<void>("save_chat_model_profile", { model, profile }),
  budgetDefaults: () => invoke<BudgetDefaults>("budget_defaults"),
  saveBudgetDefaults: (input: BudgetDefaults) =>
    invoke<void>("save_budget_defaults", { input }),
  refreshModelMetadata: (model: string) =>
    invoke<number | null>("refresh_model_metadata", { model }),
  chooseAttachmentFiles: () => invoke<string[]>("choose_attachment_files"),
  importAttachmentPaths: (botId: string, draftId: string, paths: string[]) =>
    invoke<AttachmentImportResult[]>("import_attachment_paths", { botId, draftId, paths }),
  importAttachmentBytes: (botId: string, draftId: string, name: string, bytes: number[]) =>
    invoke<Attachment>("import_attachment_bytes", { botId, draftId, name, bytes }),
  discardAttachment: (botId: string, draftId: string, attachmentId: string) =>
    invoke<void>("discard_attachment", { botId, draftId, attachmentId }),
  reconcileAttachmentDrafts: (kept: string[]) =>
    desktop ? invoke<void>("reconcile_attachment_drafts", { kept }) : Promise.resolve(),
  previewAttachment: (location: AttachmentLocation, page?: number, sheet?: string) =>
    invoke<AttachmentPreview>("preview_attachment", { ...location, page, sheet }),
  openAttachment: (location: AttachmentLocation) =>
    invoke<void>("open_attachment", { ...location }),
  send: (
    conversationId: string,
    modelEntryId: string,
    text: string,
    onEvent: (event: ChatEvent) => void,
    compatibilityBinding?: string,
    permissionMode?: AgentPermissionMode,
    attachments?: AttachmentSubmission,
  ) => {
    const onResponse = new Channel<ChatEvent>();
    onResponse.onmessage = onEvent;
    return invoke<void>("send_message", {
      conversationId,
      modelEntryId,
      text,
      onResponse,
      compatibilityBinding: compatibilityBinding ?? null,
      permissionMode: permissionMode ?? "requestApproval",
      ...attachments,
    });
  },
};
