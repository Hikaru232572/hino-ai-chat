import { useMemo } from "react";
import {
  AlertCircle,
  Brain,
  CheckCircle2,
  Loader2,
  ShieldCheck,
  ShieldX,
  Wrench,
} from "lucide-react";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import { useWorkbench } from "../../state/workbench";
import type { Message, MessageBlock } from "../../types";

const ACTIVITY_KINDS = new Set(["thinking", "tool_call", "approval", "plan"]);

function shortToolName(name: string): string {
  if (name.startsWith("mcp__hino_memory__")) {
    return name.slice("mcp__hino_memory__".length);
  }
  return name;
}

function formatDuration(ms: unknown): string | null {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return null;
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

export interface ActivityTabProps {
  messages: Message[];
}

export default function ActivityTab({ messages }: ActivityTabProps) {
  const locale = useLocale((s) => s.locale);
  const openBlock = useWorkbench((s) => s.openBlock);

  const items = useMemo(() => {
    const out: MessageBlock[] = [];
    for (const m of messages) {
      if (m.role !== "assistant" || !m.blocks?.length) continue;
      for (const b of m.blocks) {
        if (ACTIVITY_KINDS.has(b.kind)) out.push(b);
      }
    }
    return out;
  }, [messages]);

  if (items.length === 0) {
    return (
      <div className="wb-empty-state">
        <p>{t(locale, "wb.noActivityTitle")}</p>
        <small>{t(locale, "wb.noActivitySub")}</small>
      </div>
    );
  }

  return (
    <ul className="wb-activity-list">
      {items.map((block) => {
        const duration = formatDuration(block.payload.durationMs);
        const title =
          block.kind === "thinking"
            ? t(locale, "timeline.thinking")
            : block.kind === "approval"
              ? String(block.payload.title ?? "Approval")
              : shortToolName(String(block.payload.toolName ?? block.kind));
        const subtitle =
          block.kind === "thinking"
            ? String(block.payload.text ?? "").slice(0, 72)
            : block.kind === "approval"
              ? block.payload.autoAllowed
                ? "本会话规则自动允许"
                : block.payload.allow
                  ? "已批准"
                  : "已拒绝"
              : typeof block.payload.input === "object" && block.payload.input
                ? Object.values(
                    block.payload.input as Record<string, unknown>,
                  )
                    .find((v) => typeof v === "string" && v.trim())
                    ?.toString()
                    .slice(0, 72) ?? ""
                : "";

        return (
          <li key={block.id} className={`wb-activity-item status-${block.status}`}>
            <button
              type="button"
              className="wb-activity-btn"
              onClick={() => openBlock(block)}
            >
              <span className="wb-activity-icon">
                {block.status === "running" ? (
                  <Loader2 size={14} className="spin" />
                ) : block.kind === "thinking" ? (
                  <Brain size={14} />
                ) : block.kind === "approval" ? (
                  block.payload.allow ? (
                    <ShieldCheck size={14} />
                  ) : (
                    <ShieldX size={14} />
                  )
                ) : block.status === "error" ? (
                  <AlertCircle size={14} />
                ) : (
                  <Wrench size={14} />
                )}
              </span>
              <span className="wb-activity-body">
                <strong>{title}</strong>
                {subtitle && <small>{subtitle}</small>}
              </span>
              <span className="wb-activity-meta">
                {duration ?? (block.status === "done" ? <CheckCircle2 size={13} /> : null)}
              </span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}
