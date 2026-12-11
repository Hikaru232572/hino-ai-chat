import { useEffect, useState } from "react";
import { Check, Plus, RefreshCw, Star, Trash2, Zap } from "lucide-react";
import { bridge, desktop } from "../bridge";
import { useChat } from "../state/chat";
import type { AgentModel, AgentModelInput, AgentProvider } from "../types";
import MagpieSettings from "./MagpieSettings";

const providers: {
  value: AgentProvider;
  label: string;
  placeholder: string;
  hint: string;
}[] = [
  {
    value: "claude",
    label: "Claude 官方",
    placeholder: "https://api.anthropic.com（留空使用官方默认）",
    hint: "Base URL 留空时使用 Claude 官方端点。",
  },
  {
    value: "deepseek",
    label: "DeepSeek",
    placeholder: "https://api.deepseek.com/anthropic",
    hint: "使用 DeepSeek 的 Anthropic 兼容端点。",
  },
  {
    value: "ollama",
    label: "Ollama / 本地",
    placeholder: "http://127.0.0.1:11434",
    hint: "本机端点允许不填 API Key。",
  },
  {
    value: "custom",
    label: "其他兼容端点（MiniMax / GLM / 网关）",
    placeholder: "https://example.com/anthropic",
    hint: "填写 Anthropic Messages 兼容的 Base URL。",
  },
];

const blank = (): AgentModelInput => ({
  name: "",
  provider: "claude",
  baseUrl: "",
  modelId: "",
});

export default function AgentModelSettings() {
  const [section, setSection] = useState<"api" | "magpie">("api");
  return (
    <section className="v2-settings-pane">
      <div className="v2-pane-header">
        <span className="mono-label v2-pane-tag">MODELS & GATEWAYS</span>
        <h3 className="prompt-serif v2-pane-title">模型与网关通道</h3>
        <p className="v2-pane-sub">
          直连第三方 API 与 Magpie 反代通道并列管理，密钥经由 Windows DPAPI 本地加密保存。
        </p>
      </div>

      <div className="v2-segmented" role="group" aria-label="模型来源">
        <button
          type="button"
          className={`v2-seg-btn ${section === "api" ? "is-active" : ""}`}
          aria-pressed={section === "api"}
          onClick={() => setSection("api")}
        >
          直连 API 模型
        </button>
        <button
          type="button"
          className={`v2-seg-btn ${section === "magpie" ? "is-active" : ""}`}
          aria-pressed={section === "magpie"}
          onClick={() => setSection("magpie")}
        >
          Magpie 网关
        </button>
      </div>

      <div hidden={section !== "api"}>
        <AgentApiSettings />
      </div>
      <div hidden={section !== "magpie"}>
        <MagpieSettings />
      </div>
    </section>
  );
}

function AgentApiSettings() {
  const [models, setModels] = useState<AgentModel[]>([]);
  const modeSwitchBusy = useChat((s) => !!s.active || s.permissionModeBusy);
  const [input, setInput] = useState<AgentModelInput>(blank);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);

  const load = async (select?: string) => {
    const list = (await bridge.listAgentModels()).filter(
      (model) => model.provider !== "magpie",
    );
    setModels(list);
    const target = select
      ? list.find((model) => model.id === select)
      : (list.find((model) => model.active) ?? list[0]);
    if (target) {
      setInput({
        id: target.id,
        name: target.name,
        provider: target.provider as AgentProvider,
        baseUrl: target.baseUrl,
        modelId: target.modelId,
      });
    } else {
      setInput(blank());
    }
  };

  useEffect(() => {
    if (!desktop) return;
    void load().catch((e) => setError(String(e)));
  }, []);

  const update = (patch: Partial<AgentModelInput>) => {
    setInput((value) => ({ ...value, ...patch }));
    setNotice("");
    setConfirmDelete(false);
  };

  const select = (model: AgentModel) => {
    setInput({
      id: model.id,
      name: model.name,
      provider: model.provider as AgentProvider,
      baseUrl: model.baseUrl,
      modelId: model.modelId,
    });
    setError("");
    setNotice("");
    setConfirmDelete(false);
  };

  const save = async () => {
    setError("");
    setNotice("");
    setBusy(true);
    try {
      if (!desktop) throw new Error("请在桌面应用中配置 Agent 模型。");
      const saved = await bridge.saveAgentModel(input);
      await load(saved.id);
      setNotice(`已保存「${saved.name}」。`);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const current = models.find((model) => model.id === input.id);
  const providerMeta = providers.find((p) => p.value === input.provider);

  return (
    <form
      className="v2-model-form"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <div className="v2-model-chips">
        {models.map((model) => (
          <button
            key={model.id}
            type="button"
            className={`v2-model-chip ${input.id === model.id ? "is-selected" : ""}`}
            onClick={() => select(model)}
          >
            {model.active && (
              <Star size={11.5} className="v2-chip-star" aria-label="当前模型" />
            )}
            <span>{model.name}</span>
            {model.verified ? (
              <Check size={11.5} className="v2-chip-ok" aria-label="已验证" />
            ) : (
              <em className="v2-chip-unverified">未验证</em>
            )}
          </button>
        ))}
        <button
          type="button"
          className="v2-model-chip v2-chip-add"
          onClick={() => {
            setInput(blank());
            setNotice("");
            setConfirmDelete(false);
          }}
        >
          <Plus size={12.5} />
          <span>新增模型</span>
        </button>
      </div>

      <div className="v2-form-card">
        <div className="v2-form-grid">
          <label className="v2-field">
            <span>显示名称</span>
            <input
              value={input.name}
              onChange={(e) => update({ name: e.target.value })}
              placeholder="例如：DeepSeek / MiniMax"
              required
              maxLength={80}
            />
          </label>
          <label className="v2-field">
            <span>接口类型</span>
            <select
              value={input.provider}
              onChange={(e) =>
                update({ provider: e.target.value as AgentProvider })
              }
            >
              {providers.map((provider) => (
                <option key={provider.value} value={provider.value}>
                  {provider.label}
                </option>
              ))}
            </select>
          </label>
        </div>

        <label className="v2-field">
          <span>
            Base URL{" "}
            {input.provider === "claude" && (
              <em className="v2-field-opt">官方端点可留空</em>
            )}
          </span>
          <input
            className="v2-mono-input"
            value={input.baseUrl}
            onChange={(e) => update({ baseUrl: e.target.value })}
            placeholder={providerMeta?.placeholder}
            autoCapitalize="off"
            spellCheck={false}
            required={input.provider !== "claude"}
          />
          <small className="v2-field-hint">
            {providerMeta?.hint} 填写到 `/v1/messages` 之前，不含接口路径。
          </small>
        </label>

        <div className="v2-form-grid">
          <label className="v2-field">
            <span>模型 ID</span>
            <input
              className="v2-mono-input"
              value={input.modelId}
              onChange={(e) => update({ modelId: e.target.value })}
              placeholder="例如：deepseek-chat"
              autoCapitalize="off"
              spellCheck={false}
              required
            />
          </label>
          <label className="v2-field">
            <span>
              API Key{" "}
              <em className="v2-field-opt">
                {input.id && current?.hasKey
                  ? "留空保留现有密钥"
                  : "本机端点可留空"}
              </em>
            </span>
            <input
              type="password"
              value={input.apiKey ?? ""}
              onChange={(e) =>
                update({ apiKey: e.target.value || undefined })
              }
              placeholder={
                input.id && current?.hasKey
                  ? "已加密保存 · 填写可替换"
                  : "输入 API Key"
              }
              autoComplete="new-password"
              spellCheck={false}
            />
          </label>
        </div>

        {current && (
          <div className="v2-model-status-strip">
            <span
              className={`v2-status-beacon ${current.active ? "is-on" : ""}`}
            />
            <span>
              {current.active ? "当前默认模型" : "尚未设为默认"} ·{" "}
              {current.verified
                ? "已通过真实工具调用验证"
                : "尚未验证，可点击「测试连接」"}
            </span>
          </div>
        )}

        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        {notice && (
          <p className="v2-notice-ok" role="status">
            {notice}
          </p>
        )}

        <footer className="v2-form-footer">
          <div className="v2-form-footer-left">
            {input.id && current?.agentCompatible && !current.active && (
              <button
                type="button"
                className="v2-btn-ghost"
                disabled={busy || modeSwitchBusy}
                onClick={async () => {
                  setError("");
                  setNotice("");
                  try {
                    await bridge.activateAgentModel(input.id!);
                    await load(input.id);
                    setNotice("已设为当前模型，下一回合生效。");
                  } catch (e) {
                    setError(String(e));
                  }
                }}
              >
                <Zap size={13} />
                <span>设为当前</span>
              </button>
            )}
            {input.id && current?.agentCompatible && (
              <button
                type="button"
                className="v2-btn-ghost"
                disabled={busy}
                onClick={async () => {
                  setError("");
                  setNotice("");
                  setBusy(true);
                  try {
                    setNotice(await bridge.testAgentModel(input.id!));
                    await load(input.id);
                  } catch (e) {
                    setError(String(e));
                  } finally {
                    setBusy(false);
                  }
                }}
              >
                <RefreshCw size={13} />
                <span>测试连接</span>
              </button>
            )}
            {input.id && (
              <button
                type="button"
                className="v2-btn-danger"
                disabled={busy}
                onClick={async () => {
                  if (!confirmDelete) {
                    setConfirmDelete(true);
                    return;
                  }
                  setError("");
                  try {
                    await bridge.deleteAgentModel(input.id!);
                    await load();
                    setConfirmDelete(false);
                  } catch (e) {
                    setError(String(e));
                  }
                }}
              >
                <Trash2 size={13} />
                <span>{confirmDelete ? "确认删除" : "删除"}</span>
              </button>
            )}
          </div>
          <button type="submit" className="v2-pill-cta" disabled={busy}>
            {busy ? "处理中…" : "保存模型"}
          </button>
        </footer>
      </div>
    </form>
  );
}
