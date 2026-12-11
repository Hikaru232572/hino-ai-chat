import { useMemo, type RefObject } from "react";
import type {
  Attachment,
  AttachmentLocation,
  Bot,
  MediaJob,
  Message,
} from "../../types";
import type { PreviewSelection } from "../Attachments";
import { pickLocalizedGreetingParts } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import { useProfile } from "../../state/profile";
import BotAvatar from "../BotAvatar";
import LivingOrb from "../common/LivingOrb";
import { MediaJobCards } from "../MediaJobCards";
import MessageItem from "./MessageItem";
import PlanBar from "./PlanBar";

export interface MessageListProps {
  scrollerRef: RefObject<HTMLDivElement | null>;
  messages: Message[];
  currentBot: Bot | undefined;
  currentBotId: string;
  isRunning: boolean;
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
  onPickSuggestion?: (prompt: string) => void;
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
  isRunning,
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
  const locale = useLocale((s) => s.locale);
  const displayName = useProfile((p) => p.displayName);
  const isEmpty = messages.length === 0;
  const greetingSeed = useMemo(
    () => Math.floor(Math.random() * 3),
    [isEmpty, currentBotId],
  );
  const greeting = pickLocalizedGreetingParts(
    locale,
    new Date().getHours(),
    greetingSeed,
    displayName,
  );
  const nameIsLatin = /^[A-Za-z0-9\s._'-]+$/.test(greeting.name);
  const firstUserId = messages.find((m) => m.role === "user")?.id;
  const isHino = currentBotId === "hino";

  return (
    <div className="v2-stream-outer">
      {messages.length > 0 && (
        <PlanBar messages={messages} running={isRunning} />
      )}
      <div
        className="v2-stream-scroll"
        ref={scrollerRef}
        onScroll={onScroll}
      >
        {!messages.length ? (
          <div className="v2-welcome">
            <div className="v2-welcome-stage">
              <div className="v2-welcome-orb-wrap">
                {isHino ? (
                  <LivingOrb size="welcome" active={isRunning} />
                ) : currentBot ? (
                  <BotAvatar bot={currentBot} large />
                ) : (
                  <LivingOrb size="welcome" active={isRunning} />
                )}
              </div>

              <h1 className="v2-welcome-title prompt-serif">
                {isHino ? (
                  <>
                    <span className="v2-welcome-phrase">{greeting.phrase}</span>
                    {greeting.name && (
                      <>
                        {greeting.separator}
                        <em
                          className={
                            nameIsLatin
                              ? "v2-welcome-name is-italic"
                              : "v2-welcome-name"
                          }
                        >
                          {greeting.name}
                        </em>
                      </>
                    )}
                  </>
                ) : (
                  `与 ${currentBot?.name ?? "Hino"} 一同，静待开始`
                )}
              </h1>
            </div>
          </div>
        ) : (
          <div className="v2-stream-inner">
            {messages.length >= 50 && !older && (
              <button
                type="button"
                className="v2-load-older"
                disabled={loadingOlder}
                onClick={onLoadOlder}
              >
                {loadingOlder ? "读取更早记录中…" : "查看更早的消息"}
              </button>
            )}
            {messages.map((m) => (
              <MessageItem
                key={m.id}
                message={m}
                isOpeningPrompt={m.id === firstUserId}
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
    </div>
  );
}
