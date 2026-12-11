import { useMemo, useState, type RefObject } from "react";
import {
  Blocks,
  BookOpen,
  Lock,
  MessageSquare,
  Moon,
  Pencil,
  Plus,
  Search,
  Settings as SettingsIcon,
  Sun,
  Trash2,
} from "lucide-react";
import { version as appVersion } from "../../../package.json";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import type { Bot, Conversation } from "../../types";
import BotAvatar from "../BotAvatar";
import HinoMark from "../common/HinoMark";

const devLane =
  import.meta.env.DEV && (import.meta.env.VITE_HINO_DEV_LANE || "dev");

export interface SidebarProps {
  collapsed: boolean;
  closeButtonRef: RefObject<HTMLButtonElement | null>;
  bots: Bot[];
  currentBotId: string;
  deletingBots: string[];
  conversations: Conversation[];
  allConversations: Conversation[];
  currentConversationId: string | null;
  activeConversationIds: string[];
  pendingPermissionConversationIds: string[];
  hasActiveAgentModel: boolean;
  actualTheme: "light" | "dark";
  onSelectBot: (botId: string) => void;
  onEditBot: (botId: string) => void;
  onCreateBot: () => void;
  onNewChat: () => void;
  onOpenSearch: () => void;
  onOpenMemory: () => void;
  onOpenConversation: (conversation: Conversation) => void;
  onRequestDelete: (id: string, trigger: HTMLButtonElement) => void;
  onOpenSettings: (view?: "appearance" | "agent" | "plugins" | "memory") => void;
  onToggleTheme: (origin?: HTMLElement | null) => void;
}

export default function Sidebar({
  collapsed,
  closeButtonRef,
  bots,
  currentBotId,
  deletingBots,
  conversations,
  allConversations,
  currentConversationId,
  activeConversationIds,
  pendingPermissionConversationIds,
  hasActiveAgentModel,
  actualTheme,
  onSelectBot,
  onEditBot,
  onCreateBot,
  onNewChat,
  onOpenSearch,
  onOpenMemory,
  onOpenConversation,
  onRequestDelete,
  onOpenSettings,
  onToggleTheme,
}: SidebarProps) {
  const [taskScope, setTaskScope] = useState<"current" | "all">("current");
  const subBots = useMemo(
    () => bots.filter((b) => b.id !== "hino"),
    [bots],
  );
  const botMap = useMemo(
    () => new Map(bots.map((b) => [b.id, b.name])),
    [bots],
  );

  const visibleConversations = useMemo(() => {
    const source = taskScope === "all" ? allConversations : conversations;
    return [...source].sort((a, b) => {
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
  }, [
    taskScope,
    allConversations,
    conversations,
    activeConversationIds,
    pendingPermissionConversationIds,
  ]);

  const locale = useLocale((s) => s.locale);
  const activeCount = activeConversationIds.length;
  const hinoActive = currentBotId === "hino";

  return (
    <aside
      className={`v2-sidebar ${collapsed ? "is-collapsed" : ""}`}
      aria-label={t(locale, "sidebar.navLabel")}
      inert={collapsed}
    >
      <div className="v2-sidebar-scroll">
        {/* Pinned Master Anchor: Hino */}
        <div
          role="button"
          tabIndex={0}
          className={`v2-hino-anchor ${hinoActive ? "is-selected" : ""}`}
          onClick={() => {
            if (hinoActive) onNewChat();
            else onSelectBot("hino");
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              if (hinoActive) onNewChat();
              else onSelectBot("hino");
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
            onClick={onNewChat}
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

        {/* Sub-Bots Section */}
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
                const selected = bot.id === currentBotId;
                return (
                  <div
                    key={bot.id}
                    className={`v2-subbot-row ${selected ? "is-selected" : ""}`}
                  >
                    <button
                      type="button"
                      className="v2-subbot-open"
                      disabled={deletingBots.includes(bot.id)}
                      onClick={() => onSelectBot(bot.id)}
                    >
                      <BotAvatar bot={bot} />
                      <span className="v2-subbot-name">{bot.name}</span>
                    </button>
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
                );
              })}
            </div>
          )}
        </section>

        {/* Tasks / Conversations Section */}
        <section className="v2-sidebar-section v2-tasks-section" aria-label="任务与会话">
          <div className="v2-section-head">
            <div className="v2-section-head-left">
              <span className="mono-label">TASKS</span>
              <button
                type="button"
                className="v2-scope-pill"
                title={t(locale, "sidebar.scopeCurrent")}
                onClick={() =>
                  setTaskScope((s) => (s === "current" ? "all" : "current"))
                }
              >
                {taskScope === "all"
                  ? t(locale, "sidebar.scopeAll")
                  : t(locale, "sidebar.scopeCurrent")}
              </button>
              {activeCount > 0 && (
                <span className="v2-active-badge" title={`${activeCount} 个任务运行中`}>
                  {activeCount}
                </span>
              )}
            </div>
            <button
              type="button"
              className="v2-tiny-btn"
              title="新建空白任务"
              aria-label="新建空白任务"
              onClick={onNewChat}
            >
              <Plus size={13} />
            </button>
          </div>

          <nav className="v2-task-list" aria-label="历史会话">
            {visibleConversations.length > 0 ? (
              visibleConversations.map((c) => {
                const isPending = pendingPermissionConversationIds.includes(c.id);
                const isRunning = activeConversationIds.includes(c.id);
                const isSelected = c.id === currentConversationId;
                return (
                  <div
                    key={c.id}
                    className={`v2-task-item ${isSelected ? "is-selected" : ""}`}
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
                              : ""
                        }`}
                        title={
                          isPending
                            ? "等待你的批准"
                            : isRunning
                              ? "正在运行"
                              : undefined
                        }
                      />
                      <span className="v2-task-title-wrap">
                        <span className="v2-task-title">{c.title}</span>
                        {taskScope === "all" && (
                          <small className="v2-task-bot">
                            {botMap.get(c.botId) ?? "Hino"}
                          </small>
                        )}
                      </span>
                    </button>
                    <button
                      type="button"
                      className="v2-row-hover-btn v2-task-delete"
                      title="删除对话"
                      aria-label={`删除 ${c.title}`}
                      onClick={(e) => onRequestDelete(c.id, e.currentTarget)}
                    >
                      <Trash2 size={13} />
                    </button>
                  </div>
                );
              })
            ) : (
              <div className="v2-task-empty">
                <MessageSquare size={17} />
                <p>{t(locale, "sidebar.emptyTasks")}</p>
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
            title={hasActiveAgentModel ? "模型与设置（已配置）" : "模型与设置（待配置）"}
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
