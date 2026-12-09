import type { ChatEvent } from "../types";
import { updateAttachmentDraft } from "./attachment-actions";
import { omit, type ChatState } from "./chat-types";
import { appendEvent } from "./reducer";

export interface EventTransition {
  patch: Partial<ChatState> | null;
  shouldStop?: boolean;
  shouldRefresh?: boolean;
}

export function applyChatEvent(s: ChatState, e: ChatEvent): EventTransition {
  const a = s.active;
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
      patch: { active: { ...a, requestId: e.requestId } },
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
  if (e.kind === "sending") {
    return {
      patch: { active: { ...a, activity: "请求已发送，等待模型输出" } },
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
      patch: e.status ? { active: { ...a, activity: e.status } } : null,
    };
  }
  if (e.kind === "tool_permission" && e.permission) {
    return {
      patch: {
        pendingPermission: {
          permission: e.permission,
          requestId: e.requestId,
          conversationId: e.conversationId,
          botId: a.botId,
        },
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
    return {
      patch: {
        contextIssues: omit(s.contextIssues, [e.conversationId]),
        active: {
          ...a,
          requestId: e.requestId,
          persistedUserMessageId:
            committed && (submittedKeys.length || a.retryTurnId)
              ? e.userMessageId!
              : a.persistedUserMessageId,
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
        ? { active: { ...a, activity: "正在接收回复" } }
        : {}),
      ...(e.kind === "delta" ? {} : { pendingPermission: null }),
    },
  };
}
