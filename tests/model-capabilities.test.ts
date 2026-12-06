import { describe, expect, it } from "vitest";
import { currentCapabilitySnapshot, operationLabel } from "../src/model-capabilities";
import type { CapabilitySnapshot } from "../src/types";

const snapshot: CapabilitySnapshot = {
  modelId: "wire-id",
  connectionRevision: 7,
  isChat: false,
  kind: "image",
  mediaError: null,
  operations: [{
    operationId: "image.generate",
    available: false,
    status: "restricted",
    route: "media",
    origin: "provider",
    reason: "此实验性操作未启用。",
    declaredEndpointTypes: ["image-generation"],
  }],
};

describe("宿主能力投影", () => {
  it("保留宿主判定的限制与理由", () => {
    expect(currentCapabilitySnapshot(snapshot, "wire-id", 7)).toBe(snapshot);
    expect(currentCapabilitySnapshot(snapshot, "wire-id", 7)?.operations[0].available).toBe(false);
  });
  it("切换模型后丢弃旧快照", () => {
    expect(currentCapabilitySnapshot(snapshot, "other-model", 7)).toBeNull();
  });
  it("同一地址上的连接修订变更也会丢弃快照", () => {
    expect(currentCapabilitySnapshot(snapshot, "wire-id", 8)).toBeNull();
  });
  it("没有可用的宿主响应时不推断能力", () => {
    expect(currentCapabilitySnapshot(null, "wire-id", 7)).toBeNull();
    expect(currentCapabilitySnapshot(snapshot, "wire-id", undefined)).toBeNull();
  });
  it("未知端点可读且没有本地映射的授权含义", () => {
    expect(operationLabel("endpoint.new-endpoint")).toBe("端点 new-endpoint");
  });
  it("展示已知操作但保留未识别操作标识", () => {
    expect(operationLabel("speech.transcribe")).toBe("语音转写");
    expect(operationLabel("future.operation")).toBe("future.operation");
  });
});
