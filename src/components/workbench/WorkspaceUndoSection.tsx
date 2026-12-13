import { useEffect, useState } from "react";
import { bridge } from "../../bridge";
import { t } from "../../i18n/messages";
import { useLocale, type AppLocale } from "../../state/locale";
import type { WorkspaceFileDiff, WorkspaceRevertOutcome, WorkspaceUndoRecord } from "../../types";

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
  readDiff,
  revertFile,
}: {
  locale: AppLocale;
  records: WorkspaceUndoRecord[];
  isRunning: boolean;
  revert: (runId: string) => Promise<WorkspaceRevertOutcome>;
  readDiff?: (runId: string, path: string) => Promise<WorkspaceFileDiff>;
  revertFile?: (runId: string, path: string) => Promise<WorkspaceRevertOutcome>;
}) {
  const [confirm, setConfirm] = useState<string | null>(null);
  const [pending, setPending] = useState<string | null>(null);
  const [error, setError] = useState<{ runId: string; message: string } | null>(
    null,
  );
  const [limit, setLimit] = useState(30);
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
      {records.slice(0, limit).map((record) => {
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
                {record.createdAt && <time dateTime={record.createdAt}>
                  {new Date(record.createdAt).toLocaleString(locale, { dateStyle: "short", timeStyle: "short" })}
                </time>}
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
                        <div>
                          {file.relPath}
                          {file.note && <small>{file.note}</small>}
                          {file.reverted && <small>{t(locale, "diff.reverted")}</small>}
                          {readDiff && <FileDiffControl locale={locale}
                            read={() => readDiff(record.runId, file.relPath)}
                            disabled={isRunning || !!pending}
                            revert={revertFile && file.revertable && !file.reverted &&
                              (record.status === "ready" || record.status === "conflict") ? async () => {
                                setPending(record.runId);
                                try {
                                  return await revertFile(record.runId, file.relPath);
                                } finally {
                                  setPending(null);
                                }
                              } : undefined} />}
                        </div>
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
      {records.length > limit && <button type="button" className="text-button"
        onClick={() => setLimit((current) => current + 30)}>{t(locale, "diff.more")}</button>}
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
          setRecords(items);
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
    setRecords(await bridge.listWorkspaceUndoRecords(conversationId));
    if (outcome.revertedFiles.length) await refreshFiles();
    return outcome;
  };

  const revertFile = async (runId: string, path: string) => {
    const outcome = await bridge.revertWorkspaceFile(conversationId, runId, path);
    setRecords(await bridge.listWorkspaceUndoRecords(conversationId));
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
        key={conversationId}
        locale={locale}
        records={records}
        readDiff={(runId, path) => bridge.readWorkspaceUndoDiff(conversationId, runId, path)}
        revertFile={revertFile}
        isRunning={isRunning}
        revert={revert}
      />
    </>
  );
}

export function WorkspaceDiffView({ locale, diff, disabled, canRevert, confirming, onConfirm, onRevert, onCancel }: {
  locale: AppLocale;
  diff: WorkspaceFileDiff;
  disabled: boolean;
  canRevert: boolean;
  confirming: boolean;
  onConfirm: () => void;
  onRevert: () => void;
  onCancel: () => void;
}) {
  return <div className="wb-diff">
    {diff.reverted
      ? <p className="wb-muted">{t(locale, "diff.reverted")}</p>
      : !diff.currentMatchesAfter && <p className="form-error">{t(locale, "diff.conflict")}</p>}
    {diff.isBinary
      ? <p className="wb-muted">{t(locale, "diff.binary")}</p>
      : <>
        <p className="wb-muted">{t(locale, "diff.counts", { add: diff.addedLines, remove: diff.removedLines })}</p>
        {diff.truncated && <p className="wb-muted">{t(locale, "diff.truncated")}</p>}
        {diff.lines.length === 0 && <p className="wb-muted">{t(locale, "diff.empty")}</p>}
        {diff.lines.length > 0 && <div className="wb-diff-scroll">
          {diff.lines.map((line, index) => <div className="wb-diff-line" data-kind={line.kind} key={index}>
            <span>{line.oldLine}</span><span>{line.newLine}</span>
            <code>{line.kind === "add" ? "+" : line.kind === "remove" ? "−" : " "} {line.text}</code>
          </div>)}
        </div>}
      </>}
    {!diff.reverted && diff.currentMatchesAfter && canRevert && (confirming ? (
      <div className="wb-undo-confirm">
        <p>{t(locale, "diff.confirm")}</p>
        <button className="text-button" type="button" onClick={onCancel}>{t(locale, "wb.undoCancel")}</button>
        <button className="text-button" type="button" disabled={disabled} onClick={onRevert}>
          {t(locale, "diff.confirmAction")}
        </button>
      </div>
    ) : <button className="text-button" type="button" disabled={disabled} onClick={onConfirm}>
      {t(locale, "diff.fileUndo")}
    </button>)}
  </div>;
}

function FileDiffControl({ locale, read, revert, disabled }: {
  locale: AppLocale;
  read: () => Promise<WorkspaceFileDiff>;
  revert?: () => Promise<WorkspaceRevertOutcome>;
  disabled: boolean;
}) {
  const [diff, setDiff] = useState<WorkspaceFileDiff | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [confirming, setConfirming] = useState(false);
  const load = async () => {
    setLoading(true);
    setError("");
    try {
      setDiff(await read());
    } catch (error) {
      setDiff(null);
      setError(String(error));
    } finally {
      setLoading(false);
    }
  };

  const undo = async () => {
    if (!revert || disabled) return;
    setConfirming(false);
    try {
      const outcome = await revert();
      if (outcome.status === "conflict") {
        setError(outcome.conflicts.map(({ reason }) => reason).join("\n"));
        setDiff((current) => current && { ...current, currentMatchesAfter: false });
      } else {
        setDiff((current) => current && { ...current, reverted: true });
      }
    } catch (error) {
      setError(String(error));
    }
  };

  return <div className="wb-file-diff">
    <button className="text-button" type="button" disabled={loading}
      aria-expanded={!!diff} onClick={() => {
        if (diff) { setDiff(null); setConfirming(false); }
        else void load();
      }}>{t(locale, diff ? "diff.close" : "diff.view")}</button>
    {loading && <p role="status" className="wb-muted">{t(locale, "diff.loading")}</p>}
    {error && <p className="form-error" role="alert">{error}</p>}
    {diff && <WorkspaceDiffView locale={locale} diff={diff} disabled={disabled}
      canRevert={!!revert} confirming={confirming}
      onConfirm={() => setConfirming(true)} onCancel={() => setConfirming(false)} onRevert={() => void undo()} />}
  </div>;
}
