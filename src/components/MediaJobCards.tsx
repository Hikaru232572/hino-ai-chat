import { useEffect, useReducer, useState } from "react";
import { bridge } from "../bridge";
import { mediaJobLabels, type MediaJob } from "../types";

const labels: Record<string, string> = {
  "image.generate": "图片生成",
  "image.edit": "图片编辑",
  "video.generate": "视频生成",
};
const stoppable = new Set(["prepared", "submitting", "accepted", "queued", "running", "ready", "downloading"]);

export function useConversationMediaJobs(conversationId: string | null, turnActive: boolean) {
  const [result, setResult] = useState<{ conversationId: string; jobs: MediaJob[] }>();
  const [version, refresh] = useReducer((value: number) => value + 1, 0);

  useEffect(() => {
    if (!conversationId) return;
    const id = conversationId;
    let disposed = false;
    let timer: number | undefined;

    async function load() {
      let shouldPoll = turnActive;
      try {
        const jobs = await bridge.listMediaJobs(id);
        if (disposed) return;
        setResult({ conversationId: id, jobs });
        shouldPoll ||= jobs.some((job) => stoppable.has(job.status));
      } catch {
        // A conversation can be removed while its list request is in flight.
      }
      if (!disposed && shouldPoll) timer = window.setTimeout(() => void load(), 2500);
    }

    void load();
    return () => {
      disposed = true;
      window.clearTimeout(timer);
    };
  }, [conversationId, turnActive, version]);

  return { jobs: result?.conversationId === conversationId ? result.jobs : [], refresh };
}

function MediaJobCard({ job, onChange }: { job: MediaJob; onChange: () => void }) {
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  async function run(action: () => Promise<unknown>) {
    setBusy(true);
    setError("");
    try {
      await action();
      onChange();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <li className="media-job-item">
      <div>
        <span>{labels[job.operationId]} · {mediaJobLabels[job.status]}</span>
        {job.error && <small>{job.error}</small>}
        {error && <small className="form-error" role="alert">{error}</small>}
      </div>
      {job.status === "committed" && job.outputPath && (
        <button type="button" className="secondary-button" disabled={busy}
          onClick={() => void run(() => bridge.openMediaOutput(job.conversationId, job.id))}>
          {job.operationId === "video.generate" ? "打开视频" : "打开图片"}
        </button>
      )}
      {stoppable.has(job.status) && (
        <button type="button" className="secondary-button" disabled={busy}
          onClick={() => void run(() => bridge.stopMediaOperation(job.conversationId, job.id))}>
          停止等待
        </button>
      )}
    </li>
  );
}

export function MediaJobCards({ jobs, onChange }: { jobs: MediaJob[]; onChange: () => void }) {
  if (!jobs.length) return null;
  return (
    <ul className="media-operation-jobs" aria-label="媒体结果">
      {jobs.map((job) => <MediaJobCard key={job.id} job={job} onChange={onChange} />)}
    </ul>
  );
}
