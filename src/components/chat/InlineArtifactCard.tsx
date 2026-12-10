import { useEffect, useState } from "react";
import {
  ExternalLink,
  FileCode2,
  FileSpreadsheet,
  FileText,
  FolderOpen,
  Globe,
  Image as ImageIcon,
  Maximize2,
  PanelRightOpen,
  Video,
} from "lucide-react";
import { bridge, desktop } from "../../bridge";
import { useWorkbench } from "../../state/workbench";
import type { Artifact, FilePreview, MessageBlock } from "../../types";

function formatSize(bytes?: number): string {
  if (!bytes || !Number.isFinite(bytes)) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function ArtifactIcon({ kind }: { kind: string }) {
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

export interface InlineArtifactCardProps {
  block: MessageBlock;
  conversationId: string;
  botId: string;
}

export default function InlineArtifactCard({
  block,
  conversationId,
  botId,
}: InlineArtifactCardProps) {
  const openArtifact = useWorkbench((s) => s.openArtifact);
  const artifactId = String(block.payload.artifactId ?? "");
  const kind = String(block.payload.kind ?? "file");
  const title = String(block.payload.title ?? "生成产物");
  const mimeType = String(block.payload.mimeType ?? "application/octet-stream");
  const byteSize =
    typeof block.payload.byteSize === "number" ? block.payload.byteSize : 0;
  const storagePath = String(block.payload.storagePath ?? "");
  const sourceKind = String(block.payload.sourceKind ?? "workspace");

  const [preview, setPreview] = useState<FilePreview | null>(null);
  const [error, setError] = useState("");
  const [zoomed, setZoomed] = useState(false);

  const isInlineMedia = kind === "image" || kind === "video" || kind === "audio";

  useEffect(() => {
    if (!desktop || !artifactId || !isInlineMedia) return;
    let active = true;
    void bridge
      .readArtifactPreview(artifactId)
      .then((res) => {
        if (active) setPreview(res);
      })
      .catch((err) => {
        if (active) setError(String(err));
      });
    return () => {
      active = false;
    };
  }, [artifactId, isInlineMedia]);

  if (!artifactId) return null;

  const syntheticArtifact: Artifact = {
    id: artifactId,
    conversationId,
    botId,
    runId: block.runId ?? null,
    messageId: block.messageId,
    kind,
    title,
    mimeType,
    byteSize,
    storagePath,
    sourceKind,
    version: typeof block.payload.version === "number" ? block.payload.version : 1,
    createdAt: block.createdAt,
  };

  if (kind === "image") {
    const src =
      preview?.kind === "image"
        ? `data:${preview.mime};base64,${preview.base64}`
        : null;
    return (
      <div className="inline-artifact inline-artifact-image">
        {src ? (
          <div className="inline-image-frame">
            <img
              src={src}
              alt={title}
              className="inline-image-thumb"
              onClick={() => setZoomed(true)}
            />
            <div className="inline-image-bar">
              <span className="inline-artifact-title" title={title}>
                {title}
              </span>
              <div className="inline-artifact-actions">
                <button
                  type="button"
                  className="icon-button"
                  title="放大查看"
                  onClick={() => setZoomed(true)}
                >
                  <Maximize2 size={13} />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  title="在工作台查看"
                  onClick={() => openArtifact(syntheticArtifact)}
                >
                  <PanelRightOpen size={13} />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  title="在文件夹中显示"
                  onClick={() => void bridge.revealArtifactInFolder(artifactId)}
                >
                  <FolderOpen size={13} />
                </button>
              </div>
            </div>
          </div>
        ) : error ? (
          <div className="inline-artifact-fallback">
            <ImageIcon size={15} />
            <span>{title}（预览加载失败：{error}）</span>
            <button
              type="button"
              className="text-button"
              onClick={() => void bridge.openArtifact(artifactId)}
            >
              系统打开
            </button>
          </div>
        ) : (
          <div className="inline-artifact-loading">正在加载图片：{title}…</div>
        )}
        {zoomed && src && (
          <div
            className="image-lightbox"
            role="dialog"
            aria-label={title}
            onClick={() => setZoomed(false)}
          >
            <img
              src={src}
              alt={title}
              onClick={(e) => e.stopPropagation()}
            />
          </div>
        )}
      </div>
    );
  }

  if (kind === "video" && preview?.kind === "video") {
    return (
      <div className="inline-artifact inline-artifact-video">
        <video
          controls
          className="inline-video-player"
          src={`data:${preview.mime};base64,${preview.base64}`}
        />
        <div className="inline-image-bar">
          <span className="inline-artifact-title">{title}</span>
          <div className="inline-artifact-actions">
            <button
              type="button"
              className="icon-button"
              title="在工作台查看"
              onClick={() => openArtifact(syntheticArtifact)}
            >
              <PanelRightOpen size={13} />
            </button>
            <button
              type="button"
              className="icon-button"
              title="系统打开"
              onClick={() => void bridge.openArtifact(artifactId)}
            >
              <ExternalLink size={13} />
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="inline-artifact inline-artifact-card">
      <button
        type="button"
        className="inline-artifact-main"
        onClick={() => openArtifact(syntheticArtifact)}
      >
        <span className="inline-artifact-icon">
          <ArtifactIcon kind={kind} />
        </span>
        <span className="inline-artifact-info">
          <strong>{title}</strong>
          <small>
            {kind.toUpperCase()}
            {byteSize ? ` · ${formatSize(byteSize)}` : ""} · 点击在工作台预览
          </small>
        </span>
      </button>
      <div className="inline-artifact-actions">
        <button
          type="button"
          className="icon-button"
          title="在文件夹中显示"
          onClick={() => void bridge.revealArtifactInFolder(artifactId)}
        >
          <FolderOpen size={14} />
        </button>
        <button
          type="button"
          className="icon-button"
          title="系统软件打开"
          onClick={() => void bridge.openArtifact(artifactId)}
        >
          <ExternalLink size={14} />
        </button>
      </div>
    </div>
  );
}
