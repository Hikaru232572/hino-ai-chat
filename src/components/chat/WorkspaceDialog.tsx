import { useEffect, useId, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { FolderOpen, RotateCcw, X } from "lucide-react";
import { bridge, desktop } from "../../bridge";
import { useChat } from "../../state/chat";

export default function WorkspaceDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const s = useChat();
  const pathId = useId();
  const [path, setPath] = useState("");
  const [choosing, setChoosing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const currentActive = s.current
    ? (s.activeRuns[s.current] ??
      (s.active?.conversationId === s.current ? s.active : null))
    : s.active;
  const busy =
    !!currentActive || s.workspaceBusy || saving || choosing || !s.current;

  useEffect(() => {
    if (!open) return;
    setPath(useChat.getState().workspace ?? "");
    setError(null);
  }, [open, s.current]);

  const choose = async () => {
    if (busy) return;
    setChoosing(true);
    setError(null);
    try {
      const selected = await bridge.chooseWorkspaceDirectory();
      if (selected !== null && useChat.getState().current === s.current)
        setPath(selected);
    } catch (failure) {
      setError(
        `无法打开文件夹选择窗口。 ${failure instanceof Error ? failure.message : String(failure)}`,
      );
    } finally {
      setChoosing(false);
    }
  };

  const save = async (value: string | null) => {
    setSaving(true);
    setError(null);
    try {
      if (await s.setWorkspace(value)) onOpenChange(false);
      else setError(useChat.getState().error ?? "执行目录保存失败。");
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!choosing) onOpenChange(next);
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="v2-dialog-overlay" />
        <Dialog.Content className="v2-modal-card v2-ws-modal">
          <header className="v2-settings-header">
            <div className="v2-settings-heading">
              <span className="mono-label v2-settings-eyebrow">
                EXECUTION DIRECTORY
              </span>
              <Dialog.Title className="v2-settings-title">
                本对话的工作目录
              </Dialog.Title>
              <Dialog.Description className="v2-settings-desc">
                Claude Code 将在该目录下运行，目录内的 CLAUDE.md、Skills 与 MCP 会自动生效。
              </Dialog.Description>
            </div>
            <Dialog.Close className="v2-modal-close" aria-label="关闭">
              <X size={16} />
            </Dialog.Close>
          </header>

          <div className="v2-modal-body">
            <div className="v2-field">
              <label htmlFor={pathId}>本地文件夹路径</label>
              <div className="v2-ws-input-row">
                <input
                  id={pathId}
                  className="v2-mono-input"
                  value={path}
                  disabled={busy}
                  placeholder="例如 D:\projects\demo；留空恢复默认"
                  onChange={(e) => setPath(e.target.value)}
                />
                {desktop && (
                  <button
                    type="button"
                    className="v2-btn-ghost"
                    disabled={busy}
                    onClick={() => void choose()}
                  >
                    <FolderOpen size={13.5} />
                    <span>{choosing ? "选择中…" : "浏览…"}</span>
                  </button>
                )}
              </div>
            </div>

            <div className="v2-model-status-strip">
              <span className="v2-status-beacon is-on" />
              <span className="v2-mono-input">
                {s.workspace ? s.workspace : "Hino 默认执行目录"}
              </span>
            </div>

            {error && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}

            <footer className="v2-form-footer">
              <button
                type="button"
                className="v2-btn-ghost"
                disabled={busy}
                onClick={() => void save(null)}
              >
                <RotateCcw size={13} />
                <span>恢复默认</span>
              </button>
              <button
                type="button"
                className="v2-pill-cta"
                disabled={busy}
                onClick={() => void save(path.trim() || null)}
              >
                {saving ? "应用中…" : "应用目录"}
              </button>
            </footer>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
