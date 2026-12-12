import { useEffect, useState } from "react";
import { bridge, desktop } from "../bridge";
import { CLAUDE_CODE_MODEL_ID, useChat } from "../state/chat";
import type { MemoryRemoteAuthorization } from "../types";

function expiryText(expires: number) {
  return new Date(expires * 1000).toLocaleString("zh-CN");
}

export function ChatHistoryAuthorization({ botId }: { botId: string }) {
  const conversationId = useChat(s => s.currentBotId === botId ? s.current : null);
  const [result, setResult] = useState<
    { botId: string; route: MemoryRemoteAuthorization } | { botId: string; error: string }
  >();
  const [refresh, setRefresh] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let current = true;
    setResult(undefined);
    if (desktop) {
      void bridge.memoryRemoteAuthorization(botId, CLAUDE_CODE_MODEL_ID, conversationId).then((route) => {
        if (current) setResult({ botId, route });
      }).catch((failure) => {
        if (current) setResult({ botId, error: String(failure) });
      });
    }
    return () => { current = false; };
  }, [botId, conversationId, refresh]);

  const lookup = result?.botId === botId ? result : undefined;
  const route = lookup && "route" in lookup ? lookup.route : undefined;
  const lookupError = lookup && "error" in lookup ? lookup.error : undefined;
  async function update(confirmation: string | null) {
    setBusy(true);
    setError("");
    try {
      await bridge.setMemoryChatAuthorization(botId, CLAUDE_CODE_MODEL_ID, confirmation, conversationId);
    } catch (e) {
      setError(String(e));
    } finally {
      setRefresh((value) => value + 1);
      setBusy(false);
    }
  }

  return (
    <details>
      <summary>历史附件授权</summary>
      <p className="memory-help">
        授权后，当前 Agent 接收方可在 30 天内接收当前人物的历史附件及其派生上下文。可随时撤回，撤回会停止后续发送。本轮附件不受此授权影响。接收方有自己的留存政策。
      </p>
      <p className="memory-help" role="status">
        {route ? `${route.model_label} · ${route.recipient}${route.expires_at ? ` · 到期 ${expiryText(route.expires_at)}` : " · 待授权"}`
          : "请确认所选模型已配置并可用。"}
      </p>
      <button className="secondary-button" type="button" disabled={busy || !route}
        onClick={() => { if (route) void update(route.expires_at ? null : route.confirmation); }}>
        {route?.expires_at ? "撤回历史授权" : "允许当前 Agent 使用历史附件"}
      </button>
      {(error || lookupError) && <p className="form-error" role="alert">{error || lookupError}</p>}
    </details>
  );
}
