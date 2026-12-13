import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import AgentModelSettings from "../src/components/AgentModelSettings";
import { BotMemorySwitch } from "../src/components/BotEditor";
import DelegationPanel from "../src/components/chat/DelegationPanel";
import { t } from "../src/i18n/messages";
import { useLocale } from "../src/state/locale";
import type { DelegatedTaskEntry, MemoryCandidateEntry } from "../src/types";

vi.mock("../src/state/locale", async (load) => {
  const original = await load<typeof import("../src/state/locale")>();
  const hook = (select: (state: ReturnType<typeof useLocale.getState>) => unknown) =>
    select(original.useLocale.getState());
  return { ...original, useLocale: Object.assign(hook, original.useLocale) };
});

const task: DelegatedTaskEntry = {
  id: "task", parentConversationId: "parent", childConversationId: "child", childRunId: "run",
  title: "Tea project", status: "running", summaryText: "", error: null, workspace: null,
  agentModelId: null, createdAt: "", updatedAt: "", completedAt: null,
};
const candidate: MemoryCandidateEntry = {
  id: "fact", botId: "hino", sourceTaskId: task.id, sourceConversationId: "child",
  status: "pending", content: "Jasmine tea", sourceLabel: task.title,
  baishouMemoryId: null, createdAt: "", reviewedAt: null,
};

it.each(["zh-CN", "ja", "en"] as const)("renders task states and review actions in %s", (locale) => {
  const props = { locale, onOpen: vi.fn(), onReview: vi.fn() };
  expect(renderToStaticMarkup(createElement(DelegationPanel, {
    ...props, tasks: [], candidates: [],
  }))).toBe("");
  const statuses = ["queued", "running", "complete", "failed", "stopped"] as const;
  const html = renderToStaticMarkup(createElement(DelegationPanel, {
    ...props, tasks: statuses.map((status) => ({ ...task, id: status, status })),
    candidates: [candidate],
  }));
  for (const status of statuses) {
    expect(html).toContain(t(locale, ("core." + status) as "core.running"));
  }
  for (const key of ["core.approve", "core.dismiss", "core.openTask", "core.reviewHint"] as const)
    expect(html).toContain(t(locale, key));
  expect(html).toContain(candidate.content);
});

it("passes the selected sub-Bot memory mode through the switch", () => {
  const onChange = vi.fn();
  const props = { locale: "en" as const, enabled: false, onChange };
  const html = renderToStaticMarkup(createElement(BotMemorySwitch, props));
  expect(html).toContain('role="switch"');
  expect(html).not.toContain("checked");
  expect(renderToStaticMarkup(createElement(BotMemorySwitch, { ...props, enabled: true }))).toContain("checked");
  const input = BotMemorySwitch(props).props.children[0].props.children[0];
  input.props.onChange({ currentTarget: { checked: true } });
  input.props.onChange({ currentTarget: { checked: false } });
  expect(onChange.mock.calls).toEqual([["baishou"], ["session_only"]]);
});

it.each(["zh-CN", "ja", "en"] as const)("renders the independent companion selector in %s", (locale) => {
  const previous = useLocale.getState().locale;
  try {
    useLocale.setState({ locale });
    const html = renderToStaticMarkup(createElement(AgentModelSettings));
    expect(html).toContain(t(locale, "core.model"));
    expect(html).toContain(t(locale, "core.modelDefault"));
  } finally {
    useLocale.setState({ locale: previous });
  }
});
