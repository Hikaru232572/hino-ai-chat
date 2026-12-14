import { useRef, type RefObject } from "react";
import * as Dropdown from "@radix-ui/react-dropdown-menu";
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronDown,
  FolderOpen,
  Plus,
  Settings as SettingsIcon,
  Square,
  X,
} from "lucide-react";
import { desktop } from "../../bridge";
import type { DraftAttachment } from "../../state/attachments";
import { draftKey, useChat } from "../../state/chat";
import { useAmbientAtmosphere } from "../../state/ambientAtmosphere";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import { shouldSend } from "../../state/reducer";
import type {
  AgentModel,
  AgentPermissionMode,
  Bot,
  MagpieStatus,
  SessionKind,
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
import ComposerUsageWidgets from "./ComposerUsageWidgets";
import ToolPermissionCard from "./ToolPermissionCard";

const PERMISSION_MODES: {
  value: AgentPermissionMode;
  label: string;
  short: string;
}[] = [
  { value: "requestApproval", label: "请求批准", short: "Ask" },
  { value: "assistApproval", label: "帮我批准", short: "Assist" },
  { value: "fullAccess", label: "完全访问权限", short: "Auto" },
];

export function composerModel(
  models: AgentModel[],
  state: Pick<
    ReturnType<typeof useChat.getState>,
    "current" | "currentBotId" | "conversations" | "draftAgentModels"
  >,
  hinoCoreModelId?: string | null,
) {
  const id = state.current
    ? state.conversations.find((c) => c.id === state.current)?.agentModelId
    : state.draftAgentModels[draftKey(state.currentBotId, null)];
  return (
    models.find((m) => m.id === (id ?? hinoCoreModelId) && m.agentCompatible) ??
    models.find((m) => m.active)
  );
}

export interface ComposerProps {
  inputRef: RefObject<HTMLTextAreaElement | null>;
  sessionKind?: SessionKind;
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
  modelSwitchBusy: boolean;
  agentModels: AgentModel[];
  hinoCoreModelId?: string | null;
  onLegacyAttachmentSubmit?: () => void;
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
  sessionKind = "agent_task",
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
  modelSwitchBusy,
  agentModels,
  hinoCoreModelId,
  onLegacyAttachmentSubmit,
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
  const locale = useLocale((st) => st.locale);
  const glowMode = useAmbientAtmosphere((st) => st.mode);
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
  const l = (zh: string, ja: string, en: string) =>
    locale === "ja" ? ja : locale === "en" ? en : zh;
  const selected = composerModel(agentModels, s, hinoCoreModelId);
  const agentModelName = selected?.name ?? t(locale, "composer.selectModel");
  const activeMagpie = selected?.provider === "magpie" ? selected : undefined;
  const magpieAvailable =
    magpieStatus?.state === "connected" &&
    magpieStatus.url === activeMagpie?.baseUrl &&
    magpieStatus.models.some((model) => model.id === activeMagpie.modelId);
  const currentPerm =
    PERMISSION_MODES.find((m) => m.value === (currentActive?.delegated ? "requestApproval" : s.agentPermissionMode)) ??
    PERMISSION_MODES[0];
  const workspaceLabel = s.workspace
    ? (s.workspace.split(/[\\/]/).filter(Boolean).pop() ?? s.workspace)
    : t(locale, "topbar.defaultWorkspace");
  const workspaceTitle = t(locale, "topbar.workspaceTitle", {
    dir: s.workspace ?? workspaceLabel,
  });
  const showPermissionControl = sessionKind !== "hino_personal";
  const showWorkspaceControl = sessionKind === "agent_task";
  const currentUsage = s.current ? s.conversationUsages[s.current] : undefined;

  return (
    <div className={`v2-composer-dock ${!hasMessages ? "is-empty" : ""}`}>
      <div className="v2-composer-column">
        {!atBottom && hasMessages && (
          <button
            type="button"
            className="v2-scroll-bottom"
            aria-label="回到底部"
            title="回到底部"
            onClick={onScrollBottom}
          >
            <ArrowDown size={15} />
          </button>
        )}

        <div className="v2-composer-notices">
          <CodexTaskList />
          <ReminderList />
          <ToolPermissionCard />
          {currentActive && (
            <div className="v2-activity-pill" role="status">
              <span className="v2-activity-dot" aria-hidden="true" />
              <span>
                {currentPermission && s.currentBotId === currentPermission.botId
                  ? "等待你的本次批准"
                  : (currentActive.activity ?? "正在处理本轮请求")}
              </span>
            </div>
          )}
          {s.current && s.agentContextResets[s.current] && (
            <p className="v2-activity-pill" role="status">
              {s.agentContextResets[s.current]}
            </p>
          )}
          <ContextNotice
            onSettings={() => onOpenSettings("providers")}
            onPersona={onOpenPersona}
          />
        </div>

        <div
          className={`v2-capsule-frame glow-${glowMode} ${currentActive ? "is-running" : ""}`}
        >
          <form
            className={`v2-capsule ${dragActive ? "drop-active" : ""}`}
            data-native-file-drop="composer"
            onSubmit={(e) => {
              e.preventDefault();
              onSubmit();
            }}
          >
          {dragActive && (
            <span className="v2-drop-label" role="status">
              松开以添加图片或文件附件
            </span>
          )}

          {!!attachments.length && (
            <ul
              className="attachment-list composer-attachments v2-draft-attachments"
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
                      <X size={14} />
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

          {onLegacyAttachmentSubmit && (
            <button type="button" className="v2-btn-ghost v2-legacy-attachments" onClick={onLegacyAttachmentSubmit}>
              {t(locale, "core.legacyAttachments")}
            </button>
          )}

          <textarea
            ref={inputRef}
            className="v2-capsule-input"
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
            placeholder={t(locale, "composer.placeholder", {
              name: currentBot?.name ?? "Hino",
            })}
            aria-label={t(locale, "composer.placeholder", {
              name: currentBot?.name ?? "Hino",
            })}
            rows={1}
          />

          <div className="v2-capsule-bar">
            <div className="v2-capsule-tools">
              {desktop && (
                <button
                  type="button"
                  className="v2-attach-circle"
                  aria-label={t(locale, "composer.attach")}
                  title={t(locale, "composer.attach")}
                  disabled={!addAttachmentsEnabled}
                  onClick={() => void s.pickAttachments()}
                >
                  <Plus size={15} />
                </button>
              )}

              <Dropdown.Root
                onOpenChange={(open) => {
                  if (open && desktop) onRefreshMagpie();
                }}
              >
                <Dropdown.Trigger
                  className="v2-capsule-pill"
                  aria-label={l(
                    "选择 Agent 模型",
                    "モデルを選択",
                    "Select agent model",
                  )}
                  disabled={modelSwitchBusy}
                >
                  <span className="v2-pill-mono">
                    {agentModelName}
                    {activeMagpie && !magpieAvailable
                      ? magpieLoading
                        ? "…"
                        : l("（不可用）", "（利用不可）", " (unavailable)")
                      : ""}
                  </span>
                  <ChevronDown size={11} className="v2-chevron" />
                </Dropdown.Trigger>
                <Dropdown.Portal>
                  <Dropdown.Content
                    className="model-dropdown"
                    side="top"
                    sideOffset={10}
                    align="start"
                  >
                    <Dropdown.Label className="dropdown-label">
                      {l("直连 Agent 模型", "API モデル", "Direct API models")}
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
                          disabled={modelSwitchBusy}
                          onSelect={() => onActivateAgentModel(model.id)}
                        >
                          <div>
                            <span>{model.name}</span>
                            <small>{model.modelId}</small>
                          </div>
                          {selected?.id === model.id && <Check size={15} />}
                        </Dropdown.Item>
                      ))}
                    <Dropdown.Separator className="dropdown-separator" />
                    <Dropdown.Label className="dropdown-label">
                      {l("Magpie 通道", "Magpie 接続", "Magpie gateway")}
                    </Dropdown.Label>
                    {activeMagpie && !magpieAvailable && (
                      <Dropdown.Label className="permission-note">
                        {activeMagpie.name} ·{" "}
                        {l("不可用", "利用不可", "Unavailable")}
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
                                modelSwitchBusy ||
                                magpieLoading ||
                                invalidEffort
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
                                    l(
                                      "请在设置中重新选择推理强度",
                                      "設定で推論強度を再選択してください",
                                      "Review reasoning effort in settings",
                                    )
                                  ) : (
                                    <>
                                      {model.provider ??
                                        l(
                                          "提供方未知",
                                          "不明な提供元",
                                          "Unknown provider",
                                        )}
                                      {model.routingGroup
                                        ? l(
                                            " · 路由组",
                                            " · ルートグループ",
                                            " · Routing group",
                                          )
                                        : ""}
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
                        {l(
                          "正在检测 Magpie…",
                          "Magpie を確認中…",
                          "Checking Magpie…",
                        )}
                      </Dropdown.Label>
                    ) : (
                      (magpieStatus?.state !== "connected" ||
                        !magpieStatus.models.some((model) => model.isChat)) && (
                        <Dropdown.Label className="permission-note">
                          {l(
                            "暂无可用目录，请在模型设置中检测。",
                            "モデル設定で接続を確認してください。",
                            "Check the connection in model settings.",
                          )}
                        </Dropdown.Label>
                      )
                    )}
                    {!agentModels.length &&
                      !magpieStatus?.models.some((model) => model.isChat) && (
                        <Dropdown.Label className="permission-note">
                          {l(
                            "还未配置聊天模型。",
                            "チャットモデルがありません。",
                            "No chat models configured.",
                          )}
                        </Dropdown.Label>
                      )}
                    <Dropdown.Separator className="dropdown-separator" />
                    <Dropdown.Item
                      className="dropdown-item manage-models"
                      onSelect={() => onOpenSettings("agent")}
                    >
                      <SettingsIcon size={15} />
                      {l("管理模型", "モデル管理", "Manage models")}
                    </Dropdown.Item>
                  </Dropdown.Content>
                </Dropdown.Portal>
              </Dropdown.Root>

              {showPermissionControl && (
                <Dropdown.Root>
                  <Dropdown.Trigger
                    className="v2-capsule-pill"
                    aria-label="Agent 权限模式"
                    title={`权限模式：${currentPerm.label}`}
                    disabled={modeSwitchBusy}
                  >
                    <span
                      className={`v2-perm-dot mode-${s.agentPermissionMode}`}
                      aria-hidden="true"
                    />
                    <span className="v2-pill-mono">{currentPerm.short}</span>
                  </Dropdown.Trigger>
                  <Dropdown.Portal>
                    <Dropdown.Content
                      className="model-dropdown permission-dropdown"
                      side="top"
                      sideOffset={10}
                      align="start"
                    >
                      <Dropdown.Label className="dropdown-label">
                        执行权限模式
                      </Dropdown.Label>
                      {PERMISSION_MODES.map((mode) => (
                        <Dropdown.Item
                          key={mode.value}
                          className="dropdown-item permission-option"
                          disabled={modeSwitchBusy}
                          onSelect={() =>
                            void s.setAgentPermissionMode(mode.value)
                          }
                        >
                          <span>
                            {mode.label} <small>({mode.short})</small>
                          </span>
                          {s.agentPermissionMode === mode.value && (
                            <Check size={15} />
                          )}
                        </Dropdown.Item>
                      ))}
                      <Dropdown.Separator className="dropdown-separator" />
                      <div className="permission-note">
                        Ask（请求批准）按原生规则逐项询问；Assist（帮我批准）自动放行工作目录编辑与常规文件操作；Auto（完全访问）由当前
                        Windows 用户自主执行。
                      </div>
                    </Dropdown.Content>
                  </Dropdown.Portal>
                </Dropdown.Root>
              )}

              {showWorkspaceControl && (
                <button
                  type="button"
                  className="v2-capsule-pill v2-capsule-workspace"
                  title={workspaceTitle}
                  aria-label={workspaceTitle}
                  disabled={!!currentActive || s.workspaceBusy}
                  onClick={onOpenWorkspace}
                >
                  <FolderOpen size={12.5} className="v2-pill-icon" />
                  <span className="v2-pill-mono">{workspaceLabel}</span>
                </button>
              )}
            </div>

            <div className="v2-capsule-actions">
              <ComposerUsageWidgets
                locale={locale}
                usage={currentUsage}
                visible={hasMessages || !!currentUsage}
              />
              {currentActive ? (
                <button
                  type="button"
                  className="v2-stop-btn"
                  aria-label="停止生成"
                  title="停止当前执行"
                  onClick={() =>
                    void s.stop(currentActive.conversationId || undefined)
                  }
                >
                  <Square size={10} fill="currentColor" />
                  <span>STOP</span>
                </button>
              ) : (
                <button
                  type="submit"
                  className="v2-send-btn"
                  aria-label="发送消息"
                  title="发送消息 (Enter)"
                  disabled={!canSend}
                >
                  <ArrowUp size={15.5} />
                </button>
              )}
            </div>
          </div>
          </form>
        </div>
      </div>
    </div>
  );
}
