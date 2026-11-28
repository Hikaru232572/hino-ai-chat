import { useState } from "react";
import { useChat } from "../state/chat";
import type { CodexTask, CodexTaskStatus } from "../types";

const STATUS_TEXT: Record<CodexTaskStatus, string> = {
  queued: "排队中",
  running: "运行中",
  completed: "已完成",
  failed: "失败",
  interrupted: "已中断",
  cancelled: "已取消",
};

function shortTitle(task: string): string {
  const flat = task.replace(/\s+/g, " ").trim();
  return flat.length > 40 ? `${flat.slice(0, 40)}…` : flat;
}

function TaskDetails({ task }: { task: CodexTask }) {
  return (
    <details>
      <summary>
        {shortTitle(task.task)}
        <span className="codex-task-meta">
          {STATUS_TEXT[task.status]} · {task.id}
        </span>
      </summary>
      <p>目录：{task.projectPath}</p>
      {task.error ? (
        <p className="codex-task-error">错误：{task.error}</p>
      ) : null}
      {task.result ? <p>结果：{task.result}</p> : null}
      {task.report ? <p>汇报：{task.report}</p> : null}
    </details>
  );
}

export default function CodexTaskList() {
  const s = useChat();
  const tasks = s.codexTasks.filter((task) => task.botId === s.currentBotId);
  const [open, setOpen] = useState(false);
  const reminder = s.codexTaskReminder;
  const reminderVisible =
    reminder &&
    s.conversations.some((c) => c.id === reminder.conversationId)
      ? reminder
      : null;
  const reminderBot = s.bots.find((b) => b.id === reminderVisible?.botId);
  return (
    <>
      {reminderVisible && (
        <div className="codex-reminder" role="status">
          <span>
            {reminderBot?.name ?? "另一人物"}的 Codex 任务
            {reminderVisible.status === "failed" ? "失败" : "已完成"}。
          </span>
          <button
            onClick={() => {
              useChat.setState({ codexTaskReminder: null });
              void s.open(reminderVisible.conversationId);
            }}
          >
            打开原会话查看
          </button>
          <button
            onClick={() => useChat.setState({ codexTaskReminder: null })}
          >
            忽略
          </button>
        </div>
      )}
      {tasks.length > 0 && (
        <aside className="codex-tasks" aria-label="Codex 委托任务">
          <button onClick={() => setOpen(!open)}>
            Codex 委托任务 {tasks.length} 个（当前人物）
          </button>
          {open && (
            <div>
              {tasks.map((t) => (
                <TaskDetails key={t.id} task={t} />
              ))}
            </div>
          )}
        </aside>
      )}
    </>
  );
}
