import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import { createRequire } from 'node:module';
import { examples, negatives, precisionCases, confirmationCases } from './baishou-general-corpus.mjs';
import { personalSeeds, personalProbes } from './baishou-personal-corpus.mjs';

const [modelRoot, output] = process.argv.slice(2);
assert(modelRoot && output, 'Usage: node tools/baishou-rerank-quality.mjs model-root output.json');
const runtime = path.resolve('src-tauri/resources/baishou/runtime');
const require = createRequire(path.join(runtime, 'embed-server.cjs'));
const { env, pipeline, AutoTokenizer, AutoModelForSequenceClassification } = require('@huggingface/transformers');
env.allowRemoteModels = false;
env.allowLocalModels = true;
env.useFSCache = false;
env.localModelPath = path.join(runtime, 'embed-model');
const embedder = await pipeline('feature-extraction', 'Xenova/paraphrase-multilingual-MiniLM-L12-v2');
const baselineMemory = process.memoryUsage().rss;
const calibration = JSON.parse(await fs.readFile('.local/baishou-personal/measured-facts.json', 'utf8'));
const heldOut = JSON.parse(await fs.readFile('.local/baishou-general/verified.json', 'utf8'));
function paired(cases) {
  return {
    facts: cases.flatMap(([bot, texts], group) =>
      texts.map((text, index) => ({ bot, source: `${group}-${index}`, text }))),
    probes: cases.flatMap(([bot, , related, unrelated], group) => [
      ...related.map((query, index) => ({ bot, query, expected: `${group}-${index}`, match: () => true })),
      ...unrelated.map(query => ({ bot, query, expected: false })),
    ]),
  };
}
const sets = {
  calibration: {
    facts: personalSeeds.map(({ bot, code }) => ({ bot, source: code, text: calibration[code].content })),
    probes: personalProbes.map(({ bot, code, query, kind }) =>
      ({ bot, query, expected: kind === 'relevant' && code, match: () => true })),
  },
  heldOut: {
    facts: heldOut.extracted.flatMap(({ facts }, source) => facts.map(text => ({ source, text }))),
    probes: examples.flatMap(([, ...queries], source) => queries.map(([query, ...matchers]) =>
      ({ query, expected: source, match: (text) => matchers.every(re => re.test(text)) })))
      .concat(negatives.map(query => ({ query, expected: false }))),
  },
  fresh: paired(precisionCases),
  confirmation: paired(confirmationCases),
};
const dot = (a, b) => a.reduce((sum, x, i) => sum + x * b[i], 0);
const embed = async text => (await embedder(text, { pooling: 'mean', normalize: true })).data;
for (const { facts, probes } of Object.values(sets)) {
  for (const fact of facts) fact.vector = await embed(fact.text);
  for (const probe of probes) probe.vector = await embed(probe.query);
}
let tokenizer, model;
if (modelRoot !== '-') {
  env.localModelPath = path.resolve(modelRoot);
  tokenizer = await AutoTokenizer.from_pretrained('Xenova/bge-reranker-base');
  model = await AutoModelForSequenceClassification.from_pretrained('Xenova/bge-reranker-base', { dtype: 'q8' });
}

const RESULTS = {};
for (const [name, { facts, probes }] of Object.entries(sets)) {
  const rows = [];
  for (const { bot, query, expected, match, vector } of probes) {
    const candidates = facts.filter(fact => fact.bot === bot).map(fact => ({
      source: fact.source, text: fact.text, dense: dot(fact.vector, vector),
      correct: expected === fact.source && match(fact.text),
    })).sort((a, b) => b.dense - a.dense).slice(0, 8);
    const start = performance.now();
    if (model) {
      const inputs = tokenizer(candidates.map(() => query), {
        text_pair: candidates.map(candidate => candidate.text),
        padding: true, truncation: true, max_length: 256,
      });
      const { logits } = await model(inputs);
      assert.equal(logits.data.length, candidates.length);
      candidates.forEach((candidate, i) => { candidate.rerank = logits.data[i]; });
    }
    const ms = performance.now() - start;
    rows.push({ bot, query, expected, ms, candidates });
  }
  RESULTS[name] = rows;
  console.log(`${name}: ${rows.length} real ONNX query batches`);
  await fs.writeFile(output, JSON.stringify({ baselineMemory,
    sampledProcessRss: process.memoryUsage.rss(), results: RESULTS }, null, 2));
}
await model?.dispose();
await embedder.dispose();
