import { create } from "zustand";
import type { SessionKind } from "../types";
import { invalidateAvatar } from "../avatar";
import { bridge, desktop } from "../bridge";
import {
  attachmentScope,
  attachmentScopeAvailable,
  discardDraftFiles,
  importAttachments,
  reconcileAttachmentDrafts,
  recoverAttachmentSubmissions,
  updateAttachmentDraft,
} from "./attachment-actions";
import {
  loadAttachmentDrafts,
  MAX_DRAFT_ATTACHMENTS,
  retryableAttachmentTurn,
  saveAttachmentDrafts,
  type DraftAttachment,
} from "./attachments";
import {
  CLAUDE_CODE_MODEL_ID,
  draftKey,
  omit,
  type ChatState,
} from "./chat-types";
import {
  applyChatEvent,
  findActiveRun,
  hasAnyActiveRun,
} from "./run-events";
import { useWorkbench } from "./workbench";

export { CLAUDE_CODE_MODEL_ID, draftKey } from "./chat-types";
export type { Active, ChatState, PendingPermission } from "./chat-types";

let rememberQueue = Promise.resolve();
let refreshSequence = 0;
let codexLoadSequence = 0;
const delegationLoads = new Map<string, number>();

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

/** P4：Codex 任务完成时后端已向原会话落一条人格汇报消息；只追加新 ID。 */
export async function appendConversationMessages(conversationId: string) {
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
        messageVersions: {
          ...s.messageVersions,
          [conversationId]: (s.messageVersions[conversationId] ?? 0) + 1,
        },
      };
    });
  } catch (e) {
    useChat.setState({ error: String(e) });
  }
}

const { storageAvailable: _storageAvailable, ...initialDrafts } =
  loadAttachmentDrafts();
let attachmentCleanupTimer: number | undefined;

export const useChat = create<ChatState>((set, get) => {
  const storeAccess = {
    get,
    set: (partial: Partial<ChatState>) => set(partial),
  };
  return {
    ready: false,
    error: null,
    bots: [],
    currentBotId: "hino",
    lastConversations: {},
    providers: [],
    conversations: [],
    projectFolders: [],
    current: null,
    messages: {},
    messageVersions: {},
    ...initialDrafts,
    selectedModel: CLAUDE_CODE_MODEL_ID,
    draftAgentModels: {},
    draftSessionKind: "hino_personal",
    theme: "system",
    agentPermissionMode: "requestApproval",
    active: null,
    activeRuns: {},
    pendingPermissions: {},
    navVersion: 0,
    mutationVersion: 0,
    pendingWrites: 0,
    deletingBots: [],
    deletingConversations: [],
    contextNotices: {},
    conversationUsages: {},
    agentContextResets: {},
    contextIssues: {},
    pendingPermission: null,
    permissionBusy: false,
    permissionModeBusy: false,
    workspace: null,
    workspaceBusy: false,
    delegatedTasks: {},
    memoryCandidates: [],
    codexTasks: [],
    codexTaskReminder: null,
    init: async () => {
      try {
        const data = await bridge.bootstrap();
        if (typeof window !== "undefined") {
          reconcileAttachmentDrafts();
          window.clearTimeout(attachmentCleanupTimer);
          attachmentCleanupTimer = window.setTimeout(
            reconcileAttachmentDrafts,
            3_601_000,
          );
        }
        set({
          ...data,
          projectFolders: data.projectFolders ?? [],
          ready: true,
          error: null,
          selectedModel: CLAUDE_CODE_MODEL_ID,
          agentPermissionMode: data.agentPermissionMode ?? "requestApproval",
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
      if (
        !get().bots.some((b) => b.id === id) ||
        get().deletingBots.includes(id)
      )
        return;
      const rows = get().conversations.filter(
        (c) => c.botId === id && !get().deletingConversations.includes(c.id)
          && (id !== "hino" || c.sessionKind !== "agent_task"),
      );
      const chosen =
        rows.find((c) => c.id === get().lastConversations[id]) ?? rows[0];
      if (chosen) await get().open(chosen.id);
      else {
        set({ currentBotId: id, codexTaskReminder: null });
        await get().newChat(id === "hino" ? "hino_personal" : "bot_personal");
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
        active: findActiveRun(s, id),
        pendingPermission:
          s.pendingPermissions[id] ??
          (s.pendingPermission?.conversationId === id
            ? s.pendingPermission
            : null),
      }));
      void bridge
        .agentWorkspace(id)
        .then((workspace) => {
          if (get().current === id) set({ workspace });
        })
        .catch((e) => {
          if (get().current === id) set({ error: String(e) });
        });
      void bridge
        .conversationUsage(id)
        .then((usage) => {
          if (usage && get().conversations.some((c) => c.id === id)) {
            set((s) => ({
              conversationUsages: { ...s.conversationUsages, [id]: usage },
            }));
          }
        })
        .catch(() => {
          // Non-fatal telemetry lookup failure; keep existing state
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
            !!findActiveRun(s, id);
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
    newChat: async (kind = "agent_task", options) => {
      const version = get().navVersion + 1;
      const targetBotId =
        options?.botId ?? (kind === "agent_task" ? "hino" : get().currentBotId);
      const resolvedKind: SessionKind =
        targetBotId === "hino" ? kind : "bot_personal";
      const botWorkspace =
        get().bots.find((b) => b.id === targetBotId)?.workspace ?? null;
      const initialWorkspace =
        resolvedKind === "agent_task"
          ? (options?.workspace ?? null)
          : botWorkspace;
      set({
        current: null,
        currentBotId: targetBotId,
        draftSessionKind: resolvedKind,
        error: null,
        navVersion: version,
        selectedModel: CLAUDE_CODE_MODEL_ID,
        workspace: initialWorkspace,
        codexTaskReminder: null,
        active: null,
        pendingPermission: null,
      });
      remember(targetBotId, null, version);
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
        await importAttachments(
          storeAccess,
          scope,
          [...new Set(paths)].map((path) => ({ path })),
        );
      } catch (error) {
        if (attachmentScope(get()).key === scope.key)
          set({ error: String(error) });
      }
    },
    addAttachmentPaths: (paths) =>
      importAttachments(
        storeAccess,
        attachmentScope(get()),
        [...new Set(paths)].map((path) => ({ path })),
      ),
    addAttachmentImages: (files) =>
      importAttachments(
        storeAccess,
        attachmentScope(get()),
        files.map((file) => ({ file })),
      ),
    retryDraftAttachment: async (key) => {
      const s = get();
      const scope = attachmentScope(s);
      const item = s.attachmentDrafts[scope.key]?.items.find(
        (candidate) => candidate.key === key,
      );
      if (item?.state === "failed")
        await importAttachments(storeAccess, scope, [item.source], key);
    },
    removeDraftAttachment: async (key) => {
      const s = get();
      const scope = attachmentScope(s);
      const draft = s.attachmentDrafts[scope.key];
      const item = draft?.items.find((candidate) => candidate.key === key);
      if (!item || !attachmentScopeAvailable(s, scope)) return;
      if (item.state === "ready" && !item.reference) {
        if (item.discarding) return;
        set(
          updateAttachmentDraft(s, scope.key, {
            ...draft,
            items: draft.items.map((candidate) =>
              candidate.key === key ? { ...item, discarding: true } : candidate,
            ),
          }),
        );
        try {
          await bridge.discardAttachment(
            scope.botId,
            draft.id,
            item.attachment.id,
          );
        } catch (error) {
          const live = get();
          const current = live.attachmentDrafts[scope.key];
          if (current?.id === draft.id) {
            set({
              ...updateAttachmentDraft(live, scope.key, {
                ...current,
                items: current.items.map((candidate) =>
                  candidate.key === key ? item : candidate,
                ),
              }),
              ...(attachmentScope(live).key === scope.key
                ? { error: String(error) }
                : {}),
            });
          }
          return;
        }
      }
      const live = get();
      const current = live.attachmentDrafts[scope.key];
      if (current?.id === draft.id) {
        set(
          updateAttachmentDraft(live, scope.key, {
            ...current,
            items: current.items.filter((candidate) => candidate.key !== key),
          }),
        );
      }
    },
    referenceAttachment: (conversationId, attachment) => {
      const s = get();
      const scope = attachmentScope(s);
      if (
        scope.conversationId !== conversationId ||
        !attachmentScopeAvailable(s, scope)
      )
        return;
      if (
        !s.messages[conversationId]?.some((message) =>
          message.attachments?.some((item) => item.id === attachment.id),
        )
      )
        return;
      const draft = s.attachmentDrafts[scope.key] ?? {
        id: crypto.randomUUID(),
        botId: scope.botId,
        items: [],
      };
      if (
        draft.items.some(
          (item) => item.state === "ready" && item.attachment.id === attachment.id,
        )
      )
        return;
      if (draft.items.length >= MAX_DRAFT_ATTACHMENTS) {
        set({ error: "每条消息最多可添加 12 个附件。" });
        return;
      }
      set(
        updateAttachmentDraft(s, scope.key, {
          ...draft,
          items: [
            ...draft.items,
            {
              key: crypto.randomUUID(),
              name: attachment.name,
              state: "ready",
              attachment,
              reference: true,
            },
          ],
        }),
      );
    },
    retryAttachmentTurn: async (userId) => {
      const s = get();
      if (
        !s.current ||
        retryableAttachmentTurn(s.messages[s.current] ?? [])?.userId !== userId
      )
        return;
      await s.send(undefined, userId);
    },
    setTheme: (theme) => {
      set({ theme });
      void bridge.theme(theme).catch((e) => set({ error: String(e) }));
    },
    setAgentPermissionMode: async (mode) => {
      if (
        hasAnyActiveRun(get()) ||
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
    setWorkspace: async (path) => {
      const conversation = get().current;
      const runKey = conversation ?? draftKey(get().currentBotId, null);
      if (findActiveRun(get(), runKey) || get().workspaceBusy) return false;
      const cleaned = path?.trim() || null;
      if (!conversation) {
        set({ workspace: cleaned, error: null });
        return true;
      }
      set({ workspaceBusy: true, error: null });
      try {
        const workspace = await bridge.setAgentWorkspace(conversation, cleaned);
        set((s) => ({
          ...(s.current === conversation ? { workspace } : {}),
          conversations: s.conversations.map((c) =>
            c.id === conversation ? { ...c, workspace } : c,
          ),
        }));
        return true;
      } catch (e) {
        set({ error: String(e) });
        return false;
      } finally {
        set({ workspaceBusy: false });
      }
    },
    setBotWorkspace: async (botId, path) => {
      const cleaned = path?.trim() || null;
      const workspace = await bridge.setBotWorkspace(botId, cleaned);
      set((s) => {
        const activeConv = s.current
          ? s.conversations.find((c) => c.id === s.current)
          : undefined;
        const matchesCurrent =
          s.currentBotId === botId &&
          (activeConv
            ? activeConv.sessionKind !== "agent_task"
            : s.draftSessionKind !== "agent_task");
        return {
          bots: s.bots.map((b) => (b.id === botId ? { ...b, workspace } : b)),
          ...(matchesCurrent ? { workspace } : {}),
        };
      });
      return workspace;
    },
    addProjectFolder: async (path) => {
      const chosen =
        path !== undefined ? path : await bridge.chooseWorkspaceDirectory();
      const cleaned = chosen?.trim();
      if (!cleaned) return null;
      const projectFolders = await bridge.addProjectFolder(cleaned);
      set({ projectFolders, error: null });
      return cleaned;
    },
    removeProjectFolder: async (path) => {
      const projectFolders = await bridge.removeProjectFolder(path);
      set({ projectFolders });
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
          projectFolders: data.projectFolders ?? [],
          selectedModel: CLAUDE_CODE_MODEL_ID,
        });
      } catch (e) {
        set({ error: String(e) });
      }
    },
    send: async (compatibilityBinding, retryTurnId, legacyAttachmentAgent) => {
      const origin = get();
      const permissionMode = origin.agentPermissionMode;
      const bot = origin.currentBotId;
      const source = draftKey(bot, origin.current);
      const text = retryTurnId ? "" : (origin.drafts[source] ?? "");
      const attachmentDraft = retryTurnId
        ? undefined
        : origin.attachmentDrafts[source];
      const items = attachmentDraft?.items ?? [];
      const ready = items.filter(
        (item): item is Extract<DraftAttachment, { state: "ready" }> =>
          item.state === "ready" && !item.discarding,
      );
      const attachmentKeys = ready.map((item) => item.key);
      const model = CLAUDE_CODE_MODEL_ID;
      const targetBusy = origin.current
        ? !!findActiveRun(origin, origin.current)
        : Object.values(origin.activeRuns).some((r) => r.sourceKey === source) ||
          origin.active?.sourceKey === source;
      if (
        targetBusy ||
        origin.permissionModeBusy ||
        (!retryTurnId &&
          ((!text.trim() && !ready.length) || ready.length !== items.length)) ||
        origin.deletingBots.includes(bot) ||
        (origin.current &&
          origin.deletingConversations.includes(origin.current))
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
      const runKey = origin.current ?? `pending:${operationId}`;
      const newRun = {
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
      };
      set((s) => ({
        error: null,
        pendingWrites: s.pendingWrites + 1,
        mutationVersion: s.mutationVersion + 1,
        active: newRun,
        activeRuns: { ...s.activeRuns, [runKey]: newRun },
      }));
      let conv = origin.current;
      const getOwnRun = () => {
        const s = get();
        if (conv && s.activeRuns[conv]?.operationId === operationId)
          return s.activeRuns[conv];
        if (s.activeRuns[runKey]?.operationId === operationId)
          return s.activeRuns[runKey];
        return s.active?.operationId === operationId ? s.active : null;
      };
      const recoverAfterSend = async () => {
        const conversationId = conv;
        if (!conversationId || (!attachmentKeys.length && !retryTurnId)) return;
        try {
          const rows = await bridge.messages(conversationId);
          set((s) => {
            const own =
              s.activeRuns[conversationId]?.operationId === operationId ||
              s.active?.operationId === operationId;
            if (!own || !s.conversations.some((c) => c.id === conversationId))
              return {};
            const old = s.messages[conversationId] ?? [];
            const byId = new Map(rows.map((message) => [message.id, message]));
            const known = new Set(old.map((message) => message.id));
            return {
              messages: {
                ...s.messages,
                [conversationId]: [
                  ...old.map((message) => byId.get(message.id) ?? message),
                  ...rows.filter((message) => !known.has(message.id)),
                ],
              },
              messageVersions: {
                ...s.messageVersions,
                [conversationId]: (s.messageVersions[conversationId] ?? 0) + 1,
              },
              ...recoverAttachmentSubmissions(s, conversationId, rows, true),
            };
          });
        } catch {
          // A submission without an acknowledgement is reconciled when history is loaded again.
        }
      };
      try {
        if (!conv) {
          const draftModel = origin.draftAgentModels[source];
          const kind = bot === "hino" ? origin.draftSessionKind : "bot_personal";
          const c = await bridge.newConversation(bot, null, draftModel, kind);
          conv = c.id;
          let boundWorkspace: string | null | undefined = c.workspace;
          if (kind === "agent_task" && origin.workspace) {
            boundWorkspace = await bridge.setAgentWorkspace(
              c.id,
              origin.workspace,
            );
            c.workspace = boundWorkspace;
            if (get().current === null && get().navVersion === navigation) {
              set({ workspace: boundWorkspace });
            }
          }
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
            const prevRun =
              s.activeRuns[runKey]?.operationId === operationId
                ? s.activeRuns[runKey]
                : s.active?.operationId === operationId
                  ? s.active
                  : null;
            const migratedRun = prevRun
              ? {
                  ...prevRun,
                  conversationId: c.id,
                  sourceKey: stay ? target : source,
                }
              : null;
            const nextRuns = omit(s.activeRuns, [runKey]);
            if (migratedRun) nextRuns[c.id] = migratedRun;
            return {
              draftAgentModels: omit(s.draftAgentModels, [source]),
              conversations: [
                c,
                ...s.conversations.filter((v) => v.id !== c.id),
              ],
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
                    ...(s.attachmentDrafts[source]
                      ? {
                          attachmentDrafts: {
                            ...omit(s.attachmentDrafts, [source]),
                            [target]: s.attachmentDrafts[source],
                          },
                        }
                      : {}),
                  }
                : {}),
              activeRuns: nextRuns,
              active:
                s.active?.operationId === operationId
                  ? stay
                    ? migratedRun
                    : s.current
                      ? (nextRuns[s.current] ?? null)
                      : null
                  : s.active,
            };
          });
          if (get().current === conv && get().currentBotId === bot)
            remember(bot, conv, get().navVersion);
        }
        if (
          !getOwnRun() ||
          !get().conversations.some((c) => c.id === conv) ||
          get().deletingBots.includes(bot) ||
          get().deletingConversations.includes(conv)
        )
          return;
        if (getOwnRun()?.cancelPending) return;
        let submissionId: string | undefined;
        if (attachmentDraft && attachmentKeys.length) {
          const key = getOwnRun()!.sourceKey;
          const draft = get().attachmentDrafts[key];
          const previous = draft.submission;
          submissionId =
            previous &&
            previous.conversationId === conv &&
            previous.text === text &&
            attachmentKeys.length === previous.keys.length &&
            attachmentKeys.every((value, index) => value === previous.keys[index])
              ? previous.userMessageId
              : crypto.randomUUID();
          set(
            updateAttachmentDraft(get(), key, {
              ...draft,
              submission: {
                conversationId: conv,
                userMessageId: submissionId,
                keys: attachmentKeys,
                text,
                version: origin.draftVersions[source] ?? 0,
              },
            }),
          );
        }
        await bridge.send(
          conv,
          model,
          text,
          (e) => {
            if (getOwnRun()) {
              if (e.kind === "started" && (!attachmentKeys.length || e.userMessageId))
                releasePreparation();
              get().receive(e);
            }
          },
          compatibilityBinding,
          permissionMode,
          retryTurnId
            ? { retryTurnId }
            : submissionId
              ? {
                  attachmentDraftId: attachmentDraft?.id,
                  attachmentIds: ready.map((item) => item.attachment.id),
                  attachmentSubmissionId: submissionId,
                }
              : undefined,
          ...(legacyAttachmentAgent ? [true] as const : [] as const),
        );
        if (submissionId && !getOwnRun()?.persistedUserMessageId)
          await recoverAfterSend();
      } catch (e) {
        set({
          error: `${origin.bots.find((b) => b.id === bot)?.name ?? "人物"}：${String(e)}`,
        });
        await recoverAfterSend();
      } finally {
        releasePreparation();
        set((s) => {
          const removeKeys = Object.entries(s.activeRuns)
            .filter(([, run]) => run.operationId === operationId)
            .map(([k]) => k);
          const nextRuns = omit(s.activeRuns, removeKeys);
          const nextPerms = conv
            ? omit(s.pendingPermissions, [conv])
            : s.pendingPermissions;
          return {
            activeRuns: nextRuns,
            pendingPermissions: nextPerms,
            ...(s.active?.operationId === operationId ? { active: null } : {}),
            ...(conv && s.pendingPermission?.conversationId === conv
              ? { pendingPermission: null }
              : s.active?.operationId === operationId
                ? { pendingPermission: null }
                : {}),
          };
        });
        void get().refresh();
      }
    },
    stop: async (conversationId) => {
      const s = get();
      const targetId = conversationId ?? s.current;
      const active = findActiveRun(s, targetId) ?? s.active;
      if (!active) return;
      if (active.requestId === "pending") {
        const key =
          Object.entries(s.activeRuns).find(
            ([, r]) => r.operationId === active.operationId,
          )?.[0] ?? active.conversationId;
        set((cur) => ({
          active:
            cur.active?.operationId === active.operationId
              ? { ...cur.active, cancelPending: true }
              : cur.active,
          activeRuns: key
            ? { ...cur.activeRuns, [key]: { ...active, cancelPending: true } }
            : cur.activeRuns,
        }));
        return;
      }
      try {
        await bridge.stop(active.requestId);
        set((cur) => ({
          pendingPermissions: active.conversationId
            ? omit(cur.pendingPermissions, [active.conversationId])
            : cur.pendingPermissions,
          pendingPermission:
            cur.pendingPermission?.requestId === active.requestId
              ? null
              : cur.pendingPermission,
        }));
      } catch (e) {
        set({ error: String(e) });
      }
    },
    resolvePermission: async (allow, answers, reason, rememberForSession) => {
      const s = get();
      const pending =
        (s.current ? s.pendingPermissions[s.current] : undefined) ??
        s.pendingPermission;
      if (!pending || s.permissionBusy) return;
      set({ permissionBusy: true, error: null });
      try {
        await bridge.resolveToolPermission(
          pending.requestId,
          pending.permission.id,
          allow,
          answers,
          reason,
          rememberForSession,
        );
        set((cur) => ({
          pendingPermissions:
            cur.pendingPermissions[pending.conversationId]?.permission.id ===
            pending.permission.id
              ? omit(cur.pendingPermissions, [pending.conversationId])
              : cur.pendingPermissions,
          pendingPermission:
            cur.pendingPermission?.permission.id === pending.permission.id
              ? null
              : cur.pendingPermission,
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
      if (get().codexTaskReminder?.botId === botId)
        set({ codexTaskReminder: null });
      if (get().currentBotId !== botId) return;
      codexLoadSequence++;
      set({ codexTasks: [] });
      void get().loadCodexTasks();
    },
    handleCodexTaskChanged: async (payload) => {
      if (payload.botId === get().currentBotId) await get().loadCodexTasks();
      if (payload.status !== "completed" && payload.status !== "failed") return;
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
      await appendConversationMessages(payload.conversationId);
    },
    loadDelegation: async (parentId) => {
      if (!desktop) return;
      const version = (delegationLoads.get(parentId) ?? 0) + 1;
      delegationLoads.set(parentId, version);
      try {
        const [tasks, candidates] = await Promise.all([
          bridge.listDelegatedTasks(parentId),
          bridge.listMemoryCandidates("hino", "pending"),
        ]);
        if (delegationLoads.get(parentId) !== version) return;
        set((s) => ({
          delegatedTasks: { ...s.delegatedTasks, [parentId]: tasks },
          ...(s.current === parentId ? { memoryCandidates: candidates } : {}),
        }));
      } catch (error) {
        if (get().current === parentId && delegationLoads.get(parentId) === version)
          set({ error: String(error) });
      }
    },
    receiveDelegatedChat: ({ task, event }) => {
      get().receiveBackgroundChat({ task: { ...task, botId: "hino" }, event });
      if (event.kind === "preparing") void get().loadDelegation(task.parentConversationId);
    },
    receiveBackgroundChat: ({ task, event }) => {
      const id = event.conversationId;
      if (event.kind === "preparing") {
        set((s) => {
          if (s.deletingConversations.includes(id)) return {};
          const run = {
            operationId: event.requestId,
            requestId: event.requestId,
            botId: task.botId,
            conversationId: id,
            cancelPending: false,
            sourceKey: draftKey(task.botId, id),
            submittedVersion: -1,
            delegated: true,
          };
          return {
            activeRuns: { ...s.activeRuns, [id]: run },
            ...(s.current === id ? { active: run } : {}),
            conversations: s.conversations.some((row) => row.id === id) ? s.conversations : [{
              id, title: task.title, botId: task.botId, sessionKind: "agent_task",
              agentModelId: task.agentModelId, modelEntryId: null, updatedAt: task.updatedAt,
            }, ...s.conversations],
          };
        });
      }
      get().receive(event);
      if (["finished", "failed", "blocked", "stopped", "privacy_cancelled"].includes(event.kind)) {
        set((s) => ({
          activeRuns: omit(s.activeRuns, [id]),
          pendingPermissions: omit(s.pendingPermissions, [id]),
          ...(s.active?.conversationId === id ? { active: null } : {}),
          ...(s.pendingPermission?.conversationId === id ? { pendingPermission: null } : {}),
        }));
      }
    },
    reviewMemoryCandidate: async (id, approve) => {
      const review = approve ? bridge.approveMemoryCandidate : bridge.dismissMemoryCandidate;
      await review(id);
      set((s) => ({ memoryCandidates: s.memoryCandidates.filter((entry) => entry.id !== id) }));
    },
    receive: (e) => {
      let shouldStop = false;
      let shouldRefresh = false;
      set((s) => {
        const result = applyChatEvent(s, e);
        shouldStop = !!result.shouldStop;
        shouldRefresh = !!result.shouldRefresh;
        return result.patch ?? {};
      });
      if (e.kind === "block_upsert" && e.block?.kind === "delegated_task") {
        void get().loadDelegation(e.conversationId);
      }
      if (e.kind === "artifact_created") {
        useWorkbench.getState().bumpArtifacts();
      }
      if (shouldStop) void get().stop(e.conversationId);
      if (shouldRefresh) void get().refresh();
    },
    remove: async (id) => {
      if (get().deletingConversations.includes(id)) return;
      set((s) => ({
        deletingConversations: [...s.deletingConversations, id],
        pendingWrites: s.pendingWrites + 1,
        mutationVersion: s.mutationVersion + 1,
      }));
      try {
        await bridge.deleteConversation(id);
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
          activeRuns: omit(s.activeRuns, [id]),
          pendingPermissions: omit(s.pendingPermissions, [id]),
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
          deletingConversations: s.deletingConversations.filter(
            (v) => v !== id,
          ),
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
            activeRuns: omit(s.activeRuns, ids),
            pendingPermissions: omit(s.pendingPermissions, ids),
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
  };
});

useChat.subscribe((s, previous) => {
  if (
    s.attachmentDrafts !== previous.attachmentDrafts ||
    (s.drafts !== previous.drafts && Object.keys(s.attachmentDrafts).length)
  ) {
    saveAttachmentDrafts(s.attachmentDrafts, s.drafts, s.draftVersions);
  }
});
