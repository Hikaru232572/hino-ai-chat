import { describe, expect, it, vi } from "vitest";
import { composerModel } from "../src/components/chat/Composer";
import { bridge } from "../src/bridge";
import { useChat } from "../src/state/chat";
import type { AgentModel } from "../src/types";

const models: AgentModel[] = ["DeepSeek", "MiniMax"].map((name, i) => ({
  id: "m" + i,
  name,
  provider: "custom",
  baseUrl: "https://example.test",
  agentCompatible: true,
  modelId: name,
  hasKey: true,
  verified: false,
  active: !i,
  updatedAt: "",
  effort: null,
}));
const conversations = models.map((m, i) => ({
  id: "c" + i,
  title: "",
  botId: "hino",
  modelEntryId: null,
  agentModelId: m.id,
  updatedAt: "",
}));

describe("Composer model selection", () => {
  it("shows each conversation's model and falls back after deletion", () => {
    const state = { conversations, currentBotId: "hino", draftAgentModels: {} };
    expect(composerModel(models, { ...state, current: "c0" })?.name).toBe(
      "DeepSeek",
    );
    expect(composerModel(models, { ...state, current: "c1" })?.name).toBe(
      "MiniMax",
    );
    expect(
      composerModel(models.slice(0, 1), { ...state, current: "c1" })?.name,
    ).toBe("DeepSeek");
  });

  it("binds the draft model on first send without changing the default", async () => {
    const original = useChat.getState();
    vi.spyOn(original, "refresh").mockResolvedValue(undefined);
    const create = vi
      .spyOn(bridge, "newConversation")
      .mockResolvedValue(conversations[1]);
    vi.spyOn(bridge, "send").mockRejectedValue(new Error("offline"));
    try {
      useChat.setState({
        current: null,
        currentBotId: "hino",
        bots: [
          {
            id: "hino",
            name: "Hino",
            persona: "",
            hasAvatar: false,
            updatedAt: "",
          },
        ],
        draftAgentModels: { "new:hino": "m1" },
        drafts: { "new:hino": "hello" },
      });
      expect(composerModel(models, useChat.getState())?.name).toBe("MiniMax");
      await useChat.getState().send();
      expect(create).toHaveBeenCalledWith("hino", null, "m1", "hino_personal");
      expect(useChat.getState().draftAgentModels).toEqual({});
      expect(composerModel(models, useChat.getState())?.name).toBe("MiniMax");
      expect(models[0].active).toBe(true);
    } finally {
      vi.restoreAllMocks();
      useChat.setState(original, true);
    }
  });
});


it("passes the selected memory boundary when the composer creates a conversation", async () => {
  const initial = useChat.getState();
  vi.spyOn(initial, "refresh").mockResolvedValue(undefined);
  const create = vi.spyOn(bridge, "newConversation").mockImplementation(async (bot, _, agent, kind) => ({
    id: "conv-" + kind, botId: bot, title: "", updatedAt: "",
    modelEntryId: null, agentModelId: agent, sessionKind: kind,
  }));
  vi.spyOn(bridge, "send").mockResolvedValue(undefined);
  try {
    useChat.setState({
      current: null, currentBotId: "hino", conversations: [],
      bots: ["hino", "child"].map((id) => ({ id, name: id, persona: "", hasAvatar: false, updatedAt: "" })),
    });
    const state = useChat.getState();
    await state.enterBot("hino");
    state.setDraft("personal");
    await state.send();
    expect(create).toHaveBeenLastCalledWith("hino", null, undefined, "hino_personal");

    await state.newChat();
    state.setDraft("task");
    await state.send();
    expect(create).toHaveBeenLastCalledWith("hino", null, undefined, "agent_task");

    await state.enterBot("child");
    await state.newChat("hino_personal");
    state.setDraft("child");
    await state.send();
    expect(create).toHaveBeenLastCalledWith("child", null, undefined, "bot_personal");
  } finally {
    vi.restoreAllMocks();
    useChat.setState(initial, true);
  }
});
