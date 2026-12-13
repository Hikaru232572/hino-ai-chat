import {
  useEffect,
  useState,
  type CSSProperties,
  type PointerEvent as ReactPointerEvent,
} from "react";
import {
  ArrowLeft,
  ChevronsRight,
  ExternalLink,
  FileCode2,
  FileSpreadsheet,
  FileText,
  FolderOpen,
  Globe,
  Image as ImageIcon,
  Sparkles,
  Video,
} from "lucide-react";
import { bridge, desktop } from "../../bridge";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import { useWorkbench, type WorkbenchTab } from "../../state/workbench";
import type { Artifact, Message } from "../../types";
import LivingOrb from "../common/LivingOrb";
import ActivityTab from "./ActivityTab";
import ArtifactViewer from "./ArtifactViewer";
import FilesTab from "./FilesTab";
import BrowserTab, { dormantBrowser } from "./BrowserTab";

function formatBytes(bytes: number): string {
  if (!bytes || !Number.isFinite(bytes)) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function ArtifactKindIcon({ kind }: { kind: string }) {
  switch (kind) {
    case "image":
      return <ImageIcon size={14} />;
    case "video":
      return <Video size={14} />;
    case "html":
      return <Globe size={14} />;
    case "code":
      return <FileCode2 size={14} />;
    case "table":
      return <FileSpreadsheet size={14} />;
    default:
      return <FileText size={14} />;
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
  isRunning: boolean;
  messages: Message[];
  artifacts: Artifact[];
  containerRef: React.RefObject<HTMLDivElement | null>;
  open?: boolean;
  orbVisible?: boolean;
}

export default function WorkbenchPanel({
  conversationId,
  botId,
  isRunning,
  messages,
  artifacts,
  containerRef,
  open: openProp,
  orbVisible: orbVisibleProp,
}: WorkbenchPanelProps) {
  const locale = useLocale((s) => s.locale);
  const storeOpen = useWorkbench((s) => s.open);
  const tab = useWorkbench((s) => s.tab);
  const widthPct = useWorkbench((s) => s.widthPct);
  const storeOrbVisible = useWorkbench((s) => s.orbVisible);
  const open = openProp ?? storeOpen;
  const orbVisible = orbVisibleProp ?? storeOrbVisible;
  const target = useWorkbench((s) => s.target);
  const setOpen = useWorkbench((s) => s.setOpen);
  const toggleOrb = useWorkbench((s) => s.toggleOrb);
  const setTab = useWorkbench((s) => s.setTab);
  const setWidthPct = useWorkbench((s) => s.setWidthPct);
  const openArtifact = useWorkbench((s) => s.openArtifact);
  const clearTarget = useWorkbench((s) => s.clearTarget);
  const [dragging, setDragging] = useState(false);
  const [browser, setBrowser] = useState(dormantBrowser);
  const [contentMounted, setContentMounted] = useState(open);
  const wantOrb = open && orbVisible;
  const [orbPhase, setOrbPhase] = useState<"hidden" | "entering" | "leaving">(
    wantOrb ? "entering" : "hidden",
  );

  useEffect(() => {
    if (!desktop) return;
    let mounted = true;
    let received = false;
    let previous = dormantBrowser.control;
    const update = (view: typeof dormantBrowser) => {
      if (!mounted) return;
      if (view.control === "takeover" && previous !== "takeover") {
        clearTarget();
        setTab("browser");
      }
      previous = view.control;
      setBrowser(view);
    };
    const stateListener = bridge.onBrowserState((view) => {
      received = true;
      update(view);
    });
    const artifactsListener = bridge.onBrowserArtifact(() => {
      if (mounted) useWorkbench.getState().bumpArtifacts();
    });
    const report = (error: unknown) => {
      if (mounted) setBrowser((state) => ({ ...state, error: String(error) }));
    };
    void stateListener.then(async () => {
      const view = await bridge.getBrowserState();
      if (!received) update(view);
    }).catch(report);
    void artifactsListener.catch(report);
    return () => {
      mounted = false;
      for (const listener of [stateListener, artifactsListener]) {
        void listener.then((dispose) => dispose(), () => undefined);
      }
    };
  }, [clearTarget, setTab]);

  useEffect(() => {
    if (open) {
      setContentMounted(true);
      return;
    }
    const timer = window.setTimeout(() => setContentMounted(false), 380);
    return () => window.clearTimeout(timer);
  }, [open]);

  useEffect(() => {
    if (wantOrb) {
      setOrbPhase("entering");
      return;
    }
    setOrbPhase((cur) => (cur === "hidden" ? "hidden" : "leaving"));
    const timer = window.setTimeout(() => setOrbPhase("hidden"), 480);
    return () => window.clearTimeout(timer);
  }, [wantOrb]);

  const startResize = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.preventDefault();
    const container = containerRef.current;
    if (!container) return;
    setDragging(true);
    const onMove = (e: PointerEvent) => {
      const rect = container.getBoundingClientRect();
      if (rect.width <= 0) return;
      const pct = ((rect.right - e.clientX) / rect.width) * 100;
      setWidthPct(pct);
    };
    const onUp = () => {
      setDragging(false);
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

  const activeArtifactId =
    target?.kind === "artifact" ? target.artifact.id : null;

  return (
    <>
      {browser.control === "takeover" && (!open || tab !== "browser") && (
        <button type="button" className="v2-browser-open-takeover"
          onClick={() => selectTab("browser")}>
          <span className="v2-browser-dot is-takeover" aria-hidden="true" />
          {t(locale, "browser.required")}
        </button>
      )}
      <div
        className={`v2-resizer ${dragging ? "is-dragging" : ""} ${!open ? "is-hidden" : ""}`}
        role="separator"
        aria-orientation="vertical"
        aria-label="拖动调整工作台宽度"
        aria-hidden={!open}
        title="左右拖动调整工作台宽度"
        onPointerDown={startResize}
      />
      <aside
        className={`v2-workbench ${open ? "is-open" : "is-collapsed"} ${dragging ? "is-dragging" : ""}`}
        aria-label="右侧工作台"
        aria-hidden={!open}
        inert={!open}
        style={{ "--wb-width": `${widthPct}%` } as CSSProperties}
      >
        <div className="v2-wb-inner">
          <header className="v2-wb-header">
          <div className="v2-wb-tabs" role="tablist" aria-label="工作台视图">
            <button
              type="button"
              role="tab"
              aria-selected={tab === "artifacts"}
              className={`v2-wb-tab ${tab === "artifacts" ? "is-active" : ""}`}
              onClick={() => selectTab("artifacts")}
            >
              <span>PREVIEW</span>
              {artifacts.length > 0 && (
                <em className="v2-wb-count tabular-nums">{artifacts.length}</em>
              )}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === "files"}
              className={`v2-wb-tab ${tab === "files" ? "is-active" : ""}`}
              onClick={() => selectTab("files")}
            >
              <span>FILES</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === "activity"}
              className={`v2-wb-tab ${tab === "activity" ? "is-active" : ""}`}
              onClick={() => selectTab("activity")}
            >
              <span>LOG</span>
            </button>
            <button type="button" role="tab" aria-selected={tab === "browser"}
              aria-label={t(locale, "browser.tab")}
              className={`v2-wb-tab ${tab === "browser" ? "is-active" : ""}`}
              onClick={() => selectTab("browser")}>
              <span>BROWSER</span>
              {browser.control !== "dormant" &&
                <span className={`v2-browser-dot ${browser.control === "takeover" ? "is-takeover" : ""}`}
                  title={t(locale, browser.control === "takeover" ? "browser.required" : "browser.agent")} />}
            </button>
          </div>

          <div className="v2-wb-header-actions">
            <button
              type="button"
              className={`v2-icon-btn ${orbVisible ? "is-accent" : ""}`}
              aria-label={orbVisible ? t(locale, "wb.hideOrb") : t(locale, "wb.showOrb")}
              title={orbVisible ? t(locale, "wb.hideOrb") : t(locale, "wb.showOrb")}
              onClick={toggleOrb}
            >
              <Sparkles size={14} />
            </button>
            <button
              type="button"
              className="v2-icon-btn"
              aria-label={t(locale, "wb.collapse")}
              title={`${t(locale, "wb.collapse")} (Ctrl+\\)`}
              onClick={() => setOpen(false)}
            >
              <ChevronsRight size={15} />
            </button>
          </div>
        </header>

          <div className="v2-wb-stage">
            {contentMounted && (
              <>
                <div
                  className={`v2-wb-card ${tab === "activity" && !target ? "is-term" : ""}`}
                >
                  {tab === "artifacts" && artifacts.length > 0 && (
                    <div className="v2-wb-switcher" aria-label="本对话产物切换">
                      {artifacts.map((artifact) => {
                        const selected = artifact.id === activeArtifactId;
                        return (
                          <button
                            key={artifact.id}
                            type="button"
                            className={`v2-wb-chip ${selected ? "is-active" : ""}`}
                            title={artifact.title}
                            onClick={() => openArtifact(artifact)}
                          >
                            <ArtifactKindIcon kind={artifact.kind} />
                            <span>{artifact.title}</span>
                          </button>
                        );
                      })}
                    </div>
                  )}

                  <div className="v2-wb-body">
                    {target ? (
                      <div className="wb-detail-wrap">
                        <button
                          type="button"
                          className="text-button wb-back-btn"
                          onClick={clearTarget}
                        >
                          <ArrowLeft size={14} /> 返回列表
                        </button>
                        <ArtifactViewer target={target} conversationId={conversationId} />
                      </div>
                    ) : tab === "artifacts" ? (
                      artifacts.length === 0 ? (
                        <div className="v2-wb-empty">
                          <p>{t(locale, "wb.emptyArtifactsTitle")}</p>
                          <small>{t(locale, "wb.emptyArtifactsSub")}</small>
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
                                  <span
                                    className="wb-list-name"
                                    title={artifact.title}
                                  >
                                    {artifact.title}
                                  </span>
                                  <small>
                                    {artifact.kind.toUpperCase()}
                                    {artifact.version > 1
                                      ? ` · v${artifact.version}`
                                      : ""}
                                    {artifact.byteSize
                                      ? ` · ${formatBytes(artifact.byteSize)}`
                                      : ""}
                                  </small>
                                </span>
                              </button>
                              <button
                                type="button"
                                className="v2-icon-btn"
                                title={t(locale, "wb.revealFolder")}
                                onClick={() =>
                                  void bridge.revealArtifactInFolder(artifact.id)
                                }
                              >
                                <FolderOpen size={13} />
                              </button>
                              <button
                                type="button"
                                className="v2-icon-btn"
                                title={t(locale, "wb.openExternal")}
                                onClick={() =>
                                  void bridge.openArtifact(artifact.id)
                                }
                              >
                                <ExternalLink size={13} />
                              </button>
                            </li>
                          ))}
                        </ul>
                      )
                    ) : tab === "browser" ? (
                      <BrowserTab view={browser} locale={locale} onView={setBrowser} />
                    ) : tab === "files" ? (
                      <FilesTab
                        conversationId={conversationId}
                        botId={botId}
                        messages={messages}
                        isRunning={isRunning}
                      />
                    ) : (
                      <ActivityTab messages={messages} />
                    )}
                  </div>
                </div>

                {/* Safe Bottom-Right Docked Companion Orb (peeks & hops in, tucks back out) */}
                {orbPhase !== "hidden" && (
                  <div
                    className={`v2-wb-orb-dock ${orbPhase === "leaving" ? "is-leaving" : "is-entering"}`}
                    aria-hidden="true"
                  >
                    <LivingOrb size="dock" active={isRunning} />
                  </div>
                )}
              </>
            )}
          </div>
        </div>
      </aside>
    </>
  );
}
