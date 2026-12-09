import { useRef, type RefObject } from "react";
import * as Dropdown from "@radix-ui/react-dropdown-menu";
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronDown,
  FolderOpen,
  MessageSquare,
  Paperclip,
  Pencil,
  Settings as SettingsIcon,
  SlidersHorizontal,
  Sparkles,
  Square,
  Sun,
  X,
} from "lucide-react";
import { bridge, desktop } from "../../bridge";
import type { DraftAttachment } from "../../state/attachments";
import { useChat } from "../../state/chat";
import { shouldSend } from "../../state/reducer";
import type {
  AgentModel,
  AgentPermissionMode,
  Bot,
  MagpieStatus,
} from "../../types";
import {
  AttachmentAction,
  AttachmentCard,
  PendingAttachmentCard,
  clipboardImages,
  type PreviewSelection,
} from "../Attachments";
import CodexTaskList from "../CodexTaskList";
import ContextNotice from "../ContextNotice";
import { modelEfforts } from "../magpie";
import ReminderList from "../ReminderList";
import ToolPermissionCard from "./ToolPermissionCard";

const PERMISSION_MODES: { value: AgentPermissionMode; label: string }[] = [
  { value: "requestApproval", label: "请求批准" },
  { value: "assistApproval", label: "帮我批准" },
  { value: "fullAccess", label: "完全访问权限" },
];

const WELCOME_SUGGESTIONS = [
  [Pencil, "写点什么", "帮我把脑海里的想法整理成一段清楚的文字。"],
  [Sun, "计划日常", "一起安排一个不赶路的周末吧。"],
  [Sparkles, "探索想法", "给我讲一个值得慢慢想的问题。"],
  [MessageSquare, "随便聊聊", "我想随便聊聊，今天有一点累。"],
] as const;

export interface ComposerProps {
  inputRef: RefObject<HTMLTextAreaElement | null>;
  hasMessages: boolean;
  atBottom: boolean;
  onScrollBottom: () => void;
  currentBot: Bot | undefined;
  draft: string;
  attachmentDraftId?: string;
  attachments: DraftAttachment[];
  attachmentLocked: boolean;
  addAttachmentsEnabled: boolean;
  dragActive: boolean;
  canSend: boolean;
  modeSwitchBusy: boolean;
  agentModels: AgentModel[];
  magpieStatus: MagpieStatus | null;
  magpieLoading: boolean;
  onRefreshMagpie: () => void;
  onActivateAgentModel: (modelId: string) => void;
  onSelectMagpieModel: (modelId: string, effort: string | null) => void;
  onOpenSettings: (view: "providers" | "agent") => void;
  onOpenPersona: () => void;
  onOpenWorkspace: () => void;
  onPreviewAttachment: (selection: PreviewSelection) => void;
  onSubmit: () => void;
}

export default function Composer({
  inputRef,
  hasMessages,
  atBottom,
  onScrollBottom,
  currentBot,
  draft,
  attachmentDraftId,
  attachments,
  attachmentLocked,
  addAttachmentsEnabled,
  dragActive,
  canSend,
  modeSwitchBusy,
  agentModels,
  magpieStatus,
  magpieLoading,
  onRefreshMagpie,
  onActivateAgentModel,
  onSelectMagpieModel,
  onOpenSettings,
  onOpenPersona,
  onOpenWorkspace,
  onPreviewAttachment,
  onSubmit,
}: ComposerProps) {
  const s = useChat();
  const currentActive = s.current
    ? (s.activeRuns[s.current] ??
      (s.active?.conversationId === s.current ? s.active : null))
    : s.active;
  const currentPermission = s.current
    ? (s.pendingPermissions[s.current] ??
      (s.pendingPermission?.conversationId === s.current
        ? s.pendingPermission
        : null))
    : s.pendingPermission;
  const composing = useRef(false);
  const agentModelName =
    agentModels.find((model) => model.active)?.name ?? "选择模型";
  const activeMagpie = agentModels.find(
    (model) => model.active && model.provider === "magpie",
  );
  const magpieAvailable =
    magpieStatus?.state === "connected" &&
    magpieStatus.url === activeMagpie?.baseUrl &&
    magpieStatus.models.some((model) => model.id === activeMagpie.modelId);
  const permissionLabel =
    s.agentPermissionMode === "assistApproval"
      ? "帮我批准"
      : s.agentPermissionMode === "fullAccess"
        ? "完全访问权限"
        : "请求批准";
  const workspaceLabel = s.workspace
    ? (s.workspace.split(/[\\/]/).filter(Boolean).pop() ?? s.workspace)
    : "默认目录";

  return (
    <div className={`composer-area ${!hasMessages ? "empty-composer" : ""}`}>
      {!atBottom && (
        <button
          className="scroll-bottom"
          aria-label="回到底部"
          onClick={onScrollBottom}
        >
          <ArrowDown size={17} />
        </button>
      )}
      <div className="composer-notices">
        <CodexTaskList />
        <ReminderList />
        <ToolPermissionCard />
        {currentActive && (
          <div className="activity-hint" role="status">
            {currentPermission && s.currentBotId === currentPermission.botId
              ? "等待你的本次批准"
              : (currentActive.activity ?? "正在处理本轮请求")}
          </div>
        )}
        {s.current && s.agentContextResets[s.current] && (
          <p className="activity-hint" role="status">
            {s.agentContextResets[s.current]}
          </p>
        )}
        <ContextNotice
          onSettings={() => onOpenSettings("providers")}
          onPersona={onOpenPersona}
        />
      </div>
      <form
        className={`composer${dragActive ? " composer-drop-active" : ""}`}
        data-native-file-drop="composer"
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit();
        }}
      >
        {dragActive && (
          <span className="composer-drop-label" role="status">
            松开以添加附件
          </span>
        )}
        {!!attachments.length && (
          <ul
            className="attachment-list composer-attachments"
            aria-label="草稿附件"
          >
            {attachments.map((item) =>
              item.state === "ready" ? (
                <AttachmentCard
                  key={item.key}
                  attachment={item.attachment}
                  reference={item.reference}
                  onPreview={onPreviewAttachment}
                  location={{
                    botId: s.currentBotId,
                    attachmentId: item.attachment.id,
                    ...(item.reference && s.current
                      ? { conversationId: s.current }
                      : { draftId: attachmentDraftId }),
                  }}
                >
                  <AttachmentAction
                    label={`移除${item.name}`}
                    disabled={attachmentLocked || item.discarding}
                    onClick={() => void s.removeDraftAttachment(item.key)}
                  >
                    <X size={15} />
                  </AttachmentAction>
                </AttachmentCard>
              ) : (
                <PendingAttachmentCard
                  key={item.key}
                  item={item}
                  onRemove={() => void s.removeDraftAttachment(item.key)}
                  onRetry={() => void s.retryDraftAttachment(item.key)}
                />
              ),
            )}
          </ul>
        )}
        <textarea
          ref={inputRef}
          value={draft}
          onChange={(e) => s.setDraft(e.target.value)}
          onCompositionStart={() => {
            composing.current = true;
          }}
          onCompositionEnd={() => {
            composing.current = false;
          }}
          onPaste={(event) => {
            if (!addAttachmentsEnabled) return;
            const { images, keepText } = clipboardImages(event.clipboardData);
            if (!images.length) return;
            if (!keepText) event.preventDefault();
            void s.addAttachmentImages(images);
          }}
          onKeyDown={(e) => {
            if (
              shouldSend(
                e.key,
                e.shiftKey,
                composing.current || e.nativeEvent.isComposing,
                e.nativeEvent.keyCode,
              )
            ) {
              e.preventDefault();
              onSubmit();
            }
          }}
          placeholder={`和${currentBot?.name ?? "Hino"}聊聊，或一起做点什么…`}
          aria-label="消息"
          rows={1}
        />
        <div className="composer-bottom">
          <div className="composer-bottom-left">
            {desktop && (
              <button
                type="button"
                className="icon-button composer-attach-button"
                aria-label="添加附件"
                title="添加附件（也可拖入文件或粘贴图片）"
                disabled={!addAttachmentsEnabled}
                onClick={() => void s.pickAttachments()}
              >
                <Paperclip size={17} />
              </button>
            )}
            <Dropdown.Root>
              <Dropdown.Trigger
                className="permission-trigger"
                aria-label="Agent 权限模式"
                title="Agent 权限模式"
                disabled={modeSwitchBusy}
              >
                <SlidersHorizontal size={15} />
                <span>{permissionLabel}</span>
                <ChevronDown size={12} />
              </Dropdown.Trigger>
              <Dropdown.Portal>
                <Dropdown.Content
                  className="model-dropdown permission-dropdown"
                  sideOffset={6}
                  align="start"
                >
                  <Dropdown.Label className="dropdown-label">
                    权限模式
                  </Dropdown.Label>
                  {PERMISSION_MODES.map((mode) => (
                    <Dropdown.Item
                      key={mode.value}
                      className="dropdown-item permission-option"
                      disabled={modeSwitchBusy}
                      onSelect={() => void s.setAgentPermissionMode(mode.value)}
                    >
                      <span>{mode.label}</span>
                      {s.agentPermissionMode === mode.value && (
                        <Check size={15} />
                      )}
                    </Dropdown.Item>
                  ))}
                  <Dropdown.Separator className="dropdown-separator" />
                  <div className="permission-note">
                    请求批准按原生规则逐项询问。帮我批准自动执行工作目录编辑与常规文件操作（包含部分移动/删除），其他仍询问。完全访问权限由当前
                    Windows 用户自主执行文件/命令，不是管理员且仍受 CLI
                    规则；文件访问不受 Bot 逻辑隔离。
                  </div>
                </Dropdown.Content>
              </Dropdown.Portal>
            </Dropdown.Root>
            <button
              type="button"
              className="permission-trigger workspace-trigger"
              title={s.workspace ?? "Hino 默认执行目录"}
              aria-label="执行目录"
              disabled={!s.current}
              onClick={onOpenWorkspace}
            >
              <FolderOpen size={12} />
              <span>{workspaceLabel}</span>
            </button>
          </div>
          <div className="composer-bottom-right">
            <Dropdown.Root
              onOpenChange={(open) => {
                if (open && desktop) onRefreshMagpie();
              }}
            >
              <Dropdown.Trigger
                className="composer-model-trigger"
                aria-label="选择 Agent 模型"
                disabled={modeSwitchBusy}
              >
                <span>
                  {agentModelName}
                  {activeMagpie && !magpieAvailable
                    ? magpieLoading
                      ? "（检测中）"
                      : "（不可用）"
                    : ""}
                </span>
                <ChevronDown size={13} />
              </Dropdown.Trigger>
              <Dropdown.Portal>
                <Dropdown.Content
                  className="model-dropdown"
                  side="top"
                  sideOffset={10}
                  align="end"
                >
                  <Dropdown.Label className="dropdown-label">
                    全局 Agent 模型
                  </Dropdown.Label>
                  {agentModels
                    .filter(
                      (model) =>
                        model.provider !== "magpie" && model.agentCompatible,
                    )
                    .map((model) => (
                      <Dropdown.Item
                        key={model.id}
                        className="dropdown-item"
                        disabled={modeSwitchBusy}
                        onSelect={() => onActivateAgentModel(model.id)}
                      >
                        <div>
                          <span>{model.name}</span>
                          <small>{model.modelId}</small>
                        </div>
                        {model.active && <Check size={15} />}
                      </Dropdown.Item>
                    ))}
                  <Dropdown.Separator className="dropdown-separator" />
                  <Dropdown.Label className="dropdown-label">
                    Magpie
                  </Dropdown.Label>
                  {activeMagpie && !magpieAvailable && (
                    <Dropdown.Label className="permission-note">
                      当前：{activeMagpie.name}（不可用）
                    </Dropdown.Label>
                  )}
                  {magpieStatus?.state === "connected" &&
                    magpieStatus.models
                      .filter((model) => model.isChat)
                      .map((model) => {
                        const saved = agentModels.find(
                          (entry) =>
                            entry.provider === "magpie" &&
                            entry.baseUrl === magpieStatus.url &&
                            entry.modelId === model.id,
                        );
                        const invalidEffort =
                          !!saved?.effort &&
                          !modelEfforts(model).includes(saved.effort);
                        return (
                          <Dropdown.Item
                            key={model.id}
                            className="dropdown-item"
                            disabled={
                              modeSwitchBusy || magpieLoading || invalidEffort
                            }
                            onSelect={() =>
                              onSelectMagpieModel(
                                model.id,
                                saved?.effort ?? null,
                              )
                            }
                          >
                            <div>
                              <span>{model.name}</span>
                              <small>
                                {invalidEffort ? (
                                  "请在设置中重新选择推理强度"
                                ) : (
                                  <>
                                    {model.provider ?? "提供方未知"}
                                    {model.routingGroup ? " · 路由组" : ""}
                                  </>
                                )}
                              </small>
                            </div>
                            {magpieAvailable &&
                              activeMagpie?.modelId === model.id && (
                                <Check size={15} />
                              )}
                          </Dropdown.Item>
                        );
                      })}
                  {magpieLoading ? (
                    <Dropdown.Label className="permission-note">
                      正在检测 Magpie…
                    </Dropdown.Label>
                  ) : (
                    (magpieStatus?.state !== "connected" ||
                      !magpieStatus.models.some((model) => model.isChat)) && (
                      <Dropdown.Label className="permission-note">
                        暂无可用目录，请在模型设置中检测。
                      </Dropdown.Label>
                    )
                  )}
                  {!agentModels.length &&
                    !magpieStatus?.models.some((model) => model.isChat) && (
                      <Dropdown.Label className="permission-note">
                        还未配置聊天模型。
                      </Dropdown.Label>
                    )}
                  <Dropdown.Separator className="dropdown-separator" />
                  <Dropdown.Item
                    className="dropdown-item manage-models"
                    onSelect={() => onOpenSettings("agent")}
                  >
                    <SettingsIcon size={15} />
                    管理模型
                  </Dropdown.Item>
                </Dropdown.Content>
              </Dropdown.Portal>
            </Dropdown.Root>
            {currentActive ? (
              <button
                type="button"
                className="send-button stop-button"
                aria-label="停止生成"
                title="停止生成"
                onClick={() => void s.stop(currentActive.conversationId || undefined)}
              >
                <Square size={14} fill="currentColor" />
              </button>
            ) : (
              <button
                className="send-button"
                aria-label="发送消息"
                title="发送消息"
                disabled={!canSend}
              >
                <ArrowUp size={19} />
              </button>
            )}
          </div>
        </div>
      </form>
      {!hasMessages && (
        <div className="welcome-suggestions">
          {WELCOME_SUGGESTIONS.map(([Icon, label, prompt]) => (
            <button
              key={label}
              type="button"
              onClick={() => {
                s.setDraft(prompt);
                inputRef.current?.focus();
              }}
            >
              <Icon size={15} />
              {label}
            </button>
          ))}
        </div>
      )}
      <p className="composer-hint">
        Enter 发送 · Shift + Enter 换行
        <span>AI 的回答可能有误，请核实重要信息。</span>
      </p>
    </div>
  );
}
