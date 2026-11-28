import { describe, expect, it } from "vitest";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { once } from "node:events";
const resources = path.resolve("src-tauri/resources/agent-sdk");
const node = path.join(
  resources,
  process.platform === "win32" ? "node.exe" : "node",
);
const bridge = path.join(resources, "bridge.mjs");
const sdk = path.join(
  resources,
  "node_modules/@anthropic-ai/claude-agent-sdk/sdk.mjs",
);
const platform = `${process.platform === "win32" ? "win32" : process.platform}-${process.arch === "x64" ? "x64" : process.arch}`;
const cli = path.join(
  resources,
  `node_modules/@anthropic-ai/claude-agent-sdk-${platform}`,
  process.platform === "win32" ? "claude.exe" : "claude",
);
const missing = [node, bridge, sdk, cli].filter((file) => !existsSync(file));
function event(name, data) {
  return `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`;
}
function stream(response, content, model) {
  response.writeHead(200, {
    "content-type": "text/event-stream",
    "cache-control": "no-cache",
  });
  response.write(
    event("message_start", {
      type: "message_start",
      message: {
        id: "msg_fixture",
        type: "message",
        role: "assistant",
        model,
        content: [],
        stop_reason: null,
        stop_sequence: null,
        usage: { input_tokens: 20, output_tokens: 1 },
      },
    }),
  );
  if (content.type === "tool_use") {
    response.write(
      event("content_block_start", {
        type: "content_block_start",
        index: 0,
        content_block: {
          type: "tool_use",
          id: "toolu_fixture",
          name: "mcp__hino_magpie_probe__ping",
          input: {},
        },
      }),
    );
    response.write(
      event("content_block_delta", {
        type: "content_block_delta",
        index: 0,
        delta: { type: "input_json_delta", partial_json: "{}" },
      }),
    );
  } else {
    response.write(
      event("content_block_start", {
        type: "content_block_start",
        index: 0,
        content_block: { type: "text", text: "" },
      }),
    );
    response.write(
      event("content_block_delta", {
        type: "content_block_delta",
        index: 0,
        delta: { type: "text_delta", text: content.text },
      }),
    );
  }
  response.write(
    event("content_block_stop", { type: "content_block_stop", index: 0 }),
  );
  response.write(
    event("message_delta", {
      type: "message_delta",
      delta: {
        stop_reason: content.type === "tool_use" ? "tool_use" : "end_turn",
        stop_sequence: null,
      },
      usage: { output_tokens: 5 },
    }),
  );
  response.end(event("message_stop", { type: "message_stop" }));
}
function toolResult(body) {
  for (const message of body.messages ?? []) {
    for (const block of Array.isArray(message.content) ? message.content : []) {
      if (block.type === "tool_result" && block.tool_use_id === "toolu_fixture")
        return block.content;
    }
  }
}
async function runProbe(mode) {
  const workspace = mkdtempSync(path.join(tmpdir(), "hino-magpie-sdk-"));
  const requests = [];
  let child;
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(Buffer.from(chunk));
    let body;
    try {
      body = JSON.parse(Buffer.concat(chunks).toString("utf8"));
    } catch {
      body = {};
    }
    requests.push({ headers: req.headers, body, url: req.url ?? "" });
    if (req.method !== "POST" || !req.url?.startsWith("/v1/messages")) {
      res.writeHead(404).end();
      return;
    }
    if (mode === "text" || mode === "memory-disabled") {
      stream(
        res,
        { type: "text", text: "plain text only" },
        String(body.model),
      );
      return;
    }
    const result = toolResult(body);
    if (result === undefined) {
      stream(res, { type: "tool_use" }, String(body.model));
      return;
    }
    const text = typeof result === "string" ? result : JSON.stringify(result);
    const token = text.match(/\b[0-9a-f]{16,}\b/i)?.[0] ?? "missing-token";
    stream(res, { type: "text", text: token }, String(body.model));
  });
  try {
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const addr = server.address();
    if (!addr || typeof addr === "string")
      throw new Error("Test server has no TCP address");
    const baseline = new Set([
      "PATH",
      "SYSTEMROOT",
      "WINDIR",
      "SYSTEMDRIVE",
      "COMSPEC",
      "PATHEXT",
      "TEMP",
      "TMP",
    ]);
    const env = Object.fromEntries(
      Object.entries(process.env).filter(([key]) =>
        baseline.has(key.toUpperCase()),
      ),
    );
    Object.assign(env, {
      HOME: workspace,
      USERPROFILE: workspace,
      XDG_CONFIG_HOME: path.join(workspace, "xdg"),
      CLAUDE_CONFIG_DIR: path.join(workspace, "config"),
      ANTHROPIC_BASE_URL: `http://127.0.0.1:${addr.port}`,
      ANTHROPIC_API_KEY: "magpie-hino",
      CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
      CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST: "1",
    });
    let input = { type: "probe", cwd: workspace, model: "group/example-route", effort: "low", env };
    if (mode === "memory-disabled") {
      const autoMemoryDirectory = path.join(workspace, "old-auto-memory");
      mkdirSync(autoMemoryDirectory);
      writeFileSync(path.join(autoMemoryDirectory, "MEMORY.md"), "# SYNTHETIC_NATIVE_MEMORY_SENTINEL\n");
      env.CLAUDE_CODE_DISABLE_AUTO_MEMORY = "1";
      input = {
        type: "start",
        cwd: workspace,
        model: "group/example-route",
        env,
        prompt: "SYNTHETIC_CURRENT_INPUT",
        systemPromptAppend: "SYNTHETIC_PERSONA",
        settings: { autoMemoryEnabled: false, autoMemoryDirectory, fallbackModel: [] },
        mcpServers: {},
        plugins: [],
        allowedTools: [],
        permissionMode: "default",
        fullAccess: false,
      };
    }
    child = spawn(node, [bridge], {
      cwd: workspace,
      env,
      stdio: "pipe",
      windowsHide: true,
    });
    let stdout = "";
    let stderr = "";
    child.stdout.setEncoding("utf8").on("data", (chunk) => {
      stdout += chunk;
    });
    child.stderr.setEncoding("utf8").on("data", (chunk) => {
      stderr += chunk;
    });
    child.stdin.write(
      `${JSON.stringify(input)}\n`,
    );
    const exit = once(child, "exit");
    let timer;
    try {
      await Promise.race([
        exit,
        new Promise((_, reject) => {
          timer = setTimeout(
            () =>
              reject(
                new Error(
                  `Probe timed out; stdout=${stdout}, stderr=${stderr}`,
                ),
              ),
            30_000,
          );
        }),
      ]);
    } finally {
      if (timer) clearTimeout(timer);
    }
    const events = stdout
      .trim()
      .split(/\r?\n/)
      .filter(Boolean)
      .map((line) => JSON.parse(line));
    return { requests, events, stderr };
  } finally {
    child?.kill();
    server.closeAllConnections();
    await new Promise((resolve) => server.close(() => resolve()));
    rmSync(workspace, { recursive: true, force: true });
  }
}
describe.skipIf(missing.length > 0)(
  `Magpie SDK capability probe${missing.length ? ` (skipped: bundled resources missing: ${missing.join(", ")})` : ""}`,
  () => {
    it("round-trips a real MCP tool result through the Anthropic stream without forwarding SDK events", async () => {
      const { requests, events, stderr } = await runProbe("tool");
      expect(events, stderr).toEqual([{ type: "probe_result", passed: true }]);
      const calls = requests.filter((entry) =>
        entry.url.startsWith("/v1/messages"),
      );
      expect(calls).toHaveLength(2);
      expect(calls[0].body.model).toBe("group/example-route");
      expect(calls[0].headers["x-api-key"]).toBe("magpie-hino");
      expect(calls[0].body.output_config?.effort).toBe("low");
      const tool = calls[0].body.tools.find(
        (entry) => entry.name === "mcp__hino_magpie_probe__ping",
      );
      expect(tool).toBeDefined();
      const result = toolResult(calls[1].body);
      expect(result).toEqual([
        { type: "text", text: expect.stringMatching(/^[0-9a-f]{16}$/) },
      ]);
    }, 40_000);
    it("rejects plain text without a tool round-trip", async () => {
      const { events, stderr } = await runProbe("text");
      expect(events, stderr).toContainEqual(
        expect.objectContaining({ type: "probe_result", passed: false }),
      );
    }, 40_000);
    it("keeps a legacy native memory file out of a bundled SDK turn", async () => {
      const { requests, events, stderr } = await runProbe("memory-disabled");
      const wire = JSON.stringify(requests.filter((entry) => entry.url.startsWith("/v1/messages")));
      expect(wire, stderr).toContain("SYNTHETIC_CURRENT_INPUT");
      expect(wire).toContain("SYNTHETIC_PERSONA");
      expect(wire).not.toContain("SYNTHETIC_NATIVE_MEMORY_SENTINEL");
      expect(events.some((event) => event.type === "sdk" && event.message.type === "result"
        && !event.message.is_error), stderr).toBe(true);
    }, 40_000);
  },
);
