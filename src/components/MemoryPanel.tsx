import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import {
  X,
  Plus,
  Pencil,
  Trash2,
  Search,
  LockKeyhole,
  ChevronDown,
} from "lucide-react";
import { bridge, desktop } from "../bridge";
import { useMemory } from "../state/memory";
import type { Bot, MemoryDraft, MemoryItem, MemorySource } from "../types";
import HistorySearch, { HistorySource } from "./HistorySearch";
import type { HistoryExcerpt } from "../types";
import MemorySettings from "./MemorySettings";
import MemoryOperations from "./MemoryOperations";

const basis = {
  asserted: "用户明确表述",
  plan: "计划",
  uncertain: "不确定",
  hypothetical: "假设",
  roleplay: "角色扮演",
};
const statuses = {
  active: "有效",
  superseded: "旧阶段",
  pending: "待确认",
  invalid: "失效",
  forgotten: "已删除",
};
export function memoryTime(value: string | null) {
  if (!value) return "未注明";
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? "未注明"
    : date.toLocaleString("zh-CN", { hour12: false });
}
function OriginalSource({
  botId,
  messageId,
}: {
  botId: string;
  messageId: string;
}) {
  const [item, setItem] = useState<HistoryExcerpt | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [requested, setRequested] = useState(false);
  useEffect(() => {
    let live = true;
    setItem(null);
    setError("");
    if (!requested) return;
    setBusy(true);
    void bridge
      .historySource(botId, messageId)
      .then((value) => {
        if (live) setItem(value);
      })
      .catch((e) => {
        if (live) setError(String(e));
      })
      .finally(() => {
        if (live) setBusy(false);
      });
    return () => {
      live = false;
    };
  }, [botId, messageId, requested]);
  return (
    <>
      <button
        className="text-button"
        disabled={busy || !desktop}
        onClick={() => setRequested(true)}
      >
        {busy ? "正在读取原文…" : "查看原文片段"}
      </button>
      {item && <HistorySource item={item} />}{" "}
      {error && <p role="status">原文不存在、已变化或受限，请刷新来源。</p>}
    </>
  );
}
export function SourceList({
  sources,
  botId,
}: {
  sources: MemorySource[];
  botId?: string;
}) {
  return (
    <ul className="memory-sources">
      {sources.map((s) => (
        <li key={`${s.source_kind}:${s.source_ref}`}>
          <span>
            {s.source_kind === "manual"
              ? "人工录入 / 纠正"
              : s.source_kind === "retained"
                ? "原文已删除 · 保留的来源记录"
                : "聊天消息"}{" "}
            ·{" "}
            {s.support === "full"
              ? "完整支持"
              : s.support === "partial"
                ? "部分支持"
                : "背景参考"}
            {s.state === "blocked" ? " · 已受限" : ""}
          </span>
          <time>{memoryTime(s.source_time)}</time>
          <small>来源 ID：{s.source_ref}</small>
          {s.conversation_ref && <small>原会话 ID：{s.conversation_ref}</small>}
          {botId &&
            s.source_kind === "message" &&
            s.state !== "blocked" &&
            s.live_message_id && (
              <OriginalSource
                key={`${botId}:${s.live_message_id}`}
                botId={botId}
                messageId={s.live_message_id}
              />
            )}
        </li>
      ))}
    </ul>
  );
}
export function MemoryPanelBody({
  bot,
  onClose,
}: {
  bot: Bot;
  onClose: () => void;
}) {
  const s = useMemory();
  const [query, setQuery] = useState("");
  const [editor, setEditor] = useState<MemoryItem | "new" | null>(null);
  const [content, setContent] = useState("");
  const [kind, setKind] = useState<MemoryItem["kind"]>("fact");
  const [epistemic, setEpistemic] =
    useState<MemoryItem["epistemic"]>("asserted");
  const [occurred, setOccurred] = useState("");
  const [topic, setTopic] = useState("");
  const [validFrom, setValidFrom] = useState("");
  const [validTo, setValidTo] = useState("");
  const [deleting, setDeleting] = useState<MemoryItem | null>(null);
  useEffect(() => {
    void useMemory.getState().open(bot.id);
    return () => useMemory.getState().close();
  }, [bot.id]);
  // Hide a previous scope synchronously, before the next effect starts its request.
  const scoped = s.botId === bot.id;
  const rows = scoped ? s.items : [];
  const edit = (item: MemoryItem | "new") => {
    setEditor(item);
    setContent(item === "new" ? "" : item.content);
    setKind(item === "new" ? "fact" : item.kind);
    setEpistemic(item === "new" ? "asserted" : item.epistemic);
  };
  const saving = async () => {
    const operation_id = crypto.randomUUID();
    if (editor && editor !== "new") {
      if (
        await s.mutate({
          Correct: {
            operation_id,
            target: { id: editor.id, revision: editor.revision },
            content,
          },
        })
      )
        setEditor(null);
    } else {
      const iso = (v: string) => (v ? new Date(v).toISOString() : null);
      const draft: MemoryDraft = {
        kind,
        content,
        epistemic,
        topic_key: topic.trim() || null,
        occurred_start: iso(occurred),
        occurred_end: null,
        time_precision: occurred ? "instant" : "unknown",
        time_zone: occurred
          ? Intl.DateTimeFormat().resolvedOptions().timeZone
          : null,
        valid_from: iso(validFrom),
        valid_to: iso(validTo),
        sources: [],
        algorithm_version: "manual-v1",
      };
      if (await s.mutate({ Add: { operation_id, draft } })) {
        setEditor(null);
        setOccurred("");
        setTopic("");
        setValidFrom("");
        setValidTo("");
      }
    }
  };
  return (
    <>
      <header className="settings-header">
        <div>
          <Dialog.Title>{bot.name} 的记忆</Dialog.Title>
          <Dialog.Description>
            仅此人物跨会话使用。相关记忆可能随聊天发给当前模型。
          </Dialog.Description>
        </div>
        <button
          className="icon-button"
          aria-label="关闭记忆管理"
          onClick={onClose}
        >
          <X size={19} />
        </button>
      </header>
      <div className="memory-body">
        <MemoryOperations botId={bot.id} />
        <MemorySettings key={bot.id} botId={bot.id} />
        <HistorySearch botId={bot.id} />
        {!desktop && (
          <p className="memory-help" role="status">
            浏览器为界面预览；请在 Windows 应用中管理本机记忆。
          </p>
        )}
        <form
          className="memory-toolbar"
          onSubmit={(e) => {
            e.preventDefault();
            setEditor(null);
            setDeleting(null);
            void s.search(query);
          }}
        >
          <label className="memory-search">
            <Search size={16} />
            <input
              aria-label="搜索此人物记忆"
              placeholder="搜索记忆…"
              value={query}
              maxLength={160}
              onChange={(e) => setQuery(e.target.value)}
              disabled={s.busy}
            />
          </label>
          <button className="secondary-button" disabled={s.busy}>
            搜索
          </button>
          <button
            type="button"
            className="primary-button"
            disabled={s.busy || !desktop}
            onClick={() => edit("new")}
          >
            <Plus size={15} />
            新增记忆
          </button>
        </form>
        {scoped && s.error && (
          <p className="form-error" role="alert">
            {s.error}{" "}
            <button
              className="text-button"
              onClick={() => void s.search(s.query)}
              disabled={s.busy}
            >
              刷新列表
            </button>
          </p>
        )}
        {scoped && s.indexPending && (
          <p className="memory-help">
            本地搜索词元仍在分批补齐，搜索结果可能不完整。
            <button
              className="text-button"
              onClick={() => void s.search(s.query)}
              disabled={s.busy}
            >
              继续更新
            </button>
          </p>
        )}
        {editor && (
          <form
            className="memory-editor"
            onSubmit={(e) => {
              e.preventDefault();
              void saving();
            }}
          >
            <h3>{editor === "new" ? "新增记忆" : "纠正记忆"}</h3>
            {editor === "new" && (
              <div className="memory-fields">
                <label>
                  类型
                  <select
                    value={kind}
                    onChange={(e) => setKind(e.target.value as typeof kind)}
                    disabled={s.busy}
                  >
                    <option value="fact">长期信息</option>
                    <option value="episode">共同经历</option>
                  </select>
                </label>
                <label>
                  事实性质
                  <select
                    value={epistemic}
                    onChange={(e) =>
                      setEpistemic(e.target.value as typeof epistemic)
                    }
                    disabled={s.busy}
                  >
                    {Object.entries(basis).map(([value, label]) => (
                      <option key={value} value={value}>
                        {label}
                      </option>
                    ))}
                  </select>
                </label>
              </div>
            )}
            <label>
              内容
              <textarea
                autoFocus
                rows={4}
                value={content}
                onChange={(e) => setContent(e.target.value)}
                required
                maxLength={8000}
                disabled={s.busy}
                placeholder="写下一条信息，并注明必要的背景；无需粘贴整段聊天。"
              />
            </label>
            {editor === "new" && (
              <details>
                <summary>发生时间与状态有效期（可选）</summary>
                <div className="memory-fields">
                  <label>
                    发生时间
                    <input
                      type="datetime-local"
                      value={occurred}
                      onChange={(e) => setOccurred(e.target.value)}
                      disabled={s.busy}
                    />
                  </label>
                  <label>
                    状态主题
                    <input
                      placeholder="例如：项目进度"
                      maxLength={120}
                      value={topic}
                      onChange={(e) => setTopic(e.target.value)}
                      disabled={s.busy}
                    />
                  </label>
                  <label>
                    生效时间
                    <input
                      type="datetime-local"
                      value={validFrom}
                      onChange={(e) => setValidFrom(e.target.value)}
                      disabled={s.busy}
                    />
                  </label>
                  <label>
                    失效时间
                    <input
                      type="datetime-local"
                      min={validFrom || undefined}
                      value={validTo}
                      onChange={(e) => setValidTo(e.target.value)}
                      disabled={s.busy}
                    />
                  </label>
                </div>
                <p className="memory-help">
                  真实状态变化可新增同主题记录，保留旧阶段；纠正用于原信息有误。假设、角色扮演及不确定内容不会作为现实记忆自动召回。
                </p>
              </details>
            )}
            <p className="memory-help">
              {editor === "new"
                ? "保存为独立人工来源，并保护这条记忆。"
                : "保存后旧内容及已识别来源停止用于 AI；新内容以人工来源锁定。原始聊天正文保留。"}
            </p>
            <div className="memory-actions">
              <button
                type="button"
                className="secondary-button"
                disabled={s.busy}
                onClick={() => setEditor(null)}
              >
                取消
              </button>
              <button
                className="primary-button"
                disabled={s.busy || !content.trim() || !desktop}
              >
                {s.busy ? "保存中…" : "保存记忆"}
              </button>
            </div>
          </form>
        )}
        <div aria-live="polite" aria-busy={s.loading}>
          {(!scoped || s.loading) && !rows.length ? (
            <p className="memory-empty">正在读取记忆…</p>
          ) : !rows.length ? (
            <div className="memory-empty">
              <h3>{s.query ? "没有找到相关记忆" : "还没有记忆"}</h3>
              <p>
                {s.query
                  ? "尝试换个关键词，或清空搜索查看已有记录。"
                  : "添加一条长期信息或共同经历，让这个人物在新会话中也能参考。"}
              </p>
            </div>
          ) : (
            <ul className="memory-list">
              {rows.map((item) => (
                <li key={item.id}>
                  <div className="memory-row-heading">
                    <span>
                      {!item.manual_lock && item.algorithm_version.startsWith("cognition-")
                        ? item.epistemic === "plan"
                          ? "限域观察（目标意向）"
                          : "限域观察（多来源归纳）"
                        : `${item.kind === "fact" ? "长期信息" : "共同经历"} · ${basis[item.epistemic]}`}
                      {" · "}{statuses[item.status]}
                    </span>
                    {item.manual_lock && (
                      <span className="memory-lock">
                        <LockKeyhole size={12} />
                        人工保护
                      </span>
                    )}
                  </div>
                  <p className="memory-content">
                    {item.content || "内容已清除，保留操作状态。"}
                  </p>
                  <div className="memory-meta">
                    <span>记录 {memoryTime(item.created_at)}</span>
                    <span>更新 {memoryTime(item.updated_at)}</span>
                    {item.occurred_start && (
                      <span>发生 {memoryTime(item.occurred_start)}</span>
                    )}
                    {item.valid_from && (
                      <span>生效 {memoryTime(item.valid_from)}</span>
                    )}
                    {item.valid_to && (
                      <span>有效至 {memoryTime(item.valid_to)}</span>
                    )}
                  </div>
                  <div className="memory-row-actions">
                    <button
                      className="text-button"
                      onClick={() => void s.sources(item)}
                      disabled={s.busy}
                    >
                      查看来源
                    </button>
                    {["active", "pending", "superseded"].includes(
                      item.status,
                    ) && (
                      <>
                        <button
                          className="text-button"
                          aria-label={`纠正：${item.content}`}
                          disabled={s.busy || !desktop}
                          onClick={() => {
                            setDeleting(null);
                            edit(item);
                          }}
                        >
                          <Pencil size={13} />
                          纠正
                        </button>
                        <button
                          className="text-button danger"
                          aria-label={`删除：${item.content}`}
                          disabled={s.busy || !desktop}
                          onClick={() => {
                            setEditor(null);
                            setDeleting(item);
                          }}
                        >
                          <Trash2 size={13} />
                          删除
                        </button>
                      </>
                    )}
                  </div>
                  {scoped &&
                    s.detail?.id === item.id &&
                    s.detail.revision === item.revision &&
                    (s.detail.loading ? (
                      <p className="memory-help">正在读取来源…</p>
                    ) : (
                      <SourceList sources={s.detail.sources} botId={bot.id} />
                    ))}
                  {deleting?.id === item.id && (
                    <div className="memory-delete" role="alert">
                      <p>
                        删除这条记忆？旧内容及已识别来源将停止用于
                        AI，原始聊天正文保留。无法在此撤销。
                      </p>
                      <div className="memory-actions">
                        <button
                          className="secondary-button"
                          disabled={s.busy}
                          onClick={() => setDeleting(null)}
                        >
                          取消
                        </button>
                        <button
                          className="danger-button"
                          disabled={s.busy}
                          onClick={async () => {
                            if (
                              await s.mutate({
                                Delete: {
                                  operation_id: crypto.randomUUID(),
                                  target: {
                                    id: item.id,
                                    revision: item.revision,
                                  },
                                },
                              })
                            )
                              setDeleting(null);
                          }}
                        >
                          {s.busy ? "删除中…" : "确认删除"}
                        </button>
                      </div>
                    </div>
                  )}
                </li>
              ))}
            </ul>
          )}
        </div>
        {scoped && s.next && (
          <button
            className="memory-more secondary-button"
            disabled={s.loading || s.busy}
            onClick={() => void s.more()}
          >
            {s.loading ? (
              "读取中…"
            ) : (
              <>
                加载更多
                <ChevronDown size={14} />
              </>
            )}
          </button>
        )}
      </div>
    </>
  );
}
export default function MemoryPanel({
  open,
  bot,
  onClose,
}: {
  open: boolean;
  bot?: Bot;
  onClose: () => void;
}) {
  return (
    <Dialog.Root
      open={open && !!bot}
      onOpenChange={(v) => {
        if (!v) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="memory-panel">
          {bot && <MemoryPanelBody key={bot.id} bot={bot} onClose={onClose} />}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
