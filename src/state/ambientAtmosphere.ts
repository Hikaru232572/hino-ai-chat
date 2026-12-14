import { create } from "zustand";

export type ComposerGlowMode = "amber" | "sunset" | "off";

const GLOW_STORAGE_KEY = "hino.composer.glow.v2";

function readInitialMode(): ComposerGlowMode {
  try {
    const raw =
      typeof localStorage !== "undefined"
        ? localStorage.getItem(GLOW_STORAGE_KEY)
        : null;
    if (raw === "amber" || raw === "sunset" || raw === "off") {
      return raw;
    }
  } catch {
    // ignore storage errors in restricted environments
  }
  return "amber";
}

function persistMode(mode: ComposerGlowMode): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(GLOW_STORAGE_KEY, mode);
    }
  } catch {
    // ignore storage errors
  }
}

interface AmbientAtmosphereStore {
  mode: ComposerGlowMode;
  setMode: (mode: ComposerGlowMode) => void;
}

export const useAmbientAtmosphere = create<AmbientAtmosphereStore>((set) => ({
  mode: readInitialMode(),
  setMode: (mode) => {
    persistMode(mode);
    set({ mode });
  },
}));
