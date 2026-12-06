import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { Images } from "lucide-react";
import { bridge } from "../bridge";
import { mediaJobLabels, type Attachment, type MediaJob, type MediaRouteOption } from "../types";

const labels: Record<string, string> = {
  "image.generate": "生成图片",
  "image.edit": "编辑图片",
  "video.generate": "生成视频",
};
const stoppable = new Set(["prepared", "submitting", "accepted", "queued", "running", "ready", "downloading"]);

export function MediaOperations({ conversationId, attachments }: {
  conversationId: string;
  attachments: Attachment[];
}) {
  const [open, setOpen] = useState(false);
  const [routes, setRoutes] = useState<MediaRouteOption[]>([]);
  const [jobs, setJobs] = useState<MediaJob[]>([]);
  const [selection, setSelection] = useState(0);
  const [prompt, setPrompt] = useState("");
  const [assetId, setAssetId] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const route = routes[selection];
  const edit = route?.operationId === "image.edit";
  const imageAttachments = [...new Map(attachments.filter((asset) =>
    ["image/png", "image/jpeg", "image/webp"].includes(asset.mediaType)
  ).map((asset) => [asset.id, asset])).values()];

  useEffect(() => {
    if (!open) return;
    let disposed = false;
    const report = (reason: unknown) => { if (!disposed) setError(String(reason)); };
    const refresh = () => {
      void bridge.listMediaJobs(conversationId).then((next) => {
        if (!disposed) setJobs(next);
      }).catch(report);
    };
    void bridge.mediaRouteOptions().then((next) => {
      if (!disposed) {
        setRoutes(next);
        setSelection(0);
      }
    }).catch(report);
    refresh();
    const timer = window.setInterval(refresh, 2500);
    return () => { disposed = true; window.clearInterval(timer); };
  }, [conversationId, open]);

  async function submit() {
    if (!route || busy || !prompt.trim() || (edit && !assetId)) return;
    setBusy(true);
    setError("");
    try {
      const plan = await bridge.planMediaOperation(
        conversationId, route.modelRef, route.operationId, prompt, edit ? [assetId] : [],
      );
      await bridge.submitMediaOperation(conversationId, plan.planId);
      setPrompt("");
      setJobs(await bridge.listMediaJobs(conversationId));
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog.Root open={open} onOpenChange={setOpen}>
      <Dialog.Trigger className="composer-model-trigger composer-media-trigger" title="媒体任务">
        <Images size={13} />
        <span>媒体任务</span>
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="confirm-overlay" />
        <Dialog.Content className="confirm-dialog workspace-dialog media-operations">
          <Dialog.Title>媒体任务</Dialog.Title>
          <Dialog.Description>查看本会话的任务和已保存产物。</Dialog.Description>
          {routes.length > 0 && (
            <form onSubmit={(event) => { event.preventDefault(); void submit(); }}>
              <label>操作与模型
                <select value={selection} onChange={(event) => setSelection(Number(event.target.value))}>
                  {routes.map((entry, index) => (
                    <option key={entry.operationId + entry.modelRef} value={index}>
                      {labels[entry.operationId]} · {entry.modelName}
                    </option>
                  ))}
                </select>
              </label>
              {edit && <label>原图
                <select value={assetId} onChange={(event) => setAssetId(event.target.value)}>
                  <option value="">从本会话选择图片</option>
                  {imageAttachments.map((asset) => <option key={asset.id} value={asset.id}>{asset.name}</option>)}
                </select>
              </label>}
              <label>提示词
                <textarea value={prompt} maxLength={2000} onChange={(event) => setPrompt(event.target.value)} />
              </label>
              <button className="primary-button" disabled={busy || !prompt.trim() || (edit && !assetId)}>
                {busy ? "处理中…" : "确认并提交"}
              </button>
            </form>
          )}
          {error && <p className="form-error" role="alert">{error}</p>}
          {jobs.length === 0 ? <p>暂无媒体任务。</p> : <ul className="media-operation-jobs">
            {jobs.map((job) => (
              <li key={job.id}>
                <span>{labels[job.operationId] ?? job.operationId} · {mediaJobLabels[job.status]}</span>
                <small>{job.modelRef}{job.error && ` · ${job.error}`}</small>
                {job.status === "committed" && job.outputPath &&
                  <button className="secondary-button" onClick={() => {
                    void bridge.openMediaOutput(conversationId, job.id).catch((reason) => setError(String(reason)));
                  }}>打开产物</button>}
                {stoppable.has(job.status) && <button className="secondary-button" onClick={() => {
                  void bridge.stopMediaOperation(conversationId, job.id)
                    .then(() => bridge.listMediaJobs(conversationId)).then(setJobs)
                    .catch((reason) => setError(String(reason)));
                }}>停止本地等待</button>}
              </li>
            ))}
          </ul>}
          <Dialog.Close className="secondary-button">关闭</Dialog.Close>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
