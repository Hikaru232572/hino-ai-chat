import { useEffect, useState } from "react";
import {
  AlertTriangle,
  Check,
  PackagePlus,
  Puzzle,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { useNativeFileDrop } from "../nativeFileDrop";
import {
  onPluginsChanged,
  pluginPageUrl,
  plugins,
  pluginsStartupSkipped,
  statusLabel,
  type PluginConfigField,
  type PluginSummary,
} from "../plugins/host";
import PluginSurface from "./PluginSurface";

export default function PluginManager() {
  const [items, setItems] = useState<PluginSummary[]>([]);
  const [drafts, setDrafts] = useState<Record<string, Record<string, unknown>>>(
    {},
  );
  const [installPath, setInstallPath] = useState("");
  const [replace, setReplace] = useState(false);
  const [busyId, setBusyId] = useState("");
  const [installing, setInstalling] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [confirmDelete, setConfirmDelete] = useState("");
  const [purgeData, setPurgeData] = useState(false);
  const [purgeConfig, setPurgeConfig] = useState(false);
  const [skipped, setSkipped] = useState(false);

  const adopt = (list: PluginSummary[]) => {
    setItems(list);
    const next: Record<string, Record<string, unknown>> = {};
    for (const plugin of list) {
      next[plugin.id] = {
        ...((plugin.configValues as Record<string, unknown>) ?? {}),
      };
    }
    setDrafts(next);
  };

  const load = async () => {
    if (!plugins.available) return;
    try {
      adopt(await plugins.list());
    } catch (value) {
      setError(String(value));
    }
  };

  useEffect(() => {
    if (!plugins.available) return;
    pluginsStartupSkipped()
      .then(setSkipped)
      .catch(() => undefined);
    void load();
    let unlisten: (() => void) | undefined;
    onPluginsChanged(() => void load())
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => undefined);
    return () => unlisten?.();
  }, []);

  const dropActive = useNativeFileDrop(
    "plugins",
    plugins.available && !installing && !confirmDelete,
    (paths) => {
      const match = paths.find((path) => /\.(hino-plugin|zip)$/i.test(path));
      if (match) {
        setInstallPath(match);
        setNotice("");
        setError("");
      }
    },
  );

  const install = async () => {
    setError("");
    setNotice("");
    if (!installPath.trim()) {
      setError("请选择或拖入 .hino-plugin 包。");
      return;
    }
    setInstalling(true);
    try {
      const installed = await plugins.install(installPath.trim(), replace);
      if (installed.enabled) {
        setNotice(
          installed.status.startsWith("pending-")
            ? `已准备 ${installed.name} ${installed.version}，重启 Hino 后生效。`
            : `已更新 ${installed.name} 至 ${installed.version}${
                installed.previousVersion
                  ? `（上一版本 ${installed.previousVersion} 可恢复）`
                  : ""
              }。`,
        );
      } else {
        setNotice(
          `已安装 ${installed.name} ${installed.version}，默认保持停用。`,
        );
      }
      setInstallPath("");
      setReplace(false);
      await load();
    } catch (value) {
      setError(String(value));
    } finally {
      setInstalling(false);
    }
  };

  const toggle = async (plugin: PluginSummary) => {
    setError("");
    setNotice("");
    setBusyId(plugin.id);
    try {
      adopt(await plugins.setEnabled(plugin.id, !plugin.enabled));
      setNotice(
        plugin.enabled ? `${plugin.name} 已停用。` : `${plugin.name} 已启用。`,
      );
    } catch (value) {
      setError(String(value));
    } finally {
      setBusyId("");
    }
  };

  const remove = async (plugin: PluginSummary) => {
    setError("");
    setNotice("");
    setBusyId(plugin.id);
    try {
      const list = await plugins.remove(plugin.id, purgeData, purgeConfig);
      adopt(list);
      setNotice(
        list.some((entry) => entry.id === plugin.id)
          ? `${plugin.name} 的文件被占用，将在下次启动时删除。`
          : `已删除 ${plugin.name}。`,
      );
      setConfirmDelete("");
      setPurgeData(false);
      setPurgeConfig(false);
    } catch (value) {
      setError(String(value));
    } finally {
      setBusyId("");
    }
  };

  const rollback = async (plugin: PluginSummary) => {
    setError("");
    setNotice("");
    setBusyId(plugin.id);
    try {
      adopt(await plugins.rollback(plugin.id));
      setNotice(
        `${plugin.name} 已恢复到 ${plugin.previousVersion ?? "上一版本"}。`,
      );
    } catch (value) {
      setError(String(value));
    } finally {
      setBusyId("");
    }
  };

  const saveConfig = async (plugin: PluginSummary) => {
    setError("");
    setNotice("");
    setBusyId(plugin.id);
    try {
      const saved = await plugins.saveConfig(
        plugin.id,
        drafts[plugin.id] ?? {},
      );
      setDrafts((current) => ({ ...current, [plugin.id]: saved }));
      setNotice(`${plugin.name} 的配置已保存。`);
    } catch (value) {
      setError(String(value));
    } finally {
      setBusyId("");
    }
  };

  const setValue = (id: string, key: string, value: unknown) => {
    setDrafts((current) => ({
      ...current,
      [id]: { ...(current[id] ?? {}), [key]: value },
    }));
  };

  if (!plugins.available) {
    return (
      <section className="v2-settings-pane">
        <div className="v2-empty-card">
          <span className="v2-empty-medallion" aria-hidden="true">
            <Puzzle size={22} />
          </span>
          <p className="v2-empty-card-title">插件管理仅在桌面应用中可用。</p>
        </div>
      </section>
    );
  }

  return (
    <section
      className="v2-settings-pane v2-plugins-pane"
      data-native-file-drop="plugins"
    >
      <div className="v2-pane-header v2-pane-header-row">
        <div>
          <span className="mono-label v2-pane-tag">PLUGINS</span>
          <h3 className="prompt-serif v2-pane-title">插件管理</h3>
          <p className="v2-pane-sub">
            本地 ZIP 安装包（.hino-plugin），不执行安装脚本；安装后默认停用，由你决定何时启用。
          </p>
        </div>
        <button
          type="button"
          className="v2-btn-ghost"
          onClick={() => void load()}
        >
          <RefreshCw size={13.5} />
          <span>刷新</span>
        </button>
      </div>

      {skipped && (
        <div className="v2-plugin-banner">
          <AlertTriangle size={14} />
          <span>
            本次启动跳过了插件后台与插件页面。可在此停用或删除有问题的插件，然后正常重启。
          </span>
        </div>
      )}

      <div
        className={`v2-form-card v2-plugin-dropzone ${dropActive ? "is-drop-active" : ""}`}
      >
        <div className="v2-plugin-drop-head">
          <span className="v2-plugin-drop-icon" aria-hidden="true">
            <PackagePlus size={16} />
          </span>
          <div>
            <strong>安装本地插件包</strong>
            <small>支持将 .hino-plugin / .zip 文件直接拖入此区域</small>
          </div>
        </div>

        <label className="v2-field">
          <span>插件包路径</span>
          <input
            className="v2-mono-input"
            value={installPath}
            onChange={(event) => setInstallPath(event.target.value)}
            placeholder="拖入或粘贴 .hino-plugin / .zip 的完整路径"
            spellCheck={false}
          />
        </label>

        <div className="v2-plugin-drop-footer">
          <label className="v2-wardrobe-toggle v2-plugin-switch">
            <input
              type="checkbox"
              checked={replace}
              onChange={(event) => setReplace(event.target.checked)}
            />
            <span className="v2-switch-track" aria-hidden="true">
              <span className="v2-switch-thumb" />
            </span>
            <span>替换同版本（覆盖已安装文件）</span>
          </label>
          <button
            type="button"
            className="v2-pill-cta"
            onClick={() => void install()}
            disabled={installing}
          >
            {installing ? "正在安装…" : "安装插件"}
          </button>
        </div>
      </div>

      {notice && (
        <p className="v2-plugin-notice" role="status">
          <Check size={14} />
          <span>{notice}</span>
        </p>
      )}
      {error && (
        <p className="form-error" role="alert">
          <AlertTriangle size={14} /> {error}
        </p>
      )}

      {items.length === 0 && !error && (
        <div className="v2-empty-card">
          <span className="v2-empty-medallion" aria-hidden="true">
            <Puzzle size={22} />
          </span>
          <p className="v2-empty-card-title">还没有已安装的插件</p>
          <p className="v2-empty-card-sub">
            拖入本地 .hino-plugin 外观或扩展包即可安装。
          </p>
        </div>
      )}

      {items.length > 0 && (
        <div className="v2-plugin-list">
          {items.map((plugin) => {
            const draft = drafts[plugin.id] ?? {};
            const busy = busyId === plugin.id;
            return (
              <article className="v2-form-card v2-plugin-card" key={plugin.id}>
                <header className="v2-plugin-card-head">
                  <span className="v2-plugin-icon">
                    <Puzzle size={16} />
                  </span>
                  <div className="v2-plugin-title">
                    <strong>{plugin.name}</strong>
                    <span className="v2-plugin-meta">
                      {plugin.id} · {plugin.version || "未知版本"}
                      {plugin.nextVersion ? ` → ${plugin.nextVersion}` : ""}
                    </span>
                  </div>
                  <span className={`v2-plugin-status is-${plugin.status}`}>
                    {statusLabel(plugin.status)}
                  </span>
                </header>

                {plugin.description && (
                  <p className="v2-plugin-desc">{plugin.description}</p>
                )}

                {plugin.error && (
                  <p className="form-error">
                    <AlertTriangle size={14} /> {plugin.error}
                  </p>
                )}

                {plugin.pending && (
                  <p className="v2-field-hint">
                    {plugin.pending === "disable"
                      ? "停用意图已保存，重启 Hino 后生效。"
                      : plugin.pending === "enable"
                        ? "启用意图已保存，重启 Hino 后生效。"
                        : plugin.pending === "update"
                          ? plugin.nextVersion
                            ? `已准备 ${plugin.nextVersion}，重启 Hino 后切换。`
                            : "更新将在下次启动时完成。"
                          : "插件文件被占用，重启 Hino 后完成删除。"}
                  </p>
                )}

                <div className="v2-plugin-caps">
                  {plugin.capabilities.map((capability) => (
                    <span key={capability}>{capability}</span>
                  ))}
                  {plugin.capabilities.length === 0 && <span>无扩展能力</span>}
                </div>

                {!skipped &&
                  plugin.enabled &&
                  !plugin.pending &&
                  plugin.hasServer &&
                  plugin.status !== "running" &&
                  !plugin.error && (
                    <p className="v2-field-hint">
                      后台正在启动，就绪后显示插件页面。
                    </p>
                  )}

                {!skipped &&
                  plugin.enabled &&
                  !plugin.pending &&
                  plugin.hasUi &&
                  plugin.uiEntry &&
                  (!plugin.hasServer || plugin.status === "running") && (
                    <PluginSurface
                      key={`${plugin.id}/${plugin.version}/${plugin.revision}`}
                      pluginId={plugin.id}
                      revision={plugin.revision}
                      src={pluginPageUrl(
                        plugin.id,
                        plugin.version,
                        plugin.uiEntry,
                        plugin.revision,
                      )}
                      mode="settings"
                      config={
                        (plugin.configValues as Record<string, unknown>) ?? {}
                      }
                      onConfigSaved={() => void load()}
                    />
                  )}

                {!plugin.hasUi && plugin.config.length > 0 && (
                  <div className="v2-plugin-config">
                    {plugin.config.map((field) => (
                      <ConfigInput
                        key={field.key}
                        field={field}
                        value={draft[field.key] ?? field.default}
                        onChange={(value) =>
                          setValue(plugin.id, field.key, value)
                        }
                      />
                    ))}
                    <button
                      type="button"
                      className="v2-btn-ghost"
                      disabled={busy}
                      onClick={() => void saveConfig(plugin)}
                    >
                      保存配置
                    </button>
                  </div>
                )}

                <footer className="v2-automation-actions">
                  <button
                    type="button"
                    className={plugin.enabled ? "v2-btn-ghost" : "v2-btn-ink"}
                    disabled={busy || !!plugin.pending}
                    onClick={() => void toggle(plugin)}
                  >
                    {plugin.enabled ? "停用" : "启用"}
                  </button>
                  {plugin.previousVersion && (
                    <button
                      type="button"
                      className="v2-btn-ghost"
                      disabled={busy}
                      onClick={() => void rollback(plugin)}
                    >
                      <RefreshCw size={13} />
                      <span>恢复 {plugin.previousVersion}</span>
                    </button>
                  )}
                  <button
                    type="button"
                    className="v2-btn-danger"
                    disabled={busy || !!plugin.pending}
                    onClick={() => {
                      setConfirmDelete(
                        confirmDelete === plugin.id ? "" : plugin.id,
                      );
                      setPurgeData(false);
                      setPurgeConfig(false);
                    }}
                  >
                    <Trash2 size={13} />
                    <span>删除</span>
                  </button>
                </footer>

                {confirmDelete === plugin.id && (
                  <div className="v2-automation-confirm">
                    <p>删除后无法恢复已安装的插件文件。</p>
                    <label className="v2-wardrobe-toggle v2-plugin-switch">
                      <input
                        type="checkbox"
                        checked={purgeData}
                        onChange={(event) => setPurgeData(event.target.checked)}
                      />
                      <span className="v2-switch-track" aria-hidden="true">
                        <span className="v2-switch-thumb" />
                      </span>
                      <span>同时清除插件数据目录</span>
                    </label>
                    <label className="v2-wardrobe-toggle v2-plugin-switch">
                      <input
                        type="checkbox"
                        checked={purgeConfig}
                        onChange={(event) =>
                          setPurgeConfig(event.target.checked)
                        }
                      />
                      <span className="v2-switch-track" aria-hidden="true">
                        <span className="v2-switch-thumb" />
                      </span>
                      <span>同时清除已保存配置</span>
                    </label>
                    <div className="v2-automation-actions">
                      <button
                        type="button"
                        className="v2-btn-danger"
                        disabled={busy || plugin.enabled}
                        onClick={() => void remove(plugin)}
                      >
                        确认删除
                      </button>
                      <button
                        type="button"
                        className="v2-btn-ghost"
                        onClick={() => setConfirmDelete("")}
                      >
                        取消
                      </button>
                    </div>
                    {plugin.enabled && (
                      <p className="v2-field-hint">请先停用插件再删除。</p>
                    )}
                  </div>
                )}
              </article>
            );
          })}
        </div>
      )}
    </section>
  );
}

function ConfigInput({
  field,
  value,
  onChange,
}: {
  field: PluginConfigField;
  value: unknown;
  onChange: (value: unknown) => void;
}) {
  if (field.kind === "boolean") {
    return (
      <label className="v2-wardrobe-toggle v2-plugin-switch">
        <input
          type="checkbox"
          checked={Boolean(value)}
          onChange={(event) => onChange(event.target.checked)}
        />
        <span className="v2-switch-track" aria-hidden="true">
          <span className="v2-switch-thumb" />
        </span>
        <span>{field.label}</span>
      </label>
    );
  }
  if (field.kind === "select") {
    return (
      <label className="v2-field">
        <span>{field.label}</span>
        <select
          value={String(value ?? "")}
          onChange={(event) => onChange(event.target.value)}
        >
          {field.options.map((option) => (
            <option key={String(option.value)} value={String(option.value)}>
              {option.label || String(option.value)}
            </option>
          ))}
        </select>
      </label>
    );
  }
  if (field.kind === "range" || field.kind === "number") {
    return (
      <label className="v2-field">
        <span>{field.label}</span>
        <span className="plugin-number-row">
          <input
            type={field.kind === "range" ? "range" : "number"}
            value={Number(value ?? field.default ?? 0)}
            min={field.min ?? undefined}
            max={field.max ?? undefined}
            step={field.step ?? undefined}
            onChange={(event) => onChange(Number(event.target.value))}
          />
          <output>{String(value ?? field.default ?? 0)}</output>
        </span>
      </label>
    );
  }
  return (
    <label className="v2-field">
      <span>{field.label}</span>
      <input
        value={String(value ?? "")}
        onChange={(event) => onChange(event.target.value)}
      />
    </label>
  );
}
