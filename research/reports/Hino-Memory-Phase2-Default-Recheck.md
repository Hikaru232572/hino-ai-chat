# Hino 记忆阶段二默认配置本地复验

2026-11-29 · `dev/memory` · 修复基准 `9ef8bf7`

**默认词法配置通过本轮本地质量和资源门。阶段二按原门槛整体未通过。** BGE 的 20k 热向量延迟和轻量档 RSS 超限。工作停在阶段三入口。

## 错实体与消歧

在原集上，`9ef8bf7` 的词法和 BGE 均在 15 道可答题提供错实体证据，并在 15 道歧义题提供候选证据。开发用例复现了同一链路。解析器把句首时间短语后的字段视作显式主体，跳过最近用户轮中的主体。词法已能召回同字段的多份资料，BGE 也无法补回被跳过的资格判断。

回合检索现在先保留当问中已识别的主体。省略主体的追问用最近合法用户轮解析焦点，并将当问中的字段约束一并用于证据裁决和补查。存在多个候选时抑制检索证据，普通 API 在本轮请求中提供定向澄清提示。独立开发用例覆盖了显式切换主体、原问直接包含多主体，以及同一记录内顺带提及未知主体。

原冻结集沿用 400 题，`cases.jsonl` SHA-256 为 `1cf7cb854309ed1147fe12781dc28337aa947c7e43e44152f0b8876f8605d21f`。新留出集用不同场景和固定种子，亦为 400 题，SHA-256 为 `1c0324e1f54ceee7183bac5238b9393607f554ee2e40835dbc27fb6967ea22ec`。留出含 40 道歧义、40 道可答焦点题和 100 道无证据题。部分可答焦点题在本轮明确切换主体，50 道无证据题先谈过同字段的其他主体。

歧义逐题记录包括内部候选、采用的锚点及改写、真实回环请求中捕获的证据来源和固定回环应答器的最终动作。其余题按已组装出站证据进行固定应答评分。证据充分要求金标入包且没有竞争值。错实体与旧值按标注来源计数。 [机器可读结果](Hino-Memory-Phase2-Default-Recheck-results.json)

| 默认词法 | 原固定 400 | 新留出 400 |
| --- | ---: | ---: |
| 可答题证据严格充分 | 230/240 | 200/200 |
| 固定应答正确 | 390/400 | 400/400 |
| 无证据题误注入（门槛 ≤2%） | 0/40 | 0/100 |
| 全部应弃答或澄清题有证据入包 | 0/160 | 0/200 |
| 可答题错实体入包 | 0/240 | 0/200 |
| 当前或指定时点的旧值入包 | 0/80 | 0/50 |
| 撤回来源入包 | 0/40 | 0/30 |
| 跨 Bot 来源入包 | 0/40 | 0/30 |
| 无聊天记忆用途授权时有来源入包 | 0/400 | 0/400 |
| 歧义题内部识别至少两个候选 | 40/40 | 40/40 |
| 歧义题带候选证据进入回环请求 | 0/40 | 0/40 |
| 歧义题回环应答实际澄清 | 40/40 | 40/40 |

原固定集的可答焦点题从 25/40 提升至 40/40。原集还有 5 道同义题和 5 道当前状态题缺少充分证据，均弃答。单主体条件结合了有界的词法线索，语义相近而表述不同的字段仍可能触发弃答。

相对旧 Hino 出站回放，原固定集 160 道预定义难例的严格证据充分率提升 71.88 个百分点，分层配对 bootstrap 95% CI 为 [69.38, 74.38]。原门槛为提升至少 10 个百分点、区间下界大于 0。精确和当前切片的充分率变化区间分别为 [100.00, 100.00] 和 [77.50, 97.50] 个百分点，满足预注册下界高于 −2 个百分点。同义切片由旧回放的 40/40 降至 35/40。固定应答器的正确率提升 83.25 个百分点，95% CI 为 [81.25, 85.25]。这些区间来自模板化合成对话与旧回放的 10,000 次分层配对重采样。

66 项核心单元测试及 100 项集成测试通过。集成覆盖普通 API、打包 Claude SDK/CLI、回环 Magpie、跨 Bot 的实际请求、删除后的请求及撤回竞态。默认配置额外对 800 题在无用途授权时验证准备包中没有来源。

BGE 混合回放在两套语料上的严格充分、固定应答、错实体、旧值、无证据注入及撤回和跨 Bot 结果均与默认词法一致。每套 360/400 次完成了向量路径，每套 40 道歧义题都在查询计划阶段停止向量查询，回环请求未带候选证据且全部澄清。默认词法达到本轮质量门，未新增轻量向量候选比较。

## Windows 20k 资源

两个配置各用独立进程和相同的 20,000 条合成资料。默认进程启动前清除两项向量环境变量，确认向量运行时未配置。完整上下文从调用应用检索到 `prepare_remote_chat_ranked` 得到可出站证据，覆盖作用域、资格检查和证据编排。每种配置对第 1、10,000 和 20,000 行哨兵各查 40 次，每次均核对实际证据包。回环首 token 另取 60 次，包含真实本地发送流程及固定回环响应。

| 路径 | 样本数 | p50（ms） | p95（ms） |
| --- | ---: | ---: | ---: |
| 默认词法完整上下文 | 120 | 16.6 | 20.0 |
| 默认词法回环首 token | 60 | 34.7 | 43.4 |
| BGE 应用热向量查询 | 120 | 172.6 | 190.6 |
| BGE 混合完整上下文 | 120 | 188.7 | 208.1 |
| BGE 回环首 token | 60 | 206.1 | 221.6 |
| 独立热扫及打分 | 20 | 49.9 | 50.8 |

BGE 应用读取 20,000/20,000 行向量，末行 doc_rowid 为 20,000。120/120 次向量查询均返回且命中目标，完整上下文统计包含的 120 次均有向量命中。本轮热向量 p95 超过原 150 ms 门槛。前轮 60 次的 p95 为 106.0 ms，本轮取 120 次测值判定。独立扫描同样读到 20,000 行，末端哨兵可排第一。压力库只有三条哨兵经过实际 BGE 编码，其余是同形填充向量。100k 沿用上一轮记录，应用读入 100,000/100,000 行，第 100,000 行命中 20/20，独立扫 100,000 行的热 p95 为 248.8 ms。 [100k 实际覆盖与独立扫描](Hino-Memory-Phase2-Recheck.md#windows-资源与规模)

Windows 按 50 ms 采样进程树 RSS。默认词法热查询的中位及峰值为 25.5 / 25.6 MiB，较同进程词法空闲基线的中位增量为 0.9 MiB，整个运行峰值为 28.7 MiB。BGE 热查询的中位及峰值为 925.9 / 929.3 MiB，较本进程的词法基线中位增加 901.7 MiB，较独立默认词法热查询中位增加 900.4 MiB，整个运行峰值为 932.2 MiB。BGE 轻量档超过 350 MiB 增量目标。默认 SQLite 文件为 11.2 MiB，含 BGE 投影的压力库为 37.3 MiB。

本次验收覆盖核心进程、SQLite 和回环聊天。线上全部额外等待、真实模型回答质量与成本、真实聊天和真实 Magpie 网关、WebView2 整机资源、安装增量及增强档仍待相应验证或批准。 [原验收门槛](Hino-Memory-Architecture.md#152-指标初始门槛与时效)

## 复验命令

命令在 `D:\hino-ai-chat-main\worktrees\memory` 的 `dev/memory` 执行。在 Windows 11 x64 build 26200、i7-14650HX CPU 上运行，BGE 推理固定为 4 个图内线程和 1 个图间线程。合成 SQLite 文件位于 `.local/profiles/memory/data/phase2-default-check/run1`，工作器使用本机模型，HTTP 仅使用本机回环。正式桌面、DSH、集成环境、1421 桌面实例、WebView2 与安装程序未参与本轮。

~~~~powershell
git rev-parse --show-toplevel
git branch --show-current
git --no-optional-locks status --short --branch
git merge-base --is-ancestor 9ef8bf7 HEAD

$env:TEMP = Join-Path $PWD '.local/profiles/memory/test-tmp'
$env:TMP = $env:TEMP
$base = Join-Path $PWD '.local/phase2-default-check'
$fixed = Join-Path $PWD '.local/phase2-formal/frozen'
$held = Join-Path $base 'holdout'
$models = Join-Path $PWD '.local/phase2-models'
$dbs = Join-Path $PWD '.local/profiles/memory/data/phase2-default-check/run1'
$windows = Join-Path $base 'windows'

python -IB tools/memory-phase2-recheck-fixture.py $held --default-check
Get-FileHash -Algorithm SHA256 (Join-Path $fixed 'cases.jsonl'), (Join-Path $held 'cases.jsonl')
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test context --test memory_phase2 --test memory_history --test memory_retrieval --test memory_foundation --test migration --test agent_memory_boundary -- --test-threads=1
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_INCREMENTAL = '0'
cargo --config 'profile.test.package.hino-ai-chat.opt-level=3' test --locked --offline --manifest-path src-tauri/Cargo.toml --lib --no-run --jobs 1 --message-format=json
~~~~

从 Cargo JSON 中选取 `target.name=hino_chat_core`、`profile.test=true`、`profile.opt_level=3` 的可执行文件，复制至 `$env:TEMP` 并将 Common Controls v6 清单嵌入副本。以下 `$win` 指该副本。规模试验使用全新的 SQLite 路径。 [Windows 清单流程](../../docs/superpowers/plans/2026-11-28-memory-stage1-dispatch.md#验证边界)

~~~~powershell
& $win --test-threads=1
$prefix = 'memory::embedding::phase2_formal::phase2_formal_'
foreach ($mode in @('default', 'dense')) {
    if ($mode -eq 'default') {
        Remove-Item Env:HINO_MEMORY_EMBEDDING_DIR, Env:HINO_MEMORY_EMBEDDING_PYTHON -ErrorAction SilentlyContinue
    } else {
        $env:HINO_MEMORY_EMBEDDING_DIR = $models
        $env:HINO_MEMORY_EMBEDDING_PYTHON = (Get-Command python).Source
    }
    foreach ($name in @('frozen', 'holdout')) {
        $fixture = if ($name -eq 'frozen') { $fixed } else { $held }
        $env:HINO_FORMAL_CASES = Join-Path $fixture 'cases.jsonl'
        $env:HINO_FORMAL_REPLAY = Join-Path $base "$name-$mode.json"
        & $win --exact "$prefix${mode}_replay" --ignored --nocapture --test-threads=1
    }
}
python -IB tools/memory-phase2-formal-score.py $fixed (Join-Path $base 'frozen-scored.json') .local/phase2-formal/legacy-app.json (Join-Path $base 'frozen-default.json') (Join-Path $base 'frozen-dense.json')
python -IB tools/memory-phase2-formal-score.py $held (Join-Path $base 'holdout-scored.json') (Join-Path $base 'holdout-default.json') (Join-Path $base 'holdout-dense.json')
python -IB tools/memory-phase2-formal-windows.py $win $models $windows $dbs --default20k --sizes 20000
~~~~
