import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import Composer, { type ComposerProps } from "../src/components/chat/Composer";
import AgentModelSettings from "../src/components/AgentModelSettings";
import { useChat, type ChatState } from "../src/state/chat";
import { useLocale } from "../src/state/locale";

// Server rendering normally reads Zustand's initial snapshot. Use the test's
// current snapshot to exercise navigation without mounting a desktop window.
vi.mock("../src/state/chat", async (load) => {
  const original = await load<typeof import("../src/state/chat")>();
  const hook = (selector?: (s: ChatState) => unknown) => {
    const value = original.useChat.getState();
    return selector ? selector(value) : value;
  };
  return { ...original, useChat: Object.assign(hook, original.useChat) };
});
vi.mock("../src/state/locale", async (load) => {
  const original = await load<typeof import("../src/state/locale")>();
  const hook = (
    selector: (s: ReturnType<typeof useLocale.getState>) => unknown,
  ) => selector(original.useLocale.getState());
  return { ...original, useLocale: Object.assign(hook, original.useLocale) };
});

it("renders the bound model name inside the capsule when navigating", () => {
  const initial = useChat.getState();
  const props: ComposerProps = {
    inputRef: { current: null },
    hasMessages: false,
    atBottom: true,
    currentBot: undefined,
    draft: "",
    attachments: [],
    attachmentLocked: false,
    addAttachmentsEnabled: false,
    dragActive: false,
    canSend: false,
    modeSwitchBusy: true,
    modelSwitchBusy: false,
    magpieStatus: null,
    magpieLoading: false,
    onRefreshMagpie: vi.fn(),
    onActivateAgentModel: vi.fn(),
    onSelectMagpieModel: vi.fn(),
    onOpenSettings: vi.fn(),
    onOpenPersona: vi.fn(),
    onOpenWorkspace: vi.fn(),
    onPreviewAttachment: vi.fn(),
    onSubmit: vi.fn(),
    onScrollBottom: vi.fn(),
    agentModels: ["DeepSeek", "MiniMax"].map((name, i) => ({
      id: "m" + i,
      name,
      provider: "custom",
      baseUrl: "",
      agentCompatible: true,
      modelId: name,
      hasKey: true,
      verified: false,
      active: i === 0,
      updatedAt: "",
      effort: null,
    })),
  };
  try {
    const conversations = props.agentModels.map((m, i) => ({
      id: "c" + i,
      botId: "hino",
      title: "",
      modelEntryId: null,
      agentModelId: m.id,
      updatedAt: "",
    }));
    for (const [i, m] of props.agentModels.entries()) {
      useChat.setState({ conversations, current: conversations[i].id });
      const html = renderToStaticMarkup(createElement(Composer, props));
      expect(html).toContain('class="v2-pill-mono">' + m.name + "</span>");
      expect(html).toContain("v2-capsule-workspace");
      expect(
        html.match(/<button[^>]+aria-label="选择 Agent 模型"[^>]*>/)?.[0],
      ).not.toContain("disabled");
    }

    const hinoHtml = renderToStaticMarkup(
      createElement(Composer, { ...props, sessionKind: "hino_personal" }),
    );
    expect(hinoHtml).not.toContain("v2-capsule-workspace");
    expect(hinoHtml).not.toContain("Agent 权限模式");

    const botHtml = renderToStaticMarkup(
      createElement(Composer, { ...props, sessionKind: "bot_personal" }),
    );
    expect(botHtml).not.toContain("v2-capsule-workspace");
    expect(botHtml).toContain("Agent 权限模式");
  } finally {
    useChat.setState(initial, true);
  }
});

it("keeps advanced fields folded and separates all three endpoint tiers in each locale", () => {
  const initial = useLocale.getState();
  try {
    for (const [locale, label] of [
      ["zh-CN", "高级选项"],
      ["ja", "詳細設定"],
      ["en", "Advanced options"],
    ] as const) {
      useLocale.setState({ locale });
      const html = renderToStaticMarkup(createElement(AgentModelSettings));
      expect(html).toContain(
        '<details class="v2-model-advanced"><summary>' + label + "</summary>",
      );
      expect(html.match(/<optgroup /g)).toHaveLength(3);
      expect(html).toContain("Kimi Code (Anthropic)");
      expect(html).toContain("Kimi (OpenAI)");
    }
  } finally {
    useLocale.setState(initial, true);
  }
});
