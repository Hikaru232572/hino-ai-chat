import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { bridge } from "../src/bridge";
import { useChat } from "../src/state/chat";
import { loadAttachmentDrafts } from "../src/state/attachments";
import { clipboardImages } from "../src/components/Attachments";
import { nativeDropTarget } from "../src/nativeFileDrop";
import type { AttachmentImportResult, ChatEvent, Message } from "../src/types";

const attachment = {
  id: "file-one",
  name: "研究.txt",
  mediaType: "text/plain",
  byteSize: 20,
};
const conversation = {
  id: "one",
  botId: "hino",
  title: "一",
  modelEntryId: null,
  updatedAt: "",
};
const another = { ...conversation, id: "two" };
const user: Message = {
  id: "user-one",
  conversationId: "one",
  turnId: "turn-one",
  role: "user",
  content: "",
  status: "complete",
  modelLabel: "",
  createdAt: "",
  error: null,
  attachments: [attachment],
};
const assistant: Message = {
  ...user,
  id: "assistant-one",
  role: "assistant",
  attachments: [],
};
const acknowledged: ChatEvent = {
  kind: "started",
  requestId: "request-one",
  conversationId: "one",
  messageId: assistant.id,
  delta: null,
  status: null,
  error: null,
  submitted: true,
  userMessageId: user.id,
  messages: [user, { ...assistant, status: "streaming" }],
};

describe("attachment drafts", () => {
  beforeEach(() => {
    useChat.setState({
      ...useChat.getInitialState(),
      current: "one",
      conversations: [conversation, another],
    });
    vi.spyOn(bridge, "messages").mockResolvedValue([]);
    vi.spyOn(bridge, "rememberConversation").mockResolvedValue();
    vi.spyOn(bridge, "agentWorkspace").mockResolvedValue(null);
    vi.spyOn(bridge, "bootstrap").mockResolvedValue({
      bots: [],
      providers: [],
      conversations: [conversation, another],
      lastBotId: "hino",
      lastConversations: {},
      theme: "system",
      lastConversationId: "one",
    });
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("keeps an import with the conversation that initiated it", async () => {
    let finish!: (results: AttachmentImportResult[]) => void;
    const importFiles = new Promise<AttachmentImportResult[]>((resolve) => {
      finish = resolve;
    });
    vi.spyOn(bridge, "importAttachmentPaths").mockReturnValue(importFiles);
    const importing = useChat.getState().addAttachmentPaths(["C:/in/研究.txt"]);
    await useChat.getState().open("two");
    finish([{ path: "C:/in/研究.txt", attachment }]);
    await importing;
    expect(
      useChat.getState().attachmentDrafts?.["conversation:one"]?.items[0],
    ).toMatchObject({ state: "ready", attachment });
    expect(
      useChat.getState().attachmentDrafts?.["conversation:two"],
    ).toBeUndefined();
  });

  it("sends a memory phrase with an attachment even while a legacy control is busy", async () => {
    useChat.setState({ legacyMemoryEnabled: true, controlBusy: true });
    vi.spyOn(bridge, "importAttachmentPaths").mockResolvedValue([
      { path: "C:/in/研究.txt", attachment },
    ]);
    await useChat.getState().addAttachmentPaths(["C:/in/研究.txt"]);
    useChat.getState().setDraft("记住：喜欢咖啡");
    const control = vi.spyOn(bridge, "interpretMemoryControl");
    const send = vi.spyOn(bridge, "send").mockResolvedValue();
    await useChat.getState().send();
    expect(control).not.toHaveBeenCalled();
    expect(send).toHaveBeenCalledWith(
      "one", "claude-code", "记住：喜欢咖啡", expect.any(Function), undefined,
      "requestApproval", expect.objectContaining({ attachmentIds: [attachment.id] }),
    );
  });

  it("sends an attachment-only draft and removes only the submitted snapshot after local acknowledgement", async () => {
    vi.spyOn(bridge, "importAttachmentPaths").mockResolvedValue([
      { path: "C:/in/研究.txt", attachment },
    ]);
    await useChat.getState().addAttachmentPaths(["C:/in/研究.txt"]);
    const send = vi
      .spyOn(bridge, "send")
      .mockImplementation(async (_conversation, _model, text, emit) => {
        expect(text).toBe("");
        expect(
          useChat.getState().attachmentDrafts["conversation:one"].items,
        ).toHaveLength(1);
        useChat.getState().setDraft("下一条消息");
        emit(acknowledged);
        emit({
          ...acknowledged,
          kind: "failed",
          status: "error",
          error: "连接失败",
          submitted: false,
        });
      });
    await useChat.getState().send();
    expect(send.mock.calls.at(0)?.[6]).toMatchObject({
      attachmentIds: [attachment.id],
    });
    expect(
      useChat.getState().attachmentDrafts["conversation:one"]?.items ?? [],
    ).toEqual([]);
    expect(useChat.getState().drafts["conversation:one"]).toBe("下一条消息");
    expect(useChat.getState().messages.one[0].attachments).toEqual([
      attachment,
    ]);
  });

  it("keeps the draft when the host rejects before committing", async () => {
    vi.spyOn(bridge, "importAttachmentPaths").mockResolvedValue([
      { path: "C:/in/研究.txt", attachment },
    ]);
    await useChat.getState().addAttachmentPaths(["C:/in/研究.txt"]);
    useChat.getState().setDraft("请总结");
    vi.spyOn(bridge, "send").mockImplementation(
      async (_conversation, _model, _text, emit) => {
        emit({
          ...acknowledged,
          kind: "blocked",
          userMessageId: null,
          messages: undefined,
          submitted: false,
          error: "暂时无法提交",
        });
      },
    );
    await useChat.getState().send();
    expect(useChat.getState().drafts["conversation:one"]).toBe("请总结");
    expect(
      useChat.getState().attachmentDrafts?.["conversation:one"]?.items[0],
    ).toMatchObject({ state: "ready", attachment });
  });

  it("retries a persisted turn without submitting the independent composer draft", async () => {
    useChat.setState({
      messages: {
        one: [user, { ...assistant, status: "error", error: "连接失败" }],
      },
    });
    useChat.getState().setDraft("另一条草稿");
    const send = vi
      .spyOn(bridge, "send")
      .mockImplementation(async (_conversation, _model, _text, emit) => {
        emit(acknowledged);
        emit({ ...acknowledged, kind: "finished", status: "complete" });
      });
    await useChat.getState().retryAttachmentTurn(user.id);
    expect(send.mock.calls.at(0)?.[6]).toEqual({ retryTurnId: user.id });
    expect(useChat.getState().drafts["conversation:one"]).toBe("另一条草稿");
    expect(
      useChat
        .getState()
        .messages.one.map((message) => [message.id, message.status]),
    ).toEqual([
      [user.id, "complete"],
      [assistant.id, "complete"],
    ]);
    expect(useChat.getState().messages.one[1].error).toBeNull();
  });

  it("reconciles a locally committed reference after its acknowledgement was lost", async () => {
    useChat.setState({ messages: { one: [user, assistant] } });
    useChat.getState().referenceAttachment("one", attachment);
    useChat.getState().setDraft("引用同一文件");
    const send = vi
      .spyOn(bridge, "send")
      .mockRejectedValue(new Error("连接中断"));
    await useChat.getState().send();
    const submitted = send.mock.calls[0]?.[6]?.attachmentSubmissionId;
    expect(submitted).toBeTruthy();
    expect(
      useChat.getState().attachmentDrafts["conversation:one"].items,
    ).toHaveLength(1);
    vi.mocked(bridge.messages).mockResolvedValue([
      user,
      assistant,
      { ...user, id: submitted!, content: "引用同一文件" },
    ]);
    await useChat.getState().open("one");
    expect(
      useChat.getState().attachmentDrafts["conversation:one"],
    ).toBeUndefined();
    expect(useChat.getState().drafts["conversation:one"]).toBe("");
  });

  it("discards a completed import if it was removed while waiting", async () => {
    let finish!: (results: AttachmentImportResult[]) => void;
    const pending = new Promise<AttachmentImportResult[]>((resolve) => {
      finish = resolve;
    });
    const importFiles = vi
      .spyOn(bridge, "importAttachmentPaths")
      .mockReturnValue(pending);
    const discard = vi.spyOn(bridge, "discardAttachment").mockResolvedValue();
    const adding = useChat.getState().addAttachmentPaths(["C:/in/研究.txt"]);
    const stuck =
      useChat.getState().attachmentDrafts["conversation:one"].items[0];
    await useChat.getState().removeDraftAttachment(stuck.key);
    finish([{ path: "C:/in/研究.txt", attachment }]);
    await adding;
    expect(discard).toHaveBeenCalledWith(
      "hino",
      importFiles.mock.calls[0][1],
      attachment.id,
    );
    expect(
      useChat.getState().attachmentDrafts["conversation:one"],
    ).toBeUndefined();
  });

  it("retries only a rejected file in a mixed batch", async () => {
    const paths = ["C:/in/研究.txt", "C:/in/截图.png"];
    const screenshot = {
      id: "file-two",
      name: "截图.png",
      mediaType: "image/png",
      byteSize: 50,
    };
    const importFiles = vi
      .spyOn(bridge, "importAttachmentPaths")
      .mockResolvedValueOnce([
        { path: paths[0], attachment },
        { path: paths[1], error: "文件暂时不可用" },
      ])
      .mockResolvedValueOnce([{ path: paths[1], attachment: screenshot }]);
    await useChat.getState().addAttachmentPaths(paths);
    const draft = useChat.getState().attachmentDrafts["conversation:one"];
    expect(draft.items.map((item) => item.state)).toEqual(["ready", "failed"]);
    await useChat.getState().retryDraftAttachment(draft.items[1].key);
    expect(importFiles.mock.calls[1]).toEqual(["hino", draft.id, [paths[1]]]);
    expect(
      useChat
        .getState()
        .attachmentDrafts["conversation:one"].items.map((item) => item.state),
    ).toEqual(["ready", "ready"]);
  });

  it("preserves the legacy text recovery when a pure-text request never reaches the network", async () => {
    useChat.getState().setDraft("只有正文");
    vi.spyOn(bridge, "send").mockImplementation(
      async (_conversation, _model, _text, emit) => {
        const textOnly = {
          ...acknowledged,
          messages: [
            { ...user, attachments: [], content: "只有正文" },
            assistant,
          ],
        };
        emit(textOnly);
        emit({
          ...textOnly,
          kind: "failed",
          status: "error",
          error: "连接失败",
          submitted: false,
          networkStarted: false,
        });
      },
    );
    await useChat.getState().send();
    expect(useChat.getState().drafts["conversation:one"]).toBe("只有正文");
  });

  it("does not offer a generation retry for a privacy cancellation", async () => {
    useChat.setState({
      messages: {
        one: [
          user,
          {
            ...assistant,
            status: "stopped",
            error: "隐私状态变化，回复已取消且不会用于后续上下文",
          },
        ],
      },
    });
    const send = vi.spyOn(bridge, "send").mockResolvedValue();
    await useChat.getState().retryAttachmentTurn(user.id);
    expect(send).not.toHaveBeenCalled();
  });

  it("restores the shared draft ID and text without saving source paths", async () => {
    const storage = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => storage.get(key),
      setItem: (key: string, value: string) => storage.set(key, value),
    });
    vi.spyOn(bridge, "importAttachmentPaths").mockResolvedValue([
      { path: "C:/in/研究.txt", attachment },
      { path: "C:/in/missing.txt", error: "找不到文件" },
    ]);
    await useChat
      .getState()
      .addAttachmentPaths(["C:/in/研究.txt", "C:/in/missing.txt"]);
    useChat.getState().setDraft("发送前的正文");
    const { attachmentDrafts, drafts, draftVersions } = loadAttachmentDrafts();
    expect(attachmentDrafts["conversation:one"]).toMatchObject({
      id: useChat.getState().attachmentDrafts["conversation:one"].id,
      items: [{ name: "研究.txt", state: "ready", attachment }],
    });
    expect(drafts["conversation:one"]).toBe("发送前的正文");
    expect(draftVersions["conversation:one"]).toBe(1);
    expect([...storage.values()].join("")).not.toContain("C:/in/");
  });
});

describe("attachment input routes", () => {
  it("hit-tests the physical drag position in CSS pixels and keeps plugin drops separate", () => {
    const plugin = {
      closest: (selector: string) =>
        selector === "[data-native-file-drop]" ? plugin : null,
      getAttribute: () => "plugins",
    } as unknown as Element;
    const composer = {
      closest: (selector: string) =>
        selector === "[data-native-file-drop]" ? composer : null,
      getAttribute: () => "composer",
    } as unknown as Element;
    const hitTest = (x: number, y: number) =>
      x === 400 ? (y === 250 ? plugin : composer) : null;
    expect(nativeDropTarget({ x: 600, y: 375 }, 1.5, hitTest)).toBe("plugins");
    expect(nativeDropTarget({ x: 600, y: 600 }, 1.5, hitTest)).toBe("composer");
  });

  it("ignores a composer behind an inert overlay", () => {
    const inert = {
      closest: () => inert,
      getAttribute: () => "composer",
    } as unknown as Element;
    expect(
      nativeDropTarget({ x: 10, y: 10 }, 1.25, () => inert),
    ).toBeUndefined();
    expect(
      nativeDropTarget({ x: 10, y: 10 }, 1.25, () => null),
    ).toBeUndefined();
  });

  it("preserves native text paste and imports only one copy of duplicated clipboard representations", () => {
    const image = new File([Uint8Array.of(0)], "screenshot.png", {
      type: "image/png",
    });
    const item = {
      type: "image/png",
      kind: "file",
      getAsFile: () => image,
    } as DataTransferItem;
    const data = {
      files: [image],
      items: [item],
      getData: (format: string) => (format === "text/plain" ? "中文" : ""),
    };
    expect(clipboardImages(data as unknown as DataTransfer)).toEqual({
      images: [image],
      keepText: true,
    });
    expect(
      clipboardImages({
        ...data,
        files: [],
        getData: () => "",
      } as unknown as DataTransfer),
    ).toEqual({ images: [image], keepText: false });
  });
});
