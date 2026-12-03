import { useEffect, useState } from "react";
import { bridge, desktop } from "../bridge";
import { useChat } from "../state/chat";
import { useMemorySettings } from "../state/memory-settings";
import type { MemoryRemoteAuthorization, MemorySettingsStatus } from "../types";

const states: Record<string, string> = {
  pending: "等待空闲",
  running: "正在整理",
  retry_wait: "等待重试",
  paused: "已暂停",
  succeeded: "已完成",
  invalidated: "待重新检查",
};
const reasons: Record<string, string> = {
  auth: "鉴权失败，请检查服务配置",
  model: "模型不可用",
  quota: "提供方额度不足",
  daily_budget: "本地日预算不足，额度重置后继续",
  backfill_reserve: "预留新聊天整理额度，晚间重新检查",
  route_backoff: "接收端限流，等待退避结束",
  rate_limit_unknown: "接收端返回 429，额度状态未知",
  rate_limited: "接收端限流",
  source_changed: "来源已编辑",
  repair_window_too_large: "编辑后的窗口超出整理限制",
  network: "网络连接失败",
  server: "服务暂时不可用",
  capability: "需验证模型输出上限",
  input_too_large: "单轮超出输入预算，范围未跳过",
  invalid_proposal: "提案格式或来源校验失败",
  truncated: "输出未完整结束",
  stale: "来源或操作状态变化",
  stale_or_private: "来源、配置或隐私状态需重新检查",
  privacy: "隐私操作尚未解决",
  user_paused: "用户暂停",
  authorization_required: "此用途的发送授权缺失、已撤销或已到期",
  protected_payload: "发现可识别的凭证格式，本批留在本地",
  cancelled: "已让出前台，等待空闲",
  configuration_changed: "配置已变化",
  restart_recheck: "重启后重新检查",
  exit_recheck: "退出后重新检查",
};

function useRecipient(botId: string, model: string, organizer: boolean, refresh: number) {
  const [result, setResult] = useState<{ botId: string; model: string; route: MemoryRemoteAuthorization }>();
  useEffect(() => {
    let current = true;
    setResult(undefined);
    if (desktop && model) {
      void bridge.memoryRemoteAuthorization(botId, model, organizer).then((route) => {
        if (current) setResult({ botId, model, route });
      }).catch(() => undefined);
    }
    return () => { current = false; };
  }, [botId, model, organizer, refresh]);
  return result?.botId === botId && result.model === model ? result.route : undefined;
}

function expiryText(expires: number) {
  return new Date(expires * 1000).toLocaleString("zh-CN");
}

export function ChatHistoryAuthorization({ botId, attachmentsOnly = false }: { botId: string; attachmentsOnly?: boolean }) {
  const providers = useChat((state) => state.providers);
  const [model, setModel] = useState("claude-code");
  const [refresh, setRefresh] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const route = useRecipient(botId, model, false, refresh);
  async function update(confirmation: string | null) {
    setBusy(true);
    setError("");
    try {
      await bridge.setMemoryChatAuthorization(botId, model, confirmation);
    } catch (e) {
      setError(String(e));
    } finally {
      setRefresh((value) => value + 1);
      setBusy(false);
    }
  }
  return (
    <details>
      <summary>{attachmentsOnly ? "历史附件授权" : "回答时使用历史与记忆"}</summary>
      <p className="memory-help">
        {attachmentsOnly
          ? "授权后，当前 Agent 接收方可在 30 天内接收当前人物的历史附件及其派生上下文。可随时撤回，撤回会停止后续发送。本轮附件不受此授权影响。接收方有自己的留存政策。"
          : "默认发送本轮输入与配置的人格。授权后，回答模型可在 30 天内接收此人物相关的历史原文、已形成的记忆和 Agent 会话上下文，以及历史附件及其派生上下文。本轮附件不受此授权影响。接收方有自己的留存政策。撤回会停止后续发送。"}
      </p>
      {!attachmentsOnly && <label>
        回答模型
        <select value={model} disabled={busy} onChange={(e) => setModel(e.target.value)}>
          <option value="claude-code">当前 Agent 模型</option>
          {providers.flatMap((provider) => provider.models.map((entry) => (
            <option key={entry.id} value={entry.id}>{provider.name} · {entry.name}</option>
          )))}
        </select>
      </label>}
      <p className="memory-help" role="status">
        {route ? `${route.model_label} · ${route.recipient}${route.expires_at ? ` · 到期 ${expiryText(route.expires_at)}` : " · 待授权"}`
          : "请确认所选模型已配置并可用。"}
      </p>
      <button className="secondary-button" disabled={busy || !route}
        onClick={() => { if (route) void update(route.expires_at ? null : route.confirmation); }}>
        {route?.expires_at ? "撤回历史授权" : attachmentsOnly ? "允许当前 Agent 使用历史附件" : "允许回答模型使用历史与记忆"}
      </button>
      {error && <p className="form-error" role="alert">{error}</p>}
    </details>
  );
}

export default function MemorySettings({ botId }: { botId: string }) {
  const s = useMemorySettings();
  const providers = useChat((v) => v.providers);
  const [model, setModel] = useState("");
  const [enabled, setEnabled] = useState(false);
  const [initialized, setInitialized] = useState(false);
  const [range, setRange] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [consent, setConsent] = useState(false);
  const [sending, setSending] = useState(false);
  const [rangeNotice, setRangeNotice] = useState("");
  const [routeRefresh, setRouteRefresh] = useState(0);
  const [rangeOptions, setRangeOptions] = useState<
    NonNullable<MemorySettingsStatus["ranges"]>
  >([]);
  const [moreRanges, setMoreRanges] = useState(false);
  useEffect(() => {
    if (!desktop) return;
    void s.open(botId);
    const timer = setInterval(
      () => void useMemorySettings.getState().refresh(),
      5000,
    );
    return () => {
      clearInterval(timer);
      useMemorySettings.getState().close();
    };
  }, [botId]);
  const value = s.botId === botId ? s.value : null;
  const recipient = useRecipient(botId, model, true, routeRefresh);
  const backfillRecipient = useRecipient(botId, value?.model_entry_id ?? "", true, routeRefresh);
  async function revoke(lane: "live" | "backfill") {
    try {
      await bridge.revokeMemoryOrganizerAuthorization(botId, lane);
      if (lane === "live") setEnabled(false);
      else setConsent(false);
      setRouteRefresh((v) => v + 1);
      await s.refresh();
    } catch (error) {
      setRangeNotice(String(error));
    }
  }
  useEffect(() => {
    if (value && !initialized) {
      setModel(value.model_entry_id ?? "");
      setEnabled(value.enabled && Boolean(value.live_expires_at));
      setInitialized(true);
      setRangeOptions(value.ranges ?? []);
      setMoreRanges(value.ranges?.length === 50);
    }
  }, [value, initialized]);
  return (
    <details className="memory-organizer">
      <summary>
        自动整理 ·{" "}
        {value?.paused_reason
          ? "需要处理"
          : value?.enabled
            ? value.live_expires_at ? "已启用" : "待确认授权"
            : value?.auto_from_seq != null
              ? "已暂停"
              : "默认关闭"}
      </summary>
      <p className="memory-help">
        仅整理此人物。启用后，新聊天会发给你独立选择的整理模型，可能产生 API
        费用。已有聊天只在本地索引，不会默认上传。
      </p>
      {!desktop ? (
        <p className="memory-help">请在桌面应用中配置云整理。</p>
      ) : !value ? (
        <p role="status">{s.error || "正在读取整理设置…"}</p>
      ) : (
        <>
          {value.paused_reason && (
            <p className="form-error" role="alert">
              整理已暂停：{reasons[value.paused_reason] ?? value.paused_reason}
              。处理原因后保存设置或重新检查任务。
            </p>
          )}
          <form
            onSubmit={(e) => {
              e.preventDefault();
              if (enabled && !recipient) return;
              void s.save(model || null, enabled, recipient?.confirmation)
                .then(() => setRouteRefresh((v) => v + 1));
            }}
          >
            <label>
              整理模型
              <select
                value={model}
                onChange={(e) => {
                  setModel(e.target.value);
                  setEnabled(false);
                  setConsent(false);
                }}
                disabled={s.busy}
                required={enabled}
              >
                <option value="">独立选择模型</option>
                {providers.map((p) => (
                  <optgroup key={p.id} label={p.name}>
                    {p.models.map((m) => (
                      <option key={m.id} value={m.id}>
                        {m.name}
                      </option>
                    ))}
                  </optgroup>
                ))}
              </select>
            </label>
            <label className="organizer-consent">
              <input
                type="checkbox"
                checked={enabled}
                onChange={(e) => setEnabled(e.target.checked)}
                disabled={s.busy}
              />
              允许此人物此后产生的新聊天及相关派生记忆进行云整理（30 天）
            </label>
            <p className="memory-help">
              {recipient ? `接收方 ${recipient.recipient}${recipient.expires_at ? ` · 到期 ${expiryText(recipient.expires_at)}` : ""}。` : "请选择整理接收方。"}
              接收方有自己的留存政策。模型需在模型预算中验证输出上限，前台聊天优先。
            </p>
            <div className="organizer-actions">
              <button className="primary-button" disabled={s.busy || (enabled && !recipient)}>
                {s.busy ? "正在保存…" : "保存整理设置"}
              </button>
              {value.enabled && (
                <button
                  type="button"
                  className="secondary-button"
                  disabled={s.busy}
                  onClick={() => {
                    setEnabled(false);
                    void s.save(value.model_entry_id, false);
                  }}
                >
                  暂停整理
                </button>
              )}
              <button type="button" className="secondary-button"
                disabled={s.busy || !value.model_entry_id} onClick={() => void revoke("live")}>
                撤回新聊天整理授权
              </button>
              <button
                type="button"
                className="secondary-button"
                disabled={s.busy}
                onClick={() => void s.refresh()}
              >
                刷新状态
              </button>
            </div>
          </form>
          <p className="memory-help" role="status">
            {value.budget_day}{" "}
            全局预算：HTTP {value.budget.attempts}/20 次，输入{" "}
            {value.budget.input_reserved}/160000，输出{" "}
            {value.budget.output_reserved}/20000。
          </p>
          <p className="memory-help">
            按本地日保守预留；失败、取消、重试也计入。此处不是服务商账单的绝对金额上限。
          </p>
          {s.error && (
            <p className="form-error" role="alert">
              {s.error}
            </p>
          )}
          <ChatHistoryAuthorization botId={botId} />
          {rangeNotice && <p className="memory-help" role="status">{rangeNotice}</p>}
          <details>
            <summary>上传整理指定旧聊天</summary>
            <form
              onSubmit={async (e) => {
                e.preventDefault();
                if (!backfillRecipient) return;
                setSending(true);
                setRangeNotice("");
                try {
                  await bridge.authorizeMemoryBackfill(
                    botId,
                    range,
                    Number(from),
                    Number(to),
                    backfillRecipient.confirmation,
                  );
                  setConsent(false);
                  setRangeNotice(
                    "已保存此范围授权，等待空闲及可用预算。",
                  );
                  await s.refresh();
                } catch (e) {
                  setRangeNotice(String(e));
                } finally {
                  setSending(false);
                }
              }}
            >
              <label>
                此人物的聊天
                <select
                  value={range}
                  onChange={(e) => {
                    setRange(e.target.value);
                    const r = rangeOptions.find(
                      (r) => r.conversation_id === e.target.value,
                    );
                    setFrom(r ? String(Math.max(0, r.first_seq - 1)) : "");
                    setTo(r ? String(r.last_seq) : "");
                    setConsent(false);
                  }}
                  required
                >
                  <option value="">请选择聊天</option>
                  {rangeOptions.map((r) => (
                    <option key={r.conversation_id} value={r.conversation_id}>
                      {r.title}（{r.message_count} 条消息）
                    </option>
                  ))}
                </select>
              </label>
              {moreRanges && (
                <button
                  type="button"
                  className="secondary-button"
                  disabled={sending}
                  onClick={async () => {
                    const before = rangeOptions.at(-1)?.position;
                    if (before === undefined) return;
                    setSending(true);
                    try {
                      const next = await bridge.memoryHistoryRanges(
                        botId,
                        before,
                      );
                      setRangeOptions((v) => [...v, ...next]);
                      setMoreRanges(next.length === 50);
                    } catch (e) {
                      setRangeNotice(String(e));
                    } finally {
                      setSending(false);
                    }
                  }}
                >
                  加载更早聊天
                </button>
              )}
              <div className="organizer-range">
                <label>
                  起点序号（不含）
                  <input
                    type="number"
                    min="0"
                    step="1"
                    value={from}
                    onChange={(e) => {
                      setFrom(e.target.value);
                      setConsent(false);
                    }}
                    required
                  />
                </label>
                <label>
                  终点序号（含）
                  <input
                    type="number"
                    min="1"
                    step="1"
                    value={to}
                    onChange={(e) => {
                      setTo(e.target.value);
                      setConsent(false);
                    }}
                    required
                  />
                </label>
              </div>
              <label className="organizer-consent">
                <input
                  type="checkbox"
                  checked={consent}
                  onChange={(e) => setConsent(e.target.checked)}
                />
                我允许将此人物、此聊天的指定完整轮次及相应派生记忆
                {backfillRecipient ? `发给 ${backfillRecipient.recipient}（30 天）` : "发给已保存的整理接收方（请先配置）"}
              </label>
              <button
                className="secondary-button"
                disabled={
                  !backfillRecipient || !consent || !range || sending || Number(to) <= Number(from)
                }
              >
                {sending ? "正在保存…" : "授权此范围"}
              </button>
              <button type="button" className="secondary-button" disabled={sending}
                onClick={() => void revoke("backfill")}>
                撤回此人物全部旧聊天整理授权
              </button>
            </form>
          </details>
          <details>
            <summary>最近任务（最多 50 条）</summary>
            {value.jobs.length === 0 ? (
              <p className="memory-help">
                尚无任务。累积 20 个完整轮次或等待 24 小时后，空闲时整理。
              </p>
            ) : (
              <ul className="organizer-jobs">
                {value.jobs.map((j) => (
                  <li key={j.job_id}>
                    <strong>{states[j.status] ?? j.status}</strong> ·{" "}
                    {j.lane === "backfill" ? "旧聊天" : "新聊天"}（{j.from_seq},{" "}
                    {j.to_seq}]
                    <small>
                      {j.error_code && (reasons[j.error_code] ?? j.error_code)}{" "}
                      · 已自动重试 {j.retry_count}/2
                      {j.next_run > 0 &&
                        ` · ${new Date(j.next_run * 1000).toLocaleString("zh-CN")} 后重试`}
                    </small>
                    {j.status === "paused" && (
                      <button
                        className="secondary-button"
                        disabled={s.busy}
                        onClick={() => void s.retry(j.job_id)}
                      >
                        重新检查任务
                      </button>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </details>
        </>
      )}
    </details>
  );
}
