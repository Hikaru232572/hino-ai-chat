import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type MouseEvent,
  type ReactNode,
} from "react";
import * as Dialog from "@radix-ui/react-dialog";
import {
  AlertCircle,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  FileImage,
  FileSpreadsheet,
  FileText,
  Link2,
  RefreshCw,
  X,
} from "lucide-react";
import { bridge } from "../bridge";
import type {
  Attachment,
  AttachmentLocation,
  AttachmentPreview,
} from "../types";
import type { DraftAttachment } from "../state/attachments";

export interface PreviewSelection {
  attachment: Attachment;
  location: AttachmentLocation;
  trigger: HTMLButtonElement;
}

export function attachmentImageSource(preview: AttachmentPreview) {
  if (
    preview.kind !== "image" ||
    !["image/png", "image/jpeg", "image/webp"].includes(preview.mime)
  )
    return undefined;
  return `data:${preview.mime};base64,${preview.base64}`;
}

export function clipboardImages(
  data: Pick<DataTransfer, "files" | "items" | "getData">,
) {
  const files = Array.from(data.files).filter((file) =>
    file.type.startsWith("image/"),
  );
  const images = files.length
    ? files
    : Array.from(data.items).flatMap((item) => {
        if (item.kind !== "file" || !item.type.startsWith("image/")) return [];
        const file = item.getAsFile();
        return file ? [file] : [];
      });
  return {
    images,
    keepText: !!(data.getData("text/plain") || data.getData("text/html")),
  };
}

function attachmentDetails(attachment: Attachment) {
  const ext = /\.([^.]+)$/.exec(attachment.name)?.[1].toUpperCase();
  const size =
    attachment.byteSize < 1024
      ? `${attachment.byteSize} B`
      : attachment.byteSize < 1024 * 1024
        ? `${(attachment.byteSize / 1024).toFixed(1)} KB`
        : `${(attachment.byteSize / (1024 * 1024)).toFixed(1)} MB`;
  return `${ext || "文件"} · ${size}`;
}

function Thumbnail({
  attachment,
  location,
}: {
  attachment: Attachment;
  location: AttachmentLocation;
}) {
  const ref = useRef<HTMLSpanElement>(null);
  const [src, setSrc] = useState<string>();
  const { attachmentId, botId, conversationId, draftId } = location;
  const image = attachment.mediaType.startsWith("image/");
  useEffect(() => {
    const node = ref.current;
    if (!node || !image) return;
    let generation = 0;
    let visible = false;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting === visible) return;
        visible = entry.isIntersecting;
        const request = ++generation;
        if (!visible) {
          setSrc(undefined);
          return;
        }
        void bridge
          .previewAttachment({ attachmentId, botId, conversationId, draftId })
          .then((preview) => {
            if (generation === request) setSrc(attachmentImageSource(preview));
          })
          .catch(() => {});
      },
      { rootMargin: "96px" },
    );
    observer.observe(node);
    return () => {
      generation++;
      observer.disconnect();
    };
  }, [attachmentId, botId, conversationId, draftId, image]);
  const Icon = image
    ? FileImage
    : /\.(xlsx|csv)$/i.test(attachment.name)
      ? FileSpreadsheet
      : FileText;
  return (
    <span className="attachment-thumbnail" ref={ref} aria-hidden="true">
      {src ? (
        <img
          src={src}
          alt=""
          draggable={false}
          onError={() => setSrc(undefined)}
        />
      ) : (
        <Icon size={17} />
      )}
    </span>
  );
}

export function AttachmentCard({
  attachment,
  location,
  children,
  onPreview,
  reference,
}: {
  attachment: Attachment;
  location: AttachmentLocation;
  children: ReactNode;
  onPreview: (selection: PreviewSelection) => void;
  reference?: boolean;
}) {
  return (
    <li className="attachment-card">
      <button
        type="button"
        className="attachment-card-main"
        title={attachment.name}
        aria-label={`预览${attachment.name}`}
        onClick={(event) =>
          onPreview({ attachment, location, trigger: event.currentTarget })
        }
      >
        <Thumbnail attachment={attachment} location={location} />
        <span className="attachment-card-label">
          <span className="attachment-name">{attachment.name}</span>
          <span className="attachment-meta">
            {reference && "已引用 · "}
            {attachmentDetails(attachment)}
          </span>
        </span>
      </button>
      <div className="attachment-card-actions">{children}</div>
    </li>
  );
}

export function AttachmentAction({
  label,
  onClick,
  disabled,
  children,
}: {
  label: string;
  onClick: (event: MouseEvent<HTMLButtonElement>) => void;
  disabled?: boolean;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      className="attachment-action"
      title={label}
      aria-label={label}
      onClick={onClick}
      disabled={disabled}
    >
      {children}
    </button>
  );
}

export function PendingAttachmentCard({
  item,
  onRemove,
  onRetry,
}: {
  item: Exclude<DraftAttachment, { state: "ready" }>;
  onRemove: () => void;
  onRetry: () => void;
}) {
  return (
    <li className="attachment-card">
      <div className="attachment-card-main" title={item.name}>
        <span className="attachment-thumbnail" aria-hidden="true">
          {item.state === "failed" ? (
            <AlertCircle size={17} />
          ) : (
            <FileText size={17} />
          )}
        </span>
        <span className="attachment-card-label">
          <span className="attachment-name">{item.name}</span>
          {item.state === "failed" ? (
            <span
              className="attachment-meta attachment-error"
              title={item.error}
              role="status"
            >
              {item.error}
            </span>
          ) : (
            <span className="attachment-meta" role="status">
              正在导入…
            </span>
          )}
        </span>
      </div>
      <div className="attachment-card-actions">
        {item.state === "failed" && (
          <AttachmentAction label={`重试导入${item.name}`} onClick={onRetry}>
            <RefreshCw size={14} />
          </AttachmentAction>
        )}
        <AttachmentAction label={`移除${item.name}`} onClick={onRemove}>
          <X size={15} />
        </AttachmentAction>
      </div>
    </li>
  );
}

export function HistoryAttachmentActions({
  name,
  onReference,
  onOpen,
  disabled,
}: {
  name: string;
  onReference: () => void;
  onOpen: () => void;
  disabled: boolean;
}) {
  return (
    <>
      <AttachmentAction
        label={`引用到输入框 · ${name}`}
        onClick={onReference}
        disabled={disabled}
      >
        <Link2 size={15} />
      </AttachmentAction>
      <AttachmentAction label={`打开本地副本 · ${name}`} onClick={onOpen}>
        <ExternalLink size={14} />
      </AttachmentAction>
    </>
  );
}

export function AttachmentPreviewDialog({
  selection,
  onClose,
}: {
  selection: PreviewSelection;
  onClose: () => void;
}) {
  const { attachment, location, trigger } = selection;
  const { attachmentId, botId, conversationId, draftId } = location;
  const [page, setPage] = useState(1);
  const [pageInput, setPageInput] = useState("1");
  const [pageCount, setPageCount] = useState<number>();
  const [sheet, setSheet] = useState<string>();
  const [sheets, setSheets] = useState<string[]>([]);
  const [result, setResult] = useState<AttachmentPreview>();
  const [previewError, setPreviewError] = useState("");
  const [openError, setOpenError] = useState("");
  const [opening, setOpening] = useState(false);
  const [reload, setReload] = useState(0);
  const content = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let alive = true;
    setResult(undefined);
    setPreviewError("");
    void bridge
      .previewAttachment(
        { attachmentId, botId, conversationId, draftId },
        page,
        sheet,
      )
      .then((preview) => {
        if (!alive) return;
        if (preview.kind === "image" && !attachmentImageSource(preview))
          throw new Error("无法显示这种图片预览。");
        setResult(preview);
        if (preview.kind === "image") setPageCount(preview.pageCount);
        if (preview.kind === "sheet") setSheets(preview.sheets);
        content.current?.scrollTo(0, 0);
      })
      .catch((error) => {
        if (alive) setPreviewError(String(error));
      });
    return () => {
      alive = false;
    };
  }, [attachmentId, botId, conversationId, draftId, page, sheet, reload]);

  const changePage = (next: number) => {
    const target = Math.min(pageCount ?? 1, Math.max(1, Math.floor(next)));
    setPage(target);
    setPageInput(String(target));
  };
  const jump = (event: FormEvent) => {
    event.preventDefault();
    changePage(
      pageInput && Number.isFinite(Number(pageInput))
        ? Number(pageInput)
        : page,
    );
  };
  const open = async () => {
    setOpening(true);
    setOpenError("");
    try {
      await bridge.openAttachment(location);
    } catch (error) {
      setOpenError(String(error));
    } finally {
      setOpening(false);
    }
  };
  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay attachment-preview-overlay" />
        <Dialog.Content
          className="attachment-preview"
          onCloseAutoFocus={(event) => {
            if (trigger.isConnected) {
              event.preventDefault();
              trigger.focus();
            }
          }}
        >
          <header className="attachment-preview-header">
            <div className="attachment-preview-heading">
              <Dialog.Title title={attachment.name}>
                {attachment.name}
              </Dialog.Title>
              <Dialog.Description>
                {attachmentDetails(attachment)}
              </Dialog.Description>
            </div>
            <button
              type="button"
              className="text-button"
              onClick={() => void open()}
              disabled={opening}
            >
              <ExternalLink size={15} />{" "}
              {opening ? "正在打开…" : "打开本地副本"}
            </button>
            <Dialog.Close
              type="button"
              className="icon-button"
              aria-label="关闭预览"
            >
              <X size={19} />
            </Dialog.Close>
          </header>
          {openError && (
            <p className="attachment-preview-error" role="alert">
              {openError}
            </p>
          )}
          {(pageCount || sheets.length > 0) && (
            <div className="attachment-preview-tools">
              {!!pageCount && (
                <form className="attachment-preview-pages" onSubmit={jump}>
                  <AttachmentAction
                    label="上一页"
                    onClick={() => changePage(page - 1)}
                    disabled={page <= 1}
                  >
                    <ChevronLeft size={17} />
                  </AttachmentAction>
                  <label>
                    第{" "}
                    <input
                      value={pageInput}
                      onChange={(event) => setPageInput(event.target.value)}
                      type="text"
                      inputMode="numeric"
                      aria-label="页码"
                    />{" "}
                    / {pageCount} 页
                  </label>
                  <AttachmentAction
                    label="下一页"
                    onClick={() => changePage(page + 1)}
                    disabled={page >= pageCount}
                  >
                    <ChevronRight size={17} />
                  </AttachmentAction>
                  <button
                    type="submit"
                    className="text-button"
                    disabled={pageInput === String(page)}
                  >
                    跳转
                  </button>
                </form>
              )}
              {sheets.length > 0 && (
                <label className="attachment-preview-sheets">
                  工作表
                  <select
                    value={
                      sheet ??
                      (result?.kind === "sheet" ? result.sheet : sheets[0])
                    }
                    onChange={(event) => setSheet(event.target.value)}
                  >
                    {sheets.map((name) => (
                      <option key={name} value={name}>
                        {name}
                      </option>
                    ))}
                  </select>
                </label>
              )}
            </div>
          )}
          <div
            className="attachment-preview-content"
            ref={content}
            tabIndex={0}
            role="region"
            aria-label="附件内容"
            aria-busy={!result && !previewError}
          >
            {result?.kind === "image" && (
              <img
                className="attachment-preview-image"
                src={attachmentImageSource(result)}
                alt={
                  pageCount
                    ? `${attachment.name}，第 ${page} 页`
                    : attachment.name
                }
              />
            )}
            {result?.kind === "text" && (
              <pre className="attachment-preview-text">
                {result.text || "此文件没有可预览的文本。"}
              </pre>
            )}
            {result?.kind === "sheet" &&
              (result.rows.length ? (
                <table
                  className="attachment-preview-table"
                  aria-label={result.sheet}
                >
                  <tbody>
                    {result.rows.map((row, index) => (
                      <tr key={index}>
                        <th scope="row">{index + 1}</th>
                        {row.map((cell, column) => (
                          <td key={column}>{cell}</td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              ) : (
                <p className="attachment-preview-status">
                  此工作表没有可预览的数据。
                </p>
              ))}
            {!result &&
              (previewError ? (
                <div className="attachment-preview-status">
                  <p className="attachment-error" role="alert">
                    {previewError}
                  </p>
                  <button
                    type="button"
                    className="text-button"
                    onClick={() => setReload((value) => value + 1)}
                  >
                    重新加载预览
                  </button>
                </div>
              ) : (
                <p className="attachment-preview-status" role="status">
                  正在加载预览…
                </p>
              ))}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
