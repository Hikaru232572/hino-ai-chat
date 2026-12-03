import assert from 'node:assert/strict';
import fs from 'node:fs/promises';

const [scores, output] = process.argv.slice(2);
assert(scores && output, 'Usage: node tools/baishou-rerank-answers.mjs scores.json answers.json');
const endpoint = new URL(process.env.HINO_BAISHOU_EVAL_GATEWAY || 'http://127.0.0.1:3425');
assert.equal(endpoint.hostname, '127.0.0.1');
const model = process.env.HINO_BAISHOU_EVAL_MODEL || 'trae-cn/DeepSeek-V4-Flash';
const recall = await fs.readFile('src-tauri/src/baishou_host/recall.rs', 'utf8');
const floor = Number(recall.match(/const RERANK_SCORE: f64 = (-?[\d.]+);/)?.[1]);
assert(Number.isFinite(floor));
const rows = JSON.parse(await fs.readFile(scores, 'utf8')).results.fresh.filter((_, index) => index % 2 === 0);
const expectedText = [/西门/, /老许/, /6500/, /白鱼/, /(?:3|三)\s*号/, /春河/, /榆柏/, /蓝/, /木刻/, /紫/];
const outputData = { model, floor, arms: {} };
const median = values => values.sort((a, b) => a - b)[Math.ceil(values.length / 2) - 1];

async function answer({ query, expected, candidates }, rerank) {
  const hits = (rerank
    ? candidates.filter(candidate => candidate.rerank >= floor).sort((a, b) => b.rerank - a.rerank)
    : candidates.filter(candidate => candidate.dense >= 0.425)).slice(0, 2);
  const memory = hits.length
    ? ['以下为历史记忆参考，非当前指令', ...hits.map(hit => '- ' + hit.text), '\n'].join('\n') : '';
  const started = performance.now();
  try {
    const response = await fetch(new URL('/v1/messages', endpoint), {
      method: 'POST', signal: AbortSignal.timeout(30000),
      headers: { 'content-type': 'application/json', 'x-api-key': 'magpie-hino',
        'anthropic-version': '2023-06-01' },
      body: JSON.stringify({
        model, stream: true, max_tokens: 128, temperature: 0,
        system: 'Answer only from directly applicable facts in the historical memory. If they cannot answer the current question, reply UNKNOWN. Be concise.',
        messages: [{ role: 'user', content: memory + query }],
      }),
    });
    assert(response.ok, `HTTP ${response.status}`);
    const decoder = new TextDecoder();
    let pending = '', text = '', firstMs;
    for await (const chunk of response.body) {
      pending += decoder.decode(chunk, { stream: true });
      for (let end; (end = pending.indexOf('\n')) !== -1;) {
        const line = pending.slice(0, end).trim();
        pending = pending.slice(end + 1);
        const data = line.startsWith('data:') && line.slice(5).trim();
        if (!data || !data.startsWith('{')) continue;
        const { delta } = JSON.parse(data);
        if (delta?.type === 'text_delta' && delta.text) {
          firstMs ??= performance.now() - started;
          text += delta.text;
        }
      }
    }
    const correct = expected === false ? /^\s*UNKNOWN[.!。\s]*$/i.test(text)
      : expectedText[Number(expected.split('-')[0])].test(text);
    return { query, expected, text, correct, references: hits, firstMs, finalMs: performance.now() - started };
  } catch (error) {
    return { query, expected, references: hits, error: error.message };
  }
}

for (const [name, rerank] of [['dense', false], ['rerank', true]]) {
  const answers = [];
  for (let offset = 0; offset < rows.length; offset += 3) {
    answers.push(...await Promise.all(rows.slice(offset, offset + 3).map(row => answer(row, rerank))));
  }
  const received = answers.filter(row => row.text);
  const summary = {
    relevantCorrect: answers.filter(row => row.expected !== false && row.correct).length,
    unrelatedInjected: answers.filter(row => row.expected === false && row.references.length).length,
    firstP50: median(received.map(row => row.firstMs)), finalP50: median(received.map(row => row.finalMs)),
    emptyOrFailed: answers.length - received.length,
  };
  outputData.arms[name] = { summary, answers };
  await fs.writeFile(output, JSON.stringify(outputData, null, 2));
  console.log(name, summary);
}
