import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import {
  Brain,
  Check,
  Download,
  FolderOpen,
  Monitor,
  Moon,
  Plus,
  Puzzle,
  Cable,
  CalendarClock,
  BookOpen,
  Server,
  Sparkles,
  Sun,
  Trash2,
  X,
} from "lucide-react";
import { bridge, desktop } from "../bridge";
import { useChat } from "../state/chat";
import { useProfile } from "../state/profile";
import {
  getLocalizedAutoReason,
  getOrbAccessoryCopy,
  t,
} from "../i18n/messages";
import { LOCALE_OPTIONS, useLocale } from "../state/locale";
import {
  ORB_ACCESSORIES,
  resolveOrbAccessory,
  useOrbAppearance,
} from "../state/orbAppearance";
import {
  useAmbientAtmosphere,
  type CanvasTextureMode,
  type ComposerGlowMode,
} from "../state/ambientAtmosphere";
import { transitionTheme } from "../utils/themeTransition";
import type { Provider, ProviderInput } from "../types";
import LivingOrb from "./common/LivingOrb";
import AgentModelSettings from "./AgentModelSettings";
import BaiShouSettings from "./BaiShouSettings";
import ImportClaudeSettings from "./ImportClaudeSettings";
import ModelBudget, { BudgetDefaultsPanel } from "./ModelBudget";
import PluginManager from "./PluginManager";
import McpSettings from "./McpSettings";
import SkillsSettings from "./SkillsSettings";
import AutomationSettings from "./AutomationSettings";

type SettingsView =
  | "appearance"
  | "providers"
  | "agent"
  | "mcp"
  | "skills"
  | "automations"
  | "import"
  | "plugins"
  | "memory";

const blank = (): ProviderInput => ({
  name: "",
  baseUrl: "",
  apiKey: "",
  models: [{ name: "", modelId: "" }],
});

const THEME_CARDS = [
  {
    value: "light" as const,
    icon: Sun,
    title: "和纸浅色",
    sub: "Washi Paper · 暖白柔光",
    modeClass: "is-light",
  },
  {
    value: "dark" as const,
    icon: Moon,
    title: "暖炭深色",
    sub: "Warm Charcoal · 沉静暖光",
    modeClass: "is-dark",
  },
  {
    value: "system" as const,
    icon: Monitor,
    title: "跟随系统",
    sub: "Adaptive · 自动昼夜",
    modeClass: "is-system",
  },
];

export default function Settings({
  open,
  onClose,
  initialView = "appearance",
  onOpenAutomationConversation,
}: {
  open: boolean;
  onClose: () => void;
  initialView?: SettingsView;
  onOpenAutomationConversation: (id: string) => Promise<void>;
}) {
  const { providers, bots, theme, setTheme, refresh, setBotWorkspace } = useChat();
  const hinoWorkspace = bots.find((b) => b.id === "hino")?.workspace ?? "";
  const [hinoWsDraft, setHinoWsDraft] = useState(hinoWorkspace);
  const [hinoWsBusy, setHinoWsBusy] = useState(false);
  const [hinoWsStatus, setHinoWsStatus] = useState("");
  const [hinoWsError, setHinoWsError] = useState("");
  const locale = useLocale((s) => s.locale);
  const setLocale = useLocale((s) => s.setLocale);
  const displayName = useProfile((p) => p.displayName);
  const setDisplayName = useProfile((p) => p.setDisplayName);
  const orbMode = useOrbAppearance((s) => s.mode);
  const setOrbMode = useOrbAppearance((s) => s.setMode);
  const doubleClickCycle = useOrbAppearance((s) => s.doubleClickCycle);
  const setDoubleClickCycle = useOrbAppearance((s) => s.setDoubleClickCycle);
  const ambientMode = useAmbientAtmosphere((s) => s.mode);
  const setAmbientMode = useAmbientAtmosphere((s) => s.setMode);
  const canvasTexture = useAmbientAtmosphere((s) => s.texture);
  const setCanvasTexture = useAmbientAtmosphere((s) => s.setTexture);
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
      setHinoWsDraft(hinoWorkspace);
      setHinoWsStatus("");
      setHinoWsError("");
      if (initialView === "providers") edit(providers[0]);
    }
  }, [open, initialView, hinoWorkspace]);

  const applyHinoWorkspace = async (next: string | null) => {
    setHinoWsBusy(true);
    setHinoWsError("");
    setHinoWsStatus("");
    try {
      const savedPath = await setBotWorkspace("hino", next);
      setHinoWsDraft(savedPath ?? "");
      setHinoWsStatus(t(locale, "settings.hinoWorkspaceSaved"));
    } catch (e) {
      setHinoWsError(String(e));
    } finally {
      setHinoWsBusy(false);
    }
  };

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
        <Dialog.Overlay className="v2-dialog-overlay" />
        <Dialog.Content
          className="v2-settings-modal"
          onOpenAutoFocus={() => {
            if (view === "providers" && providers[0] && !input.id)
              edit(providers[0]);
          }}
        >
          <div className="v2-settings-glow" aria-hidden="true" />
          <header className="v2-settings-header">
            <div className="v2-settings-heading">
              <span className="mono-label v2-settings-eyebrow">
                HINO // CONSOLE
              </span>
              <Dialog.Title className="v2-settings-title">
                {t(locale, "settings.title")}
              </Dialog.Title>
              <Dialog.Description className="v2-settings-desc">
                {t(locale, "settings.desc")}
              </Dialog.Description>
            </div>
            <Dialog.Close
              className="v2-modal-close"
              aria-label={t(locale, "settings.close")}
            >
              <X size={16} />
            </Dialog.Close>
          </header>

          <div className="v2-settings-body">
            <aside className="v2-settings-rail" aria-label={t(locale, "settings.title")}>
              <div className="v2-rail-group">
                <span className="mono-label v2-rail-label">STUDIO</span>
                <button
                  type="button"
                  className={`v2-rail-item ${view === "appearance" ? "is-active" : ""}`}
                  aria-current={view === "appearance" ? "page" : undefined}
                  onClick={() => setView("appearance")}
                >
                  <Sun size={15} />
                  <span>{t(locale, "settings.navAppearance")}</span>
                </button>
                <button
                  type="button"
                  className={`v2-rail-item ${view === "agent" ? "is-active" : ""}`}
                  aria-current={view === "agent" ? "page" : undefined}
                  onClick={() => setView("agent")}
                >
                  <Sparkles size={15} />
                  <span>{t(locale, "settings.navAgent")}</span>
                </button>
                <button
                  type="button"
                  className={`v2-rail-item ${view === "memory" ? "is-active" : ""}`}
                  aria-current={view === "memory" ? "page" : undefined}
                  onClick={() => setView("memory")}
                >
                  <Brain size={15} />
                  <span>{t(locale, "settings.navMemory")}</span>
                </button>
              </div>

              <div className="v2-rail-group">
                <span className="mono-label v2-rail-label">ECOSYSTEM</span>
                {([
                  ["mcp", Cable, "settings.navMcp"],
                  ["skills", BookOpen, "settings.navSkills"],
                  ["automations", CalendarClock, "auto.title"],
                ] as const).map(([item, Icon, label]) => (
                  <button key={item} type="button"
                    className={`v2-rail-item ${view === item ? "is-active" : ""}`}
                    aria-current={view === item ? "page" : undefined}
                    onClick={() => setView(item)}
                  >
                    <Icon size={15} />
                    <span>{t(locale, label)}</span>
                  </button>
                ))}
                <button
                  type="button"
                  className={`v2-rail-item ${view === "plugins" ? "is-active" : ""}`}
                  aria-current={view === "plugins" ? "page" : undefined}
                  onClick={() => setView("plugins")}
                >
                  <Puzzle size={15} />
                  <span>{t(locale, "settings.navPlugins")}</span>
                </button>
                <button
                  type="button"
                  className={`v2-rail-item ${view === "import" ? "is-active" : ""}`}
                  aria-current={view === "import" ? "page" : undefined}
                  onClick={() => setView("import")}
                >
                  <Download size={15} />
                  <span>{t(locale, "settings.navImport")}</span>
                </button>
              </div>

              {(providers.length > 0 || view === "providers") && (
                <div className="v2-rail-group v2-rail-legacy">
                  <span className="mono-label v2-rail-label">LEGACY</span>
                  {providers.map((p) => (
                    <button
                      type="button"
                      key={p.id}
                      className={`v2-rail-item ${
                        view === "providers" && input.id === p.id
                          ? "is-active"
                          : ""
                      }`}
                      onClick={() => {
                        setView("providers");
                        edit(p);
                      }}
                    >
                      <Server size={14} />
                      <span>{p.name}</span>
                    </button>
                  ))}
                  <button
                    type="button"
                    className={`v2-rail-item ${
                      view === "providers" && !input.id ? "is-active" : ""
                    }`}
                    onClick={() => {
                      setView("providers");
                      edit();
                    }}
                  >
                    <Plus size={14} />
                    <span>兼容服务商</span>
                  </button>
                </div>
              )}
            </aside>

            <div className="v2-settings-stage">
              {view === "mcp" && <McpSettings />}
              {view === "skills" && <SkillsSettings />}
              {view === "automations" && <AutomationSettings onOpen={onOpenAutomationConversation} />}
              {view === "appearance" && (
                <section className="v2-settings-pane">
                  <div className="v2-pane-header">
                    <span className="mono-label v2-pane-tag">APPEARANCE</span>
                    <h3 className="prompt-serif v2-pane-title">
                      {t(locale, "settings.appearanceTitle")}
                    </h3>
                    <p className="v2-pane-sub">
                      {t(locale, "settings.appearanceSub")}
                    </p>
                  </div>

                  <div className="v2-theme-grid">
                    {THEME_CARDS.map(({ value, icon: Icon, modeClass }) => {
                      const active = theme === value;
                      const title =
                        value === "light"
                          ? t(locale, "settings.themeLight")
                          : value === "dark"
                            ? t(locale, "settings.themeDark")
                            : t(locale, "settings.themeSystem");
                      const sub =
                        value === "light"
                          ? t(locale, "settings.themeLightSub")
                          : value === "dark"
                            ? t(locale, "settings.themeDarkSub")
                            : t(locale, "settings.themeSystemSub");
                      return (
                        <button
                          key={value}
                          type="button"
                          className={`v2-theme-card ${modeClass} ${active ? "is-active" : ""}`}
                          aria-pressed={active}
                          onClick={(e) =>
                            transitionTheme(value, (next) => setTheme(next), e.currentTarget)
                          }
                        >
                          <div className="v2-theme-canvas" aria-hidden="true">
                            <span className="v2-theme-aura" />
                            <span className="v2-theme-mini-orb" />
                            <span className="v2-theme-line w-lg" />
                            <span className="v2-theme-line w-sm" />
                            <span className="v2-theme-pill" />
                          </div>
                          <div className="v2-theme-meta">
                            <div className="v2-theme-meta-top">
                              <Icon size={14} />
                              <strong>{title}</strong>
                              {active && (
                                <span className="v2-theme-check">
                                  <Check size={11} />
                                </span>
                              )}
                            </div>
                            <small>{sub}</small>
                          </div>
                        </button>
                      );
                    })}
                  </div>

                  {/* Composer Rim Glow & Canvas Texture Controls */}
                  <div className="v2-form-card v2-core-model-card">
                    <div className="v2-core-model-row">
                      <div className="v2-core-model-copy">
                        <strong>{t(locale, "settings.ambientLabel")}</strong>
                        <small>{t(locale, "settings.ambientSub")}</small>
                      </div>
                      <div
                        className="v2-segmented v2-ambient-segmented"
                        role="group"
                        aria-label={t(locale, "settings.ambientLabel")}
                      >
                        {(
                          [
                            ["amber", t(locale, "settings.ambientDynamic")],
                            ["sunset", t(locale, "settings.ambientAmber")],
                            ["off", t(locale, "settings.ambientMinimal")],
                          ] as [ComposerGlowMode, string][]
                        ).map(([modeKey, modeLabel]) => (
                          <button
                            key={modeKey}
                            type="button"
                            className={`v2-seg-btn ${ambientMode === modeKey ? "is-active" : ""}`}
                            aria-pressed={ambientMode === modeKey}
                            onClick={() => setAmbientMode(modeKey)}
                          >
                            {modeLabel}
                          </button>
                        ))}
                      </div>
                    </div>
                    <div className="v2-core-model-row v2-setting-divider">
                      <div className="v2-core-model-copy">
                        <strong>{t(locale, "settings.textureLabel")}</strong>
                        <small>{t(locale, "settings.textureSub")}</small>
                      </div>
                      <div
                        className="v2-segmented v2-ambient-segmented"
                        role="group"
                        aria-label={t(locale, "settings.textureLabel")}
                      >
                        {(
                          [
                            ["washi", t(locale, "settings.textureDots")],
                            ["grain", t(locale, "settings.textureWashi")],
                            ["none", t(locale, "settings.textureNone")],
                          ] as [CanvasTextureMode, string][]
                        ).map(([texKey, texLabel]) => (
                          <button
                            key={texKey}
                            type="button"
                            className={`v2-seg-btn ${canvasTexture === texKey ? "is-active" : ""}`}
                            aria-pressed={canvasTexture === texKey}
                            onClick={() => setCanvasTexture(texKey)}
                          >
                            {texLabel}
                          </button>
                        ))}
                      </div>
                    </div>
                  </div>

                  {/* Global Language & Editorial Typography Switcher */}
                  <div className="v2-locale-section">
                    <div className="v2-locale-head">
                      <span className="mono-label v2-pane-tag">LANGUAGE &amp; TYPE</span>
                      <h4 className="v2-wardrobe-title">
                        {t(locale, "settings.languageLabel")}
                      </h4>
                      <p className="v2-wardrobe-sub">
                        {t(locale, "settings.languageSub")}
                      </p>
                    </div>
                    <div className="v2-locale-grid">
                      {LOCALE_OPTIONS.map((opt) => {
                        const active = locale === opt.id;
                        return (
                          <button
                            key={opt.id}
                            type="button"
                            className={`v2-locale-card locale-${opt.id} ${active ? "is-active" : ""}`}
                            aria-pressed={active}
                            onClick={() => setLocale(opt.id)}
                          >
                            <span
                              className="v2-locale-glyph"
                              lang={opt.id}
                              aria-hidden="true"
                            >
                              {opt.sampleGlyph}
                            </span>
                            <div className="v2-locale-meta">
                              <div className="v2-locale-top">
                                <strong lang={opt.id}>{opt.nativeLabel}</strong>
                                {active && (
                                  <span className="v2-theme-check">
                                    <Check size={11} />
                                  </span>
                                )}
                              </div>
                              <small>{opt.subLabel}</small>
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <div className="v2-form-card">
                    <label className="v2-field">
                      <span>
                        {t(locale, "settings.displayName")}{" "}
                        <em className="v2-field-opt">
                          {t(locale, "settings.displayNameOpt")}
                        </em>
                      </span>
                      <input
                        value={displayName}
                        onChange={(e) => setDisplayName(e.target.value)}
                        placeholder={t(locale, "settings.displayNamePlaceholder")}
                        maxLength={40}
                      />
                    </label>
                    <div className="v2-field">
                      <span>{t(locale, "settings.hinoWorkspaceLabel")}</span>
                      <div className="v2-ws-input-row">
                        <input
                          className="v2-mono-input"
                          value={hinoWsDraft}
                          disabled={hinoWsBusy}
                          placeholder={t(locale, "bot.workspacePlaceholder")}
                          onChange={(e) => {
                            setHinoWsDraft(e.target.value);
                            setHinoWsStatus("");
                            setHinoWsError("");
                          }}
                        />
                        {desktop && (
                          <button
                            type="button"
                            className="v2-btn-ghost"
                            disabled={hinoWsBusy}
                            onClick={() =>
                              void (async () => {
                                const selected =
                                  await bridge.chooseWorkspaceDirectory();
                                if (selected !== null) {
                                  await applyHinoWorkspace(selected);
                                }
                              })()
                            }
                          >
                            <FolderOpen size={13.5} />
                            <span>{t(locale, "bot.workspaceBrowse")}</span>
                          </button>
                        )}
                        <button
                          type="button"
                          className="v2-btn-ghost"
                          disabled={
                            hinoWsBusy ||
                            hinoWsDraft.trim() === hinoWorkspace.trim()
                          }
                          onClick={() =>
                            void applyHinoWorkspace(hinoWsDraft.trim() || null)
                          }
                        >
                          {t(locale, "extensions.save")}
                        </button>
                        {hinoWorkspace && (
                          <button
                            type="button"
                            className="v2-btn-ghost"
                            disabled={hinoWsBusy}
                            onClick={() => void applyHinoWorkspace(null)}
                          >
                            {t(locale, "bot.workspaceClear")}
                          </button>
                        )}
                      </div>
                      <small className="v2-field-hint">
                        {t(locale, "settings.hinoWorkspaceHint")}
                      </small>
                      {hinoWsStatus && (
                        <small className="v2-field-hint" role="status">
                          {hinoWsStatus}
                        </small>
                      )}
                      {hinoWsError && (
                        <p className="form-error" role="alert">
                          {hinoWsError}
                        </p>
                      )}
                    </div>
                  </div>

                  {/* Orb Wardrobe (光球装扮) */}
                  <div className="v2-wardrobe-section">
                    <div className="v2-wardrobe-head">
                      <div>
                        <span className="mono-label v2-pane-tag">ORB WARDROBE</span>
                        <h4 className="v2-wardrobe-title">
                          {t(locale, "settings.wardrobeTitle")}
                        </h4>
                        <p className="v2-wardrobe-sub">
                          {orbMode === "auto"
                            ? t(locale, "settings.wardrobeSubAuto", {
                                reason: getLocalizedAutoReason(locale, false),
                              })
                            : t(locale, "settings.wardrobeSubManual")}
                        </p>
                      </div>
                      <label className="v2-wardrobe-toggle">
                        <input
                          type="checkbox"
                          checked={doubleClickCycle}
                          onChange={(e) => setDoubleClickCycle(e.target.checked)}
                        />
                        <span className="v2-switch-track" aria-hidden="true">
                          <span className="v2-switch-thumb" />
                        </span>
                        <span>{t(locale, "settings.doubleClickToggle")}</span>
                      </label>
                    </div>

                    {/* Contextual Auto Mode Banner */}
                    <button
                      type="button"
                      className={`v2-wardrobe-auto ${orbMode === "auto" ? "is-active" : ""}`}
                      aria-pressed={orbMode === "auto"}
                      onClick={() => setOrbMode("auto")}
                    >
                      <div className="v2-wardrobe-auto-orb">
                        <LivingOrb
                          size="preview"
                          followCursor={false}
                          accessoryOverride={resolveOrbAccessory("auto", false)}
                        />
                      </div>
                      <div className="v2-wardrobe-auto-copy">
                        <div className="v2-wardrobe-auto-top">
                          <Sparkles size={13} />
                          <strong>{t(locale, "settings.autoTitle")}</strong>
                          <span className="v2-wardrobe-auto-pill">
                            {getLocalizedAutoReason(locale, false)}
                          </span>
                        </div>
                        <small>{t(locale, "settings.autoDesc")}</small>
                      </div>
                      {orbMode === "auto" && (
                        <span className="v2-theme-check">
                          <Check size={11} />
                        </span>
                      )}
                    </button>

                    {/* 10 Handcrafted Accessories Grid */}
                    <div className="v2-wardrobe-grid">
                      {ORB_ACCESSORIES.map((item) => {
                        const active = orbMode === item.id;
                        const copy = getOrbAccessoryCopy(locale, item.id);
                        return (
                          <button
                            key={item.id}
                            type="button"
                            className={`v2-wardrobe-card ${active ? "is-active" : ""}`}
                            aria-pressed={active}
                            title={copy.tagline}
                            onClick={() => setOrbMode(item.id)}
                          >
                            {active && (
                              <span className="v2-wardrobe-check">
                                <Check size={10} />
                              </span>
                            )}
                            <div className="v2-wardrobe-preview">
                              <LivingOrb
                                size="preview"
                                followCursor={false}
                                accessoryOverride={item.id}
                              />
                            </div>
                            <strong className="v2-wardrobe-name">{copy.label}</strong>
                            <small className="v2-wardrobe-hint">{copy.tagline}</small>
                          </button>
                        );
                      })}
                    </div>
                  </div>
                </section>
              )}

              {view === "agent" && <AgentModelSettings />}
              {view === "memory" && <BaiShouSettings />}
              {view === "plugins" && <PluginManager />}
              {view === "import" && <ImportClaudeSettings />}

              {view === "providers" && (
                <form
                  className="v2-settings-pane v2-legacy-form"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void save();
                  }}
                >
                  <div className="v2-pane-header">
                    <span className="mono-label v2-pane-tag">LEGACY PROVIDER</span>
                    <h3 className="prompt-serif v2-pane-title">
                      {input.id ? "连接配置" : "旧版兼容服务商"}
                    </h3>
                    <p className="v2-pane-sub">
                      保留用于兼容历史 OpenAI 服务商与预算配置；日常聊天请在「模型与网关」中管理。
                    </p>
                  </div>
                  <div className="v2-form-card">
                    <label className="v2-field">
                      <span>服务商名称</span>
                      <input
                        value={input.name}
                        onChange={(e) => update({ name: e.target.value })}
                        placeholder="例如：我的 API 服务"
                        required
                        maxLength={80}
                      />
                    </label>
                    <label className="v2-field">
                      <span>API Base URL</span>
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
                    <label className="v2-field">
                      <span>
                        API Key{" "}
                        <em className="v2-field-opt">
                          {input.id ? "留空保留已保存密钥" : "本机服务可留空"}
                        </em>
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
                      <label>模型列表</label>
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
                            className="v2-icon-btn"
                            aria-label={`移除模型 ${i + 1}`}
                            disabled={input.models.length === 1}
                            onClick={() =>
                              update({
                                models: input.models.filter((_, j) => j !== i),
                              })
                            }
                          >
                            <X size={14} />
                          </button>
                        </div>
                      ))}
                    </div>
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
                    <footer className="v2-form-footer">
                      {input.id ? (
                        <button
                          type="button"
                          className="v2-btn-danger"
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
                          <Trash2 size={13.5} />
                          <span>
                            {confirmDelete ? "确认删除" : "删除服务商"}
                          </span>
                        </button>
                      ) : (
                        <span />
                      )}
                      <button
                        type="submit"
                        className="v2-pill-cta"
                        disabled={saving}
                      >
                        {saved ? (
                          <>
                            <Check size={14} /> 已保存
                          </>
                        ) : saving ? (
                          "保存中…"
                        ) : (
                          "保存配置"
                        )}
                      </button>
                    </footer>
                  </div>
                </form>
              )}
            </div>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
