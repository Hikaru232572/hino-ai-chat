import { draftKey, useChat } from "../state/chat";

export function PrivacyRequestStatus({
  reason,
  submitted,
}: {
  reason: string;
  submitted?: boolean | null;
}) {
  return (
    <p>
      {reason}。
      {submitted
        ? "请求已启动并已取消；已上传内容无法撤回，部分回复不会用于后续上下文。"
        : "本次请求未发送，草稿保留。"}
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
  const entry = s.current ? s.contextIssues[s.current] : undefined;
  if (!entry) return null;
  const choice =
    entry.issue.kind === "compatibilityChoice" ? entry.issue : undefined;
  const sameDraft =
    entry.draftVersion ===
      (s.draftVersions[draftKey(s.currentBotId, s.current)] ?? 0) &&
    entry.model === s.selectedModel;
  return (
    <aside className="context-notice" aria-label="本轮上下文说明">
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
          />
          {s.currentBotId !== "hino" && (
            <button onClick={onPersona}>编辑人物以处理人格冲突</button>
          )}
          <button onClick={() => void s.newChat()}>返回新会话重新检查</button>
        </div>
      )}
    </aside>
  );
}
