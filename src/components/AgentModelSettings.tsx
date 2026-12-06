import { useEffect, useState } from "react";
import { Check, Plus, RefreshCw, Star, Trash2, Zap } from "lucide-react";
import { bridge, desktop } from "../bridge";
import type { AgentModel, AgentModelInput, AgentProvider } from "../types";
import { useChat } from "../state/chat";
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
    label: "其他兼容端点",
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
  return <div className="provider-form">
    <div className="form-heading"><h3>全局 Agent 模型</h3><span>所有对话共享</span></div>
    <div className="agent-model-list" role="group" aria-label="模型来源">
      <button type="button" className={`agent-model-chip ${section === "api" ? "selected" : ""}`} aria-pressed={section === "api"} onClick={() => setSection("api")}>API 模型</button>
      <button type="button" className={`agent-model-chip ${section === "magpie" ? "selected" : ""}`} aria-pressed={section === "magpie"} onClick={() => setSection("magpie")}>Magpie</button>
    </div>
    <div hidden={section !== "api"}><AgentApiSettings /></div>
    <div hidden={section !== "magpie"}><MagpieSettings /></div>
  </div>;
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
    const list = (await bridge.listAgentModels()).filter((model) => model.provider !== "magpie");
    setModels(list);
    const target = select
      ? list.find((model) => model.id === select)
      : list.find((model) => model.active) ?? list[0];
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

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      {models.length > 0 && (
        <div className="agent-model-list">
          {models.map((model) => (
            <button
              key={model.id}
              type="button"
              className={`agent-model-chip ${input.id === model.id ? "selected" : ""}`}
              onClick={() => select(model)}
            >
              {model.active && <Star size={12} aria-label="当前模型" />}
              <span>{model.name}</span>
              {model.verified ? (
                <Check size={12} aria-label="已验证" />
              ) : (
                <span className="unverified">未验证</span>
              )}
            </button>
          ))}
          <button
            type="button"
            className="text-button"
            onClick={() => {
              setInput(blank());
              setNotice("");
              setConfirmDelete(false);
            }}
          >
            <Plus size={13} />
            添加
          </button>
        </div>
      )}
      <label>
        模型名称
        <input
          value={input.name}
          onChange={(e) => update({ name: e.target.value })}
          placeholder="例如：DeepSeek Chat"
          required
          maxLength={80}
        />
      </label>
      <label>
        提供方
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
      <label>
        Base URL{" "}
        {input.provider === "claude" && (
          <span className="optional">官方端点可留空</span>
        )}
        <input
          value={input.baseUrl}
          onChange={(e) => update({ baseUrl: e.target.value })}
          placeholder={
            providers.find((provider) => provider.value === input.provider)
              ?.placeholder
          }
          autoCapitalize="off"
          spellCheck={false}
          required={input.provider !== "claude"}
        />
      </label>
      <p className="field-hint">
        {
          providers.find((provider) => provider.value === input.provider)
            ?.hint
        }{" "}
        填写到 `/v1/messages` 之前，不要包含接口路径。
      </p>
      <label>
        模型 ID
        <input
          value={input.modelId}
          onChange={(e) => update({ modelId: e.target.value })}
          placeholder="例如：deepseek-chat"
          autoCapitalize="off"
          spellCheck={false}
          required
        />
      </label>
      <label>
        API Key{" "}
        <span className="optional">
          {input.id && current?.hasKey
            ? "留空保留已保存的密钥"
            : "本机端点可留空"}
        </span>
        <input
          type="password"
          value={input.apiKey ?? ""}
          onChange={(e) =>
            update({ apiKey: e.target.value || undefined })
          }
          placeholder={
            input.id && current?.hasKey ? "已安全保存 · 填写可替换" : "输入 API Key"
          }
          autoComplete="new-password"
          spellCheck={false}
        />
      </label>
      {current && (
        <p className="field-hint">
          {current.active ? "当前所有对话使用此模型。" : "此模型尚未设为当前。"}
          {current.verified
            ? " 已通过一次真实工具调用验证。"
            : " 尚未通过工具调用验证，可点击“测试连接”。"}
        </p>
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
      <footer className="form-footer agent-model-actions">
        <div>
          {input.id && current?.agentCompatible && !current.active && (
            <button
              type="button"
              className="text-button"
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
              <Zap size={14} />
              设为当前
            </button>
          )}
          {input.id && current?.agentCompatible && (
            <button
              type="button"
              className="text-button"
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
              <RefreshCw size={14} />
              测试连接
            </button>
          )}
          {input.id && (
            <button
              type="button"
              className="text-button danger"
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
              <Trash2 size={14} />
              {confirmDelete ? "确认删除" : "删除模型"}
            </button>
          )}
        </div>
        <button className="primary-button" disabled={busy}>
          {busy ? "处理中…" : "保存模型"}
        </button>
      </footer>
    </form>
  );
}
