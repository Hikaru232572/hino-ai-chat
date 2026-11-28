import { create } from "zustand";
import { bridge } from "../bridge";
import type { MemorySettingsStatus } from "../types";
let identity = 0;
export const useMemorySettings = create<{
  botId: string | null;
  value: MemorySettingsStatus | null;
  busy: boolean;
  error: string;
  open: (bot: string) => Promise<void>;
  close: () => void;
  refresh: () => Promise<void>;
  save: (model: string | null, enabled: boolean, confirmation?: string) => Promise<void>;
  retry: (job: string) => Promise<void>;
}>((set, get) => ({
  botId: null,
  value: null,
  busy: false,
  error: "",
  close: () => {
    identity++;
    set({ botId: null, value: null, busy: false, error: "" });
  },
  open: async (bot) => {
    identity++;
    set({ botId: bot, value: null, busy: false, error: "" });
    await get().refresh();
  },
  refresh: async () => {
    const bot = get().botId,
      request = identity;
    if (!bot || get().busy) return;
    try {
      const value = await bridge.memorySettings(bot);
      if (identity === request && get().botId === bot)
        set({ value, error: "" });
    } catch (e) {
      if (identity === request) set({ error: String(e) });
    }
  },
  save: async (model, enabled, confirmation) => {
    const bot = get().botId;
    if (!bot || get().busy) return;
    const request = ++identity;
    set({ busy: true, error: "" });
    try {
      const value = await bridge.configureMemory(bot, model, enabled, confirmation);
      if (identity === request) set({ value });
    } catch (e) {
      if (identity === request) set({ error: String(e) });
    } finally {
      if (identity === request) set({ busy: false });
    }
  },
  retry: async (job) => {
    const bot = get().botId;
    if (!bot || get().busy) return;
    const request = ++identity;
    set({ busy: true, error: "" });
    try {
      await bridge.retryMemoryJob(bot, job);
      if (identity === request) {
        set({ busy: false });
        await get().refresh();
      }
    } catch (e) {
      if (identity === request) set({ error: String(e) });
    } finally {
      if (identity === request) set({ busy: false });
    }
  },
}));
