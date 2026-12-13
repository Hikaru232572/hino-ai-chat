#!/usr/bin/env node
// Hino embedded Agent bridge. One process per turn. The first stdin line is the
// turn config (including secrets, so they never appear on a command line). Later
// lines are permission decisions. The bridge only translates SDK events; it does
// not implement an agent loop.
import { randomBytes } from 'node:crypto';
import { spawn } from 'node:child_process';
import path from 'node:path';
import readline from 'node:readline';
import { createRequire } from 'node:module';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
// The SDK inherits its CLI environment into stdio servers. Re-launch the
// configured program with an explicit environment and the same wire pipes.
if (process.argv[2] === '--mcp-stdio') {
  try {
    const { command, args, cwd, env } = JSON.parse(process.env.HINO_MCP_LAUNCH);
    const child = spawn(command, args, { cwd, env, stdio: 'inherit', windowsHide: true });
    child.once('error', (error) => {
      process.stderr.write(String(error) + '\n');
      process.exitCode = 1;
    });
    child.once('exit', (code, signal) => {
      if (signal) process.stderr.write(`MCP process exited with ${signal}\n`);
      process.exitCode = code ?? 1;
    });
  } catch (error) {
    process.stderr.write(String(error) + '\n');
    process.exitCode = 1;
  }
} else {
  await runBridge();
}

async function runBridge() {
const sdkRoot = process.env.HINO_AGENT_SDK_ROOT || here;
const require = createRequire(import.meta.url);
const sdkEntry = require.resolve('@anthropic-ai/claude-agent-sdk', {
  paths: [sdkRoot],
});
const { createSdkMcpServer, query, tool } = await import(pathToFileURL(sdkEntry).href);

const emit = (value) => process.stdout.write(`${JSON.stringify(value)}\n`);
const finish = (code) => {
  process.stdout.end(() => process.exit(code));
};

const HINO_READ = new Set([
  'mcp__hino_memory__list_chat_attachments',
  'mcp__hino_memory__read_chat_attachment',
  'mcp__hino_memory__find_weather_locations',
  'mcp__hino_memory__get_weather',
  'mcp__hino_memory__get_codex_task',
  'mcp__hino_memory__get_local_time',
  'mcp__hino_memory__list_reminders',
]);
// Rust approves these itself before performing the side effect.
const HINO_WRITE = new Set([
  'mcp__hino_memory__delegate_codex',
  'mcp__hino_memory__create_reminder',
  'mcp__hino_memory__cancel_reminder',
  'mcp__hino_memory__submit_media_task',
]);
// Claude Code acceptEdits semantics: auto-approve file edits only.
const HINO_EDIT = new Set(['Write', 'Edit', 'MultiEdit', 'NotebookEdit']);

let config = null;
let abortController = null;
let apiKey = '';
let secrets = [];
let seq = 0;
const pending = new Map();
const snapshots = new Map();
const toolSnapshots = new Map();
const plans = new Map();
let started = false;
let aborted = false;

let secretPattern;
const redact = (text) => secretPattern ? String(text).replace(secretPattern, '<redacted>') : String(text);

function cleanToolData(value) {
  if (typeof value === 'string') {
    const clean = redact(value);
    const data = Buffer.from(clean);
    const limit = config.maxToolOutputBytes ?? 16 * 1024;
    if (data.length <= limit) return clean;
    let end = limit;
    while ((data[end] & 0xc0) === 0x80) end--;
    return data.subarray(0, end).toString('utf8');
  }
  if (Array.isArray(value)) return value.map(cleanToolData);
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [redact(key), cleanToolData(item)]));
  }
  return value;
}

function sdkMcpServers() {
  return Object.fromEntries(Object.entries(config.mcpServers ?? {}).map(([slug, server]) => {
    if (slug === 'hino_memory' || server.type !== 'stdio') return [slug, server];
    const { command, args, cwd, env } = server;
    const isolated = new Map();
    for (const [key, value] of [...Object.entries(config.mcpSystemEnv ?? {}), ...Object.entries(env ?? {})]) {
      isolated.set(process.platform === 'win32' ? key.toLowerCase() : key, [key, value]);
    }
    return [slug, {
      type: 'stdio',
      command: process.execPath,
      args: [fileURLToPath(import.meta.url), '--mcp-stdio'],
      env: {
        NODE_OPTIONS: '',
        NODE_PATH: '',
        HINO_MCP_LAUNCH: JSON.stringify({command, args, cwd: cwd ?? config.cwd, env: Object.fromEntries(isolated.values())}),
      },
    }];
  }));
}

function externalMcp(toolName) {
  if (!toolName.startsWith('mcp__')) return null;
  const policies = config.mcpToolPolicies ?? {};
  const slugs = Object.keys(policies).filter((slug) => toolName.startsWith('mcp__' + slug + '__'));
  const internal = toolName.startsWith('mcp__hino_memory__') ||
    toolName.startsWith('mcp__hino_browser__');
  if (slugs.length > 1 || internal && slugs.length) return { policy: 'deny' };
  if (internal) return null;
  if (!slugs.length) return { policy: 'ask' };
  const [slug] = slugs;
  const tool = toolName.slice(slug.length + 7);
  const rules = policies[slug];
  // Claude Code replaces characters outside its tool-name alphabet with "_".
  // Resolve aliases together so two advertised names cannot weaken a denial.
  const matching = Object.entries(rules)
    .filter(([name]) => name !== '*' && name.replace(/[^a-zA-Z0-9_-]/g, '_') === tool)
    .map(([, policy]) => policy);
  const policy = ['deny', 'ask', 'allow'].find((value) => matching.includes(value));
  return { policy: policy ?? rules['*'] ?? 'ask' };
}

async function decideMcp(toolName, input, toolUseID, { policy }) {
  if (policy === 'allow') return { behavior: 'allow', updatedInput: input };
  if (policy === 'deny') {
    return { behavior: 'deny', message: '用户已禁止调用此 MCP 工具（' + toolName + '），不得重试或绕过。', interrupt: false };
  }
  const decision = await requestPermission({
    kind: 'tool', toolName, toolUseID, input: cleanToolData(input), mcpPolicy: 'ask',
  });
  return decision.allow === true
    ? { behavior: 'allow', updatedInput: input }
    : { behavior: 'deny', message: decision.reason || '用户拒绝本次 MCP 工具调用。', interrupt: false };
}

async function beforeMcp(event, toolUseID) {
  const mcp = externalMcp(event.tool_name);
  if (!mcp) return {};
  const decision = await decideMcp(event.tool_name, event.tool_input, toolUseID, mcp);
  return {
    hookSpecificOutput: {
      hookEventName: 'PreToolUse',
      permissionDecision: decision.behavior,
      ...(decision.message ? { permissionDecisionReason: decision.message } : {}),
    },
  };
}

function requestPermission(payload) {
  const requestId = String(++seq);
  emit({ type: 'permission_request', requestId, ...payload });
  return new Promise((resolve) => pending.set(requestId, resolve));
}

function snapshotBeforeEdit(toolName, input, toolUseID) {
  const filePath = input.file_path ?? input.path ?? input.notebook_path;
  if (typeof filePath !== 'string' || !filePath) {
    return Promise.resolve({ allow: false, reason: '文件编辑缺少目标路径。' });
  }
  const key = toolUseID && JSON.stringify([toolUseID, filePath]);
  if (key && toolSnapshots.has(key)) return toolSnapshots.get(key);
  const requestId = String(++seq);
  const result = new Promise((resolve) => snapshots.set(requestId, resolve));
  if (key) toolSnapshots.set(key, result);
  emit({ type: 'pre_write_snapshot', requestId, toolName, filePath });
  return result;
}

async function allowTool(toolName, input, toolUseID) {
  if (config.capturePreWriteSnapshots && HINO_EDIT.has(toolName)) {
    const decision = await snapshotBeforeEdit(toolName, input, toolUseID);
    if (!decision.allow) {
      return { behavior: 'deny', message: decision.reason, interrupt: false };
    }
  }
  return { behavior: 'allow', updatedInput: input };
}

// The SDK can approve native edits before calling canUseTool (acceptEdits or
// a saved allow rule). The hook covers that path without granting permission.
async function beforeNativeEdit(event, toolUseID) {
  const decision = await snapshotBeforeEdit(event.tool_name, event.tool_input, toolUseID);
  if (decision.allow) return {};
  return {
    hookSpecificOutput: {
      hookEventName: 'PreToolUse',
      permissionDecision: 'deny',
      permissionDecisionReason: decision.reason,
    },
  };
}

function resolvePending(decision) {
  for (const resolve of snapshots.values()) resolve(decision);
  snapshots.clear();
  for (const resolve of pending.values()) resolve(decision);
  pending.clear();
}

function cachePlan(message) {
  if (message.type !== 'assistant') return;
  for (const block of message.message?.content ?? []) {
    if (block.type === 'tool_use' && block.name === 'ExitPlanMode') {
      if (typeof block.input?.plan === 'string') {
        plans.set(block.id, block.input.plan);
      }
    }
  }
}

async function canUseTool(toolName, input, options) {
  if (toolName.startsWith('mcp__hino_browser__') && config.allowedTools?.includes(toolName)) {
    return { behavior: 'allow', updatedInput: input };
  }
  const mcp = externalMcp(toolName);
  if (mcp) return decideMcp(toolName, input, options?.toolUseID, mcp);
  if (toolName === 'AskUserQuestion') {
    const decision = await requestPermission({
      kind: 'ask',
      toolName,
      toolUseID: options?.toolUseID ?? '',
      input,
      questions: input?.questions ?? [],
    });
    if (!decision.allow) {
      return {
        behavior: 'deny',
        message: decision.reason || '用户没有回答这些问题。',
        interrupt: false,
      };
    }
    if (!decision.answers || typeof decision.answers !== 'object') {
      return {
        behavior: 'deny',
        message: '没有收到回答，不能代替用户作答。',
        interrupt: false,
      };
    }
    return {
      behavior: 'allow',
      updatedInput: { ...input, answers: decision.answers },
    };
  }
  if (toolName === 'ExitPlanMode') {
    const plan = plans.get(options?.toolUseID) ?? null;
    const decision = await requestPermission({
      kind: 'plan',
      toolName,
      toolUseID: options?.toolUseID ?? '',
      input,
      plan,
    });
    if (!decision.allow) {
      return {
        behavior: 'deny',
        message: decision.reason || '用户拒绝批准该计划，请继续修改计划。',
        interrupt: false,
      };
    }
    if (typeof plan !== 'string' || !plan.trim()) {
      return {
        behavior: 'deny',
        message: '计划正文缺失，禁止批准；请重新提交计划。',
        interrupt: false,
      };
    }
    return { behavior: 'allow', updatedInput: input };
  }
  if (HINO_WRITE.has(toolName) || HINO_READ.has(toolName) ||
      (toolName === 'mcp__hino_memory__search_hino_memory' && config.allowedTools?.includes(toolName))) {
    return { behavior: 'allow', updatedInput: input };
  }
  if (config.fullAccess || (config.permissionMode === 'acceptEdits' && HINO_EDIT.has(toolName))) {
    return allowTool(toolName, input, options?.toolUseID);
  }
  const decision = await requestPermission({
    kind: 'tool',
    toolName,
    toolUseID: options?.toolUseID ?? '',
    input,
  });
  return decision.allow
    ? allowTool(toolName, input, options?.toolUseID)
    : {
        behavior: 'deny',
        message:
          decision.reason ||
          '用户拒绝本次操作；不得重试或换工具绕过授权。',
        interrupt: false,
      };
}

function reasoningOptions() {
  return config.effort ? { effort: config.effort, thinking: { type: 'adaptive' } } : {};
}

async function runProbe() {
  abortController = new AbortController();
  const token = randomBytes(8).toString('hex');
  let toolCalled = false;
  let streamed = '';
  const server = createSdkMcpServer({
    name: 'hino_magpie_probe',
    tools: [
      tool('ping', 'Return a random test token.', {}, async () => {
        toolCalled = true;
        return { content: [{ type: 'text', text: token }] };
      }),
    ],
  });
  const handle = query({
    prompt: 'Call the hino_magpie_probe ping tool. After it returns, reply with exactly the token it returned.',
    options: {
      cwd: config.cwd,
      env: config.env,
      model: config.model,
      ...reasoningOptions(),
      tools: [],
      mcpServers: { hino_magpie_probe: server },
      allowedTools: ['mcp__hino_magpie_probe__ping'],
      strictMcpConfig: true,
      settingSources: [],
      settings: { fallbackModel: [] },
      includePartialMessages: true,
      maxTurns: 3,
      abortController,
    },
  });
  let passed = false;
  for await (const message of handle) {
    if (toolCalled && message.type === 'stream_event' && message.event?.delta?.type === 'text_delta') {
      streamed += message.event.delta.text ?? '';
    }
    if (message.type === 'result') {
      if (message.is_error) {
        throw new Error((message.errors ?? []).join('\n') || 'Agent 模型测试失败。');
      }
      passed = toolCalled && streamed.includes(token);
    }
  }
  emit({ type: 'probe_result', passed });
  finish(passed ? 0 : 1);
}

async function runTurn() {
  abortController = new AbortController();
  const handle = query({
    prompt: config.prompt,
    options: {
      cwd: config.cwd,
      env: config.env,
      model: config.model,
      ...reasoningOptions(),
      resume: config.resume ?? undefined,
      sessionId: config.sessionId ?? undefined,
      persistSession: config.persistSession ?? true,
      permissionMode: config.permissionMode,
      includePartialMessages: true,
      systemPrompt: {
        type: 'preset',
        preset: 'claude_code',
        append: config.systemPromptAppend,
      },
      settingSources: ['user', 'project', 'local'],
      mcpServers: sdkMcpServers(),
      // Native discovery could start stdio outside the isolated launcher.
      strictMcpConfig: true,
      plugins: config.plugins,
      allowedTools: config.allowedTools,
      settings: config.settings,
      canUseTool,
      hooks: {
        PreToolUse: [
          { matcher: '^mcp__', hooks: [beforeMcp] },
          ...(config.capturePreWriteSnapshots
            ? [{ matcher: '^(Write|Edit|MultiEdit|NotebookEdit)$', hooks: [beforeNativeEdit] }]
            : []),
        ],
      },
      abortController,
      stderr: (line) => process.stderr.write(`${redact(line)}\n`),
    },
  });
  try {
    for await (const message of handle) {
      cachePlan(message);
      const content = message.message?.content;
      if (Array.isArray(content)) {
        message.message.content = content.map((block) => {
          if (block.type === 'tool_result') {
            return { ...block, content: cleanToolData(block.content) };
          }
          if (block.type === 'tool_use' && externalMcp(block.name)) {
            return { ...block, input: cleanToolData(block.input) };
          }
          return block;
        });
      }
      if (Object.hasOwn(message, 'tool_use_result')) {
        message.tool_use_result = cleanToolData(message.tool_use_result);
      }
      emit({ type: 'sdk', message });
    }
  } catch (error) {
    if (aborted || abortController.signal.aborted) {
      emit({ type: 'stopped' });
    } else {
      emit({ type: 'error', message: redact(error?.stack || error) });
      finish(1);
      return;
    }
  }
  finish(0);
}

async function runReport() {
  abortController = new AbortController();
  const handle = query({
    prompt: config.prompt,
    options: {
      cwd: config.cwd,
      env: config.env,
      systemPrompt: config.systemPrompt,
      settingSources: ['user'],
      persistSession: false,
      tools: [],
      mcpServers: {},
      strictMcpConfig: true,
      permissionMode: 'dontAsk',
      extraArgs: { 'disable-slash-commands': null },
      abortController,
    },
  });
  let report;
  for await (const message of handle) {
    if (message.type === 'result') {
      if (message.subtype !== 'success' || message.is_error || message.permission_denials?.length) {
        throw new Error((message.errors ?? []).join('\n') || message.result || '人格汇报失败。');
      }
      report = message.result;
    }
  }
  if (!report?.trim()) throw new Error('内嵌 Agent 退出，未返回人格汇报。');
  emit({ type: 'report_result', text: report });
  finish(0);
}

function start(line) {
  if (started) return;
  started = true;
  let parsed;
  try {
    parsed = JSON.parse(line);
  } catch {
    emit({ type: 'error', message: 'Agent 桥配置不是合法 JSON。' });
    finish(1);
    return;
  }
  if (!['start', 'probe', 'report'].includes(parsed?.type)) {
    emit({ type: 'error', message: 'Agent 桥缺少启动配置。' });
    finish(1);
    return;
  }
  config = parsed;
  apiKey = config.env?.ANTHROPIC_API_KEY ?? '';
  const auth = config.mcpServers?.hino_memory?.headers?.Authorization ?? '';
  secrets = [apiKey, auth, auth.startsWith('Bearer ') ? auth.slice(7) : auth, ...(config.mcpRedactions ?? [])];
  const escaped = [...new Set(secrets.filter(Boolean))]
    .sort((a, b) => b.length - a.length)
    .map((secret) => secret.replace(/[^a-zA-Z0-9]/g, (char) => '\\u' + char.charCodeAt(0).toString(16).padStart(4, '0')));
  if (escaped.length) secretPattern = new RegExp(escaped.join('|'), 'g');
  if (config.type === 'probe') {
    void runProbe().catch((error) => {
      emit({ type: 'error', message: redact(error?.message || error) });
      finish(1);
    });
  } else if (config.type === 'report') {
    void runReport().catch((error) => {
      emit({ type: 'error', message: redact(error?.message || error) });
      finish(1);
    });
  } else {
    void runTurn();
  }
}

function handleLine(line) {
  if (!started) {
    start(line);
    return;
  }
  let value;
  try {
    value = JSON.parse(line);
  } catch {
    emit({ type: 'error', message: 'Agent 桥收到非 JSON 输入。' });
    return;
  }
  if (value.type === 'snapshot_ack') {
    const resolve = snapshots.get(value.requestId);
    if (resolve) {
      snapshots.delete(value.requestId);
      resolve({ allow: value.error === undefined, reason: value.error });
    }
    return;
  }
  if (value.type === 'decision') {
    const resolve = pending.get(value.requestId);
    if (resolve) {
      pending.delete(value.requestId);
      resolve({
        allow: value.allow === true,
        answers: value.answers,
        reason: value.reason,
      });
    }
    return;
  }
  if (value.type === 'stop' || value.type === 'shutdown') {
    aborted = true;
    resolvePending({ allow: false, reason: '本轮已停止。' });
    abortController?.abort();
    rl.close();
  }
}

const rl = readline.createInterface({ input: process.stdin });
rl.on('line', handleLine);
rl.on('close', () => {
  if (started) {
    aborted = true;
    resolvePending({ allow: false, reason: '本轮已停止。' });
    abortController?.abort();
  }
});
process.on('unhandledRejection', (error) => {
  emit({ type: 'error', message: redact(error?.stack || error) });
  finish(1);
});


}
