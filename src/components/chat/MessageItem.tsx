import { lazy, Suspense } from "react";
import { AlertCircle, Check, Copy, RefreshCw } from "lucide-react";
import type {
  Attachment,
  AttachmentLocation,
  Bot,
  MediaJob,
  Message,
} from "../../types";
import {
  AttachmentCard,
  HistoryAttachmentActions,
  type PreviewSelection,
} from "../Attachments";
import BotAvatar from "../BotAvatar";
import { MediaJobCards } from "../MediaJobCards";
import { NativeMessageParts } from "../NativeMessageParts";
import AgentTimeline from "./AgentTimeline";
import InlineArtifactCard from "./InlineArtifactCard";

const MarkdownMessage = lazy(() => import("../MarkdownMessage"));

export interface MessageItemProps {
  message: Message;
  currentBot: Bot | undefined;
  currentBotId: string;
  addAttachmentsEnabled: boolean;
  copied: boolean;
  modeSwitchBusy: boolean;
  canRetryTurn: boolean;
  mediaJobs: MediaJob[];
  onRefreshMedia: () => void;
  onPreviewAttachment: (selection: PreviewSelection) => void;
  onOpenAttachment: (location: AttachmentLocation) => void;
  onReferenceAttachment: (
    conversationId: string,
    attachment: Attachment,
  ) => void;
  onCopy: (message: Message) => void;
  onRetryTurn: () => void;
}

export default function MessageItem({
  message: m,
  currentBot,
  currentBotId,
  addAttachmentsEnabled,
  copied,
  modeSwitchBusy,
  canRetryTurn,
  mediaJobs,
  onRefreshMedia,
  onPreviewAttachment,
  onOpenAttachment,
  onReferenceAttachment,
  onCopy,
  onRetryTurn,
}: MessageItemProps) {
  return (
    <article className={`message ${m.role}`}>
      {m.role === "assistant" && (
        <div className="assistant-heading">
          {currentBot && <BotAvatar bot={currentBot} />}
          <span>{currentBot?.name ?? "Hino"}</span>
          <span className="message-model">{m.modelLabel}</span>
        </div>
      )}
      {m.role === "user" ? (
        <div className="user-message-content">
          {m.content && <div className="user-bubble">{m.content}</div>}
          {!!m.attachments?.length && (
            <ul
              className="attachment-list history-attachments"
              aria-label="消息附件"
            >
              {m.attachments.map((attachment) => {
                const location = {
                  botId: currentBotId,
                  conversationId: m.conversationId,
                  attachmentId: attachment.id,
                };
                return (
                  <AttachmentCard
                    key={attachment.id}
                    attachment={attachment}
                    location={location}
                    onPreview={onPreviewAttachment}
                  >
                    <HistoryAttachmentActions
                      name={attachment.name}
                      disabled={!addAttachmentsEnabled}
                      onOpen={() => onOpenAttachment(location)}
                      onReference={() =>
                        onReferenceAttachment(m.conversationId, attachment)
                      }
                    />
                  </AttachmentCard>
                );
              })}
            </ul>
          )}
        </div>
      ) : (
        <div className="assistant-body">
          {!!m.blocks?.length && (
            <AgentTimeline
              blocks={m.blocks}
              streaming={m.status === "streaming"}
            />
          )}
          {m.parts?.length || m.nativeMetadata ? (
            <NativeMessageParts message={m} />
          ) : m.content ? (
            <Suspense fallback={<div className="markdown">{m.content}</div>}>
              <MarkdownMessage
                text={m.content}
                streaming={m.status === "streaming"}
              />
            </Suspense>
          ) : m.status === "streaming" && !m.blocks?.length ? (
            <div className="thinking">
              <span />
              <span />
              <span />
              <span className="thinking-label">正在思考</span>
            </div>
          ) : null}
          {(() => {
            const artifactBlocks = (m.blocks ?? []).filter(
              (b) => b.kind === "artifact_ref",
            );
            const coveredMediaIds = new Set(
              artifactBlocks
                .map((b) =>
                  typeof b.payload.mediaJobId === "string"
                    ? b.payload.mediaJobId
                    : "",
                )
                .filter(Boolean),
            );
            const remainingMediaJobs = mediaJobs.filter(
              (job) => !coveredMediaIds.has(job.id),
            );
            return (
              <>
                {artifactBlocks.length > 0 && (
                  <div className="inline-artifacts-list" aria-label="本轮生成产物">
                    {artifactBlocks.map((block) => (
                      <InlineArtifactCard
                        key={block.id}
                        block={block}
                        conversationId={m.conversationId}
                        botId={currentBotId}
                      />
                    ))}
                  </div>
                )}
                <MediaJobCards
                  jobs={remainingMediaJobs}
                  onChange={onRefreshMedia}
                />
              </>
            );
          })()}
        </div>
      )}
      {m.role === "assistant" && (
        <div className="message-actions">
          {m.content && (
            <button
              className="icon-button"
              aria-label="复制回复"
              title="复制回复"
              onClick={() => onCopy(m)}
            >
              {copied ? <Check size={14} /> : <Copy size={14} />}
            </button>
          )}
          {m.status === "stopped" && <span>已停止生成</span>}
          {m.status === "truncated" && <span>已达到模型输出长度上限</span>}
          {m.status === "interrupted" && <span>上次生成已中断</span>}
          {m.error && (
            <span className="message-error">
              <AlertCircle size={13} />
              {m.error}
            </span>
          )}
          {canRetryTurn && (
            <button
              type="button"
              className="text-button attachment-turn-retry"
              disabled={modeSwitchBusy}
              onClick={onRetryTurn}
            >
              <RefreshCw size={14} /> 重试生成
            </button>
          )}
        </div>
      )}
    </article>
  );
}
