import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { bridge } from "../bridge";
import { appendConversationMessages } from "../state/chat";
import type { Attachment, InteractiveRoute } from "../types";

const names: Record<string, string> = {
  "native.generate": "原生回合",
  "speech.transcribe": "语音转写",
  "speech.synthesize": "语音合成",
  "mcp.external": "查询外部 MCP",
  "realtime.session": "实时路线处理 WAV",
};

export function InteractiveModelOperations({ conversationId, attachments }: {
  conversationId: string;
  attachments: Attachment[];
}) {
  const [routes, setRoutes] = useState<InteractiveRoute[]>([]);
  const [selection, setSelection] = useState(0);
  const [prompt, setPrompt] = useState("");
  const [assets, setAssets] = useState<string[]>([]);
  const [search, setSearch] = useState(false);
  const [imageOutput, setImageOutput] = useState(false);
  const [schema, setSchema] = useState("");
  const [reasoning, setReasoning] = useState("");
  const [continueNative, setContinueNative] = useState(false);
  const [language, setLanguage] = useState("");
  const [voice, setVoice] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [open, setOpen] = useState(false);
  const route = routes[selection];
  const transcribe = route?.operationId === "speech.transcribe";
  const recording = route?.operationId === "realtime.session";
  const singleAsset = transcribe || recording;
  const synthesize = route?.operationId === "speech.synthesize";
  const eligible = [...new Map(attachments
    .filter((asset) => route?.inlineMimes.includes(asset.mediaType))
    .map((asset) => [asset.id, asset])).values()];

  useEffect(() => {
    let disposed = false;
    void bridge.interactiveModelRoutes().then((next) => {
      if (!disposed) setRoutes(next);
    }).catch((reason) => {
      if (!disposed) setError(String(reason));
    });
    return () => { disposed = true; };
  }, [open]);

  async function run() {
    if (!route || pending) return;
    setPending(true);
    setError("");
    try {
      await bridge.runInteractiveOperation({
        conversationId, modelRef: route.modelRef, operationId: route.operationId,
        prompt: singleAsset ? "" : prompt, assetIds: assets,
        search: route.search && search, imageOutput: route.imageOutput && imageOutput,
        schema: route.structured && schema.trim() ? JSON.parse(schema) : null,
        reasoning: route.reasoning ? reasoning || null : null,
        continueNative: route.continuation && continueNative && assets.length === 0,
        language: transcribe ? language.trim() || null : null,
        voice: synthesize ? voice.trim() || null : null,
      });
      await appendConversationMessages(conversationId);
      setPrompt("");
      setAssets([]);
      setContinueNative(false);
      setOpen(false);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setPending(false);
    }
  }

  if (!route) return null;
  return (
    <Dialog.Root open={open} onOpenChange={(next) => { if (!pending) setOpen(next); }}>
      <Dialog.Trigger className="composer-model-trigger">模型操作</Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="confirm-overlay" />
        <Dialog.Content className="confirm-dialog workspace-dialog media-operations">
          <Dialog.Title>模型操作</Dialog.Title>
          <Dialog.Description>选用当前环境开放的实验性路线。</Dialog.Description>
          <form onSubmit={(event) => { event.preventDefault(); void run(); }}>
            <label>操作与模型
              <select disabled={pending} value={selection} onChange={(event) => {
                setSelection(Number(event.target.value));
                setAssets([]);
                setContinueNative(false);
              }}>
                {routes.map((entry, index) => (
                  <option value={index} key={entry.operationId + entry.modelRef}>
                    {names[entry.operationId]} · {entry.modelName}
                  </option>
                ))}
              </select>
            </label>
            {!singleAsset && <label>输入
              <textarea disabled={pending} value={prompt} maxLength={8000} onChange={(event) => setPrompt(event.target.value)} />
            </label>}
            {eligible.length > 0 && <fieldset>
              <legend>本会话附件</legend>
              {eligible.map((asset) => <label className="media-asset-option" key={asset.id}>
                <input
                  type={singleAsset ? "radio" : "checkbox"}
                  disabled={pending}
                  name="interactive-asset"
                  checked={assets.includes(asset.id)}
                  onChange={(event) => setAssets((ids) => singleAsset
                    ? [asset.id]
                    : event.target.checked ? [...ids, asset.id] : ids.filter((id) => id !== asset.id))}
                />
                {asset.name}
              </label>)}
            </fieldset>}
            {recording && <p>支持 24 kHz 单声道 PCM16 WAV，最长 30 秒。</p>}
            {route.search && <label className="media-asset-option"><input type="checkbox" checked={search} disabled={pending} onChange={(event) => setSearch(event.target.checked)} />允许供应商联网搜索</label>}
            {route.imageOutput && <label className="media-asset-option"><input type="checkbox" checked={imageOutput} disabled={pending} onChange={(event) => setImageOutput(event.target.checked)} />请求图文输出</label>}
            {route.continuation && <label className="media-asset-option"><input type="checkbox"
              checked={continueNative && assets.length === 0} disabled={pending || assets.length > 0}
              onChange={(event) => setContinueNative(event.target.checked)} />续接同一模型最近的原生回合</label>}
            {route.structured && <label>JSON Schema<textarea value={schema} disabled={pending} onChange={(event) => setSchema(event.target.value)} /></label>}
            {route.reasoning && <label>推理档位
              <select value={reasoning} disabled={pending} onChange={(event) => setReasoning(event.target.value)}>
                <option value="">供应商默认</option>
                <option value="low">低</option>
                <option value="medium">中</option>
                <option value="high">高</option>
              </select>
            </label>}
            {transcribe && <label>语言（可选）<input value={language} disabled={pending} onChange={(event) => setLanguage(event.target.value)} /></label>}
            {synthesize && <label>音色（可选）<input value={voice} disabled={pending} onChange={(event) => setVoice(event.target.value)} /></label>}
            {error && <p className="form-error" role="alert">{error}</p>}
            <button className="primary-button" disabled={pending || (singleAsset ? assets.length !== 1 : !prompt.trim() && !assets.length)}>
              {pending ? "处理中…" : "确认并发送"}
            </button>
          </form>
          <Dialog.Close className="secondary-button" disabled={pending}>关闭</Dialog.Close>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
