import { useEffect, useMemo, useRef, useState } from "react";
import {
  BookOpen,
  FolderOpen,
  MessageSquare,
  Moon,
  PanelRight,
  Plus,
  Search,
  Settings,
  Sparkles,
  Sun,
} from "lucide-react";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import type { Bot, Conversation } from "../../types";

export interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  bots: Bot[];
  conversations: Conversation[];
  currentBotId: string;
  actualTheme: "light" | "dark";
  onNewChat: () => void;
  onSelectBot: (botId: string) => void;
  onOpenConversation: (conversation: Conversation) => void;
  onOpenFullSearch: () => void;
  onOpenWorkspace: () => void;
  onOpenMemory: () => void;
  onOpenSettings: () => void;
  onToggleTheme: () => void;
  onToggleWorkbench: () => void;
}

interface PaletteItem {
  id: string;
  group: string;
  label: string;
  hint?: string;
  icon: "new" | "search" | "memory" | "workspace" | "settings" | "theme" | "workbench" | "bot" | "chat";
  onSelect: () => void;
}

export default function CommandPalette({
  open,
  onClose,
  bots,
  conversations,
  currentBotId,
  actualTheme,
  onNewChat,
  onSelectBot,
  onOpenConversation,
  onOpenFullSearch,
  onOpenWorkspace,
  onOpenMemory,
  onOpenSettings,
  onToggleTheme,
  onToggleWorkbench,
}: CommandPaletteProps) {
  const locale = useLocale((s) => s.locale);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setActiveIndex(0);
    const id = window.requestAnimationFrame(() => inputRef.current?.focus());
    return () => window.cancelAnimationFrame(id);
  }, [open]);

  const items = useMemo<PaletteItem[]>(() => {
    const q = query.trim().toLowerCase();
    const botNames = new Map(bots.map((b) => [b.id, b.name]));

    const actions: PaletteItem[] = [
      {
        id: "act:new",
        group: t(locale, "palette.actions"),
        label: t(locale, "palette.newChat"),
        hint: "Ctrl N",
        icon: "new",
        onSelect: onNewChat,
      },
      {
        id: "act:full-search",
        group: t(locale, "palette.actions"),
        label: t(locale, "palette.fullSearch"),
        icon: "search",
        onSelect: onOpenFullSearch,
      },
      {
        id: "act:memory",
        group: t(locale, "palette.actions"),
        label: t(locale, "palette.openMemory"),
        hint: "Hino",
        icon: "memory",
        onSelect: onOpenMemory,
      },
      {
        id: "act:workspace",
        group: t(locale, "palette.actions"),
        label: t(locale, "palette.openWorkspace"),
        icon: "workspace",
        onSelect: onOpenWorkspace,
      },
      {
        id: "act:workbench",
        group: t(locale, "palette.actions"),
        label: t(locale, "palette.toggleWorkbench"),
        hint: "Ctrl \\",
        icon: "workbench",
        onSelect: onToggleWorkbench,
      },
      {
        id: "act:theme",
        group: t(locale, "palette.actions"),
        label:
          actualTheme === "dark"
            ? t(locale, "palette.switchToLight")
            : t(locale, "palette.switchToDark"),
        icon: "theme",
        onSelect: onToggleTheme,
      },
      {
        id: "act:settings",
        group: t(locale, "palette.actions"),
        label: t(locale, "palette.openSettings"),
        icon: "settings",
        onSelect: onOpenSettings,
      },
    ];

    const botItems: PaletteItem[] = bots.map((bot) => ({
      id: `bot:${bot.id}`,
      group: t(locale, "palette.spaces"),
      label: bot.name,
      hint:
        bot.id === currentBotId
          ? t(locale, "sidebar.scopeCurrent")
          : bot.id === "hino"
            ? t(locale, "topbar.primarySpace")
            : "Bot",
      icon: "bot",
      onSelect: () => onSelectBot(bot.id),
    }));

    const chatItems: PaletteItem[] = conversations.slice(0, 40).map((c) => ({
      id: `chat:${c.id}`,
      group: t(locale, "palette.recent"),
      label: c.title,
      hint: botNames.get(c.botId) ?? "Hino",
      icon: "chat",
      onSelect: () => onOpenConversation(c),
    }));

    const combined = [...actions, ...botItems, ...chatItems];
    if (!q) return [...actions.slice(0, 5), ...chatItems.slice(0, 8), ...botItems];
    return combined.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        (item.hint ?? "").toLowerCase().includes(q) ||
        item.group.toLowerCase().includes(q),
    );
  }, [
    locale,
    query,
    bots,
    conversations,
    currentBotId,
    actualTheme,
    onNewChat,
    onOpenFullSearch,
    onOpenMemory,
    onOpenWorkspace,
    onToggleWorkbench,
    onToggleTheme,
    onOpenSettings,
    onSelectBot,
    onOpenConversation,
  ]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  if (!open) return null;

  const runItem = (item: PaletteItem | undefined) => {
    if (!item) return;
    onClose();
    item.onSelect();
  };

  const renderIcon = (kind: PaletteItem["icon"]) => {
    switch (kind) {
      case "new":
        return <Plus size={14} />;
      case "search":
        return <Search size={14} />;
      case "memory":
        return <BookOpen size={14} />;
      case "workspace":
        return <FolderOpen size={14} />;
      case "settings":
        return <Settings size={14} />;
      case "theme":
        return actualTheme === "dark" ? <Sun size={14} /> : <Moon size={14} />;
      case "workbench":
        return <PanelRight size={14} />;
      case "bot":
        return <Sparkles size={14} />;
      default:
        return <MessageSquare size={14} />;
    }
  };

  return (
    <div
      className="v2-palette-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="命令面板"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="v2-palette-card">
        <div className="v2-palette-input-row">
          <Search size={15} className="v2-palette-search-icon" />
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                onClose();
              } else if (e.key === "ArrowDown") {
                e.preventDefault();
                setActiveIndex((i) => (items.length ? (i + 1) % items.length : 0));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setActiveIndex((i) =>
                  items.length ? (i - 1 + items.length) % items.length : 0,
                );
              } else if (e.key === "Enter") {
                e.preventDefault();
                runItem(items[activeIndex]);
              }
            }}
            placeholder={t(locale, "palette.placeholder")}
            aria-label={t(locale, "palette.placeholder")}
          />
          <kbd className="v2-kbd">ESC</kbd>
        </div>
        <div className="v2-palette-list">
          {items.length === 0 ? (
            <div className="v2-palette-empty">{t(locale, "palette.empty")}</div>
          ) : (
            items.map((item, idx) => (
              <button
                key={item.id}
                type="button"
                className={`v2-palette-item ${idx === activeIndex ? "is-active" : ""}`}
                onMouseEnter={() => setActiveIndex(idx)}
                onClick={() => runItem(item)}
              >
                <span className="v2-palette-item-icon">{renderIcon(item.icon)}</span>
                <span className="v2-palette-item-label">{item.label}</span>
                {item.hint && <span className="v2-palette-item-hint">{item.hint}</span>}
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
