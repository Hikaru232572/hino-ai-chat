import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it } from "vitest";
import AgentTimeline from "../src/components/chat/AgentTimeline";
import InlineArtifactCard from "../src/components/chat/InlineArtifactCard";
import { useChat, type ChatState } from "../src/state/chat";
import { applyChatEvent } from "../src/state/run-events";
import { useWorkbench } from "../src/state/workbench";
import type { Artifact, ChatEvent, Message, MessageBlock } from "../src/types";

function makeMessage(overrides: Partial<Message> = {}): Message {
  return {
    id: "m-1",
    conversationId: "c-1",
    turnId: "t-1",
    role: "assistant",
    content: "完成啦",
    modelLabel: "Claude",
    status: "complete",
    error: null,
    createdAt: "2026-12-10T00:00:00Z",
    blocks: [],
    ...overrides,
  };
}

function makeEvent(overrides: Partial<ChatEvent> & { kind: ChatEvent["kind"] }): ChatEvent {
  return {
    requestId: "req-1",
    conversationId: "c-1",
    messageId: "m-1",
    delta: null,
    status: null,
    error: null,
    ...overrides,
  };
}

function makeBlock(overrides: Partial<MessageBlock> = {}): MessageBlock {
  return {
    id: "b-1",
    messageId: "m-1",
    runId: "r-1",
    seq: 1,
    kind: "tool_call",
    status: "done",
    payload: { toolName: "Write", input: { file_path: "plan.md" }, durationMs: 120 },
    createdAt: "2026-12-10T00:00:00Z",
    updatedAt: "2026-12-10T00:00:00Z",
    ...overrides,
  };
}

beforeEach(() => {
  useWorkbench.setState({
    open: false,
    tab: "artifacts",
    widthPct: 44,
    target: null,
    artifactsVersion: 0,
  });
});

describe("Phase 1 Workbench store", () => {
  it("opens target views, clamps widthPct, and bumps artifacts version", () => {
    const artifact: Artifact = {
      id: "art-1",
      conversationId: "c-1",
      botId: "hino",
      kind: "markdown",
      title: "report.md",
      mimeType: "text/markdown",
      byteSize: 2048,
      storagePath: "report.md",
      sourceKind: "workspace",
      version: 1,
      createdAt: "2026-12-10T00:00:00Z",
    };
    const wb = useWorkbench.getState();
    wb.openArtifact(artifact);
    expect(useWorkbench.getState().open).toBe(true);
    expect(useWorkbench.getState().tab).toBe("artifacts");
    expect(useWorkbench.getState().target?.kind).toBe("artifact");

    wb.setWidthPct(99);
    expect(useWorkbench.getState().widthPct).toBe(65);
    wb.setWidthPct(10);
    expect(useWorkbench.getState().widthPct).toBe(28);

    wb.openWorkspaceFile("c-1", "src/index.ts", "index.ts");
    expect(useWorkbench.getState().tab).toBe("files");
    expect(useWorkbench.getState().target?.kind).toBe("workspaceFile");

    wb.bumpArtifacts();
    expect(useWorkbench.getState().artifactsVersion).toBe(1);

    wb.clearTarget();
    expect(useWorkbench.getState().target).toBeNull();
  });
});

describe("Phase 1 concurrent runs & block_upsert events", () => {
  it("upserts message blocks in seq order and keeps concurrent conversations isolated", () => {
    const base: ChatState = {
      ...useChat.getState(),
      current: "c-1",
      conversations: [
        {
          id: "c-1",
          botId: "hino",
          title: "对话一",
          modelEntryId: "claude-code",
          updatedAt: "2026-12-10T00:00:00Z",
        },
        {
          id: "c-2",
          botId: "hino",
          title: "对话二",
          modelEntryId: "claude-code",
          updatedAt: "2026-12-10T00:00:00Z",
        },
      ],
      active: null,
      activeRuns: {
        "c-1": {
          operationId: "op-1",
          requestId: "req-1",
          botId: "hino",
          conversationId: "c-1",
          cancelPending: false,
          sourceKey: "conversation:c-1",
          submittedVersion: 1,
          submittedText: "A",
        },
        "c-2": {
          operationId: "op-2",
          requestId: "req-2",
          botId: "hino",
          conversationId: "c-2",
          cancelPending: false,
          sourceKey: "conversation:c-2",
          submittedVersion: 1,
          submittedText: "B",
        },
      },
      pendingPermissions: {},
      pendingPermission: null,
      messages: {
        "c-1": [makeMessage({ id: "m-1", conversationId: "c-1", content: "", status: "streaming" })],
        "c-2": [makeMessage({ id: "m-2", conversationId: "c-2", content: "", status: "streaming" })],
      },
    };

    // 1. Insert running tool block into c-1
    const runningBlock = makeBlock({ id: "b-tool", seq: 2, status: "running" });
    const step1 = applyChatEvent(
      base,
      makeEvent({
        kind: "block_upsert",
        requestId: "req-1",
        conversationId: "c-1",
        messageId: "m-1",
        block: runningBlock,
      }),
    );
    const state1: ChatState = { ...base, ...step1.patch };
    expect(state1.messages["c-1"][0].blocks).toHaveLength(1);
    expect(state1.messages["c-1"][0].blocks?.[0].status).toBe("running");

    // 2. Insert earlier seq=1 thinking block and update b-tool to done
    const thinkBlock = makeBlock({ id: "b-think", seq: 1, kind: "thinking", payload: { text: "先分析" } });
    const step2 = applyChatEvent(
      state1,
      makeEvent({
        kind: "block_upsert",
        requestId: "req-1",
        conversationId: "c-1",
        messageId: "m-1",
        block: thinkBlock,
      }),
    );
    const state2: ChatState = { ...state1, ...step2.patch };
    const step3 = applyChatEvent(
      state2,
      makeEvent({
        kind: "block_upsert",
        requestId: "req-1",
        conversationId: "c-1",
        messageId: "m-1",
        block: { ...runningBlock, status: "done" },
      }),
    );
    const state3: ChatState = { ...state2, ...step3.patch };
    expect(state3.messages["c-1"][0].blocks?.map((b) => [b.id, b.status])).toEqual([
      ["b-think", "done"],
      ["b-tool", "done"],
    ]);

    // 3. Permission request in background conversation c-2 does not hijack c-1's visible pendingPermission
    const permRes = applyChatEvent(
      state3,
      makeEvent({
        kind: "tool_permission",
        requestId: "req-2",
        conversationId: "c-2",
        messageId: "m-2",
        permission: {
          id: "perm-2",
          action: { kind: "native_tool", tool_name: "Write", input: { file_path: "a.md" } },
        },
      }),
    );
    const state4: ChatState = { ...state3, ...permRes.patch };
    expect(state4.pendingPermissions["c-2"]?.permission.id).toBe("perm-2");
    expect(state4.pendingPermission).toBeNull();
  });
});

describe("Phase 1 Timeline & InlineArtifactCard rendering", () => {
  it("renders AgentTimeline summary and streaming steps cleanly", () => {
    const blocks: MessageBlock[] = [
      makeBlock({ id: "b-1", seq: 1, kind: "thinking", status: "done", payload: { text: "思考内容" } }),
      makeBlock({ id: "b-2", seq: 2, kind: "tool_call", status: "done", payload: { toolName: "Read", input: { file_path: "README.md" }, durationMs: 320 } }),
      makeBlock({ id: "b-3", seq: 3, kind: "approval", status: "done", payload: { title: "工具授权：Write", allow: true, autoAllowed: true } }),
    ];
    const collapsedHtml = renderToStaticMarkup(
      createElement(AgentTimeline, { blocks, streaming: false }),
    );
    expect(collapsedHtml).toContain("已完成 3 个步骤");
    expect(collapsedHtml).toContain("1 次工具调用");

    const streamingHtml = renderToStaticMarkup(
      createElement(AgentTimeline, { blocks, streaming: true }),
    );
    expect(streamingHtml).toContain("思考过程");
    expect(streamingHtml).toContain("Read");
    expect(streamingHtml).toContain("已按本会话规则自动允许");
  });

  it("renders non-image InlineArtifactCard with clickable preview metadata", () => {
    const block = makeBlock({
      id: "b-art",
      kind: "artifact_ref",
      payload: {
        artifactId: "art-99",
        kind: "markdown",
        title: "summary.md",
        mimeType: "text/markdown",
        byteSize: 4096,
        storagePath: "summary.md",
        sourceKind: "workspace",
      },
    });
    const html = renderToStaticMarkup(
      createElement(InlineArtifactCard, {
        block,
        conversationId: "c-1",
        botId: "hino",
      }),
    );
    expect(html).toContain("summary.md");
    expect(html).toContain("MARKDOWN");
    expect(html).toContain("点击在工作台预览");
  });
});
