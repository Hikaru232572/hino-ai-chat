import { createElement, createRef } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import BrowserTab, { dormantBrowser } from "../src/components/workbench/BrowserTab";
import WorkbenchPanel from "../src/components/workbench/WorkbenchPanel";
import ToolPermissionCard from "../src/components/chat/ToolPermissionCard";
import { useWorkbench } from "../src/state/workbench";
import type { BrowserViewState } from "../src/types";

vi.mock("../src/bridge", () => ({ bridge: {}, desktop: false }));
vi.mock("../src/state/workbench", async (original) => {
  const { useWorkbench: store } = await original<typeof import("../src/state/workbench")>();
  const useWorkbench = <T>(select: (state: ReturnType<typeof store.getState>) => T) => select(store.getState());
  return { useWorkbench: Object.assign(useWorkbench, store) };
});
vi.mock("../src/state/chat", () => ({
  useChat: () => ({
    current: "thread", currentBotId: "bot", pendingPermissions: {
      thread: { conversationId: "thread", botId: "bot", permission: {
        id: "approval", action: { kind: "browser_action", risk: "upload", url: "https://fixture.test/form",
          element: "Attach document", require_each_time: true },
      } },
    },
    permissionBusy: false,
  }),
}));
vi.mock("../src/components/common/LivingOrb", () => ({ default: () => null }));

const active: BrowserViewState = {
  ...dormantBrowser, control: "agent", activeTab: "page",
  tabs: [{ id: "page", url: "https://fixture.test", title: "Fixture page" }],
};

afterEach(() => {
  useWorkbench.setState({ open: false, tab: "artifacts", target: null });
});

it("adds a selectable BROWSER tab to the existing workbench tabs", () => {
  const render = () => renderToStaticMarkup(createElement(WorkbenchPanel, {
    conversationId: null, botId: "bot", isRunning: false, artifacts: [],
    messages: [], containerRef: createRef<HTMLDivElement>(), open: true, orbVisible: false,
  }));
  const markup = render();
  for (const name of ["PREVIEW", "FILES", "LOG", "BROWSER"]) expect(markup).toContain(">" + name + "<");
  useWorkbench.getState().setTab("browser");
  const selected = render();
  expect(selected).toMatch(/role="tab" aria-selected="true"[^>]*><span>BROWSER/);
  expect(selected).toContain("v2-browser-dormant");
});

it.each([
  ["zh-CN", "启动独立浏览器", "我来接管", "交还 Agent", "接管期间的输入不会传给模型"],
  ["ja", "独立ブラウザーを起動", "手動で操作", "エージェントに戻す", "手動操作中の入力はモデルに送信されません"],
  ["en", "Start isolated browser", "Take control", "Return control", "Your input during manual control stays out of the model context"],
] as const)("renders the three browser control states in %s", (locale, start, take, handback, privacy) => {
  const render = (view: BrowserViewState) => renderToStaticMarkup(createElement(BrowserTab, {
    view, locale, onView: vi.fn(),
  }));
  expect(render(dormantBrowser)).toContain(start);
  expect(render(active)).toContain(take);
  expect(render(active)).toMatch(/<input[^>]*readOnly=""/i);
  const manual = render({ ...active, control: "takeover", takeoverRisk: "authentication", takeoverReason: "Fixture approval" });
  expect(manual).toContain(handback);
  expect(manual).toContain(privacy);
  expect(manual).toContain("Fixture approval");
  expect(manual).not.toMatch(/<input[^>]*readonly=/i);
});

it("shows the page and element on the browser approval card without session remembering", () => {
  const markup = renderToStaticMarkup(createElement(ToolPermissionCard));
  expect(markup).toContain("https://fixture.test/form");
  expect(markup).toContain("Attach document");
  expect(markup).not.toContain('type="checkbox"');
});
