import { create } from "zustand";

export type AppLocale = "zh-CN" | "ja" | "en";

export interface LocaleOption {
  id: AppLocale;
  nativeLabel: string;
  subLabel: string;
  sampleGlyph: string;
}

export const LOCALE_OPTIONS: readonly LocaleOption[] = [
  {
    id: "zh-CN",
    nativeLabel: "简体中文",
    subLabel: "思源宋体 · 和纸衬线",
    sampleGlyph: "文",
  },
  {
    id: "ja",
    nativeLabel: "日本語",
    subLabel: "Noto Serif JP · 游明朝",
    sampleGlyph: "あ",
  },
  {
    id: "en",
    nativeLabel: "English",
    subLabel: "Georgia Editorial Serif",
    sampleGlyph: "Aa",
  },
] as const;

const STORAGE_KEY = "hino.locale.v1";

function isValidLocale(v: unknown): v is AppLocale {
  return v === "zh-CN" || v === "ja" || v === "en";
}

function readInitialLocale(): AppLocale {
  try {
    if (typeof localStorage !== "undefined") {
      const saved = localStorage.getItem(STORAGE_KEY);
      if (isValidLocale(saved)) return saved;
    }
  } catch {
    // ignore storage access errors
  }
  return "zh-CN";
}

export function applyDocumentLocale(locale: AppLocale): void {
  if (typeof document === "undefined") return;
  document.documentElement.lang = locale;
  document.documentElement.dataset.locale = locale;
}

interface LocaleStore {
  locale: AppLocale;
  setLocale: (locale: AppLocale) => void;
}

const initialLocale = readInitialLocale();
applyDocumentLocale(initialLocale);

export const useLocale = create<LocaleStore>((set) => ({
  locale: initialLocale,
  setLocale: (locale) => {
    set({ locale });
    applyDocumentLocale(locale);
    try {
      if (typeof localStorage !== "undefined") {
        localStorage.setItem(STORAGE_KEY, locale);
      }
    } catch {
      // ignore storage errors
    }
  },
}));
