import { useEffect, useId, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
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
        <Dialog.Overlay className="confirm-overlay" />
        <Dialog.Content className="confirm-dialog workspace-dialog">
          <Dialog.Title>本对话的执行目录</Dialog.Title>
          <Dialog.Description>
            Claude Code 在该目录启动，目录中的 CLAUDE.md、.claude 设置、Skills、
            Hooks 与 MCP 会随之生效。切换后本对话的 CLI 上下文会重新开始。
          </Dialog.Description>
          <div className="workspace-field">
            <label htmlFor={pathId}>绝对路径</label>
            <div className="workspace-path-row">
              <input
                id={pathId}
                value={path}
                disabled={busy}
                placeholder="例如 D:\projects\demo；留空恢复 Hino 默认"
                onChange={(e) => setPath(e.target.value)}
              />
              {desktop && (
                <button
                  type="button"
                  className="secondary-button"
                  disabled={busy}
                  onClick={() => void choose()}
                >
                  {choosing ? "正在选择…" : "选择文件夹…"}
                </button>
              )}
            </div>
          </div>
          <p className="workspace-current">
            {s.workspace ? `当前：${s.workspace}` : "当前：Hino 默认执行目录"}
          </p>
          {error && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
          <div>
            <button
              type="button"
              className="secondary-button"
              disabled={busy}
              onClick={() => void save(null)}
            >
              恢复默认
            </button>
            <button
              type="button"
              className="primary-button"
              disabled={busy}
              onClick={() => void save(path.trim() || null)}
            >
              保存
            </button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
