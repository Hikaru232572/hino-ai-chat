import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type PluginStatus =
  | "disabled"
  | "enabled"
  | "running"
  | "error"
  | "pending-enable"
  | "pending-disable"
  | "pending-update"
  | "pending-delete";

export type PluginConfigOption = { value: unknown; label: string };

export type PluginConfigField = {
  key: string;
  label: string;
  kind: "boolean" | "number" | "range" | "select" | "text";
  default: unknown;
  min?: number | null;
  max?: number | null;
  step?: number | null;
  options: PluginConfigOption[];
  description?: string | null;
};

export type PluginAppearance = {
  kind: string;
  background?: string;
  surfaceEntry?: string;
  panelAlpha: number;
  panelBlur: number;
};

export type PluginSummary = {
  id: string;
  name: string;
  version: string;
  revision: string;
  description?: string | null;
  enabled: boolean;
  status: PluginStatus;
  apiVersion: number;
  capabilities: string[];
  appearance?: PluginAppearance | null;
  hasUi: boolean;
  uiEntry?: string | null;
  hasServer: boolean;
  restart: {
    enable: boolean;
    disable: boolean;
    update: boolean;
    config: boolean;
  };
  config: PluginConfigField[];
  configValues: Record<string, unknown> | null;
  error?: string | null;
  pending?: string | null;
  previousVersion?: string | null;
  nextVersion?: string | null;
};

export type AppearanceSnapshot = {
  pluginId: string;
  pluginName: string;
  version: string;
  revision: string;
  kind: string;
  background?: string;
  surfaceEntry?: string;
  panelAlpha: number;
  panelBlur: number;
  config: Record<string, unknown>;
  uiEntry?: string;
};

export const plugins = {
  available: isTauri(),
  list: () => invoke<PluginSummary[]>("list_plugins"),
  install: (path: string, replace = false) =>
    invoke<PluginSummary>("install_plugin", { path, replace }),
  setEnabled: (id: string, enabled: boolean) =>
    invoke<PluginSummary[]>("set_plugin_enabled", { id, enabled }),
  remove: (id: string, purgeData: boolean, purgeConfig: boolean) =>
    invoke<PluginSummary[]>("delete_plugin", { id, purgeData, purgeConfig }),
  rollback: (id: string) => invoke<PluginSummary[]>("rollback_plugin", { id }),
  config: (id: string, revision?: string) =>
    invoke<Record<string, unknown>>("plugin_config", { id, revision }),
  saveConfig: (
    id: string,
    values: Record<string, unknown>,
    revision?: string,
  ) =>
    invoke<Record<string, unknown>>("save_plugin_config", {
      id,
      values,
      revision,
    }),
  appearance: () => invoke<AppearanceSnapshot | null>("plugin_appearance"),
};

export function pluginPageUrl(
  id: string,
  version: string,
  entry: string,
  revision: string,
): string {
  const probe = convertFileSrc("hino-plugin-origin", "hino-plugin");
  const base = probe.slice(0, probe.lastIndexOf("/"));
  const encode = (value: string) => encodeURIComponent(value);
  const path = entry.split("/").filter(Boolean).map(encode).join("/");
  return `${base}/${encode(id)}/${encode(version)}/${path}?revision=${encode(revision)}`;
}

export function pluginMediaUrl(
  id: string,
  path: string,
  revision?: string,
): Promise<string> {
  return invoke<string>("plugin_media_url", { id, path, revision });
}

export function pluginServerCall(
  id: string,
  method: string,
  params: Record<string, unknown>,
  revision?: string,
): Promise<unknown> {
  return invoke<unknown>("plugin_server_call", {
    id,
    method,
    params,
    revision,
  });
}

export function pluginsStartupSkipped(): Promise<boolean> {
  return invoke<boolean>("plugins_startup_skipped");
}

export function onPluginsChanged(handler: () => void): Promise<UnlistenFn> {
  return listen("plugins-changed", () => handler());
}

export function statusLabel(status: PluginStatus): string {
  switch (status) {
    case "disabled":
      return "已停用";
    case "enabled":
      return "已启用";
    case "running":
      return "运行中";
    case "error":
      return "启动失败";
    case "pending-enable":
      return "待重启启用";
    case "pending-disable":
      return "待重启停用";
    case "pending-update":
      return "待重启更新";
    case "pending-delete":
      return "待重启删除";
    default:
      return status;
  }
}
