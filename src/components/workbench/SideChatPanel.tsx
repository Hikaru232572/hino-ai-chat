import { useEffect, useRef, useState } from "react";
import { bridge } from "../../bridge";
import { t } from "../../i18n/messages";
import type { AppLocale } from "../../state/locale";
import type { SideChatMessage, SideChatRequest } from "../../types";

type Source = Pick<SideChatRequest, "sourceKind" | "sourceTitle" | "sourceExcerpt" | "conversationId">;

export function SideChatView({
  locale, title, messages, question, running, error, onQuestion, onAsk, onStop, onClear, onClose,
}: {
  locale: AppLocale;
  title: string;
  messages: SideChatMessage[];
  question: string;
  running: boolean;
  error: string;
  onQuestion: (text: string) => void;
  onAsk: () => void;
  onStop: () => void;
  onClear: () => void;
  onClose: () => void;
}) {
  return (
    <section className="wb-side-chat" aria-label={t(locale, "side.open")}>
      <header>
        <strong title={title}>{title}</strong>
        <span className="wb-badge">{t(locale, "side.badge")}</span>
        <button className="text-button" type="button" disabled={running || !messages.length} onClick={onClear}>
          {t(locale, "side.clear")}
        </button>
        <button className="text-button" type="button" onClick={onClose}>{t(locale, "side.close")}</button>
      </header>
      {messages.length > 0 && <div className="wb-side-messages">
        {messages.map((message, index) => <p key={index} data-role={message.role}>{message.content}</p>)}
      </div>}
      {running && <small role="status">{t(locale, "side.streaming")}</small>}
      {error && <p className="form-error" role="alert">{error}</p>}
      <form onSubmit={(event) => { event.preventDefault(); onAsk(); }}>
        <input value={question} aria-label={t(locale, "side.question")}
          placeholder={t(locale, "side.question")} onChange={(event) => onQuestion(event.target.value)} />
        {running
          ? <button type="button" className="v2-btn-ghost" onClick={onStop}>{t(locale, "side.stop")}</button>
          : <button type="submit" className="v2-btn-primary" disabled={!question.trim()}>{t(locale, "side.ask")}</button>}
      </form>
    </section>
  );
}

export default function SideChatPanel({ locale, source, onClose }: {
  locale: AppLocale;
  source: Source;
  onClose: () => void;
}) {
  const [messages, setMessages] = useState<SideChatMessage[]>([]);
  const [question, setQuestion] = useState("");
  const [running, setRunning] = useState(false);
  const [error, setError] = useState("");
  const active = useRef<string | null>(null);
  const panel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    panel.current?.scrollIntoView({ block: "nearest" });
  }, []);

  useEffect(() => () => {
    const id = active.current;
    active.current = null;
    if (id) void bridge.stopSideChat(id).catch((error) => console.error("Side Chat cancellation", error));
  }, []);

  const ask = async () => {
    if (active.current || !question.trim()) return;
    const id = crypto.randomUUID();
    active.current = id;
    setRunning(true);
    setError("");
    setMessages((previous) => [...previous.slice(-12), { role: "user", content: question }, { role: "assistant", content: "" }]);
    setQuestion("");
    try {
      await bridge.sideChatAsk({
        ...source, sourceTitle: Array.from(source.sourceTitle).slice(0, 160).join(""),
        requestId: id, history: messages.slice(-12).filter((message) => message.content), question,
      }, (event) => {
        if (active.current !== id || event.requestId !== id) return;
        if (event.kind === "delta") {
          setMessages((previous) => {
            const last = previous.at(-1);
            return last ? [...previous.slice(0, -1), { ...last, content: last.content + event.delta }] : previous;
          });
        }
        if (event.kind === "failed") setError(event.error);
        if (event.kind === "stopped") setError(t(locale, "side.stopped"));
      });
    } catch (error) {
      if (active.current === id) setError(String(error));
    } finally {
      if (active.current === id) {
        active.current = null;
        setRunning(false);
      }
    }
  };

  return <div ref={panel} className="wb-side-dock"><SideChatView locale={locale} title={source.sourceTitle} messages={messages}
    question={question} running={running} error={error} onQuestion={setQuestion} onAsk={() => void ask()}
    onStop={() => { if (active.current) void bridge.stopSideChat(active.current).catch((error) => setError(String(error))); }}
    onClear={() => { setMessages([]); setError(""); setQuestion(""); }} onClose={onClose} /></div>;
}
