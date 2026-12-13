import { lazy, Suspense, useEffect, useState } from "react";
import { useChat } from "../../state/chat";
import { useLocale } from "../../state/locale";
import { t } from "../../i18n/messages";

const MarkdownMessage = lazy(() => import("../MarkdownMessage"));

export default function ToolPermissionCard() {
  const s = useChat();
  const locale = useLocale((state) => state.locale);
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
    action.kind === "browser_action"
      ? t(locale, "browser.approval")
      : action.kind === "media_task"
      ? "媒体生成请求"
      : action.kind === "native_tool"
        ? `工具调用 · ${action.tool_name}`
        : action.kind === "delegate_codex"
          ? "委托 Codex 研究"
          : action.kind === "create_reminder"
            ? "创建提醒"
            : action.kind === "cancel_reminder"
              ? "取消提醒"
              : action.kind === "ask"
                ? "等待你的补充回答"
                : "执行计划确认";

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
      className="v2-approval-card tool-permission-card"
      aria-label={action.kind === "browser_action" ? title : `${title}授权，需要你的决定`}
    >
      <div className="v2-approval-head">
        <span className="v2-approval-dot" aria-hidden="true" />
        <span className="mono-label v2-approval-tag">APPROVAL</span>
        <strong className="v2-approval-title">{title}</strong>
      </div>

      <div className="v2-approval-body">
        {action.kind === "browser_action" ? (
          <>
            <p className="v2-approval-note">{t(locale, `browser.risk.${action.risk}`)}</p>
            <p className="v2-approval-path">{action.url}</p>
            {action.element && <p className="v2-approval-path">{t(locale, "browser.target")} · {action.element}</p>}
          </>
        ) : action.kind === "delegate_codex" ? (
          <>
            <p className="v2-approval-path">任务：{action.task}</p>
            <p className="v2-approval-path">目录：{action.project_path}</p>
            <p className="v2-approval-note">
              交给本机 Codex 只读研究，不修改项目文件；应用退出后停止，不会自动继续。
            </p>
          </>
        ) : action.kind === "media_task" ? (
          <>
            <p className="v2-approval-path">
              {action.plan.operationId} · {action.plan.modelId}
            </p>
            <p className="v2-approval-path">接收方：{action.plan.recipient}</p>
            <p className="v2-approval-path">
              附件：
              {action.plan.approvedAssets.map((asset) => asset.name).join("、") ||
                "无"}
            </p>
            <p className="v2-approval-path">{action.plan.prompt}</p>
            <p className="v2-approval-note">供应商可能对本次媒体请求计费。</p>
          </>
        ) : action.kind === "create_reminder" ? (
          <>
            <p className="v2-approval-path">内容：{action.message}</p>
            <p className="v2-approval-path">时间：{action.at}</p>
            <p className="v2-approval-note">
              注册单次本机桌面提醒；关闭 Hino 仍可触发，需电脑开机且当前 Windows 用户已登录。
            </p>
          </>
        ) : action.kind === "cancel_reminder" ? (
          <p className="v2-approval-path">提醒 ID：{action.id}</p>
        ) : action.kind === "plan" ? (
          action.plan ? (
            <div className="v2-approval-plan">
              <Suspense
                fallback={
                  <pre className="v2-approval-code">{action.plan}</pre>
                }
              >
                <MarkdownMessage text={action.plan} streaming={false} />
              </Suspense>
            </div>
          ) : (
            <p className="v2-approval-note">
              未能从当前会话取得计划正文，不能批准。请拒绝并让 Agent 重新提交计划。
            </p>
          )
        ) : action.kind === "ask" ? (
          <div className="v2-approval-questions">
            {action.questions.map((question) => (
              <div key={question.question} className="v2-approval-question">
                {question.header && (
                  <p className="v2-approval-path">{question.header}</p>
                )}
                <p className="v2-approval-qtext">{question.question}</p>
                {question.options.map((option) => (
                  <label key={option.label} className="v2-approval-option">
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
                  className="v2-approval-input"
                  type="text"
                  placeholder="或输入自定义回答…"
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
              <div className="v2-approval-diff">
                {filePath && (
                  <p className="v2-approval-path">文件：{filePath}</p>
                )}
                {oldStr !== null && (
                  <pre className="v2-diff-block v2-diff-del">
                    {oldStr
                      .split("\n")
                      .slice(0, 40)
                      .map((line) => `- ${line}`)
                      .join("\n")}
                  </pre>
                )}
                {newStr !== null && (
                  <pre className="v2-diff-block v2-diff-add">
                    {newStr
                      .split("\n")
                      .slice(0, 60)
                      .map((line) => `+ ${line}`)
                      .join("\n")}
                  </pre>
                )}
                <p className="v2-approval-note">
                  请核对文件路径和修改内容，再决定是否允许本次写入。
                </p>
              </div>
            ) : (
              <>
                <pre className="v2-approval-code">
                  {JSON.stringify(action.input, null, 2)}
                </pre>
                <p className="v2-approval-note">
                  请核对命令、路径和参数，再决定是否允许本次操作。
                </p>
              </>
            );
          })()
        )}

        {action.kind === "native_tool" && action.shell_outside_undo_scope && (
          <p className="v2-approval-note">{t(locale, "wb.undoSnapshot")}</p>
        )}

        {((action.kind === "native_tool" &&
          !action.require_each_time &&
          !["Bash", "PowerShell", "powershell", "bash"].includes(
            action.tool_name,
          )) ||
          action.kind === "create_reminder") && (
          <label className="v2-approval-remember">
            <input
              type="checkbox"
              checked={rememberForSession}
              disabled={s.permissionBusy}
              onChange={(e) => setRememberForSession(e.target.checked)}
            />
            <span>本会话自动允许此类工具，不再重复询问</span>
          </label>
        )}
      </div>

      <div className="v2-approval-actions">
        <button
          type="button"
          className="v2-btn-ghost"
          disabled={s.permissionBusy}
          onClick={() => void s.resolvePermission(false)}
        >
          {action.kind === "browser_action" ? t(locale, "browser.deny") : action.kind === "plan" ? "拒绝并继续修改" : "拒绝"}
        </button>
        {action.kind === "ask" ? (
          <button
            type="button"
            className="v2-btn-ink"
            disabled={s.permissionBusy || !askReady}
            onClick={submitAsk}
          >
            提交回答
          </button>
        ) : (
          <button
            type="button"
            className="v2-btn-ink"
            disabled={
              s.permissionBusy || (action.kind === "plan" && !action.plan)
            }
            onClick={() =>
              void s.resolvePermission(
                true,
                undefined,
                undefined,
                action.kind === "browser_action" ? false : rememberForSession,
              )
            }
          >
            {action.kind === "browser_action" ? t(locale, "browser.allowOnce") : action.kind === "plan" ? "批准计划" : "允许本次"}
          </button>
        )}
      </div>
    </div>
  );
}
