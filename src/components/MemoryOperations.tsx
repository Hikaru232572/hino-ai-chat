import { useEffect, useState } from "react";
import { bridge, desktop } from "../bridge";
import { useMemoryControls } from "../state/memory-controls";
import { useMemory } from "../state/memory";
import { useChat } from "../state/chat";
import type { ControlOperation, MemoryItem } from "../types";

const labels: Record<string, string> = {
  applied: "已完成",
  cancelled: "已取消",
  awaiting_confirmation: "等待确认",
  blocked_until_resolution: "临时保护 · 相关请求已阻止",
  failed: "操作失败 · 可重试",
};
const intents = {
  remember: "记住",
  correct: "纠正错误事实",
  state_change: "更新真实状态",
  forget: "遗忘范围",
};
export function ControlReceipt({ op }: { op: ControlOperation }) {
  return (
    <div role="status" className="memory-control-receipt">
      <strong>
        {intents[op.intent]} · {labels[op.status] ?? op.status}
      </strong>
      {op.status === "applied" ? (
        <p>
          {op.intent === "forget"
            ? "选定范围的永久屏蔽已提交；已识别来源及关联复述停止用于 AI。"
            : "本地数据库已保存人工确认结果。"}
          {op.receipt
            ? ` 本次记忆变更 ${op.receipt.affected_ids.length} 项。`
            : ""}
          {op.intent === "forget" &&
            "原始聊天可在本地保留；这不是磁盘物理删除，已发送给服务商的文本无法撤回。"}
        </p>
      ) : op.status === "cancelled" ? (
        <p>
          本次临时操作已取消；既有永久规则保留。被阻止的聊天需自行重新发送。
        </p>
      ) : (
        <p>
          {op.intent === "forget"
            ? "仅已定位候选及其已识别依赖处于临时隔离，尚未完成遗忘。范围未确定时阻止此人物相关请求。"
            : "请核实具体内容、性质与目标；尚未保存新事实。"}
        </p>
      )}
      {op.status === "applied" && (
        <details>
          <summary>查看实际提交范围</summary>
          {!!op.applied_targets?.length && (
            <p>
              规则目标：
              {op.applied_targets
                .map(
                  (t) =>
                    `${t.kind === "memory" ? "记忆" : "消息"} ${t.id}（提交时修订 ${t.revision}）`,
                )
                .join("、")}
            </p>
          )}
          {!!op.receipt?.affected_ids.length && (
            <p>已变更记忆 ID：{op.receipt.affected_ids.join("、")}</p>
          )}
        </details>
      )}
    </div>
  );
}
function OperationEditor({ op }: { op: ControlOperation }) {
  const s = useMemoryControls();
  const [query, setQuery] = useState(op.body);
  const [content, setContent] = useState(
    op.intent === "remember" ? op.body : "",
  );
  const [basis, setBasis] = useState<MemoryItem["epistemic"]>("asserted");
  const [chosen, setChosen] = useState<string[]>([]);
  const pending = !["applied", "cancelled"].includes(op.status);
  const targetKey = (t: ControlOperation["candidates"][number]["target"]) =>
    `${t.kind}:${t.id}`;
  const resolve = async (action: Parameters<typeof s.resolve>[1]) => {
    if (await s.resolve(op, action)) {
      const updated = useMemoryControls
        .getState()
        .items.find((v) => v.operation_id === op.operation_id);
      if (updated)
        useChat.setState((v) => ({
          localControls: { ...v.localControls, [op.bot_id]: updated },
        }));
      if (useMemory.getState().botId === op.bot_id)
        void useMemory.getState().search(useMemory.getState().query);
    }
  };
  return (
    <section
      className="memory-operation"
      aria-label={`${intents[op.intent]}操作`}
    >
      <ControlReceipt op={op} />
      <small>
        操作 {op.operation_id} · 范围版本 {op.revision}
      </small>
      {op.failure_code && (
        <p role="alert">
          提交未完成或候选已变化。临时保护仍保留；请重新定位、确认重试或取消。
        </p>
      )}
      {pending && (
        <>
          {op.intent !== "remember" && (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void resolve({ action: "relocate", query });
              }}
            >
              <label>
                修改范围描述
                <input
                  value={query}
                  maxLength={160}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder="例如：咖啡偏好、纸舟项目"
                  disabled={s.busy}
                />
              </label>
              <button
                className="secondary-button"
                disabled={s.busy || !desktop}
              >
                本地重新定位
              </button>
            </form>
          )}
          {!op.candidates.length && op.intent !== "remember" && (
            <p>
              未定位到候选。请补充关键词后重新定位，或取消本次操作；不会隔离全部旧资料。
            </p>
          )}
          {!!op.candidates.length && (
            <fieldset disabled={s.busy}>
              <legend>选择确切范围（默认均不选）</legend>
              {op.candidates.map((c) => (
                <label className="control-candidate" key={targetKey(c.target)}>
                  <input
                    type={op.intent === "forget" ? "checkbox" : "radio"}
                    name={`scope-${op.operation_id}`}
                    checked={chosen.includes(targetKey(c.target))}
                    disabled={c.changed}
                    onChange={(e) =>
                      setChosen((v) =>
                        op.intent !== "forget"
                          ? [targetKey(c.target)]
                          : e.target.checked
                            ? [...v, targetKey(c.target)]
                            : v.filter((k) => k !== targetKey(c.target)),
                      )
                    }
                  />
                  <span>
                    {c.content || "内容已清理"}
                    <small>
                      {c.target.kind === "memory" ? "长期记忆" : "原始消息"} ·{" "}
                      {c.target.id} · 修订 {c.target.revision}
                      {c.changed ? " · 已变化，须重新定位" : ""}
                    </small>
                    {c.conversation_id && (
                      <small>会话 {c.conversation_id}</small>
                    )}
                    {c.sources.map((source) => (
                      <small key={source.source_ref}>
                        来源 {source.source_ref} ·{" "}
                        {source.source_kind === "retained"
                          ? "原文已删除"
                          : source.source_kind === "manual"
                            ? "人工确认"
                            : "聊天"}{" "}
                        ·{" "}
                        {source.support === "full"
                          ? "完整支持"
                          : source.support === "partial"
                            ? "部分支持"
                            : "背景"}
                      </small>
                    ))}
                  </span>
                </label>
              ))}
            </fieldset>
          )}
          {op.intent === "forget" ? (
            <p className="memory-help">
              选中记忆及其来源、同轮消息、可追踪的后续复述和衍生资料将停止用于
              AI。未选候选的临时限制会释放；其他既有规则仍适用。无法追踪的旧复述可能继续阻止请求。
            </p>
          ) : (
            <>
              <label>
                确认要保存的具体内容
                <textarea
                  rows={3}
                  maxLength={8000}
                  value={content}
                  onChange={(e) => setContent(e.target.value)}
                  disabled={s.busy}
                />
              </label>
              <label>
                事实性质
                <select
                  value={basis}
                  onChange={(e) =>
                    setBasis(e.target.value as MemoryItem["epistemic"])
                  }
                  disabled={s.busy}
                >
                  <option value="asserted">用户明确表述</option>
                  <option value="plan">计划</option>
                  <option value="uncertain">不确定</option>
                  <option value="hypothetical">假设</option>
                  <option value="roleplay">角色扮演</option>
                </select>
              </label>
              <p className="memory-help">
                {op.intent === "state_change"
                  ? "真实变化：保留旧阶段，新状态人工保护。"
                  : "原事实错误时使旧事实失效；新事实人工保护。"}
                本地处理，不调用整理模型。
              </p>
            </>
          )}
          {op.restoration_required && (
            <p role="status">
              这段内容命中既有屏蔽。若确认重新保存，将建立新的人工来源；旧记忆、旧聊天及永久屏蔽规则保持。
            </p>
          )}
          <div className="memory-actions">
            <button
              className="secondary-button"
              disabled={s.busy || !desktop}
              onClick={() => void resolve({ action: "cancel" })}
            >
              取消本次操作
            </button>
            {op.restoration_required ? (
              <button
                className="primary-button"
                disabled={s.busy || !desktop || !content.trim()}
                onClick={() =>
                  void resolve({ action: "restore", content, epistemic: basis })
                }
              >
                确认以新人工来源重新记住
              </button>
            ) : (
              <button
                className="primary-button"
                disabled={
                  s.busy ||
                  !desktop ||
                  (op.intent !== "remember" && !chosen.length) ||
                  (op.intent !== "forget" && !content.trim())
                }
                onClick={() =>
                  void resolve({
                    action: "confirm",
                    selected: op.candidates
                      .filter((c) => chosen.includes(targetKey(c.target)))
                      .map((c) => c.target),
                    content: op.intent === "forget" ? null : content,
                    epistemic: op.intent === "forget" ? null : basis,
                  })
                }
              >
                {s.busy
                  ? "正在提交…"
                  : op.status === "failed"
                    ? "确认范围并重试"
                    : "确认选定范围"}
              </button>
            )}
          </div>
        </>
      )}
    </section>
  );
}
export default function MemoryOperations({
  botId,
  refreshKey,
}: {
  botId: string;
  refreshKey?: string;
}) {
  const s = useMemoryControls();
  const [text, setText] = useState("");
  const [error, setError] = useState("");
  const [sending, setSending] = useState(false);
  useEffect(() => {
    void useMemoryControls.getState().open(botId);
    setText("");
    setError("");
  }, [botId, refreshKey]);
  return (
    <details className="memory-operations" open>
      <summary>记忆操作与恢复</summary>
      <form
        onSubmit={async (e) => {
          e.preventDefault();
          setSending(true);
          setError("");
          try {
            const op = await bridge.interpretMemoryControl(
              botId,
              null,
              crypto.randomUUID(),
              text,
            );
            if (op) {
              setText("");
              await s.refresh();
            } else
              setError(
                "未识别为明确指令。可输入：记住：…、纠正之前的记忆：…、更新记忆：…、忘记…",
              );
          } catch (e) {
            setError(String(e));
          } finally {
            setSending(false);
          }
        }}
      >
        <label>
          本地记忆指令
          <input
            value={text}
            onChange={(e) => setText(e.target.value)}
            maxLength={8000}
            placeholder="记住：我计划明年写书"
            disabled={sending}
          />
        </label>
        <button
          className="secondary-button"
          disabled={sending || !text.trim() || !desktop}
        >
          {sending ? "正在处理…" : "本地处理"}
        </button>
      </form>
      <button
        className="text-button"
        disabled={s.busy}
        onClick={() => void s.refresh()}
      >
        刷新待处理操作
      </button>
      {(error || s.error) && (
        <p className="form-error" role="alert">
          {error || s.error}
        </p>
      )}
      {s.botId === botId &&
        s.items.map((op) => (
          <OperationEditor
            key={`${botId}:${op.operation_id}:${op.revision}`}
            op={op}
          />
        ))}
      {s.botId === botId && !s.items.length && (
        <p className="memory-help">
          没有待处理操作。重启后可在此恢复确认，不会自动重发聊天或付费请求。
        </p>
      )}
    </details>
  );
}
