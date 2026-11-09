import { afterEach, expect, it, vi } from "vitest";
import { bridge } from "../src/bridge";
import { useHistory } from "../src/state/history";
import { useChat } from "../src/state/chat";
import type { HistoryRecall, HistoryIndexStatus } from "../src/types";
const status: HistoryIndexStatus = {
  active_generation: 1,
  building_generation: null,
  scan_cursor: 300,
  scan_high_water: 300,
  pending: 0,
  complete: true,
};
const recall: HistoryRecall = {
  items: [],
  complete: true,
  versions: { privacy_epoch: 0, data_revision: 0 },
};
const deferred = <T>() => {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { resolve, promise };
};
afterEach(() => {
  useHistory.getState().close();
  vi.restoreAllMocks();
});
it("late raw-history result cannot cross Bot scopes or reopen a closed panel", async () => {
  const late = deferred<HistoryRecall>();
  vi.spyOn(bridge, "historyStatus").mockResolvedValue(status);
  vi.spyOn(bridge, "history")
    .mockReturnValueOnce(late.promise)
    .mockResolvedValue(recall);
  await useHistory.getState().open("a");
  const first = useHistory
    .getState()
    .search({ text: "灯塔", from: null, to: null });
  await useHistory.getState().open("b");
  late.resolve({
    ...recall,
    items: [
      {
        message_id: "private-a",
        conversation_id: "old-a",
        role: "user",
        recorded_at: "2025-01-01T00:00:00Z",
        revision: 1,
        char_offset: 0,
        char_length: 2,
        text: "秘密",
      },
    ],
  });
  await first;
  expect(useHistory.getState().items).toEqual([]);
  expect(useHistory.getState().botId).toBe("b");
  useHistory.getState().close();
  expect(useHistory.getState().botId).toBeNull();
});
it("old index progress cannot replace a new Bot status", async () => {
  vi.spyOn(bridge, "historyStatus").mockResolvedValue(status);
  const old = deferred<HistoryIndexStatus>();
  vi.spyOn(bridge, "indexHistory").mockReturnValue(old.promise);
  await useHistory.getState().open("a");
  const building = useHistory.getState().build(true);
  await useHistory.getState().open("b");
  old.resolve({ ...status, complete: false, pending: 900 });
  await building;
  expect(useHistory.getState().status?.pending).toBe(0);
  expect(useHistory.getState().building).toBe(false);
});
it("conversation delete defaults to retained memories and explicitly forwards cleanup", async () => {
  const remove = vi.spyOn(bridge, "deleteConversation").mockResolvedValue();
  vi.spyOn(bridge, "bootstrap").mockRejectedValue(
    new Error("synthetic no refresh"),
  );
  useChat.setState({
    current: null,
    currentBotId: "hino",
    conversations: [],
    deletingConversations: [],
    pendingWrites: 0,
  });
  await useChat.getState().remove("old");
  expect(remove).toHaveBeenCalledWith("old", false);
  await useChat.getState().remove("old-with-cleanup", true);
  expect(remove).toHaveBeenCalledWith("old-with-cleanup", true);
});
