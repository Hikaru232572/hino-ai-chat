import type { ReactNode, RefObject } from "react";
import * as Dropdown from "@radix-ui/react-dropdown-menu";
import {
  BookOpen,
  Check,
  ChevronDown,
  PanelLeftOpen,
  Pencil,
  Plus,
} from "lucide-react";
import { desktop } from "../../bridge";
import type { Bot } from "../../types";
import BotAvatar from "../BotAvatar";

export interface TopbarProps {
  collapsed: boolean;
  openButtonRef: RefObject<HTMLButtonElement | null>;
  bots: Bot[];
  currentBot: Bot | undefined;
  currentBotId: string;
  deletingBots: string[];
  conversationTitle?: string;
  onExpandSidebar: () => void;
  onSelectBot: (botId: string) => void;
  onEditBot: (botId: string) => void;
  onCreateBot: () => void;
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
  conversationTitle,
  onExpandSidebar,
  onSelectBot,
  onEditBot,
  onCreateBot,
  onOpenMemory,
  rightSlot,
}: TopbarProps) {
  return (
    <header className="topbar" data-tauri-drag-region={desktop || undefined}>
      <div className="topbar-left">
        {collapsed && (
          <button
            className="icon-button"
            ref={openButtonRef}
            aria-label="展开侧栏"
            onClick={onExpandSidebar}
          >
            <PanelLeftOpen size={19} />
          </button>
        )}
        <div className="bot-switcher">
          <Dropdown.Root>
            <Dropdown.Trigger className="bot-trigger" aria-label="选择人物">
              {currentBot && <BotAvatar bot={currentBot} />}
              <span>{currentBot?.name ?? "Hino"}</span>
              <ChevronDown size={14} />
            </Dropdown.Trigger>
            <Dropdown.Portal>
              <Dropdown.Content
                className="model-dropdown bot-dropdown"
                sideOffset={6}
                align="start"
              >
                <Dropdown.Label className="dropdown-label">
                  人物空间
                </Dropdown.Label>
                {bots.map((bot) => (
                  <Dropdown.Item
                    key={bot.id}
                    className="dropdown-item bot-option"
                    disabled={deletingBots.includes(bot.id)}
                    onSelect={() => onSelectBot(bot.id)}
                  >
                    <BotAvatar bot={bot} />
                    <span>{bot.name}</span>
                    {bot.id === "hino" && <small>默认</small>}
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
                    编辑当前人物
                  </Dropdown.Item>
                )}
                <Dropdown.Item
                  className="dropdown-item manage-models"
                  onSelect={onCreateBot}
                >
                  <Plus size={15} />
                  创建人物
                </Dropdown.Item>
              </Dropdown.Content>
            </Dropdown.Portal>
          </Dropdown.Root>
        </div>
      </div>
      <span className="topbar-title">{conversationTitle}</span>
      {rightSlot}
      <button
        type="button"
        className="topbar-memory"
        aria-label="记忆"
        onClick={onOpenMemory}
      >
        <BookOpen size={16} />
        <span>记忆</span>
      </button>
    </header>
  );
}
