import type {
  AgentPermissionMode,
  Attachment,
  Bot,
  BotInput,
  ChatEvent,
  CodexTask,
  CodexTaskChanged,
  CodexTaskStatus,
  ContextIssue,
  ContextNotice,
  Conversation,
  ConversationUsage,
  DelegatedTaskEntry,
  DelegatedChatEvent,
  BackgroundChatEvent,
  MemoryCandidateEntry,
  Message,
  Provider,
  SessionKind,
  Theme,
  ToolPermission,
} from "../types";
import type { AttachmentDrafts } from "./attachments";

export interface Active {
  operationId: string;
  requestId: string;
  botId: string;
  conversationId: string;
  cancelPending: boolean;
  sourceKey: string;
  submittedVersion: number;
  submittedText?: string;
  submittedAttachmentKeys?: string[];
  persistedUserMessageId?: string;
  retryTurnId?: string;
  activity?: string;
  delegated?: boolean;
}

export interface PendingPermission {
  permission: ToolPermission;
  requestId: string;
  conversationId: string;
  botId: string;
}

export interface ChatState {
  draftAgentModels: Record<string, string>;
  draftSessionKind: SessionKind;
  ready: boolean;
  error: string | null;
  bots: Bot[];
  currentBotId: string;
  lastConversations: Record<string, string>;
  providers: Provider[];
  conversations: Conversation[];
  projectFolders: string[];
  current: string | null;
  messages: Record<string, Message[]>;
  messageVersions: Record<string, number>;
  drafts: Record<string, string>;
  attachmentDrafts: AttachmentDrafts;
  draftVersions: Record<string, number>;
  selectedModel: string;
  theme: Theme;
  agentPermissionMode: AgentPermissionMode;
  active: Active | null;
  activeRuns: Record<string, Active>;
  pendingPermissions: Record<string, PendingPermission>;
  navVersion: number;
  mutationVersion: number;
  pendingWrites: number;
  deletingBots: string[];
  deletingConversations: string[];
  contextNotices: Record<string, ContextNotice>;
  conversationUsages: Record<string, ConversationUsage>;
  agentContextResets: Record<string, string>;
  contextIssues: Record<
    string,
    {
      issue: ContextIssue;
      draftVersion: number;
      model: string;
      submitted?: boolean | null;
    }
  >;
  pendingPermission: PendingPermission | null;
  permissionBusy: boolean;
  permissionModeBusy: boolean;
  workspace: string | null;
  workspaceBusy: boolean;
  codexTasks: CodexTask[];
  codexTaskReminder: {
    botId: string;
    conversationId: string;
    taskId: string;
    status: CodexTaskStatus;
  } | null;
  init: () => Promise<void>;
  enterBot: (id: string) => Promise<void>;
  open: (id: string) => Promise<void>;
  newChat: (
    kind?: SessionKind,
    options?: { botId?: string; workspace?: string | null },
  ) => Promise<void>;
  setDraft: (text: string) => void;
  pickAttachments: () => Promise<void>;
  addAttachmentPaths: (paths: string[]) => Promise<void>;
  addAttachmentImages: (files: File[]) => Promise<void>;
  retryDraftAttachment: (key: string) => Promise<void>;
  removeDraftAttachment: (key: string) => Promise<void>;
  referenceAttachment: (conversationId: string, attachment: Attachment) => void;
  retryAttachmentTurn: (userId: string) => Promise<void>;
  setTheme: (theme: Theme) => void;
  setAgentPermissionMode: (mode: AgentPermissionMode) => Promise<void>;
  setWorkspace: (path: string | null) => Promise<boolean>;
  setBotWorkspace: (botId: string, path: string | null) => Promise<string | null>;
  addProjectFolder: (path?: string | null) => Promise<string | null>;
  removeProjectFolder: (path: string) => Promise<void>;
  refresh: () => Promise<void>;
  send: (compatibilityBinding?: string, retryTurnId?: string, legacyAttachmentAgent?: boolean) => Promise<void>;
  stop: (conversationId?: string) => Promise<void>;
  resolvePermission: (
    allow: boolean,
    answers?: Record<string, string | string[]>,
    reason?: string,
    rememberForSession?: boolean,
  ) => Promise<void>;
  delegatedTasks: Record<string, DelegatedTaskEntry[]>;
  memoryCandidates: MemoryCandidateEntry[];
  loadDelegation: (parentId: string) => Promise<void>;
  receiveBackgroundChat: (payload: BackgroundChatEvent) => void;
  receiveDelegatedChat: (payload: DelegatedChatEvent) => void;
  reviewMemoryCandidate: (id: string, approve: boolean) => Promise<void>;
  loadCodexTasks: () => Promise<void>;
  invalidateCodexTasks: (botId: string) => void;
  handleCodexTaskChanged: (payload: CodexTaskChanged) => Promise<void>;
  remove: (id: string) => Promise<void>;
  removeBot: (id: string, count: number) => Promise<void>;
  saveBot: (input: BotInput) => Promise<Bot>;
  receive: (event: ChatEvent) => void;
}

export const draftKey = (bot: string, conversation: string | null) =>
  conversation ? `conversation:${conversation}` : `new:${bot}`;

/** P1：聊天入口固定为本机 Claude Code，不从 providers 决定。 */
export const CLAUDE_CODE_MODEL_ID = "claude-code";

export const omit = <T>(map: Record<string, T>, keys: string[]) =>
  Object.fromEntries(Object.entries(map).filter(([k]) => !keys.includes(k)));
