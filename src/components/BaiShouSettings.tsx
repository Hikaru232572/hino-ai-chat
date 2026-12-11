import { useEffect, useState } from "react";
import { RefreshCw } from "lucide-react";
import { baishouErrorText, bridge, desktop } from "../bridge";
import { useChat } from "../state/chat";
import type { BaiShouMemoryStatus } from "../types";
import BaiShouMemoryManager from "./BaiShouMemoryManager";
import { ChatHistoryAuthorization } from "./MemorySettings";

const statusLabel: Record<BaiShouMemoryStatus["status"], string> = {
  disabled: "未启用",
  stopped: "已停止",
  starting: "正在启动",
  ready: "运行就绪",
  stale_lock: "需要恢复",
  unavailable: "不可用",
};

export default function BaiShouSettings() {
  const botId = useChat((state) => state.currentBotId);
  const botName = useChat(
    (state) => state.bots.find((bot) => bot.id === state.currentBotId)?.name,
  );
  const [value, setValue] = useState<BaiShouMemoryStatus>();
  const [busy, setBusy] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!desktop || busy) return;
    let active = true;
    const refresh = async () => {
      try {
        const next = await bridge.baishouMemoryStatus();
        if (active) setValue(next);
      } catch (failure) {
        if (active) setError(baishouErrorText(failure));
      }
    };
    void refresh();
    const timer = window.setInterval(() => void refresh(), 2000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [busy]);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError("");
    try {
      await action();
      setConfirmed(false);
    } catch (failure) {
      setError(baishouErrorText(failure));
    } finally {
      setBusy(false);
    }
  };

  const canRetry =
    value?.enabled && ["unavailable", "stopped"].includes(value.status);

  return (
    <section className="v2-settings-pane">
      <div className="v2-pane-header">
        <span className="mono-label v2-pane-tag">LONG-TERM MEMORY</span>
        <h3 className="prompt-serif v2-pane-title">BaiShou 个人长期记忆</h3>
        <p className="v2-pane-sub" id="baishou-memory-description">
          本机为 {botName ?? "Hino"} 保存跨会话长期记忆，召回的相关片段将辅助每一轮交流。
        </p>
      </div>

      <div className="v2-memory-hero-card">
        <div className="v2-memory-hero-left">
          <div className="v2-memory-hero-status" role="status">
            <span
              className={`v2-status-beacon ${value?.status === "ready" ? "is-on" : value?.status === "starting" ? "is-busy" : ""}`}
            />
            <strong>
              {!desktop
                ? "仅桌面端可用"
                : value
                  ? statusLabel[value.status]
                  : "读取状态中…"}
            </strong>
            {busy && <small>正在应用更改</small>}
          </div>
          {value?.enabled && (
            <div className="v2-memory-tags">
              <span className="v2-mini-tag">
                自动写入 · {value.write ? "开" : "关"}
              </span>
              <span className="v2-mini-tag">
                自动召回 · {value.recall ? "开" : "关"}
              </span>
            </div>
          )}
        </div>

        <div className="v2-memory-hero-actions">
          {canRetry && (
            <button
              className="v2-btn-ghost"
              type="button"
              disabled={busy}
              onClick={() => void run(bridge.startBaiShou)}
            >
              <RefreshCw size={13} />
              <span>重试启动</span>
            </button>
          )}
          <button
            className="v2-pill-cta"
            type="button"
            disabled={!desktop || !value || busy}
            aria-describedby="baishou-memory-description"
            onClick={() => {
              if (value)
                void run(async () =>
                  setValue(await bridge.setBaiShouMemoryEnabled(!value.enabled)),
                );
            }}
          >
            {value?.enabled ? "暂停记忆" : "启用记忆"}
          </button>
        </div>
      </div>

      {(error || value?.error) && (
        <p className="form-error" role="alert">
          {error || value?.error?.message}
        </p>
      )}

      {value?.status === "stale_lock" && (
        <div className="v2-form-card">
          <p className="v2-field-hint">
            检测到陈旧锁
            {value.error?.pid ? `（旧进程 PID ${value.error.pid}）` : ""}。
          </p>
          <label className="v2-approval-remember">
            <input
              type="checkbox"
              checked={confirmed}
              disabled={busy}
              onChange={(event) => setConfirmed(event.target.checked)}
            />
            <span>
              我确认旧进程已退出，且没有其他 Hino 实例正在使用该记忆目录。
            </span>
          </label>
          <div>
            <button
              className="v2-btn-ghost"
              type="button"
              disabled={!confirmed || busy}
              onClick={() => void run(bridge.recoverBaiShou)}
            >
              清锁并重启
            </button>
          </div>
        </div>
      )}

      <div className="v2-form-card">
        <ChatHistoryAuthorization key={botId} botId={botId} />
      </div>

      {desktop && value?.status === "ready" && (
        <div className="v2-form-card">
          <BaiShouMemoryManager key={botId} botId={botId} botName={botName} />
        </div>
      )}
    </section>
  );
}
