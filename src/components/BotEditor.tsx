import { useEffect, useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { FolderOpen, ImagePlus, Trash2, X } from "lucide-react";
import { pngDataUrl, prepareAvatar } from "../avatar";
import { bridge, desktop } from "../bridge";
import { useChat } from "../state/chat";
import type { AvatarChange, Bot } from "../types";
import BotAvatar from "./BotAvatar";
import { t } from "../i18n/messages";
import { useLocale } from "../state/locale";
import type { AppLocale } from "../state/locale";

export function BotMemorySwitch({
  locale, enabled, disabled, onChange,
}: {
  locale: AppLocale;
  enabled: boolean;
  disabled?: boolean;
  onChange: (mode: NonNullable<Bot["memoryMode"]>) => void;
}) {
  return (
    <label className="v2-field v2-bot-memory">
      <span>
        <input type="checkbox" role="switch" checked={enabled} disabled={disabled}
          onChange={(event) => onChange(event.currentTarget.checked ? "baishou" : "session_only")} />
        {t(locale, "core.botMemory")}
      </span>
      {enabled && <small className="v2-field-hint">{t(locale, "core.botMemoryHint")}</small>}
    </label>
  );
}

export default function BotEditor({
  open,
  bot,
  onClose,
}: {
  open: boolean;
  bot?: Bot;
  onClose: () => void;
}) {
  const locale = useLocale((state) => state.locale);
  const [memoryMode, setMemoryMode] = useState<NonNullable<Bot["memoryMode"]>>("session_only");
  const [name, setName] = useState("");
  const [persona, setPersona] = useState("");
  const [workspace, setWorkspace] = useState("");
  const [choosingWorkspace, setChoosingWorkspace] = useState(false);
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
      setMemoryMode(bot?.memoryMode ?? "session_only");
      setName(bot?.name ?? "");
      setPersona(bot?.persona ?? "");
      setWorkspace(bot?.workspace ?? "");
      setChoosingWorkspace(false);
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
    if (!busy && !choosingWorkspace) {
      imageVersion.current++;
      onClose();
    }
  };

  const browseWorkspace = async () => {
    if (busy || choosingWorkspace) return;
    setChoosingWorkspace(true);
    setError("");
    try {
      const selected = await bridge.chooseWorkspaceDirectory();
      if (selected !== null) setWorkspace(selected);
    } catch (e) {
      setError(String(e));
    } finally {
      setChoosingWorkspace(false);
    }
  };

  const save = async () => {
    setBusy(true);
    setError("");
    const navigation = useChat.getState().navVersion;
    try {
      const saved = await useChat
        .getState()
        .saveBot({ id: bot?.id, name, persona, avatar, memoryMode });
      const trimmedWorkspace = workspace.trim() || null;
      const previousWorkspace = bot?.workspace ?? null;
      if (trimmedWorkspace !== previousWorkspace) {
        await useChat.getState().setBotWorkspace(saved.id, trimmedWorkspace);
      }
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
          <Dialog.Overlay className="v2-dialog-overlay" />
          <Dialog.Content className="v2-modal-card v2-bot-modal">
            <div className="v2-settings-glow" aria-hidden="true" />
            <header className="v2-settings-header">
              <div className="v2-settings-heading">
                <span className="mono-label v2-settings-eyebrow">
                  PERSONA // BOT
                </span>
                <Dialog.Title className="v2-settings-title">
                  {bot ? "编辑人物设定" : "创建专属子专员"}
                </Dialog.Title>
                <Dialog.Description className="v2-settings-desc">
                  人格设定自下一轮对话生效，历史消息保持原样。
                </Dialog.Description>
              </div>
              <button
                type="button"
                className="v2-modal-close"
                aria-label="关闭人物编辑"
                onClick={close}
                disabled={busy}
              >
                <X size={16} />
              </button>
            </header>

            <form
              className="v2-modal-body"
              onSubmit={(e) => {
                e.preventDefault();
                void save();
              }}
            >
              <div className="v2-bot-avatar-card">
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
                <div className="v2-bot-avatar-controls">
                  <div className="v2-bot-avatar-btns">
                    <button
                      type="button"
                      className="v2-btn-ghost"
                      onClick={() => file.current?.click()}
                      disabled={busy || processing}
                    >
                      <ImagePlus size={13.5} />
                      <span>{processing ? "处理中…" : "上传头像"}</span>
                    </button>
                    <button
                      type="button"
                      className="v2-btn-ghost"
                      disabled={busy || processing}
                      onClick={() => {
                        imageVersion.current++;
                        setAvatar({ kind: "remove" });
                        setPreview(null);
                      }}
                    >
                      默认头像
                    </button>
                  </div>
                  <small className="v2-field-hint">
                    PNG / JPEG / WebP，最大 5MiB，仅保存在本机。
                  </small>
                </div>
                <input
                  ref={file}
                  type="file"
                  accept="image/png,image/jpeg,image/webp"
                  hidden
                  onChange={(e) => void choose(e.target.files?.[0])}
                />
              </div>

              <label className="v2-field">
                <span>人物名称</span>
                <input
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  required
                  maxLength={80}
                  disabled={busy}
                  placeholder="例如：代码审查员 / 写作搭档"
                />
              </label>

              <label className="v2-field">
                <span>人格与工作说明</span>
                <textarea
                  value={persona}
                  onChange={(e) => setPersona(e.target.value)}
                  rows={7}
                  disabled={busy}
                  placeholder="自由描述 TA 的专长、语气、边界与协作方式…"
                />
              </label>

              {bot?.id !== "hino" && (
                <>
                  <div className="v2-field">
                    <span>{t(locale, "bot.workspaceLabel")}</span>
                    <div className="v2-ws-input-row">
                      <input
                        className="v2-mono-input"
                        value={workspace}
                        onChange={(e) => setWorkspace(e.target.value)}
                        disabled={busy || choosingWorkspace}
                        placeholder={t(locale, "bot.workspacePlaceholder")}
                      />
                      {desktop && (
                        <button
                          type="button"
                          className="v2-btn-ghost"
                          disabled={busy || choosingWorkspace}
                          onClick={() => void browseWorkspace()}
                        >
                          <FolderOpen size={13.5} />
                          <span>{t(locale, "bot.workspaceBrowse")}</span>
                        </button>
                      )}
                      {workspace.trim() && (
                        <button
                          type="button"
                          className="v2-btn-ghost"
                          disabled={busy || choosingWorkspace}
                          onClick={() => setWorkspace("")}
                        >
                          {t(locale, "bot.workspaceClear")}
                        </button>
                      )}
                    </div>
                    <small className="v2-field-hint">
                      {t(locale, "bot.workspaceHint")}
                    </small>
                  </div>

                  <BotMemorySwitch locale={locale} enabled={memoryMode === "baishou"}
                    disabled={busy} onChange={setMemoryMode} />
                </>
              )}

              {error && (
                <p role="alert" className="form-error">
                  {error}
                </p>
              )}

              <footer className="v2-form-footer">
                <div>
                  {bot && (
                    <button
                      type="button"
                      className="v2-btn-danger"
                      disabled={busy || processing}
                      onClick={async () => {
                        setError("");
                        try {
                          const count = await bridge.botConversationCount(
                            bot.id,
                          );
                          setConfirmation({ id: bot.id, name: bot.name, count });
                          setDeleteError("");
                        } catch (e) {
                          setError(String(e));
                        }
                      }}
                    >
                      <Trash2 size={13.5} />
                      <span>删除人物</span>
                    </button>
                  )}
                </div>
                <div className="v2-form-footer-left">
                  <button
                    type="button"
                    className="v2-btn-ghost"
                    disabled={busy}
                    onClick={close}
                  >
                    取消
                  </button>
                  <button
                    type="submit"
                    className="v2-pill-cta"
                    disabled={busy || processing || !name.trim()}
                  >
                    {busy ? "保存中…" : "保存人物"}
                  </button>
                </div>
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
          <Dialog.Overlay className="v2-dialog-overlay" />
          <Dialog.Content
            className="v2-modal-card v2-confirm-modal"
            role="alertdialog"
            onOpenAutoFocus={(e) => {
              e.preventDefault();
              cancel.current?.focus();
            }}
          >
            <Dialog.Title className="v2-settings-title">
              删除人物「{confirmation?.name}」？
            </Dialog.Title>
            <Dialog.Description className="v2-pane-sub">
              人物资料、头像及其全部 {confirmation?.count}{" "}
              段对话将从本机删除，无法在应用内撤销。其他人物与 Hino 不受影响。
            </Dialog.Description>
            {deleteError && (
              <p className="form-error" role="alert">
                {deleteError}
              </p>
            )}
            <div className="v2-form-footer">
              <span />
              <div className="v2-form-footer-left">
                <button
                  ref={cancel}
                  type="button"
                  className="v2-btn-ghost"
                  disabled={busy}
                  onClick={() => setConfirmation(null)}
                >
                  取消
                </button>
                <button
                  type="button"
                  className="v2-pill-cta v2-pill-danger"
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
                  {busy ? "正在删除…" : "确认删除"}
                </button>
              </div>
            </div>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
    </>
  );
}
