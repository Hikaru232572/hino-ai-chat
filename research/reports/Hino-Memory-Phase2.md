# Hino 记忆系统阶段 2 本地验收

2026-11-28 · Windows x64 · `dev/memory`

阶段二的本地实施与合成验收通过，本记录形成时正式验收状态为**待批准**。实施提交为 `724eb27`，阶段一对照为 `baa6197`。本阶段停在阶段三入口。

后续正式本地验证已执行，证据注入和 Windows 性能门未通过，仍停在阶段三入口。 [正式本地验证](Hino-Memory-Phase2-Formal.md)

## 实现与边界

- 保留原句参与检索。使用 SQLite FTS5 的中文二字组和英文词、显式日期及可选的本地 BGE-M3 INT8。向量和词法用于候选排序，候选经阶段一的 Bot、当前版本、合格支持组和消息原文校验后才进入证据包。
- 从同一 Bot、同一会话的合格近轮用户原文重建焦点，最多 4 个完整轮次、约 1,200 个字符。局部改写只带已识别主题和槽位，保留冲突时的定向澄清及无证据时的弃答。它不会形成新的记忆或来源。
- 补查须有同一主题的必要证据缺口。邻接补查限于同一会话两侧各一段，采用能补足该槽位并符合日期约束的用户原文。SDK 和 CLI 的 MCP 补查与前置检索共享回合预算，重新校验有效用途、来源和交付时点。设置 `HINO_MEMORY_FOLLOWUPS` 可将上限设为 0–3，默认 1。当前每轮只跟踪一个必要缺口，找到证据、补查无收益、重复查询或本地额度耗尽即停止。
- SQLite v20 保存带模型空间和源投影版本的派生向量。源变化及撤回同步清理向量，迟到的写入再检查 epoch 和原文。CPU 编码和点积分离出数据库锁，本机子进程通过继承管道接收数据。冷启动、忙碌、模型缺失及查询等待超限时走词法和显式时间路径。开发版的 BGE 需显式配置，前台等待上限为 115 ms，不含 SQLite 快照与证据水合。

普通 API、回环 Magpie、SDK 和 CLI 的请求继续经过阶段一的用途授权与出站栅栏。历史界面通过同一原文资格校验。桌面使用 `chat.hino.dev.memory`、1421、`.local/profiles/memory/data` 及 `.local/profiles/memory/webview`，应用启动后的 SQLite 已升级至 v20。历史界面的本地索引覆盖检查通过，同一关键词只返回「蓝榆灯塔入口是银门」这一条合格记录。撤回与跨 Bot 合成记录均未进入搜索结果。

## 中文成对样本

在阶段 0 旧系统源码、阶段一提交和阶段二上重放同一份 11 题合成夹具，包括 7 个有答案用例和 4 个澄清／弃答用例。判断依据是实际送入上下文的原文与元数据。固定本地应答器按同一规则从发送使用的证据包产生回答。逐题的原文、证据充分性、错误值、回答和检索及组装延迟均已保存。 [成对原始记录](Hino-Memory-Phase2-pairs.json)

| 版本 | 合格充分证据（有答案题） | 证据选择或弃答合格 | 固定应答器正确 | 组装路径 p50 / p95 |
|---|---:|---:|---:|---:|
| 阶段 0 旧 Hino | 5/7 | 6/11 | 9/11 | 3.47 / 5.84 ms |
| 阶段一 `baa6197` | 5/7 | 6/11 | 9/11 | 4.06 / 5.97 ms |
| 阶段二，本地词法与焦点 | 7/7 | 11/11 | 11/11 | 6.60 / 12.73 ms |

字面题去掉了另一个项目的冲突原因，指代题召回了最近明确讨论的项目。两项目并列时改为询问对象。同义词、显式点名、当前值、有效旧值和跨会话原文在这组题中保持正确。阶段二的无证据、已撤回和跨 Bot 题全部返回空证据。上述延迟为合成 SQLite 上从检索至应答器判定的 Debug 时间，p95 采用最近秩。付费回答模型、中文大样本置信区间、复杂实体及角色关系的泛化仍待正式验证。

## Embedding 复验

固定 Windows CPU、4 线程、阶段 0 的 1,200 段语料及 72 条可回答题，复跑原候选脚本。核对 BGE、E5 和 Qwen3 的本地工件散列。每题的标注金标是一个足够支持回答的原文，表中的计数表示前五名包含该原文。运行使用预先保存在本机的权重和运行时，0 次远程推理。 [阶段 0 工件与口径](Hino-Memory-Phase0.md#4-embedding-小样本实测) · [本次性能摘要](Hino-Memory-Phase2-pairs.json)

| 工件 | 充分原文 @5 | 短热查询 p50 / p95 | 128 / 512 字符 p95 | 首向量 | 峰值 RSS |
|---|---:|---:|---:|---:|---:|
| BGE-M3 INT8 | 71/72 | 23.9 / 37.4 ms | 123.4 / 459.3 ms | 1.60 s | 918 MiB |
| E5 INT8 | 64/72 | 2.9 / 5.5 ms | 28.6 / 54.5 ms | 0.70 s | 476 MiB |
| Qwen3-Embedding-4B Q4_K_M | 72/72 | 276.8 / 375.5 ms | 1922.3 / 5616.2 ms | 3.55 s | 4803 MiB |

旧 Hino 在同一独立检索夹具复跑为 47/72。BGE 在该规模比 E5 多命中 7 条金标，短查询 p95 低于当前的 150 ms 目标，保留为阶段二的开发候选。Qwen3 总命中多 1 条，短热查询 p95 已超目标。E5 保留轻量对照。三者的独立进程组 RSS 与应用增量是不同口径，350 MiB 轻量档和 20k 在线门均待正式验证。本机应用探针 记录前台冷启动降级 2.16 ms，首个可用向量结果约 2.35 s。两次热查询分别为 34.71 ms 和 26.42 ms，其中「我的住所在哪里」只在加入向量候选后召回合格原文。

## 复验命令及结果

从记忆工作树执行。临时 SQLite、Agent 夹具和 Windows 测试程序副本均放在记忆工作树内。旧系统及 `baa6197` 的成对夹具放在 `.local` 下的只用于本次对照的源码副本，设置 `HINO_PHASE2_BASELINE=1`。旧系统复用了[阶段 0 源码副本](../phase0-20261127/baseline/)。

```powershell
$env:TEMP = Join-Path $PWD '.local/profiles/memory/test-tmp'
$env:TMP = $env:TEMP
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:HINO_PHASE2_PAIR_OUTPUT = Join-Path $PWD '.local/phase2-pairs.json'
$groups = @(Get-ChildItem src-tauri/tests -File -Filter '*.rs' | ForEach-Object { '--test'; $_.BaseName })
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml @groups -- --test-threads=1 --nocapture
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib --no-run --message-format=json
npm run check
npm test
npm run build
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-dev.ps1 -Lane memory -Port 1421
```

| 验证 | 结果 |
|---|---|
| 阶段一相关基线 | 78 项通过，含原 `memory_quality` 5 项。 |
| 阶段二 Rust 集成 | 201 项通过。普通 HTTP 验证实际请求体及撤回，回环 Magpie 和打包 SDK／CLI 验证授权前后和重定向。历史、迁移、当前值、Agent 和插件相关回归通过。 |
| Rust 库单测 | 64 项通过，另显式运行两项本机探针，BGE 实模检索与热运行时超时降级均通过。覆盖向量撤回和迟到写入、有效期结束当天、MCP 补查预算及已有交付栅栏。 |
| 前端 | 类型检查通过，9 个测试文件共 48 项通过，生产构建成功。 |
| 桌面历史 | 记忆开发窗口、标识、数据与 WebView2 路径、合法结果和两项排除条件实测通过。测试用开发实例已退出。 |

库测试按[阶段一的 Windows Common Controls 清单流程](../../docs/superpowers/plans/2026-11-28-memory-stage1-dispatch.md#验证边界)运行临时副本。将该副本记作 `$testExe`。BGE 探针依赖固定工件及 Python 解释器，项目启动时默认可用词法。模型对照在复制好阶段 0 `bench.py`、语料、候选权重与运行时的 `.local/phase2-models` 内复跑。

```powershell
& $testExe --test-threads=1
$env:HINO_MEMORY_EMBEDDING_DIR = Join-Path $PWD '.local/phase2-models'
$env:HINO_MEMORY_EMBEDDING_PYTHON = (Get-Command python).Source
& $testExe memory::embedding::tests::warm_worker_timeout_preserves_dated_lexical_evidence --exact --ignored --nocapture
& $testExe memory::embedding::tests::pinned_bge_cold_fallback_then_dense_hits --exact --ignored --nocapture
Push-Location $env:HINO_MEMORY_EMBEDDING_DIR
foreach ($model in @('bgeint8', 'e5int8', 'qwen4')) { python -IB bench.py $model }
Pop-Location
```

热运行时超时探针使用本机的合成工作进程。进程就绪后刻意延迟回应，前台约 124 ms 后得到空向量结果，词法与显式事件日期仅召回指定日期的原文。

## 阶段三入口

§15.5 的正式中文盲测、2k／20k／100k 向量规模、Windows 集成资源门与真实问答未验收。真实聊天、真实 Magpie 探针及付费调用各自等待授权。BGE 目前按合格会话查询增量补向量，批量重建吞吐、冷启动和前后台并发的资源上限待测。正式门通过后才进入增量形成与预算阶段。 [架构验收与批准边界](Hino-Memory-Architecture.md#155-正式验证预算与批准)
