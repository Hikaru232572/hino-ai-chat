import { useEffect, useState } from "react";
import {
  AlertTriangle,
  Check,
  KeyRound,
  Link2,
  Radar,
  RefreshCw,
  Search,
  Server,
} from "lucide-react";
import { bridge, desktop } from "../bridge";
import {
  currentCapabilitySnapshot,
  operationLabel,
} from "../model-capabilities";
import { useLocale } from "../state/locale";
import { useChat } from "../state/chat";
import type {
  AgentModel,
  CapabilitySnapshot,
  DiscoveredMagpie,
  MagpieModel,
  MagpieStatus,
  OperationCapability,
} from "../types";
import { gatewayInput, modelEfforts } from "./magpie";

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
  const locale = useLocale((s) => s.locale);
  const label = (zh: string, ja: string, en: string) =>
    locale === "ja" ? ja : locale === "en" ? en : zh;
  const defaultLabel = label(
    "新对话默认模型",
    "新規チャットの既定",
    "Default for new chats",
  );
  const [status, setStatus] = useState<MagpieStatus | null>(null);
  const [models, setModels] = useState<AgentModel[]>([]);
  const [url, setUrl] = useState("");
  const [key, setKey] = useState("");
  const [clearKey, setClearKey] = useState(false);
  const [chosen, setChosen] = useState("");
  const [effort, setEffort] = useState("");
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [scanned, setScanned] = useState(false);
  const [discovered, setDiscovered] = useState<DiscoveredMagpie[]>([]);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const modeSwitchBusy = useChat((s) => !!s.active || s.permissionModeBusy);
  const chatModels = status?.models.filter((model) => model.isChat) ?? [];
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
    bridge
      .refreshMagpie()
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
          list.find(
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

  const scanLocal = async () => {
    setError("");
    setNotice("");
    setScanning(true);
    try {
      const items = await bridge.scanLocalMagpie();
      setDiscovered(items);
      setScanned(true);
      if (items.length === 0) {
        setNotice(
          label(
            "未扫描到运行中的本机 Magpie，请先启动 Magpie 或在下方手动填写地址。",
            "ローカルで稼働中の Magpie が見つかりませんでした。起動後に再スキャンするか手動入力してください。",
            "No running local Magpie found. Start Magpie first or enter a URL below.",
          ),
        );
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setScanning(false);
    }
  };

  const connectDiscovered = (item: DiscoveredMagpie) =>
    run(async () => {
      setUrl(item.url);
      if (item.needsKey && !key.trim() && !status?.hasKey) {
        setError(
          label(
            `已填入 ${item.url}，该网关需要填写网关 Key 后点击「保存并检测」。`,
            `${item.url} を入力しました。ゲートウェイキーを入力して保存してください。`,
            `Filled ${item.url}. Enter the gateway key below and save to connect.`,
          ),
        );
        return;
      }
      const next = await bridge.saveMagpieGateway(
        gatewayInput(item.url, key, false),
      );
      setStatus(next);
      const list = await bridge.listAgentModels();
      setModels(list);
      setUrl(next.manualUrl ?? item.url);
      setKey("");
      setClearKey(false);
      setDiscovered((prev) =>
        prev.map((d) => ({ ...d, isCurrent: d.url === (next.url ?? item.url) })),
      );
      const firstChat = next.models.find((m) => m.isChat);
      if (firstChat) setChosen(firstChat.id);
      if (next.state === "connected") {
        setNotice(
          label(
            `已连接到 ${next.url ?? item.url}，发现 ${next.models.length} 个模型。`,
            `${next.url ?? item.url} に接続しました（${next.models.length} モデル）。`,
            `Connected to ${next.url ?? item.url} (${next.models.length} models).`,
          ),
        );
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

  const statusTone =
    status?.state === "connected"
      ? "is-connected"
      : status && status.state !== "unchecked"
        ? "is-error"
        : "is-idle";

  return (
    <div className="v2-magpie-settings">
      {!desktop && (
        <div className="v2-empty-card">
          <p className="v2-empty-card-title">
            请在桌面应用中检测和配置 Magpie。
          </p>
        </div>
      )}

      {/* Gateway Status + One-Click Local Scan Card */}
      <div className="v2-form-card v2-magpie-status-card">
        <div className="v2-magpie-status-top">
          <div className="v2-magpie-status-left" role="status">
            <span className={`v2-magpie-beacon ${statusTone}`} aria-hidden="true" />
            <div className="v2-magpie-status-copy">
              <div className="v2-magpie-status-headline">
                <strong>
                  {status
                    ? stateLabels[status.state]
                    : busy
                      ? "正在检测…"
                      : "尚未检测"}
                </strong>
                {status?.version && (
                  <span className="v2-magpie-ver">v{status.version}</span>
                )}
              </div>
              <small className="v2-magpie-status-url">
                {status?.url ?? "http://127.0.0.1:3425"}
                {status?.refreshedAt &&
                  ` · ${new Date(status.refreshedAt).toLocaleTimeString()}`}
              </small>
            </div>
          </div>

          <div className="v2-magpie-head-actions">
            <button
              type="button"
              className="v2-pill-cta"
              disabled={!desktop || busy || scanning}
              onClick={() => void scanLocal()}
            >
              <Radar size={13.5} />
              <span>
                {scanning
                  ? label("扫描中…", "スキャン中…", "Scanning…")
                  : label("一键扫描本机", "ローカル自動検出", "Scan local")}
              </span>
            </button>
            <button
              type="button"
              className="v2-btn-ghost"
              disabled={!desktop || busy || scanning}
              onClick={() => void refresh()}
            >
              <RefreshCw size={13} />
              <span>{label("刷新", "更新", "Refresh")}</span>
            </button>
          </div>
        </div>

        {status?.error && (
          <div className="v2-magpie-alert" role="alert">
            <AlertTriangle size={13.5} />
            <span>{status.error}</span>
          </div>
        )}
        {status?.mediaError && (
          <p className="v2-field-hint" role="status">
            {status.mediaError}
          </p>
        )}

        {/* Discovered Local Instances */}
        {scanned && discovered.length > 0 && (
          <div className="v2-magpie-discovered">
            <span className="mono-label v2-magpie-sublabel">
              {label(
                `发现 ${discovered.length} 个本机 Magpie 网关`,
                `ローカル Magpie を ${discovered.length} 件検出`,
                `Found ${discovered.length} local Magpie gateway(s)`,
              )}
            </span>
            <div className="v2-magpie-disc-list">
              {discovered.map((item) => {
                const connectedHere =
                  item.isCurrent && status?.state === "connected";
                return (
                  <div
                    key={item.url}
                    className={`v2-magpie-disc-item ${connectedHere ? "is-connected" : ""}`}
                  >
                    <span className="v2-magpie-disc-icon" aria-hidden="true">
                      <Server size={14} />
                    </span>
                    <div className="v2-magpie-disc-meta">
                      <strong>{item.url}</strong>
                      <small>
                        {item.version ? `v${item.version}` : "Magpie"} ·{" "}
                        {item.source === "config"
                          ? label("本机配置", "ローカル設定", "Local config")
                          : item.source === "saved"
                            ? label("已保存地址", "保存済み", "Saved URL")
                            : label("端口扫描", "ポート検出", "Port scan")}
                        {item.needsKey
                          ? ` · ${label("需要密钥", "キー必要", "Key required")}`
                          : ""}
                      </small>
                    </div>
                    <button
                      type="button"
                      className={connectedHere ? "v2-btn-ghost" : "v2-btn-ink"}
                      disabled={!desktop || busy}
                      onClick={() => void connectDiscovered(item)}
                    >
                      {connectedHere ? (
                        <>
                          <Check size={12.5} />
                          <span>{label("已连接", "接続済み", "Connected")}</span>
                        </>
                      ) : item.needsKey ? (
                        <>
                          <KeyRound size={12.5} />
                          <span>{label("填入地址", "URL を入力", "Use URL")}</span>
                        </>
                      ) : (
                        <>
                          <Link2 size={12.5} />
                          <span>{label("一键连接", "接続", "Connect")}</span>
                        </>
                      )}
                    </button>
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </div>

      {/* Gateway Connection Form */}
      <div className="v2-form-card v2-magpie-form-card">
        <div className="v2-form-grid">
          <label className="v2-field">
            <span>
              Base URL <em className="v2-field-opt">留空自动检测</em>
            </span>
            <input
              className="v2-mono-input"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="自动检测本机网关"
              autoCapitalize="off"
              spellCheck={false}
            />
          </label>
          <label className="v2-field">
            <span>
              网关 Key{" "}
              <em className="v2-field-opt">
                {status?.hasKey ? "留空保留当前密钥" : "本机可留空"}
              </em>
            </span>
            <input
              className="v2-mono-input"
              type="password"
              value={key}
              disabled={clearKey}
              onChange={(e) => setKey(e.target.value)}
              placeholder={status?.hasKey ? "已保存 · 填写可替换" : "输入网关 Key"}
              autoComplete="new-password"
              spellCheck={false}
            />
          </label>
        </div>

        <div className="v2-magpie-form-footer">
          <div>
            {status?.hasKey && (
              <label className="v2-wardrobe-toggle v2-plugin-switch">
                <input
                  type="checkbox"
                  checked={clearKey}
                  onChange={(e) => setClearKey(e.target.checked)}
                />
                <span className="v2-switch-track" aria-hidden="true">
                  <span className="v2-switch-thumb" />
                </span>
                <span>清除已保存的 Key</span>
              </label>
            )}
          </div>
          <button
            type="button"
            className="v2-btn-ink"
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
        </div>
      </div>

      {active && (
        <div className="v2-model-status-strip">
          <span
            className={`v2-status-beacon ${available ? "is-on" : "is-warn"}`}
          />
          <span className="v2-magpie-active-line">
            {defaultLabel} · <strong>{active.name}</strong>
            {active.effort ? ` · ${active.effort}` : " · 默认推理强度"} ·{" "}
            {active.verified ? "已通过工具调用测试" : "尚未验证工具调用"}
            {!available && " · 当前不可用，请检测网关或重新选择模型"}
          </span>
        </div>
      )}

      {/* Model Catalog Card */}
      <div className="v2-form-card v2-magpie-catalog-card">
        <div className="v2-magpie-catalog-head">
          <div>
            <strong>模型目录</strong>
            <p className="v2-field-hint">
              路由组会由 Magpie 选择和回退后端；单一模型按目录配置路由。
            </p>
          </div>
          <span className="v2-magpie-count">
            {status?.state === "connected"
              ? `${status.models.length} 个模型`
              : "连接后可选择"}
          </span>
        </div>

        {status?.models.length ? (
          <>
            <div className="v2-magpie-search">
              <Search size={13.5} aria-hidden="true" />
              <input
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜索模型名称、ID 或提供方…"
                aria-label="搜索模型"
              />
            </div>

            <div
              className="v2-magpie-models"
              role="group"
              aria-label="Magpie 模型目录"
            >
              {filtered.map((model) => (
                <button
                  type="button"
                  key={model.id}
                  className={`v2-magpie-model ${chosen === model.id ? "is-selected" : ""}`}
                  disabled={
                    busy || modeSwitchBusy || status.state !== "connected"
                  }
                  onClick={() => choose(model)}
                >
                  <div className="v2-magpie-model-top">
                    <strong>{model.name}</strong>
                    {available && active?.modelId === model.id && (
                      <span className="v2-magpie-default-badge">
                        {defaultLabel}
                      </span>
                    )}
                  </div>
                  <small className="v2-magpie-model-id">{model.id}</small>
                  <small className="v2-magpie-model-meta">{details(model)}</small>
                </button>
              ))}
              {!filtered.length && (
                <p className="v2-field-hint v2-magpie-empty-hint">
                  没有匹配的模型。
                </p>
              )}
            </div>

            {selected && (
              <label className="v2-field">
                <span>
                  请求推理强度{" "}
                  <em className="v2-field-opt">当前选择：{selected.name}</em>
                </span>
                <select
                  value={effort}
                  disabled={
                    busy || modeSwitchBusy || status.state !== "connected"
                  }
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
              <p className="v2-field-hint">
                实际强度受 Claude Code 设置和 Magpie 路由规则影响。
              </p>
            )}
            {effort && !efforts.includes(effort) && (
              <p className="form-error">
                已保存的推理强度当前不可用，请重新选择。
              </p>
            )}

            <div className="v2-automation-actions">
              <button
                type="button"
                className="v2-pill-cta"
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
                    setNotice(defaultLabel + " · " + chosen);
                  })
                }
              >
                {label(
                  "设为新建对话默认模型",
                  "新規チャットの既定に設定",
                  "Set as default for new chats",
                )}
              </button>
              {active && (
                <button
                  type="button"
                  className="v2-btn-ghost"
                  disabled={!desktop || busy || modeSwitchBusy || !available}
                  onClick={() =>
                    void run(async () => {
                      const result = await bridge.testMagpieModel(active.id);
                      setModels(await bridge.listAgentModels());
                      setNotice(result);
                    })
                  }
                >
                  <RefreshCw size={13} />
                  <span>
                    {label(
                      "测试默认模型工具调用",
                      "既定モデルのツールをテスト",
                      "Test default model tools",
                    )}
                  </span>
                </button>
              )}
            </div>

            <CapabilityPanel model={selected} status={status} />
          </>
        ) : (
          <div className="v2-magpie-catalog-empty">
            <p className="v2-field-hint">
              {status?.state === "connected"
                ? "目录中暂时没有模型。"
                : "暂无可用目录，点击上方「一键扫描本机」或填写地址检测网关。"}
            </p>
          </div>
        )}
      </div>

      {modeSwitchBusy && (
        <p className="v2-field-hint">当前回合或模式切换结束后可更换模型。</p>
      )}
      {error && (
        <p className="form-error" role="alert">
          <AlertTriangle size={14} /> {error}
        </p>
      )}
      {notice && (
        <p className="v2-plugin-notice" role="status">
          <Check size={14} />
          <span>{notice}</span>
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
  native: "原生操作",
  speech: "语音操作",
  none: "无路线",
};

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
    if (!desktop || !model || !status) return;
    let cancelled = false;
    bridge
      .getMagpieModelCapabilities(model.id, status.connectionRevision)
      .then((next) => {
        if (!cancelled) setSnapshot(next);
      })
      .catch((e) => {
        if (!cancelled) setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [model, status]);

  if (!model) return null;
  const current = currentCapabilitySnapshot(
    snapshot,
    model.id,
    status?.connectionRevision,
  );
  const operations = current?.operations ?? [];
  const available = operations.filter((op) => op.available);
  return (
    <div className="v2-magpie-caps">
      <div className="v2-magpie-catalog-head">
        <strong>有效操作</strong>
        <span className="v2-magpie-count">
          {current ? `${available.length}/${operations.length} 可用` : "加载中…"}
        </span>
      </div>
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      {current?.mediaError && (
        <p className="v2-field-hint" role="status">
          {current.mediaError}
        </p>
      )}
      {operations.length === 0 ? (
        <p className="v2-field-hint">暂无可展示的操作。</p>
      ) : (
        <ul className="v2-magpie-op-list">
          {operations.map((op) => {
            const label = operationLabel(op.operationId);
            return (
              <li key={op.operationId}>
                <span className="v2-magpie-op-label">{label}</span>
                <span className="v2-magpie-op-route">
                  {routeLabels[op.route]}
                </span>
                <span className={`v2-magpie-op-status is-${op.status}`}>
                  {statusLabels[op.status]}
                </span>
                {op.reason && (
                  <small className="v2-magpie-op-reason">{op.reason}</small>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
