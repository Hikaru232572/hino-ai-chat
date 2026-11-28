import type { MagpieModel } from "../types";

const sdkEfforts = new Set(["low", "medium", "high", "xhigh", "max"]);

export function modelEfforts(
  model: Pick<MagpieModel, "supportedEfforts" | "availableEfforts">,
): string[] {
  const catalog = model.availableEfforts;
  return catalog.filter(
    (effort, index) =>
      sdkEfforts.has(effort) &&
      catalog.indexOf(effort) === index &&
      (!model.supportedEfforts.length ||
        model.supportedEfforts.includes(effort)),
  );
}

export function gatewayInput(
  manualUrl: string,
  key: string,
  clearKey: boolean,
): { manualUrl: string | null; gatewayKey?: string } {
  const input: { manualUrl: string | null; gatewayKey?: string } = {
    manualUrl: manualUrl.trim() || null,
  };
  if (clearKey) input.gatewayKey = "";
  else if (key) input.gatewayKey = key;
  return input;
}
