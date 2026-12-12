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
import { MediaJobCards } from "../MediaJobCards";
import { NativeMessageParts } from "../NativeMessageParts";
import AgentTimeline from "./AgentTimeline";
import InlineArtifactCard from "./InlineArtifactCard";

const MarkdownMessage = lazy(() => import("../MarkdownMessage"));

export interface MessageItemProps {
  message: Message;
  isOpeningPrompt?: boolean;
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
  isOpeningPrompt = false,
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
  const isShortEditorialHeading =
    m.role === "user" &&
    isOpeningPrompt &&
    m.content.trim().length > 0 &&
    m.content.trim().length <= 52 &&
    !m.content.includes("\n");

  const botName = currentBot?.name ?? "Hino";

  return (
    <article className={`v2-message v2-message-${m.role}`}>
      {m.role === "assistant" && (
        <div className="v2-assistant-meta">
          <span className="v2-meta-slashes" aria-hidden="true">
            //
          </span>
          <span className="v2-meta-bot">{botName}</span>
          {m.modelLabel && (
            <>
              <span className="v2-meta-sep">·</span>
              <span className="v2-meta-model">{m.modelLabel}</span>
            </>
          )}
        </div>
      )}

      {m.role === "user" ? (
        <div className="v2-user-block">
          {m.content &&
            (isShortEditorialHeading ? (
              <h2 className="v2-user-headline prompt-serif">{m.content}</h2>
            ) : (
              <div className="v2-user-card">{m.content}</div>
            ))}
          {!!m.attachments?.length && (
            <ul
              className="attachment-list history-attachments v2-msg-attachments"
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
        <div className="v2-assistant-body">
          {!!m.blocks?.length && (
            <AgentTimeline
              blocks={m.blocks}
              streaming={m.status === "streaming"}
            />
          )}

          {m.parts?.length || m.nativeMetadata ? (
            <NativeMessageParts message={m} />
          ) : m.content ? (
            <div className="v2-editorial-prose">
              <Suspense fallback={<div className="markdown">{m.content}</div>}>
                <MarkdownMessage
                  text={m.content}
                  streaming={m.status === "streaming"}
                />
              </Suspense>
            </div>
          ) : m.status === "streaming" && !m.blocks?.length ? (
            <div className="v2-thinking-row">
              <span className="v2-thinking-dot" />
              <span className="v2-thinking-dot" />
              <span className="v2-thinking-dot" />
              <span className="v2-thinking-text">正在思考…</span>
            </div>
          ) : null}

          {(() => {
            const unavailableMedia = new Set(
              mediaJobs.filter((job) => job.status === "revoked").map((job) => job.id),
            );
            const artifactBlocks = (m.blocks ?? []).filter(
              (b) => b.kind === "artifact_ref" &&
                !(typeof b.payload.mediaJobId === "string" && unavailableMedia.has(b.payload.mediaJobId)),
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
              (job) => job.status !== "committed" || !coveredMediaIds.has(job.id),
            );
            return (
              <>
                {artifactBlocks.length > 0 && (
                  <div
                    className="v2-inline-artifacts"
                    aria-label="本轮生成产物"
                  >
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
        <div className="v2-message-actions">
          {m.content && (
            <button
              type="button"
              className="v2-action-chip"
              aria-label="复制回复"
              title="复制回复"
              onClick={() => onCopy(m)}
            >
              {copied ? <Check size={13} /> : <Copy size={13} />}
              <span>{copied ? "已复制" : "复制"}</span>
            </button>
          )}
          {m.status === "stopped" && (
            <span className="v2-status-note">已停止生成</span>
          )}
          {m.status === "truncated" && (
            <span className="v2-status-note">已达到模型输出长度上限</span>
          )}
          {m.status === "interrupted" && (
            <span className="v2-status-note">上次生成已中断</span>
          )}
          {m.error && (
            <span className="v2-message-error">
              <AlertCircle size={13} />
              {m.error}
            </span>
          )}
          {canRetryTurn && (
            <button
              type="button"
              className="v2-action-chip v2-retry-chip"
              disabled={modeSwitchBusy}
              onClick={onRetryTurn}
            >
              <RefreshCw size={13} />
              <span>重试生成</span>
            </button>
          )}
        </div>
      )}
    </article>
  );
}
