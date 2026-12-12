import { describe, expect, it, vi } from "vitest";
import { shouldSend, appendEvent } from "../src/state/reducer";
import { CLAUDE_CODE_MODEL_ID, useChat } from "../src/state/chat";
import { bridge } from "../src/bridge";
vi.mock("../src/bridge", async (importOriginal) => ({
  ...await importOriginal<typeof import("../src/bridge")>(),
  desktop: true,
}));

describe("chat boundaries", () => {
  it("keeps the session reset notice separate from activity and other conversations", () => {
    useChat.setState({
      conversations: [{ id: "reset-one", botId: "hino", title: "", modelEntryId: "claude-code", updatedAt: "" }],
      agentContextResets: {},
      active: { operationId: "reset-turn", requestId: "reset-turn", botId: "hino", conversationId: "reset-one", cancelPending: false, sourceKey: "reset-one", submittedVersion: 0 },
    });
    const event = { requestId: "reset-turn", conversationId: "reset-one", messageId: "assistant", delta: null, status: "模型上下文已重新开始", error: null };
    useChat.getState().receive({ ...event, kind: "agent_context_reset" });
    useChat.getState().receive({ ...event, kind: "activity", status: "工具已返回" });
    useChat.getState().receive({ ...event, kind: "agent_context_reset", conversationId: "other" });
    expect(useChat.getState().agentContextResets).toEqual({ "reset-one": "模型上下文已重新开始" });
    expect(useChat.getState().active?.activity).toBe("工具已返回");
    useChat.setState({ active: null });
  });
  const conversations = [
    {
      id: "one",
      botId: "hino",
      title: "一",
      modelEntryId: "ma",
      updatedAt: "",
    },
    {
      id: "two",
      botId: "hino",
      title: "二",
      modelEntryId: "ma",
      updatedAt: "",
    },
  ];
  it("does not send while the Chinese IME is composing, or on Shift+Enter", () => {
    expect(shouldSend("Enter", false, false, 13)).toBe(true);
    expect(shouldSend("Enter", true, false, 13)).toBe(false);
    expect(shouldSend("Enter", false, true, 13)).toBe(false);
    expect(shouldSend("Enter", false, false, 229)).toBe(false);
  });
  it("rejects late or foreign deltas and never changes another conversation", () => {
    const row = {
      id: "a",
      conversationId: "one",
      content: "早",
      status: "streaming",
    };
    expect(
      appendEvent(row, {
        messageId: "a",
        conversationId: "other",
        delta: "错",
      }),
    ).toBe(row);
    expect(
      appendEvent(
        { ...row, status: "stopped" },
        { messageId: "a", conversationId: "one", delta: "迟" },
      ).content,
    ).toBe("早");
    expect(
      appendEvent(row, { messageId: "a", conversationId: "one", delta: "上好" })
        .content,
    ).toBe("早上好");
  });
  it("drops duplicated or out-of-order stream events by sequence", () => {
    const row = {
      id: "a",
      conversationId: "one",
      content: "",
      status: "streaming" as const,
      lastSeq: 0,
    };
    let step = appendEvent(row, { messageId: "a", conversationId: "one", delta: "A", seq: 1 });
    expect(step.content).toBe("A");
    expect(step.lastSeq).toBe(1);
    // Same sequence redelivered: must not double-count.
    expect(appendEvent(step, { messageId: "a", conversationId: "one", delta: "A", seq: 1 }).content).toBe("A");
    // A stale (older) delivery is dropped too.
    expect(appendEvent(step, { messageId: "a", conversationId: "one", delta: "Z", seq: 0 }).content).toBe("A");
    // The next expected sequence applies normally.
    step = appendEvent(step, { messageId: "a", conversationId: "one", delta: "B", seq: 2 });
    expect(step.content).toBe("AB");
    expect(step.lastSeq).toBe(2);
    // An event without a sequence keeps the legacy append semantics.
    expect(appendEvent({ ...step, lastSeq: 0 }, { messageId: "a", conversationId: "one", delta: "C" }).content).toBe("ABC");
  });
  it("keeps partial content when a stream stops and never re-appends the terminal block", () => {
    const row = { id: "a", conversationId: "one", content: "部分", status: "streaming" };
    const streamed = appendEvent(row, { messageId: "a", conversationId: "one", delta: "内容", seq: 1 });
    const stopped = { ...streamed, status: "stopped" };
    // The terminal event carries the full assistant block; it must not append.
    expect(appendEvent(stopped, { messageId: "a", conversationId: "one", delta: "部分内容", seq: 2 }).content).toBe("部分内容");
  });
  it("removes the active conversation after the backend cancels and confirms deletion", async () => {
    vi.spyOn(bridge, "deleteConversation").mockResolvedValue();
    useChat.setState({
      current: "one",
      conversations: [
        {
          id: "one",
          botId: "hino",
          title: "删除测试",
          modelEntryId: null,
          updatedAt: "",
        },
      ],
      messages: { one: [] },
      active: {
        operationId: "request",
        botId: "hino",
        sourceKey: "conversation:one",
        submittedVersion: 0,
        requestId: "request",
        conversationId: "one",
        cancelPending: false,
      },
    });
    await useChat.getState().remove("one");
    expect(useChat.getState().conversations).toEqual([]);
    expect(useChat.getState().current).toBeNull();
    expect(useChat.getState().active).toBeNull();
    vi.restoreAllMocks();
  });
  it("keeps the Claude Code entry when providers are empty and old model ids linger", async () => {
    vi.spyOn(bridge, "bootstrap").mockResolvedValue({
      bots: [],
      lastBotId: "hino",
      lastConversations: {},
      providers: [],
      conversations,
      theme: "system",
      lastConversationId: "one",
    });
    vi.spyOn(bridge, "messages").mockResolvedValue([]);
    vi.spyOn(bridge, "rememberConversation").mockResolvedValue();
    useChat.setState({
      providers: [],
      conversations,
      current: "one",
      selectedModel: "ma",
      active: null,
    });
    await useChat.getState().refresh();
    expect(useChat.getState().selectedModel).toBe(CLAUDE_CODE_MODEL_ID);
    await useChat.getState().open("one");
    expect(useChat.getState().selectedModel).toBe(CLAUDE_CODE_MODEL_ID);
    vi.restoreAllMocks();
  });
  it("preserves a new permission arriving before the previous approval IPC resolves", async () => {
    let finish!: () => void;
    const approval = vi.spyOn(bridge, "resolveToolPermission").mockImplementation(
      () => new Promise<void>((resolve) => { finish = resolve; }),
    );
    useChat.setState({
      conversations,
      active: {
        operationId: "turn", requestId: "turn", botId: "hino", conversationId: "one",
        cancelPending: false, sourceKey: "one", submittedVersion: 0,
      },
      permissionBusy: false,
      pendingPermission: {
        requestId: "turn", conversationId: "one", botId: "hino",
        permission: {
          id: "first",
          action: {
            kind: "native_tool",
            tool_name: "Read",
            input: { file_path: "D:\\first.txt" },
          },
        },
      },
    });
    const pending = useChat.getState().resolvePermission(true);
    useChat.getState().receive({
      kind: "tool_permission", requestId: "turn", conversationId: "one", messageId: "assistant",
      delta: null, status: null, error: null,
      permission: {
        id: "second",
        action: {
          kind: "native_tool",
          tool_name: "Write",
          input: { file_path: "D:\\second.txt" },
        },
      },
    });
    finish();
    await pending;
    expect(approval).toHaveBeenCalledTimes(1);
    expect(useChat.getState().pendingPermission?.permission.id).toBe("second");
    expect(useChat.getState().permissionBusy).toBe(false);
    vi.spyOn(bridge, "stop").mockRejectedValue(new Error("stop failed"));
    await useChat.getState().stop();
    expect(useChat.getState().pendingPermission?.permission.id).toBe("second");
    expect(useChat.getState().error).toContain("stop failed");
    useChat.setState({ active: null, pendingPermission: null });
    vi.restoreAllMocks();
  });
  it("does not restore an old task response after a memory change reload", async () => {
    const task = { id: "task", botId: "hino", conversationId: "one", task: "study", projectPath: "D:\\test", status: "completed" as const,
      result: "old forgotten result", report: null, error: null, messageId: null, createdAt: "", updatedAt: "" };
    let finish!: (tasks: typeof task[]) => void;
    const list = vi.spyOn(bridge, "listCodexTasks")
      .mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }))
      .mockResolvedValueOnce([]);
    useChat.setState({ currentBotId: "hino", codexTasks: [] });
    const old = useChat.getState().loadCodexTasks();
    useChat.getState().invalidateCodexTasks("hino");
    await Promise.resolve();
    finish([task]);
    await old;
    expect(list).toHaveBeenCalledTimes(2);
    expect(useChat.getState().codexTasks).toEqual([]);
    vi.restoreAllMocks();
  });
  it("keeps activity hints scoped to the active conversation and clears them on terminal", () => {
    useChat.setState({
      current: "one",
      currentBotId: "hino",
      conversations,
      active: {
        operationId: "op", requestId: "req", botId: "hino", conversationId: "one",
        cancelPending: false, sourceKey: "one", submittedVersion: 0,
      },
    });
    useChat.getState().receive({
      kind: "sending", requestId: "req", conversationId: "one", messageId: "assistant",
      delta: null, status: null, error: null,
    });
    expect(useChat.getState().active?.activity).toBe("请求已发送，等待模型输出");
    useChat.getState().receive({
      kind: "activity", requestId: "req", conversationId: "one", messageId: "assistant",
      delta: null, status: "工具调用：PowerShell，等待结果", error: null,
    });
    expect(useChat.getState().active?.activity).toBe("工具调用：PowerShell，等待结果");
    // foreign conversation event must not touch the active state
    useChat.getState().receive({
      kind: "activity", requestId: "req", conversationId: "two", messageId: "assistant",
      delta: null, status: "别的会话的活动", error: null,
    });
    expect(useChat.getState().active?.activity).toBe("工具调用：PowerShell，等待结果");
    // other requestId must be ignored
    useChat.getState().receive({
      kind: "activity", requestId: "other", conversationId: "one", messageId: "assistant",
      delta: null, status: "其他请求的活动", error: null,
    });
    expect(useChat.getState().active?.activity).toBe("工具调用：PowerShell，等待结果");
    // delta sets receiving
    useChat.getState().receive({
      kind: "delta", requestId: "req", conversationId: "one", messageId: "assistant",
      delta: "好的", status: null, error: null,
    });
    expect(useChat.getState().active?.activity).toBe("正在接收回复");
    // terminal finished updates message, active clear happens in send() finally
    useChat.getState().receive({
      kind: "finished", requestId: "req", conversationId: "one", messageId: "assistant",
      delta: null, status: "complete", error: null,
    });
    expect(useChat.getState().active).not.toBeNull();
    // stop() clears pendingPermission; active cleared by send() finally (existing behavior)
    useChat.setState({
      messages: {
        one: [{ id: "assistant", conversationId: "one", turnId: "t", role: "assistant",
          content: "好", status: "complete", modelLabel: "cc", createdAt: "", error: null }],
      },
    });
    useChat.getState().receive({
      kind: "stopped", requestId: "req", conversationId: "one", messageId: "assistant",
      delta: null, status: "stopped", error: null,
    });
    expect(useChat.getState().pendingPermission).toBeNull();
  });
  it("starts conversations without a model foreign key and sends the Claude Code id", async () => {
    const newMock = vi
      .spyOn(bridge, "newConversation")
      .mockResolvedValue({
        id: "three",
        botId: "hino",
        title: "新对话",
        modelEntryId: null,
        updatedAt: "",
      });
    const sendMock = vi
      .spyOn(bridge, "send")
      .mockImplementation((conversationId, modelEntryId) => {
        expect(conversationId).toBe("three");
        expect(modelEntryId).toBe(CLAUDE_CODE_MODEL_ID);
        return Promise.resolve();
      });
    useChat.setState({
      bots: [
        {
          id: "hino",
          name: "Hino",
          persona: "",
          hasAvatar: false,
          updatedAt: "",
        },
      ],
      currentBotId: "hino",
      current: null,
      active: null,
      drafts: { "new:hino": "你好" },
      draftVersions: { "new:hino": 1 },
    });
    await useChat.getState().send();
    expect(newMock).toHaveBeenCalledWith("hino", null, undefined, "hino_personal");
    expect(sendMock).toHaveBeenCalledTimes(1);
    expect(useChat.getState().current).toBe("three");
    vi.restoreAllMocks();
  });
  it("applies the permission mode only after the backend save succeeds", async () => {
    const setMode = vi
      .spyOn(bridge, "setAgentPermissionMode")
      .mockResolvedValue();
    useChat.setState({
      active: null,
      permissionModeBusy: false,
      agentPermissionMode: "requestApproval",
      error: null,
    });
    await useChat.getState().setAgentPermissionMode("assistApproval");
    expect(setMode).toHaveBeenCalledWith("assistApproval");
    expect(useChat.getState().agentPermissionMode).toBe("assistApproval");
    expect(useChat.getState().permissionModeBusy).toBe(false);
    setMode.mockRejectedValue(new Error("保存失败"));
    await useChat.getState().setAgentPermissionMode("fullAccess");
    expect(setMode).toHaveBeenCalledTimes(2);
    expect(useChat.getState().agentPermissionMode).toBe("assistApproval");
    expect(useChat.getState().error).toContain("保存失败");
    expect(useChat.getState().permissionModeBusy).toBe(false);
    useChat.setState({ agentPermissionMode: "requestApproval", error: null });
    vi.restoreAllMocks();
  });
  it("snapshots the permission mode into send and blocks switching while generating", async () => {
    vi.spyOn(bridge, "newConversation").mockResolvedValue({
      id: "three",
      botId: "hino",
      title: "新对话",
      modelEntryId: null,
      updatedAt: "",
    });
    const sendMock = vi.spyOn(bridge, "send").mockResolvedValue();
    const setMode = vi
      .spyOn(bridge, "setAgentPermissionMode")
      .mockResolvedValue();
    useChat.setState({
      bots: [
        {
          id: "hino",
          name: "Hino",
          persona: "",
          hasAvatar: false,
          updatedAt: "",
        },
      ],
      currentBotId: "hino",
      current: null,
      active: null,
      agentPermissionMode: "fullAccess",
      drafts: { "new:hino": "你好" },
      draftVersions: { "new:hino": 1 },
    });
    await useChat.getState().send();
    expect(sendMock).toHaveBeenCalledTimes(1);
    const sent = sendMock.mock.calls[0];
    expect(sent[0]).toBe("three");
    expect(sent[1]).toBe(CLAUDE_CODE_MODEL_ID);
    expect(sent[5]).toBe("fullAccess");
    expect(useChat.getState().agentPermissionMode).toBe("fullAccess");
    useChat.setState({
      active: {
        operationId: "turn", requestId: "turn", botId: "hino", conversationId: "one",
        cancelPending: false, sourceKey: "one", submittedVersion: 0,
      },
    });
    await useChat.getState().setAgentPermissionMode("requestApproval");
    expect(setMode).not.toHaveBeenCalled();
    expect(useChat.getState().agentPermissionMode).toBe("fullAccess");
    useChat.setState({ active: null, agentPermissionMode: "requestApproval" });
    vi.restoreAllMocks();
  });
});
