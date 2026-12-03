import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import {
  X,
  Plus,
  Trash2,
  Check,
  Server,
  Sun,
  Moon,
  Monitor,
  Sparkles,
  Download,
  Puzzle,
  Brain,
} from "lucide-react";
import { bridge, desktop } from "../bridge";
import { useChat } from "../state/chat";
import type { Provider, ProviderInput } from "../types";
import ModelBudget, { BudgetDefaultsPanel } from "./ModelBudget";
import AgentModelSettings from "./AgentModelSettings";
import ImportClaudeSettings from "./ImportClaudeSettings";
import PluginManager from "./PluginManager";
import BaiShouSettings from "./BaiShouSettings";

type SettingsView = "appearance" | "providers" | "agent" | "import" | "plugins" | "memory";

const blank = (): ProviderInput => ({
  name: "",
  baseUrl: "",
  apiKey: "",
  models: [{ name: "", modelId: "" }],
});
export default function Settings({
  open,
  onClose,
  initialView = "appearance",
}: {
  open: boolean;
  onClose: () => void;
  initialView?: SettingsView;
}) {
  const { providers, theme, setTheme, refresh } = useChat();
  const [view, setView] = useState<SettingsView>(initialView);
  const [input, setInput] = useState<ProviderInput>(blank);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const edit = (p?: Provider) => {
    setInput(
      p
        ? {
            id: p.id,
            name: p.name,
            baseUrl: p.baseUrl,
            models: p.models.map((m) => ({
              id: m.id,
              modelId: m.modelId,
              name: m.name,
            })),
          }
        : blank(),
    );
    setError("");
    setSaved(false);
    setConfirmDelete(false);
  };
  useEffect(() => {
    if (open) {
      setView(initialView);
      if (initialView === "providers") edit(providers[0]);
    }
  }, [open, initialView]);
  const update = (patch: Partial<ProviderInput>) => {
    setInput((v) => ({ ...v, ...patch }));
    setSaved(false);
  };
  const save = async () => {
    setError("");
    setSaving(true);
    try {
      if (!desktop) throw new Error("请在桌面应用中保存服务商配置。");
      const provider = await bridge.saveProvider(input);
      await refresh();
      edit(provider);
      setSaved(true);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };
  return (
    <Dialog.Root
      open={open}
      onOpenChange={(v) => {
        if (!v) {
          setInput(blank());
          setView("appearance");
          onClose();
        }
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content
          className="settings-dialog"
          onOpenAutoFocus={() => {
            if (view === "providers" && providers[0] && !input.id)
              edit(providers[0]);
          }}
        >
          <header className="settings-header">
            <div>
              <Dialog.Title>设置</Dialog.Title>
              <Dialog.Description>
                管理模型、扩展与个人偏好。
              </Dialog.Description>
            </div>
            <Dialog.Close className="icon-button" aria-label="关闭设置">
              <X size={19} />
            </Dialog.Close>
          </header>
          <div className="settings-content">
            <aside className="settings-nav" aria-label="设置分类">
              <button
                className={`provider-item ${view === "appearance" ? "selected" : ""}`}
                aria-current={view === "appearance" ? "page" : undefined}
                onClick={() => setView("appearance")}
              >
                <Sun size={15} />
                <span>外观</span>
              </button>
              <button
                className={"provider-item" + (view === "memory" ? " selected" : "")}
                aria-current={view === "memory" ? "page" : undefined}
                onClick={() => setView("memory")}
              >
                <Brain size={15} />
                <span>记忆</span>
              </button>
              <div className="section-label nav-separator">Agent</div>
              <button
                className={`provider-item ${view === "agent" ? "selected" : ""}`}
                onClick={() => setView("agent")}
              >
                <Sparkles size={15} />
                <span>全局模型</span>
              </button>
              <button
                className={`provider-item ${view === "import" ? "selected" : ""}`}
                onClick={() => setView("import")}
              >
                <Download size={15} />
                <span>导入 Claude Code</span>
              </button>
              <div className="section-label nav-separator">扩展</div>
              <button
                className={`provider-item ${view === "plugins" ? "selected" : ""}`}
                onClick={() => setView("plugins")}
              >
                <Puzzle size={15} />
                <span>插件</span>
              </button>
              <div className="section-label nav-separator">服务商</div>
              {providers.map((p) => (
                <button
                  key={p.id}
                  className={`provider-item ${
                    view === "providers" && input.id === p.id ? "selected" : ""
                  }`}
                  onClick={() => {
                    setView("providers");
                    edit(p);
                  }}
                >
                  <Server size={15} />
                  <span>{p.name}</span>
                </button>
              ))}
              <button
                className="provider-item add-provider"
                onClick={() => {
                  setView("providers");
                  edit();
                }}
              >
                <Plus size={15} />
                添加服务商
              </button>
            </aside>
            {view === "appearance" && (
              <section className="appearance-page">
                <h3>让这里更像你的空间</h3>
                <p className="appearance-description">
                  选择舒服的颜色，照顾每一次阅读。
                </p>
                <h4>主题</h4>
                <p className="field-hint">跟随你的习惯，也照顾夜晚的眼睛。</p>
                <div className="theme-options">
                  {(
                    [
                      ["light", Sun, "浅色"],
                      ["dark", Moon, "深色"],
                      ["system", Monitor, "跟随系统"],
                    ] as const
                  ).map(([value, Icon, label]) => (
                    <button
                      key={value}
                      className={`theme-choice ${value}`}
                      aria-pressed={theme === value}
                      onClick={() => setTheme(value)}
                    >
                      <span className="theme-preview" aria-hidden="true">
                        <i />
                        <i />
                        <i />
                      </span>
                      <span>
                        <Icon size={14} />
                        {label}
                      </span>
                    </button>
                  ))}
                </div>
              </section>
            )}
            {view === "plugins" && <PluginManager />}
            {view === "providers" && (
              <form
                className="provider-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  void save();
                }}
              >
                <div className="form-heading">
                  <h3>{input.id ? "连接配置" : "添加服务商"}</h3>
                  <span>OpenAI 兼容接口</span>
                </div>
                <label>
                  服务商名称
                  <input
                    value={input.name}
                    onChange={(e) => update({ name: e.target.value })}
                    placeholder="例如：我的 API 服务"
                    required
                    maxLength={80}
                  />
                </label>
                <label>
                  API Base URL
                  <input
                    type="url"
                    value={input.baseUrl}
                    onChange={(e) => update({ baseUrl: e.target.value })}
                    placeholder="https://api.example.com/v1"
                    autoCapitalize="off"
                    spellCheck={false}
                    required
                  />
                </label>
                <p className="field-hint">
                  请求地址：
                  {input.baseUrl.trim()
                    ? input.baseUrl
                        .trim()
                        .replace(/\/+$/, "")
                        .replace(/\/chat\/completions$/, "") +
                      "/chat/completions"
                    : "填写后自动生成"}
                </p>
                <label>
                  API Key{" "}
                  <span className="optional">
                    {input.id ? "留空保留已保存的密钥" : "本机服务可留空"}
                  </span>
                  <input
                    type="password"
                    value={input.apiKey ?? ""}
                    onChange={(e) =>
                      update({ apiKey: e.target.value || undefined })
                    }
                    placeholder={
                      input.id &&
                      providers.find((p) => p.id === input.id)?.hasKey
                        ? "已安全保存 · 填写可替换"
                        : "输入 API Key"
                    }
                    autoComplete="new-password"
                    spellCheck={false}
                  />
                </label>
                <div className="models-heading">
                  <label>模型</label>
                  <button
                    type="button"
                    className="text-button"
                    onClick={() =>
                      update({
                        models: [...input.models, { modelId: "", name: "" }],
                      })
                    }
                  >
                    <Plus size={14} />
                    添加模型
                  </button>
                </div>
                <div className="model-inputs">
                  {input.models.map((m, i) => (
                    <div className="model-input-row" key={i}>
                      <input
                        aria-label={`模型 ${i + 1} ID`}
                        value={m.modelId}
                        placeholder="模型 ID"
                        required
                        onChange={(e) =>
                          update({
                            models: input.models.map((v, j) =>
                              j === i ? { ...v, modelId: e.target.value } : v,
                            ),
                          })
                        }
                      />
                      <input
                        aria-label={`模型 ${i + 1} 显示名称`}
                        value={m.name}
                        placeholder="显示名称（可选）"
                        onChange={(e) =>
                          update({
                            models: input.models.map((v, j) =>
                              j === i ? { ...v, name: e.target.value } : v,
                            ),
                          })
                        }
                      />
                      <button
                        type="button"
                        className="icon-button"
                        aria-label={`移除模型 ${i + 1}`}
                        disabled={input.models.length === 1}
                        onClick={() =>
                          update({
                            models: input.models.filter((_, j) => j !== i),
                          })
                        }
                      >
                        <X size={15} />
                      </button>
                    </div>
                  ))}
                </div>
                <p className="privacy-note">
                  密钥由 Windows
                  加密保存，仅在发送请求时使用。网络默认跟随系统代理，本机服务直连。
                </p>
                {input.models
                  .filter((m) => m.id)
                  .map((m) => (
                    <ModelBudget
                      key={m.id}
                      model={m.id!}
                      name={m.name || m.modelId}
                    />
                  ))}
                <BudgetDefaultsPanel />
                {error && (
                  <p className="form-error" role="alert">
                    {error}
                  </p>
                )}
                <footer className="form-footer">
                  {input.id && (
                    <button
                      type="button"
                      className="text-button danger"
                      disabled={saving}
                      onClick={async () => {
                        if (!confirmDelete) {
                          setConfirmDelete(true);
                          return;
                        }
                        try {
                          await bridge.deleteProvider(input.id!);
                          await refresh();
                          edit();
                        } catch (e) {
                          setError(String(e));
                        }
                      }}
                    >
                      <Trash2 size={14} />
                      {confirmDelete
                        ? "确认删除（保留聊天记录）"
                        : "删除服务商"}
                    </button>
                  )}
                  <button className="primary-button" disabled={saving}>
                    {saved ? (
                      <>
                        <Check size={15} />
                        已保存
                      </>
                    ) : saving ? (
                      "保存中…"
                    ) : (
                      "保存配置"
                    )}
                  </button>
                </footer>
              </form>
            )}
            {view === "memory" && <BaiShouSettings />}
            {view === "agent" && <AgentModelSettings />}
            {view === "import" && <ImportClaudeSettings />}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
