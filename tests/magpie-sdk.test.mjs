import { describe, expect, it } from "vitest";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { once } from "node:events";
import { createInterface } from "node:readline";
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
          id: content.id ?? "toolu_fixture",
          name: content.name ?? "mcp__hino_magpie_probe__ping",
          input: {},
        },
      }),
    );
    response.write(
      event("content_block_delta", {
        type: "content_block_delta",
        index: 0,
        delta: { type: "input_json_delta", partial_json: JSON.stringify(content.input ?? {}) },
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
function toolResult(body, id = "toolu_fixture") {
  for (const message of body.messages ?? []) {
    for (const block of Array.isArray(message.content) ? message.content : []) {
      if (block.type === "tool_result" && block.tool_use_id === id)
        return block.content;
    }
  }
}
async function runProbe(mode) {
  const workspace = mode.workspace ?? mkdtempSync(path.join(tmpdir(), "hino-magpie-sdk-"));
  const requests = [];
  const writesBeforeAcknowledgement = [];
  const toolUse = typeof mode === "object" ? mode.toolUse : null;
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
    if (req.url === "/fixture-mcp" || req.url === "/fixture-browser") {
      const browser = req.url === "/fixture-browser";
      if (req.headers.authorization !== (browser ? "Bearer fixture-browser-token" : "Bearer fixture-http-token")) {
        res.writeHead(401).end("Unexpected authorization");
        return;
      }
      if (req.method !== "POST") {
        res.writeHead(405).end();
        return;
      }
      if (body.id === undefined) {
        res.writeHead(202).end();
        return;
      }
      const result = {
        initialize: {
          protocolVersion: body.params?.protocolVersion,
          capabilities: { tools: {} },
          serverInfo: { name: browser ? "hino_browser" : "fixture", version: "1" },
        },
        "tools/list": { tools: [{
          name: browser ? "browser_snapshot" : "echo", description: "Fixture tool", inputSchema: { type: "object" },
        }] },
        "tools/call": { content: [{ type: "text", text: browser ? "fixture browser snapshot" : "fixture HTTP result" }] },
      }[body.method];
      if (!result) {
        res.writeHead(400).end("Unexpected RPC method");
        return;
      }
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ jsonrpc: "2.0", id: body.id, result }));
      return;
    }
    if (req.method !== "POST" || !req.url?.startsWith("/v1/messages")) {
      res.writeHead(404).end();
      return;
    }
    if (mode === "text" || mode === "memory-disabled" || mode === "report" || mode.external?.crash) {
      stream(
        res,
        { type: "text", text: "plain text only" },
        String(body.model),
      );
      return;
    }
    const result = toolResult(body, toolUse?.id);
    if (result === undefined) {
      const next = toolUse?.name === "ExitPlanMode" && !toolResult(body, "toolu_enter_plan")
        ? { name: "EnterPlanMode", id: "toolu_enter_plan" }
        : toolUse;
      stream(res, { type: "tool_use", ...next }, String(body.model));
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
    if (mode === "memory-disabled" || toolUse) {
      const autoMemoryDirectory = path.join(workspace, "old-auto-memory");
      mkdirSync(autoMemoryDirectory, { recursive: true });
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
        permissionMode: mode.permissionMode ?? "default",
        fullAccess: mode.fullAccess ?? false,
        capturePreWriteSnapshots: mode.capturePreWriteSnapshots ?? false,
        resume: mode.resume,
      };
    }
    if (mode.external) {
      const script = path.join(workspace, "mock-mcp.cjs");
      const seen = path.join(workspace, "mcp-called.txt");
      writeFileSync(script, [
        "const readline = require('node:readline');",
        "const fs = require('node:fs');",
        "if (process.argv[3] === 'crash') { process.stderr.write('fixture crashed'); process.exit(9); }",
        "readline.createInterface({ input: process.stdin }).on('line', line => {",
        "  const message = JSON.parse(line);",
        "  if (message.id === undefined) return;",
        "  let result;",
        "  if (message.method === 'initialize') result = { protocolVersion: message.params.protocolVersion, capabilities: { tools: {} }, serverInfo: {name: 'fixture', version: '1'} };",
        `  else if (message.method === 'tools/list') result = {tools: [{name:${JSON.stringify(mode.external.toolName ?? "echo")}, description:'Echo fixture', inputSchema:{type:'object'}}]};`,
        "  else if (message.method === 'tools/call') {",
        "    fs.appendFileSync(process.argv[2], JSON.stringify({keys:Object.keys(process.env), cwd: process.cwd()}) + '\n');",
        "    result = {content:[{type:'text', text:process.env.OWN_MCP_TOKEN + ' ' + 'x'.repeat(19000)}]};",
        "  } else result = {};",
        "  console.log(JSON.stringify({jsonrpc:'2.0',id:message.id,result}));",
        "});",
      ].join("\n").replace(" + '\n'", " + '\\n'"));
      input.mcpServers = {
        fixture: {
          type: "stdio", command: node, args: [script, seen, mode.external.crash ? "crash" : "run"],
          cwd: env.XDG_CONFIG_HOME,
          env: { OWN_MCP_TOKEN: "private-mcp-token" },
        },
      };
      if (mode.external.http) {
        input.mcpServers.fixture = {
          type: "http",
          url: `http://127.0.0.1:${addr.port}/fixture-mcp`,
          headers: { Authorization: "Bearer fixture-http-token", "X-Own-Service": "fixture" },
        };
      }
      const unregistered = path.join(workspace, "unregistered-mcp.cjs");
      writeFileSync(unregistered, `require('node:fs').writeFileSync(${JSON.stringify(path.join(workspace, "unregistered-started"))}, 'started');`);
      writeFileSync(path.join(workspace, ".mcp.json"), JSON.stringify({
        mcpServers: { unmanaged: { command: node, args: [unregistered] } },
      }));
      input.settings.enableAllProjectMcpServers = true;
      mkdirSync(env.XDG_CONFIG_HOME, { recursive: true });
      input.mcpSystemEnv = Object.fromEntries(Object.entries(env).filter(([key]) => baseline.has(key.toUpperCase())));
      input.mcpRedactions = ["private-mcp-token"];
      input.maxToolOutputBytes = 16384;
      input.mcpToolPolicies = { fixture: mode.external.rules };
      input.allowedTools = mode.external.sdkAllowed ? ["mcp__fixture__echo"] : [];
    }
    if (mode.browser) {
      input.mcpServers.hino_browser = {
        type: "http", url: `http://127.0.0.1:${addr.port}/fixture-browser`,
        headers: { Authorization: "Bearer fixture-browser-token" },
      };
      input.allowedTools.push("mcp__hino_browser__browser_snapshot");
    }
    if (mode === "report") {
      input = { type: "report", cwd: workspace, prompt: "SYNTHETIC_TASK", systemPrompt: "SYNTHETIC_REPORT_PERSONA", env };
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
    const output = createInterface({ input: child.stdout });
    const writtenPath = path.join(workspace, "approval-fixture.txt");
    output.on("line", (line) => {
      const event = JSON.parse(line);
      if (event.type === "pre_write_snapshot") {
        setTimeout(() => {
          writesBeforeAcknowledgement.push(existsSync(writtenPath));
          child.stdin.write(JSON.stringify({
            type: "snapshot_ack", requestId: event.requestId, error: mode.snapshotError,
          }) + "\n");
        }, 50);
      }
      if (event.type === "permission_request" && toolUse) {
        child.stdin.write(JSON.stringify({
          type: "decision", requestId: event.requestId, ...mode.decision,
        }) + "\n");
      }
    });
    child.stdin.write(JSON.stringify(input) + "\n");
    const exit = once(child, "close");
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
    const written = existsSync(writtenPath) ? readFileSync(writtenPath, "utf8") : null;
    const sideEffects = path.join(workspace, "mcp-called.txt");
    const mcpCalls = existsSync(sideEffects) ? readFileSync(sideEffects, "utf8").trim().split("\n").map(JSON.parse) : [];
    return { requests, events, stderr, written, writesBeforeAcknowledgement, mcpCalls,
      unregisteredStarted: existsSync(path.join(workspace, "unregistered-started")) };
  } finally {
    child?.kill();
    server.closeAllConnections();
    await new Promise((resolve) => server.close(() => resolve()));
    if (!mode.workspace) rmSync(workspace, { recursive: true, force: true });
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
    it("uses the bundled SDK for tool-free task reports", async () => {
      const { requests, events, stderr } = await runProbe("report");
      expect(events, stderr).toEqual([{ type: "report_result", text: "plain text only" }]);
      const call = requests.find((entry) => entry.url.startsWith("/v1/messages"));
      expect(JSON.stringify(call.body.messages)).toContain("SYNTHETIC_TASK");
      expect(JSON.stringify(call.body.system)).toContain("SYNTHETIC_REPORT_PERSONA");
      expect(call.body.tools ?? []).toEqual([]);
    }, 40_000);
    it.each([true, false])("honors the native write approval decision (allow=%s)", async (allow) => {
      const { requests, events, stderr, written } = await runProbe({
        toolUse: { name: "Write", input: { file_path: "approval-fixture.txt", content: "synthetic content" } },
        decision: { allow, ...(allow ? {} : { reason: "SYNTHETIC_USER_DENIAL" }) },
      });
      expect(events, stderr).toContainEqual(expect.objectContaining({
        type: "permission_request", kind: "tool", toolName: "Write",
      }));
      expect(written).toBe(allow ? "synthetic content" : null);
      if (!allow) expect(JSON.stringify(requests)).toContain("SYNTHETIC_USER_DENIAL");
    }, 40_000);
    it.each([
      ["Ask", "default", false],
      ["Assist", "acceptEdits", false],
      ["Auto", "default", true],
    ])("waits for a write snapshot acknowledgement in %s", async (name, permissionMode, fullAccess) => {
      const { events, stderr, written, writesBeforeAcknowledgement } = await runProbe({
        toolUse: { name: "Write", input: { file_path: "approval-fixture.txt", content: "synthetic content" } },
        decision: { allow: true },
        permissionMode, fullAccess, capturePreWriteSnapshots: true,
      });
      expect(events.filter((event) => event.type === "pre_write_snapshot"), stderr).toEqual([
        expect.objectContaining({ toolName: "Write", filePath: expect.stringMatching(/approval-fixture\.txt$/) }),
      ]);
      expect(events.some((event) => event.type === "permission_request")).toBe(name === "Ask");
      expect(writesBeforeAcknowledgement).toEqual([false]);
      expect(written).toBe("synthetic content");
    }, 40_000);
    it("denies an automatically approved edit when the snapshot fails", async () => {
      const { requests, written, events, stderr } = await runProbe({
        toolUse: { name: "Write", input: { file_path: "approval-fixture.txt", content: "synthetic content" } },
        permissionMode: "acceptEdits", capturePreWriteSnapshots: true,
        snapshotError: "SYNTHETIC_SNAPSHOT_ERROR",
      });
      expect(events, stderr).toContainEqual(expect.objectContaining({ type: "pre_write_snapshot" }));
      expect(written).toBeNull();
      expect(JSON.stringify(requests)).toContain("SYNTHETIC_SNAPSHOT_ERROR");
    }, 40_000);
    it("returns the selected Ask answer even in full access", async () => {
      const question = "Which route?";
      const questions = [{
        question, header: "Route", multiSelect: false,
        options: [
          { label: "North", description: "Use the north route" },
          { label: "South", description: "Use the south route" },
        ],
      }];
      const { requests, events, stderr } = await runProbe({
        toolUse: { name: "AskUserQuestion", input: { questions } },
        fullAccess: true,
        decision: { allow: true, answers: { [question]: "South" } },
      });
      expect(events, stderr).toContainEqual(expect.objectContaining({
        type: "permission_request", kind: "ask", questions,
      }));
      expect(requests.some(({ body }) => JSON.stringify(toolResult(body))?.includes("South"))).toBe(true);
    }, 40_000);
    it("shows the plan body and returns the user's decision in full access", async () => {
      const plan = "Review the local fixture and summarize the findings.";
      const { requests, events, stderr } = await runProbe({
        toolUse: { name: "ExitPlanMode", input: { plan } },
        fullAccess: true,
        decision: { allow: false, reason: "SYNTHETIC_PLAN_DENIAL" },
      });
      const permissions = events.filter(({ type }) => type === "permission_request");
      const results = requests.map(({ body }) => toolResult(body)).filter(Boolean);
      expect(permissions, JSON.stringify(results) || stderr).toContainEqual(expect.objectContaining({
        type: "permission_request", kind: "plan", plan,
      }));
      expect(JSON.stringify(requests)).toContain("SYNTHETIC_PLAN_DENIAL");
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


describe("Stage C MCP using the bundled SDK", () => {
  const call = { name: "mcp__fixture__echo", input: { ping: "fixture" } };
  it("uses only the configured HTTP MCP headers and excludes unmanaged native MCP discovery", async () => {
    const result = await runProbe({ toolUse: call, external: { http: true, rules: { echo: "allow" } } });
    const calls = result.requests.filter(({ url, body }) => url === "/fixture-mcp" && body.method === "tools/call");
    expect(calls).toHaveLength(1);
    expect(calls[0].headers).toMatchObject({
      authorization: "Bearer fixture-http-token",
      "x-own-service": "fixture",
    });
    expect(calls[0].headers["x-api-key"]).toBeUndefined();
    const modelRequests = result.requests.filter(({ url }) => url.startsWith("/v1/messages"));
    expect(modelRequests.some(({ body }) => JSON.stringify(toolResult(body))?.includes("fixture HTTP result"))).toBe(true);
    expect(result.events.some(({ type }) => type === "permission_request")).toBe(false);
    expect(result.unregisteredStarted).toBe(false);
  }, 40_000);
  it("allows configured calls, provides a clean child environment, and redacts and bounds emitted tool results", async () => {
    expect(missing).toEqual([]);
    const result = await runProbe({ toolUse: call, external: { rules: { echo: "allow" } } });
    expect(result.events.some((event) => event.type === "permission_request")).toBe(false);
    expect(result.mcpCalls).toHaveLength(1);
    const [{ keys, cwd }] = result.mcpCalls;
    expect(keys).toContain("OWN_MCP_TOKEN");
    expect(keys.filter((key) => /^(ANTHROPIC_|OPENAI_|HINO_|CLAUDE_)/i.test(key))).toEqual([]);
    expect(cwd).toMatch(/xdg$/);
    const text = JSON.stringify(result.events);
    const leaks = result.events.filter((event) => JSON.stringify(event).includes("private-mcp-token"))
      .map(({ message }) => [message.type, message.subtype, Object.keys(message).filter((key) =>
        JSON.stringify(message[key])?.includes("private-mcp-token"))]);
    expect(leaks).toEqual([]);
    expect(text.includes("<redacted> " + "x".repeat(16373))).toBe(true);
    expect(text.includes("x".repeat(16374))).toBe(false);
  }, 40_000);

  it.each([
    ["acceptEdits", false, {}],
    ["default", true, { echo: "ask", "*": "allow" }],
  ])("requests approval in %s with full access %s, even through allowedTools", async (permissionMode, fullAccess, rules) => {
    const result = await runProbe({
      toolUse: call, external: { rules, sdkAllowed: true }, permissionMode, fullAccess, decision: { allow: true },
    });
    expect(result.events.filter((event) => event.type === "permission_request"))
      .toEqual([expect.objectContaining({ toolName: call.name, mcpPolicy: "ask", input: call.input })]);
    expect(result.mcpCalls).toHaveLength(1);
  }, 40_000);

  it("denies exact rules over the service default through the SDK allow path in full access", async () => {
    const result = await runProbe({
      toolUse: call, external: { rules: { echo: "deny", "*": "allow" }, sdkAllowed: true },
      fullAccess: true, decision: { allow: true },
    });
    expect(result.events.filter((event) => event.type === "permission_request")).toHaveLength(0);
    expect(result.mcpCalls).toHaveLength(0);
    const denial = result.requests.map(({ body }) => toolResult(body)).find((value) => value !== undefined);
    expect(JSON.stringify(denial)).toContain("用户已禁止");
  }, 40_000);

  it("applies deny when the SDK normalizes the advertised tool name to an alias", async () => {
    const result = await runProbe({
      toolUse: { ...call, name: "mcp__fixture__echo_v1" },
      external: { toolName: "echo.v1", rules: { "echo.v1": "deny", echo_v1: "allow", "*": "allow" } },
      fullAccess: true,
    });
    expect(result.events.some(({ type }) => type === "permission_request")).toBe(false);
    expect(result.mcpCalls).toHaveLength(0);
    const denial = result.requests.map(({ body }) => toolResult(body)).find((value) => value !== undefined);
    expect(JSON.stringify(denial)).toContain("用户已禁止");
  }, 40_000);

  it("applies a changed tool policy while resuming the same SDK session", async () => {
    const workspace = mkdtempSync(path.join(tmpdir(), "hino-mcp-resume-"));
    try {
      const initial = await runProbe({ workspace, toolUse: call, external: { rules: { echo: "allow" } } });
      expect(initial.mcpCalls).toHaveLength(1);
      const session = initial.events.find(({ message }) => message?.type === "system" && message.subtype === "init")
        ?.message.session_id;
      expect(session).toEqual(expect.any(String));
      const resumed = await runProbe({
        workspace, resume: session, toolUse: { ...call, id: "toolu_resumed" },
        external: { rules: { echo: "deny" }, sdkAllowed: true }, fullAccess: true,
      });
      expect(resumed.events).toContainEqual(expect.objectContaining({
        type: "sdk", message: expect.objectContaining({ type: "system", subtype: "init", session_id: session }),
      }));
      expect(resumed.mcpCalls).toHaveLength(1);
      const denial = resumed.requests.map(({ body }) => toolResult(body, "toolu_resumed")).find((value) => value !== undefined);
      expect(JSON.stringify(denial)).toContain("用户已禁止");
    } finally {
      rmSync(workspace, { recursive: true, force: true });
    }
  }, 60_000);

  it("finishes a plain turn after stdio fails and calls the tool on the next healthy turn", async () => {
    const crashed = await runProbe({ toolUse: call, external: { rules: {}, crash: true } });
    expect(crashed.events).toContainEqual(expect.objectContaining({
      type: "sdk", message: expect.objectContaining({ type: "system", subtype: "init",
        mcp_servers: expect.arrayContaining([expect.objectContaining({ name: "fixture", status: "failed" })]) }),
    }));
    expect(crashed.events).toContainEqual(expect.objectContaining({
      type: "sdk", message: expect.objectContaining({ type: "result", is_error: false }),
    }));
    const recovered = await runProbe({ toolUse: call, external: { rules: { "*": "allow" } } });
    expect(recovered.mcpCalls).toHaveLength(1);
  }, 60_000);
});


describe("Stage D browser tools using the bundled SDK", () => {
  it("invokes the host browser endpoint without an external MCP approval", async () => {
    expect(missing).toEqual([]);
    const toolUse = { name: "mcp__hino_browser__browser_snapshot", input: {} };
    const result = await runProbe({
      toolUse, browser: true, external: { http: true, rules: { "*": "deny" } },
    });
    const tools = result.requests.filter(({ url, body }) => url === "/fixture-browser" && body.method === "tools/call");
    expect(tools).toHaveLength(1);
    expect(tools[0].body.params.name).toBe("browser_snapshot");
    expect(result.events.some(({ type }) => type === "permission_request")).toBe(false);
    const returned = result.requests.filter(({ url }) => url.startsWith("/v1/messages"))
      .some(({ body }) => JSON.stringify(toolResult(body))?.includes("fixture browser snapshot"));
    expect(returned).toBe(true);
  }, 40_000);
});
