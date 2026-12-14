import { useEffect, useRef, useState } from "react";
import { Database } from "lucide-react";
import { t } from "../../i18n/messages";
import type { AppLocale } from "../../state/locale";
import type { ConversationUsage } from "../../types";

export function formatCompactTokens(value: number): string {
  if (value >= 1_000_000) {
    const m = value / 1_000_000;
    return `${Number.isInteger(m) ? m : Number(m.toFixed(1))}M`;
  }
  if (value >= 1_000) {
    const k = value / 1_000;
    return `${k >= 100 ? Math.round(k) : Number(k.toFixed(1))}K`;
  }
  return String(Math.round(value));
}

export function formatExactTokens(value: number): string {
  return `${Math.round(value).toLocaleString("en-US")} tok`;
}

export interface UsageSummary {
  totalTokens: number;
  promptTotal: number;
  cacheHitPct: number | null;
  contextPct: number | null;
}

export function summarizeUsage(usage: ConversationUsage | null | undefined): UsageSummary {
  if (!usage) {
    return { totalTokens: 0, promptTotal: 0, cacheHitPct: null, contextPct: null };
  }
  const promptTotal =
    usage.inputTokens + usage.cacheReadTokens + usage.cacheCreationTokens;
  const totalTokens = promptTotal + usage.outputTokens;
  const cacheHitPct =
    promptTotal > 0 && (usage.cacheReadTokens > 0 || usage.cacheCreationTokens > 0)
      ? Math.round((usage.cacheReadTokens / promptTotal) * 100)
      : null;
  const contextPct =
    usage.contextWindow && usage.contextWindow > 0
      ? Math.min(100, Math.round((usage.contextUsed / usage.contextWindow) * 100))
      : null;
  return { totalTokens, promptTotal, cacheHitPct, contextPct };
}

type PanelId = "tokens" | "context" | null;

export default function ComposerUsageWidgets({
  locale,
  usage,
  visible,
}: {
  locale: AppLocale;
  usage: ConversationUsage | null | undefined;
  visible: boolean;
}) {
  const [hovered, setHovered] = useState<PanelId>(null);
  const [pinned, setPinned] = useState<PanelId>(null);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!pinned) return;
    const onPointerDown = (event: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) {
        setPinned(null);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setPinned(null);
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [pinned]);

  if (!visible) return null;

  const openPanel = pinned ?? hovered;
  const summary = summarizeUsage(usage);
  const pct = summary.contextPct ?? 0;
  const radius = 6;
  const circumference = 2 * Math.PI * radius;
  const dashOffset = circumference * (1 - pct / 100);
  const ringTone =
    pct >= 90 ? "is-danger" : pct >= 75 ? "is-warn" : "is-normal";

  const contextWindow = usage?.contextWindow ?? null;
  const sysTokens = usage?.systemTokens ?? null;
  const toolTokens = usage?.toolTokens ?? null;
  const msgTokens = usage?.messageTokens ?? null;
  const hasBreakdown =
    sysTokens !== null || toolTokens !== null || msgTokens !== null;
  const barDenominator =
    contextWindow && contextWindow > 0
      ? contextWindow
      : Math.max(1, (sysTokens ?? 0) + (toolTokens ?? 0) + (msgTokens ?? 0));
  const segPct = (n: number | null) =>
    n && n > 0 ? Math.max(1.2, Math.min(100, (n / barDenominator) * 100)) : 0;

  return (
    <div className="v2-usage-widgets" ref={rootRef}>
      {/* Token Usage Icon + Popover */}
      <div
        className="v2-usage-anchor"
        onMouseEnter={() => setHovered("tokens")}
        onMouseLeave={() => setHovered((cur) => (cur === "tokens" ? null : cur))}
      >
        <button
          type="button"
          className={`v2-usage-icon-btn ${openPanel === "tokens" ? "is-open" : ""}`}
          aria-label={t(locale, "usage.tokenTitle")}
          aria-expanded={openPanel === "tokens"}
          onClick={() =>
            setPinned((cur) => (cur === "tokens" ? null : "tokens"))
          }
        >
          <Database size={14} />
        </button>

        {openPanel === "tokens" && (
          <div
            className="v2-usage-popover"
            role="dialog"
            aria-label={t(locale, "usage.tokenTitle")}
          >
            <div className="v2-usage-pop-head">
              <span className="v2-usage-pop-title">
                <Database size={13} />
                <span>{t(locale, "usage.tokenTitle")}</span>
              </span>
              <strong className="v2-usage-pop-total tabular-nums">
                {usage ? formatExactTokens(summary.totalTokens) : "—"}
              </strong>
            </div>

            {usage && summary.totalTokens > 0 ? (
              <div className="v2-usage-rows">
                {summary.cacheHitPct !== null && (
                  <div className="v2-usage-row">
                    <span>{t(locale, "usage.cacheHit")}</span>
                    <span className="v2-usage-val tabular-nums">
                      {summary.cacheHitPct}%
                    </span>
                  </div>
                )}
                <div className="v2-usage-row">
                  <span>{t(locale, "usage.uncachedInput")}</span>
                  <span className="v2-usage-val tabular-nums">
                    {formatExactTokens(usage.inputTokens)}
                  </span>
                </div>
                {usage.cacheReadTokens > 0 && (
                  <div className="v2-usage-row">
                    <span>{t(locale, "usage.cacheRead")}</span>
                    <span className="v2-usage-val tabular-nums">
                      {formatExactTokens(usage.cacheReadTokens)}
                    </span>
                  </div>
                )}
                {usage.cacheCreationTokens > 0 && (
                  <div className="v2-usage-row">
                    <span>{t(locale, "usage.cacheWrite")}</span>
                    <span className="v2-usage-val tabular-nums">
                      {formatExactTokens(usage.cacheCreationTokens)}
                    </span>
                  </div>
                )}
                <div className="v2-usage-row">
                  <span>{t(locale, "usage.output")}</span>
                  <span className="v2-usage-val tabular-nums">
                    {formatExactTokens(usage.outputTokens)}
                  </span>
                </div>
              </div>
            ) : (
              <p className="v2-usage-empty">{t(locale, "usage.empty")}</p>
            )}
          </div>
        )}
      </div>

      {/* Context Usage Circular Ring Icon + Popover */}
      <div
        className="v2-usage-anchor"
        onMouseEnter={() => setHovered("context")}
        onMouseLeave={() =>
          setHovered((cur) => (cur === "context" ? null : cur))
        }
      >
        <button
          type="button"
          className={`v2-usage-icon-btn ${openPanel === "context" ? "is-open" : ""}`}
          aria-label={t(locale, "usage.contextTitle")}
          aria-expanded={openPanel === "context"}
          onClick={() =>
            setPinned((cur) => (cur === "context" ? null : "context"))
          }
        >
          <svg
            className={`v2-ctx-ring ${ringTone}`}
            width="16"
            height="16"
            viewBox="0 0 16 16"
            aria-hidden="true"
          >
            <circle
              className="v2-ctx-ring-track"
              cx="8"
              cy="8"
              r={radius}
              fill="none"
              strokeWidth="1.8"
            />
            {pct > 0 && (
              <circle
                className="v2-ctx-ring-fill"
                cx="8"
                cy="8"
                r={radius}
                fill="none"
                strokeWidth="1.8"
                strokeLinecap="round"
                strokeDasharray={circumference}
                strokeDashoffset={dashOffset}
                transform="rotate(-90 8 8)"
              />
            )}
          </svg>
        </button>

        {openPanel === "context" && (
          <div
            className="v2-usage-popover"
            role="dialog"
            aria-label={t(locale, "usage.contextTitle")}
          >
            <div className="v2-usage-pop-head">
              <span className="v2-usage-pop-title">
                <span>{t(locale, "usage.contextUsed")}</span>
                <strong className="v2-usage-pop-pct tabular-nums">
                  {summary.contextPct !== null ? `${summary.contextPct}%` : "—"}
                </strong>
              </span>
              <strong className="v2-usage-pop-total tabular-nums">
                {usage && usage.contextUsed > 0
                  ? contextWindow
                    ? `~${formatCompactTokens(usage.contextUsed)} / ${formatCompactTokens(contextWindow)}`
                    : `~${formatCompactTokens(usage.contextUsed)}`
                  : "—"}
              </strong>
            </div>

            {usage && usage.contextUsed > 0 ? (
              <>
                <div className="v2-ctx-bar" aria-hidden="true">
                  {hasBreakdown ? (
                    <>
                      {segPct(sysTokens) > 0 && (
                        <span
                          className="v2-ctx-seg is-sys"
                          style={{ width: `${segPct(sysTokens)}%` }}
                        />
                      )}
                      {segPct(toolTokens) > 0 && (
                        <span
                          className="v2-ctx-seg is-tools"
                          style={{ width: `${segPct(toolTokens)}%` }}
                        />
                      )}
                      {segPct(msgTokens) > 0 && (
                        <span
                          className="v2-ctx-seg is-msgs"
                          style={{ width: `${segPct(msgTokens)}%` }}
                        />
                      )}
                    </>
                  ) : (
                    <span
                      className="v2-ctx-seg is-msgs"
                      style={{ width: `${Math.max(2, pct)}%` }}
                    />
                  )}
                </div>

                {hasBreakdown && (
                  <div className="v2-usage-rows">
                    {sysTokens !== null && (
                      <div className="v2-usage-row">
                        <span className="v2-usage-legend">
                          <i className="v2-usage-swatch is-sys" />
                          <span>{t(locale, "usage.systemPrompt")}</span>
                        </span>
                        <span className="v2-usage-val tabular-nums">
                          ~{formatCompactTokens(sysTokens)}
                        </span>
                      </div>
                    )}
                    {toolTokens !== null && toolTokens > 0 && (
                      <div className="v2-usage-row">
                        <span className="v2-usage-legend">
                          <i className="v2-usage-swatch is-tools" />
                          <span>{t(locale, "usage.toolDefs")}</span>
                        </span>
                        <span className="v2-usage-val tabular-nums">
                          ~{formatCompactTokens(toolTokens)}
                        </span>
                      </div>
                    )}
                    {msgTokens !== null && (
                      <div className="v2-usage-row">
                        <span className="v2-usage-legend">
                          <i className="v2-usage-swatch is-msgs" />
                          <span>{t(locale, "usage.messages")}</span>
                        </span>
                        <span className="v2-usage-val tabular-nums">
                          ~{formatCompactTokens(msgTokens)}
                        </span>
                      </div>
                    )}
                  </div>
                )}
              </>
            ) : (
              <p className="v2-usage-empty">{t(locale, "usage.empty")}</p>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
