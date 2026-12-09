import { afterEach, expect, it, vi } from "vitest";
import { bridge } from "../src/bridge";
import { useChat } from "../src/state/chat";

afterEach(() => vi.restoreAllMocks());

it("memory phrases use ordinary chat", async () => {
  useChat.setState({
    currentBotId: "a",
    current: "c",
    active: null,
    drafts: { "conversation:c": "记住：喜欢咖啡" },
    conversations: [
      { id: "c", botId: "a", title: "", modelEntryId: null, updatedAt: "" },
    ],
  });
  const ordinary = vi.spyOn(bridge, "send").mockResolvedValue();
  vi.spyOn(bridge, "bootstrap").mockRejectedValue("isolated refresh");
  await useChat.getState().send();
  expect(ordinary).toHaveBeenCalledWith(
    "c", "claude-code", "记住：喜欢咖啡", expect.any(Function), undefined, "requestApproval", undefined,
  );
});
