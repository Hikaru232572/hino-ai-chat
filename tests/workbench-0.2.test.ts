import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { version } from "../package.json";
import App from "../src/App";
import { bridge } from "../src/bridge";

vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...await importOriginal<typeof import("@tauri-apps/api/core")>(),
  invoke: vi.fn(),
  isTauri: () => true,
}));

beforeEach(() => vi.resetAllMocks());
afterEach(() => vi.unstubAllGlobals());

it("lists the current character's records using the BaiShou reply envelope", async () => {
  const reply = { records: [{ id: "memory-a", content: "白塔公交站", tags: ["出行"], createdAt: 1764547200000 }] };
  vi.mocked(invoke).mockResolvedValueOnce(reply);

  await expect(bridge.baishouMemoryList("bot-a")).resolves.toEqual(reply);
  expect(invoke).toHaveBeenCalledWith("memory_list", { botId: "bot-a" });
});

it("sends the search query and optional topK in Tauri's camelCase arguments", async () => {
  const reply = { keyword: [], vector: [], embeddingModel: "bge-small-zh" };
  vi.mocked(invoke).mockResolvedValue(reply);

  await expect(bridge.baishouMemorySearch("bot-a", "公交站", 5)).resolves.toEqual(reply);
  expect(invoke).toHaveBeenLastCalledWith("memory_search", { botId: "bot-a", query: "公交站", topK: 5 });
  await bridge.baishouMemorySearch("bot-a", "公交站");
  expect(invoke).toHaveBeenLastCalledWith("memory_search", { botId: "bot-a", query: "公交站" });
});

it("uses complete records for search hits, preferring keyword order and deduplicating by memory ID", async () => {
  const { matchBaiShouMemoryRecords } = await import("../src/components/BaiShouMemoryManager");
  const first = { id: "a", content: "白塔公交站", tags: ["出行"], createdAt: 1764547200000 };
  const second = { id: "b", content: "公交卡放在黑色袋子里" };
  const hit = { messageId: "embedding-a", sourceId: "a", sourceType: "memory", chunkText: "白塔", score: 2, source: "fts" as const };

  expect(matchBaiShouMemoryRecords([second, first], {
    keyword: [hit],
    vector: [
      { ...hit, source: "vector" },
      { ...hit, messageId: "b", sourceId: undefined, source: "vector" },
      { ...hit, sourceId: "missing", source: "vector" },
    ],
    embeddingModel: "bge-small-zh",
  })).toEqual([first, second]);
});

it("preserves both the stored and duplicate outcomes of adding a memory", async () => {
  const stored = { action: "stored", id: "memory-a", relativePath: "2026-12.jsonl", contentHash: "hash", preview: "白塔公交站" };
  const skipped = { action: "skipped", reason: "duplicate", highestSimilarity: 0.98 };
  vi.mocked(invoke).mockResolvedValueOnce(stored).mockResolvedValueOnce(skipped);

  await expect(bridge.baishouMemoryStore("bot-a", "白塔公交站", ["出行"])).resolves.toEqual(stored);
  expect(invoke).toHaveBeenLastCalledWith("memory_store", { botId: "bot-a", content: "白塔公交站", tags: ["出行"] });
  await expect(bridge.baishouMemoryStore("bot-a", "白塔公交站")).resolves.toEqual(skipped);
  expect(invoke).toHaveBeenLastCalledWith("memory_store", { botId: "bot-a", content: "白塔公交站" });
});

it("uses the record ID to delete and propagates structured host errors", async () => {
  const error = { code: "MEMORY_DISABLED", message: "BaiShou 记忆未启用。" };
  vi.mocked(invoke).mockRejectedValueOnce(error).mockResolvedValueOnce({ deleted: true, memoryId: "memory-a" });

  await expect(bridge.baishouMemoryDelete("bot-a", "memory-a")).rejects.toEqual(error);
  await expect(bridge.baishouMemoryDelete("bot-a", "memory-a")).resolves.toEqual({ deleted: true, memoryId: "memory-a" });
  expect(invoke).toHaveBeenLastCalledWith("memory_delete", { botId: "bot-a", memoryId: "memory-a" });
});

it("returns a native folder path or null on cancellation", async () => {
  vi.mocked(invoke).mockResolvedValueOnce("D:\\projects\\demo").mockResolvedValueOnce(null);

  await expect(bridge.chooseWorkspaceDirectory()).resolves.toBe("D:\\projects\\demo");
  await expect(bridge.chooseWorkspaceDirectory()).resolves.toBeNull();
  expect(invoke).toHaveBeenLastCalledWith("choose_workspace_directory");
});

function renderApp() {
  vi.stubGlobal("window", {
    matchMedia: () => ({ matches: false }),
    __TAURI_INTERNALS__: { metadata: { currentWindow: { label: "main" } } },
  });
  return renderToStaticMarkup(createElement(App));
}

it("renders the package version in the sidebar", () => {
  expect(renderApp()).toContain(`hino AI Chat <span>v${version}</span>`);
});

it("renders both memory shortcuts in the default build", () => {
  const html = renderApp();
  expect(html).toMatch(/class="memory-entry"[^>]*>.*?<span>记忆<\/span>/);
  expect(html).toMatch(/class="topbar-memory"[^>]*>.*?<span>记忆<\/span>/);
});
