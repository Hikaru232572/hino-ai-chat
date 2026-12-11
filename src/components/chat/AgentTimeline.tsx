import { useState } from "react";
import {
  AlertCircle,
  Brain,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Loader2,
  ShieldCheck,
  ShieldX,
  Wrench,
} from "lucide-react";
import { useWorkbench } from "../../state/workbench";
import type { MessageBlock } from "../../types";

const TIMELINE_KINDS = new Set(["thinking", "tool_call", "approval", "plan"]);

function shortToolName(name: string): string {
  if (name.startsWith("mcp__hino_memory__")) {
    return name.slice("mcp__hino_memory__".length);
  }
  return name;
}

function summarizeInput(input: unknown): string {
  if (!input || typeof input !== "object") return "";
  const obj = input as Record<string, unknown>;
  for (const key of [
    "file_path",
    "path",
    "command",
    "query",
    "pattern",
    "url",
    "prompt",
    "task",
  ]) {
    const val = obj[key];
    if (typeof val === "string" && val.trim()) {
      const flat = val.replace(/\s+/g, " ").trim();
      return flat.length > 64 ? `${flat.slice(0, 64)}…` : flat;
    }
  }
  return "";
}

function formatDuration(ms: unknown): string | null {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return null;
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

export interface AgentTimelineProps {
  blocks: MessageBlock[];
  streaming: boolean;
}

export default function AgentTimeline({
  blocks,
  streaming,
}: AgentTimelineProps) {
  const openBlock = useWorkbench((s) => s.openBlock);
  const steps = blocks.filter((b) => TIMELINE_KINDS.has(b.kind));
  const [expanded, setExpanded] = useState(streaming);
  const [openStepIds, setOpenStepIds] = useState<Record<string, boolean>>({});

  if (!steps.length) return null;

  const toolSteps = steps.filter((s) => s.kind === "tool_call");
  const runningStep = [...steps]
    .reverse()
    .find((s) => s.status === "running" || s.status === "streaming");
  const hasError = steps.some((s) => s.status === "error");
  const totalMs = toolSteps.reduce(
    (sum, s) =>
      sum + (typeof s.payload.durationMs === "number" ? s.payload.durationMs : 0),
    0,
  );

  const summaryText = (() => {
    if (streaming || runningStep) {
      if (runningStep?.kind === "tool_call") {
        const name = shortToolName(String(runningStep.payload.toolName ?? "工具"));
        return `正在执行 · ${name}（已进行 ${steps.length} 步）`;
      }
      if (runningStep?.kind === "thinking") {
        return `正在思考（共 ${steps.length} 步）`;
      }
      return `正在执行任务（已进行 ${steps.length} 步）`;
    }
    const dur = totalMs > 0 ? ` · 用时 ${(totalMs / 1000).toFixed(1)}s` : "";
    if (toolSteps.length > 0) {
      return `已完成 ${steps.length} 个步骤（含 ${toolSteps.length} 次工具调用${dur}）`;
    }
    return `已完成 ${steps.length} 个思考步骤`;
  })();

  const toggleStep = (id: string) =>
    setOpenStepIds((cur) => ({ ...cur, [id]: !cur[id] }));

  return (
    <section
      className={`v2-timeline ${streaming || runningStep ? "is-running" : ""} ${hasError ? "has-error" : ""}`}
      aria-label="Agent 工作过程"
    >
      <button
        type="button"
        className="v2-timeline-head"
        aria-expanded={expanded}
        onClick={() => setExpanded((v) => !v)}
      >
        <span className="v2-timeline-icon">
          {streaming || runningStep ? (
            <Loader2 size={13.5} className="spin" />
          ) : hasError ? (
            <AlertCircle size={13.5} />
          ) : (
            <CheckCircle2 size={13.5} />
          )}
        </span>
        <span className="v2-timeline-summary">{summaryText}</span>
        <span className="v2-timeline-chev">
          {expanded ? <ChevronDown size={13.5} /> : <ChevronRight size={13.5} />}
        </span>
      </button>

      {expanded && (
        <ol className="v2-timeline-steps">
          {steps.map((step) => {
            const isOpen = !!openStepIds[step.id];
            if (step.kind === "thinking") {
              const text = String(step.payload.text ?? "").trim();
              const preview =
                text.length > 90 ? `${text.slice(0, 90)}…` : text || "思考中…";
              return (
                <li key={step.id} className="v2-step v2-step-thinking">
                  <button
                    type="button"
                    className="v2-step-head"
                    onClick={() => toggleStep(step.id)}
                  >
                    <Brain size={12.5} />
                    <span className="v2-step-label">思考过程</span>
                    <span className="v2-step-detail">{preview}</span>
                  </button>
                  {isOpen && text && (
                    <pre className="v2-step-body">{text}</pre>
                  )}
                </li>
              );
            }
            if (step.kind === "approval") {
              const allowed = step.payload.allow === true;
              const label = String(step.payload.title ?? step.payload.kind ?? "操作审批");
              return (
                <li key={step.id} className="v2-step v2-step-approval">
                  <div className="v2-step-head">
                    {allowed ? <ShieldCheck size={12.5} /> : <ShieldX size={12.5} />}
                    <span className="v2-step-label">{label}</span>
                    <span className="v2-step-detail">
                      {step.payload.autoAllowed
                        ? "已按本会话规则自动允许"
                        : allowed
                          ? "已批准"
                          : "已拒绝"}
                    </span>
                  </div>
                </li>
              );
            }
            const toolName = shortToolName(
              String(step.payload.toolName ?? "工具"),
            );
            const argSummary = summarizeInput(step.payload.input);
            const duration = formatDuration(step.payload.durationMs);
            const output =
              typeof step.payload.output === "string"
                ? step.payload.output
                : step.payload.output != null
                  ? JSON.stringify(step.payload.output, null, 2)
                  : "";
            return (
              <li
                key={step.id}
                className={`v2-step v2-step-tool status-${step.status}`}
              >
                <div className="v2-step-row">
                  <button
                    type="button"
                    className="v2-step-head"
                    onClick={() => toggleStep(step.id)}
                  >
                    {step.status === "running" ? (
                      <Loader2 size={12.5} className="spin" />
                    ) : step.status === "error" ? (
                      <AlertCircle size={12.5} />
                    ) : (
                      <Wrench size={12.5} />
                    )}
                    <span className="v2-step-label">{toolName}</span>
                    {argSummary && (
                      <span className="v2-step-detail">{argSummary}</span>
                    )}
                    {duration && (
                      <span className="v2-step-dur tabular-nums">{duration}</span>
                    )}
                  </button>
                  <button
                    type="button"
                    className="v2-step-inspect"
                    title="在右侧工作台 LOG 查看详情"
                    onClick={() => openBlock(step)}
                  >
                    画布详情
                  </button>
                </div>
                {isOpen && (
                  <div className="v2-step-body-wrap">
                    {step.payload.input !== undefined && (
                      <div className="v2-step-kv">
                        <small>输入参数</small>
                        <pre>{JSON.stringify(step.payload.input, null, 2)}</pre>
                      </div>
                    )}
                    {output && (
                      <div className="v2-step-kv">
                        <small>{step.status === "error" ? "错误输出" : "返回结果"}</small>
                        <pre>
                          {output.length > 2000
                            ? `${output.slice(0, 2000)}\n…（点击“画布详情”在工作台查看完整内容）`
                            : output}
                        </pre>
                      </div>
                    )}
                  </div>
                )}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
