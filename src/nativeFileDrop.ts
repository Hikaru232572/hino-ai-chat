import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { desktop } from "./bridge";

export type FileDropTarget = "composer" | "plugins";

export function nativeDropTarget(
  position: { x: number; y: number },
  scale: number,
  hitTest: (x: number, y: number) => Element | null,
): FileDropTarget | undefined {
  const hit = hitTest(position.x / scale, position.y / scale);
  if (hit?.closest('[inert], [aria-hidden="true"]')) return undefined;
  const target = hit
    ?.closest("[data-native-file-drop]")
    ?.getAttribute("data-native-file-drop");
  if (target === "composer" || target === "plugins") return target;
  return undefined;
}

interface Route {
  enabled: () => boolean;
  setHover: (hover: boolean) => void;
  drop: (paths: string[]) => void;
}

const routes = new Map<FileDropTarget, Route>();
interface Subscription {
  stop?: () => void;
}
let subscription: Subscription | undefined;

function ensureListener() {
  if (subscription) return;
  const current: Subscription = {};
  subscription = current;
  void getCurrentWebview()
    .onDragDropEvent(({ payload }) => {
      if (current !== subscription) return;
      const target =
        payload.type === "leave"
          ? undefined
          : nativeDropTarget(
              payload.position,
              window.devicePixelRatio,
              (x, y) => document.elementFromPoint(x, y),
            );
      for (const [name, route] of routes) {
        route.setHover(
          name === target &&
            route.enabled() &&
            (payload.type === "enter" || payload.type === "over"),
        );
      }
      if (payload.type === "drop" && target) {
        const route = routes.get(target);
        if (route?.enabled()) route.drop(payload.paths);
      }
    })
    .then((stop) => {
      if (current === subscription) current.stop = stop;
      else stop();
    })
    .catch(() => {
      if (current === subscription) subscription = undefined;
    });
}

export function useNativeFileDrop(
  name: FileDropTarget,
  enabled: boolean,
  onDrop: (paths: string[]) => void,
) {
  const [hover, setHover] = useState(false);
  const latest = useRef({ enabled, onDrop });
  useLayoutEffect(() => {
    latest.current = { enabled, onDrop };
    if (!enabled) setHover(false);
  }, [enabled, onDrop]);
  useEffect(() => {
    if (!desktop) return;
    const route: Route = {
      enabled: () => latest.current.enabled,
      setHover,
      drop: (paths) => latest.current.onDrop(paths),
    };
    routes.set(name, route);
    ensureListener();
    return () => {
      if (routes.get(name) === route) routes.delete(name);
      if (!routes.size) {
        subscription?.stop?.();
        subscription = undefined;
      }
    };
  }, [name]);
  return enabled && hover;
}
