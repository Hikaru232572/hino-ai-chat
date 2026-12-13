import { useState } from "react";
import { ArrowUpRight, Bookmark } from "lucide-react";
import { t } from "../../i18n/messages";
import type { AppLocale } from "../../state/locale";
import type { DelegatedTaskEntry, MemoryCandidateEntry } from "../../types";

export default function DelegationPanel({
  locale, tasks, candidates, onOpen, onReview,
}: {
  locale: AppLocale;
  tasks: DelegatedTaskEntry[];
  candidates: MemoryCandidateEntry[];
  onOpen: (id: string) => void;
  onReview: (id: string, approve: boolean) => Promise<void>;
}) {
  const [reviewing, setReviewing] = useState<string | null>(null);
  const [error, setError] = useState<{ id: string; text: string } | null>(null);
  if (!tasks.length && !candidates.length) return null;

  const review = async (id: string, approve: boolean) => {
    setReviewing(id);
    setError(null);
    try {
      await onReview(id, approve);
    } catch (error) {
      setError({ id, text: String(error) });
    } finally {
      setReviewing(null);
    }
  };

  return (
    <section className="v2-delegation" aria-label={t(locale, "core.panel")}>
      {tasks.map((task) => (
        <article className="v2-delegation-card" key={task.id}>
          <header>
            <strong>{task.title}</strong>
            <span className="v2-delegation-status" data-status={task.status}>
              {t(locale, `core.${task.status}`)}
            </span>
          </header>
          {(task.summaryText || task.error) && <p>{task.summaryText || task.error}</p>}
          {task.childConversationId && (
            <button type="button" className="v2-btn-ghost"
              onClick={() => task.childConversationId && onOpen(task.childConversationId)}>
              {t(locale, "core.openTask")} <ArrowUpRight size={14} aria-hidden />
            </button>
          )}
        </article>
      ))}
      {candidates.map((entry) => (
        <article className="v2-delegation-card v2-delegation-candidate" key={entry.id}>
          <header>
            <strong><Bookmark size={14} aria-hidden /> {t(locale, "core.candidate")}</strong>
            <small>{t(locale, "core.source", { title: entry.sourceLabel })}</small>
          </header>
          <p>{entry.content}</p>
          <small className="v2-field-hint">{t(locale, "core.reviewHint")}</small>
          <footer>
            <button type="button" className="v2-btn-primary" disabled={reviewing !== null}
              onClick={() => void review(entry.id, true)}>{t(locale, "core.approve")}</button>
            <button type="button" className="v2-btn-ghost" disabled={reviewing !== null}
              onClick={() => void review(entry.id, false)}>{t(locale, "core.dismiss")}</button>
          </footer>
          {error?.id === entry.id && <p role="alert" className="form-error">{error.text}</p>}
        </article>
      ))}
    </section>
  );
}
