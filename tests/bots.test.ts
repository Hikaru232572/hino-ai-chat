import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { bridge } from "../src/bridge";
import { useChat } from "../src/state/chat";
import type { ChatEvent, Conversation, Message, Snapshot } from "../src/types";
const bots = [
  { id: "hino", name: "Hino", persona: "", hasAvatar: false, updatedAt: "" },
  { id: "a", name: "小翩", persona: "设定A", hasAvatar: false, updatedAt: "" },
  { id: "b", name: "小芙", persona: "设定B", hasAvatar: false, updatedAt: "" },
];
const provider = {
  id: "p",
  name: "模型服务",
  baseUrl: "http://localhost",
  hasKey: false,
  models: [{ id: "m", providerId: "p", modelId: "mock", name: "模型" }],
};
const conv = (id: string, botId: string): Conversation => ({
  id,
  botId,
  title: id,
  modelEntryId: "m",
  updatedAt: "",
});
const snapshot = (conversations: Conversation[] = []): Snapshot => ({
  bots,
  providers: [provider],
  conversations,
  theme: "system",
  lastConversationId: null,
  lastBotId: "hino",
  lastConversations: {},
});
function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}
beforeEach(() => {
  useChat.setState({
    bots,
    providers: [provider],
    conversations: [],
    currentBotId: "a",
    current: null,
    messages: {},
    drafts: {},
    draftVersions: {},
    selectedModel: "m",
    active: null,
    error: null,
    navVersion: 0,
    mutationVersion: 0,
    messageVersions: {},
    deletingBots: [],
    deletingConversations: [],
    lastConversations: {},
    pendingWrites: 0,
  });
  vi.spyOn(bridge, "messages").mockResolvedValue([]);
  vi.spyOn(bridge, "rememberConversation").mockResolvedValue();
  vi.spyOn(bridge, "bootstrap").mockResolvedValue(snapshot());
});
afterEach(() => vi.restoreAllMocks());
it("history arriving after started merges old messages without replacing streamed content", async () => {
  vi.mocked(bridge.bootstrap).mockResolvedValue(snapshot([conv("a1", "a")]));
  const read = deferred<Message[]>();
  vi.mocked(bridge.messages).mockReturnValueOnce(read.promise);
  useChat.setState({ conversations: [conv("a1", "a")] });
  const opened = useChat.getState().open("a1");
  const row = (id: string, content: string): Message => ({
    id,
    conversationId: "a1",
    turnId: id,
    role: "assistant",
    content,
    status: "streaming",
    modelLabel: "mock",
    createdAt: "",
    error: null,
  });
  useChat.setState({
    active: {
      operationId: "op",
      requestId: "pending",
      botId: "a",
      conversationId: "a1",
      cancelPending: false,
      sourceKey: "conversation:a1",
      submittedVersion: 0,
    },
  });
  useChat.getState().receive({
    kind: "started",
    requestId: "r",
    conversationId: "a1",
    messageId: "new",
    delta: null,
    status: null,
    error: null,
    messages: [row("new", "新内容")],
  });
  read.resolve([row("old", "旧历史"), row("new", "")]);
  await opened;
  expect(useChat.getState().messages.a1.map((m) => m.content)).toEqual([
    "旧历史",
    "新内容",
  ]);
});
it("a refresh started before first send cannot hide its request or disable stop", async () => {
  const old = deferred<Snapshot>();
  const finished = deferred<void>();
  let event!: (e: ChatEvent) => void;
  vi.mocked(bridge.bootstrap).mockReturnValueOnce(old.promise);
  vi.spyOn(bridge, "newConversation").mockResolvedValue(conv("a1", "a"));
  vi.spyOn(bridge, "send").mockImplementation((_c, _m, _t, cb) => {
    event = cb;
    return finished.promise;
  });
  const stop = vi.spyOn(bridge, "stop").mockResolvedValue();
  const refresh = useChat.getState().refresh();
  useChat.getState().setDraft("首发");
  const send = useChat.getState().send();
  await Promise.resolve();
  old.resolve(snapshot());
  await refresh;
  expect(useChat.getState().conversations.some((c) => c.id === "a1")).toBe(
    true,
  );
  event({
    kind: "started",
    requestId: "real-request",
    conversationId: "a1",
    messageId: "reply",
    delta: null,
    status: null,
    error: null,
    messages: [],
  });
  await useChat.getState().stop();
  expect(stop).toHaveBeenCalledWith("real-request");
  finished.resolve();
  await send;
});
it("keeps separate blank drafts and opens only the selected bot's last surviving conversation", async () => {
  useChat.getState().setDraft("A空白草稿");
  await useChat.getState().enterBot("b");
  useChat.getState().setDraft("B空白草稿");
  await useChat.getState().enterBot("a");
  expect(useChat.getState().drafts["new:a"]).toBe("A空白草稿");
  expect(useChat.getState().drafts["new:b"]).toBe("B空白草稿");
  useChat.setState({
    conversations: [conv("b1", "b"), conv("a2", "a")],
    lastConversations: { a: "deleted" },
  });
  await useChat.getState().enterBot("a");
  expect(useChat.getState().current).toBe("a2");
});
it("binds the first send to its original bot without stealing later navigation or clearing new typing", async () => {
  const created = deferred<Conversation>();
  const finished = deferred<void>();
  let event!: (e: ChatEvent) => void;
  let sentBot = "";
  vi.spyOn(bridge, "newConversation").mockImplementation((bot) => {
    sentBot = bot;
    return created.promise;
  });
  vi.spyOn(bridge, "send").mockImplementation((_c, _m, _t, cb) => {
    event = cb;
    return finished.promise;
  });
  useChat.getState().setDraft("提交A");
  const send = useChat.getState().send();
  await useChat.getState().enterBot("b");
  useChat.getState().setDraft("B新输入");
  created.resolve(conv("a1", "a"));
  await Promise.resolve();
  expect(sentBot).toBe("a");
  expect(useChat.getState().currentBotId).toBe("b");
  expect(useChat.getState().current).toBeNull();
  event({
    kind: "started",
    requestId: "r",
    conversationId: "a1",
    messageId: "reply",
    delta: null,
    status: null,
    error: null,
    messages: [],
  });
  expect(useChat.getState().drafts["new:b"]).toBe("B新输入");
  expect(useChat.getState().drafts["new:a"]).toBe("");
  finished.resolve();
  await send;
  expect(useChat.getState().currentBotId).toBe("b");
});
it("started preserves text typed while the request was preparing", async () => {
  useChat.setState({ conversations: [conv("a1", "a")], current: "a1" });
  const finish = deferred<void>();
  let event!: (e: ChatEvent) => void;
  vi.spyOn(bridge, "send").mockImplementation((_c, _m, _t, cb) => {
    event = cb;
    return finish.promise;
  });
  useChat.getState().setDraft("提交");
  const send = useChat.getState().send();
  useChat.getState().setDraft("后续草稿");
  event({
    kind: "started",
    requestId: "r",
    conversationId: "a1",
    messageId: "reply",
    delta: null,
    status: null,
    error: null,
    messages: [],
  });
  expect(useChat.getState().drafts["conversation:a1"]).toBe("后续草稿");
  finish.resolve();
  await send;
});
it("a late conversation read cannot restore a conversation deleted in another navigation", async () => {
  const read = deferred<never[]>();
  vi.mocked(bridge.messages).mockReturnValueOnce(read.promise);
  vi.spyOn(bridge, "deleteConversation").mockResolvedValue();
  useChat.setState({ conversations: [conv("a1", "a"), conv("b1", "b")] });
  const open = useChat.getState().open("a1");
  await useChat.getState().enterBot("b");
  await useChat.getState().remove("a1");
  read.resolve([]);
  await open;
  expect(useChat.getState().current).toBe("b1");
  expect(useChat.getState().messages.a1).toBeUndefined();
});
it("late refresh cannot resurrect a deleted bot or its conversations", async () => {
  const boot = deferred<Snapshot>();
  vi.mocked(bridge.bootstrap).mockReturnValueOnce(boot.promise);
  vi.spyOn(bridge, "deleteBot").mockResolvedValue();
  useChat.setState({
    conversations: [conv("a1", "a"), conv("b1", "b")],
    currentBotId: "b",
    current: "b1",
  });
  const refresh = useChat.getState().refresh();
  await useChat.getState().removeBot("a", 1);
  boot.resolve(snapshot([conv("a1", "a"), conv("b1", "b")]));
  await refresh;
  expect(useChat.getState().bots.some((b) => b.id === "a")).toBe(false);
  expect(useChat.getState().conversations.map((c) => c.id)).toEqual(["b1"]);
  expect(useChat.getState().current).toBe("b1");
});
it("deleting a bot while its first conversation is being created does not send or resurrect it", async () => {
  const create = deferred<Conversation>();
  vi.spyOn(bridge, "newConversation").mockReturnValue(create.promise);
  const sendSpy = vi.spyOn(bridge, "send");
  vi.spyOn(bridge, "deleteBot").mockResolvedValue();
  useChat.getState().setDraft("待发送");
  const send = useChat.getState().send();
  await useChat.getState().removeBot("a", 0);
  create.resolve(conv("late", "a"));
  await send;
  expect(sendSpy).not.toHaveBeenCalled();
  expect(useChat.getState().currentBotId).toBe("hino");
  expect(useChat.getState().conversations.some((c) => c.botId === "a")).toBe(
    false,
  );
});
