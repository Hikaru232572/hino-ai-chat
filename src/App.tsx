import { useEffect, useRef, useState, type CSSProperties } from "react";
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
import MessageList from "./components/chat/MessageList";
import WorkspaceDialog from "./components/chat/WorkspaceDialog";
import ConversationSearch from "./components/ConversationSearch";
import DeleteConversationDialog from "./components/layout/DeleteConversationDialog";
import PluginBackground from "./components/layout/PluginBackground";
import Sidebar from "./components/layout/Sidebar";
import Topbar from "./components/layout/Topbar";
import { useConversationMediaJobs } from "./components/MediaJobCards";
import Settings from "./components/Settings";
import WindowControls from "./components/WindowControls";
import WorkbenchPanel, {
  useConversationArtifacts,
} from "./components/workbench/WorkbenchPanel";
import {
  useAgentModels,
  useCodexTaskSync,
  usePluginAppearance,
  useThemeSync,
} from "./hooks/useAppShell";
import { useNativeFileDrop } from "./nativeFileDrop";
import {
  MAX_DRAFT_ATTACHMENTS,
  retryableAttachmentTurn,
} from "./state/attachments";
import { draftKey, useChat } from "./state/chat";
import { useWorkbench } from "./state/workbench";
import type { AttachmentLocation, Message } from "./types";

type SettingsView = "appearance" | "agent" | "providers" | "plugins" | "memory";

export default function App() {
  const s = useChat();
  const [settings, setSettings] = useState(false);
  const [settingsView, setSettingsView] = useState<SettingsView>("appearance");
  const [searchOpen, setSearchOpen] = useState(false);
  const [workspaceOpen, setWorkspaceOpen] = useState(false);
  const [botEditor, setBotEditor] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState(
    () => window.matchMedia("(max-width: 900px)").matches,
  );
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
      if (document.querySelector('[role="dialog"], [role="alertdialog"]')) return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        void useChat.getState().newChat();
        input.current?.focus();
      }
      if (event.key === "Escape" && window.matchMedia("(max-width: 900px)").matches)
        closeSidebar();
    };
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, []);

  const openMemory = () => {
    if (window.matchMedia("(max-width: 900px)").matches) setCollapsed(true);
    setSettingsView("memory");
    setSettings(true);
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
      if (useChat.getState().navVersion !== navigation || !useChat.getState().conversations.some((c) => c.id === target)) return;
      if (rows.length === 0) setOlder(true);
      else {
        useChat.setState((v) => ({
          messages: {
            ...v.messages,
            [target]: [...rows.filter((m) => !(v.messages[target] ?? []).some((o) => o.id === m.id)), ...(v.messages[target] ?? [])],
          },
        }));
        requestAnimationFrame(() => {
          if (scroller.current && useChat.getState().navVersion === navigation)
            scroller.current.scrollTop = scroller.current.scrollHeight - h;
        });
      }
    } catch (e) {
      if (useChat.getState().navVersion === navigation) useChat.setState({ error: String(e) });
    } finally {
      setLoadingOlder(false);
    }
  };

  const pluginStyle = appearance.activeAppearance
    ? ({
        "--plugin-panel-alpha": `${appearance.activeAppearance.panelAlpha}%`,
        "--plugin-panel-blur": `${appearance.activeAppearance.panelBlur}px`,
      } as CSSProperties)
    : undefined;

  return (
    <div
      className={`app-shell ${desktop ? "native-shell" : ""} ${collapsed ? "sidebar-collapsed" : ""} ${appearance.activeAppearance ? "has-plugin-appearance" : ""}`}
      style={pluginStyle}
    >
      <PluginBackground
        pluginAppearance={appearance.pluginAppearance}
        activeAppearance={appearance.activeAppearance}
        appearanceKey={appearance.appearanceKey}
        failureMessage={appearance.failureMessage}
        onSurfaceError={appearance.reportError}
      />
      <WindowControls />
      {!collapsed && (
        <button className="sidebar-backdrop" aria-label="关闭侧栏" onClick={closeSidebar} />
      )}
      <Sidebar
        collapsed={collapsed}
        closeButtonRef={sidebarCloseButton}
        conversations={conversations}
        currentConversationId={s.current}
        activeConversationIds={activeConversationIds}
        pendingPermissionConversationIds={pendingPermissionConversationIds}
        hasActiveAgentModel={models.agentModels.some((model) => model.active)}
        actualTheme={actualTheme}
        onNewChat={() => void s.newChat()}
        onClose={closeSidebar}
        onOpenSearch={() => {
          setSearchOpen(true);
          setCollapsed(window.matchMedia("(max-width: 900px)").matches);
        }}
        onOpenMemory={openMemory}
        onOpenConversation={(id) => void s.open(id)}
        onRequestDelete={(id, trigger) => {
          deleteTrigger.current = trigger;
          setDeleteId(id);
        }}
        onOpenSettings={() => { setSettingsView("appearance"); setSettings(true); }}
        onToggleTheme={() => s.setTheme(actualTheme === "dark" ? "light" : "dark")}
      />
      <main className={`main-panel ${messages.length ? "has-messages" : "is-empty"}`} inert={sidebarOverlay}>
        <Topbar
          collapsed={collapsed}
          openButtonRef={sidebarOpenButton}
          bots={s.bots}
          currentBot={currentBot}
          currentBotId={s.currentBotId}
          deletingBots={s.deletingBots}
          conversationTitle={conversations.find((c) => c.id === s.current)?.title}
          onExpandSidebar={() => setCollapsed(false)}
          onSelectBot={(id) => void s.enterBot(id)}
          onEditBot={(id) => setBotEditor(id)}
          onCreateBot={() => setBotEditor("new")}
          onOpenMemory={openMemory}
          rightSlot={
            <button
              type="button"
              className={`topbar-memory topbar-workbench ${workbenchOpen ? "active" : ""}`}
              aria-label="工作台"
              aria-pressed={workbenchOpen}
              onClick={() => useWorkbench.getState().toggle()}
            >
              {workbenchOpen ? (
                <PanelRightClose size={16} />
              ) : (
                <PanelRightOpen size={16} />
              )}
              <span>工作台</span>
              {artifacts.length > 0 && (
                <em className="topbar-badge">{artifacts.length}</em>
              )}
            </button>
          }
        />
        {!desktop && (
          <div className="preview-banner">
            浏览器仅用于界面预览。请打开 Windows 应用，通过本机 Claude Code 开始聊天。
          </div>
        )}
        {s.error && (
          <div className="global-error" role="alert">
            <AlertCircle size={17} />
            <span>{s.error}</span>
            <button className="icon-button" aria-label="关闭提示" onClick={() => useChat.setState({ error: null })}>
              <X size={16} />
            </button>
          </div>
        )}
        <div
          className={`workspace-body ${workbenchOpen ? "workbench-open" : ""}`}
          ref={workspaceBodyRef}
        >
          <div className="chat-stage">
            <MessageList
              scrollerRef={scroller}
              messages={messages}
              currentBot={currentBot}
              currentBotId={s.currentBotId}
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
                if (el) setAtBottom(el.scrollHeight - el.scrollTop - el.clientHeight < 70);
              }}
              onLoadOlder={() => void loadOlder()}
              onPreviewAttachment={(selection) => setPreview({ ...selection, scope })}
              onOpenAttachment={(location) => void openAttachment(location)}
              onReferenceAttachment={(conversationId, attachment) => {
                s.referenceAttachment(conversationId, attachment);
                input.current?.focus();
              }}
              onCopy={(m) => void copyMessage(m)}
              onRetryTurn={(userId) => void s.retryAttachmentTurn(userId)}
            />
            <Composer
              inputRef={input}
              hasMessages={messages.length > 0}
              atBottom={atBottom}
              onScrollBottom={() => {
                setAtBottom(true);
                scroller.current?.scrollTo({ top: scroller.current.scrollHeight, behavior: "smooth" });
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
              agentModels={models.agentModels}
              magpieStatus={models.magpieStatus}
              magpieLoading={models.magpieLoading}
              onRefreshMagpie={models.refreshMagpie}
              onActivateAgentModel={models.activateAgentModel}
              onSelectMagpieModel={models.selectMagpieModel}
              onOpenSettings={(view) => { setSettingsView(view); setSettings(true); }}
              onOpenPersona={() => setBotEditor(s.currentBotId)}
              onOpenWorkspace={() => setWorkspaceOpen(true)}
              onPreviewAttachment={(selection) => setPreview({ ...selection, scope })}
              onSubmit={() => { if (canSend) void s.send(); }}
            />
          </div>
          <WorkbenchPanel
            conversationId={s.current}
            botId={s.currentBotId}
            messages={messages}
            artifacts={artifacts}
            containerRef={workspaceBodyRef}
          />
        </div>
      </main>
      {previewOpen && preview && <AttachmentPreviewDialog selection={preview} onClose={() => setPreview(null)} />}
      <ConversationSearch open={searchOpen} onClose={() => setSearchOpen(false)} />
      <Settings open={settings} initialView={settingsView} onClose={() => setSettings(false)} />
      <BotEditor open={botEditor !== null} bot={s.bots.find((b) => b.id === botEditor)} onClose={() => setBotEditor(null)} />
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
