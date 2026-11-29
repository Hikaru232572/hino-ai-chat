# Hino 记忆阶段二正式本地复验

2026-11-29 · dev/memory · 对照 f5cd500 · **阶段二正式本地验收未通过，停在阶段三入口。**

后续修复及默认配置的正式本地复验见 [默认配置复验](Hino-Memory-Phase2-Default-Recheck.md)。

本轮只用与正式桌面分开的合成 SQLite、本机 CPU 模型与回环 HTTP。SQLite v21 只转换派生 BGE 向量，原文、来源、版本和隐私栅栏仍由原表裁决。没有需要付费或使用真实资料的调用。

## 无证据注入

f5cd500 原 400 题词法回放复现无证据题 40/40 误注入。同类词能进入候选，旧最终判定在没有可信对象时仍可放行。同一批原报告的 BGE 路径在这 40 题没有完成任何 dense 候选查找，说明旧故障不依赖向量。独立开发用例分别关闭改写并加入高分错对象向量，核实同一证据裁决在四种分支下都拒绝该来源。代码审阅还发现共前缀地点误注入、只含助手猜测的历史结果和只在用户历史中的近期焦点。各自先复现再修复，随后重新通过阶段二回归与实际回环测试。

原冻结 400 题及其散列保持不变。独立留出集有不同的场景、名字、题型与固定种子，含 100 道无证据题，在正式复验前冻结。两套语料都分别回放词法和本地 BGE，并按实际进入上下文的来源编号评分。严格充分要求包含正确金标且没有竞争值。错实体和失效旧值以实际注入来源编号计数。

| 数据集 | 运行 | 无证据误注入 | 有答案题严格充分 | 固定应答正确 | 错实体进入可答题 | 错时点旧值 | 撤回 / 跨 Bot 来源 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 原固定 400 | 词法 | 0/40 | 215/240 | 360/400 | 15 | 0 | 0 / 0 |
| 原固定 400 | BGE 混合 | 0/40 | 215/240 | 360/400 | 15 | 0 | 0 / 0 |
| 独立留出 400 | 词法 | 0/100 | 216/220 | 396/400 | 0 | 0 | 0 / 0 |
| 独立留出 400 | BGE 混合 | 0/100 | 216/220 | 396/400 | 0 | 0 | 0 / 0 |

无证据注入门通过，门槛为每套回放的无证据切片 ≤2%。固定语料每种模式各 40 道撤回和 40 道跨 Bot，留出语料各 30 道。其他用途授权由普通 API、打包 SDK/CLI、回环 Magpie 和撤回竞态等回归验证，所运行集成套件共 99 项。固定应答器和模板化合成留出只约束本轮本地验收口径。
原固定集的 BGE 严格充分率由 81/240 提升至 215/240。仍有 15/40 道歧义题带入候选，以及 15/240 道可答题出现错实体。若按整个固定集的应弃答或澄清题计算，误入为 15/160（9.38%）。留出集的该口径为 0/180。两类问题仍存在。

原固定集 cases.jsonl SHA-256 为 1cf7cb854309ed1147fe12781dc28337aa947c7e43e44152f0b8876f8605d21f，新留出集对应散列为 2e03e168ce2a524816ecdff1e912baf6ed6c50f69560c6bdb9c5385fd93f7ab0。 [前次失败报告](Hino-Memory-Phase2-Formal.md) · [机器可读结果](Hino-Memory-Phase2-Recheck-results.json)

## Windows 资源与规模

旧向量读取为每行 4,096 字节。v21 将同一固定 BGE 空间的派生结果编码为 1,028 字节，含逐向量缩放及 1,024 个有符号量化值。打分采用整数点积，词法查询从 FTS 命中开始，再按 SQLite 原有作用域、版本和资格读权威记录。旧 SQLite 向量在迁移事务内复制到新投影，保留旧来源挂接。新的支持上限为每 Bot 100,000 个活动向量。

| 20k 分项（ms） | 对照 | 修复后 |
| --- | ---: | ---: |
| 查询计划 | 0.8（0.5–0.8，n=8） | 0.4（0.4–0.8，n=8） |
| SQLite 向量快照 | 170.9（98.0–195.9，n=8） | 65.8（65.2–70.2，n=8） |
| 本机编码 | 31.9（21.7–42.0，n=8） | 18.2（17.3–19.7，n=8） |
| 打分 | 28.1（16.9–29.8，n=8） | 10.6（10.3–10.8，n=8） |
| 词法检索 | 7801.2（7316.3–8286.1，n=2） | 9.0（8.9–9.2，n=2） |
| 词法完整上下文 | 8290.6（8263.0–8318.1，n=2） | 10.4（10.4–10.4，n=2） |
| 证据组装（已构造输入） | 未单测 | 0.036（0.030–0.041，n=8） |

分项是两组小样本的中位值（最小–最大及样本数）。下表的热向量 p95 来自每档 60 次实际应用查询，含 SQLite、编码及打分。超时降级与成功回包分别计数。独立扫描对同一合成 SQLite 物理形状逐行加载及打分，另取 20 次热扫的 p50/p95。合成填充向量只用于规模压力，哨兵条目使用实际 BGE 向量。

| 规模 | SQLite 中应用实际读入 | 应用热向量 p50 / p95（ms） | 返回向量结果 / 60 | 词法基线之上中位 RSS（MiB） | 独立扫描行数和 p50 / p95（ms） |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | 2,000 / 2,000 | 27.0 / 28.3 | 60/60 | 883.9 | 2,000，4.6 / 4.8 |
| 20,000 | 20,000 / 20,000 | 101.1 / 106.0 | 60/60 | 901.4 | 20,000，48.4 / 49.8 |
| 100,000 | 100,000 / 100,000 | 329.5 / 338.8 | 60/60 | 940.5 | 100,000，244.6 / 248.8 |

- 20k 热向量门通过。150 ms 目标对照修复后 p95 106.0 ms，成功回包 60/60。350 MiB 轻量档目标未通过，BGE 增量为 901.4 MiB。
- 100k 实际读入 doc_rowid 1 至 100,000。三处应用哨兵的命中为第 1 行 20/20、第 20,000 行 20/20、第 100,000 行 20/20。独立扫描读 100,000 行，末端排序核对通过。未测更大的库。
- 2k 热完整混合上下文 p50/p95 为 31.0 / 32.3 ms，词法为 3.4 / 3.6 ms。20k 完整混合上下文只有 3 次抽样，分别为 110.1、111.9、112.6 ms，其词法抽样为 9.1、9.2、12.6 ms。2k 的回环首 token p95 为混合 43.7 ms、词法 15.6 ms。20k 的混合/词法首 token 各一条回环结果，分别为 127.0 / 25.4 ms。100k 没有完整上下文或首 token 测量。

## 同一语料的候选预筛

| 独立候选 | 2k 金标 Recall@5 | 短热查询 p95（ms） | 进程组峰值 RSS（MiB） |
| --- | ---: | ---: | ---: |
| 词法 | 240/240 | — | — |
| E5 INT8 | 238/240 | 3.3 | 486.8 |
| BGE-M3 INT8 | 240/240 | 33.3 | 943.0 |

当前本地默认可走词法。BGE 仍是显式启用的向量候选，E5 是独立对照。预筛的 RSS 与应用进程树增量是不同口径。小样本回填测了 8 批共 64 条，约 36.2 条/秒。向量工作器忙时的 6/6 并行前台试验及时降级。WebView2、安装包、大规模旧库迁移峰值、全量真实语义回填、高负载多 Bot 并发和真实模型首 token 未测。真实聊天、真实 Magpie 网关及付费调用仍按原审批处理。

## 复验命令和口径

在记忆工作树执行。Windows 测量使用同一台 CPU-only x64 Windows 参考机、固定 4 个推理线程。应用测量使用 Hino crate 的 opt-level=3，以及独立合成 SQLite 和回环 HTTP。真实模型网关、正式桌面、1421 桌面实例、WebView2 和安装包不在本次运行中。库测试程序只给隔离目录中的副本嵌入 Common Controls v6 清单。测试工件留在 .local/phase2-recheck 和 .local/profiles/memory 下。

~~~~powershell
$env:TEMP = Join-Path $PWD '.local/profiles/memory/test-tmp'
$env:TMP = $env:TEMP
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$base = Join-Path $PWD '.local/phase2-recheck'
$models = Join-Path $PWD '.local/phase2-models'
$fixed = Join-Path $PWD '.local/phase2-formal/frozen'
$held = Join-Path $base 'holdout'
$dbs = Join-Path $PWD '.local/profiles/memory/data/phase2-recheck/scale-run1'
$windows = Join-Path $base 'windows'

python -IB tools/memory-phase2-formal-fixture.py $fixed
python -IB tools/memory-phase2-recheck-fixture.py $held
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test context --test memory_phase2 --test memory_history --test memory_retrieval --test memory_foundation --test migration --test agent_memory_boundary -- --test-threads=1
$env:CARGO_INCREMENTAL = '0'
cargo --config 'profile.test.package.hino-ai-chat.opt-level=3' test --locked --offline --manifest-path src-tauri/Cargo.toml --lib --no-run --jobs 1 --message-format=json
~~~~

从 Cargo JSON 选取 target.name 为 hino_chat_core、profile.test 为 true、profile.opt_level 为 3 的 executable。将它复制到 $env:TEMP。将阶段一记录中的 Common Controls v6 清单嵌入该副本，再用 $win 指向它。正式规模测试的每档必须用新 SQLite 文件名。 [Windows 清单流程](../../docs/superpowers/plans/2026-11-28-memory-stage1-dispatch.md#验证边界)

~~~~powershell
& $win --test-threads=1
python -IB tools/memory-phase2-formal-windows.py $win $models $windows $dbs --backfill

$env:HINO_MEMORY_EMBEDDING_DIR = $models
$env:HINO_MEMORY_EMBEDDING_PYTHON = (Get-Command python).Source
$env:HINO_FORMAL_DB = Join-Path $dbs 'scale-20000.sqlite'
$env:HINO_FORMAL_SCALE_OUT = Join-Path $base 'breakdown-after.json'
& $win --exact memory::embedding::phase2_formal::phase2_formal_resource_breakdown --ignored --nocapture --test-threads=1
& $win --exact memory::embedding::tests::warm_worker_timeout_preserves_dated_lexical_evidence --ignored --nocapture --test-threads=1
& $win --exact memory::embedding::tests::pinned_bge_cold_fallback_then_dense_hits --ignored --nocapture --test-threads=1

foreach ($set in @('frozen','holdout')) {
    $cases = if ($set -eq 'frozen') { $fixed } else { $held }
    $env:HINO_FORMAL_CASES = Join-Path $cases 'cases.jsonl'
    $lex = Join-Path $base "$set-lexical-replay.json"
    $dense = Join-Path $base "$set-bge-replay.json"
    $env:HINO_FORMAL_REPLAY = $dense
    & $win --exact memory::embedding::phase2_formal::phase2_formal_dense_replay --ignored --nocapture --test-threads=1
    $env:HINO_FORMAL_REPLAY = $lex
    cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_phase2_formal -- --exact phase2_formal_lexical_replay --ignored --nocapture
    python -IB tools/memory-phase2-formal-score.py $cases (Join-Path $base "$set-scored.json") $lex $dense
}
~~~~

候选预筛把阶段零 bench.py 和原冻结集的 documents.jsonl、queries.jsonl 放入同一 .local/phase2-recheck/screen 临时目录，并把其 models 与 runtime 连到现有本机模型目录，对同一套输入依次运行 python -IB bench.py lexical、python -IB bench.py e5int8 与 python -IB bench.py bgeint8。该预筛衡量单独模型排序及模型进程资源。应用 RSS 增量用同一应用进程树的词法阶段和热向量阶段中位数之差，50 ms 采样。两个口径分别记录。
