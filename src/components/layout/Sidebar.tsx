import { useMemo, useState, type CSSProperties, type RefObject } from "react";
import {
  Blocks,
  BookOpen,
  ChevronRight,
  Folder,
  FolderOpen,
  FolderPlus,
  Lock,
  MessageSquare,
  Moon,
  Pencil,
  Pin,
  Plus,
  Search,
  Settings as SettingsIcon,
  Sun,
  Trash2,
  X,
} from "lucide-react";
import { version as appVersion } from "../../../package.json";
import { desktop } from "../../bridge";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import type { Bot, Conversation, SessionKind } from "../../types";
import BotAvatar from "../BotAvatar";
import HinoMark from "../common/HinoMark";

const devLane =
  import.meta.env.DEV && (import.meta.env.VITE_HINO_DEV_LANE || "dev");

const PINNED_KEY = "hino:v2:pinned-tasks";
const COLLAPSED_FOLDERS_KEY = "hino:v2:collapsed-folders";

function readStringSet(key: string): Set<string> {
  if (typeof window === "undefined") return new Set();
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return new Set();
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed)
      ? new Set(parsed.filter((item): item is string => typeof item === "string"))
      : new Set();
  } catch {
    return new Set();
  }
}

function writeStringSet(key: string, values: Set<string>) {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(key, JSON.stringify([...values]));
  } catch {
    // ignore storage quota failures
  }
}

function normalizeFolderKey(path: string): string {
  const trimmed = path.trim().replace(/[\\/]+$/, "");
  return trimmed.toLowerCase();
}

export function folderDisplayName(path: string): string {
  const trimmed = path.trim().replace(/[\\/]+$/, "");
  const parts = trimmed.split(/[\\/]/).filter(Boolean);
  return parts.pop() ?? trimmed;
}

export interface ProjectFolderGroup {
  key: string;
  path: string | null;
  label: string;
  saved: boolean;
  tasks: Conversation[];
}

export function buildProjectGroups(
  projectFolders: string[],
  allConversations: Conversation[],
  defaultLabel: string,
): ProjectFolderGroup[] {
  const agentTasks = allConversations.filter(
    (c) => c.sessionKind === "agent_task",
  );
  const groups = new Map<string, ProjectFolderGroup>();

  for (const raw of projectFolders) {
    const path = raw.trim();
    if (!path) continue;
    const key = normalizeFolderKey(path);
    if (!groups.has(key)) {
      groups.set(key, {
        key,
        path,
        label: folderDisplayName(path),
        saved: true,
        tasks: [],
      });
    }
  }

  const defaultTasks: Conversation[] = [];
  for (const task of agentTasks) {
    const path = task.workspace?.trim();
    if (!path) {
      defaultTasks.push(task);
      continue;
    }
    const key = normalizeFolderKey(path);
    const existing = groups.get(key);
    if (existing) {
      existing.tasks.push(task);
    } else {
      groups.set(key, {
        key,
        path,
        label: folderDisplayName(path),
        saved: false,
        tasks: [task],
      });
    }
  }

  const ordered = [...groups.values()];
  if (defaultTasks.length > 0) {
    ordered.push({
      key: "__default__",
      path: null,
      label: defaultLabel,
      saved: false,
      tasks: defaultTasks,
    });
  }
  return ordered;
}

export interface SidebarProps {
  collapsed: boolean;
  width?: number;
  resizing?: boolean;
  closeButtonRef: RefObject<HTMLButtonElement | null>;
  bots: Bot[];
  currentBotId: string;
  sessionKind?: SessionKind;
  deletingBots: string[];
  conversations: Conversation[];
  allConversations: Conversation[];
  projectFolders?: string[];
  currentConversationId: string | null;
  activeConversationIds: string[];
  pendingPermissionConversationIds: string[];
  hasActiveAgentModel: boolean;
  actualTheme: "light" | "dark";
  onSelectBot: (botId: string) => void;
  onEditBot: (botId: string) => void;
  onCreateBot: () => void;
  onNewChat: (workspace?: string | null) => void;
  onNewBotChat?: (botId: string) => void;
  onAddProjectFolder?: () => void;
  onRemoveProjectFolder?: (path: string) => void;
  onOpenSearch: () => void;
  onOpenMemory: () => void;
  onOpenConversation: (conversation: Conversation) => void;
  onRequestDelete: (id: string, trigger: HTMLButtonElement) => void;
  onOpenSettings: (view?: "appearance" | "agent" | "plugins" | "memory") => void;
  onToggleTheme: (origin?: HTMLElement | null) => void;
}

export default function Sidebar({
  collapsed,
  width,
  resizing = false,
  closeButtonRef,
  bots,
  currentBotId,
  sessionKind = "hino_personal",
  deletingBots,
  allConversations,
  projectFolders = [],
  currentConversationId,
  activeConversationIds,
  pendingPermissionConversationIds,
  hasActiveAgentModel,
  actualTheme,
  onSelectBot,
  onEditBot,
  onCreateBot,
  onNewChat,
  onNewBotChat,
  onAddProjectFolder,
  onRemoveProjectFolder,
  onOpenSearch,
  onOpenMemory,
  onOpenConversation,
  onRequestDelete,
  onOpenSettings,
  onToggleTheme,
}: SidebarProps) {
  const locale = useLocale((s) => s.locale);
  const [pinnedTasks, setPinnedTasks] = useState<Set<string>>(() =>
    readStringSet(PINNED_KEY),
  );
  const [collapsedFolders, setCollapsedFolders] = useState<Set<string>>(() =>
    readStringSet(COLLAPSED_FOLDERS_KEY),
  );
  const [expandedBots, setExpandedBots] = useState<Record<string, boolean>>({});

  const subBots = useMemo(
    () => bots.filter((b) => b.id !== "hino"),
    [bots],
  );

  const subBotConversations = useMemo(() => {
    const byBot = new Map<string, Conversation[]>();
    for (const c of allConversations) {
      if (c.botId === "hino" || c.sessionKind === "agent_task") continue;
      const list = byBot.get(c.botId) ?? [];
      list.push(c);
      byBot.set(c.botId, list);
    }
    return byBot;
  }, [allConversations]);

  const projectGroups = useMemo(
    () =>
      buildProjectGroups(
        projectFolders,
        allConversations,
        t(locale, "sidebar.defaultFolder"),
      ),
    [projectFolders, allConversations, locale],
  );

  const sortTasks = (items: Conversation[]) =>
    [...items].sort((a, b) => {
      const aPinned = pinnedTasks.has(a.id) ? 1 : 0;
      const bPinned = pinnedTasks.has(b.id) ? 1 : 0;
      if (aPinned !== bPinned) return bPinned - aPinned;
      const aHot =
        pendingPermissionConversationIds.includes(a.id) ||
        activeConversationIds.includes(a.id)
          ? 1
          : 0;
      const bHot =
        pendingPermissionConversationIds.includes(b.id) ||
        activeConversationIds.includes(b.id)
          ? 1
          : 0;
      if (aHot !== bHot) return bHot - aHot;
      return 0;
    });

  const togglePin = (id: string) => {
    setPinnedTasks((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      writeStringSet(PINNED_KEY, next);
      return next;
    });
  };

  const toggleFolder = (key: string) => {
    setCollapsedFolders((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      writeStringSet(COLLAPSED_FOLDERS_KEY, next);
      return next;
    });
  };

  const ensureFolderOpen = (key: string) => {
    setCollapsedFolders((prev) => {
      if (!prev.has(key)) return prev;
      const next = new Set(prev);
      next.delete(key);
      writeStringSet(COLLAPSED_FOLDERS_KEY, next);
      return next;
    });
  };

  const activeCount = activeConversationIds.length;
  const hinoSelected = currentBotId === "hino" && sessionKind === "hino_personal";

  const sidebarStyle =
    !collapsed && typeof width === "number"
      ? ({ "--sidebar-width": `${width}px` } as CSSProperties)
      : undefined;

  return (
    <aside
      className={`v2-sidebar ${collapsed ? "is-collapsed" : ""} ${resizing ? "is-resizing" : ""}`}
      style={sidebarStyle}
      aria-label={t(locale, "sidebar.navLabel")}
      inert={collapsed}
    >
      <div className="v2-sidebar-scroll">
        {/* Pinned Master Anchor: Hino (Dot-mode sole entry for Hino personal chat) */}
        <div
          role="button"
          tabIndex={0}
          className={`v2-hino-anchor ${hinoSelected ? "is-selected" : ""}`}
          onClick={() => {
            onSelectBot("hino");
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              onSelectBot("hino");
            }
          }}
        >
          <div className="v2-hino-anchor-main">
            <span className="v2-hino-mark-badge is-animated">
              <HinoMark size={26} animated />
            </span>
            <div className="v2-hino-anchor-text">
              <div className="v2-hino-anchor-title">
                <span>Hino</span>
                <span
                  className="v2-lock-icon"
                  title={t(locale, "sidebar.masterLock")}
                >
                  <Lock size={10} />
                </span>
                {devLane && <em className="v2-dev-pill">{devLane}</em>}
              </div>
              <div className="v2-hino-anchor-sub">{t(locale, "sidebar.masterSub")}</div>
            </div>
          </div>
          <button
            type="button"
            ref={closeButtonRef}
            className="v2-anchor-gear"
            title={t(locale, "sidebar.manageMemory")}
            aria-label={t(locale, "sidebar.manageMemory")}
            onClick={(e) => {
              e.stopPropagation();
              onOpenMemory();
            }}
          >
            <SettingsIcon size={13} />
          </button>
        </div>

        {/* Quick Actions Row */}
        <div className="v2-quick-row">
          <button
            type="button"
            className="v2-new-task-btn"
            title={t(locale, "sidebar.newTaskTitle")}
            onClick={() => onNewChat(null)}
          >
            <Plus size={14} />
            <span>{t(locale, "sidebar.newTask")}</span>
          </button>
          <button
            type="button"
            className="memory-entry"
            title={t(locale, "sidebar.memoryTitle")}
            onClick={onOpenMemory}
          >
            <BookOpen size={14} />
            <span>{t(locale, "topbar.memory")}</span>
          </button>
        </div>

        {/* Sub-Bots Section (Agent mode, expandable per-bot chat list) */}
        <section className="v2-sidebar-section" aria-label="子专员">
          <div className="v2-section-head">
            <span className="mono-label">BOTS</span>
            <button
              type="button"
              className="v2-tiny-btn"
              title="新建子专员 Bot"
              aria-label="新建子专员"
              onClick={onCreateBot}
            >
              <Plus size={13} />
            </button>
          </div>
          {subBots.length === 0 ? (
            <button
              type="button"
              className="v2-subbot-empty"
              onClick={onCreateBot}
            >
              <Plus size={12} />
              <span>{t(locale, "sidebar.addBot")}</span>
            </button>
          ) : (
            <div className="v2-subbot-list">
              {subBots.map((bot) => {
                const selected =
                  bot.id === currentBotId && sessionKind === "bot_personal";
                const botChats = sortTasks(subBotConversations.get(bot.id) ?? []);
                const isExpanded = expandedBots[bot.id] ?? selected;
                return (
                  <div key={bot.id} className="v2-tree-group">
                    <div
                      className={`v2-subbot-row ${selected && !currentConversationId ? "is-selected" : ""}`}
                    >
                      <button
                        type="button"
                        className="v2-subbot-open"
                        disabled={deletingBots.includes(bot.id)}
                        title={
                          bot.workspace
                            ? `${bot.name} · ${bot.workspace}`
                            : bot.name
                        }
                        onClick={() => {
                          if (selected && botChats.length > 0) {
                            setExpandedBots((prev) => ({
                              ...prev,
                              [bot.id]: !isExpanded,
                            }));
                          } else {
                            setExpandedBots((prev) => ({
                              ...prev,
                              [bot.id]: true,
                            }));
                            onSelectBot(bot.id);
                          }
                        }}
                      >
                        {botChats.length > 0 && (
                          <span
                            className={`v2-tree-chev ${isExpanded ? "is-open" : ""}`}
                            aria-hidden="true"
                          >
                            <ChevronRight size={11} />
                          </span>
                        )}
                        <BotAvatar bot={bot} />
                        <span className="v2-subbot-name">{bot.name}</span>
                      </button>
                      {onNewBotChat && (
                        <button
                          type="button"
                          className="v2-row-hover-btn"
                          title={t(locale, "sidebar.newBotChat")}
                          aria-label={`${bot.name} ${t(locale, "sidebar.newBotChat")}`}
                          onClick={() => {
                            setExpandedBots((prev) => ({
                              ...prev,
                              [bot.id]: true,
                            }));
                            onNewBotChat(bot.id);
                          }}
                        >
                          <Plus size={12.5} />
                        </button>
                      )}
                      <button
                        type="button"
                        className="v2-row-hover-btn"
                        title={`编辑 ${bot.name}`}
                        aria-label={`编辑 ${bot.name}`}
                        onClick={() => onEditBot(bot.id)}
                      >
                        <Pencil size={12} />
                      </button>
                    </div>

                    {botChats.length > 0 && (
                      <div
                        className={`v2-tree-collapse ${isExpanded ? "is-open" : ""}`}
                        aria-hidden={!isExpanded}
                        inert={!isExpanded}
                      >
                        <div className="v2-tree-collapse-inner">
                          <div className="v2-tree-children">
                            {botChats.map((c, idx) => {
                              const isPending =
                                pendingPermissionConversationIds.includes(c.id);
                              const isRunning = activeConversationIds.includes(
                                c.id,
                              );
                              const isSelected = c.id === currentConversationId;
                              return (
                                <div
                                  key={c.id}
                                  className={`v2-task-item v2-tree-task v2-cascade-item ${isSelected ? "is-selected" : ""}`}
                                  style={
                                    {
                                      "--stagger-index": Math.min(idx, 12),
                                    } as CSSProperties
                                  }
                                >
                                  <button
                                    type="button"
                                    className="v2-task-open"
                                    onClick={() => onOpenConversation(c)}
                                  >
                                    <span
                                      className={`v2-task-dot ${
                                        isPending
                                          ? "is-pending"
                                          : isRunning
                                            ? "is-running"
                                            : "is-tree-bullet"
                                      }`}
                                      title={
                                        isPending
                                          ? t(locale, "sidebar.waitingApproval")
                                          : isRunning
                                            ? t(locale, "sidebar.running")
                                            : undefined
                                      }
                                    />
                                    <span className="v2-task-title">
                                      {c.title}
                                    </span>
                                  </button>
                                  <button
                                    type="button"
                                    className="v2-row-hover-btn v2-task-delete"
                                    title={t(locale, "sidebar.delete")}
                                    aria-label={`删除 ${c.title}`}
                                    onClick={(e) =>
                                      onRequestDelete(c.id, e.currentTarget)
                                    }
                                  >
                                    <Trash2 size={12.5} />
                                  </button>
                                </div>
                              );
                            })}
                          </div>
                        </div>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </section>

        {/* Codex-Style Project Folder Tree (Agent Tasks ONLY; Hino personal excluded) */}
        <section
          className="v2-sidebar-section v2-tasks-section"
          aria-label={t(locale, "sidebar.projects")}
        >
          <div className="v2-section-head">
            <div className="v2-section-head-left">
              <span className="mono-label">
                {t(locale, "sidebar.projects")}
              </span>
              {activeCount > 0 && (
                <span
                  className="v2-active-badge"
                  title={`${activeCount} 个任务运行中`}
                >
                  {activeCount}
                </span>
              )}
            </div>
            <div className="v2-section-head-actions">
              {desktop && onAddProjectFolder && (
                <button
                  type="button"
                  className="v2-tiny-btn"
                  title={t(locale, "sidebar.addProject")}
                  aria-label={t(locale, "sidebar.addProject")}
                  onClick={onAddProjectFolder}
                >
                  <FolderPlus size={13} />
                </button>
              )}
              <button
                type="button"
                className="v2-tiny-btn"
                title={t(locale, "sidebar.newTaskTitle")}
                aria-label={t(locale, "sidebar.newTask")}
                onClick={() => onNewChat(null)}
              >
                <Plus size={13} />
              </button>
            </div>
          </div>

          <nav className="v2-project-tree" aria-label={t(locale, "sidebar.projects")}>
            {projectGroups.length > 0 ? (
              projectGroups.map((group) => {
                const isOpen = !collapsedFolders.has(group.key);
                const sorted = sortTasks(group.tasks);
                return (
                  <div key={group.key} className="v2-folder-group">
                    <div className={`v2-folder-row ${isOpen ? "is-open" : ""}`}>
                      <button
                        type="button"
                        className="v2-folder-toggle"
                        aria-expanded={isOpen}
                        title={group.path ?? group.label}
                        onClick={() => toggleFolder(group.key)}
                      >
                        {isOpen ? (
                          <FolderOpen size={14} className="v2-folder-icon is-open" />
                        ) : (
                          <Folder size={14} className="v2-folder-icon" />
                        )}
                        <span className="v2-folder-name">{group.label}</span>
                      </button>
                      <button
                        type="button"
                        className="v2-row-hover-btn"
                        title={t(locale, "sidebar.newTaskInFolder")}
                        aria-label={`${group.label} ${t(locale, "sidebar.newTaskInFolder")}`}
                        onClick={() => {
                          ensureFolderOpen(group.key);
                          onNewChat(group.path);
                        }}
                      >
                        <Plus size={12.5} />
                      </button>
                      {group.saved && group.path && onRemoveProjectFolder && (
                        <button
                          type="button"
                          className="v2-row-hover-btn"
                          title={t(locale, "sidebar.removeFolder")}
                          aria-label={`${t(locale, "sidebar.removeFolder")} ${group.label}`}
                          onClick={() => onRemoveProjectFolder(group.path!)}
                        >
                          <X size={12} />
                        </button>
                      )}
                    </div>

                    <div
                      className={`v2-tree-collapse ${isOpen ? "is-open" : ""}`}
                      aria-hidden={!isOpen}
                      inert={!isOpen}
                    >
                      <div className="v2-tree-collapse-inner">
                        <div className="v2-tree-children">
                          {sorted.length > 0 ? (
                            sorted.map((c, idx) => {
                              const isPending =
                                pendingPermissionConversationIds.includes(c.id);
                              const isRunning = activeConversationIds.includes(
                                c.id,
                              );
                              const isSelected = c.id === currentConversationId;
                              const isPinned = pinnedTasks.has(c.id);
                              return (
                                <div
                                  key={c.id}
                                  className={`v2-task-item v2-tree-task v2-cascade-item ${isSelected ? "is-selected" : ""}`}
                                  style={
                                    {
                                      "--stagger-index": Math.min(idx, 12),
                                    } as CSSProperties
                                  }
                                >
                                  <button
                                    type="button"
                                    className="v2-task-open"
                                    onClick={() => onOpenConversation(c)}
                                  >
                                    <span
                                      className={`v2-task-dot ${
                                        isPending
                                          ? "is-pending"
                                          : isRunning
                                            ? "is-running"
                                            : "is-tree-bullet"
                                      }`}
                                      title={
                                        isPending
                                          ? t(locale, "sidebar.waitingApproval")
                                          : isRunning
                                            ? t(locale, "sidebar.running")
                                            : undefined
                                      }
                                    />
                                    <span className="v2-task-title">
                                      {c.title}
                                    </span>
                                  </button>
                                  <button
                                    type="button"
                                    className={`v2-row-hover-btn v2-task-pin ${isPinned ? "is-pinned" : ""}`}
                                    title={
                                      isPinned
                                        ? t(locale, "sidebar.unpinTask")
                                        : t(locale, "sidebar.pinTask")
                                    }
                                    aria-label={
                                      isPinned
                                        ? t(locale, "sidebar.unpinTask")
                                        : t(locale, "sidebar.pinTask")
                                    }
                                    onClick={() => togglePin(c.id)}
                                  >
                                    <Pin size={11.5} />
                                  </button>
                                  <button
                                    type="button"
                                    className="v2-row-hover-btn v2-task-delete"
                                    title={t(locale, "sidebar.delete")}
                                    aria-label={`删除 ${c.title}`}
                                    onClick={(e) =>
                                      onRequestDelete(c.id, e.currentTarget)
                                    }
                                  >
                                    <Trash2 size={12.5} />
                                  </button>
                                </div>
                              );
                            })
                          ) : (
                            <button
                              type="button"
                              className="v2-folder-empty-btn v2-cascade-item"
                              style={{ "--stagger-index": 0 } as CSSProperties}
                              onClick={() => onNewChat(group.path)}
                            >
                              {t(locale, "sidebar.emptyFolder")}
                            </button>
                          )}
                        </div>
                      </div>
                    </div>
                  </div>
                );
              })
            ) : (
              <div className="v2-task-empty">
                <MessageSquare size={17} />
                <p>{t(locale, "sidebar.emptyTasks")}</p>
                {desktop && onAddProjectFolder && (
                  <button
                    type="button"
                    className="v2-subbot-empty v2-add-folder-cta"
                    onClick={onAddProjectFolder}
                  >
                    <FolderPlus size={12.5} />
                    <span>{t(locale, "sidebar.addProject")}</span>
                  </button>
                )}
              </div>
            )}
          </nav>
        </section>
      </div>

      {/* Bottom Minimalist Dock */}
      <footer className="v2-sidebar-dock">
        <div className="v2-dock-icons">
          <button
            type="button"
            className="v2-icon-btn"
            title="全文搜索历史对话"
            aria-label="搜索对话"
            onClick={onOpenSearch}
          >
            <Search size={14.5} />
          </button>
          <button
            type="button"
            className="v2-icon-btn"
            title="插件与外观扩展"
            aria-label="插件管理"
            onClick={() => onOpenSettings("plugins")}
          >
            <Blocks size={14.5} />
          </button>
          <button
            type="button"
            className="v2-icon-btn v2-settings-btn"
            title={
              hasActiveAgentModel
                ? "模型与设置（已配置）"
                : "模型与设置（待配置）"
            }
            aria-label="设置与模型"
            onClick={() => onOpenSettings("agent")}
          >
            <SettingsIcon size={14.5} />
            <span
              className={`v2-model-status-dot ${hasActiveAgentModel ? "is-ready" : "is-warn"}`}
              aria-hidden="true"
            />
          </button>
          <button
            type="button"
            className="v2-icon-btn"
            data-theme-toggle-origin="true"
            title={
              actualTheme === "dark"
                ? t(locale, "sidebar.switchToLight")
                : t(locale, "sidebar.switchToDark")
            }
            aria-label={
              actualTheme === "dark"
                ? t(locale, "sidebar.switchToLight")
                : t(locale, "sidebar.switchToDark")
            }
            onClick={(e) => onToggleTheme(e.currentTarget)}
          >
            {actualTheme === "dark" ? <Sun size={14.5} /> : <Moon size={14.5} />}
          </button>
        </div>

        <div className="v2-dock-version">
          hino AI Chat <span>v{appVersion}</span>
        </div>
      </footer>
    </aside>
  );
}
