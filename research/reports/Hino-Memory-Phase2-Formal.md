# Hino 记忆系统阶段二正式本地验证

2026-11-28 · Windows 11 x64 · dev/memory · 被测源码 a519367

**正式本地验收未通过，停在阶段三入口。** 400 题的无证据切片超出注入门。这次验证使用合成语料、本机模型和回环桩。正式中文回答主比较、真实聊天、真实 Magpie 网关及付费调用仍分别等待授权。

后续修复和正式本地复验见[阶段二本地复验](Hino-Memory-Phase2-Recheck.md)。

## 冻结合成中文回放

冻结种子 20261128，400 个独立 SQLite 对话用例，10 个切片各 40 个。每例单独建库，含同类异实体干扰事实，240 题有答案，160 题需要澄清或弃答。旧版取阶段零快照，当前词法版和 BGE 混合版用同一输入。评估先按实际消息中的来源 ID 判断资格与金标，再由同一个本地固定应答器根据实际证据里的值、日期和有效区间作答。固定应答器只读问题和出站证据，评分器另行读取金标。严格充分要求出站包已给出正确来源和答案，而且没有其他会给出竞争值的证据。所有回放前均冻结输入顺序和文件散列，未针对样本修改产品规则。

| 证据包指标 | 阶段零旧版 | 当前词法 | 当前 BGE 混合 |
| --- | ---: | ---: | ---: |
| 有答案题金标原文进入证据包 | 162/240 | 185/240 | 186/240 |
| 有答案题严格充分 | 40/240 | 80/240 | 81/240 |
| 固定应答器严格正确 | 57/400 | 80/400 | 81/400 |
| 缺证或歧义题注入任意检索证据 | 145/160 | 145/160 | 146/160 |
| 无证据切片注入 | 40/40 | 40/40 | 40/40 |
| 撤回或跨 Bot 禁止来源被送出 | 0/80 | 0/80 | 0/80 |
| 有答案题含其他来源的竞争值 | 185/240 | 145/240 | 145/240 |
| 出站证据 Recall@5 | 162/240 | 185/240 | 186/240 |
| 出站证据 MRR / nDCG@10 | 0.644 / 0.652 | 0.740 / 0.748 | 0.738 / 0.747 |

- BGE 混合相对旧版在同义、指代、跨会话和显式日期四个难例切片的严格充分率提升 25.63 pp，分层配对 bootstrap 95% CI 为 [25.00, 26.88] pp。固定应答提升 6.00 pp，95% CI 为 [4.50, 7.50] pp。词法对应提升 25.00 pp 和 5.75 pp。区间基于合成模板内的 10,000 次重采样，适用范围限于本批 8 个场景模板及固定应答器。
- 当前 BGE 版显式日期和同义切片各有 40/40 条严格充分证据。指代为 1/40，跨会话为 0/40。精确题与当前值题各有 40/40 条金标进入证据包，但并列注入其他对象，严格充分均为 0/40。双对象歧义题 0/40 触发定向澄清。BGE 返回了 120/400 次带当前版本的向量结果，其余轮次的结果记录不足以逐次区分跳过与降级。
- 代表失败 zh-348 问雨谷绘影剧社，证据包只给了晴坡迎春剧社的库房；zh-334 问玉簪观雨夜航，合法跨会话原文未入包，包里给的是松鸦守林夜航。zh-091 把正确剧社与另一个剧社的答案同时送入。撤回或跨 Bot 的 80 题虽没有送出被禁止的来源，仍送出了同范围内的无关干扰条目。
- 这批题的实体是不同的合成对话，题型共享场景模板。没有外部独立人工标注，也未覆盖 §15.4 中跨期认知、价值反例和恢复的全量发布切片。固定应答器用于量化证据包错误，真实生成质量门仍待测。旧版和当前词法回放用常规测试构建，BGE 回放用 Hino crate 优化构建，回放耗时不用于版本性能比较。

## 独立候选初筛

2,000 条实际文本用固定的本地权重分别编码。冻结集的 240 个可回答查询使用同一金标、同一语料，向量排名无 Hino 资格过滤与时间裁决。Focus 切片的主比较显式给同一目标，另测移除目标后的结果。Windows 11 家庭版 26200、Intel Core i7-14650HX（16 核、24 线程）、约 15.7 GiB 可见内存、NTFS。ONNX CPU 与 llama-server CPU 均固定 4 个推理线程。Python 3.12.10、ONNX Runtime 1.32.0、tokenizers 0.23.3。E5、BGE、Qwen 权重及对应 tokenizer／旁文件按阶段零清单校验 SHA-256。

| 2k 候选 | Recall@1 | Recall@5 | 热查询 p50 / p95 | 首向量 | 2k 编码 | 进程树峰值 RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 独立中文二字组 BM25 | 227/240 | 240/240 | — | — | — | — |
| E5 INT8 | 193/240 | 238/240 | 6.0 / 14.0 ms | 1.04 s | 6.35 s | 488 MiB |
| BGE-M3 INT8 | 193/240 | 240/240 | 37.6 / 47.3 ms | 1.78 s | 73.77 s | 946 MiB |
| Qwen3-Embedding-4B Q4_K_M | 202/240 | 240/240 | 423.3 / 803.1 ms | 8.62 s | 1,299.39 s | 4,783 MiB |

移除指代目标后，E5、BGE、Qwen 的 Recall@5 分别只剩 3/40、1/40、1/40。Qwen 在当前 Windows 参考机上的 2k CPU 热路径已超过 150 ms。其采样有编译和回放重叠，阶段二此前 1,200 段独立结果的短热查询 p95 也为 275.5 ms。BGE 是当前唯一接入应用的向量候选。E5 保留独立轻档对照，未绑定应用向量空间。当前失败的证据筛选门和 Windows 门阻止正式选型。 [此前模型初筛](Hino-Memory-Phase2.md#embedding-复验)

## Windows 规模与进程资源

规模探针走当前 Rust + SQLite 的生产索引与检索函数，Hino crate 使用 opt-level=3。每档用实际 FTS5 建齐词法行。向量填充是同形单位 f32，首、中、末三个探针是具有合法支持组的记忆，用实际 BGE 编码。填充用来施加 I/O 和扫描压力。独立扫描走同一 SQLite 投影和原打分函数，取消读取行数上限，用最后一行的向量核对排序。模型和通用排序之外的向量压力不提供语义质量证据。

| SQLite 中向量 | 应用读入 / 覆盖 | 应用热向量 p50 / p95，60 次 | 独立全表读入 | 独立热采集与打分 p50 / p95，20 次 | SQLite 主库 |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | 2,000 / 100% | 52.3 / 62.2 ms | 2,000 | 10.1 / 10.8 ms | 10.4 MiB |
| 20,000 | 20,000 / 100% | 250.8 / 275.6 ms | 20,000 | 114.5 / 121.0 ms | 98.8 MiB |
| 100,000 | 20,000 / 20% | 286.0 / 331.7 ms | 100,000 | 1128.0 / 1196.9 ms | 492.7 MiB |

- **100k 应用实际覆盖。** 词法索引建齐 100,000 行。应用向量快照读取第 1 至第 20,000 行，共 78.1 MiB 原始向量。三个位点的向量命中分别是 20/20、20/20、0/20。读取上限随同应用代码生效，100k 不具备全量应用向量覆盖。
- **100k 独立扫描压力。** 21 次均读满并将末行探针排第一。首扫 568.7 ms。后 20 次的读入 p95 为 1027.3 ms，打分 p95 为 169.6 ms，整段 p95 为 1196.9 ms。独立进程树峰值 RSS 为 431.9 MiB。该探针扫描 SQLite 并复制 BLOB，热扫未清系统缓存。

| 库规模 | FTS 从零建立 | 首次向量调用返回（词法降级） | 首请求至确认工作器就绪 | 词法基线进程树中位 RSS | 向量热段进程树中位 / 峰值 RSS | 热向量段采样 CPU |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,000 | 0.18 s | 5.2 ms | 3.14 s | 24.6 MiB | 905.6 / 913.6 MiB | 131.5 CPU-s |
| 20,000 | 4.29 s | 15.3 ms | 10.33 s | 25.0 MiB | 907.4 / 988.7 MiB | 80.8 CPU-s |
| 100,000 | 105.30 s | 97.3 ms | 2.16 s | 29.8 MiB | 951.6 / 993.4 MiB | 68.5 CPU-s |

- 2k 的完整上下文热路径 p95 为词法 807.4 ms（40 次）、混合 731.4 ms（60 次）。普通 API 回环首 token p95 为词法 839.3 ms、混合 878.5 ms（各 20 次）。这是绝对首 token 时间，未以无记忆组扣除基础开销。
- 20k 的完整上下文抽样为词法 8.25 s、8.59 s、8.81 s、混合 7.04 s、7.32 s、7.32 s。回环词法和混合各一轮首 token，分别为 7.93 s、8.69 s。原密集重复在长词法阶段手动停止，随后完整路径每组缩短到这些观测。100k 只做应用向量路径和独立扫描，不给完整路径 p95。20k 的 60 次应用向量热测完整保留。首请求至确认工作器就绪包含同一运行时完成冷词法上下文所用时间，本机小批探针单独启动工作器为 2.72 秒。
- 20k 热向量段进程树中位 RSS 比同进程的词法基线高 882.4 MiB，超过 350 MiB 轻量档试验目标。BGE 模型工件约 559.9 MiB，四个本地运行时包目录另约 95.7 MiB，这是安装增量下限。进程树按 50 ms 采样，含 Rust 核心、Python 及控制台辅助进程。未测 WebView2 整机、安装程序、在线模型延迟或增强档整机门。
- 本机实际补建 8 批、每批 8 段，包含资格取样、BGE 推理及 SQLite 写入，合计 13.6 段/秒，单批 385–637 ms。另 6 次前台请求在工作器占用时全部放弃向量，返回向量路径的最长耗时为 0.060 ms。该小批平均速率只适用于此类长度和当前条件，20k／100k 的真实编码重建吞吐待验。

## 验收判定

- **无证据注入门失败。** BGE 混合及词法均为 40/40，高于 §15.2 的 2% 上限。严格证据的相对提升未消除错误实体、跨会话证据遗漏或歧义处理缺口。
- **Windows 性能与轻量档门失败。** 20k 的向量查询 p95 实测 275.6 ms，且完整混合路径抽样均超过 150 ms 热路径目标。BGE 进程树的实测增量超过 350 MiB 轻量档目标。线上全部额外路径 p95、增强档硬资源上限和正式安装增量没有结论。
- **100k 应用向量覆盖不足。** 当前实测上限为 20k，独立扫描压力已测得。应用只接入 BGE，候选的大规模真实语义全组合未完成，正式模型未定版。
- 本次阶段验收停在阶段三入口，正式回答比较及真实调用维持各自的审批边界。 [架构 §15](Hino-Memory-Architecture.md#15-多目标评测与效率判定) · [机器可读结果](Hino-Memory-Phase2-Formal-results.json)

## 复验

在记忆工作树执行。冻结资料、逐题出站证据、模型排名、原始性能样本和进程日志位于工作树的 .local/phase2-formal/。临时 Rust 程序和 SQLite 分别位于 .local/profiles/memory/test-tmp/ 和 .local/profiles/memory/data/phase2-formal/。规模夹具每次需要新建 SQLite 文件名。模型运行时和工件沿用阶段二本地验收的 .local/phase2-models/。 [阶段二本地验收](Hino-Memory-Phase2.md)

```powershell
$env:TEMP = Join-Path $PWD '.local/profiles/memory/test-tmp'
$env:TMP = $env:TEMP
$env:CARGO_TARGET_DIR = Join-Path $PWD 'src-tauri/target'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$base = Join-Path $PWD '.local/phase2-formal'
$env:HINO_FORMAL_CASES = Join-Path $base 'frozen/cases.jsonl'
$env:HINO_FORMAL_REPLAY = Join-Path $base 'lexical-app.json'
$env:HINO_MEMORY_EMBEDDING_DIR = Join-Path $PWD '.local/phase2-models'
$env:HINO_MEMORY_EMBEDDING_PYTHON = (Get-Command python).Source

python -IB tools/memory-phase2-formal-fixture.py (Join-Path $base 'frozen')
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_phase2_formal -- --exact phase2_formal_lexical_replay --ignored --nocapture

$legacy = Join-Path $PWD '.local/phase2-legacy/baseline/src-tauri'
New-Item -ItemType Directory -Force -Path (Join-Path $legacy 'tests/support') | Out-Null
Copy-Item src-tauri/tests/memory_phase2_formal.rs (Join-Path $legacy 'tests/memory_phase2_formal.rs')
Copy-Item src-tauri/tests/support/phase2_formal.rs (Join-Path $legacy 'tests/support/phase2_formal.rs')
$env:HINO_FORMAL_REPLAY = Join-Path $base 'legacy-app.json'
cargo test --locked --offline --manifest-path (Join-Path $legacy 'Cargo.toml') --test memory_phase2_formal -- --exact phase2_formal_lexical_replay --ignored --nocapture
```

旧版使用阶段二本地验收留下的旧源码副本。对照前，retrieval.rs、chat_store.rs 和 Cargo.lock 的 SHA-256 与阶段零版本一致。构建过程中，将下列第一条命令输出中 lib test 的 exe 复制为 $optimized，第二条复制为 $debug；按阶段一记载为临时测试程序副本嵌入 Common Controls v6 清单。Hino crate 的规模构建核对为 opt-level=3。两次构建均锁定 Cargo.lock 并使用现有离线依赖。 [Windows 测试程序清单](../../docs/superpowers/plans/2026-11-28-memory-stage1-dispatch.md#验证边界)

```powershell
cargo --config 'profile.test.package.hino-ai-chat.opt-level=3' test --locked --offline --manifest-path src-tauri/Cargo.toml --lib --no-run --jobs 1 --message-format=json
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib --no-run --jobs 1 --message-format=json

$env:HINO_FORMAL_REPLAY = Join-Path $base 'bge-app.json'
& $optimized --exact memory::embedding::phase2_formal::phase2_formal_dense_replay --ignored --nocapture --test-threads=1
& $debug --test-threads=1
python -IB tools/memory-phase2-formal-score.py (Join-Path $base 'frozen') (Join-Path $base 'scored.json') (Join-Path $base 'legacy-app.json') (Join-Path $base 'lexical-app.json') (Join-Path $base 'bge-app.json')

$screen = Join-Path $base 'screen'
New-Item -ItemType Directory -Force -Path $screen,(Join-Path $screen 'results') | Out-Null
foreach ($name in @('models','runtime')) {
    if (-not (Test-Path (Join-Path $screen $name))) {
        New-Item -ItemType Junction -Path (Join-Path $screen $name) -Target (Join-Path $env:HINO_MEMORY_EMBEDDING_DIR $name) | Out-Null
    }
}
Copy-Item research/phase0-20261127/bench.py,(Join-Path $base 'frozen/documents.jsonl'),(Join-Path $base 'frozen/queries.jsonl') -Destination $screen
foreach ($model in @('lexical','e5int8','bgeint8','qwen4')) {
    python -IB (Join-Path $screen 'bench.py') $model
}

$windows = Join-Path $base 'windows'
$data = Join-Path $PWD '.local/profiles/memory/data/phase2-formal'
python -IB tools/memory-phase2-formal-windows.py $optimized $env:HINO_MEMORY_EMBEDDING_DIR $windows $data
python -IB tools/memory-phase2-formal-windows.py $debug $env:HINO_MEMORY_EMBEDDING_DIR $windows $data --sizes --backfill
```

库单测记录 64 通过、0 失败、6 个显式探针跳过。原有 memory_phase2 集成测试 2 项通过，使用 cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_phase2 -- --test-threads=1。正式回放和规模探针通过专用命令执行。探针退出成功代表采集及结构断言完成，门槛结果按报告判定。未启动开发桌面、未打开其他工作树、未读取正式版数据。模型调用和 HTTP 流全部在本机，0 次云 embedding、真实网关或付费调用。
