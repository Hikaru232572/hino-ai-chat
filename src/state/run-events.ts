import type { ChatEvent, MessageBlock } from "../types";
import { updateAttachmentDraft } from "./attachment-actions";
import { omit, type Active, type ChatState } from "./chat-types";
import { appendEvent } from "./reducer";

export interface EventTransition {
  patch: Partial<ChatState> | null;
  shouldStop?: boolean;
  shouldRefresh?: boolean;
}

export function findActiveRun(
  s: ChatState,
  conversationId: string | null | undefined,
): Active | null {
  if (!conversationId) return null;
  if (s.active?.conversationId === conversationId) return s.active;
  return s.activeRuns[conversationId] ?? null;
}

export function hasAnyActiveRun(s: ChatState): boolean {
  return Object.keys(s.activeRuns).length > 0 || s.active !== null;
}

function patchActiveRun(
  s: ChatState,
  conversationId: string,
  next: Active,
): Partial<Pick<ChatState, "activeRuns" | "active">> {
  const inRuns = conversationId in s.activeRuns;
  const updateLegacyActive =
    s.current === conversationId || s.active?.conversationId === conversationId;
  return {
    ...(inRuns
      ? { activeRuns: { ...s.activeRuns, [conversationId]: next } }
      : {}),
    ...(updateLegacyActive ? { active: next } : {}),
  };
}

function upsertBlockInList(
  blocks: MessageBlock[] | undefined,
  block: MessageBlock,
): MessageBlock[] {
  const list = blocks ?? [];
  const idx = list.findIndex((b) => b.id === block.id);
  if (idx >= 0) {
    const copy = [...list];
    copy[idx] = block;
    return copy;
  }
  return [...list, block].sort((a, b) => a.seq - b.seq);
}

export function applyChatEvent(s: ChatState, e: ChatEvent): EventTransition {
  const a = findActiveRun(s, e.conversationId);
  if (
    !a ||
    a.conversationId !== e.conversationId ||
    (a.requestId !== "pending" && a.requestId !== e.requestId) ||
    !s.conversations.some((c) => c.id === e.conversationId)
  ) {
    return { patch: null };
  }
  if (e.kind === "preparing") {
    return {
      patch: patchActiveRun(s, e.conversationId, {
        ...a,
        requestId: e.requestId,
      }),
      shouldStop: a.cancelPending,
    };
  }
  if (e.kind === "notice") {
    return {
      patch: e.notice
        ? {
            contextNotices: {
              ...s.contextNotices,
              [e.conversationId]: e.notice,
            },
          }
        : null,
    };
  }
  if (e.kind === "usage") {
    return {
      patch: e.usage
        ? {
            conversationUsages: {
              ...s.conversationUsages,
              [e.conversationId]: e.usage,
            },
          }
        : null,
    };
  }
  if (e.kind === "sending") {
    return {
      patch: patchActiveRun(s, e.conversationId, {
        ...a,
        activity: "请求已发送，等待模型输出",
      }),
    };
  }
  if (e.kind === "agent_context_reset" && e.status) {
    return {
      patch: {
        agentContextResets: {
          ...s.agentContextResets,
          [e.conversationId]: e.status,
        },
      },
    };
  }
  if (e.kind === "activity") {
    return {
      patch: e.status
        ? patchActiveRun(s, e.conversationId, { ...a, activity: e.status })
        : null,
    };
  }
  if (e.kind === "block_upsert" && e.block) {
    const block = e.block;
    return {
      patch: {
        messageVersions: {
          ...s.messageVersions,
          [e.conversationId]: (s.messageVersions[e.conversationId] ?? 0) + 1,
        },
        messages: {
          ...s.messages,
          [e.conversationId]: (s.messages[e.conversationId] ?? []).map((m) =>
            m.id === e.messageId || m.id === block.messageId
              ? {
                  ...m,
                  runId: e.runId ?? block.runId ?? m.runId,
                  blocks: upsertBlockInList(m.blocks, block),
                }
              : m,
          ),
        },
      },
    };
  }
  if (e.kind === "artifact_created") {
    return { patch: null };
  }
  if (e.kind === "tool_permission" && e.permission) {
    const perm = {
      permission: e.permission,
      requestId: e.requestId,
      conversationId: e.conversationId,
      botId: a.botId,
    };
    const isCurrent =
      s.current === e.conversationId ||
      s.active?.conversationId === e.conversationId;
    return {
      patch: {
        pendingPermissions: {
          ...s.pendingPermissions,
          [e.conversationId]: perm,
        },
        ...(isCurrent ? { pendingPermission: perm } : {}),
      },
    };
  }
  if (e.kind === "blocked") {
    return {
      patch: {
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
      },
    };
  }
  if (e.kind === "started") {
    const old = s.messages[e.conversationId] ?? [];
    const rows = (e.messages ?? []).filter(
      (m) => !old.some((v) => v.id === m.id),
    );
    const committed = e.submitted === true && !!e.userMessageId;
    const draft = s.attachmentDrafts[a.sourceKey];
    const submittedKeys = a.submittedAttachmentKeys ?? [];
    const clearText =
      !a.retryTurnId &&
      (committed || !submittedKeys.length) &&
      (s.draftVersions[a.sourceKey] ?? 0) === a.submittedVersion;
    const live = a.retryTurnId
      ? old.map((message) =>
          message.role === "assistant"
            ? ((e.messages ?? []).find((row) => row.id === message.id) ??
              message)
            : message,
        )
      : old;
    const nextRun: Active = {
      ...a,
      requestId: e.requestId,
      persistedUserMessageId:
        committed && (submittedKeys.length || a.retryTurnId)
          ? e.userMessageId!
          : a.persistedUserMessageId,
    };
    return {
      patch: {
        contextIssues: omit(s.contextIssues, [e.conversationId]),
        ...patchActiveRun(s, e.conversationId, nextRun),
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
        ...(committed && draft && submittedKeys.length
          ? updateAttachmentDraft(s, a.sourceKey, {
              ...draft,
              submission: undefined,
              items: draft.items.filter(
                (item) => !submittedKeys.includes(item.key),
              ),
            })
          : {}),
      },
      shouldStop: a.cancelPending,
      shouldRefresh: true,
    };
  }
  const clearPerm = e.kind !== "delta";
  return {
    patch: {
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
        ? patchActiveRun(s, e.conversationId, { ...a, activity: "正在接收回复" })
        : {}),
      ...(clearPerm
        ? {
            pendingPermissions: omit(s.pendingPermissions, [e.conversationId]),
            ...(s.pendingPermission?.conversationId === e.conversationId
              ? { pendingPermission: null }
              : {}),
          }
        : {}),
    },
  };
}
