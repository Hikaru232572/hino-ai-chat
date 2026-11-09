import { useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { MessageSquare, Search, X } from "lucide-react";
import { useChat } from "../state/chat";
import HistorySearch from "./HistorySearch";

export default function ConversationSearch({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const s = useChat();
  const [query, setQuery] = useState("");
  const conversations = s.conversations.filter(
    (chat) =>
      chat.botId === s.currentBotId &&
      chat.title.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()),
  );
  return (
    <Dialog.Root
      open={open}
      onOpenChange={(value) => {
        if (!value) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content
          className="conversation-search-dialog"
          aria-describedby="conversation-search-description"
        >
          <div className="conversation-search-head">
            <Search size={19} aria-hidden="true" />
            <Dialog.Title className="sr-only">搜索对话</Dialog.Title>
            <input
              aria-label="搜索对话标题"
              placeholder="搜索对话标题…"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
            <Dialog.Close className="icon-button" aria-label="关闭搜索">
              <X size={18} />
            </Dialog.Close>
          </div>
          <Dialog.Description
            id="conversation-search-description"
            className="search-description"
          >
            查找当前角色的对话，或展开下方原文检索。
          </Dialog.Description>
          <div className="conversation-search-results">
            {conversations.map((chat) => (
              <button
                key={chat.id}
                onClick={() => {
                  void s.open(chat.id);
                  onClose();
                }}
              >
                <MessageSquare size={17} aria-hidden="true" />
                <span>{chat.title}</span>
              </button>
            ))}
            {!conversations.length && (
              <p className="search-empty">
                {query.trim()
                  ? "没有匹配的标题，可以换个关键词或搜索聊天原文。"
                  : "还没有对话，从一个想法开始吧。"}
              </p>
            )}
          </div>
          <div className="conversation-search-original">
            {open && (
              <HistorySearch key={s.currentBotId} botId={s.currentBotId} />
            )}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
