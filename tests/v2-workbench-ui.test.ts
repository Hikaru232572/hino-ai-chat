import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import PlanBar from "../src/components/chat/PlanBar";
import LivingOrb from "../src/components/common/LivingOrb";
import CommandPalette from "../src/components/layout/CommandPalette";
import WorkbenchPanel from "../src/components/workbench/WorkbenchPanel";
import {
  getLocalizedAutoReason,
  getOrbAccessoryCopy,
  pickLocalizedGreeting,
  t,
} from "../src/i18n/messages";
import { LOCALE_OPTIONS, useLocale } from "../src/state/locale";
import {
  ORB_ACCESSORIES,
  resolveOrbAccessory,
  useOrbAppearance,
} from "../src/state/orbAppearance";
import { useWorkbench } from "../src/state/workbench";
import type { Message } from "../src/types";

beforeEach(() => {
  useWorkbench.setState({
    open: true,
    tab: "artifacts",
    widthPct: 44,
    orbVisible: true,
    target: null,
    artifactsVersion: 0,
  });
});

describe("V2 Editorial Workbench UI components", () => {
  it("renders LivingOrb in mini, dock, and welcome modes", () => {
    expect(renderToStaticMarkup(createElement(LivingOrb, { size: "mini" }))).toContain(
      "mini-orb",
    );
    expect(
      renderToStaticMarkup(createElement(LivingOrb, { size: "welcome", active: true })),
    ).toContain("orb-welcome is-active");
  });

  it("hides PlanBar when no plan block exists and renders progress when present", () => {
    expect(
      renderToStaticMarkup(createElement(PlanBar, { messages: [], running: false })),
    ).toBe("");

    const msg: Message = {
      id: "m-plan",
      conversationId: "c-1",
      turnId: "t-1",
      role: "assistant",
      content: "",
      modelLabel: "Claude",
      status: "streaming",
      error: null,
      createdAt: "2026-12-11T00:00:00Z",
      blocks: [
        {
          id: "b-plan",
          messageId: "m-plan",
          runId: "r-1",
          seq: 1,
          kind: "plan",
          status: "running",
          payload: {
            steps: [
              { content: "分析目录", status: "completed" },
              { content: "生成方案", status: "in_progress" },
            ],
          },
          createdAt: "2026-12-11T00:00:00Z",
          updatedAt: "2026-12-11T00:00:00Z",
        },
      ],
    };

    const html = renderToStaticMarkup(
      createElement(PlanBar, { messages: [msg], running: true }),
    );
    expect(html).toContain(t(useLocale.getInitialState().locale, "plan.title"));
    expect(html).toContain("生成方案（1/2）");
  });

  it("renders V2 WorkbenchPanel tabs PREVIEW/FILES/LOG and keeps unbuilt BROWSER hidden per v1.2 ledger", () => {
    const html = renderToStaticMarkup(
      createElement(WorkbenchPanel, {
        conversationId: "c-1",
        botId: "hino",
        isRunning: true,
        messages: [],
        artifacts: [],
        containerRef: { current: null },
        open: true,
        orbVisible: true,
      }),
    );
    expect(html).toContain("PREVIEW");
    expect(html).toContain("FILES");
    expect(html).toContain("LOG");
    expect(html).not.toContain("BROWSER");
    expect(html).toContain("v2-wb-orb-dock");

    useWorkbench.getState().toggleOrb();
    expect(useWorkbench.getState().orbVisible).toBe(false);
    const withoutOrb = renderToStaticMarkup(
      createElement(WorkbenchPanel, {
        conversationId: "c-1",
        botId: "hino",
        isRunning: false,
        messages: [],
        artifacts: [],
        containerRef: { current: null },
        open: true,
        orbVisible: false,
      }),
    );
    expect(withoutOrb).not.toContain("v2-wb-orb-dock");
  });

  it("renders CommandPalette actions and recent tasks when open", () => {
    const html = renderToStaticMarkup(
      createElement(CommandPalette, {
        open: true,
        onClose: vi.fn(),
        bots: [{ id: "hino", name: "Hino", persona: "", hasAvatar: false, updatedAt: "" }],
        conversations: [
          {
            id: "c-1",
            botId: "hino",
            title: "整理季度报告",
            modelEntryId: "claude-code",
            updatedAt: "2026-12-11T00:00:00Z",
          },
        ],
        currentBotId: "hino",
        actualTheme: "light",
        onNewChat: vi.fn(),
        onSelectBot: vi.fn(),
        onOpenConversation: vi.fn(),
        onOpenFullSearch: vi.fn(),
        onOpenWorkspace: vi.fn(),
        onOpenMemory: vi.fn(),
        onOpenSettings: vi.fn(),
        onToggleTheme: vi.fn(),
        onToggleWorkbench: vi.fn(),
      }),
    );
    expect(html).toContain("新建对话");
    expect(html).toContain("打开 BaiShou 记忆管理");
    expect(html).toContain("整理季度报告");
  });

  it("resolves contextual auto orb accessories and renders all 10 wardrobe looks", () => {
    expect(resolveOrbAccessory("auto", true, 14)).toBe("glasses");
    expect(resolveOrbAccessory("auto", false, 23)).toBe("nightcap");
    expect(resolveOrbAccessory("auto", false, 8)).toBe("sprout");
    expect(resolveOrbAccessory("auto", false, 15)).toBe("beret");
    expect(resolveOrbAccessory("auto", false, 20)).toBe("halo");
    expect(resolveOrbAccessory("astronaut", true, 23)).toBe("astronaut");

    expect(ORB_ACCESSORIES).toHaveLength(10);
    for (const acc of ORB_ACCESSORIES) {
      const html = renderToStaticMarkup(
        createElement(LivingOrb, { size: "preview", accessoryOverride: acc.id }),
      );
      expect(html).toContain("orb-preview");
      if (acc.id === "none") {
        expect(html).not.toContain("orb-acc-svg");
      } else {
        expect(html).toContain("orb-acc-svg");
      }
    }

    useOrbAppearance.getState().setMode("none");
    expect(useOrbAppearance.getState().cycleNext(false)).toBe("crown");
  });

  it("supports zh-CN, ja, and en global localization and literary greetings", () => {
    expect(LOCALE_OPTIONS.map((o) => o.id)).toEqual(["zh-CN", "ja", "en"]);
    expect(t("zh-CN", "topbar.memory")).toBe("记忆");
    expect(t("ja", "topbar.memory")).toBe("記憶");
    expect(t("en", "topbar.memory")).toBe("Memory");

    expect(pickLocalizedGreeting("zh-CN", 20, 0, "Hikaru")).toContain("，Hikaru");
    expect(pickLocalizedGreeting("ja", 20, 0, "Hikaru")).toContain("、Hikaru");
    expect(pickLocalizedGreeting("en", 20, 0, "Hikaru")).toContain(", Hikaru");

    expect(getOrbAccessoryCopy("ja", "astronaut").label).toBe("宇宙ヘルム");
    expect(getOrbAccessoryCopy("en", "astronaut").label).toBe("Space Helmet");
    expect(getLocalizedAutoReason("ja", true, 12)).toContain("金縁メガネ");
    expect(getLocalizedAutoReason("en", false, 23)).toContain("Star Nightcap");

    useLocale.getState().setLocale("ja");
    expect(useLocale.getState().locale).toBe("ja");
    useLocale.getState().setLocale("zh-CN");
    expect(useLocale.getState().locale).toBe("zh-CN");
  });
});
