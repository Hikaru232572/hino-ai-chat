import { afterEach, expect, it, vi } from "vitest";
import { bridge } from "../src/bridge";
import { useMemoryControls } from "../src/state/memory-controls";
import { useChat } from "../src/state/chat";
import type { ControlOperation } from "../src/types";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { ControlReceipt } from "../src/components/MemoryOperations";
const op = (bot = "a"): ControlOperation => ({
  operation_id: "forget",
  bot_id: bot,
  intent: "forget",
  body: "咖啡",
  status: "blocked_until_resolution",
  revision: 1,
  scope_unknown: true,
  candidates: [],
  receipt: null,
  failure_code: null,
});
afterEach(() => vi.restoreAllMocks());
it("late control resolutions cannot replace another Bot's recovery list", async () => {
  vi.spyOn(bridge, "listMemoryControls").mockImplementation(async (b) => [
    op(b),
  ]);
  await useMemoryControls.getState().open("a");
  let done!: (v: ControlOperation) => void;
  vi.spyOn(bridge, "resolveMemoryControl").mockImplementation(
    () =>
      new Promise((r) => {
        done = r;
      }),
  );
  const pending = useMemoryControls
    .getState()
    .resolve(op(), { action: "cancel" });
  await useMemoryControls.getState().open("b");
  done({ ...op(), status: "cancelled" });
  await pending;
  expect(useMemoryControls.getState().items[0].bot_id).toBe("b");
  expect(useMemoryControls.getState().busy).toBe(false);
});
it("failed confirmation refreshes persisted state and keeps retry available", async () => {
  vi.spyOn(bridge, "listMemoryControls").mockResolvedValue([op()]);
  await useMemoryControls.getState().open("a");
  vi.spyOn(bridge, "resolveMemoryControl").mockRejectedValue(
    "candidate changed",
  );
  expect(
    await useMemoryControls.getState().resolve(op(), { action: "cancel" }),
  ).toBe(false);
  expect(useMemoryControls.getState().error).toContain("candidate changed");
  expect(useMemoryControls.getState().items).toHaveLength(1);
  expect(useMemoryControls.getState().busy).toBe(false);
});
it("local instructions work without a model and preserve later typing/navigation", async () => {
  useChat.setState({
    legacyMemoryEnabled: true,
    currentBotId: "a",
    current: null,
    active: null,
    selectedModel: "",
    drafts: { "new:a": "记住：明年计划写书" },
    draftVersions: { "new:a": 1 },
    deletingBots: [],
    deletingConversations: [],
    error: null,
  });
  let done!: (v: ControlOperation) => void;
  vi.spyOn(bridge, "interpretMemoryControl").mockImplementation(
    () =>
      new Promise((r) => {
        done = r;
      }),
  );
  const send = useChat.getState().send();
  useChat.getState().setDraft("后来输入");
  useChat.setState({ currentBotId: "b" });
  done({ ...op(), intent: "remember", status: "applied" });
  await send;
  expect(useChat.getState().drafts["new:a"]).toBe("后来输入");
  expect(useChat.getState().currentBotId).toBe("b");
});

it("a second click during local processing cannot enter the chat send path", async () => {
  useChat.setState({
    legacyMemoryEnabled: true,
    currentBotId: "a",
    current: "c",
    active: null,
    controlBusy: false,
    selectedModel: "m",
    drafts: { "conversation:c": "记住：喜欢咖啡" },
    draftVersions: { "conversation:c": 1 },
    deletingBots: [],
    deletingConversations: [],
    conversations: [
      { id: "c", botId: "a", title: "", modelEntryId: "m", updatedAt: "" },
    ],
  });
  let done!: (v: ControlOperation) => void;
  vi.spyOn(bridge, "interpretMemoryControl").mockImplementation(
    () =>
      new Promise((r) => {
        done = r;
      }),
  );
  const ordinary = vi.spyOn(bridge, "send").mockResolvedValue();
  vi.spyOn(bridge, "bootstrap").mockRejectedValue("isolated refresh");
  const pending = useChat.getState().send();
  await useChat.getState().send();
  expect(ordinary).not.toHaveBeenCalled();
  done({ ...op(), intent: "remember", status: "applied" });
  await pending;
});

it("memory phrases use ordinary chat when legacy memory is off", async () => {
  useChat.setState({
    legacyMemoryEnabled: false,
    controlBusy: true,
    currentBotId: "a",
    current: "c",
    active: null,
    drafts: { "conversation:c": "记住：喜欢咖啡" },
    conversations: [
      { id: "c", botId: "a", title: "", modelEntryId: null, updatedAt: "" },
    ],
  });
  const control = vi.spyOn(bridge, "interpretMemoryControl").mockResolvedValue(null);
  const ordinary = vi.spyOn(bridge, "send").mockResolvedValue();
  vi.spyOn(bridge, "bootstrap").mockRejectedValue("isolated refresh");
  await useChat.getState().send();
  expect(control).not.toHaveBeenCalled();
  expect(ordinary).toHaveBeenCalledWith(
    "c", "claude-code", "记住：喜欢咖啡", expect.any(Function), undefined, "requestApproval", undefined,
  );
});

it("temporary protection and committed receipts describe different scopes", () => {
  const pending = renderToStaticMarkup(
    createElement(ControlReceipt, { op: op() }),
  );
  expect(pending).toContain("尚未完成遗忘");
  expect(pending).not.toContain("永久屏蔽已提交");
  const done = renderToStaticMarkup(
    createElement(ControlReceipt, {
      op: {
        ...op(),
        status: "applied",
        receipt: {
          operation_id: "forget",
          status: "applied",
          affected_ids: ["one"],
          versions: { privacy_epoch: 1, data_revision: 2 },
        },
      },
    }),
  );
  expect(done).toContain("记忆变更 1 项");
  expect(done).toContain("不是磁盘物理删除");
  expect(done).toContain("无法撤回");
});
