import { useEffect, useState, type CSSProperties, type PointerEvent as ReactPointerEvent } from "react";
import {
  ArrowLeft,
  ExternalLink,
  FileCode2,
  FileSpreadsheet,
  FileText,
  FolderOpen,
  Globe,
  Image as ImageIcon,
  Layers,
  ListChecks,
  Video,
  X,
} from "lucide-react";
import { bridge, desktop } from "../../bridge";
import { useWorkbench, type WorkbenchTab } from "../../state/workbench";
import type { Artifact, Message } from "../../types";
import ActivityTab from "./ActivityTab";
import ArtifactViewer from "./ArtifactViewer";
import FilesTab from "./FilesTab";

function formatBytes(bytes: number): string {
  if (!bytes || !Number.isFinite(bytes)) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function ArtifactKindIcon({ kind }: { kind: string }) {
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

export function useConversationArtifacts(conversationId: string | null) {
  const version = useWorkbench((s) => s.artifactsVersion);
  const [artifacts, setArtifacts] = useState<Artifact[]>([]);

  useEffect(() => {
    if (!desktop || !conversationId) {
      setArtifacts([]);
      return;
    }
    let active = true;
    void bridge
      .listArtifacts(conversationId)
      .then((list) => {
        if (active) setArtifacts(list);
      })
      .catch(() => {
        if (active) setArtifacts([]);
      });
    return () => {
      active = false;
    };
  }, [conversationId, version]);

  return artifacts;
}

export interface WorkbenchPanelProps {
  conversationId: string | null;
  botId: string;
  messages: Message[];
  artifacts: Artifact[];
  containerRef: React.RefObject<HTMLDivElement | null>;
}

export default function WorkbenchPanel({
  conversationId,
  botId,
  messages,
  artifacts,
  containerRef,
}: WorkbenchPanelProps) {
  const open = useWorkbench((s) => s.open);
  const tab = useWorkbench((s) => s.tab);
  const widthPct = useWorkbench((s) => s.widthPct);
  const target = useWorkbench((s) => s.target);
  const setOpen = useWorkbench((s) => s.setOpen);
  const setTab = useWorkbench((s) => s.setTab);
  const setWidthPct = useWorkbench((s) => s.setWidthPct);
  const openArtifact = useWorkbench((s) => s.openArtifact);
  const clearTarget = useWorkbench((s) => s.clearTarget);

  if (!open) return null;

  const startResize = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.preventDefault();
    const container = containerRef.current;
    if (!container) return;
    const onMove = (e: PointerEvent) => {
      const rect = container.getBoundingClientRect();
      if (rect.width <= 0) return;
      const pct = ((rect.right - e.clientX) / rect.width) * 100;
      setWidthPct(pct);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const selectTab = (next: WorkbenchTab) => {
    clearTarget();
    setTab(next);
  };

  return (
    <>
      <div
        className="workbench-resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label="拖动调整工作台宽度"
        onPointerDown={startResize}
      />
      <aside
        className="workbench-panel"
        aria-label="右侧工作台"
        style={{ "--wb-width": `${widthPct}%` } as CSSProperties}
      >
        <header className="wb-header">
          <div className="wb-tabs" role="tablist" aria-label="工作台视图">
            <button
              type="button"
              role="tab"
              aria-selected={tab === "artifacts"}
              className={`wb-tab ${tab === "artifacts" ? "active" : ""}`}
              onClick={() => selectTab("artifacts")}
            >
              <Layers size={14} />
              <span>产物</span>
              {artifacts.length > 0 && (
                <em className="wb-tab-count">{artifacts.length}</em>
              )}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === "files"}
              className={`wb-tab ${tab === "files" ? "active" : ""}`}
              onClick={() => selectTab("files")}
            >
              <FolderOpen size={14} />
              <span>文件</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === "activity"}
              className={`wb-tab ${tab === "activity" ? "active" : ""}`}
              onClick={() => selectTab("activity")}
            >
              <ListChecks size={14} />
              <span>过程</span>
            </button>
          </div>
          <button
            type="button"
            className="icon-button"
            aria-label="关闭工作台"
            title="关闭工作台"
            onClick={() => setOpen(false)}
          >
            <X size={16} />
          </button>
        </header>

        <div className="wb-body">
          {target ? (
            <div className="wb-detail-wrap">
              <button
                type="button"
                className="text-button wb-back-btn"
                onClick={clearTarget}
              >
                <ArrowLeft size={14} /> 返回列表
              </button>
              <ArtifactViewer target={target} />
            </div>
          ) : tab === "artifacts" ? (
            artifacts.length === 0 ? (
              <div className="wb-empty-state">
                <p>当前对话还没有生成产物。</p>
                <small>
                  Agent 创作的图片、视频、文档、网页或代码文件都会自动收进这里，点击即可在软件内直接预览。
                </small>
              </div>
            ) : (
              <ul className="wb-list wb-artifact-list">
                {artifacts.map((artifact) => (
                  <li key={artifact.id} className="wb-list-row">
                    <button
                      type="button"
                      className="wb-list-main"
                      onClick={() => openArtifact(artifact)}
                    >
                      <ArtifactKindIcon kind={artifact.kind} />
                      <span className="wb-artifact-meta">
                        <span className="wb-list-name" title={artifact.title}>
                          {artifact.title}
                        </span>
                        <small>
                          {artifact.kind.toUpperCase()}
                          {artifact.version > 1 ? ` · v${artifact.version}` : ""}
                          {artifact.byteSize ? ` · ${formatBytes(artifact.byteSize)}` : ""}
                        </small>
                      </span>
                    </button>
                    <button
                      type="button"
                      className="icon-button"
                      title="在文件夹中显示"
                      onClick={() =>
                        void bridge.revealArtifactInFolder(artifact.id)
                      }
                    >
                      <FolderOpen size={13} />
                    </button>
                    <button
                      type="button"
                      className="icon-button"
                      title="系统程序打开"
                      onClick={() => void bridge.openArtifact(artifact.id)}
                    >
                      <ExternalLink size={13} />
                    </button>
                  </li>
                ))}
              </ul>
            )
          ) : tab === "files" ? (
            <FilesTab
              conversationId={conversationId}
              botId={botId}
              messages={messages}
            />
          ) : (
            <ActivityTab messages={messages} />
          )}
        </div>
      </aside>
    </>
  );
}
