import { useEffect, useState } from "react";
import { RefreshCw } from "lucide-react";
import { bridge, desktop } from "../bridge";
import { planOperationAvailability } from "../model-capabilities";
import { useChat } from "../state/chat";
import type {
  AgentModel,
  CapabilitySnapshot,
  MagpieModel,
  MagpieStatus,
  OperationCapability,
} from "../types";
import { gatewayInput, modelEfforts } from "./magpie";
import "./magpie.css";

const stateLabels: Record<MagpieStatus["state"], string> = {
  unchecked: "尚未检测",
  offline: "无法连接",
  wrongService: "地址不是 Magpie 服务",
  unauthorized: "认证失败",
  unavailable: "服务不可用",
  connected: "已连接",
};

function details(model: MagpieModel) {
  const parts = [
    model.provider || "提供方未知",
    model.routingGroup ? "路由组 / 自动回退" : "单一模型",
  ];
  if (model.reasoning !== null)
    parts.push(model.reasoning ? "支持推理" : "不支持推理");
  if (model.toolCall !== null)
    parts.push(model.toolCall ? "支持工具调用" : "不支持工具调用");
  if (model.inputModalities.length)
    parts.push(`输入：${model.inputModalities.join("、")}`);
  if (model.outputModalities.length)
    parts.push(`输出：${model.outputModalities.join("、")}`);
  if (model.contextWindow)
    parts.push(`上下文 ${model.contextWindow.toLocaleString()}`);
  if (model.maxOutputTokens)
    parts.push(`最大输出 ${model.maxOutputTokens.toLocaleString()}`);
  if (model.nativeEndpoints !== null)
    parts.push(model.nativeEndpoints ? "网关直通" : "经网关转换");
  if (model.supportedEndpointTypes.length)
    parts.push(`操作：${model.supportedEndpointTypes.join("、")}`);
  return parts.join(" · ");
}

export default function MagpieSettings() {
  const [status, setStatus] = useState<MagpieStatus | null>(null);
  const [models, setModels] = useState<AgentModel[]>([]);
  const [url, setUrl] = useState("");
  const [key, setKey] = useState("");
  const [clearKey, setClearKey] = useState(false);
  const [chosen, setChosen] = useState("");
  const [effort, setEffort] = useState("");
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const modeSwitchBusy = useChat(
    (s) => !!s.active || s.permissionModeBusy,
  );
  const chatModels =
    status?.models.filter((model) => model.isChat) ?? [];
  const active = models.find(
    (model) => model.active && model.provider === "magpie",
  );
  const selected = chatModels.find((model) => model.id === chosen);
  const efforts = selected ? modelEfforts(selected) : [];
  const available =
    status?.state === "connected" &&
    status.url === active?.baseUrl &&
    chatModels.some((model) => model.id === active.modelId);

  useEffect(() => {
    if (!desktop) return;
    let cancelled = false;
    setBusy(true);
    bridge.refreshMagpie()
      .then(async (next) => [next, await bridge.listAgentModels()] as const)
      .then(([next, list]) => {
        if (cancelled) return;
        setStatus(next);
        setModels(list);
        setUrl(next?.manualUrl ?? "");
        const current = list.find(
          (model) => model.active && model.provider === "magpie",
        );
        const firstChat = next?.models.find((model) => model.isChat);
        setChosen(current?.modelId ?? firstChat?.id ?? "");
        const firstChatEffort =
          firstChat &&
          models.find(
            (saved) =>
              saved.provider === "magpie" &&
              saved.baseUrl === next?.url &&
              saved.modelId === firstChat.id,
          )?.effort;
        setEffort(
          current?.baseUrl === next?.url
            ? (current?.effort ?? "")
            : (firstChatEffort ?? ""),
        );
      })
      .catch((e) => {
        if (!cancelled) setError(String(e));
      })
      .finally(() => {
        if (!cancelled) setBusy(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const run = async (action: () => Promise<void>) => {
    setError("");
    setNotice("");
    setBusy(true);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const refresh = () =>
    run(async () => {
      const next = await bridge.refreshMagpie();
      setStatus(next);
      setModels(await bridge.listAgentModels());
      if (!chosen) {
        const firstChat = next?.models.find((model) => model.isChat);
        if (firstChat) setChosen(firstChat.id);
      }
    });
  const choose = (model: MagpieModel) => {
    setChosen(model.id);
    setEffort(
      models.find(
        (saved) =>
          saved.provider === "magpie" &&
          saved.baseUrl === status?.url &&
          saved.modelId === model.id,
      )?.effort ?? "",
    );
    setNotice("");
  };
  const filtered =
    chatModels.filter((model) =>
      `${model.name} ${model.id} ${model.provider ?? ""}`
        .toLowerCase()
        .includes(query.trim().toLowerCase()),
    ) ?? [];

  return (
    <div className="magpie-settings">
      {!desktop && (
        <p className="form-note">请在桌面应用中检测和配置 Magpie。</p>
      )}
      <p className="magpie-status" role="status">
        <strong>
          {status ? stateLabels[status.state] : busy ? "正在检测…" : "尚未检测"}
        </strong>
        {status?.url && <> · {status.url}</>}
        {status?.version && <> · {status.version}</>}
        {status?.refreshedAt && (
          <> · 更新于 {new Date(status.refreshedAt).toLocaleString()}</>
        )}
      </p>
      {status?.error && (
        <p className="form-error" role="alert">
          {status.error}
        </p>
      )}
      {status?.mediaError && (
        <p className="form-note" role="status">
          {status.mediaError}
        </p>
      )}
      <label>
        Base URL <span className="optional">留空自动检测</span>
        <input
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder="自动检测本机网关"
          autoCapitalize="off"
          spellCheck={false}
        />
      </label>
      <label>
        网关 Key{" "}
        <span className="optional">
          {status?.hasKey ? "地址不变时，留空保留密钥" : "本机可留空"}
        </span>
        <input
          type="password"
          value={key}
          disabled={clearKey}
          onChange={(e) => setKey(e.target.value)}
          placeholder={status?.hasKey ? "已保存 · 填写可替换" : "输入网关 Key"}
          autoComplete="new-password"
          spellCheck={false}
        />
      </label>
      {status?.hasKey && (
        <label className="magpie-clear">
          <input
            type="checkbox"
            checked={clearKey}
            onChange={(e) => setClearKey(e.target.checked)}
          />{" "}
          清除已保存的 Key
        </label>
      )}
      <div className="magpie-actions">
        <button
          type="button"
          className="secondary-button"
          disabled={!desktop || busy}
          onClick={() =>
            void run(async () => {
              const next = await bridge.saveMagpieGateway(
                gatewayInput(url, key, clearKey),
              );
              setStatus(next);
              setModels(await bridge.listAgentModels());
              setUrl(next.manualUrl ?? "");
              setKey("");
              setClearKey(false);
              setNotice("网关设置已保存并重新检测。");
            })
          }
        >
          保存并检测
        </button>
        <button
          type="button"
          className="text-button"
          disabled={!desktop || busy}
          onClick={() => void refresh()}
        >
          <RefreshCw size={14} /> 检测 / 刷新目录
        </button>
      </div>
      {active && (
        <p className="magpie-status">
          当前：{active.name}
          {active.effort ? ` · ${active.effort}` : " · 默认推理强度"} ·{" "}
          {active.verified ? "已通过工具调用测试" : "尚未验证工具调用"}
          {!available && " · 当前不可用，请检测网关或重新选择模型"}
        </p>
      )}
      <div className="magpie-catalog-heading">
        <strong>模型目录</strong>
        <span>
          {status?.state === "connected"
            ? `${status.models.length} 个模型`
            : "连接后可选择"}
        </span>
      </div>
      <p className="magpie-hint">
        路由组会由 Magpie 选择和回退后端；单一模型按目录配置路由。
      </p>
      {status?.models.length ? (
        <>
          <label>
            搜索模型
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="名称、ID 或提供方"
            />
          </label>
          <div
            className="magpie-models"
            role="group"
            aria-label="Magpie 模型目录"
          >
            {filtered.map((model) => (
              <button
                type="button"
                key={model.id}
                className={`magpie-model ${chosen === model.id ? "selected" : ""}`}
                disabled={busy || modeSwitchBusy || status.state !== "connected"}
                onClick={() => choose(model)}
              >
                <span>
                  <strong>{model.name}</strong>
                  {available && active?.modelId === model.id && " · 当前"}
                </span>
                <small>{model.id}</small>
                <small>{details(model)}</small>
              </button>
            ))}
            {!filtered.length && (
              <p className="magpie-hint">没有匹配的模型。</p>
            )}
          </div>
          {selected && (
            <label>
              请求推理强度{" "}
              <span className="optional">当前选择：{selected.name}</span>
              <select
                value={effort}
                disabled={busy || modeSwitchBusy || status.state !== "connected"}
                onChange={(e) => setEffort(e.target.value)}
              >
                <option value="">默认</option>
                {effort && !efforts.includes(effort) && (
                  <option value={effort} disabled>
                    {effort}（当前不可用）
                  </option>
                )}
                {efforts.map((value) => (
                  <option key={value} value={value}>
                    {value}
                  </option>
                ))}
              </select>
            </label>
          )}
          {effort && (
            <p className="magpie-hint">实际强度受 Claude Code 设置和 Magpie 路由规则影响。</p>
          )}
          {effort && !efforts.includes(effort) && (
            <p className="form-error">
              已保存的推理强度当前不可用，请重新选择。
            </p>
          )}
          <button
            type="button"
            className="primary-button"
            disabled={
              !desktop ||
              busy ||
              modeSwitchBusy ||
              status.state !== "connected" ||
              !selected ||
              (!!effort && !efforts.includes(effort))
            }
            onClick={() =>
              void run(async () => {
                await bridge.selectMagpieModel(chosen, effort || null);
                setModels(await bridge.listAgentModels());
                setNotice("已设为当前模型，下一回合生效。");
              })
            }
          >
            使用此模型
          </button>
          <CapabilityPanel model={selected} status={status} />
        </>
      ) : (
        <p className="magpie-hint">
          {status?.state === "connected"
            ? "目录中暂时没有模型。"
            : "暂无可用目录，请检测网关。"}
        </p>
      )}
      {modeSwitchBusy && (
        <p className="magpie-hint">当前回合或模式切换结束后可更换模型。</p>
      )}
      {active && (
        <div className="magpie-test">
          <button
            type="button"
            className="text-button"
            disabled={!desktop || busy || modeSwitchBusy || !available}
            onClick={() =>
              void run(async () => {
                const result = await bridge.testMagpieModel(active.id);
                setModels(await bridge.listAgentModels());
                setNotice(result);
              })
            }
          >
            <RefreshCw size={14} /> 测试当前模型工具调用
          </button>
          <p className="magpie-hint">
            会发起真实模型调用，可能消耗模型用量。
          </p>
        </div>
      )}
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      {notice && (
        <p className="form-note" role="status">
          {notice}
        </p>
      )}
    </div>
  );
}

const statusLabels: Record<OperationCapability["status"], string> = {
  verified: "已验证",
  declared: "目录声明",
  unavailable: "不可用",
  unknown: "未知",
  restricted: "受限",
};

const routeLabels: Record<OperationCapability["route"], string> = {
  agent: "Agent 对话",
  media: "媒体操作",
  none: "无路线",
};

const operationLabels: Record<string, string> = {
  "chat.generate": "Agent 对话",
  "image.generate": "图片生成",
  "image.edit": "图片编辑",
  "video.generate": "视频生成",
  "video.understand": "视频理解",
  "speech.synthesize": "语音合成",
  "speech.transcribe": "语音转写",
  "realtime.session": "实时会话",
  "file.understand": "文件理解",
  "search.native": "原生搜索",
  "tool.call": "工具调用",
};

/**
 * Host-gated snapshot when the entry is already saved; otherwise the pure
 * front-end projection (declaration only, never treated as verified).
 */
function CapabilityPanel({
  model,
  status,
}: {
  model: MagpieModel | undefined;
  status: MagpieStatus | null;
}) {
  const [snapshot, setSnapshot] = useState<CapabilitySnapshot | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    setSnapshot(null);
    setError("");
    if (!desktop || !model) return;
    let cancelled = false;
    bridge
      .listAgentModels()
      .then((list) => {
        const entry = list.find(
          (m) =>
            m.provider === "magpie" &&
            m.baseUrl === status?.url &&
            m.modelId === model.id,
        );
        if (!entry) {
          // Not saved yet: show the declared projection from the catalog.
          if (!cancelled) {
            setSnapshot(
              planOperationAvailability(model, {
                modelId: model.id,
                kind: model.kind,
                isChat: model.isChat,
                supportedEndpointTypes: model.supportedEndpointTypes,
                mediaError: status?.mediaError ?? null,
              }),
            );
          }
          return;
        }
        return bridge.getModelCapabilities(entry.id).then((next) => {
          if (!cancelled) setSnapshot(next);
        });
      })
      .catch((e) => {
        if (!cancelled) {
          setError(String(e));
          if (model) {
            setSnapshot(
              planOperationAvailability(model, {
                modelId: model.id,
                kind: model.kind,
                isChat: model.isChat,
                supportedEndpointTypes: model.supportedEndpointTypes,
                mediaError: status?.mediaError ?? null,
              }),
            );
          }
        }
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [model?.id, status?.url, status?.mediaError]);

  if (!model) return null;
  const operations = snapshot?.operations ?? [];
  const available = operations.filter((op) => op.available);
  return (
    <div className="magpie-capabilities">
      <div className="magpie-catalog-heading">
        <strong>有效操作</strong>
        <span>
          {snapshot
            ? `${available.length}/${operations.length} 可用`
            : "加载中…"}
        </span>
      </div>
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      {snapshot?.mediaError && (
        <p className="form-note" role="status">
          {snapshot.mediaError}
        </p>
      )}
      {operations.length === 0 ? (
        <p className="magpie-hint">暂无可展示的操作。</p>
      ) : (
        <ul className="magpie-operation-list">
          {operations.map((op) => {
            const label =
              operationLabels[op.operationId] ??
              op.operationId.replace("endpoint.", "端点 ");
            return (
              <li key={op.operationId}>
                <span className="magpie-operation-label">{label}</span>
                <span className="magpie-operation-route">{routeLabels[op.route]}</span>
                <span
                  className={`magpie-operation-status status-${op.status}`}
                >
                  {statusLabels[op.status]}
                </span>
                {op.reason && (
                  <small className="magpie-operation-reason">{op.reason}</small>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
