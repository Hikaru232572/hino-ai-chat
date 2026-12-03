import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { once } from 'node:events';
import { createInterface } from 'node:readline';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs/promises';
import { setTimeout as delay } from 'node:timers/promises';

const model = process.argv[2];
assert(model, 'Usage: node tools/test-baishou-reranker.mjs <local model directory>');
const token = 'isolated-test-token';
const guard = path.resolve('src-tauri/baishou-runtime/support/embed-guard.cjs');
const auth = { authorization: `Bearer ${token}`, 'content-type': 'application/json' };

async function withGuard(script, test) {
  const listener = createServer().listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const { port } = listener.address();
  await new Promise(resolve => listener.close(resolve));
  const child = spawn(process.execPath, [
    script, path.resolve('src-tauri/resources/baishou/runtime/embed-server.cjs'), String(port),
  ], { env: { ...process.env, HINO_EMBED_TOKEN: token, HINO_RERANK_MODEL_DIR: path.resolve(model) },
    stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true });
  const lines = createInterface({ input: child.stdout });
  const exit = once(child, 'exit');
  const base = `http://127.0.0.1:${port}`;
  const post = (route, json, headers = auth, signal = AbortSignal.timeout(20000)) => fetch(base + route, {
    method: 'POST', headers, signal, body: JSON.stringify(json),
  });
  try {
    const ready = await Promise.race([
      exit.then(() => false),
      (async () => {
        for await (const line of lines) if (line.includes('listening on http://127.0.0.1')) return true;
        return false;
      })(),
    ]);
    assert(ready, 'isolated Node server did not start');
    await test(post);
  } finally {
    child.kill();
    await exit;
  }
}

await withGuard(guard, async post => {
  const travel = '用户的交通票据收在黑色袋子里。';
  const query = '交通票据怎样报销？';
  assert.equal((await post('/v1/rerank', { query, documents: [travel] }, {})).status, 401);

  const filtered = await post('/v1/rerank', { query, documents: [travel] });
  assert.equal(filtered.status, 200, 'the authenticated rerank route must be available');
  assert((await filtered.json()).scores[0] < 0);

  const hits = await post('/v1/rerank', {
    query: '我出行的票据放哪里？', documents: ['用户的猫只吃白鱼配方猫粮。', travel],
  });
  assert.equal(hits.status, 200);
  const { scores } = await hits.json();
  assert.equal(scores.length, 2);
  assert(scores[1] >= 0 && scores[1] > scores[0], JSON.stringify(scores));
  assert.equal((await post('/v1/rerank', { query, documents: Array(9).fill(travel) })).status, 400);
  assert.equal((await post('/v1/rerank', { query, documents: [''] })).status, 400);

  const embed = await post('/v1/embeddings', { input: 'the embedding service is still available' });
  assert.equal(embed.status, 200);
  assert.equal((await embed.json()).data[0].embedding.length, 384);
  console.log('Real ONNX rerank, authentication, limits and embeddings passed.');
});

const optional = await fs.mkdtemp(path.join(os.tmpdir(), 'hino-rerank-test-'));
const isolatedGuard = path.join(optional, 'embed-guard.cjs');
const isolatedModule = path.join(optional, 'rerank.cjs');
const entered = path.join(optional, 'entered');
const request = { query: 'A question', documents: ['An answer'] };
try {
  await fs.copyFile(guard, isolatedGuard);
  await withGuard(isolatedGuard, async post => {
    assert.equal((await post('/v1/rerank', request)).status, 404);
    assert.equal((await post('/v1/embeddings', { input: 'optional module absent' })).status, 200);
  });
  await fs.writeFile(isolatedModule,
    `module.exports = () => { let pending; return {
       score() { require('node:fs').writeFileSync(${JSON.stringify(entered)}, '');
         return new Promise((_, reject) => { pending = reject }) },
       stop() { pending(new Error('stopped')) }
     } }`);
  await withGuard(isolatedGuard, async post => {
    const cancel = new AbortController();
    const warmup = post('/v1/rerank', request, auth, cancel.signal).catch(error => error.name);
    for (let i = 0; i < 40; i++) {
      if (await fs.stat(entered).then(() => true, () => false)) break;
      await delay(25);
    }
    assert((await fs.stat(entered)).isFile(), 'the stalled warmup was dispatched');
    cancel.abort();
    assert.equal(await warmup, 'AbortError');
    await delay(100);
    assert.equal((await post('/v1/rerank', request)).status, 404);
    const supported = await Promise.all(['first', 'second'].map(input => post('/v1/embeddings', { input })));
    assert(supported.every(response => response.status === 200));
  });
  console.log('Missing-reranker fallback and abandoned warmup passed.');
} finally {
  for (const file of [entered, isolatedModule, isolatedGuard]) {
    await fs.unlink(file).catch(error => { if (error.code !== 'ENOENT') throw error; });
  }
  await fs.rmdir(optional);
}
