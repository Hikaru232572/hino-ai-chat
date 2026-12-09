import { useEffect, useRef, useState } from "react";
import { bridge, desktop } from "../bridge";
import {
  onPluginsChanged,
  plugins,
  type AppearanceSnapshot,
} from "../plugins/host";
import { useChat } from "../state/chat";
import type { AgentModel, MagpieStatus } from "../types";

export function useAgentModels(settingsOpen: boolean) {
  const s = useChat();
  const [agentModels, setAgentModels] = useState<AgentModel[]>([]);
  const [magpieStatus, setMagpieStatus] = useState<MagpieStatus | null>(null);
  const [magpieLoading, setMagpieLoading] = useState(false);
  const [modelBusy, setModelBusy] = useState(false);
  const initialized = useRef<Promise<void> | null>(null);

  useEffect(() => {
    if (!initialized.current) initialized.current = s.init();
    if (!desktop || settingsOpen) return;
    void initialized.current
      .then(() => bridge.listAgentModels())
      .then(async (models) => {
        setAgentModels(models);
        if (models.some((m) => m.active && m.provider === "magpie")) {
          setMagpieLoading(true);
          try {
            setMagpieStatus(await bridge.refreshMagpie());
          } finally {
            setMagpieLoading(false);
          }
        } else {
          setMagpieStatus(await bridge.getMagpieStatus());
        }
      })
      .catch((error) => useChat.setState({ error: String(error) }));
  }, [settingsOpen]);

  const refreshMagpie = () => {
    setMagpieLoading(true);
    void bridge
      .refreshMagpie()
      .then(setMagpieStatus)
      .catch((error) => {
        setMagpieStatus(null);
        useChat.setState({ error: String(error) });
      })
      .finally(() => setMagpieLoading(false));
  };

  const runModelAction = (action: () => Promise<unknown>) => {
    setModelBusy(true);
    void action()
      .then(() => bridge.listAgentModels())
      .then(setAgentModels)
      .catch((error) => useChat.setState({ error: String(error) }))
      .finally(() => setModelBusy(false));
  };

  return {
    agentModels,
    magpieStatus,
    magpieLoading,
    modelBusy,
    refreshMagpie,
    activateAgentModel: (modelId: string) =>
      runModelAction(() => bridge.activateAgentModel(modelId)),
    selectMagpieModel: (modelId: string, effort: string | null) =>
      runModelAction(() => bridge.selectMagpieModel(modelId, effort)),
  };
}

export function usePluginAppearance() {
  const [pluginAppearance, setPluginAppearance] =
    useState<AppearanceSnapshot | null>(null);
  const [appearanceFailure, setAppearanceFailure] = useState<{
    key: string;
    message: string;
  }>();

  useEffect(() => {
    const refresh = () => {
      if (plugins.available)
        plugins
          .appearance()
          .then(setPluginAppearance)
          .catch(() => setPluginAppearance(null));
    };
    refresh();
    let unlisten: (() => void) | undefined;
    onPluginsChanged(refresh)
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => undefined);
    return () => unlisten?.();
  }, []);

  const appearanceKey = pluginAppearance
    ? `${pluginAppearance.pluginId}/${pluginAppearance.version}/${pluginAppearance.revision}`
    : "";
  const activeAppearance =
    appearanceFailure?.key === appearanceKey ? null : pluginAppearance;

  return {
    pluginAppearance,
    activeAppearance,
    appearanceKey,
    failureMessage:
      appearanceFailure?.key === appearanceKey
        ? appearanceFailure.message
        : undefined,
    reportError: (message: string) =>
      setAppearanceFailure({ key: appearanceKey, message }),
  };
}

export function useThemeSync() {
  const theme = useChat((s) => s.theme);
  const actualTheme: "light" | "dark" =
    theme === "system"
      ? window.matchMedia("(prefers-color-scheme: dark)").matches
        ? "dark"
        : "light"
      : theme;

  useEffect(() => {
    document.documentElement.dataset.theme = actualTheme;
    const listener = () => {
      if (useChat.getState().theme === "system")
        document.documentElement.dataset.theme = window.matchMedia(
          "(prefers-color-scheme: dark)",
        ).matches
          ? "dark"
          : "light";
    };
    const mql = window.matchMedia("(prefers-color-scheme: dark)");
    mql.addEventListener("change", listener);
    return () => mql.removeEventListener("change", listener);
  }, [actualTheme]);

  return actualTheme;
}

export function useCodexTaskSync(currentBotId: string) {
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let cancelled = false;
    void bridge
      .listenCodexTaskChanged(
        (payload) => void useChat.getState().handleCodexTaskChanged(payload),
      )
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch((error) => useChat.setState({ error: String(error) }));
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    void useChat.getState().loadCodexTasks();
    const timer = window.setInterval(
      () => void useChat.getState().loadCodexTasks(),
      2000,
    );
    return () => window.clearInterval(timer);
  }, [currentBotId]);
}
