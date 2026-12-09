import type { RefObject } from "react";
import {
  BookOpen,
  MessageSquare,
  Moon,
  PanelLeftClose,
  Plus,
  Search,
  Settings as SettingsIcon,
  Sun,
  Trash2,
} from "lucide-react";
import { version as appVersion } from "../../../package.json";
import { desktop } from "../../bridge";
import type { Conversation } from "../../types";

const devLane =
  import.meta.env.DEV && (import.meta.env.VITE_HINO_DEV_LANE || "dev");

export interface SidebarProps {
  collapsed: boolean;
  closeButtonRef: RefObject<HTMLButtonElement | null>;
  conversations: Conversation[];
  currentConversationId: string | null;
  activeConversationIds: string[];
  pendingPermissionConversationIds: string[];
  hasActiveAgentModel: boolean;
  actualTheme: "light" | "dark";
  onNewChat: () => void;
  onClose: () => void;
  onOpenSearch: () => void;
  onOpenMemory: () => void;
  onOpenConversation: (id: string) => void;
  onRequestDelete: (id: string, trigger: HTMLButtonElement) => void;
  onOpenSettings: () => void;
  onToggleTheme: () => void;
}

export default function Sidebar({
  collapsed,
  closeButtonRef,
  conversations,
  currentConversationId,
  activeConversationIds,
  pendingPermissionConversationIds,
  hasActiveAgentModel,
  actualTheme,
  onNewChat,
  onClose,
  onOpenSearch,
  onOpenMemory,
  onOpenConversation,
  onRequestDelete,
  onOpenSettings,
  onToggleTheme,
}: SidebarProps) {
  return (
    <aside className="sidebar" aria-label="主导航" inert={collapsed}>
      <div
        className="sidebar-top"
        data-tauri-drag-region={desktop || undefined}
      >
        <button
          className="brand"
          onClick={onNewChat}
          title={devLane ? `hino AI Chat [${devLane}]` : "hino AI Chat"}
        >
          <span className="brand-wordmark">
            Hino<span>.</span>
            {devLane && ` [${devLane}]`}
          </span>
        </button>
        <button
          className="icon-button sidebar-toggle"
          ref={closeButtonRef}
          aria-label="收起侧栏"
          onClick={onClose}
        >
          <PanelLeftClose size={18} />
        </button>
      </div>
      <button className="new-chat" onClick={onNewChat}>
        <span className="new-chat-icon">
          <Plus size={16} />
        </span>
        <span>新对话</span>
        <kbd>Ctrl K</kbd>
      </button>
      <button
        className="memory-entry search-entry"
        onClick={onOpenSearch}
      >
        <Search size={18} />
        <span>搜索对话</span>
      </button>
      <button type="button" className="memory-entry" onClick={onOpenMemory}>
        <BookOpen size={16} />
        <span>记忆</span>
      </button>
      <div className="history-label">
        最近的对话<span>{conversations.length || ""}</span>
      </div>
      <nav className="conversation-list" aria-label="历史会话">
        {conversations.length ? (
          conversations.map((c) => (
            <div
              className={`conversation-item ${c.id === currentConversationId ? "selected" : ""}`}
              key={c.id}
            >
              <button
                className="conversation-open"
                onClick={() => onOpenConversation(c.id)}
              >
                <span
                  className={`conversation-dot ${pendingPermissionConversationIds.includes(c.id) ? "awaiting-approval" : activeConversationIds.includes(c.id) ? "generating" : ""}`}
                  title={
                    pendingPermissionConversationIds.includes(c.id)
                      ? "等待你的批准"
                      : activeConversationIds.includes(c.id)
                        ? "正在运行"
                        : undefined
                  }
                />
                <span>{c.title}</span>
              </button>
              <button
                className="conversation-menu icon-button"
                title="删除对话"
                aria-label={`删除 ${c.title}`}
                onClick={(e) => onRequestDelete(c.id, e.currentTarget)}
              >
                <Trash2 size={14} />
              </button>
            </div>
          ))
        ) : (
          <div className="history-empty">
            <MessageSquare size={20} />
            <p>还没有对话</p>
            <span>每一次交流，都会留在这里。</span>
          </div>
        )}
      </nav>
      <div className="sidebar-footer">
        <button onClick={onOpenSettings} className="settings-link">
          <span className="settings-avatar">
            <SettingsIcon size={17} />
          </span>
          <span className="settings-profile">
            <strong>设置与模型</strong>
            <small>Hino · 个人空间</small>
          </span>
          <span className="settings-status">
            {hasActiveAgentModel ? "已配置" : "待配置"}
          </span>
        </button>
        <div className="sidebar-bottom">
          <span>
            hino AI Chat <span>v{appVersion}</span>
          </span>
          <button
            className="icon-button"
            aria-label="切换主题"
            title="切换主题"
            onClick={onToggleTheme}
          >
            {actualTheme === "dark" ? <Sun size={16} /> : <Moon size={16} />}
          </button>
        </div>
      </div>
    </aside>
  );
}
