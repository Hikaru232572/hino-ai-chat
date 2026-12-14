import {
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type PointerEvent as ReactPointerEvent,
} from "react";
import {
  AlertCircle,
  PanelRightClose,
  PanelRightOpen,
  X,
} from "lucide-react";
import { bridge, desktop } from "./bridge";
import {
  AttachmentPreviewDialog,
  type PreviewSelection,
} from "./components/Attachments";
import BotEditor from "./components/BotEditor";
import Composer from "./components/chat/Composer";
import DelegationPanel from "./components/chat/DelegationPanel";
import MessageList from "./components/chat/MessageList";
import PlanBar from "./components/chat/PlanBar";
import WorkspaceDialog from "./components/chat/WorkspaceDialog";
import ConversationSearch from "./components/ConversationSearch";
import CommandPalette from "./components/layout/CommandPalette";
import DeleteConversationDialog from "./components/layout/DeleteConversationDialog";
import PluginBackground from "./components/layout/PluginBackground";
import Sidebar from "./components/layout/Sidebar";
import Topbar from "./components/layout/Topbar";
import { useConversationMediaJobs } from "./components/MediaJobCards";
import Settings from "./components/Settings";
import WorkbenchPanel, {
  useConversationArtifacts,
} from "./components/workbench/WorkbenchPanel";
import {
  useAgentModels,
  useCodexTaskSync,
  useDelegationSync,
  usePluginAppearance,
  useThemeSync,
} from "./hooks/useAppShell";
import { useNativeFileDrop } from "./nativeFileDrop";
import {
  MAX_DRAFT_ATTACHMENTS,
  retryableAttachmentTurn,
} from "./state/attachments";
import { draftKey, useChat } from "./state/chat";
import { useAmbientAtmosphere } from "./state/ambientAtmosphere";
import { t } from "./i18n/messages";
import { applyDocumentLocale, useLocale } from "./state/locale";
import { useWorkbench } from "./state/workbench";
import { transitionTheme } from "./utils/themeTransition";
import type { AttachmentLocation, Conversation, Message } from "./types";

type SettingsView = "appearance" | "agent" | "providers" | "plugins" | "memory";

const SIDEBAR_WIDTH_KEY = "hino.sidebar.width.v1";
const SIDEBAR_DEFAULT_WIDTH = 280;
const SIDEBAR_MIN_WIDTH = 220;
const SIDEBAR_MAX_WIDTH = 440;

function clampSidebarWidth(value: number, maxAvailable?: number): number {
  const cap =
    typeof maxAvailable === "number" && maxAvailable > 0
      ? Math.max(SIDEBAR_MIN_WIDTH, Math.min(SIDEBAR_MAX_WIDTH, Math.round(maxAvailable * 0.42)))
      : SIDEBAR_MAX_WIDTH;
  return Math.round(Math.max(SIDEBAR_MIN_WIDTH, Math.min(cap, value)));
}

function readInitialSidebarWidth(): number {
  try {
    const raw =
      typeof localStorage !== "undefined"
        ? localStorage.getItem(SIDEBAR_WIDTH_KEY)
        : null;
    if (raw) {
      const parsed = Number(raw);
      if (Number.isFinite(parsed)) return clampSidebarWidth(parsed);
    }
  } catch {
    // ignore storage errors
  }
  return SIDEBAR_DEFAULT_WIDTH;
}

export default function App() {
  const s = useChat();
  const locale = useLocale((st) => st.locale);
  const canvasTexture = useAmbientAtmosphere((st) => st.texture);
  useEffect(() => {
    applyDocumentLocale(locale);
  }, [locale]);
  const [settings, setSettings] = useState(false);
  const [settingsView, setSettingsView] = useState<SettingsView>("appearance");
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [workspaceOpen, setWorkspaceOpen] = useState(false);
  const [botEditor, setBotEditor] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState(
    () => window.matchMedia("(max-width: 900px)").matches,
  );
  const [sidebarWidth, setSidebarWidth] = useState<number>(readInitialSidebarWidth);
  const [sidebarResizing, setSidebarResizing] = useState(false);
  const [deleteId, setDeleteId] = useState<string | null>(null);
  const [atBottom, setAtBottom] = useState(true);
  const [copied, setCopied] = useState<string | null>(null);
  const [older, setOlder] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [preview, setPreview] = useState<
    (PreviewSelection & { scope: string }) | null
  >(null);

  const scroller = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const workspaceBodyRef = useRef<HTMLDivElement>(null);
  const deleteTrigger = useRef<HTMLButtonElement | null>(null);
  const sidebarOpenButton = useRef<HTMLButtonElement>(null);
  const sidebarCloseButton = useRef<HTMLButtonElement>(null);

  const workbenchOpen = useWorkbench((w) => w.open);
  const artifacts = useConversationArtifacts(s.current);

  const models = useAgentModels(settings);
  const appearance = usePluginAppearance();
  const actualTheme = useThemeSync();
  useCodexTaskSync(s.currentBotId);
  const currentConversation = s.conversations.find((entry) => entry.id === s.current);
  const sessionKind = currentConversation?.sessionKind ??
    (s.currentBotId === "hino" ? s.draftSessionKind : "bot_personal");
  const personal = s.currentBotId === "hino" && sessionKind === "hino_personal";
  const delegationParent = personal ? s.current : null;
  const tasks = delegationParent ? (s.delegatedTasks[delegationParent] ?? []) : [];
  const candidates = s.memoryCandidates.filter((candidate) =>
    tasks.some((task) => task.id === candidate.sourceTaskId));
  useDelegationSync(delegationParent);

  const activeConversationIds = [
    ...new Set([
      ...Object.keys(s.activeRuns),
      ...(s.active?.conversationId ? [s.active.conversationId] : []),
    ]),
  ];
  const pendingPermissionConversationIds = [
    ...new Set([
      ...Object.keys(s.pendingPermissions),
      ...(s.pendingPermission?.conversationId
        ? [s.pendingPermission.conversationId]
        : []),
    ]),
  ];
  const currentActive = s.current
    ? (s.activeRuns[s.current] ??
      (s.active?.conversationId === s.current ? s.active : null))
    : s.active;
  const messages = s.current ? (s.messages[s.current] ?? []) : [];
  const media = useConversationMediaJobs(
    desktop ? s.current : null,
    !!currentActive,
  );
  const scope = draftKey(s.currentBotId, s.current);
  const draft = s.drafts[scope] ?? "";
  const attachmentDraft = s.attachmentDrafts[scope];
  const attachments = attachmentDraft?.items ?? [];
  const draftBusy = attachments.some(
    (item) => item.state !== "ready" || item.discarding,
  );
  const attachmentLocked =
    currentActive?.sourceKey === scope &&
    !!currentActive.submittedAttachmentKeys?.length &&
    !currentActive.persistedUserMessageId;
  const previewOpen = preview?.scope === scope;
  const addAttachmentsEnabled =
    s.ready &&
    desktop &&
    !attachmentLocked &&
    attachments.length < MAX_DRAFT_ATTACHMENTS;
  const sidebarOverlay =
    !collapsed && window.matchMedia("(max-width: 900px)").matches;
  const acceptsDrop =
    addAttachmentsEnabled &&
    !sidebarOverlay &&
    !settings &&
    !paletteOpen &&
    !searchOpen &&
    !workspaceOpen &&
    !botEditor &&
    !deleteId &&
    !previewOpen;
  const dragActive = useNativeFileDrop(
    "composer",
    acceptsDrop,
    (paths) => void s.addAttachmentPaths(paths),
  );
  const retryableTurn = retryableAttachmentTurn(messages);
  const canSend =
    !!(draft.trim() || attachments.length) &&
    !draftBusy &&
    desktop &&
    !s.permissionModeBusy &&
    !models.modelBusy;
  const modeSwitchBusy =
    activeConversationIds.length > 0 || s.permissionModeBusy || models.modelBusy;
  const currentBot = s.bots.find((b) => b.id === s.currentBotId);
  const conversations = s.conversations.filter(
    (c) => c.botId === s.currentBotId,
  );

  useEffect(() => {
    setPreview(null);
    useWorkbench.getState().clearTarget();
  }, [scope]);

  useEffect(() => {
    setAtBottom(true);
    setOlder(false);
    requestAnimationFrame(() => {
      if (scroller.current)
        scroller.current.scrollTop = scroller.current.scrollHeight;
      input.current?.focus();
    });
  }, [s.current, s.currentBotId]);

  useEffect(() => {
    if (atBottom && scroller.current)
      scroller.current.scrollTop = scroller.current.scrollHeight;
  }, [messages, atBottom]);

  useEffect(() => {
    if (input.current) {
      input.current.style.height = "auto";
      input.current.style.height =
        Math.min(input.current.scrollHeight, 180) + "px";
    }
  }, [draft]);

  useEffect(() => {
    const mql = window.matchMedia("(max-width: 900px)");
    const changed = () => setCollapsed(mql.matches);
    mql.addEventListener("change", changed);
    return () => mql.removeEventListener("change", changed);
  }, []);

  useEffect(() => {
    if (window.matchMedia("(max-width: 900px)").matches) setCollapsed(true);
  }, [s.current, s.currentBotId]);

  const closeSidebar = () => {
    setCollapsed(true);
    requestAnimationFrame(() => sidebarOpenButton.current?.focus());
  };

  useEffect(() => {
    if (!collapsed && window.matchMedia("(max-width: 900px)").matches)
      sidebarCloseButton.current?.focus();
  }, [collapsed]);

  useEffect(() => {
    const shortcut = (event: KeyboardEvent) => {
      const mod = event.ctrlKey || event.metaKey;
      const key = event.key.toLowerCase();
      if (mod && key === "k") {
        event.preventDefault();
        setPaletteOpen((v) => !v);
        return;
      }
      if (document.querySelector('[role="dialog"], [role="alertdialog"]')) return;
      if (mod && key === "b") {
        event.preventDefault();
        setCollapsed((v) => !v);
      } else if (mod && event.key === "\\") {
        event.preventDefault();
        useWorkbench.getState().toggle();
      } else if (mod && key === "n") {
        event.preventDefault();
        void useChat.getState().newChat();
        input.current?.focus();
      } else if (
        event.key === "Escape" &&
        window.matchMedia("(max-width: 900px)").matches
      ) {
        closeSidebar();
      }
    };
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, []);

  const openMemory = () => {
    if (window.matchMedia("(max-width: 900px)").matches) setCollapsed(true);
    setSettingsView("memory");
    setSettings(true);
  };

  const openConversation = async (conversation: Conversation) => {
    if (conversation.botId !== useChat.getState().currentBotId) {
      await s.enterBot(conversation.botId);
    }
    await s.open(conversation.id);
  };

  const openAttachment = async (location: AttachmentLocation) => {
    try {
      await bridge.openAttachment(location);
    } catch (error) {
      const live = useChat.getState();
      if (draftKey(live.currentBotId, live.current) === scope)
        useChat.setState({ error: String(error) });
    }
  };

  const copyMessage = async (m: Message) => {
    try {
      await navigator.clipboard.writeText(m.content);
      setCopied(m.id);
      setTimeout(() => setCopied(null), 1600);
    } catch {
      useChat.setState({ error: "无法访问剪贴板，请手动选择文字复制。" });
    }
  };

  const loadOlder = async () => {
    if (!s.current || !messages.length) return;
    const target = s.current;
    const navigation = s.navVersion;
    setLoadingOlder(true);
    try {
      const h = scroller.current?.scrollHeight ?? 0;
      const rows = await bridge.messages(target, messages[0].id);
      if (
        useChat.getState().navVersion !== navigation ||
        !useChat.getState().conversations.some((c) => c.id === target)
      )
        return;
      if (rows.length === 0) setOlder(true);
      else {
        useChat.setState((v) => ({
          messages: {
            ...v.messages,
            [target]: [
              ...rows.filter(
                (m) => !(v.messages[target] ?? []).some((o) => o.id === m.id),
              ),
              ...(v.messages[target] ?? []),
            ],
          },
        }));
        requestAnimationFrame(() => {
          if (scroller.current && useChat.getState().navVersion === navigation)
            scroller.current.scrollTop = scroller.current.scrollHeight - h;
        });
      }
    } catch (e) {
      if (useChat.getState().navVersion === navigation)
        useChat.setState({ error: String(e) });
    } finally {
      setLoadingOlder(false);
    }
  };

  const updateSidebarWidth = (next: number) => {
    const containerWidth = workspaceBodyRef.current?.getBoundingClientRect().width;
    const clamped = clampSidebarWidth(next, containerWidth);
    setSidebarWidth(clamped);
    try {
      localStorage.setItem(SIDEBAR_WIDTH_KEY, String(clamped));
    } catch {
      // ignore storage errors
    }
  };

  const startSidebarResize = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.preventDefault();
    const container = workspaceBodyRef.current;
    if (!container) return;
    setSidebarResizing(true);
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
    const onMove = (e: PointerEvent) => {
      const rect = container.getBoundingClientRect();
      if (rect.width <= 0) return;
      updateSidebarWidth(e.clientX - rect.left);
    };
    const onUp = () => {
      setSidebarResizing(false);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  const pluginStyle = appearance.activeAppearance
    ? ({
        "--plugin-panel-alpha": `${appearance.activeAppearance.panelAlpha}%`,
        "--plugin-panel-blur": `${appearance.activeAppearance.panelBlur}px`,
      } as CSSProperties)
    : undefined;

  return (
    <div
      className={`v2-app-shell app-shell ${desktop ? "native-shell" : ""} ${collapsed ? "sidebar-collapsed" : ""} ${appearance.activeAppearance ? "has-plugin-appearance" : ""}`}
      style={pluginStyle}
    >
      <PluginBackground
        pluginAppearance={appearance.pluginAppearance}
        activeAppearance={appearance.activeAppearance}
        appearanceKey={appearance.appearanceKey}
        failureMessage={appearance.failureMessage}
        onSurfaceError={appearance.reportError}
      />

      {/* Full-Width Single-Line 48px Topbar */}
      <Topbar
        collapsed={collapsed}
        openButtonRef={sidebarOpenButton}
        bots={s.bots}
        currentBot={currentBot}
        currentBotId={s.currentBotId}
        deletingBots={s.deletingBots}
        sessionKind={sessionKind}
        onToggleSidebar={() => setCollapsed((v) => !v)}
        onSelectBot={(id) => void s.enterBot(id)}
        onEditBot={(id) => setBotEditor(id)}
        onCreateBot={() => setBotEditor("new")}
        onOpenPalette={() => setPaletteOpen(true)}
        onOpenMemory={openMemory}
        rightSlot={
          <button
            type="button"
            className={`v2-topbar-wb-btn ${workbenchOpen ? "is-active" : ""}`}
            aria-label={t(locale, "topbar.workbenchTitle")}
            aria-pressed={workbenchOpen}
            title={t(locale, "topbar.workbenchTitle")}
            onClick={() => useWorkbench.getState().toggle()}
          >
            {workbenchOpen ? (
              <PanelRightClose size={15} />
            ) : (
              <PanelRightOpen size={15} />
            )}
            <span>{t(locale, "topbar.workbench")}</span>
            {artifacts.length > 0 && (
              <em className="v2-topbar-badge tabular-nums">{artifacts.length}</em>
            )}
          </button>
        }
      />

      {/* 3-Column Editorial Workbench Shell */}
      <div className="v2-workbench-shell" ref={workspaceBodyRef}>
        {!collapsed && (
          <button
            type="button"
            className="sidebar-backdrop v2-sidebar-backdrop"
            aria-label="关闭侧栏"
            onClick={closeSidebar}
          />
        )}

        <Sidebar
          collapsed={collapsed}
          width={sidebarWidth}
          resizing={sidebarResizing}
          closeButtonRef={sidebarCloseButton}
          bots={s.bots}
          currentBotId={s.currentBotId}
          sessionKind={sessionKind}
          deletingBots={s.deletingBots}
          conversations={conversations}
          allConversations={s.conversations}
          projectFolders={s.projectFolders}
          currentConversationId={s.current}
          activeConversationIds={activeConversationIds}
          pendingPermissionConversationIds={pendingPermissionConversationIds}
          hasActiveAgentModel={models.agentModels.some((model) => model.active)}
          actualTheme={actualTheme}
          onSelectBot={(id) => void s.enterBot(id)}
          onEditBot={(id) => setBotEditor(id)}
          onCreateBot={() => setBotEditor("new")}
          onNewChat={(workspace) => {
            void s.newChat("agent_task", { workspace: workspace ?? null });
            input.current?.focus();
          }}
          onNewBotChat={(botId) => {
            void s.newChat("bot_personal", { botId });
            input.current?.focus();
          }}
          onAddProjectFolder={() => void s.addProjectFolder()}
          onRemoveProjectFolder={(path) => void s.removeProjectFolder(path)}
          onOpenSearch={() => {
            setSearchOpen(true);
            setCollapsed(window.matchMedia("(max-width: 900px)").matches);
          }}
          onOpenMemory={openMemory}
          onOpenConversation={(c) => void openConversation(c)}
          onRequestDelete={(id, trigger) => {
            deleteTrigger.current = trigger;
            setDeleteId(id);
          }}
          onOpenSettings={(view = "appearance") => {
            setSettingsView(view);
            setSettings(true);
          }}
          onToggleTheme={(origin) =>
            transitionTheme(
              actualTheme === "dark" ? "light" : "dark",
              (next) => s.setTheme(next),
              origin,
            )
          }
        />

        <div
          className={`v2-sidebar-resizer ${collapsed ? "is-hidden" : ""} ${sidebarResizing ? "is-dragging" : ""}`}
          role="separator"
          aria-orientation="vertical"
          aria-label="调整左侧栏宽度"
          aria-valuemin={SIDEBAR_MIN_WIDTH}
          aria-valuemax={SIDEBAR_MAX_WIDTH}
          aria-valuenow={sidebarWidth}
          tabIndex={collapsed ? -1 : 0}
          title="拖拽调整侧栏宽度（双击恢复默认）"
          onPointerDown={startSidebarResize}
          onDoubleClick={() => updateSidebarWidth(SIDEBAR_DEFAULT_WIDTH)}
          onKeyDown={(e) => {
            if (e.key === "ArrowLeft") {
              e.preventDefault();
              updateSidebarWidth(sidebarWidth - 16);
            } else if (e.key === "ArrowRight") {
              e.preventDefault();
              updateSidebarWidth(sidebarWidth + 16);
            } else if (e.key === "Home") {
              e.preventDefault();
              updateSidebarWidth(SIDEBAR_DEFAULT_WIDTH);
            }
          }}
        />

        <main
          className={`v2-center-stage main-panel ${messages.length ? "has-messages" : "is-empty"} ${!appearance.activeAppearance ? `texture-${canvasTexture}` : ""}`}
          inert={sidebarOverlay}
        >
          {!desktop && (
            <div className="v2-banner-preview">
              浏览器仅用于界面预览。请打开 Windows 应用，通过本机 Claude Code 开始工作。
            </div>
          )}
          {s.error && (
            <div className="v2-global-error" role="alert">
              <AlertCircle size={15} />
              <span>{s.error}</span>
              <button
                type="button"
                className="v2-icon-btn"
                aria-label="关闭提示"
                onClick={() => useChat.setState({ error: null })}
              >
                <X size={14} />
              </button>
            </div>
          )}

          <PlanBar key={s.current} messages={messages} running={!!currentActive} />
          <MessageList
            scrollerRef={scroller}
            messages={messages}
            currentBot={currentBot}
            currentBotId={s.currentBotId}
            isRunning={!!currentActive}
            older={older}
            loadingOlder={loadingOlder}
            copiedId={copied}
            addAttachmentsEnabled={addAttachmentsEnabled}
            modeSwitchBusy={modeSwitchBusy}
            retryableTurn={retryableTurn}
            mediaJobs={media.jobs}
            onRefreshMedia={media.refresh}
            onScroll={() => {
              const el = scroller.current;
              if (el)
                setAtBottom(
                  el.scrollHeight - el.scrollTop - el.clientHeight < 70,
                );
            }}
            onLoadOlder={() => void loadOlder()}
            onPickSuggestion={(prompt) => {
              s.setDraft(prompt);
              input.current?.focus();
            }}
            onPreviewAttachment={(selection) =>
              setPreview({ ...selection, scope })
            }
            onOpenAttachment={(location) => void openAttachment(location)}
            onReferenceAttachment={(conversationId, attachment) => {
              s.referenceAttachment(conversationId, attachment);
              input.current?.focus();
            }}
            onCopy={(m) => void copyMessage(m)}
            onRetryTurn={(userId) => void s.retryAttachmentTurn(userId)}
          />

          {delegationParent && (
            <DelegationPanel key={delegationParent} locale={locale} tasks={tasks} candidates={candidates}
              onOpen={(id) => void (async () => {
                if (!useChat.getState().conversations.some((entry) => entry.id === id)) await s.refresh();
                await s.open(id);
              })()}
              onReview={s.reviewMemoryCandidate} />
          )}

          <Composer
            inputRef={input}
            sessionKind={sessionKind}
            hasMessages={messages.length > 0}
            atBottom={atBottom}
            onScrollBottom={() => {
              setAtBottom(true);
              scroller.current?.scrollTo({
                top: scroller.current.scrollHeight,
                behavior: "smooth",
              });
            }}
            currentBot={currentBot}
            draft={draft}
            attachmentDraftId={attachmentDraft?.id}
            attachments={attachments}
            attachmentLocked={attachmentLocked}
            addAttachmentsEnabled={addAttachmentsEnabled}
            dragActive={dragActive}
            canSend={canSend}
            modeSwitchBusy={modeSwitchBusy}
            modelSwitchBusy={!!currentActive || models.modelBusy}
            agentModels={models.agentModels}
            hinoCoreModelId={personal ? models.hinoCoreModelId : null}
            onLegacyAttachmentSubmit={personal && canSend && (attachments.some((item) => item.state === "ready")
              || messages.some((message) => !!message.attachments?.length))
              ? () => void s.send(undefined, undefined, true) : undefined}
            magpieStatus={models.magpieStatus}
            magpieLoading={models.magpieLoading}
            onRefreshMagpie={models.refreshMagpie}
            onActivateAgentModel={models.activateAgentModel}
            onSelectMagpieModel={models.selectMagpieModel}
            onOpenSettings={(view) => {
              setSettingsView(view);
              setSettings(true);
            }}
            onOpenPersona={() => setBotEditor(s.currentBotId)}
            onOpenWorkspace={() => {
          if (sessionKind === "agent_task") {
            setWorkspaceOpen(true);
          } else if (s.currentBotId !== "hino") {
            setBotEditor(s.currentBotId);
          } else {
            setSettingsView("appearance");
            setSettings(true);
          }
        }}
            onPreviewAttachment={(selection) =>
              setPreview({ ...selection, scope })
            }
            onSubmit={() => {
              if (canSend) void s.send();
            }}
          />
        </main>

        <WorkbenchPanel
          conversationId={s.current}
          botId={s.currentBotId}
          isRunning={!!currentActive}
          messages={messages}
          artifacts={artifacts}
          containerRef={workspaceBodyRef}
        />
      </div>

      {previewOpen && preview && (
        <AttachmentPreviewDialog
          selection={preview}
          onClose={() => setPreview(null)}
        />
      )}
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        bots={s.bots}
        conversations={s.conversations}
        currentBotId={s.currentBotId}
        actualTheme={actualTheme}
        onNewChat={() => {
          void s.newChat();
          input.current?.focus();
        }}
        onSelectBot={(id) => void s.enterBot(id)}
        onOpenConversation={(c) => void openConversation(c)}
        onOpenFullSearch={() => setSearchOpen(true)}
        onOpenWorkspace={() => {
          if (sessionKind === "agent_task") {
            setWorkspaceOpen(true);
          } else if (s.currentBotId !== "hino") {
            setBotEditor(s.currentBotId);
          } else {
            setSettingsView("appearance");
            setSettings(true);
          }
        }}
        onOpenMemory={openMemory}
        onOpenSettings={() => {
          setSettingsView("agent");
          setSettings(true);
        }}
        onToggleTheme={() =>
          transitionTheme(
            actualTheme === "dark" ? "light" : "dark",
            (next) => s.setTheme(next),
          )
        }
        onToggleWorkbench={() => useWorkbench.getState().toggle()}
      />
      <ConversationSearch
        open={searchOpen}
        onClose={() => setSearchOpen(false)}
      />
      <Settings
        open={settings}
        initialView={settingsView}
        onOpenAutomationConversation={async (id) => {
          if (!useChat.getState().conversations.some((entry) => entry.id === id)) await s.refresh();
          const entry = useChat.getState().conversations.find((entry) => entry.id === id);
          if (!entry) throw new Error(t(locale, "auto.openMissing"));
          await openConversation(entry);
          setSettings(false);
        }}
        onClose={() => setSettings(false)}
      />
      <BotEditor
        open={botEditor !== null}
        bot={s.bots.find((b) => b.id === botEditor)}
        onClose={() => setBotEditor(null)}
      />
      <WorkspaceDialog open={workspaceOpen} onOpenChange={setWorkspaceOpen} />
      <DeleteConversationDialog
        deleteId={deleteId}
        triggerRef={deleteTrigger}
        fallbackFocusRef={input}
        onClose={() => setDeleteId(null)}
        onConfirmDelete={(id) => s.remove(id)}
      />
    </div>
  );
}
