import { create } from "zustand";
import { bridge } from "../bridge";
import type {
  HistoryQuery,
  HistoryExcerpt,
  HistoryIndexStatus,
} from "../types";

interface HistoryState {
  botId: string | null;
  items: HistoryExcerpt[];
  status: HistoryIndexStatus | null;
  complete: boolean;
  loading: boolean;
  building: boolean;
  error: string;
  detail: { id: string; items: HistoryExcerpt[]; loading: boolean } | null;
  open: (bot: string) => Promise<void>;
  close: () => void;
  search: (query: HistoryQuery) => Promise<void>;
  build: (rebuild: boolean) => Promise<void>;
  refreshStatus: () => Promise<void>;
  neighbors: (anchor: HistoryExcerpt) => Promise<void>;
}
let navigation = 0,
  searches = 0,
  details = 0;
const empty = {
  items: [],
  status: null,
  complete: false,
  loading: false,
  building: false,
  error: "",
  detail: null,
};
export const useHistory = create<HistoryState>((set, get) => ({
  botId: null,
  ...empty,
  open: async (botId) => {
    navigation++;
    searches++;
    details++;
    set({ botId, ...empty });
    await get().refreshStatus();
  },
  close: () => {
    navigation++;
    searches++;
    details++;
    set({ botId: null, ...empty });
  },
  refreshStatus: async () => {
    const bot = get().botId,
      version = navigation;
    if (!bot) return;
    try {
      const status = await bridge.historyStatus(bot);
      if (version === navigation) set({ status });
    } catch (e) {
      if (version === navigation) set({ error: String(e) });
    }
  },
  search: async (query) => {
    const bot = get().botId,
      version = navigation,
      request = ++searches;
    if (!bot) return;
    details++;
    set({ loading: true, error: "", items: [], detail: null });
    try {
      const result = await bridge.history(bot, query);
      if (version === navigation && request === searches)
        set({ items: result.items, complete: result.complete });
    } catch (e) {
      if (version === navigation && request === searches)
        set({ error: String(e) });
    } finally {
      if (version === navigation && request === searches)
        set({ loading: false });
    }
  },
  build: async (rebuild) => {
    const bot = get().botId,
      version = navigation;
    if (!bot || get().building) return;
    set({ building: true, error: "" });
    try {
      do {
        const status = await bridge.indexHistory(bot, rebuild);
        rebuild = false;
        if (version !== navigation) return;
        set({ status });
        if (status.complete) break;
      } while (version === navigation);
    } catch (e) {
      if (version === navigation) set({ error: String(e) });
    } finally {
      if (version === navigation) set({ building: false });
    }
  },
  neighbors: async (anchor) => {
    const bot = get().botId,
      version = navigation,
      query = searches,
      request = ++details;
    if (!bot) return;
    set({ detail: { id: anchor.message_id, items: [], loading: true } });
    try {
      const items = await bridge.historyNeighbors(bot, anchor);
      if (version === navigation && query === searches && request === details)
        set({ detail: { id: anchor.message_id, items, loading: false } });
    } catch (e) {
      if (version === navigation && query === searches && request === details)
        set({ detail: null, error: String(e) });
    }
  },
}));
