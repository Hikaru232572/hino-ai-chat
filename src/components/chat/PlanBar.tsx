import { useState } from "react";
import { Check, ChevronDown, Circle, Loader2 } from "lucide-react";
import { t } from "../../i18n/messages";
import { useLocale } from "../../state/locale";
import type { Message, MessageBlock } from "../../types";

interface PlanStep {
  id: string;
  label: string;
  activeForm?: string;
  status: "done" | "running" | "pending";
}

function extractPlanSteps(block: MessageBlock): PlanStep[] {
  const { todos, steps, plan, text } = block.payload;
  const list = Array.isArray(todos) ? todos : steps;
  if (Array.isArray(list)) {
    return list.flatMap((item, index): PlanStep[] => {
      const id = String(item?.id ?? index);
      if (typeof item === "string" && item.trim())
        return [{ id, label: item, status: "pending" }];
      const label = item?.content ?? item?.title ?? item?.label;
      if (typeof label !== "string" || !label.trim()) return [];
      const status: PlanStep["status"] =
        item.status === "completed" || item.status === "done"
          ? "done"
          : item.status === "in_progress" || item.status === "running"
            ? "running"
            : "pending";
      return [
        {
          id,
          label,
          status,
          activeForm:
            typeof item.activeForm === "string"
              ? item.activeForm.trim()
              : undefined,
        },
      ];
    });
  }

  const markdown = typeof plan === "string" ? plan : text;
  if (typeof markdown !== "string") return [];
  return markdown
    .split(/\r?\n/)
    .flatMap((line, index): PlanStep[] => {
      const match = line
        .trim()
        .match(/^(?:[-*•]|\d+[.)])\s+(?:\[([ xX])\]\s*)?(.+)$/);
      return match
        ? [
            {
              id: String(index),
              label: match[2],
              status: match[1]?.toLowerCase() === "x" ? "done" : "pending",
            },
          ]
        : [];
    })
    .slice(0, 12);
}

export default function PlanBar({
  messages,
  running,
}: {
  messages: Message[];
  running: boolean;
}) {
  let block: MessageBlock | undefined;
  for (let i = messages.length - 1; i >= 0 && !block; i -= 1) {
    const message = messages[i];
    if (message.role !== "assistant") continue;
    const blocks = message.blocks ?? [];
    for (let j = blocks.length - 1; j >= 0; j -= 1) {
      if (blocks[j].kind === "plan") {
        block = blocks[j];
        break;
      }
    }
  }
  if (!block) return null;
  const steps = extractPlanSteps(block);
  if (!steps.length) return null;
  const doneCount = steps.filter((step) => step.status === "done").length;
  return (
    <PlanDetails
      key={block.id + ":" + (doneCount === steps.length)}
      steps={steps}
      doneCount={doneCount}
      running={running && block.status === "running"}
    />
  );
}

function PlanDetails({
  steps,
  doneCount,
  running,
}: {
  steps: PlanStep[];
  doneCount: number;
  running: boolean;
}) {
  const [open, setOpen] = useState(false);
  const locale = useLocale((state) => state.locale);
  const active = running
    ? steps.find((step) => step.status === "running")
    : undefined;
  const title = t(locale, "plan.title");
  const counts = { done: String(doneCount), total: String(steps.length) };
  const progress = t(locale, "plan.progress", counts);
  const summary =
    active && !open
      ? t(locale, "plan.activeProgress", {
          ...counts,
          action: active.activeForm || active.label,
        })
      : progress;
  const percent = Math.round((doneCount / steps.length) * 100);
  return (
    <div className="v2-plan-bar-wrap">
      <div className="v2-plan-bar">
        <button
          type="button"
          className="v2-plan-head"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          <span className="v2-plan-head-left">
            <span
              className={running ? "v2-plan-dot is-pulsing" : "v2-plan-dot"}
            />
            <span className="mono-label v2-plan-tag">{title}</span>
            <span className="v2-plan-summary">{summary}</span>
          </span>
          <span className="v2-plan-head-right">
            <span
              className="v2-plan-track"
              role="progressbar"
              aria-label={title}
              aria-valuenow={percent}
              aria-valuetext={progress}
            >
              <span className="v2-plan-fill" style={{ width: percent + "%" }} />
            </span>
            <ChevronDown
              size={13}
              className={open ? "v2-plan-chev is-open" : "v2-plan-chev"}
            />
          </span>
        </button>
        {open && (
          <ul className="v2-plan-steps">
            {steps.map((step) => (
              <li key={step.id} className={"v2-plan-step is-" + step.status}>
                <span className="v2-plan-step-icon">
                  {step.status === "done" ? (
                    <Check size={12} />
                  ) : step.status === "running" && running ? (
                    <Loader2 size={12} className="spin" />
                  ) : (
                    <Circle size={11} />
                  )}
                </span>
                <span>{step.label}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
