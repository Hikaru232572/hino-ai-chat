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
  ConversationUsage,
  Message,
  Provider,
  ProviderInput,
  AgentModel,
  AgentModelInput,
  AgentRun,
  Artifact,
  FilePreview,
  WorkspaceListing,
  WorkspaceUndoRecord,
  WorkspaceFileDiff,
  AutomationRun,
  BackgroundChatEvent,
  BotAutomation,
  BotAutomationInput,
  SideChatRequest,
  SideChatEvent,
  WorkspaceRevertOutcome,
  MagpieStatus,
  DiscoveredMagpie,
  ImportPreview,
  ImportSelection,
  ImportReport,
  McpServer,
  McpServerInput,
  McpTestReport,
  BrowserInputEvent,
  BrowserViewState,
  BrowserFrame,
  McpPolicy,
  SkillEntry,
  SkillPreview,
  SdkUpdateStatus,
  SdkUpdateProgress,
  AppUpdateConfig,
  AppUpdateCheckResult,
  AppUpdateDownloadProgress,
  Snapshot,
  Theme,
  AgentPermissionMode,
  Bot,
  BotInput,
  DelegatedChatEvent,
  DelegatedTaskEntry,
  MemoryCandidateEntry,
  MemoryCandidateStatus,
  ModelProfile,
  BudgetDefaults,
  HistoryQuery,
  HistoryExcerpt,
  HistoryRecall,
  HistoryIndexStatus,
  MemoryRemoteAuthorization,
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
  memoryRemoteAuthorization: (botId: string, modelEntryId: string, conversationId?: string | null) =>
    invoke<MemoryRemoteAuthorization>("memory_remote_authorization", { botId, modelEntryId, organizer: false, conversationId }),
  setMemoryChatAuthorization: (botId: string, modelEntryId: string, confirmation: string | null, conversationId?: string | null) =>
    invoke<void>("set_memory_chat_authorization", { botId, modelEntryId, confirmation, conversationId }),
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
  newConversation: (
    botId: string,
    modelEntryId: string | null,
    agentModelId?: string | null,
    sessionKind?: import("./types").SessionKind,
  ): Promise<Conversation> =>
    desktop
      ? invoke<Conversation>("new_conversation", { botId, modelEntryId, agentModelId, sessionKind })
      : Promise.resolve({
          id: crypto.randomUUID(),
          botId,
          title: "新对话",
          modelEntryId,
          agentModelId,
          workspace: null,
          sessionKind: botId === "hino" ? (sessionKind ?? "hino_personal") : "agent_task",
          updatedAt: new Date().toISOString(),
        }),
  deleteConversation: (conversationId: string) =>
    invoke<void>("delete_conversation", { conversationId }),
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
  setBotWorkspace: (botId: string, path: string | null) =>
    desktop
      ? invoke<string | null>("set_bot_workspace", { botId, path })
      : Promise.resolve(path),
  addProjectFolder: (path: string) =>
    desktop
      ? invoke<string[]>("add_project_folder", { path })
      : Promise.resolve([path]),
  removeProjectFolder: (path: string) =>
    desktop
      ? invoke<string[]>("remove_project_folder", { path })
      : Promise.resolve([]),
  conversationUsage: (conversationId: string) =>
    desktop
      ? invoke<ConversationUsage | null>("get_conversation_usage", {
          conversationId,
        })
      : Promise.resolve(null),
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
  scanLocalMagpie: () => desktop ? invoke<DiscoveredMagpie[]>("scan_local_magpie") : Promise.resolve([]),
  saveMagpieGateway: (input: { manualUrl: string | null; gatewayKey?: string }) =>
    invoke<MagpieStatus>("save_magpie_gateway", { input }),
  setConversationAgentModel: (conversationId: string, agentModelId: string) =>
    invoke<void>("set_conversation_agent_model", { conversationId, agentModelId }),
  selectMagpieModel: (modelId: string, effort: string | null = null, conversationId?: string | null, draft = false) =>
    invoke<AgentModel>("select_magpie_model", { modelId, effort, conversationId, draft }),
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
  readMediaOutputPreview: (conversationId: string, jobId: string) =>
    invoke<FilePreview>("read_media_output_preview", { conversationId, jobId }),
  listArtifacts: (conversationId: string) =>
    desktop
      ? invoke<Artifact[]>("list_artifacts", { conversationId })
      : Promise.resolve([]),
  listAgentRuns: (conversationId: string) =>
    desktop
      ? invoke<AgentRun[]>("list_agent_runs", { conversationId })
      : Promise.resolve([]),
  readArtifactPreview: (
    artifactId: string,
    page?: number,
    sheet?: string,
  ) =>
    invoke<FilePreview>("read_artifact_preview", {
      artifactId,
      page: page ?? null,
      sheet: sheet ?? null,
    }),
  openArtifact: (artifactId: string) =>
    invoke<void>("open_artifact", { artifactId }),
  revealArtifactInFolder: (artifactId: string) =>
    invoke<void>("reveal_artifact_in_folder", { artifactId }),
  sideChatAsk: (request: SideChatRequest, onEvent: (event: SideChatEvent) => void) => {
    const channel = new Channel<SideChatEvent>();
    channel.onmessage = onEvent;
    return invoke<void>("side_chat_ask", { request, onEvent: channel });
  },
  stopSideChat: (requestId: string) => invoke<void>("stop_side_chat", { requestId }),
  listAutomations: (botId?: string) => invoke<BotAutomation[]>("list_automations", { botId }),
  saveAutomation: (input: BotAutomationInput) => invoke<BotAutomation>("save_automation", { input }),
  toggleAutomation: (id: string, enabled: boolean) => invoke<BotAutomation>("toggle_automation", { id, enabled }),
  deleteAutomation: (id: string) => invoke<void>("delete_automation", { id }),
  runAutomationNow: (id: string) => invoke<BotAutomation>("run_automation_now", { id }),
  listAutomationRuns: (automationId: string) => invoke<AutomationRun[]>("list_automation_runs", { automationId }),
  listenAutomations: (callback: (id: string) => void) =>
    listen<string>("automations_updated", ({ payload }) => callback(payload)),
  listenAutomationChat: (callback: (event: BackgroundChatEvent) => void) =>
    listen<BackgroundChatEvent>("automation_chat_event", ({ payload }) => callback(payload)),
  listenAutomationError: (callback: (error: string) => void) =>
    listen<string>("automation_error", ({ payload }) => callback(payload)),
  readWorkspaceUndoDiff: (conversationId: string, runId: string, relPath: string) =>
    invoke<WorkspaceFileDiff>("read_workspace_undo_diff", { conversationId, runId, relPath }),
  revertWorkspaceFile: (conversationId: string, runId: string, relPath: string) =>
    invoke<WorkspaceRevertOutcome>("revert_workspace_file", { conversationId, runId, relPath }),
  listWorkspaceUndoRecords: (conversationId: string) =>
    invoke<WorkspaceUndoRecord[]>("list_workspace_undo_records", { conversationId }),
  revertWorkspaceRun: (conversationId: string, runId: string) =>
    invoke<WorkspaceRevertOutcome>("revert_workspace_run", { conversationId, runId }),
  listWorkspaceFiles: (conversationId: string, relPath?: string) =>
    desktop
      ? invoke<WorkspaceListing>("list_workspace_files", {
          conversationId,
          relPath: relPath ?? null,
        })
      : Promise.resolve({
          rootLabel: "默认目录",
          relPath: "",
          entries: [],
          truncated: false,
        }),
  readWorkspaceFilePreview: (
    conversationId: string,
    relPath: string,
    page?: number,
    sheet?: string,
  ) =>
    invoke<FilePreview>("read_workspace_file_preview", {
      conversationId,
      relPath,
      page: page ?? null,
      sheet: sheet ?? null,
    }),
  openWorkspaceFile: (conversationId: string, relPath: string) =>
    invoke<void>("open_workspace_file", { conversationId, relPath }),
  saveAgentModel: (input: AgentModelInput) =>
    invoke<AgentModel>("save_agent_model", { input }),
  deleteAgentModel: (modelId: string) =>
    invoke<void>("delete_agent_model", { modelId }),
  activateAgentModel: (modelId: string) =>
    invoke<void>("activate_agent_model", { modelId }),
  verifyAgentModelMatrix: (modelId: string, probeVision = false) =>
    invoke<import("./types").AgentModelVerificationReport>("verify_agent_model_matrix", { modelId, probeVision }),
  testAgentModel: (modelId: string) =>
    invoke<string>("test_agent_model", { modelId }),
  listMcpServers: () => invoke<McpServer[]>("list_mcp_servers"),
  saveMcpServer: (input: McpServerInput) => invoke<McpServer>("save_mcp_server", { input }),
  testMcpServer: (id: string) => invoke<McpTestReport>("test_mcp_server", { id }),
  deleteMcpServer: (id: string) => invoke<void>("delete_mcp_server", { id }),
  setMcpToolPolicy: (id: string, tool: string, policy: McpPolicy | null) =>
    invoke<McpServer>("set_mcp_tool_policy", { id, tool, policy }),
  listSkills: () => invoke<SkillEntry[]>("list_skills"),
  previewSkillSource: (sourcePath: string) =>
    invoke<SkillPreview>("preview_skill_source", { sourcePath }),
  readInstalledSkill: (skillId: string) => invoke<SkillPreview>("read_installed_skill", { skillId }),
  installSkill: (sourcePath: string, enable: boolean, overwrite: boolean, reviewToken: string) =>
    invoke<SkillEntry>("install_skill", { sourcePath, enable, overwrite, reviewToken }),
  setSkillEnabled: (skillId: string, enabled: boolean, reviewToken: string | null = null) =>
    invoke<SkillEntry>("set_skill_enabled", { skillId, enabled, reviewToken }),
  deleteSkill: (skillId: string) => invoke<void>("delete_skill", { skillId }),
  chooseSkillDirectory: () => invoke<string | null>("choose_skill_directory"),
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
    rememberForSession?: boolean,
  ) =>
    invoke<void>("resolve_tool_permission", {
      requestId,
      permissionId,
      allow,
      answers: answers ?? null,
      reason: reason ?? null,
      rememberForSession: rememberForSession ?? false,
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
  getHinoCoreModel: () => desktop
    ? invoke<string | null>("get_hino_core_model")
    : Promise.resolve(null),
  setHinoCoreModel: (modelId: string | null) =>
    invoke<string | null>("set_hino_core_model", { modelId }),
  listDelegatedTasks: (parentConversationId: string) =>
    invoke<DelegatedTaskEntry[]>("list_delegated_tasks", { parentConversationId }),
  listMemoryCandidates: (botId?: string, status?: MemoryCandidateStatus) =>
    invoke<MemoryCandidateEntry[]>("list_memory_candidates", { botId, status }),
  approveMemoryCandidate: (candidateId: string) =>
    invoke<MemoryCandidateEntry>("approve_memory_candidate", { candidateId }),
  dismissMemoryCandidate: (candidateId: string) =>
    invoke<MemoryCandidateEntry>("dismiss_memory_candidate", { candidateId }),
  listenDelegatedTasks: (callback: (parentId: string) => void) =>
    listen<string>("delegated_task_updated", ({ payload }) => callback(payload)),
  listenMemoryCandidates: (callback: (botId: string) => void) =>
    listen<string>("memory_candidates_updated", ({ payload }) => callback(payload)),
  listenDelegatedChat: (callback: (event: DelegatedChatEvent) => void) =>
    listen<DelegatedChatEvent>("delegated_chat_event", ({ payload }) => callback(payload)),
  saveBot: (input: BotInput) => invoke<Bot>("save_bot", { input }),
  avatar: (botId: string) =>
    desktop
      ? invoke<number[] | null>("read_bot_avatar", { botId })
      : Promise.resolve(null),
  botConversationCount: (botId: string) =>
    invoke<number>("bot_conversation_count", { botId }),
  deleteBot: (botId: string, expectedCount: number) =>
    invoke<void>("delete_bot", { botId, expectedCount }),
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
    legacyAttachmentAgent?: boolean,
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
      ...(legacyAttachmentAgent ? { legacyAttachmentAgent } : {}),
    });
  },
  getBrowserState: () => invoke<BrowserViewState>("get_browser_state"),
  startBrowser: (url?: string) => invoke<BrowserViewState>("start_browser", { url }),
  stopBrowser: () => invoke<BrowserViewState>("stop_browser"),
  setBrowserTakeover: (active: boolean) => invoke<BrowserViewState>("set_browser_takeover", { active }),
  browserUserNavigate: (url: string) => invoke<BrowserViewState>("browser_user_navigate", { url }),
  browserUserNavAction: (action: "back" | "forward" | "reload") =>
    invoke<BrowserViewState>("browser_user_nav_action", { action }),
  browserUserTabAction: (action: "new" | "switch" | "close", tabId?: string) =>
    invoke<BrowserViewState>("browser_user_tab_action", { action, tabId }),
  browserUserInput: (event: BrowserInputEvent) => invoke<void>("browser_user_input", { event }),
  browserUserChooseFile: () => invoke<BrowserViewState>("browser_user_choose_file"),
  onBrowserState: (callback: (state: BrowserViewState) => void) =>
    listen<BrowserViewState>("browser:state", ({ payload }) => callback(payload)),
  onBrowserFrame: (callback: (frame: BrowserFrame | null) => void) =>
    listen<BrowserFrame | null>("browser:frame", ({ payload }) => callback(payload)),
  onBrowserArtifact: (callback: () => void) => listen<Artifact>("browser:artifact", callback),
  getSdkUpdateStatus: () =>
    desktop ? invoke<SdkUpdateStatus>("get_sdk_update_status") : Promise.resolve(null),
  checkSdkUpdate: () =>
    desktop ? invoke<SdkUpdateStatus>("check_sdk_update") : Promise.resolve(null),
  installSdkUpdate: (onEvent: (progress: SdkUpdateProgress) => void) => {
    const onProgress = new Channel<SdkUpdateProgress>();
    onProgress.onmessage = onEvent;
    return invoke<SdkUpdateStatus>("install_sdk_update", { onProgress });
  },
  rollbackSdkToBundled: () =>
    desktop ? invoke<SdkUpdateStatus>("rollback_sdk_to_bundled") : Promise.resolve(null),
  getAppUpdateConfig: () =>
    desktop ? invoke<AppUpdateConfig>("get_app_update_config") : Promise.resolve(null),
  saveAppUpdateConfig: (input: AppUpdateConfig) =>
    invoke<AppUpdateConfig>("save_app_update_config", { input }),
  checkAppUpdate: () =>
    desktop ? invoke<AppUpdateCheckResult>("check_app_update") : Promise.resolve(null),
  downloadAndInstallAppUpdate: (
    params: {
      assetUrl: string;
      assetName: string;
      expectedSha256: string | null;
      version: string;
    },
    onEvent: (progress: AppUpdateDownloadProgress) => void,
  ) => {
    const onProgress = new Channel<AppUpdateDownloadProgress>();
    onProgress.onmessage = onEvent;
    return invoke<string>("download_and_install_app_update", {
      ...params,
      onProgress,
    });
  },
  openExternalUrl: (url: string) =>
    desktop ? invoke<void>("open_external_url", { url }) : Promise.resolve(),
};
