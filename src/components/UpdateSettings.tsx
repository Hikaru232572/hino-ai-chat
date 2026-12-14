import { useEffect, useState } from "react";
import {
  AlertTriangle,
  ArrowUpCircle,
  Check,
  ExternalLink,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { version as pkgVersion } from "../../package.json";
import { bridge, desktop } from "../bridge";
import { t } from "../i18n/messages";
import { useChat } from "../state/chat";
import { useLocale } from "../state/locale";
import type {
  AppUpdateCheckResult,
  AppUpdateConfig,
  AppUpdateDownloadProgress,
  SdkUpdateProgress,
  SdkUpdateStatus,
} from "../types";

export interface UpdateSettingsProps {
  initialSdkStatus?: SdkUpdateStatus | null;
  initialAppConfig?: AppUpdateConfig | null;
  initialAppCheck?: AppUpdateCheckResult | null;
}

function formatBytes(bytes: number | null | undefined): string {
  if (!bytes || bytes <= 0) return "";
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${bytes} B`;
}

export default function UpdateSettings({
  initialSdkStatus = null,
  initialAppConfig = null,
  initialAppCheck = null,
}: UpdateSettingsProps) {
  const locale = useLocale((s) => s.locale);
  const activeRun = useChat(
    (s) => !!s.active || Object.keys(s.activeRuns).length > 0,
  );

  // Module 1: Claude Agent SDK
  const [sdkStatus, setSdkStatus] = useState<SdkUpdateStatus | null>(
    initialSdkStatus,
  );
  const [sdkBusy, setSdkBusy] = useState(false);
  const [sdkInstalling, setSdkInstalling] = useState(false);
  const [sdkProgress, setSdkProgress] = useState<SdkUpdateProgress | null>(
    null,
  );
  const [sdkError, setSdkError] = useState("");
  const [sdkNotice, setSdkNotice] = useState("");

  // Module 2: Hino Desktop App (GitHub Releases)
  const [appConfig, setAppConfig] = useState<AppUpdateConfig>(
    initialAppConfig ?? {
      githubRepo: "Hikaru232572/hino-ai-chat",
      mirrorPrefix: "",
      autoCheckOnStart: true,
    },
  );
  const [appCheck, setAppCheck] = useState<AppUpdateCheckResult | null>(
    initialAppCheck,
  );
  const [appSaving, setAppSaving] = useState(false);
  const [appChecking, setAppChecking] = useState(false);
  const [appDownloading, setAppDownloading] = useState(false);
  const [appProgress, setAppProgress] =
    useState<AppUpdateDownloadProgress | null>(null);
  const [appError, setAppError] = useState("");
  const [appNotice, setAppNotice] = useState("");

  useEffect(() => {
    if (!desktop) return;
    let cancelled = false;
    void Promise.all([
      bridge.getSdkUpdateStatus(),
      bridge.getAppUpdateConfig(),
    ])
      .then(([sdk, cfg]) => {
        if (cancelled) return;
        if (sdk) setSdkStatus(sdk);
        if (cfg) {
          setAppConfig(cfg);
          if (cfg.githubRepo && cfg.autoCheckOnStart) {
            setAppChecking(true);
            void bridge
              .checkAppUpdate()
              .then((res) => {
                if (!cancelled && res) setAppCheck(res);
              })
              .catch(() => undefined)
              .finally(() => {
                if (!cancelled) setAppChecking(false);
              });
          }
        }
      })
      .catch((err) => {
        if (!cancelled) setSdkError(String(err));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const handleCheckSdk = async () => {
    setSdkError("");
    setSdkNotice("");
    setSdkBusy(true);
    try {
      const next = await bridge.checkSdkUpdate();
      if (next) {
        setSdkStatus(next);
        setSdkNotice(
          next.hasUpdate && next.latestVersion
            ? `${t(locale, "updates.sdkAvailable")}: v${next.latestVersion}`
            : t(locale, "updates.sdkUpToDate"),
        );
      }
    } catch (err) {
      setSdkError(String(err));
    } finally {
      setSdkBusy(false);
    }
  };

  const handleInstallSdk = async () => {
    setSdkError("");
    setSdkNotice("");
    setSdkInstalling(true);
    setSdkProgress({
      stage: "checking",
      percent: 5,
      message: t(locale, "updates.sdkUpdating"),
      version: sdkStatus?.latestVersion ?? null,
    });
    try {
      const next = await bridge.installSdkUpdate((progress) => {
        setSdkProgress(progress);
      });
      setSdkStatus(next);
      setSdkNotice(`Claude Agent SDK v${next.activeVersion}`);
    } catch (err) {
      setSdkError(String(err));
    } finally {
      setSdkInstalling(false);
    }
  };

  const handleRollbackSdk = async () => {
    setSdkError("");
    setSdkNotice("");
    setSdkBusy(true);
    try {
      const next = await bridge.rollbackSdkToBundled();
      if (next) {
        setSdkStatus(next);
        setSdkProgress(null);
        setSdkNotice(
          `${t(locale, "updates.sdkBundled")} v${next.bundledVersion}`,
        );
      }
    } catch (err) {
      setSdkError(String(err));
    } finally {
      setSdkBusy(false);
    }
  };

  const handleSaveAppConfig = async () => {
    setAppError("");
    setAppNotice("");
    setAppSaving(true);
    try {
      const saved = await bridge.saveAppUpdateConfig(appConfig);
      setAppConfig(saved);
      setAppNotice(t(locale, "updates.appSaved"));
      if (saved.githubRepo) {
        setAppChecking(true);
        try {
          const check = await bridge.checkAppUpdate();
          if (check) setAppCheck(check);
        } finally {
          setAppChecking(false);
        }
      } else {
        setAppCheck(null);
      }
    } catch (err) {
      setAppError(String(err));
    } finally {
      setAppSaving(false);
    }
  };

  const handleCheckApp = async () => {
    setAppError("");
    setAppNotice("");
    setAppChecking(true);
    try {
      const res = await bridge.checkAppUpdate();
      if (res) {
        setAppCheck(res);
        if (res.state === "upToDate") {
          setAppNotice(t(locale, "updates.appUpToDate"));
        }
      }
    } catch (err) {
      setAppError(String(err));
    } finally {
      setAppChecking(false);
    }
  };

  const handleDownloadAndInstallApp = async () => {
    if (!appCheck?.assetUrl || !appCheck.assetName || !appCheck.latestVersion) {
      return;
    }
    setAppError("");
    setAppNotice("");
    setAppDownloading(true);
    setAppProgress({
      stage: "downloading",
      downloadedBytes: 0,
      totalBytes: appCheck.assetSize ?? null,
      percent: 0,
      message: t(locale, "updates.appDownloading"),
    });
    try {
      await bridge.downloadAndInstallAppUpdate(
        {
          assetUrl: appCheck.assetUrl,
          assetName: appCheck.assetName,
          expectedSha256: appCheck.sha256,
          version: appCheck.latestVersion,
        },
        (progress) => setAppProgress(progress),
      );
    } catch (err) {
      setAppError(String(err));
      setAppDownloading(false);
    }
  };

  const currentAppVersion = appCheck?.currentVersion ?? pkgVersion;
  const sdkIsOverride = sdkStatus?.activeSource === "override";

  return (
    <section className="v2-settings-pane">
      <div className="v2-pane-header">
        <span className="mono-label v2-pane-tag">
          {t(locale, "updates.eyebrow")}
        </span>
        <h3 className="prompt-serif v2-pane-title">
          {t(locale, "updates.title")}
        </h3>
        <p className="v2-pane-sub">{t(locale, "updates.sub")}</p>
      </div>

      {activeRun && (
        <div className="v2-magpie-alert" role="status">
          <AlertTriangle size={14} />
          <span>{t(locale, "updates.busyHint")}</span>
        </div>
      )}

      {/* Card 1: Claude Agent SDK Runtime Safe Hot-Updater */}
      <div className="v2-form-card v2-update-card">
        <div className="v2-magpie-status-top">
          <div className="v2-magpie-status-left">
            <span
              className={`v2-magpie-beacon ${
                sdkStatus?.hasUpdate
                  ? "is-idle"
                  : sdkStatus
                    ? "is-connected"
                    : "is-idle"
              }`}
              aria-hidden="true"
            />
            <div className="v2-magpie-status-copy">
              <div className="v2-magpie-status-headline">
                <strong>{t(locale, "updates.sdkTitle")}</strong>
                {sdkStatus && (
                  <span
                    className={`v2-update-pill ${sdkIsOverride ? "is-accent" : ""}`}
                  >
                    {sdkIsOverride
                      ? t(locale, "updates.sdkOverride")
                      : t(locale, "updates.sdkBundled")}
                  </span>
                )}
              </div>
              <small className="v2-magpie-status-url">
                {sdkStatus
                  ? `${t(locale, "updates.sdkActiveLabel")} v${sdkStatus.activeVersion} · ${t(locale, "updates.sdkBundledLabel")} v${sdkStatus.bundledVersion}${
                      sdkStatus.latestVersion
                        ? ` · Latest v${sdkStatus.latestVersion}`
                        : ""
                    }`
                  : "Claude Agent SDK"}
              </small>
            </div>
          </div>

          <div className="v2-magpie-head-actions">
            <button
              type="button"
              className="v2-btn-ghost"
              disabled={!desktop || sdkBusy || sdkInstalling}
              onClick={() => void handleCheckSdk()}
            >
              <RefreshCw size={13} />
              <span>
                {sdkBusy
                  ? t(locale, "updates.sdkChecking")
                  : t(locale, "updates.sdkCheck")}
              </span>
            </button>
            {sdkStatus?.hasUpdate && (
              <button
                type="button"
                className="v2-pill-cta"
                disabled={!desktop || sdkBusy || sdkInstalling || activeRun}
                onClick={() => void handleInstallSdk()}
              >
                <Sparkles size={13} />
                <span>
                  {sdkInstalling
                    ? t(locale, "updates.sdkUpdating")
                    : t(locale, "updates.sdkInstall")}
                </span>
              </button>
            )}
            {sdkIsOverride && (
              <button
                type="button"
                className="v2-btn-ghost"
                disabled={!desktop || sdkBusy || sdkInstalling || activeRun}
                onClick={() => void handleRollbackSdk()}
              >
                <RotateCcw size={13} />
                <span>{t(locale, "updates.sdkRollback")}</span>
              </button>
            )}
          </div>
        </div>

        {sdkStatus?.lastFallbackReason && (
          <div className="v2-magpie-alert" role="alert">
            <AlertTriangle size={13.5} />
            <span>{sdkStatus.lastFallbackReason}</span>
          </div>
        )}

        {sdkProgress && (
          <div className="v2-update-progress" role="status">
            <div className="v2-update-progress-head">
              <span>{sdkProgress.message}</span>
              <span className="mono-label">{sdkProgress.percent}%</span>
            </div>
            <div className="v2-update-track">
              <span
                className="v2-update-fill"
                style={{ width: `${Math.min(100, Math.max(4, sdkProgress.percent))}%` }}
              />
            </div>
          </div>
        )}

        {sdkError && (
          <p className="form-error" role="alert">
            <AlertTriangle size={14} /> {sdkError}
          </p>
        )}
        {sdkNotice && (
          <p className="v2-plugin-notice" role="status">
            <Check size={14} />
            <span>{sdkNotice}</span>
          </p>
        )}

        <div className="v2-update-safe-note">
          <ShieldCheck size={13.5} />
          <span>{t(locale, "updates.sdkSafeNote")}</span>
        </div>
      </div>

      {/* Card 2: Hino Desktop App GitHub Releases Updater */}
      <div className="v2-form-card v2-update-card">
        <div className="v2-magpie-status-top">
          <div className="v2-magpie-status-left">
            <span
              className={`v2-magpie-beacon ${
                appCheck?.state === "updateAvailable"
                  ? "is-idle"
                  : appCheck?.state === "upToDate"
                    ? "is-connected"
                    : "is-idle"
              }`}
              aria-hidden="true"
            />
            <div className="v2-magpie-status-copy">
              <div className="v2-magpie-status-headline">
                <strong>{t(locale, "updates.appTitle")}</strong>
                <span className="v2-magpie-ver">v{currentAppVersion}</span>
                {appCheck?.state === "updateAvailable" &&
                  appCheck.latestVersion && (
                    <span className="v2-update-pill is-accent">
                      {t(locale, "updates.appAvailable")} v
                      {appCheck.latestVersion}
                    </span>
                  )}
              </div>
              <small className="v2-magpie-status-url">
                {appConfig.githubRepo
                  ? `github.com/${appConfig.githubRepo}`
                  : t(locale, "updates.appCurrent")}
              </small>
            </div>
          </div>

          <div className="v2-magpie-head-actions">
            <button
              type="button"
              className="v2-btn-ghost"
              disabled={
                !desktop ||
                appChecking ||
                appDownloading ||
                !appConfig.githubRepo.trim()
              }
              onClick={() => void handleCheckApp()}
            >
              <RefreshCw size={13} />
              <span>
                {appChecking
                  ? t(locale, "updates.appChecking")
                  : t(locale, "updates.appCheck")}
              </span>
            </button>
          </div>
        </div>

        {(!appConfig.githubRepo.trim() || appCheck?.state === "unconfigured") && (
          <p className="v2-field-hint">{t(locale, "updates.appUnconfigured")}</p>
        )}

        {appCheck?.state === "updateAvailable" && (
          <div className="v2-update-release-box">
            <div className="v2-update-release-head">
              <strong>
                {appCheck.releaseName ?? `v${appCheck.latestVersion}`}
              </strong>
              {appCheck.assetSize ? (
                <span className="mono-label">
                  {formatBytes(appCheck.assetSize)}
                </span>
              ) : null}
            </div>
            {appCheck.releaseNotes && (
              <pre className="v2-update-release-notes">
                {appCheck.releaseNotes}
              </pre>
            )}
            <div className="v2-automation-actions">
              {appCheck.assetUrl && appCheck.assetName && (
                <button
                  type="button"
                  className="v2-pill-cta"
                  disabled={!desktop || appDownloading || activeRun}
                  onClick={() => void handleDownloadAndInstallApp()}
                >
                  <ArrowUpCircle size={14} />
                  <span>
                    {appDownloading
                      ? t(locale, "updates.appDownloading")
                      : t(locale, "updates.appInstall")}
                  </span>
                </button>
              )}
              {appCheck.releaseUrl && (
                <button
                  type="button"
                  className="v2-btn-ghost"
                  disabled={!desktop}
                  onClick={() =>
                    void bridge.openExternalUrl(appCheck.releaseUrl!)
                  }
                >
                  <ExternalLink size={13} />
                  <span>{t(locale, "updates.appOpenRelease")}</span>
                </button>
              )}
            </div>
          </div>
        )}

        {appProgress && (
          <div className="v2-update-progress" role="status">
            <div className="v2-update-progress-head">
              <span>{appProgress.message}</span>
              <span className="mono-label">
                {appProgress.totalBytes
                  ? `${formatBytes(appProgress.downloadedBytes)} / ${formatBytes(appProgress.totalBytes)} (${appProgress.percent}%)`
                  : formatBytes(appProgress.downloadedBytes)}
              </span>
            </div>
            <div className="v2-update-track">
              <span
                className="v2-update-fill"
                style={{ width: `${Math.min(100, Math.max(4, appProgress.percent))}%` }}
              />
            </div>
          </div>
        )}

        <div className="v2-form-grid">
          <label className="v2-field">
            <span>
              {t(locale, "updates.appRepoLabel")}{" "}
              <em className="v2-field-opt">{t(locale, "updates.appRepoOpt")}</em>
            </span>
            <input
              className="v2-mono-input"
              value={appConfig.githubRepo}
              onChange={(e) =>
                setAppConfig((prev) => ({
                  ...prev,
                  githubRepo: e.target.value,
                }))
              }
              placeholder={t(locale, "updates.appRepoPlaceholder")}
              autoCapitalize="off"
              spellCheck={false}
            />
          </label>
          <label className="v2-field">
            <span>
              {t(locale, "updates.appMirrorLabel")}{" "}
              <em className="v2-field-opt">
                {t(locale, "updates.appMirrorOpt")}
              </em>
            </span>
            <input
              className="v2-mono-input"
              value={appConfig.mirrorPrefix}
              onChange={(e) =>
                setAppConfig((prev) => ({
                  ...prev,
                  mirrorPrefix: e.target.value,
                }))
              }
              placeholder={t(locale, "updates.appMirrorPlaceholder")}
              autoCapitalize="off"
              spellCheck={false}
            />
          </label>
        </div>

        <div className="v2-magpie-form-footer">
          <label className="v2-wardrobe-toggle v2-plugin-switch">
            <input
              type="checkbox"
              checked={appConfig.autoCheckOnStart}
              onChange={(e) =>
                setAppConfig((prev) => ({
                  ...prev,
                  autoCheckOnStart: e.target.checked,
                }))
              }
            />
            <span className="v2-switch-track" aria-hidden="true">
              <span className="v2-switch-thumb" />
            </span>
            <span>{t(locale, "updates.appAutoCheck")}</span>
          </label>
          <button
            type="button"
            className="v2-btn-ink"
            disabled={!desktop || appSaving || appDownloading}
            onClick={() => void handleSaveAppConfig()}
          >
            {t(locale, "updates.appSave")}
          </button>
        </div>

        {appError && (
          <p className="form-error" role="alert">
            <AlertTriangle size={14} /> {appError}
          </p>
        )}
        {appNotice && (
          <p className="v2-plugin-notice" role="status">
            <Check size={14} />
            <span>{appNotice}</span>
          </p>
        )}

        <div className="v2-update-safe-note">
          <ShieldCheck size={13.5} />
          <span>{t(locale, "updates.appSafeNote")}</span>
        </div>
      </div>
    </section>
  );
}
