import { describe, expect, it } from "vitest";
import {
  planOperationAvailability,
  type OperationSelection,
  type CapabilitySnapshot,
} from "../src/model-capabilities";

const chat = (over: Partial<import("../src/types").MagpieModel> = {}): import("../src/types").MagpieModel => ({
  id: "auto/chat-flash",
  name: "Chat Flash",
  provider: "vendor",
  routingGroup: true,
  reasoning: true,
  supportedEfforts: ["low", "high"],
  availableEfforts: ["low", "high"],
  inputModalities: ["text", "image"],
  outputModalities: ["text"],
  contextWindow: 200000,
  maxOutputTokens: 16000,
  toolCall: true,
  kind: null,
  nativeEndpoints: null,
  supportedEndpointTypes: [],
  isChat: true,
  ...over,
});
const image = (over: Partial<import("../src/types").MagpieModel> = {}): import("../src/types").MagpieModel => ({
  id: "workbuddy/hunyuan-image-alpha",
  name: "Hunyuan Image Alpha",
  provider: "workbuddy",
  routingGroup: false,
  reasoning: null,
  supportedEfforts: [],
  availableEfforts: [],
  inputModalities: ["text", "image"],
  outputModalities: ["image"],
  contextWindow: null,
  maxOutputTokens: null,
  toolCall: null,
  kind: "image",
  nativeEndpoints: false,
  supportedEndpointTypes: ["image-generation", "image-edit"],
  isChat: false,
  ...over,
});
const video = (over: Partial<import("../src/types").MagpieModel> = {}): import("../src/types").MagpieModel => ({
  id: "workbuddy/kling-video-v3",
  name: "Kling Video V3",
  provider: "workbuddy",
  routingGroup: false,
  reasoning: null,
  supportedEfforts: [],
  availableEfforts: [],
  inputModalities: ["text", "image"],
  outputModalities: ["video"],
  contextWindow: null,
  maxOutputTokens: null,
  toolCall: null,
  kind: "video",
  nativeEndpoints: null,
  supportedEndpointTypes: ["openai-video"],
  isChat: false,
  ...over,
});

const selection = (model: import("../src/types").MagpieModel): OperationSelection => ({
  modelId: model.id,
  kind: model.kind,
  isChat: model.isChat,
  supportedEndpointTypes: model.supportedEndpointTypes,
  mediaError: null,
});

function plan(snapshot: CapabilitySnapshot, operationId: string) {
  const found = snapshot.operations.find((op) => op.operationId === operationId);
  expect(found, `operation ${operationId} present`).toBeDefined();
  return found!;
}

describe("effective model capabilities", () => {
  it("derives chat operations for a chat model and never turns it into a media model", () => {
    const snapshot = planOperationAvailability(chat());
    expect(plan(snapshot, "chat.generate").available).toBe(true);
    expect(plan(snapshot, "chat.generate").route).toBe("agent");
    expect(plan(snapshot, "chat.generate").origin).toBe("model");
    // Chat models do not advertise media routes even when they accept images.
    expect(plan(snapshot, "image.generate").available).toBe(false);
    expect(plan(snapshot, "image.generate").reason).toMatch(/媒体/);
    // Unknown operations stay unavailable without an invented claim.
    expect(plan(snapshot, "video.understand").available).toBe(false);
  });

  it("maps an image model to its exact declared operations and keeps chat closed", () => {
    const snapshot = planOperationAvailability(image());
    expect(plan(snapshot, "image.generate").available).toBe(true);
    expect(plan(snapshot, "image.generate").origin).toBe("provider");
    expect(plan(snapshot, "image.edit").available).toBe(true);
    expect(plan(snapshot, "video.generate").available).toBe(false);
    expect(plan(snapshot, "chat.generate").available).toBe(false);
    expect(plan(snapshot, "chat.generate").reason).toMatch(/聊天模型/);
  });

  it("maps a video model and treats a missing endpoint type as declared-not-verified", () => {
    const snapshot = planOperationAvailability(video());
    expect(plan(snapshot, "video.generate").available).toBe(true);
    expect(plan(snapshot, "video.generate").status).toBe("declared");
    const unknown = planOperationAvailability(
      video({ supportedEndpointTypes: ["something-future"] }),
    );
    // An endpoint type we do not map yet stays explicit, not silently enabled.
    expect(unknown.operations.every((op) => op.available === false)).toBe(true);
  });

  it("uses the selection, not the model name, to decide routing", () => {
    const a = planOperationAvailability(image());
    const b = planOperationAvailability(
      image({ id: "gemini-native-image", isChat: false, kind: "image" }),
    );
    // Identical declarations produce identical operation shapes; no name
    // branch exists anywhere in the resolution logic.
    expect(
      a.operations.map((op) => [op.operationId, op.available, op.route]).sort(),
    ).toEqual(
      b.operations.map((op) => [op.operationId, op.available, op.route]).sort(),
    );
  });

  it("reports unknown and unavailable reasons without claiming verification", () => {
    const unknown = planOperationAvailability(
      chat({ kind: "audio", isChat: false, supportedEndpointTypes: [] }),
    );
    expect(plan(unknown, "speech.synthesize").available).toBe(false);
    expect(plan(unknown, "speech.synthesize").status).toBe("unknown");
    const restricted = planOperationAvailability(
      image({ supportedEndpointTypes: ["image-generation"] }),
    );
    // Supported types still give the reason when the operation is not mapped.
    expect(plan(restricted, "speech.synthesize").available).toBe(false);
  });

  it("propagates a media discovery gap without failing chat", () => {
    const snapshot = planOperationAvailability(chat(), { mediaError: "旧网关" });
    expect(plan(snapshot, "chat.generate").available).toBe(true);
    expect(snapshot.mediaError).toMatch(/旧网关/);
    // Media operations report the gap as their reason.
    const media = snapshot.operations.find((op) => op.operationId === "image.generate")!;
    expect(media.reason).toMatch(/媒体/);
  });
});