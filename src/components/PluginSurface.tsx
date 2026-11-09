import { useEffect, useRef, useState } from "react";
import { AlertTriangle } from "lucide-react";
import { pluginMediaUrl, pluginServerCall, plugins } from "../plugins/host";

type SurfaceMode = "background" | "settings";

type Props = {
  pluginId: string;
  revision: string;
  src: string;
  mode: SurfaceMode;
  config: Record<string, unknown>;
  onConfigSaved?: (values: Record<string, unknown>) => void;
  onError?: (message: string) => void;
};

type HostMessage =
  | { __hino: 1; type: "ready"; transport?: "port" }
  | {
      __hino: 1;
      type: "request";
      id: string;
      method: string;
      params?: Record<string, unknown>;
    };

const READY_TIMEOUT_MS = 10000;

export default function PluginSurface({
  pluginId,
  revision,
  src,
  mode,
  config,
  onConfigSaved,
  onError,
}: Props) {
  const frame = useRef<HTMLIFrameElement>(null);
  const configRef = useRef(config);
  const savedRef = useRef(onConfigSaved);
  const errorRef = useRef(onError);
  const send = useRef<(message: unknown) => void>(() => {});
  const [ready, setReady] = useState(false);
  const [error, setError] = useState("");

  configRef.current = config;
  savedRef.current = onConfigSaved;
  errorRef.current = onError;

  useEffect(() => {
    const iframe = frame.current;
    if (!iframe) return;
    let live = true;
    let initialized = false;
    let port: MessagePort | undefined;
    let loads = 0;
    const theme = () => document.documentElement.dataset.theme ?? "light";
    const post = (message: unknown) => {
      if (!live) return;
      if (port) port.postMessage(message);
      else iframe.contentWindow?.postMessage(message, "*");
    };
    send.current = post;
    const publishTheme = new MutationObserver(() => {
      if (initialized) post({ __hino: 1, type: "theme", payload: theme() });
    });
    publishTheme.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    const respond = (id: string, ok: boolean, result: unknown) => {
      post({
        __hino: 1,
        type: "response",
        id,
        ok,
        ...(ok ? { result } : { error: String(result) }),
      });
    };
    const handle = async (message: HostMessage) => {
      if (!live || !initialized || message.type !== "request") return;
      try {
        let result: unknown;
        if (message.method === "config.get") {
          result = await plugins.config(pluginId, revision);
        } else if (message.method === "config.save") {
          const values = (message.params?.values ?? {}) as Record<
            string,
            unknown
          >;
          const saved = await plugins.saveConfig(pluginId, values, revision);
          if (live) savedRef.current?.(saved);
          result = saved;
        } else if (message.method === "media.url") {
          const path = String(message.params?.path ?? "");
          result = await pluginMediaUrl(pluginId, path, revision);
        } else if (message.method === "server.call") {
          const method = String(message.params?.method ?? "");
          const params = (message.params?.params ?? {}) as Record<
            string,
            unknown
          >;
          result = await pluginServerCall(pluginId, method, params, revision);
        } else {
          throw new Error(`宿主未开放插件方法：${message.method}`);
        }
        respond(message.id, true, result);
      } catch (value) {
        respond(
          message.id,
          false,
          value instanceof Error ? value.message : value,
        );
      }
    };
    const onMessage = (event: MessageEvent) => {
      if (!frame.current || event.source !== frame.current.contentWindow)
        return;
      const data = event.data as HostMessage | null;
      if (!data || data.__hino !== 1) return;
      if (data.type === "ready") {
        if (!live || initialized) return;
        initialized = true;
        const init = {
          __hino: 1,
          type: "init",
          payload: {
            pluginId,
            mode,
            config: configRef.current,
            theme: theme(),
          },
        };
        if (data.transport === "port") {
          const channel = new MessageChannel();
          port = channel.port1;
          port.onmessage = ({ data }) => {
            if (data?.__hino === 1) void handle(data);
          };
          iframe.contentWindow?.postMessage(init, "*", [channel.port2]);
        } else {
          post(init);
        }
        setReady(true);
      } else if (!port) {
        void handle(data);
      }
    };
    const fail = (message: string) => {
      live = false;
      port?.close();
      setError(message);
      errorRef.current?.(message);
    };
    const onLoad = () => {
      loads += 1;
      if (loads > 1) fail("插件页面发生了未授权的导航。");
    };
    iframe.addEventListener("load", onLoad);
    window.addEventListener("message", onMessage);
    const timer = window.setTimeout(() => {
      if (!initialized)
        fail("插件页面未在预期时间内就绪，请检查入口文件或脚本。");
    }, READY_TIMEOUT_MS);
    return () => {
      live = false;
      port?.close();
      publishTheme.disconnect();
      iframe.removeEventListener("load", onLoad);
      window.removeEventListener("message", onMessage);
      window.clearTimeout(timer);
    };
  }, [pluginId, revision, mode, src]);

  useEffect(() => {
    if (!ready) return;
    send.current({ __hino: 1, type: "config", payload: config });
  }, [config, ready]);

  if (mode === "background") {
    return (
      <iframe
        ref={frame}
        className="plugin-background-surface"
        title={`插件背景：${pluginId}`}
        src={src}
        sandbox="allow-scripts"
        referrerPolicy="no-referrer"
        aria-hidden="true"
        tabIndex={-1}
      />
    );
  }

  return (
    <div className={`plugin-surface ${error ? "has-error" : ""}`}>
      {error ? (
        <p className="plugin-surface-error">
          <AlertTriangle size={14} /> {error}
        </p>
      ) : (
        <iframe
          ref={frame}
          title={`插件页面：${pluginId}`}
          src={src}
          sandbox="allow-scripts"
          referrerPolicy="no-referrer"
        />
      )}
    </div>
  );
}
