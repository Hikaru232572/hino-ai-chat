import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import { randomUUID } from 'node:crypto';
import { personalSeeds } from './baishou-personal-corpus.mjs';

const [output, localEvidence] = process.argv.slice(2);
assert(output, 'Usage: node tools/baishou-personal-facts.mjs output.json [local Hino evidence.json]');
const local = localEvidence ? JSON.parse(await fs.readFile(localEvidence, 'utf8')).sourceWrites : [];
const file = await fs.readFile('src-tauri/src/baishou_host/extraction.rs', 'utf8');
const prompt = file.match(/const PROMPT: &str = "([\s\S]*?)";/)?.[1].replace(/\\\r?\n\s*/g, '');
assert(prompt, 'Missing production extraction prompt');
const model = process.env.HINO_BAISHOU_EVAL_MODEL || 'workbuddy/glm-5.3-flash';
const address = new URL(process.env.HINO_BAISHOU_EVAL_GATEWAY || 'http://127.0.0.1:3425');
assert.equal(address.hostname, '127.0.0.1');

async function message(content, options) {
  const response = await fetch(new URL('/v1/messages', address), {
    method: 'POST', signal: AbortSignal.timeout(30000),
    headers: { 'content-type': 'application/json', 'x-api-key': 'magpie-hino', 'anthropic-version': '2023-06-01' },
    body: JSON.stringify({ model, temperature: 0, ...options, messages: [{ role: 'user', content }] }),
  });
  assert(response.ok, `Magpie returned ${response.status}`);
  const result = await response.json();
  return result.content.filter(block => block.type === 'text').map(block => block.text).join('');
}

async function seedFact(seed) {
  const written = local.find(row => row.code === seed.code && row.tags?.some(tag => tag.startsWith('src:fact:')));
  if (written) return { ...written, observedOn: 'Hino auto write' };
  const reply = await message(seed.input, { max_tokens: 64 });
  const raw = await message(JSON.stringify({ user: seed.input, assistant: reply }), { system: prompt, max_tokens: 450 });
  const facts = JSON.parse(raw.trim().replace(/^```(?:json)?\s*|\s*```$/g, ''));
  const index = facts.findIndex(fact => typeof fact === 'string' && fact.includes(seed.code) && Array.from(fact).length <= 180);
  assert(index >= 0 && index < 3, `Extractor missed ${seed.code}`);
  const messageId = randomUUID();
  return { content: facts[index].trim(), tags: ['auto', `src:conversation:${randomUUID()}`, `src:message:${messageId}`, `src:fact:${messageId}:${index}`],
    observedOn: 'real Magpie, production extraction prompt in evaluation harness' };
}

const result = {};
for (let start = 0; start < personalSeeds.length; start += 4) {
  const group = personalSeeds.slice(start, start + 4);
  const rows = await Promise.all(group.map(seed => seedFact(seed).catch(() => seedFact(seed))));
  for (const [i, row] of rows.entries()) result[group[i].code] = row;
  await fs.writeFile(output, JSON.stringify(result, null, 2));
  console.log(`${Object.keys(result).length}/${personalSeeds.length} real facts recorded`);
}
