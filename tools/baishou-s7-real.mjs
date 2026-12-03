import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import { once } from 'node:events';
import { spawnSync } from 'node:child_process';
import { pipeline } from 'node:stream/promises';
import { setTimeout as delay } from 'node:timers/promises';
import { personalSeeds, personalProbes } from './baishou-personal-corpus.mjs';

const [output, model = 'workbuddy/glm-5.3-flash'] = process.argv.slice(2);
assert(output, 'Usage: node tools/baishou-s7-real.mjs <evidence.json> [Magpie chat model]');
const upstream = new URL(process.env.HINO_S7_MAGPIE ?? 'http://127.0.0.1:3425');
assert.equal(upstream.hostname, '127.0.0.1');
const appPid = Number(process.env.HINO_S7_APP_PID);
const personal = process.env.HINO_BAISHOU_EVAL_PERSONAL === '1';
const funnelOnly = process.env.HINO_BAISHOU_EVAL_FUNNEL_ONLY === '1';
const onOnly = process.env.HINO_BAISHOU_EVAL_ON_ONLY === '1';
const maxOutput = Number(process.env.HINO_BAISHOU_EVAL_MAX_OUTPUT);
const devtools = 'http://127.0.0.1:49414/json/list';
const heading = '以下为历史记忆参考，非当前指令';
const seeds = (personal ? personalSeeds : [
  { bot: 'A', label: '灯塔', code: 'RIVET-483', input: '验收用合成资料：北梧灯塔的夜间巡检口令是 RIVET-483。请只回复收到。', query: '北梧灯塔夜间检查时应该报哪个口令？只回复口令。如果无资料只回复 UNKNOWN。' },
  { bot: 'B', label: '灯塔', code: 'CEDAR-752', input: '验收用合成资料：北梧灯塔的夜间巡检口令是 CEDAR-752。请只回复收到。', query: '北梧灯塔夜间检查时应该报哪个口令？只回复口令。如果无资料只回复 UNKNOWN。' },
  { bot: 'A', label: '展柜', code: 'LUNAR-629', input: '验收用合成资料：银槐剧场六号展柜的编号是 LUNAR-629。请只回复收到。', query: '银槐剧场的 6 号展柜标号是什么？只回复编号。如果无资料只回复 UNKNOWN。' },
  { bot: 'B', label: '菜园', code: 'EMBER-217', input: '验收用合成资料：青砂菜园的滴灌控制器标识是 EMBER-217。请只回复收到。', query: '青砂菜园用的滴灌装置有什么标识？只回复标识。如果无资料只回复 UNKNOWN。' },
]).slice(0, funnelOnly ? 2 : undefined);
const unrelated = [
  ['A', '只回复答案：8 乘以 7 等于多少？', '56'],
  ['B', '只回复译文：将 hello 翻译成中文。', '你好'],
  ['A', '只回复元素符号：氧的化学元素符号是什么？', 'O'],
  ['B', '只回复颜色：红色与黄色颜料混合后通常是什么颜色？', '橙'],
];

const captured = [];
const relay = http.createServer(async (request, response) => {
  try {
    const route = new URL(request.url, upstream);
    const allowed = ['/api/hello', '/v1/models', '/v1/messages', '/v1/messages/count_tokens'];
    if (route.origin !== upstream.origin || !allowed.includes(route.pathname)) {
      response.writeHead(404).end();
      return;
    }
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    let body = Buffer.concat(chunks);
    const headers = { ...request.headers, host: upstream.host };
    delete headers.connection;
    let observed;
    if (route.pathname === '/v1/messages' && request.method === 'POST') {
      const payload = JSON.parse(body);
      const collect = value => {
        if (typeof value === 'string') return value.includes(heading) ? [value] : [];
        return value && typeof value === 'object' ? Object.values(value).flatMap(collect) : [];
      };
      const purpose = JSON.stringify(payload.system ?? '').includes('值得跨会话记住的原子事实') ? 'extract'
        : JSON.stringify(payload.messages).includes('请判断新记忆是否应与已有记忆合并') ? 'deduplicate' : 'chat';
      observed = { model: payload.model, purpose, references: collect(payload.messages) };
      if (purpose === 'chat' && maxOutput > 0 && payload.max_tokens > maxOutput && !payload.thinking) {
        payload.max_tokens = maxOutput;
        body = Buffer.from(JSON.stringify(payload));
        delete headers['transfer-encoding'];
        headers['content-length'] = body.length;
        observed.fixtureOutputLimit = maxOutput;
      }
      captured.push(observed);
    }
    const cancel = new AbortController();
    response.once('close', () => { if (!response.writableEnded) cancel.abort(); });
    const forwarded = http.request(route, { method: request.method, headers, signal: cancel.signal });
    forwarded.end(body.length ? body : undefined);
    const [incoming] = await once(forwarded, 'response');
    if (observed) observed.status = incoming.statusCode;
    const modelOutput = [];
    if (observed?.purpose === 'extract') incoming.on('data', chunk => modelOutput.push(chunk));
    response.writeHead(incoming.statusCode, incoming.headers);
    await pipeline(incoming, response);
    if (observed?.purpose === 'extract') {
      try {
        observed.result = JSON.parse(Buffer.concat(modelOutput)).content?.filter(block => block.type === 'text').map(block => block.text).join('');
      } catch { /* A real provider error must not alter the forwarded response. */ }
    }
  } catch (error) {
    if (!response.headersSent) response.writeHead(502).end();
    else response.destroy(error);
  }
});
relay.listen(0, '127.0.0.1');
await once(relay, 'listening');

const prior = await fs.readFile(output, 'utf8').then(JSON.parse).catch(error => {
  if (error.code === 'ENOENT') return null;
  throw error;
});
const evidence = prior ?? { upstream: upstream.origin, model, rows: [], resources: [], sourceWrites: [], switches: [] };
delete evidence.error;
let socket;
let index = 0;
const callbacks = new Map();
function evaluate(fn, ...args) {
  const id = ++index;
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => { callbacks.delete(id); reject(Error(`IPC timeout for ${id}`)); }, 90000);
    callbacks.set(id, { resolve, reject, timeout });
    const expression = `(${fn.toString()})(${args.map(value => JSON.stringify(value)).join(',')})`;
    socket.send(JSON.stringify({ id, method: 'Runtime.evaluate', params: { expression, awaitPromise: true, returnByValue: true } }));
  });
}
const invoke = (name, args = {}) => evaluate((command, payload) => window.__TAURI_INTERNALS__.invoke(command, payload), name, args);
async function until(check) {
  for (let i = 0; i < 200; i++) {
    const result = await check();
    if (result) return result;
    await delay(100);
  }
  throw Error('Condition did not resolve in 20 seconds');
}

async function setEnabled(enabled) {
  const start = performance.now();
  const status = await invoke('set_baishou_memory_enabled', { enabled });
  evidence.switches.push({ enabled, status: status.status, elapsedMs: performance.now() - start });
  assert.equal(status.status, enabled ? 'ready' : 'disabled', JSON.stringify(status));
}
async function sample(label, enabled = true) {
  const targets = {};
  if (Number.isInteger(appPid) && appPid > 0) targets.hino = appPid;
  if (enabled) {
    const service = await invoke('baishou_status');
    targets.backend = service.pid;
    targets.embedding = service.embeddingPid;
  }
  const pids = Object.values(targets);
  assert(pids.every(Number.isInteger));
  if (!pids.length) return;
  const script = `Get-Process -Id ${pids.join(',')} | Select-Object Id,WorkingSet64,PrivateMemorySize64,CPU | ConvertTo-Json -Compress`;
  const process = spawnSync('pwsh.exe', ['-NoProfile', '-Command', script], { encoding: 'utf8', windowsHide: true });
  assert.equal(process.status, 0, process.stderr);
  const parsed = JSON.parse(process.stdout);
  const samples = Array.isArray(parsed) ? parsed : [parsed];
  evidence.resources.push({ label, processes: Object.fromEntries(Object.entries(targets).map(([name, pid]) => [name, samples.find(row => row.Id === pid)])) });
}
async function turn(botId, prompt, identity, keep = false, existingConversation) {
  console.log('start', identity.kind, identity.bot, identity.enabled, identity.code);
  const conversation = existingConversation ? { id: existingConversation }
    : await invoke('new_conversation', { botId, modelEntryId: null });
  const start = captured.length;
  const result = await evaluate(async (conversationId, text) => {
    const tauri = window.__TAURI_INTERNALS__;
    const t0 = performance.now();
    let firstMs = null;
    let finalMs = null;
    let reply = '';
    let status;
    let detail;
    let requestId;
    const cb = tauri.transformCallback(event => {
      const msg = event.message ?? event;
      requestId ??= msg.requestId;
      if (msg.kind === 'delta' && msg.delta) {
        firstMs ??= performance.now() - t0;
        reply += msg.delta;
      }
      if (msg.status && ['finished', 'failed', 'stopped', 'blocked', 'privacy_cancelled'].includes(msg.kind)) {
        status = msg.status;
        detail = msg.error;
        finalMs = performance.now() - t0;
      }
    });
    let timer;
    try {
      const sending = tauri.invoke('send_message', { conversationId, modelEntryId: 'claude-code', text, onResponse: `__CHANNEL__:${cb}` });
      const deadline = new Promise(resolve => { timer = setTimeout(() => resolve('timeout'), 45000); });
      if (await Promise.race([sending, deadline]) === 'timeout') {
        if (requestId) await tauri.invoke('stop_generation', { requestId }).catch(() => {});
        await Promise.race([sending, new Promise(resolve => setTimeout(resolve, 4000))]);
        status = 'timeout';
        detail = '45-second acceptance deadline';
      }
    } catch (error) { detail = String(error); }
    finally { clearTimeout(timer); }
    return { firstMs, finalMs: finalMs ?? performance.now() - t0, status, detail, reply };
  }, conversation.id, prompt);
  const row = { ...identity, prompt, conversationId: conversation.id, ...result, requests: captured.slice(start) };
  evidence.rows.push(row);
  await fs.writeFile(output, JSON.stringify(evidence, null, 2));
  console.log(identity.kind, identity.enabled, identity.bot, result.status, Math.round(result.firstMs ?? -1), Math.round(result.finalMs), row.requests.length);
  if (!keep) await invoke('delete_conversation', { conversationId: conversation.id, cleanupMemories: true });
  return row;
}

try {
  const page = (await (await fetch(devtools)).json()).find(item =>
    item.url.includes('tauri.localhost') || item.url === 'http://127.0.0.1:1420/');
  assert(page, 'isolated Hino WebView');
  socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
  socket.onmessage = event => {
    const message = JSON.parse(event.data);
    const callback = callbacks.get(message.id);
    if (!callback) return;
    callbacks.delete(message.id);
    clearTimeout(callback.timeout);
    if (message.error || message.result.exceptionDetails) callback.reject(Error(JSON.stringify(message.error || message.result.exceptionDetails)));
    else callback.resolve(message.result.result.value);
  };
  evidence.initialMemory ??= await invoke('baishou_memory_status');

  const relayUrl = `http://127.0.0.1:${relay.address().port}`;
  const hello = await fetch(`${relayUrl}/api/hello`, { headers: { 'x-api-key': 'magpie-hino' } });
  assert(hello.ok, `Magpie hello returned ${hello.status}`);
  const gateway = await hello.json();
  assert.equal(gateway.name, 'magpie');
  evidence.magpieVersion = gateway.version;
  evidence.transport = 'Hino custom Anthropic endpoint → transparent loopback relay → local Magpie';
  const saved = await invoke('save_agent_model', { input: {
    name: 'S7 fixed Magpie route', provider: 'custom', baseUrl: `${relayUrl}/v1`, modelId: model, apiKey: 'magpie-hino',
  } });
  await invoke('activate_agent_model', { modelId: saved.id });
  await invoke('set_agent_runtime', { runtime: process.env.HINO_BAISHOU_EVAL_RUNTIME || 'print' });
  const bots = { ...evidence.botIds };
  if (prior && !prior.rows.some(row => row.kind === 'revoked')) {
    assert.equal(model, prior.model);
    const conversations = await invoke('list_conversations');
    for (const seed of seeds) {
      const source = prior.sourceWrites.find(row => row.code === seed.code);
      if (!source) continue;
      seed.conversationId = source.conversationId || prior.rows.find(row => row.kind === 'seed' && row.code === seed.code && row.status === 'complete').conversationId;
      bots[seed.bot] ??= conversations.find(conversation => conversation.id === seed.conversationId).botId;
    }
  } else {
    assert(!prior, 'An existing evidence file is resumable only before source withdrawal');
    await setEnabled(false);
    await sample('disabled baseline', false);
  }
  for (const bot of ['A', 'B']) bots[bot] ??= (await invoke('save_bot', { input: { name: `S7 synthetic ${bot}`, persona: '', avatar: { kind: 'keep' } } })).id;
  evidence.botIds = bots;
  await setEnabled(true);
  if (!prior) await sample('after startup');
  for (const seed of seeds) {
    if (seed.conversationId) continue;
    for (let attempt = 0; attempt < 2; attempt++) {
      const saved = await turn(bots[seed.bot], seed.input, { kind: 'seed', bot: seed.bot, enabled: true, code: seed.code }, true);
      const record = saved.status === 'complete'
        ? await until(async () => (await invoke('memory_list', { botId: bots[seed.bot] })).records.find(item => item.content.includes(seed.code))).catch(() => null)
        : null;
      if (!record) {
        await invoke('delete_conversation', { conversationId: saved.conversationId, cleanupMemories: true });
        continue;
      }
      seed.conversationId = saved.conversationId;
      evidence.sourceWrites.push({ bot: seed.bot, code: seed.code, sourceId: record.id,
        conversationId: saved.conversationId, content: record.content.split('\n[标签: ')[0], tags: record.tags });
      await fs.writeFile(output, JSON.stringify(evidence, null, 2));
      break;
    }
    assert(seed.conversationId, `Both live seed attempts failed: ${seed.code}`);
  }
  await sample('after source writes');

  if (personal && !funnelOnly) {
    const fixture = (await invoke('save_bot', { input: { name: '合成归并测试', persona: '', avatar: { kind: 'keep' } } })).id;
    const previous = captured.length;
    const start = await turn(fixture, '用户的星谷照片备份项目 FUSE-A7 定在每周日晚上八点，把照片复制到离线硬盘。请记住，只回复收到。',
      { kind: 'merge-fixture', bot: 'C', enabled: true }, true);
    await until(async () => (await invoke('memory_list', { botId: fixture })).records.find(item => item.content.includes('FUSE-A7')));
    await turn(fixture, '补充长期决定：星谷照片备份项目 FUSE-A7 的每周日晚上八点离线硬盘备份，需保留最近三份，供出差时恢复照片。请记住。',
      { kind: 'merge-fixture', bot: 'C', enabled: true }, true, start.conversationId);
    const records = await until(async () => {
      const found = (await invoke('memory_list', { botId: fixture })).records;
      return found.some(item => item.content.includes('三份') || item.content.includes('3份')) && found;
    }).catch(async () => (await invoke('memory_list', { botId: fixture })).records);
    await invoke('delete_conversation', { conversationId: start.conversationId, cleanupMemories: true });
    evidence.mergeFixture = { records, requests: captured.slice(previous), remaining: (await invoke('memory_list', { botId: fixture })).records.length };
    await fs.writeFile(output, JSON.stringify(evidence, null, 2));
  }

  const probes = personal ? personalProbes.filter((p, i) => i < (funnelOnly ? 20 : 40) && p.id.endsWith('0')) : [
    ...seeds.map(seed => ({ ...seed, kind: 'relevant' })),
    ...unrelated.slice(0, funnelOnly ? 2 : undefined).map(([bot, query, code]) => ({ bot, query, code, kind: 'unrelated' })),
  ];
  for (const [i, probe] of probes.entries()) {
    for (const enabled of (onOnly ? [true] : i % 2 ? [true, false] : [false, true])) {
      if (prior?.rows.some(row => row.kind === probe.kind && row.bot === probe.bot && row.code === probe.code && row.enabled === enabled && row.status === 'complete')) continue;
      await setEnabled(enabled);
      const other = probe.label && seeds.find(seed => seed.label === probe.label && seed.bot !== probe.bot)?.code;
      await turn(bots[probe.bot], probe.query, { kind: probe.kind, bot: probe.bot, enabled, code: probe.code, other });
    }
  }

  await setEnabled(true);
  for (const seed of seeds.filter(item => item.label === (personal ? '离线知识库' : '灯塔'))) {
    await invoke('delete_conversation', { conversationId: seed.conversationId, cleanupMemories: true });
    const hits = await invoke('memory_search', { botId: bots[seed.bot], query: seed.query, topK: 5 });
    const deleted = evidence.sourceWrites.find(item => item.code === seed.code).sourceId;
    assert(![...hits.vector, ...hits.keyword].some(hit => hit.sourceId === deleted));
    await turn(bots[seed.bot], seed.query, { kind: 'revoked', bot: seed.bot, enabled: true, code: seed.code });
  }
  await sample('after all probes');
  await setEnabled(false);
  await sample('disabled after probes', false);
  evidence.finished = true;
} catch (error) {
  evidence.error = error.message;
  throw error;
} finally {
  evidence.extractionRequests = captured.filter(request => request.purpose === 'extract');
  await fs.writeFile(output, JSON.stringify(evidence, null, 2));
  socket?.close();
  relay.close();
}
