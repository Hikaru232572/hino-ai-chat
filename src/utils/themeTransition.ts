import { flushSync } from "react-dom";

export type ThemeChoice = "light" | "dark" | "system";

function resolveTheme(choice: ThemeChoice): "light" | "dark" {
  if (choice === "light" || choice === "dark") return choice;
  if (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-color-scheme: dark)").matches
  ) {
    return "dark";
  }
  return "light";
}

function resolveOrigin(originEl?: HTMLElement | null): { x: number; y: number } {
  if (originEl) {
    const rect = originEl.getBoundingClientRect();
    if (rect.width > 0 || rect.height > 0) {
      return {
        x: Math.round(rect.left + rect.width / 2),
        y: Math.round(rect.top + rect.height / 2),
      };
    }
  }
  if (typeof document !== "undefined") {
    const btn = document.querySelector<HTMLElement>("[data-theme-toggle-origin]");
    if (btn) {
      const rect = btn.getBoundingClientRect();
      if (rect.width > 0 || rect.height > 0) {
        return {
          x: Math.round(rect.left + rect.width / 2),
          y: Math.round(rect.top + rect.height / 2),
        };
      }
    }
  }
  return {
    x: 112,
    y: typeof window !== "undefined" ? Math.max(40, window.innerHeight - 36) : 600,
  };
}

/**
 * Transitions theme with a soft-feathered GPU View Transition:
 * - Light -> Dark: ink-wash darkness blooms outward from the toggle button with a 280px feathered twilight blend edge.
 * - Dark -> Light: warm golden dawn rises from the distant horizon, wraps the entire interface with a feathered glowing blend, and converges into the toggle button.
 */
export function transitionTheme(
  nextChoice: ThemeChoice,
  applyChoice: (choice: ThemeChoice) => void,
  originEl?: HTMLElement | null,
) {
  if (typeof document === "undefined" || typeof window === "undefined") {
    applyChoice(nextChoice);
    return;
  }

  const currentActual =
    document.documentElement.dataset.theme === "dark" ? "dark" : "light";
  const nextActual = resolveTheme(nextChoice);

  const reducedMotion =
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  const doc = document as Document & {
    startViewTransition?: (cb: () => void) => { finished: Promise<void> };
  };

  if (
    currentActual === nextActual ||
    reducedMotion ||
    typeof doc.startViewTransition !== "function"
  ) {
    applyChoice(nextChoice);
    document.documentElement.dataset.theme = nextActual;
    return;
  }

  const direction = nextActual === "dark" ? "to-dark" : "to-light";
  const { x, y } = resolveOrigin(originEl);
  const farthestX = Math.max(x, window.innerWidth - x);
  const farthestY = Math.max(y, window.innerHeight - y);
  // Extra 300px ensures the wide feathered gradient clears the farthest corner completely
  const maxRadius = Math.hypot(farthestX, farthestY) + 300;

  const root = document.documentElement;
  const orbClear = !document.querySelector('[role="dialog"], [role="alertdialog"]');
  root.style.setProperty("--vt-x", `${x}px`);
  root.style.setProperty("--vt-y", `${y}px`);
  root.style.setProperty("--vt-max", `${Math.ceil(maxRadius)}px`);
  root.classList.remove("theme-to-dark", "theme-to-light", "theme-orb-live");
  root.classList.add("theme-transitioning", `theme-${direction}`);
  if (orbClear) root.classList.add("theme-orb-live");

  const vt = doc.startViewTransition(() => {
    flushSync(() => {
      applyChoice(nextChoice);
    });
    root.dataset.theme = nextActual;
  });

  void vt.finished.finally(() => {
    root.classList.remove(
      "theme-transitioning",
      "theme-to-dark",
      "theme-to-light",
      "theme-orb-live",
    );
  });
}
