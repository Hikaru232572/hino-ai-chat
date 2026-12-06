import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { bridge } from "../bridge";
import type { Message, MessagePart } from "../types";

const MarkdownMessage = lazy(() => import("./MarkdownMessage"));

function NativeAsset({ message, part }: {
  message: Message;
  part: Exclude<MessagePart, { kind: "text" }>;
}) {
  const objectUrl = useRef<string | null>(null);
  const mounted = useRef(false);
  const [url, setUrl] = useState("");
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (objectUrl.current) URL.revokeObjectURL(objectUrl.current);
    };
  }, []);
  async function load() {
    setLoading(true);
    setError("");
    try {
      const result = await bridge.getNativeOutput(message.conversationId, message.id, part.assetId);
      if (!mounted.current) return;
      objectUrl.current = URL.createObjectURL(new Blob([new Uint8Array(result.bytes)], { type: result.mediaType }));
      setUrl(objectUrl.current);
    } catch (reason) {
      if (mounted.current) setError(String(reason));
    } finally {
      if (mounted.current) setLoading(false);
    }
  }
  if (url) return part.kind === "image" ? <img className="native-output-image" src={url} alt="模型生成的图像" /> : <audio controls src={url} />;
  return <div>
    <button className="secondary-button" disabled={loading} onClick={() => void load()}>
      {loading ? "读取中…" : part.kind === "image" ? "查看图片" : "载入音频"}
    </button>
    {error && <p className="form-error" role="alert">{error}</p>}
  </div>;
}

const structuredLabels = {
  valid: "结构化结果通过校验",
  invalidSchema: "Schema 无效",
  partial: "JSON 未完成",
  malformedJson: "JSON 格式错误",
  schemaMismatch: "结果不符合 Schema",
  textInstead: "模型返回了普通文本",
};

export function NativeMessageParts({ message }: { message: Message }) {
  const metadata = message.nativeMetadata;
  return <>
    {message.parts?.map((part, index) => part.kind === "text" ? (
      <Suspense key={index} fallback={<div className="markdown">{part.text}</div>}>
        <MarkdownMessage text={part.text} streaming={false} />
      </Suspense>
    ) : <NativeAsset key={part.assetId} message={message} part={part} />)}
    {metadata?.structured && <small>{structuredLabels[metadata.structured]}</small>}
    {!!metadata?.sources.length && <details className="native-sources">
      <summary>搜索来源</summary>
      <ul>{metadata.sources.map((source) => <li key={source.url}>{source.title || source.url}</li>)}</ul>
    </details>}
  </>;
}
