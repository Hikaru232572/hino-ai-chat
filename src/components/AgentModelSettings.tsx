import { useEffect, useState } from "react";
import { Check, Plus, RefreshCw, Star, Trash2, Zap } from "lucide-react";
import { bridge, desktop } from "../bridge";
import { useLocale } from "../state/locale";
import type {
  AgentModel,
  AgentModelInput,
  AgentProvider,
  EndpointTier,
} from "../types";
import MagpieSettings from "./MagpieSettings";
import { t } from "../i18n/messages";

function useLabels() {
  const locale = useLocale((s) => s.locale);
  return (zh: string, ja: string, en: string) =>
    locale === "ja" ? ja : locale === "en" ? en : zh;
}
const blank = (): AgentModelInput => ({
  name: "",
  provider: "claude",
  baseUrl: "",
  modelId: "",
  endpointTier: "anthropic_official",
  authMode: "x-api-key",
});
function draft(m: AgentModel): AgentModelInput {
  const {
    id,
    name,
    baseUrl,
    modelId,
    endpointTier,
    authMode,
    aliases,
    capabilities,
  } = m;
  return {
    id,
    name,
    baseUrl,
    modelId,
    endpointTier,
    authMode,
    aliases,
    capabilities,
    provider: m.provider as AgentProvider,
  };
}
export default function AgentModelSettings() {
  const l = useLabels();
  const locale = useLocale((s) => s.locale);
  const [section, setSection] = useState("api");
  const [coreModels, setCoreModels] = useState<AgentModel[]>([]);
  const [coreModel, setCoreModel] = useState<string | null>(null);
  const [coreBusy, setCoreBusy] = useState(false);
  const [coreReady, setCoreReady] = useState(false);
  const [coreError, setCoreError] = useState("");
  useEffect(() => {
    if (!desktop) return;
    let live = true;
    void Promise.all([bridge.listAgentModels(), bridge.getHinoCoreModel()])
      .then(([models, selected]) => {
        if (!live) return;
        setCoreModels(models);
        setCoreModel(selected);
        setCoreReady(true);
      })
      .catch((error) => { if (live) setCoreError(String(error)); });
    return () => { live = false; };
  }, [section]);
  const saveCore = async (id: string) => {
    setCoreBusy(true);
    setCoreError("");
    try {
      setCoreModel(await bridge.setHinoCoreModel(id || null));
    } catch (error) {
      setCoreError(String(error));
    } finally {
      setCoreBusy(false);
    }
  };
  return (
    <section className="v2-settings-pane">
      <div className="v2-pane-header">
        <span className="mono-label v2-pane-tag">MODELS & GATEWAYS</span>
        <h3 className="prompt-serif v2-pane-title">
          {l("模型与网关通道", "モデルとゲートウェイ", "Models and gateways")}
        </h3>
        <p className="v2-pane-sub">
          {l(
            "直连 API 与 Magpie 并列管理，密钥由 Windows DPAPI 在本机加密保存。",
            "API と Magpie を管理します。キーは Windows DPAPI で暗号化して保存します。",
            "Manage API and Magpie connections. Windows DPAPI encrypts keys on this device.",
          )}
        </p>
      </div>
      <div className="v2-form-card v2-core-model-card">
        <div className="v2-core-model-row">
          <div className="v2-core-model-copy">
            <strong>{t(locale, "core.model")}</strong>
            <small>
              {l(
                "用于 Hino 个人空间日常对话，可与下方 Agent 执行模型解耦。",
                "Hino の個人チャットで使用するモデルです。",
                "Model used for Hino personal chat, independent from agent tasks.",
              )}
            </small>
          </div>
          <label className="v2-field v2-core-model-select">
            <select
              aria-label={t(locale, "core.model")}
              value={coreModel ?? ""}
              disabled={!coreReady || coreBusy}
              onChange={(event) => void saveCore(event.currentTarget.value)}
            >
              <option value="">{t(locale, "core.modelDefault")}</option>
              {coreModel &&
                !coreModels.some((model) => model.id === coreModel) && (
                  <option value={coreModel} disabled>
                    {t(locale, "core.modelUnavailable")}
                  </option>
                )}
              {coreModels.map((model) => (
                <option key={model.id} value={model.id}>
                  {model.name}
                </option>
              ))}
            </select>
          </label>
        </div>
        {coreError && (
          <p role="alert" className="form-error">
            {coreError}
          </p>
        )}
      </div>
      <div
        className="v2-segmented"
        role="group"
        aria-label={l("模型来源", "モデルの提供元", "Model source")}
      >
        {["api", "magpie"].map((key) => (
          <button
            key={key}
            type="button"
            className={"v2-seg-btn " + (section === key ? "is-active" : "")}
            aria-pressed={section === key}
            onClick={() => setSection(key)}
          >
            {key === "api"
              ? l("直连 API 模型", "API 接続", "Direct API")
              : "Magpie"}
          </button>
        ))}
      </div>
      <div hidden={section !== "api"}>
        <AgentApiSettings onModels={setCoreModels} />
      </div>
      <div hidden={section !== "magpie"}>
        <MagpieSettings />
      </div>
    </section>
  );
}

function AgentApiSettings({ onModels }: { onModels: (models: AgentModel[]) => void }) {
  const l = useLabels();
  const [models, setModels] = useState<AgentModel[]>([]);
  const [input, setInput] = useState(blank);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [vision, setVision] = useState(false);
  const [dirty, setDirty] = useState(false);
  const groups: Record<EndpointTier, string> = {
    anthropic_official: l(
      "官方 Anthropic 兼容端点",
      "公式 Anthropic 互換",
      "Official Anthropic-compatible",
    ),
    custom_gateway: l(
      "条件兼容 · 自定义网关",
      "条件付き互換・ゲートウェイ",
      "Conditional support · Gateways",
    ),
    openai_experimental: l(
      "实验性 · 协议转译",
      "実験的・プロトコル変換",
      "Experimental · Protocol translation",
    ),
  };
  const presets: [AgentProvider, EndpointTier, string, string][] = [
    [
      "claude",
      "anthropic_official",
      l("Claude 官方", "Claude 公式", "Claude official"),
      "",
    ],
    [
      "deepseek",
      "anthropic_official",
      "DeepSeek (Anthropic)",
      "https://api.deepseek.com/anthropic",
    ],
    [
      "minimax",
      "anthropic_official",
      "MiniMax (Anthropic)",
      "https://api.minimax.io/anthropic",
    ],
    [
      "glm",
      "anthropic_official",
      l("智谱 GLM", "GLM", "GLM") + " (Anthropic)",
      "https://open.bigmodel.cn/api/anthropic",
    ],
    [
      "kimi",
      "anthropic_official",
      "Kimi Code (Anthropic)",
      "https://api.kimi.com/coding",
    ],
    ["openrouter", "custom_gateway", "OpenRouter", "https://openrouter.ai/api"],
    [
      "custom",
      "custom_gateway",
      l("自定义 Anthropic 网关", "カスタム Anthropic", "Custom Anthropic") +
        " (NewAPI / OneAPI)",
      "",
    ],
    [
      "ollama",
      "custom_gateway",
      l("本地 Ollama", "ローカル Ollama", "Local Ollama"),
      "http://127.0.0.1:11434",
    ],
    [
      "custom",
      "openai_experimental",
      "OpenAI · " + groups.openai_experimental,
      "",
    ],
    [
      "kimi",
      "openai_experimental",
      "Kimi (OpenAI) · " + groups.openai_experimental,
      "https://api.moonshot.cn/v1",
    ],
  ];
  const experimental = input.endpointTier === "openai_experimental";
  const preset = presets.findIndex(
    ([provider, tier]) =>
      provider === input.provider &&
      (tier === "openai_experimental") === experimental,
  );
  const current = models.find((m) => m.id === input.id);
  const report = dirty ? null : current?.latestVerification;
  const changedEndpoint = current?.hasKey && current.baseUrl !== input.baseUrl;
  const locale = useLocale((s) => s.locale);
  const select = (m?: AgentModel) => {
    setInput(m ? draft(m) : blank());
    setDirty(false);
    setVision(false);
    setConfirmDelete(false);
    setError("");
    setNotice("");
  };
  const load = async (id?: string) => {
    const all = await bridge.listAgentModels();
    onModels(all);
    const list = all.filter((m) => m.provider !== "magpie");
    setModels(list);
    select(
      list.find((m) => m.id === id) ?? list.find((m) => m.active) ?? list[0],
    );
  };
  useEffect(() => {
    if (desktop) void load().catch((e) => setError(String(e)));
  }, []);
  const update = (patch: Partial<AgentModelInput>) => {
    setInput((v) => ({ ...v, ...patch }));
    setDirty(true);
    setConfirmDelete(false);
    setNotice("");
    setError("");
  };
  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      if (!desktop)
        throw new Error(
          l(
            "请在桌面应用中配置模型。",
            "デスクトップアプリで設定してください。",
            "Open the desktop app to configure models.",
          ),
        );
      await action();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const save = (verify: boolean) =>
    run(async () => {
      if (changedEndpoint && !input.apiKey) {
        throw new Error(
          l(
            "更改端点后请重新输入密钥，或新建免密模型。",
            "接続先を変更した場合はキーを再入力するか、キー不要のモデルを新規作成してください。",
            "Re-enter the key for the new endpoint or create a new keyless model.",
          ),
        );
      }
      const saved =
        dirty || !current ? await bridge.saveAgentModel(input) : current;
      const probeVision = vision;
      setInput(draft(saved));
      setDirty(false);
      await load(saved.id);
      if (verify) {
        const result = await bridge.verifyAgentModelMatrix(
          saved.id,
          probeVision,
        );
        await load(saved.id);
        if (result.overallStatus !== "verified")
          setError(
            l(
              "基础验证未通过",
              "基本検証に失敗しました",
              "Core checks failed",
            ) +
              " · " +
              result.checks
                .slice(0, 3)
                .filter((c) => c.status !== "verified")
                .map((c) => labels[c.key])
                .join(" / "),
          );
      } else
        setNotice(l("已保存", "保存しました", "Saved") + " · " + saved.name);
    });
  const labels = {
    text_stream: l("流式对话", "ストリーム", "Streaming"),
    tool_use: l("工具调用", "ツール呼び出し", "Tool call"),
    tool_result: l("工具回传", "ツール結果", "Tool result"),
    thinking: l("思考块", "思考ブロック", "Thinking"),
    vision_input: l("视觉输入", "画像入力", "Vision"),
    image_gen: l("图像生成", "画像生成", "Image generation"),
    verified: l("已验证", "検証済み", "Verified"),
    unsupported: l("不支持", "非対応", "Unsupported"),
    untested: l("未测试", "未テスト", "Untested"),
    failed: l("失败", "失敗", "Failed"),
    declared: l("已声明", "申告済み", "Declared"),
  };
  const declarations = {
    vision_input: input.capabilities?.vision,
    thinking: input.capabilities?.thinking,
    image_gen: input.capabilities?.imageGen,
  };
  const declaredWithoutCheck = (
    ["vision_input", "image_gen", "thinking"] as const
  ).filter(
    (key) =>
      declarations[key] && !report?.checks.some((check) => check.key === key),
  );
  const defaultName = l(
    "新对话默认模型",
    "新規チャットの既定",
    "Default for new chats",
  );
  return (
    <form
      className="v2-model-form"
      onSubmit={(e) => {
        e.preventDefault();
        void save(
          (e.nativeEvent as SubmitEvent).submitter?.getAttribute("value") ===
            "verify",
        );
      }}
    >
      <div className="v2-model-chips">
        {models.map((m) => (
          <button
            key={m.id}
            disabled={busy}
            type="button"
            className={
              "v2-model-chip " + (input.id === m.id ? "is-selected" : "")
            }
            onClick={() => select(m)}
          >
            {m.active && (
              <Star
                size={12}
                className="v2-chip-star"
                aria-label={defaultName}
              />
            )}
            <span>{m.name}</span>
            {m.verified ? (
              <Check
                size={12}
                className="v2-chip-ok"
                aria-label={labels.verified}
              />
            ) : (
              <em className="v2-chip-unverified">
                {l("未验证", "未検証", "Unverified")}
              </em>
            )}
          </button>
        ))}
        <button
          type="button"
          disabled={busy}
          className="v2-model-chip v2-chip-add"
          onClick={() => select()}
        >
          <Plus size={13} />
          {l("新增模型", "モデルを追加", "Add model")}
        </button>
      </div>
      <fieldset className="v2-form-card v2-model-profile" disabled={busy}>
        <div className="v2-form-grid">
          <label className="v2-field">
            <span>{l("显示名称", "表示名", "Display name")}</span>
            <input
              required
              maxLength={80}
              value={input.name}
              onChange={(e) => update({ name: e.target.value })}
              placeholder="DeepSeek / MiniMax"
            />
          </label>
          <label className="v2-field">
            <span>{l("接口预设", "接続プリセット", "Endpoint preset")}</span>
            <select
              value={preset}
              onChange={(e) => {
                const [provider, endpointTier, , baseUrl] =
                  presets[Number(e.target.value)];
                update({
                  provider,
                  endpointTier,
                  baseUrl,
                  authMode:
                    provider === "openrouter" ||
                    endpointTier === "openai_experimental"
                      ? "bearer"
                      : "x-api-key",
                  apiKey: undefined,
                });
              }}
            >
              {Object.entries(groups).map(([tier, title]) => (
                <optgroup key={tier} label={title}>
                  {presets.map(
                    ([, t, label], i) =>
                      t === tier && (
                        <option key={i} value={i}>
                          {label}
                        </option>
                      ),
                  )}
                </optgroup>
              ))}
            </select>
          </label>
        </div>
        <label className="v2-field">
          <span>
            Base URL{" "}
            {input.provider === "claude" && (
              <em className="v2-field-opt">
                {l("官方端点可留空", "公式は省略可", "Optional for Claude")}
              </em>
            )}
          </span>
          <input
            className="v2-mono-input"
            required={input.provider !== "claude"}
            value={input.baseUrl}
            onChange={(e) => update({ baseUrl: e.target.value })}
            placeholder={
              input.provider === "claude"
                ? "https://api.anthropic.com"
                : experimental
                  ? "https://example.com/v1"
                  : "https://example.com/anthropic"
            }
            spellCheck={false}
          />
          <small className="v2-field-hint">
            {experimental
              ? groups.openai_experimental +
                l(
                  " · Chat Completions，不支持远程 MCP 和原生提示缓存。",
                  " · Chat Completions。リモート MCP とキャッシュは非対応です。",
                  " · Chat Completions. No remote MCP or native prompt caching.",
                )
              : input.provider === "openrouter"
                ? l(
                    "推荐 Anthropic 第一方路由，兼容性最佳。",
                    "Anthropic 公式ルートを推奨します。",
                    "Use Anthropic first-party routing for best compatibility.",
                  )
                : "Anthropic Messages · /v1/messages"}
          </small>
        </label>
        <div className="v2-form-grid">
          <label className="v2-field">
            <span>
              API Key{" "}
              <em className="v2-field-opt">
                {changedEndpoint
                  ? l(
                      "端点已更改，请重新输入",
                      "接続先変更のため再入力",
                      "Re-enter for the new endpoint",
                    )
                  : current?.hasKey
                    ? l("留空保留密钥", "空欄で保持", "Blank keeps key")
                    : l("本机可留空", "ローカルは省略可", "Optional locally")}
              </em>
            </span>
            <input
              type="password"
              autoComplete="new-password"
              spellCheck={false}
              value={input.apiKey ?? ""}
              onChange={(e) => update({ apiKey: e.target.value || undefined })}
              placeholder={
                current?.hasKey && !changedEndpoint
                  ? l("已加密保存", "暗号化済み", "Encrypted")
                  : "API Key"
              }
            />
          </label>
          <label className="v2-field">
            <span>{l("主模型 ID", "メインモデル ID", "Main model ID")}</span>
            <input
              required
              className="v2-mono-input"
              spellCheck={false}
              value={input.modelId}
              onChange={(e) => update({ modelId: e.target.value })}
              placeholder="deepseek-chat"
            />
          </label>
        </div>
        <details className="v2-model-advanced" key={input.id ?? "new"}>
          <summary>{l("高级选项", "詳細設定", "Advanced options")}</summary>
          <div className="v2-form-grid">
            <label className="v2-field">
              <span>{l("鉴权方式", "認証方式", "Authentication")}</span>
              <select
                value={input.authMode}
                onChange={(e) =>
                  update({
                    authMode: e.target.value as AgentModelInput["authMode"],
                  })
                }
              >
                <option>x-api-key</option>
                <option value="bearer">Authorization: Bearer</option>
              </select>
            </label>
            {(
              ["opus", "sonnet", "haiku", "subagent", "smallFast"] as const
            ).map((k) => (
              <label key={k} className="v2-field">
                <span>
                  {k === "smallFast"
                    ? l("后台小模型", "軽量モデル", "Small / fast")
                    : k[0].toUpperCase() + k.slice(1)}
                </span>
                <input
                  className="v2-mono-input"
                  value={input.aliases?.[k] ?? ""}
                  placeholder={
                    (k === "smallFast" && input.aliases?.haiku) ||
                    input.modelId ||
                    l("复用主模型", "メインを使用", "Use main model")
                  }
                  onChange={(e) =>
                    update({
                      aliases: { ...input.aliases, [k]: e.target.value },
                    })
                  }
                />
              </label>
            ))}
          </div>
          <p className="v2-field-hint">
            {l(
              "用户声明 · 与实测结果分开记录",
              "ユーザー申告・検証とは別",
              "User declarations · Independent of verification",
            )}
          </p>
          <div className="v2-profile-options">
            {(["vision", "imageGen", "thinking"] as const).map((k) => (
              <label key={k}>
                <input
                  type="checkbox"
                  checked={!!input.capabilities?.[k]}
                  onChange={(e) =>
                    update({
                      capabilities: {
                        ...input.capabilities,
                        [k]: e.target.checked,
                      },
                    })
                  }
                />
                {k === "vision"
                  ? labels.vision_input
                  : k === "imageGen"
                    ? labels.image_gen
                    : l("深度思考", "深い思考", "Deep thinking")}
              </label>
            ))}
          </div>
          <div className="v2-profile-options">
            <label>
              <input
                type="checkbox"
                checked={vision}
                onChange={(e) => setVision(e.target.checked)}
              />
              {l(
                "本次验证发送 1×1 PNG 测试视觉",
                "検証時に 1×1 PNG を送信",
                "Send a 1×1 PNG during verification",
              )}
            </label>
          </div>
          {report?.checks.map((c) => (
            <p key={c.key} className="v2-field-hint">
              {labels[c.key]} · {labels[c.status]} · {c.latencyMs} ms{" "}
              {c.message}
            </p>
          ))}
        </details>
        {(current?.active || report || declaredWithoutCheck.length > 0) && (
          <div className="v2-model-status-strip v2-matrix">
            {current?.active && (
              <span>
                <Star size={11} /> {defaultName}
              </span>
            )}
            {report?.checks.map((c) => {
              const declared =
                (c.key === "vision_input" || c.key === "thinking") &&
                declarations[c.key];
              const status =
                declared && c.status === "untested" ? "declared" : c.status;
              return (
                <span
                  key={c.key}
                  title={c.message}
                  className={
                    status === "verified"
                      ? "v2-chip-ok"
                      : status === "failed"
                        ? "form-error"
                        : ""
                  }
                >
                  {labels[c.key]} · {labels[status]}
                </span>
              );
            })}
            {declaredWithoutCheck.map((key) => (
              <span key={key}>
                {labels[key]} · {labels.declared}
              </span>
            ))}
            {report && (
              <small>
                SDK {report.sdkVersion} ·{" "}
                {new Date(report.testedAt).toLocaleDateString(locale)}
              </small>
            )}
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
            {current?.agentCompatible && !current.active && (
              <button
                type="button"
                className="v2-btn-ghost"
                disabled={dirty}
                onClick={() =>
                  run(async () => {
                    await bridge.activateAgentModel(current.id);
                    await load(current.id);
                  })
                }
              >
                <Zap size={13} />
                {l(
                  "设为新建对话默认模型",
                  "新規チャットの既定に設定",
                  "Set as default for new chats",
                )}
              </button>
            )}
            {current && (
              <button
                type="button"
                className="v2-btn-danger"
                onClick={() => {
                  if (!confirmDelete) {
                    setConfirmDelete(true);
                    return;
                  }
                  void run(async () => {
                    await bridge.deleteAgentModel(current.id);
                    await load();
                  });
                }}
              >
                <Trash2 size={13} />
                {confirmDelete
                  ? l("确认删除", "削除を確定", "Confirm deletion")
                  : l("删除", "削除", "Delete")}
              </button>
            )}
          </div>
          <div className="v2-form-footer-left">
            <button type="submit" className="v2-pill-cta">
              {busy
                ? l("处理中…", "処理中…", "Working…")
                : l("保存", "保存", "Save")}
            </button>
            {(current?.agentCompatible !== false || dirty) && (
              <button type="submit" value="verify" className="v2-btn-ghost">
                <RefreshCw size={13} />
                {dirty || !current
                  ? l(
                      "保存并验证兼容性",
                      "保存して互換性を検証",
                      "Save and verify",
                    )
                  : l("验证兼容性", "互換性を検証", "Verify compatibility")}
              </button>
            )}
          </div>
        </footer>
      </fieldset>
    </form>
  );
}
