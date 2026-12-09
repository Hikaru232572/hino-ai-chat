import { create } from "zustand";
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
import { applyChatEvent } from "./run-events";

export { CLAUDE_CODE_MODEL_ID, draftKey } from "./chat-types";
export type { Active, ChatState, PendingPermission } from "./chat-types";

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
    current: null,
    messages: {},
    messageVersions: {},
    ...initialDrafts,
    selectedModel: CLAUDE_CODE_MODEL_ID,
    theme: "system",
    agentPermissionMode: "requestApproval",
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
          attachmentCleanupTimer = window.setTimeout(
            reconcileAttachmentDrafts,
            3_601_000,
          );
        }
        set({
          ...data,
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
      if (
        origin.active ||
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
            if (
              s.active?.operationId !== operationId ||
              !s.conversations.some((c) => c.id === conversationId)
            )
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
            if (get().active?.operationId === operationId) {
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
        );
        if (submissionId && !get().active?.persistedUserMessageId)
          await recoverAfterSend();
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
    receive: (e) => {
      let shouldStop = false;
      let shouldRefresh = false;
      set((s) => {
        const result = applyChatEvent(s, e);
        shouldStop = !!result.shouldStop;
        shouldRefresh = !!result.shouldRefresh;
        return result.patch ?? {};
      });
      if (shouldStop) void get().stop();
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
