import type { RefObject } from "react";
import hinoIcon from "../../assets/hino-icon.png";
import type {
  Attachment,
  AttachmentLocation,
  Bot,
  MediaJob,
  Message,
} from "../../types";
import type { PreviewSelection } from "../Attachments";
import BotAvatar from "../BotAvatar";
import { MediaJobCards } from "../MediaJobCards";
import MessageItem from "./MessageItem";

function Mark({ small = false }: { small?: boolean }) {
  return (
    <span className={`brand-mark ${small ? "small" : ""}`} aria-hidden="true">
      <img src={hinoIcon} alt="" />
    </span>
  );
}

export interface MessageListProps {
  scrollerRef: RefObject<HTMLDivElement | null>;
  messages: Message[];
  currentBot: Bot | undefined;
  currentBotId: string;
  older: boolean;
  loadingOlder: boolean;
  copiedId: string | null;
  addAttachmentsEnabled: boolean;
  modeSwitchBusy: boolean;
  retryableTurn: { userId: string; assistantId: string } | null | undefined;
  mediaJobs: MediaJob[];
  onRefreshMedia: () => void;
  onScroll: () => void;
  onLoadOlder: () => void;
  onPreviewAttachment: (selection: PreviewSelection) => void;
  onOpenAttachment: (location: AttachmentLocation) => void;
  onReferenceAttachment: (
    conversationId: string,
    attachment: Attachment,
  ) => void;
  onCopy: (message: Message) => void;
  onRetryTurn: (userId: string) => void;
}

export default function MessageList({
  scrollerRef,
  messages,
  currentBot,
  currentBotId,
  older,
  loadingOlder,
  copiedId,
  addAttachmentsEnabled,
  modeSwitchBusy,
  retryableTurn,
  mediaJobs,
  onRefreshMedia,
  onScroll,
  onLoadOlder,
  onPreviewAttachment,
  onOpenAttachment,
  onReferenceAttachment,
  onCopy,
  onRetryTurn,
}: MessageListProps) {
  return (
    <div
      className="conversation-scroll"
      ref={scrollerRef}
      onScroll={onScroll}
    >
      {!messages.length ? (
        <div className="welcome">
          {currentBot ? <BotAvatar bot={currentBot} large /> : <Mark />}
          <h1>
            {currentBotId === "hino"
              ? "有什么想一起做的？"
              : `和${currentBot?.name ?? "Hino"}一起，慢慢想。`}
          </h1>
        </div>
      ) : (
        <div className="message-list">
          {messages.length >= 50 && !older && (
            <button
              className="load-older text-button"
              disabled={loadingOlder}
              onClick={onLoadOlder}
            >
              {loadingOlder ? "读取中…" : "查看更早的消息"}
            </button>
          )}
          {messages.map((m) => (
            <MessageItem
              key={m.id}
              message={m}
              currentBot={currentBot}
              currentBotId={currentBotId}
              addAttachmentsEnabled={addAttachmentsEnabled}
              copied={copiedId === m.id}
              modeSwitchBusy={modeSwitchBusy}
              canRetryTurn={m.id === retryableTurn?.assistantId}
              mediaJobs={mediaJobs.filter((job) => job.messageId === m.id)}
              onRefreshMedia={onRefreshMedia}
              onPreviewAttachment={onPreviewAttachment}
              onOpenAttachment={onOpenAttachment}
              onReferenceAttachment={onReferenceAttachment}
              onCopy={onCopy}
              onRetryTurn={() => {
                if (retryableTurn) onRetryTurn(retryableTurn.userId);
              }}
            />
          ))}
          <MediaJobCards
            jobs={mediaJobs.filter((job) => !job.messageId)}
            onChange={onRefreshMedia}
          />
        </div>
      )}
    </div>
  );
}
