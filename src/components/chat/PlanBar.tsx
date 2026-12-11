import { useMemo, useState } from "react";
import { Check, ChevronDown, Circle, Loader2 } from "lucide-react";
import type { Message } from "../../types";

interface PlanStep {
  id: string;
  label: string;
  status: "done" | "running" | "pending";
}

function extractPlanSteps(messages: Message[]): PlanStep[] {
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const blocks = messages[i].blocks ?? [];
    for (let j = blocks.length - 1; j >= 0; j -= 1) {
      const block = blocks[j];
      if (block.kind !== "plan") continue;
      const rawSteps = Array.isArray(block.payload.steps)
        ? block.payload.steps
        : Array.isArray(block.payload.todos)
          ? block.payload.todos
          : null;
      if (rawSteps && rawSteps.length > 0) {
        return rawSteps
          .map((item, idx) => {
            if (typeof item === "string") {
              return { id: `${block.id}-${idx}`, label: item, status: "pending" as const };
            }
            if (item && typeof item === "object") {
              const obj = item as Record<string, unknown>;
              const label = String(obj.content ?? obj.title ?? obj.label ?? "").trim();
              if (!label) return null;
              const rawStatus = String(obj.status ?? "").toLowerCase();
              const status: PlanStep["status"] =
                rawStatus === "completed" || rawStatus === "done"
                  ? "done"
                  : rawStatus === "in_progress" || rawStatus === "running"
                    ? "running"
                    : "pending";
              return { id: `${block.id}-${idx}`, label, status };
            }
            return null;
          })
          .filter((item): item is PlanStep => item !== null);
      }
      const planText =
        typeof block.payload.plan === "string"
          ? block.payload.plan
          : typeof block.payload.text === "string"
            ? block.payload.text
            : "";
      if (planText.trim()) {
        const lines = planText
          .split(/\r?\n/)
          .map((l) => l.trim())
          .filter((l) => /^([-*•]|\d+\.)\s+/.test(l))
          .slice(0, 12);
        if (lines.length > 0) {
          return lines.map((line, idx) => {
            const done = /^[-*•]\s+\[[xX]\]/.test(line);
            const label = line
              .replace(/^([-*•]|\d+\.)\s+(\[[ xX]\]\s*)?/, "")
              .trim();
            return {
              id: `${block.id}-l-${idx}`,
              label,
              status: done ? "done" : "pending",
            };
          });
        }
      }
    }
  }
  return [];
}

export default function PlanBar({
  messages,
  running,
}: {
  messages: Message[];
  running: boolean;
}) {
  const steps = useMemo(() => extractPlanSteps(messages), [messages]);
  const [open, setOpen] = useState(false);

  if (steps.length === 0) return null;

  const doneCount = steps.filter((s) => s.status === "done").length;
  const activeStep = steps.find((s) => s.status === "running");
  const pct = Math.round((doneCount / steps.length) * 100);

  return (
    <div className="v2-plan-bar-wrap">
      <div className="v2-plan-bar">
        <button
          type="button"
          className="v2-plan-head"
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
        >
          <span className="v2-plan-head-left">
            <span className={`v2-plan-dot ${running ? "is-pulsing" : ""}`} />
            <span className="mono-label v2-plan-tag">PLAN</span>
            <span className="v2-plan-summary">
              {activeStep
                ? `${activeStep.label}（${doneCount}/${steps.length}）`
                : `已完成 ${doneCount}/${steps.length} 步`}
            </span>
          </span>
          <span className="v2-plan-head-right">
            <span className="v2-plan-track" aria-hidden="true">
              <span className="v2-plan-fill" style={{ width: `${pct}%` }} />
            </span>
            <ChevronDown
              size={13}
              className={`v2-plan-chev ${open ? "is-open" : ""}`}
            />
          </span>
        </button>
        {open && (
          <ul className="v2-plan-steps">
            {steps.map((step) => (
              <li
                key={step.id}
                className={`v2-plan-step is-${step.status}`}
              >
                <span className="v2-plan-step-icon">
                  {step.status === "done" ? (
                    <Check size={12} />
                  ) : step.status === "running" ? (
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
