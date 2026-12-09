import { useEffect, useState } from "react";
import { baishouErrorText, bridge, desktop } from "../bridge";
import type { BaiShouMemoryStatus } from "../types";
import { useChat } from "../state/chat";
import { ChatHistoryAuthorization } from "./MemorySettings";
import BaiShouMemoryManager from "./BaiShouMemoryManager";

const statusLabel: Record<BaiShouMemoryStatus["status"], string> = {
  disabled: "未启用",
  stopped: "已停止",
  starting: "正在启动",
  ready: "就绪",
  stale_lock: "需要恢复",
  unavailable: "不可用",
};

export default function BaiShouSettings() {
  const botId = useChat((state) => state.currentBotId);
  const botName = useChat((state) => state.bots.find((bot) => bot.id === state.currentBotId)?.name);
  const legacyMemoryEnabled = useChat((state) => state.legacyMemoryEnabled);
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

  const canRetry = value?.enabled && ["unavailable", "stopped"].includes(value.status);
  return (
    <section className="appearance-page">
      <h3>记忆</h3>
      <p className="appearance-description" id="baishou-memory-description">
        对话完成后，Hino 可以在本机为当前人物保存记忆。召回的片段会随本轮消息发送给当前模型。
      </p>
      {!legacyMemoryEnabled && <ChatHistoryAuthorization key={botId} botId={botId} attachmentsOnly />}
      <button
        className="primary-button"
        type="button"
        disabled={!desktop || !value || busy}
        aria-describedby="baishou-memory-description"
        onClick={() => {
          if (value) void run(async () => setValue(await bridge.setBaiShouMemoryEnabled(!value.enabled)));
        }}
      >
        {value?.enabled ? "关闭记忆" : "启用记忆"}
      </button>
      <h4>本地服务</h4>
      <p className="field-hint" role="status">
        {!desktop ? "请在桌面应用中管理记忆。" : value ? statusLabel[value.status] : "正在读取状态"}
        {busy ? " · 正在应用更改" : ""}
      </p>
      {value?.enabled && (
        <p className="field-hint">
          自动写入{value.write ? "已启用" : "已关闭"}，自动召回{value.recall ? "已启用" : "已关闭"}。
        </p>
      )}
      {(error || value?.error) && (
        <p className="form-error" role="alert">
          {error || value?.error?.message}
        </p>
      )}
      {canRetry && (
        <button className="text-button" type="button" disabled={busy} onClick={() => void run(bridge.startBaiShou)}>
          重试启动
        </button>
      )}
      {value?.status === "stale_lock" && (
        <>
          <p className="field-hint">检测到陈旧锁{value.error?.pid ? "，旧进程 PID 为 " + value.error.pid : ""}。</p>
          <label className="field-hint">
            <input type="checkbox" checked={confirmed} disabled={busy} onChange={(event) => setConfirmed(event.target.checked)} />
            我确认旧进程已退出，且没有其他 Hino 正在使用该记忆目录。
          </label>
          <div>
            <button className="text-button" type="button" disabled={!confirmed || busy} onClick={() => void run(bridge.recoverBaiShou)}>
              清锁并重启
            </button>
          </div>
        </>
      )}
      {desktop && !legacyMemoryEnabled && value?.status === "ready" && (
        <BaiShouMemoryManager key={botId} botId={botId} botName={botName} />
      )}
    </section>
  );
}
