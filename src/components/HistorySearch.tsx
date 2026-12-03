import { useEffect, useState } from "react";
import { desktop } from "../bridge";
import { useHistory } from "../state/history";
import { useChat } from "../state/chat";
import type { HistoryExcerpt } from "../types";

export function HistorySource({ item }: { item: HistoryExcerpt }) {
  return (
    <div className="history-source">
      <p className="memory-help">
        {item.role === "user" ? "用户" : "助手"} · 记录时间{" "}
        <time>
          {new Date(item.recorded_at).toLocaleString("zh-CN", {
            hour12: false,
          })}
        </time>
      </p>
      <p className="memory-content">{item.text}</p>
      <small>
        消息 {item.message_id} · 会话 {item.conversation_id} · 字符{" "}
        {item.char_offset}–{item.char_offset + item.char_length}
      </small>
    </div>
  );
}
export default function HistorySearch({ botId }: { botId: string }) {
  const s = useHistory();
  const legacyMemoryEnabled = useChat((state) => state.legacyMemoryEnabled);
  const [query, setQuery] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [searched, setSearched] = useState(false);
  useEffect(() => {
    if (!desktop) return;
    void useHistory.getState().open(botId);
    const timer = legacyMemoryEnabled ? setInterval(
      () => void useHistory.getState().refreshStatus(),
      1500,
    ) : undefined;
    return () => {
      clearInterval(timer);
      useHistory.getState().close();
    };
  }, [botId, legacyMemoryEnabled]);
  const scoped = s.botId === botId;
  return (
    <details className="history-search">
      <summary>历史聊天搜索与查证</summary>
      <p className="memory-help">
        仅在此人物仍存在且允许 AI
        使用的聊天中查找。关键词检索可能漏掉同义或模糊表达。记录时间不代表事件发生时间。
        {legacyMemoryEnabled
          ? "只在相关查证时向当前聊天模型提供少量片段，不自动上传旧聊天整理。"
          : "搜索和索引在本机进行。"}
      </p>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setSearched(true);
          void s.search({
            text: query,
            from: from ? new Date(from).toISOString() : null,
            to: to ? new Date(to).toISOString() : null,
          });
        }}
      >
        <label>
          关键词或事件
          <input
            aria-label="搜索历史原文"
            value={query}
            maxLength={300}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="例如：以前海边灯塔的安排"
          />
        </label>
        <div className="memory-fields">
          <label>
            消息记录时间起
            <input
              type="datetime-local"
              value={from}
              onChange={(e) => setFrom(e.target.value)}
            />
          </label>
          <label>
            消息记录时间止（不含）
            <input
              type="datetime-local"
              min={from}
              value={to}
              onChange={(e) => setTo(e.target.value)}
            />
          </label>
        </div>
        <button
          className="secondary-button"
          disabled={!desktop || s.loading || (!query.trim() && !from && !to)}
        >
          搜索原文
        </button>
      </form>
      {scoped && (
        <>
          <p className="memory-help" role="status">
            {s.status?.complete
              ? "本地历史索引覆盖检查已通过。"
              : "历史索引尚未完整建立，未搜到不能确认不存在。"}{" "}
            {s.status?.building_generation
              ? s.status.active_generation
                ? "正在建立新索引，继续使用安全的当前代。"
                : "正在初次建立本地索引。"
              : ""}
          </p>
          <div className="memory-actions">
            <button
              className="text-button"
              disabled={s.building || !desktop}
              onClick={() => void s.build(false)}
            >
              {s.building ? "本地分批索引中…" : "继续本地索引"}
            </button>
            <button
              className="text-button"
              disabled={s.building || !desktop}
              onClick={() => void s.build(true)}
            >
              重建本地索引
            </button>
          </div>
          {s.error && (
            <p className="form-error" role="alert">
              {s.error} 请重试搜索或继续本地索引。
            </p>
          )}
          {s.loading ? (
            <p role="status">正在搜索…</p>
          ) : searched && !s.items.length ? (
            <p className="memory-help">
              没有找到可靠片段。
              {s.complete
                ? "可以尝试更具体的关键词。"
                : "索引尚未完整，请完成索引后重新搜索。"}
            </p>
          ) : null}
          <ul className="memory-list">
            {s.items.map((item) => (
              <li key={item.message_id}>
                <HistorySource item={item} />
                <button
                  className="text-button"
                  onClick={() => void s.neighbors(item)}
                >
                  查看邻近语境
                </button>
                {s.detail?.id === item.message_id &&
                  (s.detail.loading ? (
                    <p>正在读取语境…</p>
                  ) : (
                    s.detail.items.map((m) => (
                      <HistorySource key={m.message_id} item={m} />
                    ))
                  ))}
              </li>
            ))}
          </ul>
        </>
      )}
    </details>
  );
}
