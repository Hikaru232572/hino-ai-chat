import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, Minus, Square, X } from "lucide-react";
import { desktop } from "../bridge";
import { useChat } from "../state/chat";

const reportWindowError = (error: unknown) =>
  useChat.setState({ error: `窗口操作失败：${String(error)}` });

export default function WindowControls({ inline = false }: { inline?: boolean }) {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (!desktop) return;
    const appWindow = getCurrentWindow();
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const update = () => {
      void appWindow
        .isMaximized()
        .then((value) => {
          if (!disposed) setMaximized(value);
        })
        .catch(reportWindowError);
    };
    update();
    void appWindow
      .onResized(update)
      .then((off) => {
        if (disposed) off();
        else unlisten = off;
      })
      .catch(reportWindowError);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  if (!desktop) return null;
  const appWindow = getCurrentWindow();
  return (
    <div
      className={inline ? "v2-win-controls" : "window-controls"}
      role="group"
      aria-label="窗口控制"
    >
      <button
        type="button"
        className={inline ? "v2-win-btn" : "window-control"}
        aria-label="最小化窗口"
        title="最小化"
        onClick={() => void appWindow.minimize().catch(reportWindowError)}
      >
        <Minus size={14} aria-hidden="true" />
      </button>
      <button
        type="button"
        className={inline ? "v2-win-btn" : "window-control"}
        aria-label={maximized ? "还原窗口" : "最大化窗口"}
        title={maximized ? "还原" : "最大化"}
        onClick={() => void appWindow.toggleMaximize().catch(reportWindowError)}
      >
        {maximized ? (
          <Copy size={12} aria-hidden="true" />
        ) : (
          <Square size={12} aria-hidden="true" />
        )}
      </button>
      <button
        type="button"
        className={inline ? "v2-win-btn v2-win-close" : "window-control window-close"}
        aria-label="关闭窗口"
        title="关闭"
        onClick={() => void appWindow.close().catch(reportWindowError)}
      >
        <X size={15} aria-hidden="true" />
      </button>
    </div>
  );
}
