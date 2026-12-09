import { bridge } from "../bridge";
import type { Attachment, Message } from "../types";
import {
  loadAttachmentDrafts,
  MAX_DRAFT_ATTACHMENTS,
  type AttachmentDrafts,
  type AttachmentSource,
  type DraftAttachment,
} from "./attachments";
import { draftKey, omit, type ChatState } from "./chat-types";

export interface AttachmentScope {
  botId: string;
  conversationId: string | null;
  key: string;
}

export function attachmentScope(s: ChatState): AttachmentScope {
  return {
    botId: s.currentBotId,
    conversationId: s.current,
    key: draftKey(s.currentBotId, s.current),
  };
}

export function attachmentScopeAvailable(
  s: ChatState,
  scope: AttachmentScope,
): boolean {
  return (
    !s.deletingBots.includes(scope.botId) &&
    (!scope.conversationId ||
      s.conversations.some((c) => c.id === scope.conversationId)) &&
    !(
      scope.conversationId &&
      s.deletingConversations.includes(scope.conversationId)
    ) &&
    !(
      (s.active?.sourceKey === scope.key &&
        s.active.submittedAttachmentKeys?.length &&
        !s.active.persistedUserMessageId) ||
      Object.values(s.activeRuns ?? {}).some(
        (run) =>
          run.sourceKey === scope.key &&
          run.submittedAttachmentKeys?.length &&
          !run.persistedUserMessageId,
      )
    )
  );
}

export const updateAttachmentDraft = (
  s: ChatState,
  key: string,
  draft: AttachmentDrafts[string],
) => ({
  attachmentDrafts: draft.items.length
    ? { ...s.attachmentDrafts, [key]: draft }
    : omit(s.attachmentDrafts, [key]),
});

export function recoverAttachmentSubmissions(
  s: ChatState,
  conversationId: string,
  messages: Message[],
  settled = false,
) {
  const attachmentDrafts = { ...s.attachmentDrafts };
  const drafts = { ...s.drafts };
  let changed = false;
  for (const [key, draft] of Object.entries(s.attachmentDrafts)) {
    const submitted = draft.submission;
    if (
      submitted?.conversationId !== conversationId ||
      (!settled &&
        (s.active?.sourceKey === key ||
          Object.values(s.activeRuns ?? {}).some(
            (run) => run.sourceKey === key,
          )))
    )
      continue;
    if (
      !messages.some(
        (message) =>
          message.role === "user" && message.id === submitted.userMessageId,
      )
    )
      continue;
    const items = draft.items.filter(
      (item) => !submitted.keys.includes(item.key),
    );
    if (items.length)
      attachmentDrafts[key] = { ...draft, items, submission: undefined };
    else delete attachmentDrafts[key];
    if (
      (s.draftVersions[key] ?? 0) === submitted.version &&
      (drafts[key] ?? "") === submitted.text
    )
      drafts[key] = "";
    changed = true;
  }
  return changed ? { attachmentDrafts, drafts } : {};
}

export function discardDraftFiles(drafts: AttachmentDrafts, keys: string[]) {
  for (const key of keys) {
    const draft = drafts[key];
    if (!draft) continue;
    for (const item of draft.items) {
      if (item.state === "ready" && !item.reference) {
        void bridge
          .discardAttachment(draft.botId, draft.id, item.attachment.id)
          .catch(() => {});
      }
    }
  }
}

export function reconcileAttachmentDrafts() {
  const persisted = loadAttachmentDrafts();
  if (!persisted.storageAvailable) return;
  const kept = Object.values(persisted.attachmentDrafts).flatMap((draft) =>
    draft.items.flatMap((item) =>
      item.state === "ready" ? [item.attachment.id] : [],
    ),
  );
  void bridge.reconcileAttachmentDrafts(kept).catch(() => {});
}

export interface ChatStoreAccess {
  get: () => ChatState;
  set: (partial: Partial<ChatState>) => void;
}

export async function importAttachments(
  store: ChatStoreAccess,
  scope: AttachmentScope,
  sources: AttachmentSource[],
  retryKey?: string,
) {
  const s = store.get();
  if (!sources.length || !attachmentScopeAvailable(s, scope)) return;
  const draft = s.attachmentDrafts[scope.key] ?? {
    id: crypto.randomUUID(),
    botId: scope.botId,
    items: [],
  };
  if (!retryKey && draft.items.length + sources.length > MAX_DRAFT_ATTACHMENTS) {
    if (attachmentScope(s).key === scope.key)
      store.set({ error: "每条消息最多可添加 12 个附件。" });
    return;
  }
  const pending = sources.map(
    (source): DraftAttachment & { state: "importing" } => ({
      key: retryKey ?? crypto.randomUUID(),
      name:
        "path" in source
          ? source.path.split(/[\\/]/).pop() || source.path
          : source.file.name || "截图.png",
      state: "importing",
      source,
    }),
  );
  store.set(
    updateAttachmentDraft(s, scope.key, {
      ...draft,
      items: retryKey
        ? draft.items.map((item) => (item.key === retryKey ? pending[0] : item))
        : [...draft.items, ...pending],
    }),
  );

  const complete = (
    item: (typeof pending)[number],
    attachment?: Attachment,
    error?: unknown,
  ) => {
    const live = store.get();
    const current = live.attachmentDrafts[scope.key];
    if (
      current?.id !== draft.id ||
      !current.items.some((candidate) => candidate.key === item.key)
    ) {
      if (attachment)
        void bridge
          .discardAttachment(scope.botId, draft.id, attachment.id)
          .catch(() => {});
      return;
    }
    const next: DraftAttachment = attachment
      ? { key: item.key, name: attachment.name, state: "ready", attachment }
      : {
          ...item,
          state: "failed",
          error: error ? String(error) : "无法导入文件。",
        };
    store.set(
      updateAttachmentDraft(live, scope.key, {
        ...current,
        items: current.items.map((candidate) =>
          candidate.key === item.key ? next : candidate,
        ),
      }),
    );
  };

  const paths = pending.flatMap((item) =>
    "path" in item.source ? [{ item, path: item.source.path }] : [],
  );
  const pathImports = async () => {
    if (!paths.length) return;
    try {
      const results = await bridge.importAttachmentPaths(
        scope.botId,
        draft.id,
        paths.map(({ path }) => path),
      );
      for (const [index, { item }] of paths.entries())
        complete(item, results[index]?.attachment, results[index]?.error);
    } catch (error) {
      for (const { item } of paths) complete(item, undefined, error);
    }
  };
  const imageImports = async () => {
    for (const item of pending) {
      if (!("file" in item.source)) continue;
      const { file } = item.source;
      try {
        if (file.size > 8 * 1024 * 1024)
          throw new Error("粘贴的图片不能超过 8 MB。");
        const bytes = Array.from(new Uint8Array(await file.arrayBuffer()));
        complete(
          item,
          await bridge.importAttachmentBytes(
            scope.botId,
            draft.id,
            item.name,
            bytes,
          ),
        );
      } catch (error) {
        complete(item, undefined, error);
      }
    }
  };
  await Promise.all([pathImports(), imageImports()]);
}
