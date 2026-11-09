import { create } from "zustand";
import { bridge } from "../bridge";
import type { ControlOperation, ControlResolution } from "../types";
// A UI hint only. Rust is the authority for interpretation and writes.
export const mightMemoryControl = (text: string) =>
  /^(请)?(记住|忘记|不要再记住|我刚才说错了|纠正之前的记忆|更新记忆)/u.test(
    text.trim(),
  );
let identity = 0;
export const useMemoryControls = create<{
  botId: string | null;
  items: ControlOperation[];
  busy: boolean;
  error: string;
  open: (bot: string) => Promise<void>;
  refresh: () => Promise<void>;
  resolve: (
    op: ControlOperation,
    resolution: ControlResolution,
  ) => Promise<boolean>;
}>((set, get) => ({
  botId: null,
  items: [],
  busy: false,
  error: "",
  open: async (bot) => {
    if (get().botId !== bot) {
      identity++;
      set({ botId: bot, items: [], busy: false, error: "" });
    }
    await get().refresh();
  },
  refresh: async () => {
    if (get().busy) return;
    const bot = get().botId,
      request = ++identity;
    if (!bot) return;
    try {
      const items = await bridge.listMemoryControls(bot);
      if (request === identity) set({ items, error: "" });
    } catch (e) {
      if (request === identity) set({ error: String(e) });
    }
  },
  resolve: async (op, resolution) => {
    const bot = get().botId;
    if (!bot || op.bot_id !== bot || get().busy) return false;
    const request = ++identity;
    set({ busy: true, error: "" });
    try {
      const item = await bridge.resolveMemoryControl(
        bot,
        op.operation_id,
        op.revision,
        resolution,
      );
      if (request !== identity || get().botId !== bot) return false;
      set({
        items: get().items.map((v) =>
          v.operation_id === item.operation_id ? item : v,
        ),
      });
      return true;
    } catch (e) {
      if (request === identity) {
        set({ error: String(e) });
        try {
          const items = await bridge.listMemoryControls(bot);
          if (request === identity) set({ items });
        } catch {
          /* Original error and candidates remain visible. */
        }
      }
      return false;
    } finally {
      if (request === identity) set({ busy: false });
    }
  },
}));
