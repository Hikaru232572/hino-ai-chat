import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { Plus, Search, Sparkles, Tag, Trash2, X } from "lucide-react";
import { baishouErrorText, bridge } from "../bridge";
import type { BaiShouMemoryRecord, BaiShouMemorySearchResult } from "../types";

type MemoryList =
  | { status: "loading" }
  | { status: "ready"; records: BaiShouMemoryRecord[] }
  | { status: "error"; message: string };

const recordTime = new Intl.DateTimeFormat(undefined, {
  dateStyle: "medium",
  timeStyle: "short",
});

export function matchBaiShouMemoryRecords(
  records: BaiShouMemoryRecord[],
  hits: BaiShouMemorySearchResult,
): BaiShouMemoryRecord[] {
  const remaining = new Map(records.map((record) => [record.id, record]));
  const matches: BaiShouMemoryRecord[] = [];
  for (const hit of [...hits.keyword, ...hits.vector]) {
    if (hit.sourceType != null && hit.sourceType !== "memory") continue;
    // messageId is normally an embedding ID. Older hits can omit sourceId.
    const id = hit.sourceId ?? hit.messageId;
    const record = remaining.get(id);
    if (record) {
      matches.push(record);
      remaining.delete(id);
    }
  }
  return matches;
}

export default function BaiShouMemoryManager({
  botId,
  botName,
}: {
  botId: string;
  botName?: string;
}) {
  const headingId = useId();
  const searchInput = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [request, setRequest] = useState({ query: "" });
  const [list, setList] = useState<MemoryList>({ status: "loading" });
  const [composerOpen, setComposerOpen] = useState(false);
  const [content, setContent] = useState("");
  const [tags, setTags] = useState("");
  const [deleteId, setDeleteId] = useState<string | null>(null);
  const [mutation, setMutation] = useState<"store" | "delete" | null>(null);
  const [storeError, setStoreError] = useState("");
  const [deleteError, setDeleteError] = useState("");
  const [notice, setNotice] = useState("");

  useEffect(() => {
    let active = true;
    const load = async () => {
      try {
        const hits = request.query
          ? await bridge.baishouMemorySearch(botId, request.query)
          : null;
        if (!active) return;
        const { records } = await bridge.baishouMemoryList(botId);
        if (active) {
          setList({
            status: "ready",
            records: hits ? matchBaiShouMemoryRecords(records, hits) : records,
          });
        }
      } catch (error) {
        if (active)
          setList({ status: "error", message: baishouErrorText(error) });
      }
    };
    void load();
    return () => {
      active = false;
    };
  }, [botId, request]);

  const reload = (nextQuery: string) => {
    setDeleteId(null);
    setDeleteError("");
    setList({ status: "loading" });
    setRequest({ query: nextQuery });
  };

  const store = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const text = content.trim();
    if (!text || mutation) return;
    const labels = tags
      .split(/[,，]/)
      .map((tag) => tag.trim())
      .filter(Boolean);
    setMutation("store");
    setStoreError("");
    setNotice("");
    try {
      const result = await bridge.baishouMemoryStore(
        botId,
        text,
        labels.length ? labels : undefined,
      );
      if (result.action === "skipped") {
        setNotice("已有相近的记忆，已保留本次输入。");
      } else {
        setContent("");
        setTags("");
        setQuery("");
        setComposerOpen(false);
        reload("");
        setNotice("记忆已安全写入本机。");
      }
    } catch (error) {
      setStoreError(baishouErrorText(error));
    } finally {
      setMutation(null);
    }
  };

  const remove = async (id: string) => {
    if (mutation || deleteId !== id) return;
    setMutation("delete");
    setDeleteError("");
    setNotice("");
    try {
      await bridge.baishouMemoryDelete(botId, id);
      reload(request.query);
      setNotice("记忆已删除。");
      searchInput.current?.focus();
    } catch (error) {
      setDeleteError(baishouErrorText(error));
    } finally {
      setMutation(null);
    }
  };

  const count = list.status === "ready" ? list.records.length : 0;

  return (
    <section className="v2-mem-manager" aria-labelledby={headingId}>
      <div className="v2-mem-head">
        <div className="v2-mem-title-row">
          <h4 id={headingId}>
            {botName ? `${botName} 的记忆库` : "当前人物的记忆库"}
          </h4>
          {list.status === "ready" && (
            <span className="v2-mini-tag tabular-nums">{count} 条</span>
          )}
        </div>
        <button
          type="button"
          className={`v2-btn-ghost ${composerOpen ? "is-open" : ""}`}
          onClick={() => setComposerOpen((v) => !v)}
        >
          {composerOpen ? <X size={13} /> : <Plus size={13} />}
          <span>{composerOpen ? "收起录入" : "记下一条"}</span>
        </button>
      </div>

      {/* Sleek Search Bar */}
      <form
        className="v2-mem-search-bar"
        onSubmit={(event) => {
          event.preventDefault();
          if (!mutation) reload(query.trim());
        }}
      >
        <Search size={14} className="v2-mem-search-icon" />
        <input
          ref={searchInput}
          type="search"
          aria-label="搜索记忆"
          placeholder="搜索关键词或语义片段…"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        {request.query && (
          <button
            type="button"
            className="v2-mem-clear"
            disabled={!!mutation}
            onClick={() => {
              setQuery("");
              reload("");
            }}
          >
            全部
          </button>
        )}
        <button
          type="submit"
          className="v2-btn-ghost v2-mem-search-submit"
          disabled={!!mutation}
        >
          搜索
        </button>
      </form>

      {/* Collapsible Add Memory Card */}
      {composerOpen && (
        <form
          className="v2-mem-composer"
          onSubmit={(event) => void store(event)}
        >
          <label className="v2-field">
            <span>记忆内容</span>
            <textarea
              rows={3}
              value={content}
              disabled={!!mutation}
              placeholder="例如：我更喜欢简洁克制的界面设计，周末常去咖啡馆写代码…"
              onChange={(event) => setContent(event.target.value)}
            />
          </label>
          <div className="v2-mem-composer-foot">
            <div className="v2-mem-tag-input">
              <Tag size={13} />
              <input
                value={tags}
                disabled={!!mutation}
                placeholder="标签（可选，逗号分隔）"
                onChange={(event) => setTags(event.target.value)}
              />
            </div>
            <button
              className="v2-pill-cta"
              type="submit"
              disabled={!!mutation || !content.trim()}
            >
              {mutation === "store" ? "正在保存…" : "保存记忆"}
            </button>
          </div>
          {storeError && (
            <p className="form-error" role="alert">
              添加失败。{storeError}
            </p>
          )}
        </form>
      )}

      {notice && (
        <p className="v2-notice-ok" role="status">
          {notice}
        </p>
      )}

      {list.status === "loading" && (
        <p className="v2-field-hint" role="status">
          {request.query ? "正在检索记忆…" : "正在读取记忆…"}
        </p>
      )}

      {list.status === "error" && (
        <div className="v2-mem-error-row">
          <p className="form-error" role="alert">
            {request.query ? "搜索失败。" : "读取失败。"}
            {list.message}
          </p>
          <button
            className="v2-btn-ghost"
            type="button"
            disabled={!!mutation}
            onClick={() => reload(request.query)}
          >
            重试
          </button>
        </div>
      )}

      {list.status === "ready" &&
        (list.records.length > 0 ? (
          <ul
            className="v2-mem-cards"
            aria-label={request.query ? "记忆搜索结果" : "人物记忆列表"}
          >
            {list.records.map((record) => {
              const confirming = deleteId === record.id;
              const time =
                record.createdAt == null ? null : new Date(record.createdAt);
              const labels = record.tags ?? [];
              return (
                <li key={record.id} className="v2-mem-card">
                  <p className="v2-mem-card-text">{record.content}</p>
                  <div className="v2-mem-card-foot">
                    <div className="v2-mem-card-meta">
                      {labels.map((lbl) => (
                        <span key={lbl} className="v2-mem-pill">
                          #{lbl}
                        </span>
                      ))}
                      {time && Number.isFinite(time.getTime()) && (
                        <time
                          className="v2-mem-time tabular-nums"
                          dateTime={time.toISOString()}
                        >
                          {recordTime.format(time)}
                        </time>
                      )}
                    </div>
                    <div className="v2-mem-card-actions">
                      {confirming ? (
                        <>
                          <button
                            type="button"
                            className="v2-btn-ghost"
                            disabled={!!mutation}
                            onClick={() => {
                              setDeleteError("");
                              setDeleteId(null);
                            }}
                          >
                            取消
                          </button>
                          <button
                            type="button"
                            className="v2-btn-danger"
                            disabled={!!mutation}
                            onClick={() => void remove(record.id)}
                          >
                            {mutation === "delete" ? "删除中…" : "确认删除"}
                          </button>
                        </>
                      ) : (
                        <button
                          type="button"
                          className="v2-icon-btn v2-mem-del-icon"
                          title="删除这条记忆"
                          aria-label="删除记忆"
                          disabled={!!mutation}
                          onClick={() => {
                            setDeleteError("");
                            setDeleteId(record.id);
                          }}
                        >
                          <Trash2 size={13.5} />
                        </button>
                      )}
                    </div>
                  </div>
                  {confirming && deleteError && (
                    <p className="form-error" role="alert">
                      删除失败。{deleteError}
                    </p>
                  )}
                </li>
              );
            })}
          </ul>
        ) : (
          <div className="v2-mem-empty">
            <Sparkles size={16} />
            <p role="status">
              {request.query
                ? `未找到与「${request.query}」匹配的记忆。`
                : "这里还很安静。对话后 Hino 会沉淀记忆，也可以点右上角手动记下一条。"}
            </p>
          </div>
        ))}
    </section>
  );
}
