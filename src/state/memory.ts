import { create } from "zustand";
import { bridge } from "../bridge";
import type {
  MemoryCursor,
  MemoryItem,
  MemoryMutation,
  MemorySource,
} from "../types";

interface MemoryState {
  botId: string | null;
  epoch: number;
  writeEpoch: number;
  detailEpoch: number;
  query: string;
  items: MemoryItem[];
  next: MemoryCursor | null;
  loading: boolean;
  busy: boolean;
  error: string;
  indexPending: boolean;
  detail: {
    id: string;
    revision: number;
    sources: MemorySource[];
    loading: boolean;
  } | null;
  open: (bot: string) => Promise<void>;
  close: () => void;
  search: (query: string) => Promise<void>;
  more: () => Promise<void>;
  mutate: (command: MemoryMutation) => Promise<boolean>;
  sources: (item: MemoryItem) => Promise<void>;
}
export const useMemory = create<MemoryState>((set, get) => ({
  botId: null,
  epoch: 0,
  writeEpoch: 0,
  detailEpoch: 0,
  query: "",
  items: [],
  next: null,
  loading: false,
  busy: false,
  error: "",
  indexPending: false,
  detail: null,
  close: () =>
    set((v) => ({
      botId: null,
      epoch: v.epoch + 1,
      writeEpoch: v.writeEpoch + 1,
      detailEpoch: v.detailEpoch + 1,
      items: [],
      next: null,
      query: "",
      loading: false,
      busy: false,
      error: "",
      detail: null,
      indexPending: false,
    })),
  open: async (bot) => {
    get().close();
    set({ botId: bot });
    await get().search("");
  },
  search: async (query) => {
    const bot = get().botId;
    if (!bot) return;
    const epoch = get().epoch + 1;
    set((v) => ({
      epoch,
      query,
      items: [],
      next: null,
      loading: true,
      error: "",
      detail: null,
      detailEpoch: v.detailEpoch + 1,
    }));
    try {
      const page = await bridge.memories(bot, query, null);
      if (get().epoch === epoch && get().botId === bot)
        set({
          items: page.items,
          next: page.next,
          indexPending: page.index_pending,
        });
    } catch (e) {
      if (get().epoch === epoch) set({ error: String(e) });
    } finally {
      if (get().epoch === epoch) set({ loading: false });
    }
  },
  more: async () => {
    const { botId, epoch, next, query, loading, busy } = get();
    if (!botId || !next || loading || busy) return;
    set({ loading: true, error: "" });
    try {
      const page = await bridge.memories(botId, query, next);
      if (get().epoch === epoch && get().botId === botId)
        set((v) => ({
          items: [
            ...v.items,
            ...page.items.filter(
              (i) => !v.items.some((old) => old.id === i.id),
            ),
          ],
          next: page.next,
          indexPending: page.index_pending,
        }));
    } catch (e) {
      if (get().epoch === epoch) {
        set({
          error: `分页数据已变化或读取失败，请刷新：${String(e)}`,
          next: null,
        });
      }
    } finally {
      if (get().epoch === epoch) set({ loading: false });
    }
  },
  mutate: async (command) => {
    const { botId, busy } = get();
    if (!botId || busy) return false;
    const epoch = get().epoch + 1;
    const writeEpoch = get().writeEpoch + 1;
    set((v) => ({
      epoch,
      writeEpoch,
      busy: true,
      loading: false,
      error: "",
      next: null,
      detail: null,
      detailEpoch: v.detailEpoch + 1,
    }));
    try {
      await bridge.mutateMemory(botId, command);
      if (get().epoch !== epoch || get().botId !== botId) return false;
      const refreshEpoch = get().epoch + 1;
      await get().search(get().query);
      return (
        get().botId === botId &&
        get().epoch === refreshEpoch &&
        get().writeEpoch === writeEpoch
      );
    } catch (e) {
      if (get().epoch === epoch)
        set({ error: `操作未完成，请刷新后重试：${String(e)}` });
      return false;
    } finally {
      if (get().writeEpoch === writeEpoch && get().botId === botId)
        set({ busy: false });
    }
  },
  sources: async (item) => {
    const { botId, epoch } = get();
    if (!botId || item.bot_id !== botId) return;
    const detailEpoch = get().detailEpoch + 1;
    set({
      detailEpoch,
      detail: {
        id: item.id,
        revision: item.revision,
        sources: [],
        loading: true,
      },
      error: "",
    });
    try {
      const sources = await bridge.memorySources(botId, {
        id: item.id,
        revision: item.revision,
      });
      if (get().epoch === epoch && get().detailEpoch === detailEpoch)
        set({
          detail: {
            id: item.id,
            revision: item.revision,
            sources,
            loading: false,
          },
        });
    } catch (e) {
      if (get().epoch === epoch && get().detailEpoch === detailEpoch)
        set({ detail: null, error: String(e) });
    }
  },
}));
