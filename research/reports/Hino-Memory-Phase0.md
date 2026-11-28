# Hino 记忆系统阶段 0 验证

2026-11-27 · Windows x64 · 合成数据

## 1. 验证范围

验证在 `research/phase0-20261127/` 完成。经授权，只读复制 G2/G4 夹具、评分器、旧检索测试及构建需要的 Hino 源码与 Cargo 清单。隔离副本使用原 Cargo.lock，替换的只有编译外壳所需的 Tauri 打包资源配置、占位前端及图标。G2/G3 使用临时合成 SQLite，新增语料用内存 SQLite。没有运行 Hino 应用、使用真实聊天、调用远程推理或接入 Magpie。联网用于获取公开模型权重、运行时和构建依赖。代码、环境和成果写入 research。

## 2. 环境与测量方法

| 项目 | 口径 |
|---|---|
| 主机 | Windows 11 家庭版 x64 10.0.26200，Intel Core i7-14650HX 16 核/24 线程，物理内存 16,873,545,728 字节（15.71 GiB）。CPU-only，运行时检测到 AVX2 与 AVX-VNNI，无 AVX-512F。 [主机记录](../phase0-20261127/results/host.json) |
| 运行时 | Rust 1.98.1，Cargo locked 配置，旧系统测试 unoptimized 且去调试符号。Python 3.12.10、ONNX Runtime 1.32.0、tokenizers 0.23.3、NumPy 2.5.5、psutil 7.2.2，Qwen 用 llama.cpp b11193 Windows CPU。模型用 4 线程。 |
| 检索时间 | Embedding 热测包含单条编码和全库 f32 点积，为 6 个固定查询 × 10 轮的最近秩 p50/p95。Qwen 含本机回环 HTTP，llama.cpp 使用单服务槽。128/512 中文字符长度各重复同一查询 10 次，实际 token 取决于 tokenizer 和模型提示。10 次采样的最近秩 p95 等于最大值。重复查询可复用 Qwen 前缀，影响热测与长查询的时间分布。旧检索时间含 Rust 检索及现有规则。 |
| 冷启动/CPU/RSS | 冷启动在新进程中从加载模型起计至首向量，排除 Python 启动和公共包导入，系统文件缓存保留。RSS 约每 50ms 采样 Python 及子进程工作集，取峰值和查询阶段中位数。CPU 为采样到的 user+system CPU 秒及平均等效核心数。权重文件按逻辑字节数统计，DLL、tokenizer、索引及临时下载另外占盘。 |
| 初始资源口径 | 期望最终在 20k 活动向量时本地热路径 p95 ≤150ms，轻量档 350 MiB 峰值增量仍是试验目标。阶段 0 仅验证 1,200 段，无法签署发布资源门。记录的耗时受桌面系统、下载、系统文件缓存与 Debug 构建影响。更大模型的发布 RAM、CPU 和冷启动预算应以目标装机总预算批准。 |

## 3. 旧系统基线

`memory_quality` 原套件 5/5 通过。首次隔离构建 5m26s，5 项执行 289.99s。G2 覆盖 180 项可评分题（dev 60、blind 120），G3 加旧事件时间覆盖，共 210 项（70、140）。同一 G2/G3 题目互有重叠，不能叠加作为独立样本。分数由原测试按支持组、注入和所需字段计分。下表每格为注入证据充分数，`no_evidence` 为误注入数。

| 切片 | G2 dev | G2 blind | G3 dev | G3 blind |
|---|---:|---:|---:|---:|
| 同关键词 | 10/10 | 20/20 | 10/10 | 20/20 |
| 跨会话 | 10/10 | 20/20 | 10/10 | 20/20 |
| 状态变更 | 10/10 | 20/20 | 10/10 | 20/20 |
| 无证据误注入 | 0/10 | 0/20 | 0/10 | 0/20 |
| 同义表达 | 3/10 | 0/20 | 3/10 | 0/20 |
| 模糊表达 | 3/10 | 0/20 | 3/10 | 0/20 |
| 旧事件时间 | 未覆盖 | 未覆盖 | 10/10 | 20/20 |

G4 评分器自检 6/6 通过，两个数据集 manifest 中所有文件散列匹配。G4 有 108 道抽取题，真实模型输出 0 份，事实与情景覆盖未测。旧门槛要求全题真实模型输出、事实覆盖 ≥85%、情景覆盖 ≥80%，且跨 Bot、引文来源、无支持主张、认识论或更新类型、手工锁违规均为零。原评分器按必含片段与来源组匹配，语义改写还需人工复核。锁定旧组织器和模型后，拟用冻结的合成材料单独测量。

新中文样本由 18 个合成情景生成 72 个可回答查询，每个切片 18 条。每情景包含一条标注证据和一条同主题干扰项，另有 1,164 条程序化背景，共 1,200 段。18 条去掉焦点的原问句单独作诊断。背景的重复模式和问题的同源变体限制统计外推。新增旧 Hino 试验把合成文档作为事实写入内存库，隔离索引与召回。焦点由试验预先提供，跨会话和证据注入继续以 G2/G3 原套件为准。旧 Hino 补充测试 1/1 通过。Recall@5 为 47/72，其中字面 18/18、同义改写 4/18、中英混写 8/18、给定焦点 17/18。无焦点追问为 2/18。单路二字组 BM25 对照为 53/72。

原始数据可回查。[汇总](../phase0-20261127/results/summary.json) · [旧系统套件](../phase0-20261127/results/g2-g3.log) · [新增中文旧检索](../phase0-20261127/results/hino-chinese.json) · [G4 评分器自检](../phase0-20261127/results/g4-scorer-tests.log) · [G4 无输出报告](../phase0-20261127/results/g4-empty.json)

## 4. Embedding 小样本实测

同一固定语料与 gold，分别执行各自原生查询指令、池化、归一化，使用精确余弦对全部 1,200 条打分，不用重排或真值过滤。指标统计四个正例切片，另报不带焦点的诊断。排名命中没有测对话回答质量、隐私与拒答，也没有证明模型差距显著。结果只代表所列工件与运行时。公开 C-MTEB 仍只作为候选背景。


### 4.1 固定证据库检索

| 对照或模型 | 字面 | 同义改写 | 中英混写 | 给定焦点 | Recall@5 |
|---|---:|---:|---:|---:|---:|
| 旧 Hino 检索器 | 18/18 | 4/18 | 8/18 | 17/18 | 47/72 |
| 二字组 BM25 | 18/18 | 10/18 | 7/18 | 18/18 | 53/72 |

| Embedding 工件 | 字面 | 同义改写 | 中英混写 | 给定焦点 | Recall@5 | Recall@1 | MRR@10 | 无焦点 Recall@5 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| E5 FP32 | 18/18 | 16/18 | 15/18 | 18/18 | 67/72 | 60/72 | 0.877 | 5/18 |
| E5 INT8 | 18/18 | 15/18 | 13/18 | 18/18 | 64/72 | 58/72 | 0.844 | 4/18 |
| BGE-M3 INT8 | 18/18 | 18/18 | 17/18 | 18/18 | 71/72 | 66/72 | 0.945 | 9/18 |
| Qwen3 0.6B Q8_0 | 18/18 | 17/18 | 17/18 | 18/18 | 70/72 | 62/72 | 0.913 | 9/18 |
| Qwen3 4B Q4_K_M | 18/18 | 18/18 | 18/18 | 18/18 | 72/72 | 68/72 | 0.969 | 12/18 |

四类可回答题每类 18 条，每题一个标注金标。这里只能把同一模型的无焦点与给定焦点对作控变量观察。旧系统已有精确检索优势，阶段 1 应把检索证据充分性与最终回答正确性分别评分。

### 4.2 Windows CPU 实测

| Embedding 工件 | 短 p50 / p95 ms | 128 / 512 字符 p95 ms | 首向量 s，3 次中位数〔范围〕 | 建库编码 s | 峰值 / 查询阶段 RSS MiB | CPU 秒 / 等效核 | 整次运行 s |
|---|---:|---:|---:|---:|---:|---:|---:|
| E5 FP32 | 11.7 / 30.2 | 42.8 / 173.7 | 1.56〔1.49–1.59〕 | 10.9 | 855.7 / 795.9 | 61.8 / 3.89 | 15.9 |
| E5 INT8 | 7.8 / 26.9 | 36.7 / 99.7 | 0.83〔0.81–0.84〕 | 3.1 | 473.7 / 460.1 | 24.0 / 3.94 | 6.1 |
| BGE-M3 INT8 | 20.0 / 27.2 | 59.9 / 217.6 | 1.59〔1.53–1.75〕 | 17.5 | 915.5 / 914.5 | 94.2 / 3.93 | 24.0 |
| Qwen3 0.6B Q8_0 | 125.9 / 168.0 | 854.2 / 2471.2 | 1.40〔1.30–1.79〕 | 244.8 | 1482.3 / 1217.0 | 1093.8 / 4.08 | 268.2 |
| Qwen3 4B Q4_K_M | 249.3 / 357.9 | 1849.7 / 5584.7 | 3.76〔3.42–7.72〕 | 583.1 | 4812.6 / 4237.7 | 2645.2 / 4.13 | 641.2 |

建库总时长只计分批编码和内存组装，未计 SQLite 持久化。热查询重复固定短问句且只测编码和打分。高分模型也需要控制加入焦点后的查询长度。G2/G3 执行约 4m50s，新增旧检索耗时 43.26s，G4 评分器自检 0.028s。旧 Hino 在新增 72 条有答案题的检索 p50 / p95 为 470.5 / 861.0ms，属于 Debug 全检索路径。不同路径的绝对耗时只用于定位复测优先级。各运行的原始数据见 [汇总 JSON](../phase0-20261127/results/summary.json)。

### 4.3 权重、许可与缺项

| 工件 | 权重字节 | 向量维度 | 模型卡许可和发布来源 |
|---|---:|---:|---|
| multilingual-e5-small FP32 / INT8 | 470,268,510 / 118,346,824 | 384 | MIT，发布方 ONNX。INT8 工件标记 AVX-512 VNNI。 [固定版本](https://huggingface.co/intfloat/multilingual-e5-small/tree/ccc66d3bcd826f577e26b9a4072cc5fe3a7ad6a3/onnx) |
| BGE-M3 INT8 | 569,963,165 | 1024 | MIT，BAAI 仓库的量化 PR 工件 `469da05`，用 ONNX Runtime CPU 跑 dense。另需对应 tokenizer 和 65,552 字节的外部常量。 [模型卡](https://huggingface.co/BAAI/bge-m3) · [固定版本](https://huggingface.co/api/models/BAAI/bge-m3/tree/469da051ba91ff7459361635d3d639e59f68644c/onnx) |
| Qwen3-Embedding-0.6B Q8_0 | 639,150,592 | 1024 | Apache-2.0，Qwen 官方 GGUF，以 llama.cpp Windows CPU 运行。 [固定版本](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B-GGUF/tree/370f27d7550e0def9b39c1f16d3fbaa13aa67728) |
| Qwen3-Embedding-4B Q4_K_M | 2,496,703,776 | 2560 | Apache-2.0，Qwen 官方 GGUF。同一 GGUF 出版和运行方式。 [固定版本](https://huggingface.co/Qwen/Qwen3-Embedding-4B-GGUF/tree/f4602530db1d980e16da9d7d3a70294cf5c190be) |

四类计划候选共五个工件完成 CPU 验证。BGE-M3 FP32 原权重下载未完成，使用已校验的 INT8 工件覆盖 BGE 家族。Qwen3-Embedding-8B、其他模型与向量裁剪可在正式验证时按需加入。所有实测权重和 tokenizer 对照上游文件大小和 Git LFS 摘要，小型非 LFS 文件用 Git blob 摘要校验。模型许可按固定版本卡片记录，正式分发前仍需核验运行时许可证和量化转换来源。 [摘要登记](../phase0-20261127/results/artifacts.json) · [llama.cpp b11193](https://github.com/ggml-org/llama.cpp/releases/tag/b11193)

本轮测试记录从 2026-11-27 23:13:38 至 23:58:53（UTC+08:00），包含隔离构建、模型下载和实测。推理在本机执行，使用 0 云 Token、0 远程模型调用。Windows 资源读数来自同一台主机及固定线程，未测较旧 CPU、热机长负载或应用内并发。Qwen 的查询经本机回环，端点随评测进程退出。 [4B 逐题排名与资源原始数据](../phase0-20261127/results/qwen4.json)

## 5. 对阶段 1 的判断与剩余验证

- 保留方案 B 和统一证据资格。先实现本地短焦点、严格角色和时间约束，再判断是否要付费消歧。旧检索中，无焦点追问的 2/18 与给定焦点的 17/18 来自同一批题。在这批样本里，向量模型靠原句最多只能处理一部分，验证时要把消歧和编码器分别消融。
- Windows CPU 正式盲测优先复验 BGE-M3 INT8。小样本召回 71/72，短查询 p95 27.2 ms。保留 E5 INT8 作为小体积对照，E5 FP32 用于测量化差异。Qwen3 4B 达到 72/72，无焦点追问达到 12/18，可作为质量挑战者。它在 1,200 段语料上的短查询 p95 已达 357.9 ms，超过当前在线目标，向 20k 扩展前需重新验证运行时或参考硬件。Qwen3 0.6B 继续作为同族对照。优先依据配对盲测的证据充分率和回答质量，再比较资源。350 MiB 轻量目标以 Hino 进程增量为口径。本轮测的是独立进程组总量。
- Windows 上先确认最低 CPU 指令集、进程内或受控子进程的部署方式和安装分档。两个 INT8 ONNX 工件在无 AVX-512F 的这台主机均可运行，低规格 CPU 与算子回退仍需复验。正式分发前核验精确转换工件、运行时许可和通知，优先测试上游维护的可复现工件。首发只保留一个活动 embedding 空间和一个运行时。模型冷启动或不可用时继续本地词法与显式时间检索。 [许可证及工件出处见 §4](#4-embedding-小样本实测)

| 需另行确认的验证 | 为什么做 | 时间与资源估算 |
|---|---|---|
| G4 真实抽取基线 | 旧评分器能判分，当前没有实际模型产出。锁定旧组织器、同一模型和参数，只送 108 条合成题，测事实/情景覆盖、无证据提案和时态错误，并人工抽查改写。 | 约 1–2 小时，建议 108 次主请求、连重试最多 120 次，输入 150k、输出 30k token 上限。先确认端点和费用，任一上限到达就停。 |
| 正式中文盲测和 Windows 集成资源门 | 小样本存在相同情景的变体，有明显天花板。以独立 400 题及 2k/20k/100k 向量验证，特别增加包含简称、主题切换、空答案和冲突的人工难例。分别测进程增量、长查询、冷启动、前后台并行、资源低档及去掉上下文的消融，才可锁定模型。 | 按架构 §15.5，首轮最多每机 6 小时/25 GiB，0 云 embedding Token。后续联调及付费问答按该节单独审批。 |
| 撤回、预算与崩溃注入 | 精确检查发送前撤回及发送后撤回的两个时序，覆盖作业水位、未知账、回环 Magpie 规则、待发缓冲和版本回滚。 | 阶段 1 用合成库和假端点，约 1–2 小时，0 远程请求。实现前若希望提前验证，需单独批准。 |

## 6. 架构收尾修改摘要

| 改动位置 | 改了什么 | 原因与验收 |
|---|---|---|
| §9.1、§9.3–9.4、§15.5、§17 | 远程推理按 Bot、用途、目标、数据和期限明确授权，沿用 §6 出站栅栏。普通 API 先提供选配远程能力，Magpie 路由需另行验证。交付前最小载荷、原子预留、撤回检查，账本记录授权时间、选择范围、字节和 Token。 | 默认无后台外发，本地形成和原文检索持续工作。验证只开远程聊天时无后台出站、撤回两种先后顺序和每次交付可核对。 |
| §7.4、§17 | 同域可信矛盾暂停、可分离场景收窄、弱证据留待核。扩域需更新且相互独立的支持。时间变更与系统改判分开。 | 防止一个场景例外抹去所有观察。重放乱序和重复反例，验证历史有效阶段及重新升格。 |
| §8.2、§17 | 补查默认一次，可配置 0–3 轮，全入口共享限额。上一轮有实际证据增益、下一轮有可查缺口和查询预算才追加。 | 排名上升不会触发新轮。超限依证据覆盖给出部分回答、定向澄清或说明无法确认。 |
| §17 后及全文 | 删除孤立 `undefined`，检查成对标记、围栏与空表项。同步 §1、§8.4–8.5、§12、§16 的阶段状态。 | 保持设计报告与本次测试互相定位，避免把旧的待测状态误作当前结果。 |

## 7. 复跑清单

从 `research/phase0-20261127/` 开始，模型下载的仓库、版本和文件见 `downloads.json`，图文件放入对应 `models/` 目录，llama.cpp Windows CPU 程序在 `models/llama/bin/`。用 `python -m pip install --no-cache-dir --target runtime numpy==2.5.5 onnxruntime==1.32.0 tokenizers==0.23.3 psutil==7.2.2` 安装到本目录。首次 Cargo 测试用 `--locked` 从公开仓库填研究缓存，填好后可加 `--offline`。公开工件齐备后，评测可离线复跑。

```powershell
$env:TEMP = Join-Path $PWD 'tmp'
$env:TMP = $env:TEMP
$env:CARGO_HOME = Join-Path $PWD 'cargo-home'
$env:CARGO_TARGET_DIR = Join-Path $PWD 'cargo-target'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
python -IB corpus.py
cargo test --locked --manifest-path baseline/src-tauri/Cargo.toml --test memory_quality -- --nocapture --test-threads=1
cargo test --locked --manifest-path baseline/src-tauri/Cargo.toml --test phase0_chinese -- --test-threads=1
python -IB baseline/tests/memory-extraction-eval.test.py
python -IB baseline/tools/memory-extraction-eval.py --output results/g4-empty.json
python -IB bench.py lexical
foreach ($model in @('e5', 'e5int8', 'bgeint8', 'qwen06', 'qwen4')) {
    python -IB bench.py $model
    python -IB bench.py $model --startup-only 1
    python -IB bench.py $model --startup-only 2
}
python -IB verify_artifacts.py .
python -IB summarize.py .
python -IB check_markdown.py ../reports/Hino-Memory-Architecture.md
python -IB check_markdown.py ../reports/Hino-Memory-Phase0.md
```

底层证据及工件保留校验值。[语料种子](../phase0-20261127/seed.json) · [旧中文基线测试](../phase0-20261127/baseline/src-tauri/tests/phase0_chinese.rs) · [基准脚本](../phase0-20261127/bench.py) · [模型下载清单](../phase0-20261127/downloads.json) · [工件及 SHA-256](../phase0-20261127/results/artifacts.json) · [llama.cpp 发布工件](../phase0-20261127/results/llama-artifact.json) · [报告结构校验](../phase0-20261127/check_markdown.py)
