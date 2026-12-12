import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import PlanBar from "../src/components/chat/PlanBar";
import AgentTimeline from "../src/components/chat/AgentTimeline";
import { useChat } from "../src/state/chat";
import { useLocale } from "../src/state/locale";
import type { Message, MessageBlock } from "../src/types";

vi.mock("../src/state/locale", async (load) => {
  const { useLocale } = await load<typeof import("../src/state/locale")>();
  return {
    useLocale: Object.assign(
      (select: (state: ReturnType<typeof useLocale.getState>) => unknown) =>
        select(useLocale.getState()),
      useLocale,
    ),
  };
});

const plan: MessageBlock = {
  id: "plan",
  messageId: "assistant",
  runId: "turn",
  kind: "plan",
  seq: 1,
  status: "running",
  createdAt: "",
  updatedAt: "",
  payload: {
    todos: [
      { id: "1", content: "Read brief", status: "completed" },
      {
        id: "2",
        content: "Run tests",
        status: "in_progress",
        activeForm: "Running tests",
      },
    ],
  },
};
const assistant: Message = {
  id: "assistant",
  conversationId: "chat",
  turnId: "turn",
  role: "assistant",
  content: "",
  status: "streaming",
  modelLabel: "Fixture",
  createdAt: "",
  error: null,
  blocks: [plan],
};

it("renders the latest assistant plan with activeForm and localized progress", () => {
  const initial = useLocale.getState();
  const render = (messages: Message[], running = true) =>
    renderToStaticMarkup(createElement(PlanBar, { messages, running }));
  try {
    expect(render([{ ...assistant, blocks: [] }])).toBe("");
    expect(render([{ ...assistant, role: "user" }])).toBe("");
    for (const [locale, title, summary] of [
      ["zh-CN", "计划", "已完成 1/2 步"],
      ["ja", "計画", "1/2 ステップ完了"],
      ["en", "Plan", "1/2 steps complete"],
    ] as const) {
      useLocale.setState({ locale });
      const html = render([assistant]);
      expect(html).toContain(title);
      expect(html).toContain("Running tests");
      expect(html).toContain('aria-valuenow="50"');
      expect(html).toContain('style="width:50%"');
      expect(render([assistant], false)).toContain(summary);
    }
    const cleared = { ...plan, payload: { todos: [] } };
    expect(
      render([assistant, { ...assistant, id: "new", blocks: [cleared] }]),
    ).toBe("");
  } finally {
    useLocale.setState(initial, true);
  }
});

it("replaces an existing live plan block by id", () => {
  const initial = useChat.getState();
  try {
    useChat.setState({
      current: "chat",
      conversations: [
        {
          id: "chat",
          botId: "hino",
          title: "Fixture",
          modelEntryId: null,
          updatedAt: "",
        },
      ],
      messages: { chat: [{ ...assistant, blocks: [] }] },
      active: {
        requestId: "turn",
        operationId: "turn",
        conversationId: "chat",
        botId: "hino",
        cancelPending: false,
        sourceKey: "conversation:chat",
        submittedVersion: 0,
      },
    });
    const event = {
      kind: "block_upsert" as const,
      requestId: "turn",
      conversationId: "chat",
      messageId: "assistant",
      delta: null,
      status: null,
      error: null,
    };
    useChat.getState().receive({ ...event, block: plan });
    const updated = { ...plan, status: "done", payload: { todos: [] } };
    useChat.getState().receive({ ...event, block: updated });
    expect(useChat.getState().messages.chat[0].blocks).toEqual([updated]);
  } finally {
    useChat.setState(initial, true);
  }
});

it("renders a plan-only message with no timeline tool row", () => {
  expect(
    renderToStaticMarkup(
      createElement(AgentTimeline, {
        blocks: [plan],
        streaming: true,
      }),
    ),
  ).toBe("");
});
