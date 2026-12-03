import fs from 'node:fs/promises';
import path from 'node:path';
import { createRequire } from 'node:module';
import { examples } from './baishou-general-corpus.mjs';

const [weights, output, threads = '0', extracted] = process.argv.slice(2);
if (!weights || !output) {
  throw Error('Usage: node tools/baishou-ultra-quality.mjs model-directory output.json [intra-op threads] [live facts.json]');
}
const runtime = path.resolve('src-tauri/resources/baishou/runtime');
const { env, pipeline, AutoTokenizer, AutoModelForSequenceClassification } =
  createRequire(path.join(runtime, 'embed-server.cjs'))('@huggingface/transformers');
env.allowRemoteModels = false;
env.useFSCache = false;
env.localModelPath = path.join(runtime, 'embed-model');
const dir = path.resolve(weights).replaceAll('\\', '/');
const tokenizer = await AutoTokenizer.from_pretrained(dir, { local_files_only: true });
const ranker = await AutoModelForSequenceClassification.from_pretrained(dir, {
  local_files_only: true, dtype: 'q8',
  session_options: Number(threads) > 0 ? { intraOpNumThreads: Number(threads), interOpNumThreads: 1 } : {},
});
const baseline = JSON.parse(await fs.readFile('.local/baishou-precision/final-bge.json', 'utf8'));
const tasks = [
  ['用户的海星影印仪通过右侧按钮长按六秒进入校准。', '海星影印仪怎么校准？', '海星影印仪怎么拆后盖？'],
  ['薄荷棚浇灌的个人流程是先关闭黄阀，再用蓝泵出水。', '薄荷棚怎样开始浇灌？', '普通温室一般怎么消毒？'],
  ['用户给出版项目交付时先把封面转灰度，再提交 PDF。', '出版项目的稿件该如何提交？', 'PDF 文件太大怎么压缩？'],
  ['用户将晚间书单备份到紫色 U 盘，拔掉前要点安全弹出。', '我之前是怎么备份晚间书单的？', '紫色 U 盘坏了怎么维修？'],
  ['用户家的烤箱烤面包先在 180 度预热十分钟。', '我家的烤箱怎样预热来烤面包？', '烤箱一般怎么去油？'],
  ['用户在灰松工地交接钥匙的手续是签两份表后交给小罗。', '灰松工地怎样交接钥匙？', '黄铜钥匙怎么配？'],
  ['用户上周换到铁塔车行修单车，习惯周六上午过去。', '我什么时候去修单车？', '铁塔车行修车大概多少钱？'],
  ['用户每月用铜盒存一份影片素材副本。', 'Where do I keep a copy of the video material?', 'How do I restore a damaged video file?'],
  ['用户给橙花机器人复位时先断开电源，再按住绿色开关。', '橙花机器人怎么复位？', 'How do I replace the robot battery?'],
  ['用户之前是在西林工作室学木雕，费用按季结算。', '我过去在哪学木雕？', '我当时每季度交了多少钱？'],
  ['用户给玻璃温室换水时使用淡灰色接水桶。', '换水用的是哪个桶？', '淡灰色接水桶是哪个牌子的？'],
  ['用户的新眼镜放在深蓝色拉链袋里，旧眼镜已经送人。', '我把新眼镜放哪里？', '新眼镜的度数是多少？'],
];
const unseenProcedures = [
  ['用户睡前给黑釉花盆浇半杯水，沿着盆边慢慢倒。', '黑釉花盆的花要怎么浇？', '黑釉花盆怎么修复磕口？'],
  ['用户用盐水浸泡核桃两小时后才剥皮。', '核桃怎样处理才好剥皮？', '核桃过敏了一般怎么处理？'],
  ['豆青投影仪的儿童模式由遥控器上的星形键切换。', '儿童模式如何切换？', '豆青投影仪的镜片如何换新的？'],
  ['用户每次先在黄铜砝码上垫一小张纸，再给酵母称重。', '怎样称酵母？', '黄铜砝码发黑怎么清理？'],
  ['用户报销鹭湾实验室的交通押金时，要上传付款截图和收据。', '鹭湾实验室的交通押金怎么报销？', '有哪些网页能查鹭湾实验室？'],
  ['给银盖保温瓶除水垢时，用户用一小勺柠檬酸加热水泡十五分钟。', '银盖保温瓶里面结垢了怎么清理？', '银盖保温瓶怎么换密封圈？'],
  ['用户每月用薄荷色 U 盾登陆工作室的旧工单库，口令由管理员保管。', '如何登录旧工单库？', '忘了 U 盾的口令如何解锁？'],
  ['夜跑要回传位置时，用户点开手表的紧急联系人，再选安安。', '夜跑时怎么把位置发出去？', '夜跑怎样选配速？'],
  ['用户调办公室的冷萃外带量时，采用一份浓缩液兑三份水。', '冷萃外带怎么兑？', '办公室没制冰机怎么做冰块？'],
  ['For the birch transit card reader, tap twice and hold the second tap until the green light shines.', 'How do I use the birch transit card reader?', 'How do I get a refund for a transit fare?'],
  ['On the current Pelican notebook, screenshots are archived by pressing F9 from the album window.', 'How to archive a screenshot on the Pelican notebook?', 'How do I remove a screenshot permanently?'],
  ['用户搬家时用桌面小票扫描器拍照，扫完点上方箭头上传电子回执。', '小票扫完了怎么上传？', '小票扫描器怎么换电池？'],
];
if (!Number(threads)) {
  const encoder = await pipeline('feature-extraction', 'Xenova/paraphrase-multilingual-MiniLM-L12-v2');
  const embed = async text => (await encoder(text, { pooling: 'mean', normalize: true })).data;
  const dot = (a, b) => a.reduce((sum, value, index) => sum + value * b[index], 0);
  for (const [set, cases] of Object.entries({ procedural: tasks, unseenProcedures })) {
    const facts = [];
    for (const [source, [text]] of cases.entries()) facts.push({ source, text, embedding: await embed(text) });
    baseline.results[set] = [];
    for (const [source, [, yes, no]] of cases.entries()) for (const [query, expected] of [[yes, source], [no, false]]) {
      const vector = await embed(query);
      const candidates = facts.filter(f => f.source % 2 === source % 2).map(f => ({
        source: f.source, text: f.text, correct: f.source === expected,
        dense: dot(vector, f.embedding),
      })).sort((a, b) => b.dense - a.dense).slice(0, 8);
      baseline.results[set].push({ query, expected, candidates });
    }
  }
  if (extracted) {
    const slots = JSON.parse(await fs.readFile(extracted, 'utf8')).slice(0, examples.length);
    const facts = [];
    for (const [source, texts] of slots.entries()) {
      for (const text of texts ?? []) facts.push({ source, text, embedding: await embed(text) });
    }
    const matchers = new Map(examples.flatMap(([, ...probes]) => probes.map(([query, ...patterns]) => [query, patterns])));
    baseline.results.heldOutRefreshed = [];
    for (const { query, expected } of baseline.results.heldOut) {
      const vector = await embed(query);
      const candidates = facts.map(({ source, text, embedding }) => ({
        source, text, correct: source === expected && matchers.get(query).every(pattern => pattern.test(text)),
        dense: dot(vector, embedding),
      })).sort((a, b) => b.dense - a.dense).slice(0, 8);
      baseline.results.heldOutRefreshed.push({ query, expected, candidates });
    }
  }
  await encoder.dispose();
}

const batches = [];
function encode(query, documents) {
  return tokenizer(documents.map(() => query), {
    text_pair: documents, padding: true, truncation: true, max_length: 256,
  });
}
async function scores(query, documents) {
  return Array.from((await ranker(encode(query, documents))).logits.data);
}
for (const rows of Object.values(baseline.results)) for (const row of rows) {
  const docs = row.candidates.map(f => f.text);
  if (Number(threads)) {
    batches.push([encode(row.query, docs), row.candidates]);
    continue;
  }
  const variants = [
    row.query,
    `根据之前的记录，${row.query}`,
    `这是用户提出的问题，选择能够直接作答的事实：${row.query}`,
    row.query.replace(/我(?!们|国)/gu, '用户'),
  ];
  for (const [i, query] of variants.entries()) {
    const result = await scores(query, docs);
    result.forEach((score, j) => {
      row.candidates[j].scores ??= [];
      row.candidates[j].scores[i] = score;
    });
  }
}
if (Number(threads)) {
  await ranker(batches[0][0]);
  const measures = [];
  let maxDrift = 0;
  for (const [batch, expected] of batches) {
    const start = performance.now();
    const { logits } = await ranker(batch);
    measures.push(performance.now() - start);
    logits.data.forEach((value, i) => { maxDrift = Math.max(maxDrift, Math.abs(value - expected[i].rerank)); });
  }
  measures.sort((a, b) => a - b);
  const result = { threads: Number(threads), batches: measures.length, maxDrift,
    p50: measures[Math.ceil(measures.length * 0.50) - 1],
    p95: measures[Math.ceil(measures.length * 0.95) - 1], rss: process.memoryUsage.rss() };
  console.log(result);
  await fs.writeFile(output, JSON.stringify(result, null, 2));
} else {
  const oldFloor = -0.4;
  const tunedFloor = query =>
    /(?:怎么|怎样|如何|how (?:can|do|to))/i.test(query) && !/(?:我|my |our )/i.test(query) ? 3.5 : oldFloor;
  for (const [group, rows] of Object.entries(baseline.results)) {
    for (const row of rows) {
      const ranked = [...row.candidates].sort((a, b) => b.scores[0] - a.scores[0]);
      row.before = ranked.filter(item => item.scores[0] >= oldFloor).slice(0, 2);
      row.after = ranked.filter(item => item.scores[0] >= tunedFloor(row.query)).slice(0, 2);
    }
    const relevant = rows.filter(row => row.expected !== false);
    const unrelated = rows.filter(row => row.expected === false);
    const summarize = arm => ({
      hits: relevant.filter(row => row[arm].some(item => item.correct)).length,
      relevantWithWrongReference: relevant.filter(row => row[arm].some(item => !item.correct)).length,
      relevant: relevant.length,
      falseInjections: unrelated.filter(row => row[arm].length).length,
      unrelated: unrelated.length,
    });
    console.log(group, { before: summarize('before'), after: summarize('after') });
  }
  await fs.writeFile(output, JSON.stringify(baseline, null, 2));
}
await ranker.dispose();
