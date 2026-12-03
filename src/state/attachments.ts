import type { Attachment, Message } from "../types";

export type AttachmentSource = { path: string } | { file: File };
export type DraftAttachment = { key: string; name: string } & (
  | { state: "importing"; source: AttachmentSource }
  | { state: "failed"; source: AttachmentSource; error: string }
  | {
      state: "ready";
      attachment: Attachment;
      reference?: true;
      discarding?: boolean;
    }
);
export interface AttachmentDraft {
  id: string;
  botId: string;
  items: DraftAttachment[];
  submission?: {
    conversationId: string;
    userMessageId: string;
    keys: string[];
    text: string;
    version: number;
  };
}
export type AttachmentDrafts = Record<string, AttachmentDraft>;
export const MAX_DRAFT_ATTACHMENTS = 12;

const storageKey = "hino.attachment-drafts.v1";
export function loadAttachmentDrafts(): {
  attachmentDrafts: AttachmentDrafts;
  drafts: Record<string, string>;
  draftVersions: Record<string, number>;
  storageAvailable: boolean;
} {
  try {
    const raw = globalThis.localStorage?.getItem(storageKey);
    if (raw) {
      const restored = JSON.parse(raw);
      if (restored?.attachmentDrafts && restored?.drafts) {
        return {
          attachmentDrafts: restored.attachmentDrafts,
          drafts: restored.drafts,
          draftVersions: restored.draftVersions ?? {},
          storageAvailable: true,
        };
      }
    }
    return { attachmentDrafts: {}, drafts: {}, draftVersions: {}, storageAvailable: !!globalThis.localStorage && !raw };
  } catch {
    // The composer still works in a session with unavailable WebView storage.
  }
  return { attachmentDrafts: {}, drafts: {}, draftVersions: {}, storageAvailable: false };
}

export function saveAttachmentDrafts(
  attachmentDrafts: AttachmentDrafts,
  drafts: Record<string, string>,
  draftVersions: Record<string, number>,
) {
  const stored = Object.entries(attachmentDrafts).flatMap(([key, draft]) => {
    const items = draft.items.flatMap((item) =>
      item.state === "ready" ? [{ ...item, discarding: undefined }] : [],
    );
    return items.length ? [[key, { ...draft, items }] as const] : [];
  });
  try {
    globalThis.localStorage?.setItem(
      storageKey,
      JSON.stringify({
        attachmentDrafts: Object.fromEntries(stored),
        drafts: Object.fromEntries(
          stored.map(([key]) => [key, drafts[key] ?? ""]),
        ),
        draftVersions: Object.fromEntries(
          stored.map(([key]) => [key, draftVersions[key] ?? 0]),
        ),
      }),
    );
  } catch {
    // Keeping the current draft in memory lets the user still send or remove it.
  }
}

export function retryableAttachmentTurn(messages: Message[]) {
  const user = [...messages]
    .reverse()
    .find((message) => message.role === "user");
  if (!user?.attachments?.length) return undefined;
  const assistant = [...messages]
    .reverse()
    .find(
      (message) =>
        message.role === "assistant" && message.turnId === user.turnId,
    );
  return assistant &&
    (["error", "interrupted"].includes(assistant.status) ||
      (assistant.status === "stopped" && !assistant.error))
    ? { userId: user.id, assistantId: assistant.id }
    : undefined;
}
