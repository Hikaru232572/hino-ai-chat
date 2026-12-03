import { useEffect, useState } from "react";
import { draftKey, useChat } from "../state/chat";
import { SourceList } from "./MemoryPanel";
import { HistorySource } from "./HistorySearch";
import MemoryOperations, { ControlReceipt } from "./MemoryOperations";

export function PrivacyRequestStatus({
  reason,
  submitted,
  legacyMemoryEnabled = true,
}: {
  reason: string;
  submitted?: boolean | null;
  legacyMemoryEnabled?: boolean;
}) {
  return (
    <p>
      {reason}。
      {submitted
        ? "请求已启动并已取消；已上传内容无法撤回，部分回复不会用于后续上下文。"
        : "本次请求未发送，草稿保留。"}
      {legacyMemoryEnabled && "未确认操作不表示已经遗忘。"}
    </p>
  );
}

export default function ContextNotice({
  onSettings,
  onPersona,
}: {
  onSettings: () => void;
  onPersona: () => void;
}) {
  const s = useChat();
  const [show, setShow] = useState(false);
  const notice = s.current ? s.contextNotices[s.current] : undefined;
  const entry = s.current ? s.contextIssues[s.current] : undefined;
  useEffect(() => {
    setShow(false);
  }, [s.currentBotId, s.current]);
  const legacyMemoryEnabled = s.legacyMemoryEnabled;
  const local = legacyMemoryEnabled ? s.localControls[s.currentBotId] : undefined;
  if (!notice && !entry && !local) return null;
  const choice =
    entry?.issue.kind === "compatibilityChoice" ? entry.issue : undefined;
  const sameDraft =
    entry?.draftVersion ===
      (s.draftVersions[draftKey(s.currentBotId, s.current)] ?? 0) &&
    entry?.model === s.selectedModel;
  return (
    <aside className="context-notice" aria-label="本轮上下文说明">
      {local && (
        <>
          <ControlReceipt op={local} />
          <button onClick={() => setShow(!show)}>打开记忆操作与恢复</button>
        </>
      )}
      {legacyMemoryEnabled && show && (
        <MemoryOperations
          key={s.currentBotId}
          botId={s.currentBotId}
          refreshKey={local?.operation_id}
        />
      )}
      {notice && (
        <details>
          <summary>
            {notice.mode === "claudeCode"
              ? legacyMemoryEnabled
                ? `自动参考记忆 ${notice.memoryCount} 条 · 原文 ${notice.excerptCount} 段`
                : "本轮对话上下文"
              : notice.mode === "unknown"
                ? `窗口未识别 · 回退 ${notice.windowTokens} tokens，服务端仍可能超限`
                : "已知窗口 · 本地预算"}{" "}
            {notice.mode !== "claudeCode" && (
              <>
                {notice.estimatedInput} / {notice.inputLimit}
                {notice.mode === "unknown" ? "（估算包络）" : ""}
              </>
            )}
            {legacyMemoryEnabled && notice.mode !== "claudeCode" &&
            notice.memoryCount > 0
              ? ` · 记忆 ${notice.memoryCount} 条`
              : ""}
            {legacyMemoryEnabled && notice.mode !== "claudeCode" &&
            notice.excerptCount > 0
              ? ` · 原文 ${notice.excerptCount} 段`
              : ""}
          </summary>
          <p>
            近期 {notice.historyTurns} 轮，省略 {notice.omittedTurns}{" "}
            轮，隐私过滤 {notice.filteredTurns} 轮。
            {legacyMemoryEnabled &&
              `辅助记忆 ${notice.memoryCount} 条，原文 ${notice.excerptCount} 段。`}
          </p>
          {legacyMemoryEnabled && notice.mode === "claudeCode" && (
            <p>以上为发送前选取的参考，人物可按需进一步检索长期记忆。</p>
          )}
          {notice.reasons.map((reason, index) => (
            <p key={index}>{reason}</p>
          ))}
          {legacyMemoryEnabled && !!notice.memory_details?.length && (
            <details>
              <summary>本轮提供的记忆来源（不表示模型实际使用）</summary>
              {notice.memory_details.map((m) => (
                <div key={m.id}>
                  <p>
                    {m.observation
                      ? m.epistemic === "plan"
                        ? "限域观察（目标意向）"
                        : "限域观察（多来源归纳）"
                      : `${m.kind === "fact" ? "长期信息" : "共同经历"} · ${m.epistemic === "plan" ? "计划" : "用户表述"}`}
                    {" · 修订 "}{m.revision}
                  </p>
                  <SourceList sources={m.sources} />
                </div>
              ))}
            </details>
          )}
          {legacyMemoryEnabled && !!notice.history_details?.length && (
            <details>
              <summary>本轮提供的原文片段（不表示模型实际使用）</summary>
              {notice.history_details.map((h) => (
                <HistorySource
                  key={`${h.message_id}:${h.char_offset}`}
                  item={h}
                />
              ))}
            </details>
          )}
        </details>
      )}
      {choice && (
        <div role="status">
          <p>
            必需内容估算 {choice.estimated}，超过当前回退窗口对应的输入预算{" "}
            {choice.limit}。人格和输入已完整保留。原样继续可能被服务端拒绝。
          </p>
          <button
            disabled={!!s.active || !sameDraft}
            onClick={() => void s.send(choice.binding)}
          >
            本次按基础兼容方式原样继续
          </button>
          <p>
            也可缩短输入、明确减少引用、开始新会话，或选择配置窗口。编辑后请重新发送检查。
          </p>
          <button onClick={() => void s.newChat()}>新会话</button>
          <button onClick={onSettings}>模型配置</button>
        </div>
      )}
      {entry?.issue.kind === "knownLimit" && (
        <p role="status">
          必需内容 {entry.issue.estimated} 超过本地预算 {entry.issue.limit}
          ；请缩短输入、开始新会话或调整配置。
        </p>
      )}
      {entry?.issue.kind === "privacyBlocked" && (
        <div role="status">
          <PrivacyRequestStatus
            reason={entry.issue.reason}
            submitted={entry.submitted}
            legacyMemoryEnabled={legacyMemoryEnabled}
          />
          {legacyMemoryEnabled && (
            <button onClick={() => setShow(!show)}>打开本地隐私处理</button>
          )}
          {s.currentBotId !== "hino" && (
            <button onClick={onPersona}>编辑人物以处理人格冲突</button>
          )}
          <button onClick={() => void s.newChat()}>返回新会话重新检查</button>
        </div>
      )}
    </aside>
  );
}
