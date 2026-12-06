import type { CapabilitySnapshot } from "./types";

const operationLabels = new Map([
  ["chat.generate", "Agent 对话"],
  ["native.generate", "原生回合"],
  ["chat.structured", "结构化输出"],
  ["image.understand", "图片理解"],
  ["image.generate", "图片生成"],
  ["image.edit", "图片编辑"],
  ["video.generate", "视频生成"],
  ["video.understand", "视频理解"],
  ["audio.understand", "音频理解"],
  ["speech.synthesize", "语音合成"],
  ["speech.transcribe", "语音转写"],
  ["realtime.session", "实时会话"],
  ["file.understand", "文件理解"],
  ["search.native", "原生搜索"],
  ["native.imageOutput", "图文输出"],
  ["native.reasoning", "原生推理"],
  ["tool.call", "工具调用"],
  ["mcp.external", "外部 MCP"],
]);

export function operationLabel(operationId: string): string {
  return operationLabels.get(operationId) ?? operationId.replace(/^endpoint\./, "端点 ");
}

export function currentCapabilitySnapshot(
  snapshot: CapabilitySnapshot | null,
  modelId: string,
  connectionRevision: number | undefined,
): CapabilitySnapshot | null {
  return snapshot?.modelId === modelId && snapshot.connectionRevision === connectionRevision
    ? snapshot
    : null;
}
