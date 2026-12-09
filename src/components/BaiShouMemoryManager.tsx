import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { baishouErrorText, bridge } from "../bridge";
import type { BaiShouMemoryRecord, BaiShouMemorySearchResult } from "../types";

type MemoryList =
  | { status: "loading" }
  | { status: "ready"; records: BaiShouMemoryRecord[] }
  | { status: "error"; message: string };

const recordTime = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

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

export default function BaiShouMemoryManager({ botId, botName }: { botId: string; botName?: string }) {
  const headingId = useId();
  const searchInput = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [request, setRequest] = useState({ query: "" });
  const [list, setList] = useState<MemoryList>({ status: "loading" });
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
        const hits = request.query ? await bridge.baishouMemorySearch(botId, request.query) : null;
        if (!active) return;
        const { records } = await bridge.baishouMemoryList(botId);
        if (active) {
          setList({ status: "ready", records: hits ? matchBaiShouMemoryRecords(records, hits) : records });
        }
      } catch (error) {
        if (active) setList({ status: "error", message: baishouErrorText(error) });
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
    const labels = tags.split(/[,，]/).map((tag) => tag.trim()).filter(Boolean);
    setMutation("store");
    setStoreError("");
    setNotice("");
    try {
      const result = await bridge.baishouMemoryStore(botId, text, labels.length ? labels : undefined);
      if (result.action === "skipped") {
        setNotice("已有相近的记忆，已保留本次输入。");
      } else {
        setContent("");
        setTags("");
        setQuery("");
        reload("");
        setNotice("记忆已保存。");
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

  return (
    <section className="baishou-memory" aria-labelledby={headingId}>
      <h4 id={headingId}>{botName ? `${botName}的记忆` : "当前人物的记忆"}</h4>
      <form className="baishou-memory-search" onSubmit={(event) => {
        event.preventDefault();
        if (!mutation) reload(query.trim());
      }}>
        <label>
          搜索记忆
          <input ref={searchInput} type="search" value={query} onChange={(event) => setQuery(event.target.value)} />
        </label>
        <button className="secondary-button" type="submit" disabled={!!mutation}>搜索</button>
        {request.query && (
          <button className="text-button" type="button" disabled={!!mutation} onClick={() => {
            setQuery("");
            reload("");
          }}>查看全部</button>
        )}
      </form>

      <form className="baishou-memory-editor" onSubmit={(event) => void store(event)}>
        <label>
          记忆内容
          <textarea rows={3} value={content} disabled={!!mutation} onChange={(event) => setContent(event.target.value)} />
        </label>
        <label>
          标签（选填）
          <input value={tags} disabled={!!mutation} placeholder="多个标签用逗号分隔" onChange={(event) => setTags(event.target.value)} />
        </label>
        <button className="primary-button" type="submit" disabled={!!mutation || !content.trim()}>
          {mutation === "store" ? "正在添加…" : "添加记忆"}
        </button>
        {storeError && <p className="form-error" role="alert">添加失败。{storeError}</p>}
      </form>

      {notice && <p className="field-hint" role="status">{notice}</p>}
      {list.status === "loading" && (
        <p className="field-hint" role="status">{request.query ? "正在搜索记忆…" : "正在读取记忆…"}</p>
      )}
      {list.status === "error" && (
        <div>
          <p className="form-error" role="alert">{request.query ? "搜索失败。" : "读取失败。"}{list.message}</p>
          <button className="text-button" type="button" disabled={!!mutation} onClick={() => reload(request.query)}>重试</button>
        </div>
      )}
      {list.status === "ready" && (list.records.length ? (
        <ul className="baishou-memory-list" aria-label={request.query ? "记忆搜索结果" : "人物记忆列表"}>
          {list.records.map((record) => {
            const confirming = deleteId === record.id;
            const time = record.createdAt == null ? null : new Date(record.createdAt);
            const labels = record.tags ?? [];
            return (
              <li key={record.id}>
                <p className="baishou-memory-content">{record.content}</p>
                <div className="baishou-memory-meta">
                  {labels.length > 0 && <span>标签 · {labels.join("、")}</span>}
                  {time && Number.isFinite(time.getTime()) && (
                    <time dateTime={time.toISOString()}>{recordTime.format(time)}</time>
                  )}
                </div>
                {confirming && <p className="field-hint">删除这条记忆后无法恢复。</p>}
                {confirming && deleteError && <p className="form-error" role="alert">删除失败。{deleteError}</p>}
                <div className="baishou-memory-actions">
                  <button className="text-button" type="button" disabled={!!mutation} onClick={() => {
                    setDeleteError("");
                    setDeleteId(confirming ? null : record.id);
                  }}>
                    {confirming ? "取消" : "删除"}
                  </button>
                  {confirming && (
                    <button className="text-button baishou-memory-delete" type="button" disabled={!!mutation} onClick={() => void remove(record.id)}>
                      {mutation === "delete" ? "正在删除…" : "确认删除"}
                    </button>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="field-hint" role="status">
          {request.query ? `未找到与“${request.query}”匹配的记忆。` : "当前人物还没有记忆。可以在上方手动添加。"}
        </p>
      ))}
    </section>
  );
}
