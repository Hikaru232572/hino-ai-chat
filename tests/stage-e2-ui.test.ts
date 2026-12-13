import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { AutomationCard } from "../src/components/AutomationSettings";
import ArtifactViewer from "../src/components/workbench/ArtifactViewer";
import { SideChatView } from "../src/components/workbench/SideChatPanel";
import { WorkspaceDiffView, WorkspaceUndoList } from "../src/components/workbench/WorkspaceUndoSection";
import { t, type MessageKey } from "../src/i18n/messages";
import { useLocale } from "../src/state/locale";
import type { WorkbenchTarget } from "../src/state/workbench";
import type { BotAutomation, WorkspaceFileDiff, WorkspaceUndoRecord } from "../src/types";

vi.mock("../src/state/locale", async (load) => {
  const original = await load<typeof import("../src/state/locale")>();
  const hook = (selector: (s: ReturnType<typeof useLocale.getState>) => unknown) =>
    selector(original.useLocale.getState());
  return { ...original, useLocale: Object.assign(hook, original.useLocale) };
});

const cases = ["zh-CN", "ja", "en"] as const;
it.each(cases)("renders both Side Chat anchors and the streaming stop action in %s", (locale) => {
  const previous = useLocale.getState().locale;
  useLocale.setState({ locale });
  try {
    const targets: WorkbenchTarget[] = [
      { kind: "workspaceFile", conversationId: "thread", relPath: "a.txt", title: "A" },
      { kind: "block", block: {
        id: "block", messageId: "message", seq: 0, kind: "tool_call", status: "complete",
        payload: { toolName: "Read" }, createdAt: "", updatedAt: "",
      } },
    ];
    for (const target of targets) {
      const html = renderToStaticMarkup(createElement(ArtifactViewer, { target }));
      expect(html).toContain(t(locale, "side.open"));
    }
    const html = renderToStaticMarkup(createElement(SideChatView, {
      locale, title: "fixture", question: "", messages: [{ role: "assistant", content: "Partial" }],
      running: true, error: "", onQuestion: vi.fn(), onAsk: vi.fn(), onStop: vi.fn(), onClear: vi.fn(), onClose: vi.fn(),
    }));
    expect(html).toContain(t(locale, "side.badge"));
    expect(html).toContain(t(locale, "side.stop"));
    expect(html).toContain(t(locale, "side.streaming"));
    expect(html).toContain("Partial");
  } finally {
    useLocale.setState({ locale: previous });
  }
});

it.each(cases)("renders automation schedules, status and actions in %s", (locale) => {
  const stamp = "2026-12-13T09:00:00Z";
  const entries = [
    ["once", stamp, "running"], ["interval", "15", "complete"], ["daily", "16:45", "failed"],
  ] as const;
  for (const [kind, value, status] of entries) {
    const entry: BotAutomation = {
      id: kind, botId: "hino", name: "Scheduled work", prompt: "fixture", scheduleKind: kind,
      scheduleValue: value, enabled: true, nextRunAt: stamp, lastRunAt: stamp, lastStatus: status,
      lastError: null, lastConversationId: "run-thread", createdAt: stamp, updatedAt: stamp,
    };
    const html = renderToStaticMarkup(createElement(AutomationCard, {
      entry, locale, botName: "Hino", runs: [], pending: false, confirm: true,
      onEdit: vi.fn(), onToggle: vi.fn(), onRun: vi.fn(), onOpen: vi.fn(),
      onDelete: vi.fn(), onCancelDelete: vi.fn(), onHistory: vi.fn(),
    }));
    for (const key of ["auto." + kind, "auto." + status, "auto.runNow", "auto.openRun", "auto.runs", "auto.confirmDelete"])
      expect(html).toContain(t(locale, key as MessageKey));
  }
});

it.each(cases)("renders multi-version diff history and file confirmation in %s", (locale) => {
  const diff: WorkspaceFileDiff = {
    runId: "run", relPath: "fixture.txt", changeKind: "modified", reverted: false,
    isBinary: false, truncated: false, currentMatchesAfter: true, addedLines: 1, removedLines: 1,
    lines: [
      { kind: "remove", oldLine: 1, newLine: null, text: "old text" },
      { kind: "add", oldLine: null, newLine: 1, text: "new text" },
    ],
  };
  const html = renderToStaticMarkup(createElement(WorkspaceDiffView, {
    locale, diff, disabled: false, canRevert: true, confirming: true,
    onConfirm: vi.fn(), onRevert: vi.fn(), onCancel: vi.fn(),
  }));
  for (const item of ['data-kind="remove"', 'data-kind="add"', "old text", "new text", t(locale, "diff.confirmAction")])
    expect(html).toContain(item);

  const records: WorkspaceUndoRecord[] = Array.from({ length: 31 }, (_, index) => ({
    id: "undo-" + index, runId: "run-" + index, status: "ready", mode: "git", workspaceRoot: "fixture",
    conversationId: "parent", createdAt: "2026-12-13T09:00:00Z", updatedAt: "", gitHead: null, revertedAt: null,
    summary: { mode: "git", scopeNote: "", omittedCount: 0, files: [{
      relPath: "fixture-" + index + ".txt", changeKind: "modified", beforeHash: "pre", afterHash: "post",
      preSnapshotFile: "pre", postSnapshotFile: "post", note: null, revertable: true,
    }] },
  }));
  const list = renderToStaticMarkup(createElement(WorkspaceUndoList, {
    locale, records, isRunning: false, revert: vi.fn(), revertFile: vi.fn(), readDiff: vi.fn(),
  }));
  expect(list).toContain(t(locale, "diff.view"));
  expect(list).toContain(t(locale, "diff.more"));
  expect(list).toContain("fixture-29.txt");
  expect(list).not.toContain("fixture-30.txt");
});
