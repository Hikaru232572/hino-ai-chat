import { create } from "zustand";

export type OrbAccessoryId =
  | "none"
  | "crown"
  | "beret"
  | "glasses"
  | "halo"
  | "sprout"
  | "headphones"
  | "nightcap"
  | "catears"
  | "astronaut";

export type OrbAppearanceMode = "auto" | OrbAccessoryId;

export interface OrbAccessoryMeta {
  id: OrbAccessoryId;
  label: string;
  tagline: string;
}

export const ORB_ACCESSORIES: readonly OrbAccessoryMeta[] = [
  { id: "none", label: "素颜", tagline: "纯粹琥珀光球" },
  { id: "crown", label: "浮空小金冠", tagline: "总管家暖金仪式感" },
  { id: "beret", label: "文艺贝雷帽", tagline: "和纸画室斜扣软呢" },
  { id: "glasses", label: "金丝眼镜", tagline: "复古圆框追随眼神" },
  { id: "halo", label: "琉璃光环", tagline: "轻浮微光守护环" },
  { id: "sprout", label: "青瓷嫩芽", tagline: "治愈系双叶小萌芽" },
  { id: "headphones", label: "复古耳机", tagline: "暖银皮质松弛陪伴" },
  { id: "nightcap", label: "星月睡帽", tagline: "深夜绒帽与摇曳小星" },
  { id: "catears", label: "琉璃猫耳", tagline: "琥珀玻璃灵动猫耳" },
  { id: "astronaut", label: "宇航员头盔", tagline: "星际玻璃面罩探索者" },
] as const;

export const ORB_ACCESSORY_MAP: Record<OrbAccessoryId, OrbAccessoryMeta> =
  Object.fromEntries(
    ORB_ACCESSORIES.map((item) => [item.id, item]),
  ) as Record<OrbAccessoryId, OrbAccessoryMeta>;

const STORAGE_KEY = "hino.orb.appearance.v1";

interface PersistedOrbState {
  mode: OrbAppearanceMode;
  doubleClickCycle: boolean;
}

const VALID_MODES = new Set<string>([
  "auto",
  ...ORB_ACCESSORIES.map((item) => item.id),
]);

function readInitial(): PersistedOrbState {
  try {
    const raw =
      typeof localStorage !== "undefined"
        ? localStorage.getItem(STORAGE_KEY)
        : null;
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<PersistedOrbState>;
      const mode: OrbAppearanceMode =
        typeof parsed.mode === "string" && VALID_MODES.has(parsed.mode)
          ? (parsed.mode as OrbAppearanceMode)
          : "auto";
      const doubleClickCycle =
        typeof parsed.doubleClickCycle === "boolean"
          ? parsed.doubleClickCycle
          : true;
      return { mode, doubleClickCycle };
    }
  } catch {
    // ignore storage errors in restricted environments
  }
  return { mode: "auto", doubleClickCycle: true };
}

function persist(state: PersistedOrbState): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
    }
  } catch {
    // ignore storage errors
  }
}

/**
 * Resolves the active accessory for "auto" (智能随境) mode:
 * - Running / thinking -> 金丝眼镜 (focused work)
 * - Late night (23:00–05:59) -> 星月睡帽
 * - Morning (06:00–09:59) -> 青瓷嫩芽
 * - Daytime studio (10:00–16:59) -> 文艺贝雷帽
 * - Evening twilight (17:00–22:59) -> 琉璃光环
 */
export function resolveOrbAccessory(
  mode: OrbAppearanceMode,
  active: boolean,
  hour: number = new Date().getHours(),
): OrbAccessoryId {
  if (mode !== "auto") return mode;
  if (active) return "glasses";
  if (hour >= 23 || hour < 6) return "nightcap";
  if (hour >= 6 && hour < 10) return "sprout";
  if (hour >= 10 && hour < 17) return "beret";
  return "halo";
}

export function getAutoReasonLabel(
  active: boolean,
  hour: number = new Date().getHours(),
): string {
  if (active) return "工作中 · 金丝眼镜";
  if (hour >= 23 || hour < 6) return "深夜陪伴 · 星月睡帽";
  if (hour >= 6 && hour < 10) return "清晨时刻 · 青瓷嫩芽";
  if (hour >= 10 && hour < 17) return "午后画室 · 文艺贝雷帽";
  return "暮色微光 · 琉璃光环";
}

interface OrbAppearanceStore {
  mode: OrbAppearanceMode;
  doubleClickCycle: boolean;
  setMode: (mode: OrbAppearanceMode) => void;
  setDoubleClickCycle: (enabled: boolean) => void;
  cycleNext: (active: boolean) => OrbAccessoryId;
}

const initial = readInitial();

export const useOrbAppearance = create<OrbAppearanceStore>((set, get) => ({
  mode: initial.mode,
  doubleClickCycle: initial.doubleClickCycle,

  setMode: (mode) => {
    set({ mode });
    persist({ mode, doubleClickCycle: get().doubleClickCycle });
  },

  setDoubleClickCycle: (doubleClickCycle) => {
    set({ doubleClickCycle });
    persist({ mode: get().mode, doubleClickCycle });
  },

  cycleNext: (active) => {
    const currentResolved = resolveOrbAccessory(get().mode, active);
    const idx = ORB_ACCESSORIES.findIndex((a) => a.id === currentResolved);
    const next = ORB_ACCESSORIES[(idx + 1) % ORB_ACCESSORIES.length].id;
    set({ mode: next });
    persist({ mode: next, doubleClickCycle: get().doubleClickCycle });
    return next;
  },
}));
