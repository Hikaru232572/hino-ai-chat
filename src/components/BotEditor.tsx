import { useEffect, useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { X, Trash2, ImagePlus } from "lucide-react";
import { bridge } from "../bridge";
import { pngDataUrl, prepareAvatar } from "../avatar";
import { useChat } from "../state/chat";
import type { AvatarChange, Bot } from "../types";
import BotAvatar from "./BotAvatar";

export default function BotEditor({
  open,
  bot,
  onClose,
}: {
  open: boolean;
  bot?: Bot;
  onClose: () => void;
}) {
  const [name, setName] = useState("");
  const [persona, setPersona] = useState("");
  const [avatar, setAvatar] = useState<AvatarChange>({ kind: "keep" });
  const [preview, setPreview] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [processing, setProcessing] = useState(false);
  const [confirmation, setConfirmation] = useState<{
    id: string;
    name: string;
    count: number;
  } | null>(null);
  const [deleteError, setDeleteError] = useState("");
  const file = useRef<HTMLInputElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const imageVersion = useRef(0);
  useEffect(() => {
    imageVersion.current++;
    if (open) {
      setName(bot?.name ?? "");
      setPersona(bot?.persona ?? "");
      setAvatar({ kind: "keep" });
      setPreview(null);
      setError("");
      setConfirmation(null);
      setDeleteError("");
      setBusy(false);
      setProcessing(false);
    }
  }, [open, bot?.id]);
  const choose = async (selected?: File) => {
    if (!selected) return;
    const version = ++imageVersion.current;
    setProcessing(true);
    setError("");
    try {
      const bytes = await prepareAvatar(selected);
      const url = await pngDataUrl(bytes);
      if (imageVersion.current === version) {
        setAvatar({ kind: "replace", bytes });
        setPreview(url);
      }
    } catch (e) {
      if (imageVersion.current === version) setError(String(e));
    } finally {
      if (imageVersion.current === version) setProcessing(false);
      if (file.current) file.current.value = "";
    }
  };
  const close = () => {
    if (!busy) {
      imageVersion.current++;
      onClose();
    }
  };
  const save = async () => {
    setBusy(true);
    setError("");
    const navigation = useChat.getState().navVersion;
    try {
      const saved = await useChat
        .getState()
        .saveBot({ id: bot?.id, name, persona, avatar });
      if (!bot && useChat.getState().navVersion === navigation)
        await useChat.getState().enterBot(saved.id);
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <Dialog.Root
        open={open}
        onOpenChange={(v) => {
          if (!v) close();
        }}
      >
        <Dialog.Portal>
          <Dialog.Overlay className="dialog-overlay" />
          <Dialog.Content className="bot-editor">
            <header className="settings-header">
              <div>
                <Dialog.Title>{bot ? "编辑人物" : "创建人物"}</Dialog.Title>
                <Dialog.Description>
                  人物设定用于下一轮请求，已有消息正文保持原样。
                </Dialog.Description>
              </div>
              <button
                type="button"
                className="icon-button"
                aria-label="关闭人物编辑"
                onClick={close}
                disabled={busy}
              >
                <X size={19} />
              </button>
            </header>
            <form
              className="bot-form"
              onSubmit={(e) => {
                e.preventDefault();
                void save();
              }}
            >
              <div className="avatar-field">
                {preview ? (
                  <span className="bot-avatar large">
                    <img src={preview} alt="新头像预览" />
                  </span>
                ) : (
                  <BotAvatar
                    bot={
                      avatar.kind === "remove"
                        ? {
                            id: "preview",
                            name,
                            persona,
                            hasAvatar: false,
                            updatedAt: "",
                          }
                        : (bot ?? {
                            id: "preview",
                            name,
                            persona,
                            hasAvatar: false,
                            updatedAt: "",
                          })
                    }
                    large
                  />
                )}
                <div>
                  <button
                    type="button"
                    className="secondary-button"
                    onClick={() => file.current?.click()}
                    disabled={busy || processing}
                  >
                    <ImagePlus size={15} />
                    {processing ? "处理图片…" : "选择本地头像"}
                  </button>
                  <p>PNG / JPEG / WebP，最大 5MiB，仅保存在本机。</p>
                  <button
                    type="button"
                    className="text-button"
                    disabled={busy || processing}
                    onClick={() => {
                      imageVersion.current++;
                      setAvatar({ kind: "remove" });
                      setPreview(null);
                    }}
                  >
                    使用默认头像
                  </button>
                </div>
                <input
                  ref={file}
                  type="file"
                  accept="image/png,image/jpeg,image/webp"
                  hidden
                  onChange={(e) => void choose(e.target.files?.[0])}
                />
              </div>
              <label>
                人物名称
                <input
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  required
                  maxLength={80}
                  disabled={busy}
                  placeholder="例如：小翩"
                />
              </label>
              <label>
                完整人格提示词
                <textarea
                  value={persona}
                  onChange={(e) => setPersona(e.target.value)}
                  rows={9}
                  disabled={busy}
                  placeholder="自由填写人物的身份、说话方式和设定…"
                />
              </label>
              {error && (
                <p role="alert" className="form-error">
                  {error}
                </p>
              )}
              <footer className="form-footer">
                {bot && (
                  <button
                    type="button"
                    className="text-button danger"
                    disabled={busy || processing}
                    onClick={async () => {
                      setError("");
                      try {
                        const count = await bridge.botConversationCount(bot.id);
                        setConfirmation({ id: bot.id, name: bot.name, count });
                        setDeleteError("");
                      } catch (e) {
                        setError(String(e));
                      }
                    }}
                  >
                    <Trash2 size={14} />
                    删除人物
                  </button>
                )}
                <button
                  type="button"
                  className="secondary-button"
                  disabled={busy}
                  onClick={close}
                >
                  取消
                </button>
                <button
                  className="primary-button"
                  disabled={busy || processing || !name.trim()}
                >
                  {busy ? "保存中…" : "保存人物"}
                </button>
              </footer>
            </form>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
      <Dialog.Root
        open={!!confirmation}
        onOpenChange={(v) => {
          if (!v && !busy) setConfirmation(null);
        }}
      >
        <Dialog.Portal>
          <Dialog.Overlay className="confirm-overlay" />
          <Dialog.Content
            className="confirm-dialog"
            role="alertdialog"
            onOpenAutoFocus={(e) => {
              e.preventDefault();
              cancel.current?.focus();
            }}
          >
            <Dialog.Title>删除人物「{confirmation?.name}」？</Dialog.Title>
            <Dialog.Description>
              人物资料、头像及其全部 {confirmation?.count}{" "}
              段对话将从本机删除，无法在应用内撤销。其他人物和 Hino 不受影响。
            </Dialog.Description>
            {deleteError && (
              <p className="form-error" role="alert">
                {deleteError}
              </p>
            )}
            <div>
              <button
                ref={cancel}
                className="secondary-button"
                disabled={busy}
                onClick={() => setConfirmation(null)}
              >
                取消
              </button>
              <button
                className="danger-button"
                disabled={busy}
                onClick={async () => {
                  if (!confirmation) return;
                  setBusy(true);
                  try {
                    await useChat
                      .getState()
                      .removeBot(confirmation.id, confirmation.count);
                    setConfirmation(null);
                    onClose();
                  } catch (e) {
                    setDeleteError(String(e));
                    try {
                      const count = await bridge.botConversationCount(
                        confirmation.id,
                      );
                      setConfirmation({ ...confirmation, count });
                    } catch {
                      /* keep failure visible */
                    }
                  } finally {
                    setBusy(false);
                  }
                }}
              >
                {busy ? "正在删除…" : "确认删除人物"}
              </button>
            </div>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
    </>
  );
}
