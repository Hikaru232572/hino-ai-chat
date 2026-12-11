import { create } from "zustand";

const NAME_KEY = "hino.user.displayName";
const DEFAULT_NAME = "Hikaru";

function loadDisplayName(): string {
  if (typeof window === "undefined" || !window.localStorage) {
    return DEFAULT_NAME;
  }
  const saved = window.localStorage.getItem(NAME_KEY);
  return saved === null ? DEFAULT_NAME : saved;
}

interface ProfileState {
  displayName: string;
  setDisplayName: (name: string) => void;
}

export const useProfile = create<ProfileState>((set) => ({
  displayName: loadDisplayName(),
  setDisplayName: (name) => {
    const trimmed = name.slice(0, 40);
    if (typeof window !== "undefined" && window.localStorage) {
      try {
        window.localStorage.setItem(NAME_KEY, trimmed);
      } catch {
        /* ignore storage quota errors */
      }
    }
    set({ displayName: trimmed });
  },
}));
