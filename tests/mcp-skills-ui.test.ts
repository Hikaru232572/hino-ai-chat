import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import McpSettings from "../src/components/McpSettings";
import SkillsSettings from "../src/components/SkillsSettings";
import type { AppLocale } from "../src/state/locale";
import type { McpServer, SkillPreview } from "../src/types";

const ui = vi.hoisted(() => ({
  cursor: 0,
  locale: "en" as AppLocale,
  state: new Map<number, unknown>(),
}));

vi.mock("../src/bridge", () => ({ desktop: true, bridge: {} }));
vi.mock("../src/state/locale", () => ({
  useLocale: (select: (state: { locale: AppLocale }) => unknown) => select({ locale: ui.locale }),
}));
vi.mock("react", async (importOriginal) => {
  const react = await importOriginal<typeof import("react")>();
  return {
    ...react,
    useState: (initial: unknown) => {
      const index = ui.cursor++;
      return react.useState(ui.state.has(index) ? ui.state.get(index) : initial);
    },
  };
});

const server: McpServer = {
  id: "test-id", slug: "fixture", name: "Fixture", transport: "stdio",
  enabled: true, command: "mock-node.exe", args: ["mock.mjs", "--fixture"],
  cwd: "D:\\mock", url: "", envKeys: ["SERVICE_TOKEN"], headerKeys: [],
  toolPolicies: { echo: "ask" },
  cachedTools: [{ name: "echo", description: "Example echo tool" }],
  lastStatus: "ok", lastError: null, lastTestedAt: null,
};
const skill: SkillPreview = {
  id: "demo", name: "Demo", description: "", enabled: false, conflict: false,
  source: "D:\\scratch\\demo", sourcePath: "D:\\scratch\\demo", fileCount: 2,
  byteSize: 80, updatedAt: "", reviewToken: "test-token",
  markdown: "# Demo\n\nFull body <review>\n\nLast line.",
  files: ["SKILL.md", "references/detail.txt"],
};

beforeEach(() => {
  ui.cursor = 0;
  ui.locale = "en";
  ui.state.clear();
});

describe("Stage C settings", () => {
  it.each([
    ["zh-CN", "启动命令", "参数列表", "工作目录", "已加密保存", "允许", "询问", "禁止"],
    ["ja", "起動コマンド", "引数一覧", "作業ディレクトリ", "暗号化して保存済み", "許可", "確認", "拒否"],
    ["en", "Launch command", "Arguments", "Working directory", "Encrypted", "Allow", "Ask", "Deny"],
  ] as const)("renders stdio details, saved secret keys and policies in %s", (locale, ...labels) => {
    ui.locale = locale;
    ui.state.set(0, [server]);
    ui.state.set(1, { ...server, setEnv: { PENDING_KEY: "synthetic-unrendered-value" } });
    ui.state.set(2, JSON.stringify(server.args));
    ui.state.set(6, false);
    const html = renderToStaticMarkup(createElement(McpSettings));
    for (const label of labels) expect(html).toContain(label);
    for (const value of [server.command, server.cwd, ...server.args, "SERVICE_TOKEN", "Example echo tool"]) {
      expect(html).toContain(value);
    }
    expect(html).not.toContain("synthetic-unrendered-value");
    expect(html).toContain('value="ask" selected=""');
  });

  it("renders install confirmation only alongside the source path, complete markdown and file list", () => {
    ui.state.set(1, true);
    ui.state.set(2, skill.sourcePath);
    ui.state.set(6, false);
    const before = renderToStaticMarkup(createElement(SkillsSettings));
    expect(before).not.toContain("Confirm install and enable");
    ui.cursor = 0;
    ui.state.set(3, { preview: skill, mode: "install" });
    const reviewed = renderToStaticMarkup(createElement(SkillsSettings));
    expect(reviewed).toContain(skill.sourcePath);
    expect(reviewed).toContain("references/detail.txt");
    expect(reviewed).toContain("# Demo\n\nFull body &lt;review&gt;\n\nLast line.");
    expect(reviewed).toMatch(/<button(?![^>]* disabled)[^>]*>Confirm install and enable<\/button>/);
  });
});
