import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import ContextNotice from "../src/components/ContextNotice";
import MagpieSettings from "../src/components/MagpieSettings";
import UpdateSettings from "../src/components/UpdateSettings";
import ComposerUsageWidgets, {
  formatCompactTokens,
  formatExactTokens,
  summarizeUsage,
} from "../src/components/chat/ComposerUsageWidgets";
import MessageItem from "../src/components/chat/MessageItem";
import PlanBar from "../src/components/chat/PlanBar";
import Topbar from "../src/components/layout/Topbar";
import Sidebar, { buildProjectGroups } from "../src/components/layout/Sidebar";
import LivingOrb from "../src/components/common/LivingOrb";
import { useAmbientAtmosphere } from "../src/state/ambientAtmosphere";
import CommandPalette from "../src/components/layout/CommandPalette";
import WorkbenchPanel from "../src/components/workbench/WorkbenchPanel";
import {
  getLocalizedAutoReason,
  getOrbAccessoryCopy,
  pickLocalizedGreeting,
  t,
} from "../src/i18n/messages";
import { useChat } from "../src/state/chat";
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

  it("renders V2 WorkbenchPanel tabs PREVIEW/FILES/LOG/BROWSER", () => {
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
    expect(html).toContain("BROWSER");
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

  it("renders user messages as right-aligned bubble cards and assistant replies on the left", () => {
    const userMsg: Message = {
      id: "m-user-1",
      conversationId: "c-1",
      turnId: "t-1",
      role: "user",
      content: "你好",
      modelLabel: "",
      status: "done",
      error: null,
      createdAt: "2026-12-13T00:00:00Z",
    };
    const assistantMsg: Message = {
      id: "m-assistant-1",
      conversationId: "c-1",
      turnId: "t-1",
      role: "assistant",
      content: "你好呀！我在呢",
      modelLabel: "DeepSeek",
      status: "done",
      error: null,
      createdAt: "2026-12-13T00:00:01Z",
    };
    const commonProps = {
      currentBot: { id: "hino", name: "Hino", persona: "", hasAvatar: false, updatedAt: "" },
      currentBotId: "hino",
      addAttachmentsEnabled: true,
      copied: false,
      modeSwitchBusy: false,
      canRetryTurn: false,
      mediaJobs: [],
      onRefreshMedia: vi.fn(),
      onPreviewAttachment: vi.fn(),
      onOpenAttachment: vi.fn(),
      onReferenceAttachment: vi.fn(),
      onCopy: vi.fn(),
      onRetryTurn: vi.fn(),
    };

    const userHtml = renderToStaticMarkup(
      createElement(MessageItem, { ...commonProps, message: userMsg }),
    );
    expect(userHtml).toContain("v2-message-user");
    expect(userHtml).toContain("v2-user-card");
    expect(userHtml).not.toContain("v2-user-headline");

    const assistantHtml = renderToStaticMarkup(
      createElement(MessageItem, { ...commonProps, message: assistantMsg }),
    );
    expect(assistantHtml).toContain("v2-message-assistant");
    expect(assistantHtml).toContain("v2-assistant-body");
    expect(assistantHtml).toContain("DeepSeek");
  });

  it("omits workspace selector from Topbar and omits routine ContextNotice summary", () => {
    const topbarHtml = renderToStaticMarkup(
      createElement(Topbar, {
        collapsed: false,
        openButtonRef: { current: null },
        bots: [{ id: "hino", name: "Hino", persona: "", hasAvatar: false, updatedAt: "" }],
        currentBot: { id: "hino", name: "Hino", persona: "", hasAvatar: false, updatedAt: "" },
        currentBotId: "hino",
        deletingBots: [],
        sessionKind: "agent_task",
        onToggleSidebar: vi.fn(),
        onSelectBot: vi.fn(),
        onEditBot: vi.fn(),
        onCreateBot: vi.fn(),
        onOpenPalette: vi.fn(),
        onOpenMemory: vi.fn(),
      }),
    );
    expect(topbarHtml).not.toContain("v2-workspace-chip");
    expect(topbarHtml).not.toContain("默认目录");

    const prevChat = useChat.getState();
    try {
      useChat.setState({
        current: "c-notice",
        contextNotices: {
          "c-notice": {
            mode: "claudeCode",
            windowTokens: 200000,
            windowSource: "known",
            softLimit: 180000,
            estimatedInput: 120,
            inputLimit: 8192,
            historyTurns: 1,
            memoryCount: 0,
            excerptCount: 0,
            omittedTurns: 0,
            filteredTurns: 0,
            reasons: [],
          },
        },
        contextIssues: {},
      });
      const noticeHtml = renderToStaticMarkup(
        createElement(ContextNotice, { onSettings: vi.fn(), onPersona: vi.fn() }),
      );
      expect(noticeHtml).toBe("");
    } finally {
      useChat.setState(prevChat, true);
    }
  });

  it("groups only agent_task conversations into Codex-style project folders and keeps Hino personal out of projects", () => {
    const groups = buildProjectGroups(
      ["D:\\work\\hino-ai-chat-main", "D:\\work\\TRAV"],
      [
        {
          id: "c-hino",
          botId: "hino",
          sessionKind: "hino_personal",
          title: "和 Hino 的日常聊天",
          modelEntryId: null,
          updatedAt: "2026-12-13T00:00:00Z",
        },
        {
          id: "c-bot",
          botId: "bot-1",
          sessionKind: "bot_personal",
          title: "子专员的对话",
          modelEntryId: null,
          updatedAt: "2026-12-13T00:00:00Z",
        },
        {
          id: "c-task-1",
          botId: "hino",
          sessionKind: "agent_task",
          workspace: "d:\\work\\hino-ai-chat-main\\",
          title: "实施阶段 E.1",
          modelEntryId: null,
          updatedAt: "2026-12-13T00:00:01Z",
        },
        {
          id: "c-task-2",
          botId: "hino",
          sessionKind: "agent_task",
          workspace: null,
          title: "临时任务",
          modelEntryId: null,
          updatedAt: "2026-12-13T00:00:02Z",
        },
      ],
      "默认目录",
    );

    expect(groups.map((g) => g.label)).toEqual([
      "hino-ai-chat-main",
      "TRAV",
      "默认目录",
    ]);
    expect(groups[0].tasks.map((task) => task.id)).toEqual(["c-task-1"]);
    expect(groups[1].tasks).toEqual([]);
    expect(groups[2].tasks.map((task) => task.id)).toEqual(["c-task-2"]);

    const html = renderToStaticMarkup(
      createElement(Sidebar, {
        collapsed: false,
        closeButtonRef: { current: null },
        bots: [
          { id: "hino", name: "Hino", persona: "", hasAvatar: false, updatedAt: "" },
          { id: "bot-1", name: "前端专员", persona: "", hasAvatar: false, workspace: "D:\\work\\TRAV", updatedAt: "" },
        ],
        currentBotId: "bot-1",
        sessionKind: "bot_personal",
        deletingBots: [],
        conversations: [],
        allConversations: [
          {
            id: "c-hino",
            botId: "hino",
            sessionKind: "hino_personal",
            title: "和 Hino 的日常聊天",
            modelEntryId: null,
            updatedAt: "2026-12-13T00:00:00Z",
          },
          {
            id: "c-bot",
            botId: "bot-1",
            sessionKind: "bot_personal",
            title: "子专员的对话",
            modelEntryId: null,
            updatedAt: "2026-12-13T00:00:00Z",
          },
          {
            id: "c-task-1",
            botId: "hino",
            sessionKind: "agent_task",
            workspace: "D:\\work\\hino-ai-chat-main",
            title: "实施阶段 E.1",
            modelEntryId: null,
            updatedAt: "2026-12-13T00:00:01Z",
          },
        ],
        projectFolders: ["D:\\work\\hino-ai-chat-main"],
        currentConversationId: "c-bot",
        activeConversationIds: [],
        pendingPermissionConversationIds: [],
        hasActiveAgentModel: true,
        actualTheme: "light",
        onSelectBot: vi.fn(),
        onEditBot: vi.fn(),
        onCreateBot: vi.fn(),
        onNewChat: vi.fn(),
        onNewBotChat: vi.fn(),
        onAddProjectFolder: vi.fn(),
        onRemoveProjectFolder: vi.fn(),
        onOpenSearch: vi.fn(),
        onOpenMemory: vi.fn(),
        onOpenConversation: vi.fn(),
        onRequestDelete: vi.fn(),
        onOpenSettings: vi.fn(),
        onToggleTheme: vi.fn(),
      }),
    );

    expect(html).not.toContain("和 Hino 的日常聊天");
    expect(html).toContain("子专员的对话");
    expect(html).toContain("hino-ai-chat-main");
    expect(html).toContain("实施阶段 E.1");
  });

  it("summarizes token/cache/context telemetry and renders compact icon widgets", () => {
    const summary = summarizeUsage({
      inputTokens: 2718,
      cacheReadTokens: 77056,
      cacheCreationTokens: 0,
      outputTokens: 889,
      contextUsed: 27700,
      contextWindow: 1_000_000,
      systemTokens: 1900,
      toolTokens: 17400,
      messageTokens: 2100,
    });
    expect(summary.totalTokens).toBe(80663);
    expect(summary.cacheHitPct).toBe(97);
    expect(summary.contextPct).toBe(3);
    expect(formatExactTokens(80663)).toBe("80,663 tok");
    expect(formatCompactTokens(27700)).toBe("27.7K");
    expect(formatCompactTokens(1_000_000)).toBe("1M");

    const widgetHtml = renderToStaticMarkup(
      createElement(ComposerUsageWidgets, {
        locale: "zh-CN",
        visible: true,
        usage: {
          inputTokens: 2718,
          cacheReadTokens: 77056,
          cacheCreationTokens: 0,
          outputTokens: 889,
          contextUsed: 27700,
          contextWindow: 1_000_000,
          systemTokens: 1900,
          toolTokens: 17400,
          messageTokens: 2100,
        },
      }),
    );
    expect(widgetHtml).toContain("v2-usage-widgets");
    expect(widgetHtml).toContain("v2-ctx-ring");
    expect(widgetHtml).toContain("Token 用量");
    expect(widgetHtml).toContain("上下文用量");
  });

  it("renders redesigned V2 Magpie settings with one-click local scan CTA", () => {
    const html = renderToStaticMarkup(createElement(MagpieSettings));
    expect(html).toContain("v2-magpie-settings");
    expect(html).toContain("v2-magpie-status-card");
    expect(html).toContain("一键扫描本机");
    expect(html).toContain("Base URL");
    expect(html).toContain("网关 Key");
    expect(html).not.toContain("magpie-card");
  });

  it("switches composer warm rim glow modes cleanly", () => {
    useAmbientAtmosphere.getState().setMode("amber");
    expect(useAmbientAtmosphere.getState().mode).toBe("amber");
    useAmbientAtmosphere.getState().setMode("sunset");
    expect(useAmbientAtmosphere.getState().mode).toBe("sunset");
    useAmbientAtmosphere.getState().setMode("off");
    expect(useAmbientAtmosphere.getState().mode).toBe("off");
    useAmbientAtmosphere.getState().setMode("amber");
  });

  it("renders UpdateSettings for SDK override/rollback and GitHub Releases update states", () => {
    const html = renderToStaticMarkup(
      createElement(UpdateSettings, {
        initialSdkStatus: {
          bundledVersion: "0.3.317",
          activeVersion: "0.3.320",
          activeSource: "override",
          installedOverrides: ["0.3.320"],
          latestVersion: "0.3.325",
          hasUpdate: true,
          lastCheckedAt: "2026-12-14T08:00:00Z",
          lastFallbackReason: null,
        },
        initialAppConfig: {
          githubRepo: "hikaru/hino-ai-chat",
          mirrorPrefix: "",
          autoCheckOnStart: true,
        },
        initialAppCheck: {
          state: "updateAvailable",
          currentVersion: "0.4.0",
          latestVersion: "0.5.0",
          releaseName: "Hino V2.1",
          releaseNotes: "Polish and updater support",
          publishedAt: "2026-12-20T00:00:00Z",
          releaseUrl: "https://github.com/hikaru/hino-ai-chat/releases/tag/v0.5.0",
          assetName: "hino AI Chat_0.5.0_x64-setup.exe",
          assetUrl: "https://github.com/hikaru/hino-ai-chat/releases/download/v0.5.0/setup.exe",
          assetSize: 380 * 1024 * 1024,
          sha256: null,
          checkedAt: "2026-12-20T01:00:00Z",
        },
      }),
    );
    expect(html).toContain("版本与更新中心");
    expect(html).toContain("已热更新");
    expect(html).toContain("下载体检并更新");
    expect(html).toContain("恢复出厂稳定版");
    expect(html).toContain("发现新版本");
    expect(html).toContain("下载并无损升级");
    expect(html).toContain("hikaru/hino-ai-chat");
  });
});
