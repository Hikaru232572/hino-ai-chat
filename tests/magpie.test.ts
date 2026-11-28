import { describe, expect, it } from "vitest";
import { gatewayInput, modelEfforts } from "../src/components/magpie";

describe("Magpie settings", () => {
  it("keeps a stored key unless a replacement or explicit clear is requested", () => {
    expect(gatewayInput("  ", "", false)).toEqual({ manualUrl: null });
    expect(gatewayInput(" http://localhost:3000 ", "secret", false)).toEqual({
      manualUrl: "http://localhost:3000",
      gatewayKey: "secret",
    });
    expect(gatewayInput("", "", true)).toEqual({
      manualUrl: null,
      gatewayKey: "",
    });
  });
  it("limits effort options to values supported by both the catalog and SDK", () => {
    expect(
      modelEfforts({
        supportedEfforts: ["low", "high", "unknown"],
        availableEfforts: ["high", "unknown"],
      }),
    ).toEqual(["high"]);
    expect(
      modelEfforts({
        supportedEfforts: ["medium", "max"],
        availableEfforts: [],
      }),
    ).toEqual([]);
  });
});
