import { pluginPageUrl, type AppearanceSnapshot } from "../../plugins/host";
import PluginSurface from "../PluginSurface";

export interface PluginBackgroundProps {
  pluginAppearance: AppearanceSnapshot | null;
  activeAppearance: AppearanceSnapshot | null;
  appearanceKey: string;
  failureMessage?: string;
  onSurfaceError: (message: string) => void;
}

export default function PluginBackground({
  pluginAppearance,
  activeAppearance,
  appearanceKey,
  failureMessage,
  onSurfaceError,
}: PluginBackgroundProps) {
  return (
    <>
      {activeAppearance?.kind === "declarative" &&
        activeAppearance.background && (
          <div
            className="plugin-background"
            aria-hidden="true"
            style={{ background: activeAppearance.background }}
          />
        )}
      {activeAppearance?.kind === "surface" &&
        activeAppearance.surfaceEntry && (
          <PluginSurface
            key={appearanceKey}
            pluginId={activeAppearance.pluginId}
            revision={activeAppearance.revision}
            src={pluginPageUrl(
              activeAppearance.pluginId,
              activeAppearance.version,
              activeAppearance.surfaceEntry,
              activeAppearance.revision,
            )}
            mode="background"
            config={activeAppearance.config}
            onError={onSurfaceError}
          />
        )}
      {pluginAppearance && failureMessage && (
        <p className="plugin-appearance-error" role="status">
          {pluginAppearance.pluginName} · {failureMessage}
        </p>
      )}
    </>
  );
}
