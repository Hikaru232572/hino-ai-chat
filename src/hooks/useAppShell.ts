import { useEffect, useRef, useState } from "react";
import { bridge, desktop } from "../bridge";
import {
  onPluginsChanged,
  plugins,
  type AppearanceSnapshot,
} from "../plugins/host";
import { draftKey, useChat } from "../state/chat";
import type { AgentModel, MagpieStatus } from "../types";

export function useAgentModels(settingsOpen: boolean) {
  const s = useChat();
  const [agentModels, setAgentModels] = useState<AgentModel[]>([]);
  const [hinoCoreModelId, setHinoCoreModelId] = useState<string | null>(null);
  const [magpieStatus, setMagpieStatus] = useState<MagpieStatus | null>(null);
  const [magpieLoading, setMagpieLoading] = useState(false);
  const scope = draftKey(s.currentBotId, s.current);
  const [pending, setPending] = useState<Record<string, boolean>>({});
  const modelBusy = !!pending[scope];
  const initialized = useRef<Promise<void> | null>(null);

  useEffect(() => {
    if (!initialized.current) initialized.current = s.init();
    if (!desktop || settingsOpen) return;
    void initialized.current
      .then(() => Promise.all([bridge.listAgentModels(), bridge.getHinoCoreModel()]))
      .then(async ([models, coreId]) => {
        setHinoCoreModelId(coreId);
        setAgentModels(models);
        const ids = new Set(
          models.filter((m) => m.agentCompatible).map((m) => m.id),
        );
        useChat.setState((state) => ({
          draftAgentModels: Object.fromEntries(
            Object.entries(state.draftAgentModels).filter(([, id]) =>
              ids.has(id),
            ),
          ),
          conversations: state.conversations.map((c) =>
            c.agentModelId && !ids.has(c.agentModelId)
              ? { ...c, agentModelId: null }
              : c,
          ),
        }));
        if (models.some((m) => m.provider === "magpie")) {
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

  const choose = async (
    modelId: string,
    magpie?: { effort: string | null },
  ) => {
    const conversation = s.current;
    if (modelBusy || (conversation ? s.activeRuns[conversation] : s.active))
      return;
    setPending((prev) => ({ ...prev, [scope]: true }));
    try {
      let entryId = modelId;
      if (magpie) {
        const saved = await bridge.selectMagpieModel(
          modelId,
          magpie.effort,
          conversation,
          !conversation,
        );
        entryId = saved.id;
        setAgentModels((prev) => [
          ...prev.filter((m) => m.id !== saved.id),
          saved,
        ]);
      } else if (conversation) {
        await bridge.setConversationAgentModel(conversation, entryId);
      }
      useChat.setState((state) =>
        conversation
          ? {
              mutationVersion: state.mutationVersion + 1,
              conversations: state.conversations.map((c) =>
                c.id === conversation ? { ...c, agentModelId: entryId } : c,
              ),
            }
          : {
              draftAgentModels: { ...state.draftAgentModels, [scope]: entryId },
            },
      );
    } catch (error) {
      useChat.setState({ error: String(error) });
    } finally {
      setPending((prev) => ({ ...prev, [scope]: false }));
    }
  };

  return {
    agentModels,
    hinoCoreModelId,
    magpieStatus,
    magpieLoading,
    modelBusy,
    refreshMagpie,
    activateAgentModel: (modelId: string) => void choose(modelId),
    selectMagpieModel: (modelId: string, effort: string | null) =>
      void choose(modelId, { effort }),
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

export function useDelegationSync(parentId: string | null) {
  useEffect(() => {
    if (!desktop) return;
    let disposed = false;
    const cleanup: (() => void)[] = [];
    const loadCurrent = () => {
      const state = useChat.getState();
      const conversation = state.conversations.find((entry) => entry.id === state.current);
      if (conversation?.botId === "hino" && conversation.sessionKind === "hino_personal")
        void state.loadDelegation(conversation.id);
    };
    const listeners = [
      bridge.listenDelegatedChat((event) => useChat.getState().receiveDelegatedChat(event)),
      bridge.listenAutomationChat((event) => useChat.getState().receiveBackgroundChat(event)),
      bridge.listenAutomationError((error) => useChat.setState({ error })),
      bridge.listenDelegatedTasks((id) => void useChat.getState().loadDelegation(id)),
      bridge.listenMemoryCandidates((bot) => { if (bot === "hino") loadCurrent(); }),
    ];
    for (const listener of listeners) {
      void listener.then((stop) => {
        if (disposed) stop();
        else cleanup.push(stop);
      }).catch((error) => { if (!disposed) useChat.setState({ error: String(error) }); });
    }
    void Promise.allSettled(listeners).then(() => { if (!disposed) loadCurrent(); });
    return () => {
      disposed = true;
      cleanup.forEach((stop) => stop());
    };
  }, []);

  useEffect(() => {
    if (parentId) void useChat.getState().loadDelegation(parentId);
  }, [parentId]);
}
