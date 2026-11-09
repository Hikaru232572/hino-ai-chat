import { beforeEach, afterEach, expect, it, vi } from "vitest";
import { useChat } from "../src/state/chat";
import { bridge } from "../src/bridge";
import type { ChatEvent } from "../src/types";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { PrivacyRequestStatus } from "../src/components/ContextNotice";

beforeEach(() => {
  useChat.setState({
    current: "c",
    currentBotId: "hino",
    conversations: [
      { id: "c", botId: "hino", title: "", modelEntryId: "m", updatedAt: "" },
    ],
    active: {
      operationId: "op",
      requestId: "pending",
      botId: "hino",
      conversationId: "c",
      cancelPending: false,
      sourceKey: "conversation:c",
      submittedVersion: 1,
    },
    drafts: { "conversation:c": "original draft" },
    draftVersions: { "conversation:c": 1 },
    messages: { c: [] },
    messageVersions: {},
    error: null,
  });
});
afterEach(() => vi.restoreAllMocks());
function event(kind: string, extra: object = {}): ChatEvent {
  return {
    kind,
    requestId: "request",
    conversationId: "c",
    messageId: "",
    delta: null,
    status: null,
    error: null,
    ...extra,
  } as ChatEvent;
}
it("preparing publishes a cancellable request identity without clearing the draft", async () => {
  const stop = vi.spyOn(bridge, "stop").mockResolvedValue();
  useChat.getState().receive(event("preparing"));
  expect(useChat.getState().active?.requestId).toBe("request");
  expect(useChat.getState().drafts["conversation:c"]).toBe("original draft");
  await useChat.getState().stop();
  expect(stop).toHaveBeenCalledWith("request");
});
it("notice is separate from text and terminal state", () => {
  useChat.setState({
    messages: {
      c: [
        {
          id: "a",
          conversationId: "c",
          turnId: "t",
          role: "assistant",
          content: "partial",
          status: "streaming",
          modelLabel: "",
          createdAt: "",
          error: null,
        },
      ],
    },
  });
  useChat.getState().receive(
    event("notice", {
      messageId: "a",
      notice: {
        mode: "unknown",
        estimatedInput: 100,
        inputLimit: 8192,
        historyTurns: 0,
        memoryCount: 0,
        excerptCount: 0,
        omittedTurns: 0,
        filteredTurns: 0,
        reasons: ["window unknown"],
      },
    }),
  );
  expect(useChat.getState().messages.c[0].status).toBe("streaming");
  expect(useChat.getState().messages.c[0].content).toBe("partial");
  expect(useChat.getState().drafts["conversation:c"]).toBe("original draft");
});
it("blocked and compatibility choice preserve draft and ignore foreign request events", () => {
  useChat.getState().receive(event("preparing"));
  useChat.getState().receive(
    event("blocked", {
      issue: {
        kind: "compatibilityChoice",
        estimated: 9000,
        binding: "binding",
      },
    }),
  );
  expect(useChat.getState().drafts["conversation:c"]).toBe("original draft");
  useChat
    .getState()
    .receive(event("started", { requestId: "foreign", messages: [] }));
  expect(useChat.getState().drafts["conversation:c"]).toBe("original draft");
});
it("pre-POST cancellation restores only the submitted draft and preserves later editing", () => {
  useChat.setState({
    active: { ...useChat.getState().active!, submittedText: "original draft" },
  });
  useChat.getState().receive(event("preparing"));
  useChat
    .getState()
    .receive(event("started", { messageId: "a", messages: [] }));
  expect(useChat.getState().drafts["conversation:c"]).toBe("");
  useChat
    .getState()
    .receive(
      event("stopped", { messageId: "a", status: "stopped", submitted: false }),
    );
  expect(useChat.getState().drafts["conversation:c"]).toBe("original draft");
  useChat.getState().setDraft("new edit");
  useChat
    .getState()
    .receive(
      event("stopped", { messageId: "a", status: "stopped", submitted: false }),
    );
  expect(useChat.getState().drafts["conversation:c"]).toBe("new edit");
});
it("compatibility approval cannot be reused after changing draft or model", async () => {
  useChat.setState({
    active: null,
    selectedModel: "m",
    contextIssues: {
      c: {
        issue: {
          kind: "compatibilityChoice",
          estimated: 9000,
          limit: 8192,
          binding: "one-time",
        },
        draftVersion: 1,
        model: "m",
      },
    },
  });
  useChat.getState().setDraft("edited");
  const sending = vi.spyOn(bridge, "send");
  await useChat.getState().send("one-time");
  expect(sending).not.toHaveBeenCalled();
  expect(useChat.getState().error).toContain("变化");
});
it("in-flight privacy cancellation does not claim the uploaded request was never sent", () => {
  useChat.getState().receive(event("preparing"));
  useChat.getState().receive(
    event("privacy_cancelled", {
      status: "stopped",
      submitted: true,
      issue: {
        kind: "privacyBlocked",
        operations: ["hold"],
        reason: "隐私版本变化",
      },
    }),
  );
  const entry = useChat.getState().contextIssues.c;
  const html = renderToStaticMarkup(
    createElement(PrivacyRequestStatus, {
      reason: entry.issue.kind === "privacyBlocked" ? entry.issue.reason : "",
      submitted: entry.submitted,
    }),
  );
  expect(html).not.toContain("本次请求未发送");
  expect(html).toContain("无法撤回");
});
