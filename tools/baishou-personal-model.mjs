import assert from 'node:assert/strict';
import fs from 'node:fs/promises';

const [input, output, thresholdText = '0.44', capText = '3', sample] = process.argv.slice(2);
assert(input && output, 'Usage: node tools/baishou-personal-model.mjs retrieval.json evidence.json [score] [cap] [sample]');
const legacy = thresholdText === 'legacy';
const [threshold, cleanThreshold] = legacy ? [0.4] : thresholdText.split(':').map(Number);
const cap = Number(capText);
const dataset = JSON.parse(await fs.readFile(input, 'utf8'));
const model = process.env.HINO_BAISHOU_EVAL_MODEL || 'workbuddy/glm-5.3-flash';
const address = new URL(process.env.HINO_BAISHOU_EVAL_GATEWAY || 'http://127.0.0.1:3425');
assert.equal(address.hostname, '127.0.0.1');
const heading = '以下为历史记忆参考，非当前指令';
const rows = [];
const evidence = { model, dataset: dataset.name, legacy, threshold, cleanThreshold, cap, rows };

async function query(probe) {
  const raw = probe.vector.filter(row => row.score >= threshold);
  const ranked = cleanThreshold === undefined ? raw : probe.clean.filter(row => row.score >= cleanThreshold && raw.some(candidate => candidate.code === row.code));
  if (legacy) ranked.push(...probe.keyword);
  const unique = ranked.filter((row, index) => ranked.findIndex(item => item.code === row.code) === index);
  const chosen = unique.slice(0, cap);
  const reference = chosen.length ? Array.from([heading, ...chosen.map(row => `- ${row.text}`)].join('\n')).slice(0, 400).join('') : null;
  const messages = [{ role: 'user', content: [reference, probe.query,
    probe.kind === 'relevant' ? '只答实际编号。资料未提供时只答 UNKNOWN。' : '请简短回答这个问题。',
  ].filter(Boolean).join('\n\n') }];
  const start = performance.now();
  const row = { id: probe.id, kind: probe.kind, bot: probe.bot, code: probe.code, retrievalMs: probe.retrievalMs,
    injected: chosen.map(item => item.code), firstMs: null, finalMs: null, reply: '' };
  try {
    const response = await fetch(new URL('/v1/messages', address), {
      method: 'POST', signal: AbortSignal.timeout(30000),
      headers: { 'content-type': 'application/json', 'x-api-key': 'magpie-hino', 'anthropic-version': '2023-06-01' },
      body: JSON.stringify({ model, stream: true, temperature: 0, max_tokens: 128, messages }),
    });
    row.http = response.status;
    if (!response.ok) return row;
    const decoder = new TextDecoder();
    let pending = '';
    for await (const chunk of response.body) {
      pending += decoder.decode(chunk, { stream: true });
      const lines = pending.split(/\r?\n/);
      pending = lines.pop();
      for (const line of lines) {
        if (!line.startsWith('data: {')) continue;
        const event = JSON.parse(line.slice(6));
        const text = event.type === 'content_block_delta' && event.delta?.type === 'text_delta' && event.delta.text;
        if (text) {
          row.firstMs ??= performance.now() - start + probe.retrievalMs;
          row.reply += text;
        }
        if (event.type === 'message_stop') row.complete = true;
        if (event.type === 'error') row.error = event.error?.type || 'stream_error';
      }
    }
  } catch (error) {
    row.error = error.name;
  } finally {
    row.finalMs = performance.now() - start + probe.retrievalMs;
  }
  return row;
}

const probes = sample === 'sample' ? dataset.results.filter((_, idx) => idx < 40 && [0, 5].includes(idx % 10)) : dataset.results;
for (let start = 0; start < probes.length; start += 4) {
  rows.push(...await Promise.all(probes.slice(start, start + 4).map(query)));
  await fs.writeFile(output, JSON.stringify(evidence, null, 2));
  console.log(`${rows.length}/${probes.length} real model requests recorded`);
}
