import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import FilesTab from "../src/components/workbench/FilesTab";
import { WorkspaceUndoList } from "../src/components/workbench/WorkspaceUndoSection";
import type { AppLocale } from "../src/state/locale";
import type { WorkspaceUndoRecord } from "../src/types";

const record: WorkspaceUndoRecord = {
  id: "undo-1",
  runId: "run-1",
  conversationId: "thread",
  workspaceRoot: "fixture",
  mode: "git",
  gitHead: "fixture-head",
  status: "ready",
  createdAt: "",
  updatedAt: "",
  revertedAt: null,
  summary: {
    mode: "git",
    scopeNote: "Git fixture",
    files: [
      {
        relPath: "src/file.ts",
        changeKind: "modified",
        beforeHash: "before",
        afterHash: "after",
        preSnapshotFile: "file",
        revertable: true,
        note: null,
      },
    ],
    omittedCount: 0,
  },
};

function render(
  locale: AppLocale,
  records: WorkspaceUndoRecord[],
  isRunning = false,
) {
  return renderToStaticMarkup(
    createElement(WorkspaceUndoList, {
      locale,
      records,
      isRunning,
      revert: vi.fn(),
    }),
  );
}

describe("FILES workspace undo", () => {
  it("does not render a workspace undo card with no records", () => {
    expect(render("en", [])).toBe("");
    expect(
      renderToStaticMarkup(
        createElement(FilesTab, {
          conversationId: "thread",
          botId: "hino",
          messages: [],
        }),
      ),
    ).not.toContain("wb-undo");
  });

  it.each([
    [
      "zh-CN",
      "Git 全追踪",
      "包括 Shell 和脚本",
      "轻量快照（仅 Write/Edit，不含 Shell）",
    ],
    [
      "ja",
      "Git 全追跡",
      "Shell やスクリプトを含む",
      "軽量スナップショット（Write/Edit のみ、Shell は対象外）",
    ],
    [
      "en",
      "Git full tracking",
      "including Shell and scripts",
      "Lightweight snapshot (Write/Edit only, excludes Shell)",
    ],
  ] as const)(
    "labels both protection modes in %s",
    (locale, git, gitScope, snapshot) => {
      const html = render(locale, [
        record,
        {
          ...record,
          id: "undo-2",
          runId: "run-2",
          mode: "snapshot",
          gitHead: null,
          summary: { ...record.summary, mode: "snapshot" },
        },
      ]);
      expect(html).toContain(git);
      expect(html).toContain(gitScope);
      expect(html).toContain(snapshot);
      expect(html).toContain("src/file.ts");
    },
  );

  it("renders each conflicted path and reason inline and removes the undo action", () => {
    const html = render("en", [
      {
        ...record,
        status: "conflict",
        summary: {
          ...record.summary,
          conflicts: [
            { relPath: "src/file.ts", reason: "Modified after the task" },
            { relPath: "src/output.txt", reason: "Path already exists" },
          ],
        },
      },
    ]);
    expect(html).toContain('role="alert"');
    expect(html).toContain("src/file.ts");
    expect(html).toContain("Modified after the task");
    expect(html).toContain("src/output.txt");
    expect(html).toContain("Path already exists");
    expect(html).not.toContain("Undo task file changes");
  });

  it("disables undo while the current conversation is running", () => {
    expect(render("en", [record], true)).toMatch(
      /disabled="">Undo task file changes/,
    );
  });
});
