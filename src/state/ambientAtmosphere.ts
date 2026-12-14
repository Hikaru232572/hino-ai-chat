import { create } from "zustand";

export type ComposerGlowMode = "amber" | "sunset" | "off";
export type CanvasTextureMode = "washi" | "grain" | "none";

const GLOW_STORAGE_KEY = "hino.composer.glow.v2";
const TEXTURE_STORAGE_KEY = "hino.canvas.texture.v2";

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

function readInitialTexture(): CanvasTextureMode {
  try {
    const raw =
      typeof localStorage !== "undefined"
        ? localStorage.getItem(TEXTURE_STORAGE_KEY)
        : null;
    if (raw === "washi" || raw === "grain" || raw === "none") {
      return raw;
    }
  } catch {
    // ignore storage errors in restricted environments
  }
  return "washi";
}

function persistKey(key: string, value: string): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(key, value);
    }
  } catch {
    // ignore storage errors
  }
}

interface AmbientAtmosphereStore {
  mode: ComposerGlowMode;
  setMode: (mode: ComposerGlowMode) => void;
  texture: CanvasTextureMode;
  setTexture: (texture: CanvasTextureMode) => void;
}

export const useAmbientAtmosphere = create<AmbientAtmosphereStore>((set) => ({
  mode: readInitialMode(),
  setMode: (mode) => {
    persistKey(GLOW_STORAGE_KEY, mode);
    set({ mode });
  },
  texture: readInitialTexture(),
  setTexture: (texture) => {
    persistKey(TEXTURE_STORAGE_KEY, texture);
    set({ texture });
  },
}));
