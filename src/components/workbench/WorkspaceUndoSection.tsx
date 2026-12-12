import { useEffect, useState } from "react";
import { bridge } from "../../bridge";
import { t } from "../../i18n/messages";
import { useLocale, type AppLocale } from "../../state/locale";
import type { WorkspaceRevertOutcome, WorkspaceUndoRecord } from "../../types";

const changes = {
  created: ["+", "wb.undoCreated"],
  modified: ["~", "wb.undoModified"],
  deleted: ["−", "wb.undoDeleted"],
} as const;

export function WorkspaceUndoList({
  locale,
  records,
  isRunning,
  revert,
}: {
  locale: AppLocale;
  records: WorkspaceUndoRecord[];
  isRunning: boolean;
  revert: (runId: string) => Promise<WorkspaceRevertOutcome>;
}) {
  const [confirm, setConfirm] = useState<string | null>(null);
  const [pending, setPending] = useState<string | null>(null);
  const [error, setError] = useState<{ runId: string; message: string } | null>(
    null,
  );
  if (!records.length) return null;

  const undo = async (runId: string) => {
    setPending(runId);
    setConfirm(null);
    setError(null);
    try {
      await revert(runId);
    } catch (err) {
      setError({ runId, message: String(err) });
    } finally {
      setPending(null);
    }
  };

  return (
    <section
      className="wb-section wb-undo"
      aria-label={t(locale, "wb.undoTitle")}
    >
      <div className="wb-section-head">
        <h4>{t(locale, "wb.undoTitle")}</h4>
      </div>
      {records.map((record) => {
        const { files, conflicts, omittedCount } = record.summary;
        const status =
          record.status === "reverted"
            ? "wb.undoReverted"
            : record.status === "conflict"
              ? "wb.undoConflict"
              : record.status === "unavailable"
                ? "wb.undoUnavailable"
                : null;
        return (
          <div key={record.id} className="wb-undo-record">
            <details>
              <summary>
                <span className="wb-undo-mode">
                  {t(
                    locale,
                    record.mode === "git" ? "wb.undoGit" : "wb.undoSnapshot",
                  )}
                </span>
                <span className="wb-muted">{files.length}</span>
                {status && (
                  <span className="wb-undo-status">{t(locale, status)}</span>
                )}
              </summary>
              {record.mode === "git" && (
                <p className="wb-muted">{t(locale, "wb.undoGitScope")}</p>
              )}
              {files.length > 0 && (
                <ul className="wb-undo-paths">
                  {files.map((file) => {
                    const [sign, label] = changes[file.changeKind];
                    return (
                      <li key={file.relPath}>
                        <span
                          title={t(locale, label)}
                          aria-label={t(locale, label)}
                        >
                          {sign}
                        </span>
                        <span>
                          {file.relPath}
                          {file.note && <small>{file.note}</small>}
                        </span>
                      </li>
                    );
                  })}
                </ul>
              )}
            </details>
            {omittedCount > 0 && (
              <p className="wb-muted">
                {t(locale, "wb.undoOmitted")} ({omittedCount})
              </p>
            )}
            {!!conflicts?.length && (
              <ul className="form-error wb-undo-conflicts" role="alert">
                {conflicts.map(({ relPath, reason }) => (
                  <li key={relPath}>
                    {relPath && <strong>{relPath} · </strong>}
                    {reason}
                  </li>
                ))}
              </ul>
            )}
            {error?.runId === record.runId && (
              <p className="form-error" role="alert">
                {error.message}
              </p>
            )}
            {record.status === "ready" &&
              omittedCount === 0 &&
              (confirm === record.runId ? (
                <div className="wb-undo-confirm">
                  <p className="wb-muted">{t(locale, "wb.undoPrompt")}</p>
                  <button
                    className="text-button"
                    type="button"
                    onClick={() => setConfirm(null)}
                  >
                    {t(locale, "wb.undoCancel")}
                  </button>
                  <button
                    className="text-button"
                    type="button"
                    disabled={isRunning || !!pending}
                    onClick={() => void undo(record.runId)}
                  >
                    {t(locale, "wb.undoConfirm")}
                  </button>
                </div>
              ) : (
                <button
                  className="text-button"
                  type="button"
                  disabled={isRunning || !!pending}
                  onClick={() => setConfirm(record.runId)}
                >
                  {t(locale, "wb.undoRun")}
                </button>
              ))}
          </div>
        );
      })}
    </section>
  );
}

export function WorkspaceUndoSection({
  conversationId,
  isRunning,
  refreshFiles,
}: {
  conversationId: string;
  isRunning: boolean;
  refreshFiles: () => Promise<void>;
}) {
  const locale = useLocale((state) => state.locale);
  const [records, setRecords] = useState<WorkspaceUndoRecord[]>([]);
  const [loadError, setLoadError] = useState("");

  useEffect(() => {
    if (isRunning) return;
    let current = true;
    void bridge.listWorkspaceUndoRecords(conversationId).then(
      (items) => {
        if (current) {
          setRecords(items.slice(0, 5));
          setLoadError("");
        }
      },
      (error) => {
        if (current) setLoadError(String(error));
      },
    );
    return () => {
      current = false;
    };
  }, [conversationId, isRunning]);

  const revert = async (runId: string) => {
    const outcome = await bridge.revertWorkspaceRun(conversationId, runId);
    setRecords((current) =>
      current.map((record) =>
        record.runId === runId
          ? {
              ...record,
              status: outcome.status,
              summary: { ...record.summary, conflicts: outcome.conflicts },
            }
          : record,
      ),
    );
    if (outcome.revertedFiles.length) await refreshFiles();
    return outcome;
  };

  return (
    <>
      {loadError && (
        <p className="form-error" role="alert">
          {loadError}
        </p>
      )}
      <WorkspaceUndoList
        locale={locale}
        records={records}
        isRunning={isRunning}
        revert={revert}
      />
    </>
  );
}
