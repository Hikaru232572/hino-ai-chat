import { lazy, Suspense, useEffect, useState } from "react";
import {
  Check,
  Code2,
  Copy,
  ExternalLink,
  Eye,
  FolderOpen,
  ChevronLeft,
  ChevronRight,
  MessageCircleQuestion,
} from "lucide-react";
import { bridge, desktop } from "../../bridge";
import type { WorkbenchTarget } from "../../state/workbench";
import type { FilePreview } from "../../types";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import SideChatPanel from "./SideChatPanel";

const MarkdownMessage = lazy(() => import("../MarkdownMessage"));

export default function ArtifactViewer({ target, conversationId = null }: {
  target: WorkbenchTarget;
  conversationId?: string | null;
}) {
  const key = target.kind === "artifact" ? target.artifact.id
    : target.kind === "workspaceFile" ? [target.conversationId, target.relPath].join("/")
    : target.kind === "attachment" ? target.attachment.id : target.block.id;
  return <PreviewViewer key={[conversationId, target.kind, key].join(":")} target={target} conversationId={conversationId} />;
}

function PreviewViewer({ target, conversationId }: { target: WorkbenchTarget; conversationId: string | null }) {
  const locale = useLocale((state) => state.locale);
  const [sideOpen, setSideOpen] = useState(false);
  const [preview, setPreview] = useState<FilePreview | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [page, setPage] = useState(1);
  const [sheet, setSheet] = useState<string | undefined>(undefined);
  const [htmlMode, setHtmlMode] = useState<"preview" | "source">("preview");
  const [copied, setCopied] = useState(false);

  const targetKey =
    target.kind === "artifact"
      ? `a:${target.artifact.id}`
      : target.kind === "workspaceFile"
        ? `w:${target.conversationId}:${target.relPath}`
        : target.kind === "attachment"
          ? `att:${target.attachment.id}`
          : `b:${target.block.id}`;

  useEffect(() => {
    setPage(1);
    setSheet(undefined);
    setHtmlMode("preview");
  }, [targetKey]);

  useEffect(() => {
    if (!desktop || target.kind === "block") return;
    let active = true;
    setLoading(true);
    setError("");
    const load = async (): Promise<FilePreview> => {
      if (target.kind === "artifact") {
        return bridge.readArtifactPreview(target.artifact.id, page, sheet);
      }
      if (target.kind === "workspaceFile") {
        return bridge.readWorkspaceFilePreview(
          target.conversationId,
          target.relPath,
          page,
          sheet,
        );
      }
      return bridge.previewAttachment(target.location, page, sheet);
    };
    void load()
      .then((res) => {
        if (active) setPreview(res);
      })
      .catch((err) => {
        if (active) {
          setPreview(null);
          setError(String(err));
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [targetKey, page, sheet]);

  const sideButton = (
    <button type="button" className="icon-button" title={t(locale, "side.open")}
      aria-label={t(locale, "side.open")} aria-expanded={sideOpen}
      onClick={() => setSideOpen((open) => !open)}>
      <MessageCircleQuestion size={14} aria-hidden />
    </button>
  );
  if (target.kind === "block") {
    const title = String(target.block.payload.toolName ?? target.block.kind);
    const text = JSON.stringify(target.block.payload, null, 2);
    return (
      <div className="wb-viewer">
        <div className="wb-viewer-header">
          <strong>
            {title}
          </strong>
          <div className="wb-viewer-toolbar">
            <span className="wb-badge">{target.block.status}</span>
            {sideButton}
          </div>
        </div>
        <pre className="wb-code-pre">{text}</pre>
        {sideOpen && <SideChatPanel locale={locale} source={{
          conversationId, sourceKind: "log_block", sourceTitle: title, sourceExcerpt: text,
        }} onClose={() => setSideOpen(false)} />}
      </div>
    );
  }

  const title =
    target.kind === "artifact"
      ? target.artifact.title
      : target.kind === "workspaceFile"
        ? target.title
        : target.attachment.name;

  const textToCopy =
    preview &&
    (preview.kind === "markdown" ||
      preview.kind === "html" ||
      preview.kind === "code" ||
      preview.kind === "text")
      ? preview.text
      : null;

  const handleCopy = async () => {
    if (!textToCopy) return;
    try {
      await navigator.clipboard.writeText(textToCopy);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      /* ignore */
    }
  };

  const handleOpenExternal = () => {
    if (target.kind === "artifact") void bridge.openArtifact(target.artifact.id);
    else if (target.kind === "workspaceFile")
      void bridge.openWorkspaceFile(target.conversationId, target.relPath);
    else void bridge.openAttachment(target.location);
  };

  return (
    <div className="wb-viewer">
      <div className="wb-viewer-header">
        <strong className="wb-viewer-title" title={title}>
          {title}
        </strong>
        <div className="wb-viewer-toolbar">
          {sideButton}
          {preview?.kind === "html" && (
            <button
              type="button"
              className="secondary-button wb-mini-btn"
              onClick={() =>
                setHtmlMode((m) => (m === "preview" ? "source" : "preview"))
              }
            >
              {htmlMode === "preview" ? (
                <>
                  <Code2 size={13} /> 源码
                </>
              ) : (
                <>
                  <Eye size={13} /> 预览
                </>
              )}
            </button>
          )}
          {textToCopy !== null && (
            <button
              type="button"
              className="icon-button"
              title="复制内容"
              onClick={() => void handleCopy()}
            >
              {copied ? <Check size={14} /> : <Copy size={14} />}
            </button>
          )}
          {target.kind === "artifact" && (
            <button
              type="button"
              className="icon-button"
              title="在文件夹中显示"
              onClick={() =>
                void bridge.revealArtifactInFolder(target.artifact.id)
              }
            >
              <FolderOpen size={14} />
            </button>
          )}
          <button
            type="button"
            className="icon-button"
            title="用系统默认程序打开"
            onClick={handleOpenExternal}
          >
            <ExternalLink size={14} />
          </button>
        </div>
      </div>

      {loading && <p className="wb-empty">正在读取预览…</p>}
      {!loading && error && (
        <div className="wb-error-box" role="alert">
          <p>{error}</p>
          <button
            type="button"
            className="secondary-button"
            onClick={handleOpenExternal}
          >
            用系统程序打开
          </button>
        </div>
      )}
      {!loading && !error && preview && (
        <div className="wb-viewer-body">
          {preview.kind === "image" && (
            <div className="wb-image-wrap">
              {preview.pageCount && preview.pageCount > 1 && (
                <div className="wb-pager">
                  <button
                    type="button"
                    className="icon-button"
                    disabled={page <= 1}
                    onClick={() => setPage((p) => Math.max(1, p - 1))}
                  >
                    <ChevronLeft size={15} />
                  </button>
                  <span>
                    第 {page} / {preview.pageCount} 页
                  </span>
                  <button
                    type="button"
                    className="icon-button"
                    disabled={page >= preview.pageCount}
                    onClick={() =>
                      setPage((p) => Math.min(preview.pageCount!, p + 1))
                    }
                  >
                    <ChevronRight size={15} />
                  </button>
                </div>
              )}
              <img
                src={`data:${preview.mime};base64,${preview.base64}`}
                alt={title}
                className="wb-preview-img"
              />
            </div>
          )}
          {preview.kind === "video" && (
            <video
              controls
              className="wb-preview-video"
              src={`data:${preview.mime};base64,${preview.base64}`}
            />
          )}
          {preview.kind === "audio" && (
            <audio
              controls
              className="wb-preview-audio"
              src={`data:${preview.mime};base64,${preview.base64}`}
            />
          )}
          {preview.kind === "html" &&
            (htmlMode === "preview" ? (
              <iframe
                title={title}
                className="wb-html-sandbox"
                sandbox="allow-scripts"
                srcDoc={preview.text}
              />
            ) : (
              <pre className="wb-code-pre">{preview.text}</pre>
            ))}
          {preview.kind === "markdown" && (
            <div className="wb-markdown-wrap">
              <Suspense fallback={<pre className="wb-code-pre">{preview.text}</pre>}>
                <MarkdownMessage text={preview.text} streaming={false} />
              </Suspense>
            </div>
          )}
          {(preview.kind === "code" || preview.kind === "text") && (
            <pre className="wb-code-pre">{preview.text}</pre>
          )}
          {preview.kind === "sheet" && (
            <div className="wb-sheet-wrap">
              {preview.sheets.length > 1 && (
                <div className="wb-sheet-tabs">
                  {preview.sheets.map((name) => (
                    <button
                      key={name}
                      type="button"
                      className={`wb-sheet-tab ${name === preview.sheet ? "active" : ""}`}
                      onClick={() => setSheet(name)}
                    >
                      {name}
                    </button>
                  ))}
                </div>
              )}
              <div className="wb-table-scroll">
                <table className="wb-table">
                  <tbody>
                    {preview.rows.map((row, rIdx) => (
                      <tr key={rIdx}>
                        {row.map((cell, cIdx) => (
                          <td key={cIdx}>{cell}</td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          )}
          {preview.kind === "unsupported" && (
            <div className="wb-empty">
              <p>{preview.message}</p>
              <button
                type="button"
                className="secondary-button"
                onClick={handleOpenExternal}
              >
                用系统默认程序打开
              </button>
            </div>
          )}
        </div>
      )}
      {sideOpen && <SideChatPanel locale={locale} source={{
        conversationId, sourceKind: target.kind === "workspaceFile" ? "workspace_file" : target.kind,
        sourceTitle: title, sourceExcerpt: loading ? "" : textToCopy ?? (preview?.kind === "sheet"
          ? preview.rows.map((row) => row.join("\t")).join("\n") : ""),
      }} onClose={() => setSideOpen(false)} />}
    </div>
  );
}
