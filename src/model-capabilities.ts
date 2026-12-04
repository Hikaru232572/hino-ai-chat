// Front-end projection of a model's effective operation capabilities.
//
// The host is the authority: every operation request is re-resolved and gated
// by `resolve_capabilities` in the Rust host. This module only turns the
// already-authorized catalog projection into what the UI may show, and it must
// never invent routes or claim verification on its own.

export type OperationState =
  | "verified"
  | "declared"
  | "unavailable"
  | "unknown"
  | "restricted";
export type OperationOrigin = "model" | "provider" | "local" | "external";
export type OperationRoute = "agent" | "media" | "none";

export interface OperationCapability {
  operationId: string;
  available: boolean;
  status: OperationState;
  route: OperationRoute;
  origin: OperationOrigin;
  reason: string | null;
  /** Catalog endpoint types that map to this operation (media entries). */
  declaredEndpointTypes: string[];
}

export interface CapabilitySnapshot {
  modelId: string;
  kind: string | null;
  isChat: boolean;
  operations: OperationCapability[];
  /** Media discovery gap reported by the gateway (chat stays available). */
  mediaError: string | null;
  /** Host connection revision this snapshot was resolved against; 0 = front-end projection. */
  connectionRevision: number;
}

export interface OperationSelection {
  modelId: string;
  kind: string | null;
  isChat: boolean;
  supportedEndpointTypes: string[];
  mediaError: string | null;
}

export interface OperationLabel {
  operationId: string;
  label: string;
}

const operationLabels: OperationLabel[] = [
  { operationId: "chat.generate", label: "Agent 对话" },
  { operationId: "image.generate", label: "图片生成" },
  { operationId: "image.edit", label: "图片编辑" },
  { operationId: "video.generate", label: "视频生成" },
  { operationId: "video.understand", label: "视频理解" },
  { operationId: "speech.synthesize", label: "语音合成" },
  { operationId: "speech.transcribe", label: "语音转写" },
  { operationId: "realtime.session", label: "实时会话" },
  { operationId: "file.understand", label: "文件理解" },
  { operationId: "search.native", label: "原生搜索" },
  { operationId: "tool.call", label: "工具调用" },
];

/** Catalog endpoint type -> the single operation it enables. */
const endpointTypeOperation: Record<string, string> = {
  "image-generation": "image.generate",
  "image-edit": "image.edit",
  "openai-video": "video.generate",
};

const unavailable = (operationId: string, reason: string): OperationCapability => ({
  operationId,
  available: false,
  status: "unavailable",
  route: "none",
  origin: "model",
  reason,
  declaredEndpointTypes: [],
});

const unknown = (operationId: string, reason: string): OperationCapability => ({
  operationId,
  available: false,
  status: "unknown",
  route: "none",
  origin: "model",
  reason,
  declaredEndpointTypes: [],
});

function mediaOperation(
  operationId: string,
  reasons: { notMedia: string },
  declared: string[],
): OperationCapability {
  const mapped = declared.filter(
    (type) => endpointTypeOperation[type] === operationId,
  );
  if (mapped.length === 0) {
    return unavailable(operationId, reasons.notMedia);
  }
  return {
    operationId,
    available: true,
    status: "declared",
    route: "media",
    origin: "provider",
    reason: null,
    declaredEndpointTypes: mapped,
  };
}

/**
 * Pure projection of a catalog entry into operation availability. No network,
 * no credentials, no verification claims. The host still gates every request.
 */
export function planOperationAvailability(
  model: Pick<
    import("./types").MagpieModel,
    "isChat" | "kind" | "supportedEndpointTypes"
  >,
  selectionOverride: Partial<OperationSelection> = {},
): CapabilitySnapshot {
  const selection: OperationSelection = {
    modelId: "",
    kind: model.kind,
    isChat: model.isChat,
    supportedEndpointTypes: model.supportedEndpointTypes,
    mediaError: null,
    ...selectionOverride,
  };
  const declared = [...selection.supportedEndpointTypes];
  const isChat = selection.isChat;
  const kind = selection.kind;
  const unknownKind = !isChat && kind !== "image" && kind !== "video";
  // Any catalog endpoint type we do not map keeps its own "unknown" entry so
  // it is never silently enabled.
  const unknownTypes = declared.filter((type) => !endpointTypeOperation[type]);

  const operations: OperationCapability[] = operationLabels.map(({ operationId }) => {
    if (unknownKind) {
      return unknown(
        operationId,
        `目录类别“${kind ?? "未知"}”尚未映射任何操作，请等待适配或选择已支持的模型。`,
      );
    }
    if (operationId === "chat.generate") {
      if (!isChat) {
        return unavailable(operationId, "该目录条目不是聊天模型，不能用于 Agent 对话。");
      }
      return {
        operationId,
        available: true,
        status: "declared",
        route: "agent",
        origin: "model",
        reason: null,
        declaredEndpointTypes: [],
      };
    }
    if (operationId === "tool.call") {
      return isChat
        ? {
            operationId,
            available: true,
            status: "declared",
            route: "agent",
            origin: "model",
            reason: null,
            declaredEndpointTypes: [],
          }
        : unavailable(operationId, "仅聊天模型可参与工具调用。");
    }
    if (operationId === "file.understand") {
      return unavailable(operationId, "文件理解按当前连接与模型实际声明开放，本目录未单独声明。");
    }
    if (operationId === "search.native") {
      return unavailable(operationId, "原生搜索只有在供应商实际执行并返回来源时才开放。");
    }
    if (operationId === "video.understand") {
      return unavailable(operationId, "视频直接理解需要当前模型、传输入口和文件引用同时可用，目录未声明。");
    }
    if (
      operationId === "speech.synthesize" ||
      operationId === "speech.transcribe" ||
      operationId === "realtime.session"
    ) {
      return unavailable(operationId, "语音操作使用专门发现入口或能力清单补充，当前目录未声明。");
    }
    // Media operations: image.generate / image.edit / video.generate
    if (isChat) {
      return unavailable(operationId, "聊天模型不承担独立媒体生成，请在媒体操作中选择专用模型。");
    }
    return mediaOperation(operationId, { notMedia: "该媒体模型未声明此操作。" }, declared);
  });

  // Unmapped declared endpoint types surface as explicit "unknown" operations.
  for (const type of unknownTypes) {
    operations.push({
      operationId: `endpoint.${type}`,
      available: false,
      status: "unknown",
      route: "none",
      origin: "provider",
      reason: `已声明端点类型 ${type}，但 Hino 尚未映射对应操作。`,
      declaredEndpointTypes: [type],
    });
  }

  return {
    modelId: selection.modelId,
    kind: selection.kind,
    isChat,
    operations,
    mediaError: selection.mediaError,
    connectionRevision: 0,
  };
}

export function operationLabel(operationId: string): string {
  return (
    operationLabels.find((op) => op.operationId === operationId)?.label ??
    operationId
  );
}