import {
  lazy,
  Suspense,
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import * as Dropdown from "@radix-ui/react-dropdown-menu";
import * as Dialog from "@radix-ui/react-dialog";
import { version as appVersion } from "../package.json";
import {
  PanelLeftClose,
  PanelLeftOpen,
  Search,
  Sparkles,
  SlidersHorizontal,
  Settings as SettingsIcon,
  ChevronDown,
  Check,
  ArrowUp,
  Square,
  Trash2,
  MessageSquare,
  ArrowDown,
  Copy,
  Sun,
  Moon,
  X,
  AlertCircle,
  MoreHorizontal,
  Plus,
  Pencil,
  BookOpen,
  FolderOpen,
  Paperclip,
  RefreshCw,
} from "lucide-react";
import { draftKey, useChat } from "./state/chat";
import { shouldSend } from "./state/reducer";
import { MAX_DRAFT_ATTACHMENTS, retryableAttachmentTurn } from "./state/attachments";
import { useNativeFileDrop } from "./nativeFileDrop";
import { bridge, desktop } from "./bridge";
import type { AgentModel, AgentPermissionMode, AttachmentLocation, MagpieStatus } from "./types";
import { MediaJobCards, useConversationMediaJobs } from "./components/MediaJobCards";
import { InteractiveModelOperations } from "./components/InteractiveModelOperations";
import { NativeMessageParts } from "./components/NativeMessageParts";
import { RealtimeOperations } from "./components/RealtimeOperations";
import { modelEfforts } from "./components/magpie";
import Settings from "./components/Settings";
import {
  onPluginsChanged,
  pluginPageUrl,
  plugins,
  type AppearanceSnapshot,
} from "./plugins/host";
import PluginSurface from "./components/PluginSurface";
import BotAvatar from "./components/BotAvatar";
import hinoIcon from "./assets/hino-icon.png";

const devLane = import.meta.env.DEV && (import.meta.env.VITE_HINO_DEV_LANE || "dev");
const showExperimentalControls = import.meta.env.DEV && import.meta.env.VITE_HINO_EXPERIMENTAL_CONTROLS === "1";
import BotEditor from "./components/BotEditor";
import ContextNotice from "./components/ContextNotice";
import MemoryPanel from "./components/MemoryPanel";
import CodexTaskList from "./components/CodexTaskList";
import ReminderList from "./components/ReminderList";
import ConversationSearch from "./components/ConversationSearch";
import WindowControls from "./components/WindowControls";
import {
  AttachmentAction, AttachmentCard, AttachmentPreviewDialog, HistoryAttachmentActions,
  PendingAttachmentCard, clipboardImages, type PreviewSelection,
} from "./components/Attachments";
import { mightMemoryControl } from "./state/memory-controls";
const MarkdownMessage = lazy(() => import("./components/MarkdownMessage"));

function Mark({ small = false }: { small?: boolean }) {
  return (
    <span className={`brand-mark ${small ? "small" : ""}`} aria-hidden="true">
      <img src={hinoIcon} alt="" />
    </span>
  );
}

function ToolPermissionCard() {
  const s = useChat();
  const pending = s.pendingPermission;
  const [answers, setAnswers] = useState<Record<string, string | string[]>>({});
  const [freeText, setFreeText] = useState<Record<string, string>>({});
  useEffect(() => {
    setAnswers({});
    setFreeText({});
  }, [pending?.permission.id]);
  if (
    !pending ||
    s.current !== pending.conversationId ||
    s.currentBotId !== pending.botId
  )
    return null;
  const action = pending.permission.action;
  const title =
    action.kind === "media_task"
      ? "媒体请求"
      : action.kind === "native_tool"
      ? `原生工具：${action.tool_name}`
      : action.kind === "delegate_codex"
        ? "委托 Codex 研究"
        : action.kind === "create_reminder"
          ? "创建提醒"
          : action.kind === "cancel_reminder"
            ? "取消提醒"
            : action.kind === "ask"
              ? "回答 Agent 的问题"
              : "计划审批";
  const questions =
    action.kind === "ask"
      ? action.questions.map((question) => ({
          ...question,
          resolved: question.multiSelect
            ? (Array.isArray(answers[question.question])
                ? (answers[question.question] as string[]).length > 0
                : false) ||
              (freeText[question.question] ?? "").trim().length > 0
            : (freeText[question.question] ?? "").trim().length > 0 ||
              (typeof answers[question.question] === "string" &&
                answers[question.question].length > 0),
        }))
      : [];
  const askReady = action.kind === "ask" && questions.every((q) => q.resolved);
  const select = (question: string, label: string, multi: boolean) => {
    setFreeText((text) => ({ ...text, [question]: "" }));
    setAnswers((current) => {
      if (!multi) return { ...current, [question]: label };
      const selected = Array.isArray(current[question])
        ? (current[question] as string[])
        : [];
      return {
        ...current,
        [question]: selected.includes(label)
          ? selected.filter((value) => value !== label)
          : [...selected, label],
      };
    });
  };
  const submitAsk = () => {
    const result: Record<string, string | string[]> = {};
    for (const question of action.kind === "ask" ? action.questions : []) {
      const text = (freeText[question.question] ?? "").trim();
      const selected = answers[question.question];
      if (question.multiSelect) {
        const values = Array.isArray(selected) ? [...selected] : [];
        result[question.question] = text ? [...values, text] : values;
      } else {
        result[question.question] =
          text || (typeof selected === "string" ? selected : "");
      }
    }
    void s.resolvePermission(true, result);
  };
  return (
    <div
      className="tool-permission-card"
      aria-label={`${title}授权，需要你的决定`}
    >
      <div className="tool-permission-head">
        <AlertCircle size={15} />
        <span>{title}需要授权</span>
      </div>
      {action.kind === "delegate_codex" ? (
        <>
          <p className="tool-permission-path">任务：{action.task}</p>
          <p className="tool-permission-path">目录：{action.project_path}</p>
          <p>
            交给本机 Codex
            只读研究，不修改项目文件；应用退出后停止，不会自动继续。
          </p>
        </>
      ) : action.kind === "media_task" ? (
        <>
          <p className="tool-permission-path">{action.plan.operationId} · {action.plan.modelId}</p>
          <p className="tool-permission-path">接收方：{action.plan.recipient}</p>
          <p className="tool-permission-path">附件：{action.plan.approvedAssets.map((asset) => asset.name).join("、") || "无"}</p>
          <p className="tool-permission-path">{action.plan.prompt}</p>
          <p>供应商可能对本次请求计费。</p>
        </>
      ) : action.kind === "create_reminder" ? (
        <>
          <p className="tool-permission-path">内容：{action.message}</p>
          <p className="tool-permission-path">时间：{action.at}</p>
          <p>
            只注册单次本机桌面弹窗/声音提醒；关闭 Hino
            仍可触发，但需电脑开机且当前 Windows
            用户已登录。关机/睡眠不能保证准时，系统可能延迟补触发。
          </p>
          <p>授权后才会创建，不代表注册成功。</p>
        </>
      ) : action.kind === "cancel_reminder" ? (
        <p className="tool-permission-path">提醒 ID：{action.id}</p>
      ) : action.kind === "plan" ? (
        action.plan ? (
          <div className="tool-permission-plan">
            <Suspense
              fallback={
                <pre className="tool-permission-json">{action.plan}</pre>
              }
            >
              <MarkdownMessage text={action.plan} streaming={false} />
            </Suspense>
          </div>
        ) : (
          <p>
            未能从当前会话取得计划正文，不能批准。请拒绝并让 Agent
            重新提交计划。
          </p>
        )
      ) : action.kind === "ask" ? (
        <div className="tool-permission-questions">
          {action.questions.map((question) => (
            <div key={question.question} className="tool-permission-question">
              {question.header ? (
                <p className="tool-permission-path">{question.header}</p>
              ) : null}
              <p>{question.question}</p>
              {question.options.map((option) => (
                <label key={option.label} className="tool-permission-option">
                  <input
                    type={question.multiSelect ? "checkbox" : "radio"}
                    name={question.question}
                    checked={
                      question.multiSelect
                        ? Array.isArray(answers[question.question]) &&
                          (answers[question.question] as string[]).includes(
                            option.label,
                          )
                        : answers[question.question] === option.label
                    }
                    disabled={s.permissionBusy}
                    onChange={() =>
                      select(
                        question.question,
                        option.label,
                        !!question.multiSelect,
                      )
                    }
                  />
                  <span>
                    {option.label}
                    {option.description ? ` — ${option.description}` : ""}
                  </span>
                </label>
              ))}
              <input
                className="tool-permission-free-text"
                type="text"
                placeholder="或输入自定义回答"
                value={freeText[question.question] ?? ""}
                disabled={s.permissionBusy}
                onChange={(event) => {
                  const value = event.target.value;
                  setAnswers((current) => {
                    const next = { ...current };
                    if (question.multiSelect) {
                      next[question.question] = Array.isArray(
                        next[question.question],
                      )
                        ? (next[question.question] as string[])
                        : [];
                    } else {
                      delete next[question.question];
                    }
                    return next;
                  });
                  setFreeText((text) => ({
                    ...text,
                    [question.question]: value,
                  }));
                }}
              />
            </div>
          ))}
        </div>
      ) : (
        <>
          <pre className="tool-permission-json">
            {JSON.stringify(action.input, null, 2)}
          </pre>
          <p>请核对命令、路径和修改内容，再决定是否允许本次操作。</p>
        </>
      )}
      <div className="tool-permission-actions">
        <button
          type="button"
          className="secondary-button"
          disabled={s.permissionBusy}
          onClick={() => void s.resolvePermission(false)}
        >
          {action.kind === "plan" ? "拒绝并继续修改" : "拒绝"}
        </button>
        {action.kind === "ask" ? (
          <button
            type="button"
            className="primary-button"
            disabled={s.permissionBusy || !askReady}
            onClick={submitAsk}
          >
            提交回答
          </button>
        ) : (
          <button
            type="button"
            className="primary-button"
            disabled={
              s.permissionBusy || (action.kind === "plan" && !action.plan)
            }
            onClick={() => void s.resolvePermission(true)}
          >
            {action.kind === "plan" ? "批准计划" : "允许本次"}
          </button>
        )}
      </div>
    </div>
  );
}

const PERMISSION_MODES: { value: AgentPermissionMode; label: string }[] = [
  { value: "requestApproval", label: "请求批准" },
  { value: "assistApproval", label: "帮我批准" },
  { value: "fullAccess", label: "完全访问权限" },
];

function WorkspaceDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const s = useChat();
  const pathId = useId();
  const [path, setPath] = useState("");
  const [choosing, setChoosing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const busy = !!s.active || s.workspaceBusy || saving || choosing || !s.current;
  useEffect(() => {
    if (!open) return;
    setPath(useChat.getState().workspace ?? "");
    setError(null);
  }, [open, s.current]);
  const choose = async () => {
    if (busy) return;
    setChoosing(true);
    setError(null);
    try {
      const selected = await bridge.chooseWorkspaceDirectory();
      if (selected !== null && useChat.getState().current === s.current) setPath(selected);
    } catch (failure) {
      setError(`无法打开文件夹选择窗口。 ${failure instanceof Error ? failure.message : String(failure)}`);
    } finally {
      setChoosing(false);
    }
  };
  const save = async (value: string | null) => {
    setSaving(true);
    setError(null);
    try {
      if (await s.setWorkspace(value)) onOpenChange(false);
      else setError(useChat.getState().error ?? "执行目录保存失败。");
    } finally {
      setSaving(false);
    }
  };
  return (
    <Dialog.Root open={open} onOpenChange={(next) => {
      if (!choosing) onOpenChange(next);
    }}>
      <Dialog.Portal>
        <Dialog.Overlay className="confirm-overlay" />
        <Dialog.Content className="confirm-dialog workspace-dialog">
          <Dialog.Title>本对话的执行目录</Dialog.Title>
          <Dialog.Description>
            Claude Code 在该目录启动，目录中的 CLAUDE.md、.claude 设置、Skills、
            Hooks 与 MCP 会随之生效。切换后本对话的 CLI 上下文会重新开始。
          </Dialog.Description>
          <div className="workspace-field">
            <label htmlFor={pathId}>绝对路径</label>
            <div className="workspace-path-row">
              <input
                id={pathId}
                value={path}
                disabled={busy}
                placeholder="例如 D:\projects\demo；留空恢复 Hino 默认"
                onChange={(e) => setPath(e.target.value)}
              />
              {desktop && (
                <button type="button" className="secondary-button" disabled={busy} onClick={() => void choose()}>
                  {choosing ? "正在选择…" : "选择文件夹…"}
                </button>
              )}
            </div>
          </div>
          <p className="workspace-current">
            {s.workspace ? `当前：${s.workspace}` : "当前：Hino 默认执行目录"}
          </p>
          {error && <p className="form-error" role="alert">{error}</p>}
          <div>
            <button
              type="button"
              className="secondary-button"
              disabled={busy}
              onClick={() => void save(null)}
            >
              恢复默认
            </button>
            <button
              type="button"
              className="primary-button"
              disabled={busy}
              onClick={() => void save(path.trim() || null)}
            >
              保存
            </button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

export default function App() {
  const s = useChat();
  const [settings, setSettings] = useState(false);
  const [agentModels, setAgentModels] = useState<AgentModel[]>([]);
  const [magpieStatus, setMagpieStatus] = useState<MagpieStatus | null>(null);
  const [magpieLoading, setMagpieLoading] = useState(false);
  const [modelBusy, setModelBusy] = useState(false);
  const [settingsView, setSettingsView] = useState<
    "appearance" | "agent" | "providers" | "plugins" | "memory"
  >("appearance");
  const [pluginAppearance, setPluginAppearance] =
    useState<AppearanceSnapshot | null>(null);
  const [appearanceFailure, setAppearanceFailure] = useState<{
    key: string;
    message: string;
  }>();
  const [searchOpen, setSearchOpen] = useState(false);
  const agentModelName =
    agentModels.find((model) => model.active)?.name ?? "选择模型";
  const activeMagpie = agentModels.find((model) => model.active && model.provider === "magpie");
  const magpieAvailable = magpieStatus?.state === "connected" && magpieStatus.url === activeMagpie?.baseUrl && magpieStatus.models.some((model) => model.id === activeMagpie.modelId);
  const [memoryOpen, setMemoryOpen] = useState(false);
  const [workspaceOpen, setWorkspaceOpen] = useState(false);
  const [botEditor, setBotEditor] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [collapsed, setCollapsed] = useState(
    () => window.matchMedia("(max-width: 900px)").matches,
  );
  const [deleteId, setDeleteId] = useState<string | null>(null);
  const [cleanupMemories, setCleanupMemories] = useState(false);
  const [atBottom, setAtBottom] = useState(true);
  const [copied, setCopied] = useState<string | null>(null);
  const [older, setOlder] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [preview, setPreview] = useState<(PreviewSelection & { scope: string }) | null>(null);
  const composing = useRef(false);
  const scroller = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const deleteTrigger = useRef<HTMLButtonElement | null>(null);
  const cancelDelete = useRef<HTMLButtonElement>(null);
  const sidebarOpenButton = useRef<HTMLButtonElement>(null);
  const sidebarCloseButton = useRef<HTMLButtonElement>(null);
  const initialized = useRef<Promise<void> | null>(null);
  const messages = s.current ? (s.messages[s.current] ?? []) : [];
  const media = useConversationMediaJobs(desktop ? s.current : null, s.active?.conversationId === s.current);
  const scope = draftKey(s.currentBotId, s.current);
  const draft = s.drafts[scope] ?? "";
  const attachmentDraft = s.attachmentDrafts[scope];
  const attachments = attachmentDraft?.items ?? [];
  const draftBusy = attachments.some((item) => item.state !== "ready" || item.discarding);
  const attachmentLocked = s.active?.sourceKey === scope &&
    !!s.active.submittedAttachmentKeys?.length && !s.active.persistedUserMessageId;
  const previewOpen = preview?.scope === scope;
  const addAttachmentsEnabled = s.ready && desktop && !attachmentLocked && attachments.length < MAX_DRAFT_ATTACHMENTS;
  const sidebarOverlay = !collapsed && window.matchMedia("(max-width: 900px)").matches;
  const acceptsDrop = addAttachmentsEnabled && !sidebarOverlay && !settings && !searchOpen &&
    !memoryOpen && !workspaceOpen && !botEditor && !deleteId && !previewOpen;
  const dragActive = useNativeFileDrop("composer", acceptsDrop, (paths) => void s.addAttachmentPaths(paths));
  const retryableTurn = retryableAttachmentTurn(messages);
  const canSend = !!(draft.trim() || attachments.length) && !draftBusy && desktop && !s.permissionModeBusy && !modelBusy;
  useEffect(() => setPreview(null), [scope]);
  const showAttachment = (selection: PreviewSelection) => setPreview({ ...selection, scope });
  const openAttachment = async (location: AttachmentLocation) => {
    try { await bridge.openAttachment(location); }
    catch (error) {
      const live = useChat.getState();
      if (draftKey(live.currentBotId, live.current) === scope) useChat.setState({ error: String(error) });
    }
  };
  const permissionLabel =
    s.agentPermissionMode === "assistApproval"
      ? "帮我批准"
      : s.agentPermissionMode === "fullAccess"
        ? "完全访问权限"
        : "请求批准";
  const modeSwitchBusy =
    !!s.active || s.permissionModeBusy || modelBusy;
  const workspaceLabel = s.workspace
    ? (s.workspace.split(/[\\/]/).filter(Boolean).pop() ?? s.workspace)
    : "默认目录";
  const currentBot = s.bots.find((b) => b.id === s.currentBotId);
  const conversations = s.conversations.filter(
    (c) => c.botId === s.currentBotId,
  );
  const actualTheme =
    s.theme === "system"
      ? window.matchMedia("(prefers-color-scheme: dark)").matches
        ? "dark"
        : "light"
      : s.theme;
  useEffect(() => {
    if (!initialized.current) {
      initialized.current = s.init();
    }
    if (!desktop || settings) return;
    void initialized.current
      .then(() => bridge.listAgentModels())
      .then(async (models) => {
        setAgentModels(models);
        if (models.some((model) => model.active && model.provider === "magpie")) {
          setMagpieLoading(true);
          try {
            setMagpieStatus(await bridge.refreshMagpie());
          } finally {
            setMagpieLoading(false);
          }
        } else {
          setMagpieStatus(await bridge.getMagpieStatus());
        }
      })
      .catch((error) => useChat.setState({ error: String(error) }));
  }, [settings]);
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let cancelled = false;
    void bridge
      .listenCodexTaskChanged((payload) => {
        void s.handleCodexTaskChanged(payload);
      })
      .then((fn) => {
        if (cancelled) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch((error) => useChat.setState({ error: String(error) }));
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);
  useEffect(() => {
    if (!s.legacyMemoryEnabled) return;
    const changed = (event: Event) =>
      useChat
        .getState()
        .invalidateCodexTasks((event as CustomEvent<string>).detail);
    window.addEventListener("hino-memory-changed", changed);
    return () => window.removeEventListener("hino-memory-changed", changed);
  }, [s.legacyMemoryEnabled]);
  useEffect(() => {
    s.loadCodexTasks();
    const timer = window.setInterval(() => {
      s.loadCodexTasks();
    }, 2000);
    return () => window.clearInterval(timer);
  }, [s.currentBotId]);
  useEffect(() => {
    document.documentElement.dataset.theme = actualTheme;
    const listener = () => {
      if (useChat.getState().theme === "system")
        document.documentElement.dataset.theme = window.matchMedia(
          "(prefers-color-scheme: dark)",
        ).matches
          ? "dark"
          : "light";
    };
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    media.addEventListener("change", listener);
    return () => media.removeEventListener("change", listener);
  }, [actualTheme]);
  useEffect(() => {
    setAtBottom(true);
    setOlder(false);
    requestAnimationFrame(() => {
      if (scroller.current)
        scroller.current.scrollTop = scroller.current.scrollHeight;
      input.current?.focus();
    });
  }, [s.current, s.currentBotId]);
  useEffect(() => {
    if (atBottom && scroller.current)
      scroller.current.scrollTop = scroller.current.scrollHeight;
  }, [messages, atBottom]);
  useEffect(() => {
    if (input.current) {
      input.current.style.height = "auto";
      input.current.style.height =
        Math.min(input.current.scrollHeight, 180) + "px";
    }
  }, [draft]);
  useEffect(() => {
    const media = window.matchMedia("(max-width: 900px)");
    const changed = () => setCollapsed(media.matches);
    media.addEventListener("change", changed);
    return () => media.removeEventListener("change", changed);
  }, []);
  useEffect(() => {
    if (window.matchMedia("(max-width: 900px)").matches) setCollapsed(true);
  }, [s.current, s.currentBotId]);
  const closeSidebar = () => {
    setCollapsed(true);
    requestAnimationFrame(() => sidebarOpenButton.current?.focus());
  };
  const openMemory = () => {
    if (s.legacyMemoryEnabled) {
      setMemoryOpen(true);
      return;
    }
    if (window.matchMedia("(max-width: 900px)").matches) setCollapsed(true);
    setSettingsView("memory");
    setSettings(true);
  };
  useEffect(() => {
    if (!collapsed && window.matchMedia("(max-width: 900px)").matches)
      sidebarCloseButton.current?.focus();
  }, [collapsed]);
  useEffect(() => {
    const shortcut = (event: KeyboardEvent) => {
      if (document.querySelector('[role="dialog"], [role="alertdialog"]'))
        return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        void useChat.getState().newChat();
        input.current?.focus();
      }
      if (
        event.key === "Escape" &&
        window.matchMedia("(max-width: 900px)").matches
      )
        closeSidebar();
    };
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, []);
  const submit = () => {
    if (canSend) void s.send();
  };
  const loadOlder = async () => {
    if (!s.current || !messages.length) return;
    const target = s.current;
    const navigation = s.navVersion;
    setLoadingOlder(true);
    try {
      const h = scroller.current?.scrollHeight ?? 0;
      const rows = await bridge.messages(target, messages[0].id);
      if (
        useChat.getState().navVersion !== navigation ||
        !useChat.getState().conversations.some((c) => c.id === target)
      )
        return;
      if (rows.length === 0) setOlder(true);
      else {
        useChat.setState((v) => ({
          messages: {
            ...v.messages,
            [target]: [
              ...rows.filter(
                (m) =>
                  !(v.messages[target] ?? []).some((old) => old.id === m.id),
              ),
              ...(v.messages[target] ?? []),
            ],
          },
        }));
        requestAnimationFrame(() => {
          if (scroller.current)
            if (useChat.getState().navVersion === navigation)
              scroller.current.scrollTop = scroller.current.scrollHeight - h;
        });
      }
    } catch (e) {
      if (useChat.getState().navVersion === navigation)
        useChat.setState({ error: String(e) });
    } finally {
      setLoadingOlder(false);
    }
  };
  const refreshPluginAppearance = () => {
    if (!plugins.available) return;
    plugins
      .appearance()
      .then(setPluginAppearance)
      .catch(() => setPluginAppearance(null));
  };
  useEffect(() => {
    refreshPluginAppearance();
    let unlisten: (() => void) | undefined;
    onPluginsChanged(refreshPluginAppearance)
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => undefined);
    return () => unlisten?.();
  }, []);
  const appearanceKey = pluginAppearance
    ? `${pluginAppearance.pluginId}/${pluginAppearance.version}/${pluginAppearance.revision}`
    : "";
  const activeAppearance =
    appearanceFailure?.key === appearanceKey ? null : pluginAppearance;
  const pluginStyle = activeAppearance
    ? ({
        "--plugin-panel-alpha": `${activeAppearance.panelAlpha}%`,
        "--plugin-panel-blur": `${activeAppearance.panelBlur}px`,
      } as CSSProperties)
    : undefined;
  return (
    <div
      className={`app-shell ${desktop ? "native-shell" : ""} ${collapsed ? "sidebar-collapsed" : ""} ${activeAppearance ? "has-plugin-appearance" : ""}`}
      style={pluginStyle}
    >
      {activeAppearance?.kind === "declarative" &&
        activeAppearance.background && (
          <div
            className="plugin-background"
            aria-hidden="true"
            style={{ background: activeAppearance.background }}
          />
        )}
      {activeAppearance?.kind === "surface" &&
        activeAppearance.surfaceEntry && (
          <PluginSurface
            key={appearanceKey}
            pluginId={activeAppearance.pluginId}
            revision={activeAppearance.revision}
            src={pluginPageUrl(
              activeAppearance.pluginId,
              activeAppearance.version,
              activeAppearance.surfaceEntry,
              activeAppearance.revision,
            )}
            mode="background"
            config={activeAppearance.config}
            onError={(message) =>
              setAppearanceFailure({ key: appearanceKey, message })
            }
          />
        )}
      {pluginAppearance && appearanceFailure?.key === appearanceKey && (
        <p className="plugin-appearance-error" role="status">
          {pluginAppearance.pluginName} · {appearanceFailure.message}
        </p>
      )}
      <WindowControls />
      {!collapsed && (
        <button
          className="sidebar-backdrop"
          aria-label="关闭侧栏"
          onClick={closeSidebar}
        />
      )}
      <aside className="sidebar" aria-label="主导航" inert={collapsed}>
        <div
          className="sidebar-top"
          data-tauri-drag-region={desktop || undefined}
        >
          <button
            className="brand"
            onClick={() => void s.newChat()}
            title={devLane ? `hino AI Chat [${devLane}]` : "hino AI Chat"}
          >
            <span className="brand-wordmark">
              Hino<span>.</span>{devLane && ` [${devLane}]`}
            </span>
          </button>
          <button
            className="icon-button sidebar-toggle"
            ref={sidebarCloseButton}
            aria-label="收起侧栏"
            onClick={closeSidebar}
          >
            <PanelLeftClose size={18} />
          </button>
        </div>
        <button className="new-chat" onClick={() => void s.newChat()}>
          <span className="new-chat-icon">
            <Plus size={16} />
          </span>
          <span>新对话</span>
          <kbd>Ctrl K</kbd>
        </button>
        <button
          className="memory-entry search-entry"
          onClick={() => {
            setSearchOpen(true);
            setCollapsed(window.matchMedia("(max-width: 900px)").matches);
          }}
        >
          <Search size={18} />
          <span>搜索对话</span>
        </button>
        <button type="button" className="memory-entry" onClick={openMemory}>
          <BookOpen size={16} />
          <span>记忆</span>
        </button>
        <div className="history-label">
          最近的对话<span>{conversations.length || ""}</span>
        </div>
        <nav className="conversation-list" aria-label="历史会话">
          {conversations.length ? (
            conversations.map((c) => (
              <div
                className={`conversation-item ${c.id === s.current ? "selected" : ""}`}
                key={c.id}
              >
                <button
                  className="conversation-open"
                  onClick={() => void s.open(c.id)}
                >
                  <span
                    className={`conversation-dot ${s.active?.conversationId === c.id ? "generating" : ""}`}
                  />
                  <span>{c.title}</span>
                </button>
                <button
                  className="conversation-menu icon-button"
                  title="删除对话"
                  aria-label={`删除 ${c.title}`}
                  onClick={(e) => {
                    deleteTrigger.current = e.currentTarget;
                    setCleanupMemories(false);
                    setDeleteId(c.id);
                  }}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            ))
          ) : (
            <div className="history-empty">
              <MessageSquare size={20} />
              <p>还没有对话</p>
              <span>每一次交流，都会留在这里。</span>
            </div>
          )}
        </nav>
        <div className="sidebar-footer">
          <button
            onClick={() => {
              setSettingsView("appearance");
              setSettings(true);
            }}
            className="settings-link"
          >
            <span className="settings-avatar">
              <SettingsIcon size={17} />
            </span>
            <span className="settings-profile">
              <strong>设置与模型</strong>
              <small>Hino · 个人空间</small>
            </span>
            <span className="settings-status">
              {agentModels.some((model) => model.active) ? "已配置" : "待配置"}
            </span>
          </button>
          <div className="sidebar-bottom">
            <span>
              hino AI Chat <span>v{appVersion}</span>
            </span>
            <button
              className="icon-button"
              aria-label="切换主题"
              title="切换主题"
              onClick={() =>
                s.setTheme(actualTheme === "dark" ? "light" : "dark")
              }
            >
              {actualTheme === "dark" ? <Sun size={16} /> : <Moon size={16} />}
            </button>
          </div>
        </div>
      </aside>
      <main
        className={`main-panel ${messages.length ? "has-messages" : "is-empty"}`}
        inert={sidebarOverlay}
      >
        <header
          className="topbar"
          data-tauri-drag-region={desktop || undefined}
        >
          <div className="topbar-left">
            {collapsed && (
              <button
                className="icon-button"
                ref={sidebarOpenButton}
                aria-label="展开侧栏"
                onClick={() => setCollapsed(false)}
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
                    {s.bots.map((bot) => (
                      <Dropdown.Item
                        key={bot.id}
                        className="dropdown-item bot-option"
                        disabled={s.deletingBots.includes(bot.id)}
                        onSelect={() => void s.enterBot(bot.id)}
                      >
                        <BotAvatar bot={bot} />
                        <span>{bot.name}</span>
                        {bot.id === "hino" && <small>默认</small>}
                        {bot.id === s.currentBotId && <Check size={15} />}
                      </Dropdown.Item>
                    ))}
                    <Dropdown.Separator className="dropdown-separator" />
                    {currentBot && currentBot.id !== "hino" && (
                      <Dropdown.Item
                        className="dropdown-item manage-models"
                        onSelect={() => setBotEditor(currentBot.id)}
                      >
                        <Pencil size={15} />
                        编辑当前人物
                      </Dropdown.Item>
                    )}
                    <Dropdown.Item
                      className="dropdown-item manage-models"
                      onSelect={() => setBotEditor("new")}
                    >
                      <Plus size={15} />
                      创建人物
                    </Dropdown.Item>
                  </Dropdown.Content>
                </Dropdown.Portal>
              </Dropdown.Root>
            </div>
          </div>
          <span className="topbar-title">
            {
              conversations.find(
                (conversation) => conversation.id === s.current,
              )?.title
            }
          </span>
          <button type="button" className="topbar-memory" aria-label="记忆" onClick={openMemory}>
            <BookOpen size={16} />
            <span>记忆</span>
          </button>
        </header>
        {!desktop && (
          <div className="preview-banner">
            浏览器仅用于界面预览。请打开 Windows 应用，通过本机 Claude Code
            开始聊天。
          </div>
        )}
        {s.error && (
          <div className="global-error" role="alert">
            <AlertCircle size={17} />
            <span>{s.error}</span>
            <button
              className="icon-button"
              aria-label="关闭提示"
              onClick={() => useChat.setState({ error: null })}
            >
              <X size={16} />
            </button>
          </div>
        )}
        <div className="chat-stage">
          <div
            className="conversation-scroll"
            ref={scroller}
            onScroll={() => {
              const el = scroller.current;
              if (el)
                setAtBottom(
                  el.scrollHeight - el.scrollTop - el.clientHeight < 70,
                );
            }}
          >
            {!messages.length ? (
              <div className="welcome">
                {currentBot ? <BotAvatar bot={currentBot} large /> : <Mark />}
                <h1>
                  {s.currentBotId === "hino"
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
                    onClick={() => void loadOlder()}
                  >
                    {loadingOlder ? "读取中…" : "查看更早的消息"}
                  </button>
                )}
                {messages.map((m) => (
                  <article className={`message ${m.role}`} key={m.id}>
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
                          <ul className="attachment-list history-attachments" aria-label="消息附件">
                            {m.attachments.map((attachment) => {
                              const location = { botId: s.currentBotId, conversationId: m.conversationId, attachmentId: attachment.id };
                              return (
                                <AttachmentCard key={attachment.id} attachment={attachment} location={location} onPreview={showAttachment}>
                                  <HistoryAttachmentActions name={attachment.name} disabled={!addAttachmentsEnabled} onOpen={() => void openAttachment(location)} onReference={() => {
                                    s.referenceAttachment(m.conversationId, attachment);
                                    input.current?.focus();
                                  }} />
                                </AttachmentCard>
                              );
                            })}
                          </ul>
                        )}
                      </div>
                    ) : <div className="assistant-body">
                      {m.parts?.length || m.nativeMetadata ? <NativeMessageParts message={m} /> : m.content ? (
                        <Suspense
                          fallback={<div className="markdown">{m.content}</div>}
                        >
                          <MarkdownMessage
                            text={m.content}
                            streaming={m.status === "streaming"}
                          />
                        </Suspense>
                      ) : m.status === "streaming" ? (
                        <div className="thinking">
                          <span />
                          <span />
                          <span />
                          <span className="thinking-label">正在思考</span>
                        </div>
                      ) : null}
                      <MediaJobCards jobs={media.jobs.filter((job) => job.messageId === m.id)} onChange={media.refresh} />
                    </div>}
                    {m.role === "assistant" && (
                      <div className="message-actions">
                        {m.content && (
                          <button
                            className="icon-button"
                            aria-label="复制回复"
                            title="复制回复"
                            onClick={async () => {
                              try {
                                await navigator.clipboard.writeText(m.content);
                                setCopied(m.id);
                                setTimeout(() => setCopied(null), 1600);
                              } catch {
                                useChat.setState({
                                  error: "无法访问剪贴板，请手动选择文字复制。",
                                });
                              }
                            }}
                          >
                            {copied === m.id ? (
                              <Check size={14} />
                            ) : (
                              <Copy size={14} />
                            )}
                          </button>
                        )}
                        {m.status === "stopped" && <span>已停止生成</span>}
                        {m.status === "truncated" && (
                          <span>已达到模型输出长度上限</span>
                        )}
                        {m.status === "interrupted" && (
                          <span>上次生成已中断</span>
                        )}
                        {m.error && (
                          <span className="message-error">
                            <AlertCircle size={13} />
                            {m.error}
                          </span>
                        )}
                        {m.id === retryableTurn?.assistantId && (
                          <button type="button" className="text-button attachment-turn-retry" disabled={modeSwitchBusy} onClick={() => void s.retryAttachmentTurn(retryableTurn.userId)}>
                            <RefreshCw size={14} /> 重试生成
                          </button>
                        )}
                      </div>
                    )}
                  </article>
                ))}
                <MediaJobCards jobs={media.jobs.filter((job) => !job.messageId)} onChange={media.refresh} />
              </div>
            )}
          </div>
          <div
            className={`composer-area ${!messages.length ? "empty-composer" : ""}`}
          >
            {!atBottom && (
              <button
                className="scroll-bottom"
                aria-label="回到底部"
                onClick={() => {
                  setAtBottom(true);
                  scroller.current?.scrollTo({
                    top: scroller.current.scrollHeight,
                    behavior: "smooth",
                  });
                }}
              >
                <ArrowDown size={17} />
              </button>
            )}
            {s.active && s.active.conversationId !== s.current && (
              <div className="busy-notice">
                {s.bots.find((b) => b.id === s.active?.botId)?.name ??
                  "另一人物"}
                的另一段对话正在生成{" "}
                <button onClick={() => void s.stop()}>停止生成</button>
              </div>
            )}
            <div className="composer-notices">
              <CodexTaskList />
              <ReminderList />
              <ToolPermissionCard />
              {s.active && s.active.conversationId === s.current && (
                <div className="activity-hint" role="status">
                  {s.pendingPermission &&
                  s.currentBotId === s.pendingPermission.botId
                    ? "等待你的本次批准"
                    : (s.active.activity ?? "正在处理本轮请求")}
                </div>
              )}
              {s.current && s.agentContextResets[s.current] && (
                <p className="activity-hint" role="status">
                  {s.agentContextResets[s.current]}
                </p>
              )}
              <ContextNotice
                onSettings={() => {
                  setSettingsView("providers");
                  setSettings(true);
                }}
                onPersona={() => setBotEditor(s.currentBotId)}
              />
            </div>
            <form
              className={`composer${dragActive ? " composer-drop-active" : ""}`}
              data-native-file-drop="composer"
              onSubmit={(e) => {
                e.preventDefault();
                submit();
              }}
            >
              {dragActive && <span className="composer-drop-label" role="status">松开以添加附件</span>}
              {!!attachments.length && (
                <ul className="attachment-list composer-attachments" aria-label="草稿附件">
                  {attachments.map((item) => item.state === "ready" ? (
                    <AttachmentCard key={item.key} attachment={item.attachment} reference={item.reference} onPreview={showAttachment} location={{
                      botId: s.currentBotId, attachmentId: item.attachment.id,
                      ...(item.reference && s.current ? { conversationId: s.current } : { draftId: attachmentDraft.id }),
                    }}>
                      <AttachmentAction label={`移除${item.name}`} disabled={attachmentLocked || item.discarding} onClick={() => void s.removeDraftAttachment(item.key)}><X size={15} /></AttachmentAction>
                    </AttachmentCard>
                  ) : (
                    <PendingAttachmentCard key={item.key} item={item} onRemove={() => void s.removeDraftAttachment(item.key)} onRetry={() => void s.retryDraftAttachment(item.key)} />
                  ))}
                </ul>
              )}
              <textarea
                ref={input}
                value={draft}
                onChange={(e) => {
                  s.setDraft(e.target.value);
                  if (s.legacyMemoryEnabled)
                    void bridge.memoryInputActivity().catch(() => {});
                }}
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
                    submit();
                  }
                }}
                placeholder={`和${currentBot?.name ?? "Hino"}聊聊，或一起做点什么…`}
                aria-label="消息"
                rows={1}
              />
              <div className="composer-bottom">
                <div className="composer-bottom-left">
                  {desktop && (
                    <button type="button" className="icon-button composer-attach-button" aria-label="添加附件" title="添加附件（也可拖入文件或粘贴图片）" disabled={!addAttachmentsEnabled} onClick={() => void s.pickAttachments()}>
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
                            onSelect={() =>
                              void s.setAgentPermissionMode(mode.value)
                            }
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
                    onClick={() => setWorkspaceOpen(true)}
                  >
                    <FolderOpen size={12} />
                    <span>{workspaceLabel}</span>
                  </button>
                </div>
                <div className="composer-bottom-right">
                  {showExperimentalControls && desktop && s.current && (
                    <InteractiveModelOperations
                      key={s.current}
                      conversationId={s.current}
                      attachments={messages.flatMap((message) => message.attachments ?? [])}
                    />
                  )}
                  {showExperimentalControls && desktop && s.current && <RealtimeOperations key={s.current} conversationId={s.current} />}
                  <Dropdown.Root onOpenChange={(open) => {
                    if (!open || !desktop) return;
                    setMagpieLoading(true);
                    void bridge.refreshMagpie().then(setMagpieStatus)
                      .catch((error) => { setMagpieStatus(null); useChat.setState({ error: String(error) }); })
                      .finally(() => setMagpieLoading(false));
                  }}>
                    <Dropdown.Trigger
                      className="composer-model-trigger"
                      aria-label="选择 Agent 模型"
                      disabled={modeSwitchBusy}
                    >
                      <span>{agentModelName}{activeMagpie && !magpieAvailable ? (magpieLoading ? "（检测中）" : "（不可用）") : ""}</span>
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
                        {agentModels.filter((model) => model.provider !== "magpie" && model.agentCompatible).map((model) => (
                          <Dropdown.Item
                            key={model.id}
                            className="dropdown-item"
                            disabled={modeSwitchBusy}
                            onSelect={() => {
                              setModelBusy(true);
                              void bridge
                                .activateAgentModel(model.id)
                                .then(() => bridge.listAgentModels())
                                .then(setAgentModels)
                                .catch((error) =>
                                  useChat.setState({ error: String(error) }),
                                )
                                .finally(() => setModelBusy(false));
                            }}
                          >
                            <div>
                              <span>{model.name}</span>
                              <small>{model.modelId}</small>
                            </div>
                            {model.active && <Check size={15} />}
                          </Dropdown.Item>
                        ))}
                        <Dropdown.Separator className="dropdown-separator" />
                        <Dropdown.Label className="dropdown-label">Magpie</Dropdown.Label>
                        {activeMagpie && !magpieAvailable && <Dropdown.Label className="permission-note">当前：{activeMagpie.name}（不可用）</Dropdown.Label>}
                        {magpieStatus?.state === "connected" && magpieStatus.models.filter((model) => model.isChat).map((model) => {
                          const saved = agentModels.find((entry) => entry.provider === "magpie" && entry.baseUrl === magpieStatus.url && entry.modelId === model.id);
                          const invalidEffort = !!saved?.effort && !modelEfforts(model).includes(saved.effort);
                          return <Dropdown.Item key={model.id} className="dropdown-item" disabled={modeSwitchBusy || magpieLoading || invalidEffort} onSelect={() => {
                            setModelBusy(true);
                            void bridge.selectMagpieModel(model.id, saved?.effort ?? null)
                              .then(() => bridge.listAgentModels()).then(setAgentModels)
                              .catch((error) => useChat.setState({ error: String(error) }))
                              .finally(() => setModelBusy(false));
                          }}>
                            <div><span>{model.name}</span><small>{invalidEffort ? "请在设置中重新选择推理强度" : <>{model.provider ?? "提供方未知"}{model.routingGroup ? " · 路由组" : ""}</>}</small></div>
                            {magpieAvailable && activeMagpie?.modelId === model.id && <Check size={15} />}
                          </Dropdown.Item>;
                        })}
                        {magpieLoading ? <Dropdown.Label className="permission-note">正在检测 Magpie…</Dropdown.Label> : (magpieStatus?.state !== "connected" || !magpieStatus.models.some((model) => model.isChat)) && <Dropdown.Label className="permission-note">暂无可用目录，请在模型设置中检测。</Dropdown.Label>}
                        {!agentModels.length && !magpieStatus?.models.some((model) => model.isChat) && (
                          <Dropdown.Label className="permission-note">
                            还未配置聊天模型。
                          </Dropdown.Label>
                        )}
                        <Dropdown.Separator className="dropdown-separator" />
                        <Dropdown.Item
                          className="dropdown-item manage-models"
                          onSelect={() => {
                            setSettingsView("agent");
                            setSettings(true);
                          }}
                        >
                          <SettingsIcon size={15} />
                          管理模型
                        </Dropdown.Item>
                      </Dropdown.Content>
                    </Dropdown.Portal>
                  </Dropdown.Root>
                  {s.active ? (
                    <>
                      {s.legacyMemoryEnabled && !attachments.length && mightMemoryControl(draft) && (
                        <button
                          type="button"
                          className="text-button"
                          disabled={s.controlBusy || !desktop}
                          onClick={() => void s.send()}
                        >
                          处理记忆指令
                        </button>
                      )}
                      <button
                        type="button"
                        className="send-button stop-button"
                        aria-label="停止生成"
                        title="停止生成"
                        onClick={() => void s.stop()}
                      >
                        <Square size={14} fill="currentColor" />
                      </button>
                    </>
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
            {!messages.length && (
              <div className="welcome-suggestions">
                {[
                  [
                    Pencil,
                    "写点什么",
                    "帮我把脑海里的想法整理成一段清楚的文字。",
                  ],
                  [Sun, "计划日常", "一起安排一个不赶路的周末吧。"],
                  [Sparkles, "探索想法", "给我讲一个值得慢慢想的问题。"],
                  [MessageSquare, "随便聊聊", "我想随便聊聊，今天有一点累。"],
                ].map(([Icon, label, prompt]) => {
                  const SuggestionIcon = Icon as typeof Pencil;
                  return (
                    <button
                      key={String(label)}
                      type="button"
                      onClick={() => {
                        s.setDraft(String(prompt));
                        input.current?.focus();
                      }}
                    >
                      <SuggestionIcon size={15} />
                      {String(label)}
                    </button>
                  );
                })}
              </div>
            )}
            <p className="composer-hint">
              Enter 发送 · Shift + Enter 换行
              <span>AI 的回答可能有误，请核实重要信息。</span>
            </p>
          </div>
        </div>
      </main>
      {previewOpen && preview && <AttachmentPreviewDialog selection={preview} onClose={() => setPreview(null)} />}
      <ConversationSearch
        open={searchOpen}
        onClose={() => setSearchOpen(false)}
      />
      <Settings
        open={settings}
        initialView={settingsView}
        onClose={() => setSettings(false)}
      />
      {s.legacyMemoryEnabled && (
        <MemoryPanel
          open={memoryOpen}
          bot={currentBot}
          onClose={() => setMemoryOpen(false)}
        />
      )}
      <BotEditor
        open={botEditor !== null}
        bot={s.bots.find((b) => b.id === botEditor)}
        onClose={() => setBotEditor(null)}
      />
      <WorkspaceDialog open={workspaceOpen} onOpenChange={setWorkspaceOpen} />
      <Dialog.Root
        open={!!deleteId}
        onOpenChange={(open) => !open && !deleting && setDeleteId(null)}
      >
        <Dialog.Portal>
          <Dialog.Overlay className="confirm-overlay" />
          <Dialog.Content
            className="confirm-dialog"
            role="alertdialog"
            onOpenAutoFocus={(e) => {
              e.preventDefault();
              cancelDelete.current?.focus();
            }}
            onCloseAutoFocus={(e) => {
              e.preventDefault();
              if (deleteTrigger.current?.isConnected)
                deleteTrigger.current.focus();
              else input.current?.focus();
            }}
          >
            <Dialog.Title>删除这段对话？</Dialog.Title>
            <Dialog.Description>
              全部消息及原文索引将删除。
              {s.legacyMemoryEnabled && "默认保留已形成的长期记忆。"}
              此操作无法撤销。
            </Dialog.Description>
            {s.legacyMemoryEnabled && (
              <label className="delete-memory-choice">
                <input
                  type="checkbox"
                  checked={cleanupMemories}
                  disabled={deleting}
                  onChange={(e) => setCleanupMemories(e.target.checked)}
                />
                同时清理此对话的衍生记忆；仅保留其他合法来源充分支持的内容
              </label>
            )}
            <div>
              <button
                ref={cancelDelete}
                className="secondary-button"
                disabled={deleting}
                onClick={() => setDeleteId(null)}
              >
                取消
              </button>
              <button
                className="danger-button"
                disabled={deleting}
                onClick={async () => {
                  if (!deleteId) return;
                  setDeleting(true);
                  try {
                    await s.remove(deleteId, s.legacyMemoryEnabled && cleanupMemories);
                    setDeleteId(null);
                  } catch {
                    /* store displays error */
                  } finally {
                    setDeleting(false);
                  }
                }}
              >
                删除对话
              </button>
            </div>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
    </div>
  );
}
