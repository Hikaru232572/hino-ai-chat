import { beforeEach, expect, it, vi } from "vitest";
import { bridge } from "../src/bridge";
import { useMemorySettings } from "../src/state/memory-settings";
import type { MemorySettingsStatus } from "../src/types";
vi.mock("../src/bridge", () => ({
  bridge: {
    memorySettings: vi.fn(),
    configureMemory: vi.fn(),
    retryMemoryJob: vi.fn(),
  },
}));
const status = (bot: string): MemorySettingsStatus => ({
  bot_id: bot,
  enabled: false,
  model_entry_id: null,
  auto_from_seq: null,
  budget_day: "2026-10-26",
  budget: { attempts: 0, input_reserved: 0, output_reserved: 0 },
  jobs: [],
});
beforeEach(() => {
  vi.resetAllMocks();
  useMemorySettings.getState().close();
});
it("late settings and saves cannot replace a newly selected Bot", async () => {
  let resolve!: (v: MemorySettingsStatus) => void;
  vi.mocked(bridge.memorySettings)
    .mockImplementationOnce(
      () =>
        new Promise((r) => {
          resolve = r;
        }),
    )
    .mockResolvedValueOnce(status("b"));
  const old = useMemorySettings.getState().open("a");
  await useMemorySettings.getState().open("b");
  resolve(status("a"));
  await old;
  expect(useMemorySettings.getState().value?.bot_id).toBe("b");
  let saved!: (v: MemorySettingsStatus) => void;
  vi.mocked(bridge.configureMemory).mockImplementationOnce(
    () =>
      new Promise((r) => {
        saved = r;
      }),
  );
  const save = useMemorySettings.getState().save("organizer", true);
  vi.mocked(bridge.memorySettings).mockResolvedValueOnce(status("a"));
  await useMemorySettings.getState().open("a");
  saved({ ...status("b"), enabled: true });
  await save;
  expect(useMemorySettings.getState().value?.bot_id).toBe("a");
  expect(useMemorySettings.getState().busy).toBe(false);
});
it("settings preserve failures and retry refreshes the same Bot", async () => {
  const s = status("a");
  s.jobs = [
    {
      job_id: "j",
      conversation_id: "c",
      lane: "live",
      from_seq: 0,
      to_seq: 2,
      status: "paused",
      error_code: "auth",
      retry_count: 0,
      next_run: 0,
    },
  ];
  vi.mocked(bridge.memorySettings).mockResolvedValue(s);
  await useMemorySettings.getState().open("a");
  expect(useMemorySettings.getState().value?.jobs[0].error_code).toBe("auth");
  vi.mocked(bridge.retryMemoryJob).mockRejectedValueOnce(new Error("offline"));
  await useMemorySettings.getState().retry("j");
  expect(useMemorySettings.getState().error).toContain("offline");
  expect(useMemorySettings.getState().busy).toBe(false);
});
