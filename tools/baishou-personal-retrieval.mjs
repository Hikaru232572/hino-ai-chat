import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { once } from 'node:events';
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { randomUUID } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';
import { personalProbes, personalSeeds } from './baishou-personal-corpus.mjs';

const [output, factsFile] = process.argv.slice(2);
assert(output, 'Usage: node tools/baishou-personal-retrieval.mjs evidence.json [extracted-facts.json]');
const extracted = factsFile ? JSON.parse(await fs.readFile(factsFile, 'utf8')) : null;
const resources = path.resolve('src-tauri/resources');
const runtime = path.join(resources, 'baishou/runtime');
const support = path.join(runtime, 'support');
const node = path.join(resources, 'agent-sdk/node.exe');
const root = await fs.mkdtemp(path.join(os.tmpdir(), 'hino-personal-eval-'));
const running = [];
const embeddingToken = randomUUID();
const token = randomUUID();

async function port() {
  const server = net.createServer();
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const value = server.address().port;
  await new Promise(resolve => server.close(resolve));
  return value;
}

function launch(args, env, ready) {
  return new Promise((resolve, reject) => {
    const child = spawn(node, args, { env: { ...process.env, ...env }, stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
    running.push(child);
    const deadline = setTimeout(() => reject(Error('Timed out starting eval services')), 35000);
    createInterface({ input: child.stdout }).on('line', line => {
      const match = line.match(ready);
      if (match) { clearTimeout(deadline); resolve(Number(match[1])); }
    });
    child.stderr.resume();
    child.once('error', reject);
    child.once('exit', code => { clearTimeout(deadline); reject(Error(`Service exited ${code}`)); });
  });
}

let backend;
let embeddingPort;
async function rpc(method, params) {
  const response = await fetch(`http://127.0.0.1:${backend}/rpc`, {
    method: 'POST', headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json', connection: 'close' },
    body: JSON.stringify({ method, params }), signal: AbortSignal.timeout(20000),
  });
  const result = await response.json();
  assert(result.ok, `${method}: ${result.error}`);
  return result.result;
}

async function scoreFixture(name, bots, seeds, probes) {
  const codes = new Map();
  for (const seed of seeds) {
    const fact = extracted?.[seed.code];
    if (extracted) assert(fact?.content?.includes(seed.code), `Missing live fact ${seed.code}`);
    const content = fact?.content ?? `用户：${seed.input}\n助手：收到。`;
    const tags = fact?.tags ?? ['auto', `src:conversation:${randomUUID()}`, `src:message:${randomUUID()}`];
    const stored = await rpc('memory_store', { vaultId: bots[seed.bot], content, tags });
    codes.set(stored.id, seed.code);
  }
  const needsClean = process.env.HINO_BAISHOU_EVAL_CLEAN === '1';
  const floor = needsClean ? 0.14 : 0;
  const results = [];
  for (const probe of probes) {
    const start = performance.now();
    const search = await rpc('memory_search', { vaultId: bots[probe.bot], query: probe.query, topK: 5, minScore: floor,
      ...(needsClean ? { mode: 'vector' } : {}) });
    const simplify = rows => rows.filter(row => codes.has(row.sourceId)).map(row => ({
      code: codes.get(row.sourceId), score: row.score,
      text: row.chunkText.split('\n[标签: ')[0],
    }));
    const vector = simplify(search.vector);
    const clean = needsClean ? await cleanScores(probe.query, vector) : undefined;
    results.push({ ...probe, retrievalMs: performance.now() - start, vector, keyword: simplify(search.keyword), clean });
  }
  return { name, results };
}

async function cleanScores(query, candidates) {
  if (!candidates.length) return [];
  const response = await fetch(`http://127.0.0.1:${embeddingPort}/v1/embeddings`, {
    method: 'POST', headers: { authorization: `Bearer ${embeddingToken}`, 'content-type': 'application/json' },
    body: JSON.stringify({ input: [query, ...candidates.map(row => row.text)] }), signal: AbortSignal.timeout(25000),
  });
  assert(response.ok);
  const [queryVector, ...vectors] = (await response.json()).data.map(row => row.embedding);
  return candidates.map((row, i) => ({ ...row, score: vectors[i].reduce((sum, n, k) => sum + n * queryVector[k], 0) }))
    .sort((a, b) => b.score - a.score);
}

async function checkNativeMerge() {
  const vaultId = (await rpc('vault_create', { name: 'native-merge' })).id;
  const source = `src:conversation:${randomUUID()}`;
  const firstTags = ['auto', source, `src:message:${randomUUID()}`];
  const joinedTags = [...firstTags, `src:message:${randomUUID()}`];
  const old = await rpc('memory_store', { vaultId, tags: firstTags,
    content: '用户的星谷照片备份项目 FUSE-A7 每周日晚上八点将手机相册复制到离线硬盘，保留最近三份。' });
  const variants = [
    '用户的星谷照片备份项目 FUSE-A7 每周日晚上八点将手机相册复制到离线硬盘，原来保留最近三份，现改为保留最近五份。',
    '用户更新星谷照片备份项目 FUSE-A7：每周日晚上八点仍把手机相册复制到离线硬盘，备份保留最近五份。',
    '用户将 FUSE-A7 配置改为长期使用每周日晚上八点的星谷照片归档：离线硬盘上保存最近五次手机相册快照。',
    '用户更改星谷手机相册备份 FUSE-A7 的离线硬盘保留规则为最近五份，执行时间仍为周日晚八点。',
  ];
  const scores = [];
  for (const content of variants) {
    const result = await rpc('memory_search', { vaultId, query: `${content}\n[标签: ${joinedTags.join(',')}]`, mode: 'vector', topK: 1, minScore: 0 });
    scores.push({ content, score: result.vector[0]?.score });
  }
  const selected = scores.find(row => row.score > 0.70 && row.score <= 0.92);
  if (!selected) return { scores, measured: false };
  const model = process.env.HINO_BAISHOU_EVAL_MODEL || 'workbuddy/glm-5.3-flash';
  const address = new URL(process.env.HINO_BAISHOU_EVAL_GATEWAY || 'http://127.0.0.1:3425');
  assert.equal(address.hostname, '127.0.0.1');
  await rpc('config_set_model', { providerId: 'hino-local-dialogue', type: 'anthropic', baseUrl: new URL('/v1', address).href,
    apiKey: 'magpie-hino', models: [model], dialogue: { modelId: model } });
  const written = await rpc('memory_store', { vaultId, content: selected.content, tags: joinedTags });
  const { records } = await rpc('memory_list', { vaultId });
  const duplicateVault = (await rpc('vault_create', { name: 'native-duplicate' })).id;
  const repeat = { vaultId: duplicateVault, content: '用户将桂雨相册的离线归档计划编号定为 GG-A72。', tags: firstTags };
  await rpc('memory_store', repeat);
  const duplicate = await rpc('memory_store', repeat);
  return { model, selected, scores, measured: true, written, duplicate, oldRemoved: !records.some(record => record.id === old.id), records };
}

try {
  const embed = await launch([path.join(support, 'embed-guard.cjs'), path.join(runtime, 'embed-server.cjs'), String(await port())],
    { HINO_EMBED_TOKEN: embeddingToken }, /listening on http:\/\/127\.0\.0\.1:(\d+)/);
  embeddingPort = embed;
  const warm = await fetch(`http://127.0.0.1:${embed}/v1/embeddings`, {
    method: 'POST', headers: { authorization: `Bearer ${embeddingToken}`, 'content-type': 'application/json' },
    body: JSON.stringify({ input: '本地真实嵌入预热' }), signal: AbortSignal.timeout(35000),
  });
  assert.equal((await warm.json()).data[0].embedding.length, 384);
  backend = await launch(['--require', path.join(support, 'backend-preload.cjs'), path.join(runtime, 'dist/index.cjs'), '--data-root', root, '--port', '0'],
    { BMB_TOKEN: token, BMB_NO_STDIN_EXIT: '', BMB_CLEAR_STALE_LOCK: '', BACKEND_HEARTBEAT_TIMEOUT_MS: '' }, /^BACKEND_READY port=(\d+)/);
  await rpc('config_set_model', { providerId: 'local-embed', type: 'openai', baseUrl: `http://127.0.0.1:${embed}/v1`, apiKey: embeddingToken,
    models: ['local-multilingual-e5-small'], embedding: { modelId: 'local-multilingual-e5-small' }, dialogue: { modelId: 'off' } });
  const bots = {};
  for (const bot of ['A', 'B']) bots[bot] = (await rpc('vault_create', { name: bot })).id;
  const result = process.env.HINO_BAISHOU_EVAL_NATIVE_MERGE === '1'
    ? await checkNativeMerge()
    : await scoreFixture(factsFile ? 'facts' : 'summaries', bots, personalSeeds, personalProbes);
  await fs.writeFile(output, JSON.stringify({ ...result, root }, null, 2));
} finally {
  const app = running[1];
  if (app?.exitCode === null) {
    app.stdin.end();
    await Promise.race([once(app, 'exit'), delay(5000)]);
    if (app.exitCode === null) app.kill();
  }
  if (running[0]?.exitCode === null) running[0].kill();
}
