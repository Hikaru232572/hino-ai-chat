import { lazy, Suspense, useEffect, useState } from "react";
import { AlertCircle } from "lucide-react";
import { useChat } from "../../state/chat";

const MarkdownMessage = lazy(() => import("../MarkdownMessage"));

export default function ToolPermissionCard() {
  const s = useChat();
  const pending =
    (s.current ? s.pendingPermissions[s.current] : undefined) ??
    s.pendingPermission;
  const [answers, setAnswers] = useState<Record<string, string | string[]>>({});
  const [freeText, setFreeText] = useState<Record<string, string>>({});
  const [rememberForSession, setRememberForSession] = useState(false);
  useEffect(() => {
    setAnswers({});
    setFreeText({});
    setRememberForSession(false);
  }, [pending?.permission.id]);
  if (
    !pending ||
    s.current !== pending.conversationId ||
    s.currentBotId !== pending.botId
  )
    return null;
  const action = pending.permission.action;
  const title =
    action.kind === "media_task"
      ? "媒体请求"
      : action.kind === "native_tool"
        ? `原生工具：${action.tool_name}`
        : action.kind === "delegate_codex"
          ? "委托 Codex 研究"
          : action.kind === "create_reminder"
            ? "创建提醒"
            : action.kind === "cancel_reminder"
              ? "取消提醒"
              : action.kind === "ask"
                ? "回答 Agent 的问题"
                : "计划审批";
  const questions =
    action.kind === "ask"
      ? action.questions.map((question) => ({
          ...question,
          resolved: question.multiSelect
            ? (Array.isArray(answers[question.question])
                ? (answers[question.question] as string[]).length > 0
                : false) ||
              (freeText[question.question] ?? "").trim().length > 0
            : (freeText[question.question] ?? "").trim().length > 0 ||
              (typeof answers[question.question] === "string" &&
                answers[question.question].length > 0),
        }))
      : [];
  const askReady = action.kind === "ask" && questions.every((q) => q.resolved);
  const select = (question: string, label: string, multi: boolean) => {
    setFreeText((text) => ({ ...text, [question]: "" }));
    setAnswers((current) => {
      if (!multi) return { ...current, [question]: label };
      const selected = Array.isArray(current[question])
        ? (current[question] as string[])
        : [];
      return {
        ...current,
        [question]: selected.includes(label)
          ? selected.filter((value) => value !== label)
          : [...selected, label],
      };
    });
  };
  const submitAsk = () => {
    const result: Record<string, string | string[]> = {};
    for (const question of action.kind === "ask" ? action.questions : []) {
      const text = (freeText[question.question] ?? "").trim();
      const selected = answers[question.question];
      if (question.multiSelect) {
        const values = Array.isArray(selected) ? [...selected] : [];
        result[question.question] = text ? [...values, text] : values;
      } else {
        result[question.question] =
          text || (typeof selected === "string" ? selected : "");
      }
    }
    void s.resolvePermission(true, result);
  };
  return (
    <div
      className="tool-permission-card"
      aria-label={`${title}授权，需要你的决定`}
    >
      <div className="tool-permission-head">
        <AlertCircle size={15} />
        <span>{title}需要授权</span>
      </div>
      {action.kind === "delegate_codex" ? (
        <>
          <p className="tool-permission-path">任务：{action.task}</p>
          <p className="tool-permission-path">目录：{action.project_path}</p>
          <p>
            交给本机 Codex
            只读研究，不修改项目文件；应用退出后停止，不会自动继续。
          </p>
        </>
      ) : action.kind === "media_task" ? (
        <>
          <p className="tool-permission-path">
            {action.plan.operationId} · {action.plan.modelId}
          </p>
          <p className="tool-permission-path">
            接收方：{action.plan.recipient}
          </p>
          <p className="tool-permission-path">
            附件：
            {action.plan.approvedAssets.map((asset) => asset.name).join("、") ||
              "无"}
          </p>
          <p className="tool-permission-path">{action.plan.prompt}</p>
          <p>供应商可能对本次请求计费。</p>
        </>
      ) : action.kind === "create_reminder" ? (
        <>
          <p className="tool-permission-path">内容：{action.message}</p>
          <p className="tool-permission-path">时间：{action.at}</p>
          <p>
            只注册单次本机桌面弹窗/声音提醒；关闭 Hino
            仍可触发，但需电脑开机且当前 Windows
            用户已登录。关机/睡眠不能保证准时，系统可能延迟补触发。
          </p>
          <p>授权后才会创建，不代表注册成功。</p>
        </>
      ) : action.kind === "cancel_reminder" ? (
        <p className="tool-permission-path">提醒 ID：{action.id}</p>
      ) : action.kind === "plan" ? (
        action.plan ? (
          <div className="tool-permission-plan">
            <Suspense
              fallback={
                <pre className="tool-permission-json">{action.plan}</pre>
              }
            >
              <MarkdownMessage text={action.plan} streaming={false} />
            </Suspense>
          </div>
        ) : (
          <p>
            未能从当前会话取得计划正文，不能批准。请拒绝并让 Agent
            重新提交计划。
          </p>
        )
      ) : action.kind === "ask" ? (
        <div className="tool-permission-questions">
          {action.questions.map((question) => (
            <div key={question.question} className="tool-permission-question">
              {question.header ? (
                <p className="tool-permission-path">{question.header}</p>
              ) : null}
              <p>{question.question}</p>
              {question.options.map((option) => (
                <label key={option.label} className="tool-permission-option">
                  <input
                    type={question.multiSelect ? "checkbox" : "radio"}
                    name={question.question}
                    checked={
                      question.multiSelect
                        ? Array.isArray(answers[question.question]) &&
                          (answers[question.question] as string[]).includes(
                            option.label,
                          )
                        : answers[question.question] === option.label
                    }
                    disabled={s.permissionBusy}
                    onChange={() =>
                      select(
                        question.question,
                        option.label,
                        !!question.multiSelect,
                      )
                    }
                  />
                  <span>
                    {option.label}
                    {option.description ? ` — ${option.description}` : ""}
                  </span>
                </label>
              ))}
              <input
                className="tool-permission-free-text"
                type="text"
                placeholder="或输入自定义回答"
                value={freeText[question.question] ?? ""}
                disabled={s.permissionBusy}
                onChange={(event) => {
                  const value = event.target.value;
                  setAnswers((current) => {
                    const next = { ...current };
                    if (question.multiSelect) {
                      next[question.question] = Array.isArray(
                        next[question.question],
                      )
                        ? (next[question.question] as string[])
                        : [];
                    } else {
                      delete next[question.question];
                    }
                    return next;
                  });
                  setFreeText((text) => ({
                    ...text,
                    [question.question]: value,
                  }));
                }}
              />
            </div>
          ))}
        </div>
      ) : (
        (() => {
          const inputObj =
            action.input && typeof action.input === "object"
              ? (action.input as Record<string, unknown>)
              : null;
          const filePath =
            typeof inputObj?.file_path === "string"
              ? inputObj.file_path
              : typeof inputObj?.path === "string"
                ? inputObj.path
                : null;
          const oldStr =
            typeof inputObj?.old_string === "string"
              ? inputObj.old_string
              : null;
          const newStr =
            typeof inputObj?.new_string === "string"
              ? inputObj.new_string
              : typeof inputObj?.content === "string"
                ? inputObj.content
                : null;
          const isEditDiff =
            (action.tool_name === "Edit" || action.tool_name === "Write") &&
            (oldStr !== null || newStr !== null);
          return isEditDiff ? (
            <div className="tool-permission-diff">
              {filePath && (
                <p className="tool-permission-path">文件：{filePath}</p>
              )}
              {oldStr !== null && (
                <pre className="diff-block diff-del">
                  {oldStr
                    .split("\n")
                    .slice(0, 40)
                    .map((line) => `- ${line}`)
                    .join("\n")}
                </pre>
              )}
              {newStr !== null && (
                <pre className="diff-block diff-add">
                  {newStr
                    .split("\n")
                    .slice(0, 60)
                    .map((line) => `+ ${line}`)
                    .join("\n")}
                </pre>
              )}
              <p>请核对文件路径和修改内容，再决定是否允许本次写入。</p>
            </div>
          ) : (
            <>
              <pre className="tool-permission-json">
                {JSON.stringify(action.input, null, 2)}
              </pre>
              <p>请核对命令、路径和修改内容，再决定是否允许本次操作。</p>
            </>
          );
        })()
      )}
      {((action.kind === "native_tool" &&
        !["Bash", "PowerShell", "powershell", "bash"].includes(
          action.tool_name,
        )) ||
        action.kind === "create_reminder") && (
        <label className="tool-permission-remember">
          <input
            type="checkbox"
            checked={rememberForSession}
            disabled={s.permissionBusy}
            onChange={(e) => setRememberForSession(e.target.checked)}
          />
          <span>本会话自动允许此类工具，不再重复询问</span>
        </label>
      )}
      <div className="tool-permission-actions">
        <button
          type="button"
          className="secondary-button"
          disabled={s.permissionBusy}
          onClick={() => void s.resolvePermission(false)}
        >
          {action.kind === "plan" ? "拒绝并继续修改" : "拒绝"}
        </button>
        {action.kind === "ask" ? (
          <button
            type="button"
            className="primary-button"
            disabled={s.permissionBusy || !askReady}
            onClick={submitAsk}
          >
            提交回答
          </button>
        ) : (
          <button
            type="button"
            className="primary-button"
            disabled={
              s.permissionBusy || (action.kind === "plan" && !action.plan)
            }
            onClick={() =>
              void s.resolvePermission(
                true,
                undefined,
                undefined,
                rememberForSession,
              )
            }
          >
            {action.kind === "plan" ? "批准计划" : "允许本次"}
          </button>
        )}
      </div>
    </div>
  );
}
