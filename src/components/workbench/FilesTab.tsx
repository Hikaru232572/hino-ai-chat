import { useCallback, useEffect, useMemo, useState } from "react";
import {
  ArrowUp,
  ExternalLink,
  FileCode2,
  FileSpreadsheet,
  FileText,
  Folder,
  Globe,
  Image as ImageIcon,
  Paperclip,
  RefreshCw,
  Video,
} from "lucide-react";
import { bridge, desktop } from "../../bridge";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import { useWorkbench } from "../../state/workbench";
import { WorkspaceUndoSection } from "./WorkspaceUndoSection";
import type {
  Attachment,
  Message,
  WorkspaceListing,
} from "../../types";

function formatBytes(bytes: number): string {
  if (!bytes || !Number.isFinite(bytes)) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function EntryIcon({ isDir, kind }: { isDir: boolean; kind: string }) {
  if (isDir) return <Folder size={15} />;
  switch (kind) {
    case "image":
      return <ImageIcon size={15} />;
    case "video":
      return <Video size={15} />;
    case "html":
      return <Globe size={15} />;
    case "code":
      return <FileCode2 size={15} />;
    case "table":
      return <FileSpreadsheet size={15} />;
    default:
      return <FileText size={15} />;
  }
}

export interface FilesTabProps {
  conversationId: string | null;
  botId: string;
  messages: Message[];
  isRunning?: boolean;
}

export default function FilesTab({
  conversationId,
  botId,
  messages,
  isRunning = false,
}: FilesTabProps) {
  const locale = useLocale((s) => s.locale);
  const openWorkspaceFile = useWorkbench((s) => s.openWorkspaceFile);
  const openAttachment = useWorkbench((s) => s.openAttachment);
  const [relPath, setRelPath] = useState("");
  const [listing, setListing] = useState<WorkspaceListing | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    setRelPath("");
  }, [conversationId]);

  const loadWorkspace = useCallback(async () => {
    if (!desktop || !conversationId) {
      setListing(null);
      return;
    }
    setLoading(true);
    setError("");
    try {
      const next = await bridge.listWorkspaceFiles(
        conversationId,
        relPath || undefined,
      );
      setListing(next);
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  }, [conversationId, relPath]);

  useEffect(() => {
    void loadWorkspace();
  }, [loadWorkspace]);

  const conversationAttachments = useMemo(() => {
    const seen = new Set<string>();
    const list: Attachment[] = [];
    for (const m of messages) {
      for (const att of m.attachments ?? []) {
        if (!seen.has(att.id)) {
          seen.add(att.id);
          list.push(att);
        }
      }
    }
    return list;
  }, [messages]);

  const parentPath = useMemo(() => {
    if (!relPath) return null;
    const parts = relPath.split("/").filter(Boolean);
    parts.pop();
    return parts.join("/");
  }, [relPath]);

  return (
    <div className="wb-files">
      <section className="wb-section">
        <div className="wb-section-head">
          <h4>
            {t(locale, "wb.convAttachments")} ({conversationAttachments.length})
          </h4>
        </div>
        {conversationAttachments.length === 0 ? (
          <p className="wb-muted">{t(locale, "wb.noAttachments")}</p>
        ) : (
          <ul className="wb-list">
            {conversationAttachments.map((att) => {
              const location = {
                botId,
                conversationId: conversationId ?? "",
                attachmentId: att.id,
              };
              return (
                <li key={att.id} className="wb-list-row">
                  <button
                    type="button"
                    className="wb-list-main"
                    onClick={() => openAttachment(att, location)}
                  >
                    <Paperclip size={14} />
                    <span className="wb-list-name" title={att.name}>
                      {att.name}
                    </span>
                    <small>{formatBytes(att.byteSize)}</small>
                  </button>
                  <button
                    type="button"
                    className="icon-button"
                    title="系统程序打开"
                    onClick={() => void bridge.openAttachment(location)}
                  >
                    <ExternalLink size={13} />
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {desktop && conversationId && (
        <WorkspaceUndoSection
          key={conversationId}
          conversationId={conversationId}
          isRunning={isRunning}
          refreshFiles={loadWorkspace}
        />
      )}

      <section className="wb-section">
        <div className="wb-section-head">
          <h4>
            {t(locale, "wb.workspaceFiles")}
            {listing?.rootLabel ? ` · ${listing.rootLabel}` : ""}
          </h4>
          <button
            type="button"
            className="icon-button"
            title="Refresh"
            disabled={loading || !conversationId}
            onClick={() => void loadWorkspace()}
          >
            <RefreshCw size={14} className={loading ? "spin" : ""} />
          </button>
        </div>

        {!conversationId ? (
          <p className="wb-muted">{t(locale, "wb.workspaceEmpty")}</p>
        ) : !desktop ? (
          <p className="wb-muted">工作区文件浏览仅在桌面端可用。</p>
        ) : (
          <>
            {relPath && (
              <div className="wb-breadcrumb">
                <button
                  type="button"
                  className="text-button"
                  onClick={() => setRelPath(parentPath ?? "")}
                >
                  <ArrowUp size={13} /> 返回上级
                </button>
                <span className="wb-rel-path" title={relPath}>
                  /{relPath}
                </span>
              </div>
            )}
            {error && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
            {!error && listing && listing.entries.length === 0 && (
              <p className="wb-muted">当前目录为空。</p>
            )}
            {listing && listing.entries.length > 0 && (
              <ul className="wb-list">
                {listing.entries.map((entry) => (
                  <li key={entry.relPath} className="wb-list-row">
                    <button
                      type="button"
                      className="wb-list-main"
                      onClick={() => {
                        if (entry.isDir) setRelPath(entry.relPath);
                        else
                          openWorkspaceFile(
                            conversationId,
                            entry.relPath,
                            entry.name,
                          );
                      }}
                    >
                      <EntryIcon isDir={entry.isDir} kind={entry.kind} />
                      <span className="wb-list-name" title={entry.relPath}>
                        {entry.name}
                      </span>
                      {!entry.isDir && (
                        <small>{formatBytes(entry.byteSize)}</small>
                      )}
                    </button>
                    {!entry.isDir && (
                      <button
                        type="button"
                        className="icon-button"
                        title="系统程序打开"
                        onClick={() =>
                          void bridge.openWorkspaceFile(
                            conversationId,
                            entry.relPath,
                          )
                        }
                      >
                        <ExternalLink size={13} />
                      </button>
                    )}
                  </li>
                ))}
              </ul>
            )}
            {listing?.truncated && (
              <p className="wb-muted">目录文件较多，仅展示前 400 项。</p>
            )}
          </>
        )}
      </section>
    </div>
  );
}
