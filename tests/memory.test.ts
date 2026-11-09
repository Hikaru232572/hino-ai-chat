import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { bridge } from "../src/bridge";
import { useMemory } from "../src/state/memory";
import type { MemoryItem, MemoryPage } from "../src/types";
function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}
const item = (id: string, bot_id = "a"): MemoryItem => ({
  id,
  bot_id,
  kind: "fact",
  content: id,
  status: "active",
  epistemic: "asserted",
  topic_key: null,
  revision: 1,
  manual_lock: true,
  created_at: "2026-10-26T00:00:00Z",
  updated_at: "2026-10-26T00:00:00Z",
  occurred_start: null,
  occurred_end: null,
  time_precision: "unknown",
  time_zone: null,
  valid_from: null,
  valid_to: null,
  origin: "manual",
  algorithm_version: "manual-v1",
});
function page(ids: string[], bot = "a", more = false): MemoryPage {
  return {
    items: ids.map((id) => item(id, bot)),
    versions: { privacy_epoch: 0, data_revision: 1 },
    index_pending: false,
    next: more
      ? {
          bot_id: bot,
          query_digest: "q",
          versions: { privacy_epoch: 0, data_revision: 1 },
          before: 10,
          index_revision: 1,
        }
      : null,
  };
}
beforeEach(() => useMemory.getState().close());
afterEach(() => vi.restoreAllMocks());
it("late old Bot search and errors cannot populate the new Bot panel", async () => {
  const a = deferred<MemoryPage>();
  vi.spyOn(bridge, "memories").mockImplementation((bot) =>
    bot === "a" ? a.promise : Promise.resolve(page(["B"], "b")),
  );
  const pending = useMemory.getState().open("a");
  await useMemory.getState().open("b");
  a.resolve(page(["private A"]));
  await pending;
  expect(useMemory.getState().items.map((i) => i.content)).toEqual(["B"]);
  expect(useMemory.getState().botId).toBe("b");
});
it("late pagination cannot overwrite a new search or resurrect a deleted row", async () => {
  const older = deferred<MemoryPage>();
  const list = vi
    .spyOn(bridge, "memories")
    .mockResolvedValue(page(["first"], "a", true));
  await useMemory.getState().open("a");
  list.mockReturnValueOnce(older.promise);
  const pending = useMemory.getState().more();
  list.mockResolvedValue(page(["fresh"]));
  await useMemory.getState().search("fresh");
  older.resolve(page(["deleted old"]));
  await pending;
  expect(useMemory.getState().items.map((i) => i.id)).toEqual(["fresh"]);
});
it("old mutation completion cannot reset query, list or busy state after switching Bots", async () => {
  vi.spyOn(bridge, "memories").mockImplementation((bot) =>
    Promise.resolve(page([bot], bot)),
  );
  await useMemory.getState().open("a");
  const done = deferred<any>();
  vi.spyOn(bridge, "mutateMemory").mockReturnValue(done.promise);
  const write = useMemory.getState().mutate({
    Delete: { operation_id: "delete", target: { id: "a", revision: 1 } },
  });
  await useMemory.getState().open("b");
  done.resolve({
    versions: { privacy_epoch: 1, data_revision: 2 },
    affected_ids: ["a"],
    operation_id: "delete",
    status: "applied",
  });
  await write;
  expect(useMemory.getState().botId).toBe("b");
  expect(useMemory.getState().items.map((i) => i.id)).toEqual(["b"]);
  expect(useMemory.getState().busy).toBe(false);
});
it("mutation invalidates an in-flight page and reloads the first page", async () => {
  const old = deferred<MemoryPage>();
  const list = vi
    .spyOn(bridge, "memories")
    .mockResolvedValue(page(["deleted"], "a", true));
  await useMemory.getState().open("a");
  list.mockReturnValueOnce(old.promise);
  const pending = useMemory.getState().more();
  vi.spyOn(bridge, "mutateMemory").mockResolvedValue({
    operation_id: "del",
    status: "applied",
    affected_ids: ["deleted"],
    versions: { privacy_epoch: 1, data_revision: 2 },
  });
  list.mockResolvedValue({
    ...page([]),
    versions: { privacy_epoch: 1, data_revision: 2 },
  });
  await useMemory.getState().mutate({
    Delete: { operation_id: "del", target: { id: "deleted", revision: 1 } },
  });
  old.resolve(page(["deleted"]));
  await pending;
  expect(useMemory.getState().items).toEqual([]);
  expect(useMemory.getState().next).toBeNull();
});
it("source detail is tied to Bot, item revision and latest selection", async () => {
  vi.spyOn(bridge, "memories").mockResolvedValue(page(["first", "second"]));
  await useMemory.getState().open("a");
  const old = deferred<any[]>();
  vi.spyOn(bridge, "memorySources")
    .mockReturnValueOnce(old.promise)
    .mockResolvedValue([]);
  const first = useMemory.getState().sources(item("first"));
  await useMemory.getState().sources(item("second"));
  old.resolve([{ source_ref: "private old" }]);
  await first;
  expect(useMemory.getState().detail?.id).toBe("second");
  expect(useMemory.getState().detail?.sources).toEqual([]);
});
it("closing invalidates pending reads and writes", async () => {
  const old = deferred<MemoryPage>();
  vi.spyOn(bridge, "memories").mockReturnValue(old.promise);
  const pending = useMemory.getState().open("a");
  useMemory.getState().close();
  old.resolve(page(["private"]));
  await pending;
  expect(useMemory.getState().botId).toBeNull();
  expect(useMemory.getState().items).toEqual([]);
});

it("search during a pending mutation releases busy without overwriting the newer query", async () => {
  vi.spyOn(bridge, "memories").mockResolvedValue(page(["first"]));
  await useMemory.getState().open("a");
  const write = deferred<any>();
  vi.spyOn(bridge, "mutateMemory").mockReturnValue(write.promise);
  const pending = useMemory
    .getState()
    .mutate({
      Delete: { operation_id: "d", target: { id: "first", revision: 1 } },
    });
  await useMemory.getState().search("new query");
  write.resolve({
    operation_id: "d",
    status: "applied",
    affected_ids: [],
    versions: { privacy_epoch: 1, data_revision: 2 },
  });
  expect(await pending).toBe(false);
  expect(useMemory.getState().query).toBe("new query");
  expect(useMemory.getState().busy).toBe(false);
});

it("a mutation refresh cannot report success to an old editor after a newer search", async () => {
  const list = vi.spyOn(bridge, "memories").mockResolvedValue(page(["first"]));
  await useMemory.getState().open("a");
  vi.spyOn(bridge, "mutateMemory").mockResolvedValue({
    operation_id: "d",
    status: "applied",
    affected_ids: [],
    versions: { privacy_epoch: 1, data_revision: 2 },
  });
  const oldRefresh = deferred<MemoryPage>();
  list.mockReturnValueOnce(oldRefresh.promise);
  const pending = useMemory
    .getState()
    .mutate({
      Delete: { operation_id: "d", target: { id: "first", revision: 1 } },
    });
  await Promise.resolve();
  expect(useMemory.getState().busy).toBe(true);
  list.mockResolvedValue(page(["fresh"]));
  await useMemory.getState().search("new query");
  oldRefresh.resolve(page(["old"]));
  expect(await pending).toBe(false);
  expect(useMemory.getState().items.map((i) => i.id)).toEqual(["fresh"]);
  expect(useMemory.getState().busy).toBe(false);
});
