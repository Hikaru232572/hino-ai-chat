import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import { createRequire } from 'node:module';
import { performance } from 'node:perf_hooks';
import { examples, temporary, negatives } from './baishou-general-corpus.mjs';

const [promptFile, filename, previous] = process.argv.slice(2);
assert(promptFile && filename, 'Usage: node tools/baishou-general-quality.mjs extraction.rs results.json [baseline.json]');
const model = process.env.HINO_BAISHOU_EVAL_MODEL || 'trae-cn/DeepSeek-V4-Flash';
const base = new URL(process.env.HINO_BAISHOU_EVAL_GATEWAY || 'http://127.0.0.1:3425');
assert.equal(base.hostname, '127.0.0.1');
const extraction = await fs.readFile(promptFile, 'utf8');
const acceptsWrappedFacts = extraction.includes('struct WrappedFact');
const prompt = extraction.match(/const PROMPT: &str = "([\s\S]*?)";/)?.[1]
  .replace(/\\\r?\n\s*/g, '');
assert(prompt, 'Production extraction prompt missing');

async function api(content, options) {
  const res = await fetch(new URL('/v1/messages', base), {
    method: 'POST', signal: AbortSignal.timeout(24000),
    headers: { 'content-type': 'application/json', 'x-api-key': 'magpie-hino', 'anthropic-version': '2023-06-01' },
    body: JSON.stringify({ model, temperature: 0, ...options, messages: [{ role: 'user', content }] }),
  });
  assert(res.ok, `Gateway HTTP ${res.status}`);
  const body = await res.json();
  const text = body.content.filter(part => part.type === 'text').map(part => part.text).join('');
  assert(text, 'Gateway returned no text');
  return text;
}

async function extract(user, assistant) {
  let raw;
  try {
    raw = await api(JSON.stringify({ user, assistant }), { system: prompt, max_tokens: 450 });
    const result = JSON.parse(raw.trim().replace(/^```(?:json)?\s*|\s*```$/g, ''));
    assert(Array.isArray(result), 'Invalid facts');
    const facts = result.map(item => (acceptsWrappedFacts && item && typeof item === 'object' &&
      Object.keys(item).length === 1) ? (item.fact ?? item.user) : item);
    assert(facts.every(fact => typeof fact === 'string'), 'Invalid fact entry');
    return { facts: [...new Set(facts.map(f => f.trim().replace(/\s+/g, ' ')).filter(f =>
      f && [...f].length <= 180 && !f.includes('src:') && !f.includes('[标签:')))].slice(0, 3) };
  } catch (error) {
    return { facts: [], error: error.message, raw };
  }
}

async function series(items, run) {
  const results = [];
  for (let i = 0; i < items.length; i += 3) results.push(...await Promise.all(items.slice(i, i + 3).map(run)));
  return results;
}

const extracted = await series(examples, ([text]) => extract(text, '收到。'));
const temporaryFacts = await series(temporary, ([user, assistant]) => extract(user, assistant));
const runtime = path.resolve('src-tauri/resources/baishou/runtime');
const require = createRequire(path.join(runtime, 'embed-server.cjs'));
const { env, pipeline } = require('@huggingface/transformers');
env.allowRemoteModels = false;
env.localModelPath = path.join(runtime, 'embed-model');
env.useFSCache = false;
const encoder = await pipeline('feature-extraction', 'Xenova/paraphrase-multilingual-MiniLM-L12-v2');
const embed = async text => (await encoder(text, { pooling: 'mean', normalize: true })).data;
const probes = examples.flatMap(([, ...queries], example) => queries.map(([query, ...matchers]) =>
  ({ query, example, matchers }))).concat(negatives.map(query => ({ query })));
const dot = (a, b) => a.reduce((sum, x, i) => sum + x * b[i], 0);
const match = (probe, text) => probe.matchers?.every(pattern => pattern.test(text)) ?? false;
async function evaluate(source, cleanCandidates) {
  const records = [];
  for (const [example, { facts }] of source.entries()) {
    const conv = `bfab5462-2bc2-43e1-abb3-${String(example + 701).padStart(12, '0')}`;
    const msg = `8ca58a41-990d-4187-ad92-${String(example + 802).padStart(12, '0')}`;
    for (const [index, fact] of facts.entries()) {
      const suffix = `\n[标签: auto,src:conversation:${conv},src:message:${msg},src:fact:${msg}:${index}]`;
      records.push({ example, fact, body: await embed(fact), tagged: await embed(fact + suffix) });
    }
  }
  const result = [];
  for (const probe of probes) {
    const start = performance.now();
    const query = await embed(probe.query);
    const scored = records.map(({ example, fact, body, tagged }) =>
      ({ example, fact, body: dot(query, body), tagged: dot(query, tagged) }));
    const candidates = cleanCandidates ? scored : scored.filter(item => item.tagged >= 0.14)
      .sort((a, b) => b.tagged - a.tagged).slice(0, 5);
    const references = candidates.filter(row => row.body >= 0.425).sort((a, b) => b.body - a.body).slice(0, 2);
    result.push({ query: probe.query, expected: probe.example, searchMs: performance.now() - start, references,
      hit: references.some(row => row.example === probe.example && match(probe, row.fact)) });
  }
  return result;
}
const source = previous ? JSON.parse(await fs.readFile(previous, 'utf8')).extracted : extracted;
const runs = { original: await evaluate(source, false), clean: await evaluate(extracted, true) };
await encoder.dispose();
const found = rows => rows.filter(row => row.expected !== undefined && row.hit).length;
const noise = rows => rows.filter(row => row.expected === undefined && row.references.length).length;
const slots = rows => probes.filter(p => p.example !== undefined && rows[p.example].facts.some(fact => match(p, fact))).length;
const report = { model, extracted, temporaryFacts, runs, summary: { baselineSlots: slots(source), extractedSlots: slots(extracted),
  positiveTotal: examples.length * 2, negativeTotal: negatives.length, beforeHits: found(runs.original),
  beforeNoise: noise(runs.original), afterHits: found(runs.clean), afterNoise: noise(runs.clean),
  extractionErrors: [...extracted, ...temporaryFacts].filter(row => row.error).length } };
await fs.writeFile(filename, JSON.stringify(report, null, 2));
console.log(JSON.stringify(report.summary));
