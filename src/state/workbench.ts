import { create } from "zustand";
import type {
  Artifact,
  Attachment,
  AttachmentLocation,
  MessageBlock,
} from "../types";

export type WorkbenchTab = "artifacts" | "files" | "activity" | "browser";

export type WorkbenchTarget =
  | { kind: "artifact"; artifact: Artifact }
  | { kind: "workspaceFile"; conversationId: string; relPath: string; title: string }
  | { kind: "attachment"; attachment: Attachment; location: AttachmentLocation }
  | { kind: "block"; block: MessageBlock };

interface WorkbenchState {
  open: boolean;
  tab: WorkbenchTab;
  widthPct: number;
  orbVisible: boolean;
  target: WorkbenchTarget | null;
  artifactsVersion: number;
  setOpen: (open: boolean) => void;
  toggle: () => void;
  toggleOrb: () => void;
  setTab: (tab: WorkbenchTab) => void;
  setWidthPct: (pct: number) => void;
  openArtifact: (artifact: Artifact) => void;
  openWorkspaceFile: (
    conversationId: string,
    relPath: string,
    title: string,
  ) => void;
  openAttachment: (
    attachment: Attachment,
    location: AttachmentLocation,
  ) => void;
  openBlock: (block: MessageBlock) => void;
  clearTarget: () => void;
  bumpArtifacts: () => void;
}

const WIDTH_KEY = "hino.workbench.widthPct";
const ORB_KEY = "hino.workbench.orbVisible";

function loadWidth(): number {
  if (typeof window === "undefined" || !window.localStorage) return 44;
  const raw = Number(window.localStorage.getItem(WIDTH_KEY));
  return Number.isFinite(raw) && raw >= 28 && raw <= 65 ? raw : 44;
}

function loadOrbVisible(): boolean {
  if (typeof window === "undefined" || !window.localStorage) return true;
  const raw = window.localStorage.getItem(ORB_KEY);
  return raw === null ? true : raw !== "false";
}

export const useWorkbench = create<WorkbenchState>((set) => ({
  open: false,
  tab: "artifacts",
  widthPct: loadWidth(),
  orbVisible: loadOrbVisible(),
  target: null,
  artifactsVersion: 0,
  setOpen: (open) => set({ open }),
  toggle: () => set((s) => ({ open: !s.open })),
  toggleOrb: () =>
    set((s) => {
      const next = !s.orbVisible;
      if (typeof window !== "undefined" && window.localStorage) {
        try {
          window.localStorage.setItem(ORB_KEY, String(next));
        } catch {
          /* ignore storage quota errors */
        }
      }
      return { orbVisible: next };
    }),
  setTab: (tab) => set({ tab, open: true }),
  setWidthPct: (pct) => {
    const clamped = Math.max(28, Math.min(65, Math.round(pct)));
    if (typeof window !== "undefined" && window.localStorage) {
      try {
        window.localStorage.setItem(WIDTH_KEY, String(clamped));
      } catch {
        /* ignore storage quota errors */
      }
    }
    set({ widthPct: clamped });
  },
  openArtifact: (artifact) =>
    set({ open: true, tab: "artifacts", target: { kind: "artifact", artifact } }),
  openWorkspaceFile: (conversationId, relPath, title) =>
    set({
      open: true,
      tab: "files",
      target: { kind: "workspaceFile", conversationId, relPath, title },
    }),
  openAttachment: (attachment, location) =>
    set({
      open: true,
      tab: "files",
      target: { kind: "attachment", attachment, location },
    }),
  openBlock: (block) =>
    set({ open: true, tab: "activity", target: { kind: "block", block } }),
  clearTarget: () => set({ target: null }),
  bumpArtifacts: () => set((s) => ({ artifactsVersion: s.artifactsVersion + 1 })),
}));
