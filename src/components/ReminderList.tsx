import { useCallback, useEffect, useRef, useState } from "react";
import { AlertCircle } from "lucide-react";
import { bridge, desktop } from "../bridge";
import { useChat } from "../state/chat";
import type { Reminder, ReminderStatus } from "../types";

const STATUS_TEXT: Record<ReminderStatus, string> = {
  creating: "注册中",
  scheduled: "已设置",
  fired: "已触发",
  cancelled: "已取消",
  failed: "失败",
};

export default function ReminderList() {
  const s = useChat();
  const botId = s.currentBotId;
  const [reminders, setReminders] = useState<Reminder[]>([]);
  const [open, setOpen] = useState(false);
  const [cancelling, setCancelling] = useState<string | null>(null);
  const [cancelError, setCancelError] = useState<string | null>(null);
  const seq = useRef(0);

  const load = useCallback(async () => {
    if (!desktop) return;
    const mySeq = ++seq.current;
    try {
      const rows = await bridge.listReminders(botId);
      if (seq.current !== mySeq) return;
      setReminders(rows.filter((r) => r.botId === botId));
    } catch (e) {
      if (seq.current === mySeq) useChat.setState({ error: String(e) });
    }
  }, [botId]);

  useEffect(() => {
    if (!desktop) return;
    void load();
    const timer = window.setInterval(() => void load(), 2000);
    return () => window.clearInterval(timer);
  }, [botId, load]);

  useEffect(() => {
    if (!desktop) return;
    const changed = (event: Event) => {
      const detail = (event as CustomEvent<string>).detail;
      if (detail !== botId) return;
      setReminders([]);
      void load();
    };
    window.addEventListener("hino-memory-changed", changed);
    return () => window.removeEventListener("hino-memory-changed", changed);
  }, [botId, load]);

  const cancel = async (id: string) => {
    setCancelling(id);
    setCancelError(null);
    try {
      await bridge.cancelReminder(botId, id);
      await load();
    } catch (e) {
      setCancelError(String(e));
    } finally {
      setCancelling(null);
    }
  };

  const visible = reminders.filter((r) => r.botId === botId);
  if (!visible.length) return null;

  return (
    <aside className="reminder-list" aria-label="提醒">
      <button onClick={() => setOpen(!open)}>
        提醒 {visible.length} 个（当前人物）
      </button>
      {open && (
        <div>
          {visible.map((r) => (
            <div className="reminder-item" key={r.id}>
              <div className="reminder-head">
                <span className="reminder-message">{r.message}</span>
                <span className="reminder-meta">
                  {STATUS_TEXT[r.status]} · {r.at}
                </span>
              </div>
              {r.error ? (
                <p className="reminder-error">
                  <AlertCircle size={12} /> {r.error}
                </p>
              ) : null}
              {r.status === "scheduled" && (
                <button
                  className="secondary-button"
                  disabled={cancelling === r.id}
                  onClick={() => void cancel(r.id)}
                >
                  {cancelling === r.id ? "取消中…" : "取消提醒"}
                </button>
              )}
            </div>
          ))}
          {cancelError && (
            <p className="reminder-cancel-error">取消失败：{cancelError}</p>
          )}
        </div>
      )}
    </aside>
  );
}
