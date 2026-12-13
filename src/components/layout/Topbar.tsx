import type { ReactNode, RefObject } from "react";
import * as Dropdown from "@radix-ui/react-dropdown-menu";
import {
  BookOpen,
  Check,
  ChevronDown,
  FolderOpen,
  PanelLeftClose,
  PanelLeftOpen,
  Pencil,
  Plus,
  Search,
} from "lucide-react";
import { desktop } from "../../bridge";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import type { Bot, SessionKind } from "../../types";
import BotAvatar from "../BotAvatar";
import HinoMark from "../common/HinoMark";
import WindowControls from "../WindowControls";

export interface TopbarProps {
  collapsed: boolean;
  openButtonRef: RefObject<HTMLButtonElement | null>;
  bots: Bot[];
  currentBot: Bot | undefined;
  currentBotId: string;
  deletingBots: string[];
  workspace: string | null;
  hasConversation: boolean;
  sessionKind: SessionKind;
  onToggleSidebar: () => void;
  onSelectBot: (botId: string) => void;
  onEditBot: (botId: string) => void;
  onCreateBot: () => void;
  onOpenWorkspace: () => void;
  onOpenPalette: () => void;
  onOpenMemory: () => void;
  rightSlot?: ReactNode;
}

export default function Topbar({
  collapsed,
  openButtonRef,
  bots,
  currentBot,
  currentBotId,
  deletingBots,
  workspace,
  hasConversation,
  sessionKind,
  onToggleSidebar,
  onSelectBot,
  onEditBot,
  onCreateBot,
  onOpenWorkspace,
  onOpenPalette,
  onOpenMemory,
  rightSlot,
}: TopbarProps) {
  const locale = useLocale((s) => s.locale);
  const workspaceLabel = workspace
    ? (workspace.split(/[\\/]/).filter(Boolean).pop() ?? workspace)
    : t(locale, "topbar.defaultWorkspace");
  const isHino = currentBotId === "hino";

  return (
    <header
      className="v2-topbar"
      data-tauri-drag-region={desktop || undefined}
    >
      <div className="v2-topbar-left">
        <button
          type="button"
          className="v2-icon-btn"
          ref={openButtonRef}
          aria-label={collapsed ? t(locale, "topbar.expandSidebar") : t(locale, "topbar.collapseSidebar")}
          title={`${collapsed ? t(locale, "topbar.expandSidebar") : t(locale, "topbar.collapseSidebar")} (Ctrl+B)`}
          onClick={onToggleSidebar}
        >
          {collapsed ? <PanelLeftOpen size={16} /> : <PanelLeftClose size={16} />}
        </button>

        <Dropdown.Root>
          <Dropdown.Trigger
            className="v2-executor-pill"
            aria-label={t(locale, "topbar.selectSpace")}
          >
            {isHino ? (
              <HinoMark size={20} />
            ) : (
              currentBot && <BotAvatar bot={currentBot} />
            )}
            <span className="v2-executor-name">{currentBot?.name ?? "Hino"}</span>
            <ChevronDown size={12} className="v2-chevron" />
          </Dropdown.Trigger>
          <Dropdown.Portal>
            <Dropdown.Content
              className="model-dropdown bot-dropdown"
              sideOffset={6}
              align="start"
            >
              <Dropdown.Label className="dropdown-label">
                {t(locale, "topbar.spaces")}
              </Dropdown.Label>
              {bots.map((bot) => (
                <Dropdown.Item
                  key={bot.id}
                  className="dropdown-item bot-option"
                  disabled={deletingBots.includes(bot.id)}
                  onSelect={() => onSelectBot(bot.id)}
                >
                  {bot.id === "hino" ? (
                    <HinoMark size={20} />
                  ) : (
                    <BotAvatar bot={bot} />
                  )}
                  <span>{bot.name}</span>
                  {bot.id === "hino" && <small>{t(locale, "topbar.primarySpace")}</small>}
                  {bot.id === currentBotId && <Check size={15} />}
                </Dropdown.Item>
              ))}
              <Dropdown.Separator className="dropdown-separator" />
              {currentBot && currentBot.id !== "hino" && (
                <Dropdown.Item
                  className="dropdown-item manage-models"
                  onSelect={() => onEditBot(currentBot.id)}
                >
                  <Pencil size={15} />
                  {t(locale, "topbar.editBot")}
                </Dropdown.Item>
              )}
              <Dropdown.Item
                className="dropdown-item manage-models"
                onSelect={onCreateBot}
              >
                <Plus size={15} />
                {t(locale, "topbar.newBot")}
              </Dropdown.Item>
            </Dropdown.Content>
          </Dropdown.Portal>
        </Dropdown.Root>
        <span className="mono-label v2-session-kind">
          {t(locale, sessionKind === "hino_personal"
            ? "session.personal"
            : sessionKind === "bot_personal"
              ? currentBot?.memoryMode === "baishou" ? "core.botMemoryBadge" : "core.botSession"
              : "session.task")}
        </span>

        <span className="v2-topbar-slash" aria-hidden="true">
          /
        </span>

        <button
          type="button"
          className="v2-workspace-chip"
          title={t(locale, "topbar.workspaceTitle", { dir: workspaceLabel })}
          aria-label={t(locale, "topbar.workspaceTitle", { dir: workspaceLabel })}
          disabled={!hasConversation}
          onClick={onOpenWorkspace}
        >
          <FolderOpen size={13} />
          <span>{workspaceLabel}</span>
        </button>
      </div>

      <div className="v2-topbar-right">
        <button
          type="button"
          className="v2-topbar-cmd-btn"
          title={t(locale, "topbar.searchTitle")}
          aria-label={t(locale, "topbar.searchTitle")}
          onClick={onOpenPalette}
        >
          <Search size={13.5} />
          <kbd>Ctrl K</kbd>
        </button>

        <button
          type="button"
          className="topbar-memory"
          aria-label={t(locale, "topbar.memory")}
          title={t(locale, "topbar.memoryTitle", { name: currentBot?.name ?? "Hino" })}
          onClick={onOpenMemory}
        >
          <BookOpen size={14.5} />
          <span>{t(locale, "topbar.memory")}</span>
        </button>

        {rightSlot}

        {desktop && (
          <div className="v2-topbar-win-wrap">
            <WindowControls inline />
          </div>
        )}
      </div>
    </header>
  );
}
