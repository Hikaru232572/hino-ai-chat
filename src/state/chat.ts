import { create } from "zustand";
import { bridge, desktop } from "../bridge";
import type {
  Attachment,
  Bot,
  BotInput,
  ChatEvent,
  Conversation,
  Message,
  Provider,
  Theme,
  AgentPermissionMode,
  AgentRuntime,
  ContextNotice,
  ContextIssue,
  ControlOperation,
  ToolPermission,
  CodexTask,
  CodexTaskChanged,
  CodexTaskStatus,
} from "../types";
import { mightMemoryControl } from "./memory-controls";
import { invalidateAvatar } from "../avatar";
import { appendEvent } from "./reducer";
import {
  loadAttachmentDrafts,
  MAX_DRAFT_ATTACHMENTS,
  retryableAttachmentTurn,
  saveAttachmentDrafts,
  type AttachmentDrafts,
  type AttachmentSource,
  type DraftAttachment,
} from "./attachments";

interface Active {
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
}
interface PendingPermission {
  permission: ToolPermission;
  requestId: string;
  conversationId: string;
  botId: string;
}
interface State {
  controlBusy: boolean;
  localControls: Record<string, ControlOperation>;
  ready: boolean;
  error: string | null;
  bots: Bot[];
  currentBotId: string;
  lastConversations: Record<string, string>;
  providers: Provider[];
  conversations: Conversation[];
  current: string | null;
  messages: Record<string, Message[]>;
  messageVersions: Record<string, number>;
  drafts: Record<string, string>;
  attachmentDrafts: AttachmentDrafts;
  draftVersions: Record<string, number>;
  selectedModel: string;
  theme: Theme;
  agentPermissionMode: AgentPermissionMode;
  agentRuntime: AgentRuntime;
  legacyMemoryEnabled: boolean;
  runtimeBusy: boolean;
  active: Active | null;
  navVersion: number;
  mutationVersion: number;
  pendingWrites: number;
  deletingBots: string[];
  deletingConversations: string[];
  contextNotices: Record<string, ContextNotice>;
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
  newChat: () => Promise<void>;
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
  setAgentRuntime: (runtime: AgentRuntime) => Promise<void>;
  setWorkspace: (path: string | null) => Promise<boolean>;
  refresh: () => Promise<void>;
  send: (compatibilityBinding?: string, retryTurnId?: string) => Promise<void>;
  stop: () => Promise<void>;
  resolvePermission: (
    allow: boolean,
    answers?: Record<string, string | string[]>,
    reason?: string,
  ) => Promise<void>;
  loadCodexTasks: () => Promise<void>;
  invalidateCodexTasks: (botId: string) => void;
  handleCodexTaskChanged: (payload: CodexTaskChanged) => Promise<void>;
  remove: (id: string, cleanupMemories?: boolean) => Promise<void>;
  removeBot: (id: string, count: number) => Promise<void>;
  saveBot: (input: BotInput) => Promise<Bot>;
  receive: (event: ChatEvent) => void;
}
export const draftKey = (bot: string, conversation: string | null) =>
  conversation ? `conversation:${conversation}` : `new:${bot}`;
/** P1：聊天入口固定为本机 Claude Code，不从 providers 决定。 */
export const CLAUDE_CODE_MODEL_ID = "claude-code";
let rememberQueue = Promise.resolve();
let refreshSequence = 0;
let codexLoadSequence = 0;
function remember(bot: string, conversation: string | null, version: number) {
  rememberQueue = rememberQueue
    .catch(() => {})
    .then(async () => {
      const s = useChat.getState();
      if (
        s.navVersion !== version ||
        s.currentBotId !== bot ||
        s.current !== conversation
      )
        return;
      try {
        await bridge.rememberConversation(bot, conversation);
      } catch (e) {
        if (useChat.getState().navVersion === version)
          useChat.setState({ error: String(e) });
      }
    });
}
const omit = <T>(map: Record<string, T>, keys: string[]) =>
  Object.fromEntries(Object.entries(map).filter(([k]) => !keys.includes(k)));

function attachmentScope(s: State) {
  return { botId: s.currentBotId, conversationId: s.current, key: draftKey(s.currentBotId, s.current) };
}

function attachmentScopeAvailable(s: State, scope: ReturnType<typeof attachmentScope>) {
  return !s.deletingBots.includes(scope.botId) &&
    (!scope.conversationId || s.conversations.some((c) => c.id === scope.conversationId)) &&
    !(scope.conversationId && s.deletingConversations.includes(scope.conversationId)) &&
    !(s.active?.sourceKey === scope.key && s.active.submittedAttachmentKeys?.length && !s.active.persistedUserMessageId);
}

const updateAttachmentDraft = (s: State, key: string, draft: AttachmentDrafts[string]) => ({
  attachmentDrafts: draft.items.length ? { ...s.attachmentDrafts, [key]: draft } : omit(s.attachmentDrafts, [key]),
});

function recoverAttachmentSubmissions(s: State, conversationId: string, messages: Message[], settled = false) {
  const attachmentDrafts = { ...s.attachmentDrafts };
  const drafts = { ...s.drafts };
  let changed = false;
  for (const [key, draft] of Object.entries(s.attachmentDrafts)) {
    const submitted = draft.submission;
    if (submitted?.conversationId !== conversationId || (!settled && s.active?.sourceKey === key)) continue;
    if (!messages.some((message) => message.role === "user" && message.id === submitted.userMessageId)) continue;
    const items = draft.items.filter((item) => !submitted.keys.includes(item.key));
    if (items.length) attachmentDrafts[key] = { ...draft, items, submission: undefined };
    else delete attachmentDrafts[key];
    if ((s.draftVersions[key] ?? 0) === submitted.version && (drafts[key] ?? "") === submitted.text) drafts[key] = "";
    changed = true;
  }
  return changed ? { attachmentDrafts, drafts } : {};
}

function discardDraftFiles(drafts: AttachmentDrafts, keys: string[]) {
  for (const key of keys) {
    const draft = drafts[key];
    if (!draft) continue;
    for (const item of draft.items) {
      if (item.state === "ready" && !item.reference) {
        void bridge.discardAttachment(draft.botId, draft.id, item.attachment.id).catch(() => {});
      }
    }
  }
}

async function importAttachments(scope: ReturnType<typeof attachmentScope>, sources: AttachmentSource[], retryKey?: string) {
  const s = useChat.getState();
  if (!sources.length || !attachmentScopeAvailable(s, scope)) return;
  const draft = s.attachmentDrafts[scope.key] ?? { id: crypto.randomUUID(), botId: scope.botId, items: [] };
  if (!retryKey && draft.items.length + sources.length > MAX_DRAFT_ATTACHMENTS) {
    if (attachmentScope(s).key === scope.key) useChat.setState({ error: "每条消息最多可添加 12 个附件。" });
    return;
  }
  const pending = sources.map((source): DraftAttachment & { state: "importing" } => ({
    key: retryKey ?? crypto.randomUUID(),
    name: "path" in source ? source.path.split(/[\\/]/).pop() || source.path : source.file.name || "截图.png",
    state: "importing",
    source,
  }));
  useChat.setState(updateAttachmentDraft(s, scope.key, {
    ...draft, items: retryKey ? draft.items.map((item) => item.key === retryKey ? pending[0] : item) : [...draft.items, ...pending],
  }));

  const complete = (item: typeof pending[number], attachment?: Attachment, error?: unknown) => {
    const live = useChat.getState();
    const current = live.attachmentDrafts[scope.key];
    if (current?.id !== draft.id || !current.items.some((candidate) => candidate.key === item.key)) {
      if (attachment) void bridge.discardAttachment(scope.botId, draft.id, attachment.id).catch(() => {});
      return;
    }
    const next: DraftAttachment = attachment
      ? { key: item.key, name: attachment.name, state: "ready", attachment }
      : { ...item, state: "failed", error: error ? String(error) : "无法导入文件。" };
    useChat.setState(updateAttachmentDraft(live, scope.key, {
      ...current, items: current.items.map((candidate) => candidate.key === item.key ? next : candidate),
    }));
  };

  const paths = pending.flatMap((item) => "path" in item.source ? [{ item, path: item.source.path }] : []);
  const pathImports = async () => {
    if (!paths.length) return;
    try {
      const results = await bridge.importAttachmentPaths(scope.botId, draft.id, paths.map(({ path }) => path));
      for (const [index, { item }] of paths.entries()) complete(item, results[index]?.attachment, results[index]?.error);
    } catch (error) {
      for (const { item } of paths) complete(item, undefined, error);
    }
  };
  const imageImports = async () => {
    for (const item of pending) {
      if (!("file" in item.source)) continue;
      const { file } = item.source;
      try {
        if (file.size > 8 * 1024 * 1024) throw new Error("粘贴的图片不能超过 8 MB。");
        const bytes = Array.from(new Uint8Array(await file.arrayBuffer()));
        complete(item, await bridge.importAttachmentBytes(scope.botId, draft.id, item.name, bytes));
      } catch (error) {
        complete(item, undefined, error);
      }
    }
  };
  await Promise.all([pathImports(), imageImports()]);
}
/** P4：Codex 任务完成时后端已向原会话落一条人格汇报消息；只追加新 ID。 */
async function appendCodexTaskMessages(conversationId: string) {
  const version = useChat.getState().navVersion;
  try {
    const rows = await bridge.messages(conversationId);
    if (
      useChat.getState().navVersion !== version ||
      !useChat.getState().conversations.some((c) => c.id === conversationId)
    )
      return;
    useChat.setState((s) => {
      const live = s.messages[conversationId] ?? [];
      const known = new Set(live.map((m) => m.id));
      const fresh = rows.filter((m) => !known.has(m.id));
      if (!fresh.length) return {};
      return {
        messages: { ...s.messages, [conversationId]: [...live, ...fresh] },
        messageVersions: { ...s.messageVersions, [conversationId]: (s.messageVersions[conversationId] ?? 0) + 1 },
      };
    });
  } catch (e) {
    useChat.setState({ error: String(e) });
  }
}
const { storageAvailable: _storageAvailable, ...initialDrafts } = loadAttachmentDrafts();
let attachmentCleanupTimer: number | undefined;

function reconcileAttachmentDrafts() {
  const persisted = loadAttachmentDrafts();
  if (!persisted.storageAvailable) return;
  const kept = Object.values(persisted.attachmentDrafts).flatMap((draft) =>
    draft.items.flatMap((item) => item.state === "ready" ? [item.attachment.id] : []),
  );
  void bridge.reconcileAttachmentDrafts(kept).catch(() => {});
}

export const useChat = create<State>((set, get) => ({
  controlBusy: false,
  localControls: {},
  ready: false,
  error: null,
  bots: [],
  currentBotId: "hino",
  lastConversations: {},
  providers: [],
  conversations: [],
  current: null,
  messages: {},
  messageVersions: {},
  ...initialDrafts,
  selectedModel: CLAUDE_CODE_MODEL_ID,
  theme: "system",
  agentPermissionMode: "requestApproval",
  agentRuntime: "sdk",
  legacyMemoryEnabled: false,
  runtimeBusy: false,
  active: null,
  navVersion: 0,
  mutationVersion: 0,
  pendingWrites: 0,
  deletingBots: [],
  deletingConversations: [],
  contextNotices: {},
  agentContextResets: {},
  contextIssues: {},
  pendingPermission: null,
  permissionBusy: false,
  permissionModeBusy: false,
  workspace: null,
  workspaceBusy: false,
  codexTasks: [],
  codexTaskReminder: null,
  init: async () => {
    try {
      const data = await bridge.bootstrap();
      if (typeof window !== "undefined") {
        reconcileAttachmentDrafts();
        window.clearTimeout(attachmentCleanupTimer);
        attachmentCleanupTimer = window.setTimeout(reconcileAttachmentDrafts, 3_601_000);
      }
      set({
        ...data,
        ready: true,
        error: null,
        selectedModel: CLAUDE_CODE_MODEL_ID,
        agentPermissionMode: data.agentPermissionMode ?? "requestApproval",
        agentRuntime: data.agentRuntime ?? "sdk",
        legacyMemoryEnabled: data.legacyMemoryEnabled === true,
      });
      await get().enterBot(
        data.bots.some((b) => b.id === data.lastBotId)
          ? data.lastBotId
          : "hino",
      );
    } catch (e) {
      set({ ready: true, error: String(e) });
    }
  },
  enterBot: async (id) => {
    if (!get().bots.some((b) => b.id === id) || get().deletingBots.includes(id))
      return;
    const rows = get().conversations.filter(
      (c) => c.botId === id && !get().deletingConversations.includes(c.id),
    );
    const chosen =
      rows.find((c) => c.id === get().lastConversations[id]) ?? rows[0];
    if (chosen) await get().open(chosen.id);
    else {
      set({ currentBotId: id, codexTaskReminder: null });
      await get().newChat();
    }
  },
  open: async (id) => {
    const c = get().conversations.find((c) => c.id === id);
    if (
      !c ||
      get().deletingBots.includes(c.botId) ||
      get().deletingConversations.includes(id)
    )
      return;
    const version = get().navVersion + 1;
    const messageVersion = get().messageVersions[id] ?? 0;
    set((s) => ({
      current: id,
      currentBotId: c.botId,
      error: null,
      navVersion: version,
      lastConversations: { ...s.lastConversations, [c.botId]: id },
      selectedModel: CLAUDE_CODE_MODEL_ID,
      workspace: null,
      codexTaskReminder: null,
    }));
    void bridge
      .agentWorkspace(id)
      .then((workspace) => {
        if (get().current === id) set({ workspace });
      })
      .catch((e) => {
        if (get().current === id) set({ error: String(e) });
      });
    remember(c.botId, id, version);
    try {
      const messages = await bridge.messages(id);
      if (
        !get().conversations.some((c) => c.id === id) ||
        get().deletingConversations.includes(id) ||
        get().deletingBots.includes(c.botId)
      )
        return;
      set((s) => {
        const keepLive =
          (s.messageVersions[id] ?? 0) !== messageVersion ||
          s.active?.conversationId === id;
        const live = s.messages[id] ?? [];
        const merged = keepLive
          ? [
              ...messages.map((m) => live.find((v) => v.id === m.id) ?? m),
              ...live.filter((m) => !messages.some((v) => v.id === m.id)),
            ]
          : messages;
        return {
          messages: { ...s.messages, [id]: merged },
          ...recoverAttachmentSubmissions(s, id, merged),
        };
      });
    } catch (e) {
      if (get().navVersion === version) set({ error: String(e) });
    }
  },
  newChat: async () => {
    const version = get().navVersion + 1;
    set({
      current: null,
      error: null,
      navVersion: version,
      selectedModel: CLAUDE_CODE_MODEL_ID,
      workspace: null,
      codexTaskReminder: null,
    });
    remember(get().currentBotId, null, version);
  },
  setDraft: (text) =>
    set((s) => {
      const key = draftKey(s.currentBotId, s.current);
      return {
        drafts: { ...s.drafts, [key]: text },
        draftVersions: {
          ...s.draftVersions,
          [key]: (s.draftVersions[key] ?? 0) + 1,
        },
      };
    }),
  pickAttachments: async () => {
    const scope = attachmentScope(get());
    if (!attachmentScopeAvailable(get(), scope)) return;
    try {
      const paths = await bridge.chooseAttachmentFiles();
      await importAttachments(scope, [...new Set(paths)].map((path) => ({ path })));
    } catch (error) {
      if (attachmentScope(get()).key === scope.key) set({ error: String(error) });
    }
  },
  addAttachmentPaths: (paths) =>
    importAttachments(attachmentScope(get()), [...new Set(paths)].map((path) => ({ path }))),
  addAttachmentImages: (files) =>
    importAttachments(attachmentScope(get()), files.map((file) => ({ file }))),
  retryDraftAttachment: async (key) => {
    const s = get();
    const scope = attachmentScope(s);
    const item = s.attachmentDrafts[scope.key]?.items.find((candidate) => candidate.key === key);
    if (item?.state === "failed") await importAttachments(scope, [item.source], key);
  },
  removeDraftAttachment: async (key) => {
    const s = get();
    const scope = attachmentScope(s);
    const draft = s.attachmentDrafts[scope.key];
    const item = draft?.items.find((candidate) => candidate.key === key);
    if (!item || !attachmentScopeAvailable(s, scope)) return;
    if (item.state === "ready" && !item.reference) {
      if (item.discarding) return;
      set(updateAttachmentDraft(s, scope.key, {
        ...draft, items: draft.items.map((candidate) => candidate.key === key ? { ...item, discarding: true } : candidate),
      }));
      try {
        await bridge.discardAttachment(scope.botId, draft.id, item.attachment.id);
      } catch (error) {
        const live = get();
        const current = live.attachmentDrafts[scope.key];
        if (current?.id === draft.id) {
          set({ ...updateAttachmentDraft(live, scope.key, {
            ...current, items: current.items.map((candidate) => candidate.key === key ? item : candidate),
          }), ...(attachmentScope(live).key === scope.key ? { error: String(error) } : {}) });
        }
        return;
      }
    }
    const live = get();
    const current = live.attachmentDrafts[scope.key];
    if (current?.id === draft.id) {
      set(updateAttachmentDraft(live, scope.key, {
        ...current, items: current.items.filter((candidate) => candidate.key !== key),
      }));
    }
  },
  referenceAttachment: (conversationId, attachment) => {
    const s = get();
    const scope = attachmentScope(s);
    if (scope.conversationId !== conversationId || !attachmentScopeAvailable(s, scope)) return;
    if (!s.messages[conversationId]?.some((message) => message.attachments?.some((item) => item.id === attachment.id))) return;
    const draft = s.attachmentDrafts[scope.key] ?? { id: crypto.randomUUID(), botId: scope.botId, items: [] };
    if (draft.items.some((item) => item.state === "ready" && item.attachment.id === attachment.id)) return;
    if (draft.items.length >= MAX_DRAFT_ATTACHMENTS) {
      set({ error: "每条消息最多可添加 12 个附件。" });
      return;
    }
    set(updateAttachmentDraft(s, scope.key, {
      ...draft,
      items: [...draft.items, { key: crypto.randomUUID(), name: attachment.name, state: "ready", attachment, reference: true }],
    }));
  },
  retryAttachmentTurn: async (userId) => {
    const s = get();
    if (!s.current || retryableAttachmentTurn(s.messages[s.current] ?? [])?.userId !== userId) return;
    await s.send(undefined, userId);
  },
  setTheme: (theme) => {
    set({ theme });
    void bridge.theme(theme).catch((e) => set({ error: String(e) }));
  },
  setAgentPermissionMode: async (mode) => {
    if (
      get().active ||
      get().permissionModeBusy ||
      get().agentPermissionMode === mode
    )
      return;
    set({ permissionModeBusy: true, error: null });
    try {
      await bridge.setAgentPermissionMode(mode);
      set({ agentPermissionMode: mode });
    } catch (e) {
      set({ error: String(e) });
    } finally {
      set({ permissionModeBusy: false });
    }
  },
  setAgentRuntime: async (runtime) => {
    if (
      get().active ||
      get().runtimeBusy ||
      get().agentRuntime === runtime
    )
      return;
    set({ runtimeBusy: true, error: null });
    try {
      await bridge.setAgentRuntime(runtime);
      set({ agentRuntime: runtime });
    } catch (e) {
      set({ error: String(e) });
    } finally {
      set({ runtimeBusy: false });
    }
  },
  setWorkspace: async (path) => {
    const conversation = get().current;
    if (!conversation || get().active || get().workspaceBusy) return false;
    set({ workspaceBusy: true, error: null });
    try {
      const workspace = await bridge.setAgentWorkspace(conversation, path);
      if (get().current === conversation) set({ workspace });
      return true;
    } catch (e) {
      set({ error: String(e) });
      return false;
    } finally {
      set({ workspaceBusy: false });
    }
  },
  refresh: async () => {
    const sequence = ++refreshSequence;
    const revision = get().mutationVersion;
    try {
      const data = await bridge.bootstrap();
      if (
        sequence !== refreshSequence ||
        revision !== get().mutationVersion ||
        get().pendingWrites
      )
        return;
      set({
        bots: data.bots,
        providers: data.providers,
        conversations: data.conversations,
        selectedModel: CLAUDE_CODE_MODEL_ID,
      });
    } catch (e) {
      set({ error: String(e) });
    }
  },
  send: async (compatibilityBinding, retryTurnId) => {
    const origin = get();
    const permissionMode = origin.agentPermissionMode;
    const bot = origin.currentBotId;
    const source = draftKey(bot, origin.current);
    const text = retryTurnId ? "" : origin.drafts[source] ?? "";
    const attachmentDraft = retryTurnId ? undefined : origin.attachmentDrafts[source];
    const items = attachmentDraft?.items ?? [];
    const ready = items.filter((item): item is Extract<DraftAttachment, { state: "ready" }> =>
      item.state === "ready" && !item.discarding,
    );
    const attachmentKeys = ready.map((item) => item.key);
    const model = CLAUDE_CODE_MODEL_ID;
    if (origin.legacyMemoryEnabled && origin.controlBusy && !items.length && mightMemoryControl(text)) return;
    if (
      origin.legacyMemoryEnabled &&
      text?.trim() &&
      !items.length &&
      mightMemoryControl(text) &&
      !origin.controlBusy &&
      !origin.deletingBots.includes(bot) &&
      !(origin.current && origin.deletingConversations.includes(origin.current))
    ) {
      set({ controlBusy: true, error: null });
      try {
        const result = await bridge.interpretMemoryControl(
          bot,
          origin.current,
          crypto.randomUUID(),
          text,
        );
        if (result) {
          set((s) => ({
            localControls: { ...s.localControls, [bot]: result },
            ...((s.draftVersions[source] ?? 0) ===
              (origin.draftVersions[source] ?? 0) && s.drafts[source] === text
              ? { drafts: { ...s.drafts, [source]: "" } }
              : {}),
          }));
          return;
        }
      } catch (e) {
        if (get().currentBotId === bot) set({ error: String(e) });
        return;
      } finally {
        set({ controlBusy: false });
      }
      if (
        get().currentBotId !== bot ||
        get().current !== origin.current ||
        get().drafts[source] !== text
      )
        return;
    }
    if (
      origin.active ||
      origin.permissionModeBusy ||
      (!retryTurnId && (!text.trim() && !ready.length || ready.length !== items.length)) ||
      origin.deletingBots.includes(bot) ||
      (origin.current && origin.deletingConversations.includes(origin.current))
    )
      return;
    const choice = origin.current
      ? origin.contextIssues[origin.current]
      : undefined;
    if (
      compatibilityBinding &&
      (!choice ||
        choice.issue.kind !== "compatibilityChoice" ||
        choice.issue.binding !== compatibilityBinding ||
        choice.draftVersion !== (origin.draftVersions[source] ?? 0) ||
        choice.model !== model)
    ) {
      set({ error: "草稿或模型已变化，请重新检查上下文。" });
      return;
    }
    const operationId = crypto.randomUUID();
    const navigation = origin.navVersion;
    let preparing = true;
    const releasePreparation = () => {
      if (!preparing) return;
      preparing = false;
      set((s) => ({
        pendingWrites: s.pendingWrites - 1,
        mutationVersion: s.mutationVersion + 1,
      }));
    };
    set({
      error: null,
      pendingWrites: origin.pendingWrites + 1,
      mutationVersion: origin.mutationVersion + 1,
      active: {
        operationId,
        requestId: "pending",
        botId: bot,
        conversationId: origin.current ?? "",
        cancelPending: false,
        sourceKey: source,
        submittedVersion: origin.draftVersions[source] ?? 0,
        submittedText: text,
        submittedAttachmentKeys: attachmentKeys,
        retryTurnId,
      },
    });
    let conv = origin.current;
    const recoverAfterSend = async () => {
      const conversationId = conv;
      if (!conversationId || (!attachmentKeys.length && !retryTurnId)) return;
      try {
        const rows = await bridge.messages(conversationId);
        set((s) => {
          if (s.active?.operationId !== operationId ||
              !s.conversations.some((conversation) => conversation.id === conversationId)) return {};
          const old = s.messages[conversationId] ?? [];
          const byId = new Map(rows.map((message) => [message.id, message]));
          const known = new Set(old.map((message) => message.id));
          return {
            messages: {
              ...s.messages,
              [conversationId]: [...old.map((message) => byId.get(message.id) ?? message), ...rows.filter((message) => !known.has(message.id))],
            },
            messageVersions: { ...s.messageVersions, [conversationId]: (s.messageVersions[conversationId] ?? 0) + 1 },
            ...recoverAttachmentSubmissions(s, conversationId, rows, true),
          };
        });
      } catch {
        // A submission without an acknowledgement is reconciled when history is loaded again.
      }
    };
    try {
      if (!conv) {
        const c = await bridge.newConversation(bot, null);
        conv = c.id;
        if (
          !get().bots.some((b) => b.id === bot) ||
          get().deletingBots.includes(bot)
        )
          return;
        set((s) => {
          const stay =
            s.navVersion === navigation &&
            s.currentBotId === bot &&
            s.current === null;
          const target = draftKey(bot, c.id);
          return {
            conversations: [c, ...s.conversations.filter((v) => v.id !== c.id)],
            ...(stay
              ? {
                  current: c.id,
                  navVersion: s.navVersion + 1,
                  drafts: {
                    ...s.drafts,
                    [target]: s.drafts[source] ?? "",
                    [source]: "",
                  },
                  draftVersions: {
                    ...s.draftVersions,
                    [target]: s.draftVersions[source] ?? 0,
                    [source]: (s.draftVersions[source] ?? 0) + 1,
                  },
                  ...(s.attachmentDrafts[source] ? {
                    attachmentDrafts: { ...omit(s.attachmentDrafts, [source]), [target]: s.attachmentDrafts[source] },
                  } : {}),
                }
              : {}),
            active:
              s.active?.operationId === operationId
                ? {
                    ...s.active,
                    conversationId: c.id,
                    sourceKey: stay ? target : source,
                  }
                : s.active,
          };
        });
        if (get().current === conv && get().currentBotId === bot)
          remember(bot, conv, get().navVersion);
      }
      if (
        get().active?.operationId !== operationId ||
        !get().conversations.some((c) => c.id === conv) ||
        get().deletingBots.includes(bot) ||
        get().deletingConversations.includes(conv)
      )
        return;
      if (get().active?.cancelPending) return;
      let submissionId: string | undefined;
      if (attachmentDraft && attachmentKeys.length) {
        const key = get().active!.sourceKey;
        const draft = get().attachmentDrafts[key];
        const previous = draft.submission;
        submissionId = previous && previous.conversationId === conv && previous.text === text &&
          attachmentKeys.length === previous.keys.length && attachmentKeys.every((value, index) => value === previous.keys[index])
          ? previous.userMessageId : crypto.randomUUID();
        set(updateAttachmentDraft(get(), key, {
          ...draft, submission: {
            conversationId: conv, userMessageId: submissionId, keys: attachmentKeys, text,
            version: origin.draftVersions[source] ?? 0,
          },
        }));
      }
      await bridge.send(
        conv,
        model,
        text,
        (e) => {
          if (get().active?.operationId === operationId) {
            if (e.kind === "started" && (!attachmentKeys.length || e.userMessageId)) releasePreparation();
            get().receive(e);
          }
        },
        compatibilityBinding,
        permissionMode,
        retryTurnId ? { retryTurnId } : submissionId ? {
          attachmentDraftId: attachmentDraft?.id,
          attachmentIds: ready.map((item) => item.attachment.id),
          attachmentSubmissionId: submissionId,
        } : undefined,
      );
      if (submissionId && !get().active?.persistedUserMessageId) await recoverAfterSend();
    } catch (e) {
      set({
        error: `${origin.bots.find((b) => b.id === bot)?.name ?? "人物"}：${String(e)}`,
      });
      await recoverAfterSend();
    } finally {
      releasePreparation();
      if (get().active?.operationId === operationId)
        set({ active: null, pendingPermission: null });
      void get().refresh();
    }
  },
  stop: async () => {
    const active = get().active;
    if (!active) return;
    if (active.requestId === "pending") {
      set({ active: { ...active, cancelPending: true } });
      return;
    }
    try {
      await bridge.stop(active.requestId);
      if (get().pendingPermission?.requestId === active.requestId)
        set({ pendingPermission: null });
    } catch (e) {
      set({ error: String(e) });
    }
  },
  resolvePermission: async (allow, answers, reason) => {
    const pending = get().pendingPermission;
    if (!pending || get().permissionBusy) return;
    set({ permissionBusy: true, error: null });
    try {
      await bridge.resolveToolPermission(
        pending.requestId,
        pending.permission.id,
        allow,
        answers,
        reason,
      );
      set((s) => ({
        pendingPermission:
          s.pendingPermission?.permission.id === pending.permission.id
            ? null
            : s.pendingPermission,
      }));
    } catch (e) {
      set({ error: String(e) });
    } finally {
      set({ permissionBusy: false });
    }
  },
  loadCodexTasks: async () => {
    if (!desktop) return;
    const bot = get().currentBotId;
    const sequence = ++codexLoadSequence;
    try {
      const tasks = await bridge.listCodexTasks(bot);
      if (get().currentBotId !== bot || sequence !== codexLoadSequence) return;
      set({ codexTasks: tasks });
    } catch (e) {
      if (sequence === codexLoadSequence) set({ error: String(e) });
    }
  },
  invalidateCodexTasks: (botId) => {
    if (get().codexTaskReminder?.botId === botId) set({ codexTaskReminder: null });
    if (get().currentBotId !== botId) return;
    codexLoadSequence++;
    set({ codexTasks: [] });
    void get().loadCodexTasks();
  },
  handleCodexTaskChanged: async (payload) => {
    if (payload.botId === get().currentBotId) await get().loadCodexTasks();
    if (payload.status !== "completed" && payload.status !== "failed")
      return;
    const state = get();
    if (payload.conversationId !== state.current) {
      set({
        codexTaskReminder: {
          botId: payload.botId,
          conversationId: payload.conversationId,
          taskId: payload.taskId,
          status: payload.status,
        },
      });
      return;
    }
    if (!state.conversations.some((c) => c.id === payload.conversationId))
      return;
    await appendCodexTaskMessages(payload.conversationId);
  },
  receive: (e) => {
    const a = get().active;
    if (
      !a ||
      a.conversationId !== e.conversationId ||
      (a.requestId !== "pending" && a.requestId !== e.requestId) ||
      !get().conversations.some((c) => c.id === e.conversationId)
    )
      return;
    if (e.kind === "preparing") {
      set({ active: { ...a, requestId: e.requestId } });
      if (a.cancelPending) void get().stop();
      return;
    }
    if (e.kind === "notice") {
      if (e.notice)
        set((s) => ({
          contextNotices: {
            ...s.contextNotices,
            [e.conversationId]: e.notice!,
          },
        }));
      return;
    }
    if (e.kind === "sending") {
      set({ active: { ...a, activity: "请求已发送，等待模型输出" } });
      return;
    }
    if (e.kind === "agent_context_reset" && e.status) {
      set((s) => ({ agentContextResets: { ...s.agentContextResets, [e.conversationId]: e.status! } }));
      return;
    }
    if (e.kind === "activity") {
      if (e.status)
        set({ active: { ...a, activity: e.status } });
      return;
    }
    if (e.kind === "tool_permission" && e.permission) {
      set({
        pendingPermission: {
          permission: e.permission,
          requestId: e.requestId,
          conversationId: e.conversationId,
          botId: a.botId,
        },
      });
      return;
    }
    if (e.kind === "local_control" && e.control) {
      get().invalidateCodexTasks(a.botId);
      set((s) => ({
        localControls: { ...s.localControls, [a.botId]: e.control! },
      }));
      return;
    }
    if (e.kind === "blocked") {
      set((s) => ({
        error: e.error ?? "请求未发送，草稿已保留。",
        ...(e.issue
          ? {
              contextIssues: {
                ...s.contextIssues,
                [e.conversationId]: {
                  issue: e.issue,
                  submitted: e.submitted,
                  draftVersion: a.submittedVersion,
                  model:
                    s.conversations.find((c) => c.id === e.conversationId)
                      ?.modelEntryId ?? s.selectedModel,
                },
              },
            }
          : {}),
      }));
      return;
    }
    if (e.kind === "started") {
      set((s) => {
        const old = s.messages[e.conversationId] ?? [];
        const rows = (e.messages ?? []).filter(
          (m) => !old.some((v) => v.id === m.id),
        );
        const committed = e.submitted === true && !!e.userMessageId;
        const draft = s.attachmentDrafts[a.sourceKey];
        const submittedKeys = a.submittedAttachmentKeys ?? [];
        const clearText = !a.retryTurnId && (committed || !submittedKeys.length) &&
          (s.draftVersions[a.sourceKey] ?? 0) === a.submittedVersion;
        const live = a.retryTurnId
          ? old.map((message) => message.role === "assistant"
            ? (e.messages ?? []).find((row) => row.id === message.id) ?? message
            : message)
          : old;
        return {
          contextIssues: omit(s.contextIssues, [e.conversationId]),
          active: {
            ...a, requestId: e.requestId,
            persistedUserMessageId: committed && (submittedKeys.length || a.retryTurnId) ? e.userMessageId! : a.persistedUserMessageId,
          },
          messages: { ...s.messages, [e.conversationId]: [...live, ...rows] },
          messageVersions: {
            ...s.messageVersions,
            [e.conversationId]: (s.messageVersions[e.conversationId] ?? 0) + 1,
          },
          lastConversations: {
            ...s.lastConversations,
            [a.botId]: e.conversationId,
          },
          ...(clearText ? { drafts: { ...s.drafts, [a.sourceKey]: "" } } : {}),
          ...(committed && draft && submittedKeys.length ? updateAttachmentDraft(s, a.sourceKey, {
            ...draft, submission: undefined, items: draft.items.filter((item) => !submittedKeys.includes(item.key)),
          }) : {}),
        };
      });
      if (a.cancelPending) void get().stop();
      void get().refresh();
      return;
    }
    set((s) => ({
      ...(e.submitted === false &&
      !a.persistedUserMessageId &&
      a.submittedText &&
      (s.draftVersions[a.sourceKey] ?? 0) === a.submittedVersion &&
      !s.drafts[a.sourceKey]
        ? { drafts: { ...s.drafts, [a.sourceKey]: a.submittedText } }
        : {}),
      ...(e.issue
        ? {
            contextIssues: {
              ...s.contextIssues,
              [e.conversationId]: {
                issue: e.issue,
                submitted: e.submitted,
                draftVersion: a.submittedVersion,
                model:
                  s.conversations.find((c) => c.id === e.conversationId)
                    ?.modelEntryId ?? "",
              },
            },
          }
        : {}),
      messageVersions: {
        ...s.messageVersions,
        [e.conversationId]: (s.messageVersions[e.conversationId] ?? 0) + 1,
      },
      messages: {
        ...s.messages,
        [e.conversationId]: (s.messages[e.conversationId] ?? []).map((m) =>
          e.kind === "delta"
            ? appendEvent(m, { ...e, delta: e.delta ?? "" })
            : m.id === e.messageId
              ? { ...m, status: e.status ?? "complete", error: e.error }
              : m,
        ),
      },
      ...(e.kind === "delta"
        ? { active: { ...a, activity: "正在接收回复" } }
        : {}),
      ...(e.kind === "delta" ? {} : { pendingPermission: null }),
    }));
  },
  remove: async (id, cleanupMemories = false) => {
    if (get().deletingConversations.includes(id)) return;
    set((s) => ({
      deletingConversations: [...s.deletingConversations, id],
      pendingWrites: s.pendingWrites + 1,
      mutationVersion: s.mutationVersion + 1,
    }));
    try {
      await bridge.deleteConversation(id, cleanupMemories);
      const wasCurrent = get().current === id;
      const bot = get().currentBotId;
      const key = `conversation:${id}`;
      discardDraftFiles(get().attachmentDrafts, [key]);
      set((s) => ({
        conversations: s.conversations.filter((c) => c.id !== id),
        ...(s.current === id ? { current: null } : {}),
        messages: omit(s.messages, [id]),
        messageVersions: omit(s.messageVersions, [id]),
        drafts: omit(s.drafts, [key]),
        attachmentDrafts: omit(s.attachmentDrafts, [key]),
        draftVersions: omit(s.draftVersions, [key]),
        active: s.active?.conversationId === id ? null : s.active,
        pendingPermission:
          s.pendingPermission?.conversationId === id
            ? null
            : s.pendingPermission,
      }));
      if (wasCurrent) await get().enterBot(bot);
    } catch (e) {
      set({ error: String(e) });
      throw e;
    } finally {
      set((s) => ({
        deletingConversations: s.deletingConversations.filter((v) => v !== id),
        pendingWrites: s.pendingWrites - 1,
        mutationVersion: s.mutationVersion + 1,
      }));
    }
  },
  removeBot: async (id, count) => {
    if (id === "hino" || get().deletingBots.includes(id)) return;
    set((s) => ({
      deletingBots: [...s.deletingBots, id],
      pendingWrites: s.pendingWrites + 1,
      mutationVersion: s.mutationVersion + 1,
    }));
    try {
      await bridge.deleteBot(id, count);
      invalidateAvatar(id);
      set((s) => {
        const ids = s.conversations
          .filter((c) => c.botId === id)
          .map((c) => c.id);
        const keys = [`new:${id}`, ...ids.map((v) => `conversation:${v}`)];
        return {
          bots: s.bots.filter((b) => b.id !== id),
          conversations: s.conversations.filter((c) => c.botId !== id),
          messages: omit(s.messages, ids),
          messageVersions: omit(s.messageVersions, ids),
          drafts: omit(s.drafts, keys),
          attachmentDrafts: omit(s.attachmentDrafts, keys),
          draftVersions: omit(s.draftVersions, keys),
          lastConversations: omit(s.lastConversations, [id]),
          active: s.active?.botId === id ? null : s.active,
          pendingPermission:
            s.pendingPermission?.botId === id ? null : s.pendingPermission,
        };
      });
      if (get().currentBotId === id) await get().enterBot("hino");
    } catch (e) {
      set({ error: String(e) });
      throw e;
    } finally {
      set((s) => ({
        deletingBots: s.deletingBots.filter((v) => v !== id),
        pendingWrites: s.pendingWrites - 1,
        mutationVersion: s.mutationVersion + 1,
      }));
    }
  },
  saveBot: async (input) => {
    set((s) => ({
      pendingWrites: s.pendingWrites + 1,
      mutationVersion: s.mutationVersion + 1,
    }));
    try {
      const bot = await bridge.saveBot(input);
      invalidateAvatar(bot.id);
      set((s) => ({
        bots: input.id
          ? s.bots.map((b) => (b.id === bot.id ? bot : b))
          : [...s.bots, bot],
      }));
      return bot;
    } finally {
      set((s) => ({
        pendingWrites: s.pendingWrites - 1,
        mutationVersion: s.mutationVersion + 1,
      }));
    }
  },
}));

useChat.subscribe((s, previous) => {
  if (s.attachmentDrafts !== previous.attachmentDrafts ||
      (s.drafts !== previous.drafts && Object.keys(s.attachmentDrafts).length)) {
    saveAttachmentDrafts(s.attachmentDrafts, s.drafts, s.draftVersions);
  }
});
