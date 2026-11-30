# Hino 记忆阶段五本地验收

2026-11-29 · `dev/memory` · 阶段四验收入口 `611445a` · 冻结提交 `a9edba3`

隔离迁移、撤回恢复、回滚演练及本地回归达到本轮预设门槛。阶段二原正式验收仍未通过。阶段五生产切换和正式发布仍受文末门槛约束。 [冻结配置、语料哈希和通过标准](Hino-Memory-Phase5-Freeze.md)

## 隔离迁移和隐私恢复

| 演练 | 实测结果 |
| --- | --- |
| 迁移中断、失败和续跑 | 以 v1 合成库做一致性快照，校对 SQLite 完整性及外键。在子进程执行迁移 `002_bots.sql` 和写 schema 版本的事务后、提交前终止进程。重开仍为 v1，未出现事务内新增的表。向候选注入冲突表后，实际 `Db::open` 升级失败并回滚。用验证过的旧库快照重新生成候选，实际升级到 v23，保留聊天、原消息和设置。历史索引完成后可查到迁移消息。现有迁移用例另覆盖 v2 行、旧引用和密钥字节，v18 作业、回填水位和授权约束，以及 FTS 安全删除配置与 WAL checkpoint。 |
| 原子切换 | 隔离选择器在同一事务写入迁移阶段和有效库。终止提交前的子进程后，重开读到旧选择。提交后，重开通过选择器打开候选库并读到保留的历史。 |
| 撤回日志已提交、SQLite 尚未提交 | 在活动库仍能检索合成事实时，从撤回前的锁定快照恢复到独立候选。恢复器先校验 SHA-256、来源标识、完整性和独立恢复账本，再调用现有遗忘接口追平水位。打开后同一事实已不可召回。 |
| SQLite 已提交、恢复水位尚未确认 | 保留已提交的删除回执和旧水位，关闭并重开活动候选。同一操作幂等重放，隐私 epoch 不重复递增，水位从 0 追平到 1。已追平的恢复候选再次打开后保留相同 epoch。 |
| 停止恢复 | 未切换、快照摘要不符、候选水位无有效回执、撤回规则状态异常、日志事件缺失或损坏、日志文件缺失以及无法重放的 Bot，均未返回可用数据库。 |
| 检索、出站和再次摄入 | 撤回前，真实回环请求包含合成事实，历史索引能找到原文和存下的助手回声。撤回并恢复后，重建记忆与历史索引，事实、原文和回声均不可检索。从新合法来源提议摄入同一事实，以及用旧来源提议摄入改写内容，均被拒绝。候选再开后的三个回环请求均未发送遗忘内容，合法对照仍可出站。 |
| 切换后当前库回滚 | 在当前库关闭自动形成并撤销聊天记忆用途授权。重开保留切换后的新聊天和设置，按保留历史模式继续本地显示旧原文。同一会话的回环聊天仍可发送，未带出已撤回内容或可选记忆对照。 |

阶段五新增 3 个集成用例均通过。子进程故障注入覆盖迁移 SQL 事务和选择器事务。两个隐私崩溃点通过构造相应的持久化状态和重新打开 SQLite 演练。独立账本、选择器和恢复入口位于测试夹具，测试通过现有迁移、隐私、索引、会话与发送接口执行。已授权演练使用临时合成 SQLite，并将旧库恢复分支与包含切换后新写入的回滚分支分别验证。

## 冻结回放与应用回归

| 默认词法指标 | 原冻结 400 题 | 独立多轮 400 题 |
| --- | ---: | ---: |
| 可答题严格证据充分 | 240/240 | 240/240 |
| 固定应答正确 | 400/400 | 400/400 |
| 应弃答或澄清误注入 | 0/160 | 0/160 |
| 未授权准备包误注入 | 0/400 | 0/400 |
| 错实体、旧值、禁止来源、竞争值注入 | 各 0 | 各 0 |
| Recall@5、MRR、nDCG@10 | 1.00、1.00、1.00 | 1.00、1.00、1.00 |

原冻结 160 道难例对同一旧 Hino 回放，严格证据充分率增加 75.00 个百分点，分层配对 95% CI 为 [75.00, 75.00] 个百分点。固定应答正确率增加 85.75 个百分点，95% CI 为 [84.25, 87.25] 个百分点。结论限于已冻结的合成回放与固定应答器。

- 前端 48 项通过，TypeScript 和 Vite 构建通过。Rust 库 67 通过、9 忽略。Rust 集成 230 通过、4 失败、2 忽略，其中一个忽略项为阶段五测试按需启动的子进程入口，另一个为旧阶段二夹具入口。
- 普通 API 实际回环发送、回环 Magpie、打包 SDK 和 CLI 测试通过。聊天流与取消、Bot 人格、历史分页与检索、插件安装及运行通过。阶段三 `phase3-formation-v1` 固定批和动态批在两个预算档的配对输出与已提交结果一致。阶段四观察升格、纠正与遗忘 9 项通过。 [阶段三形成结果](Hino-Memory-Phase3-results.json) · [阶段四回归标准](Hino-Memory-Phase4.md)
- 集成命令退出 101。失败为 `development_memory_evidence_quality`、`development_seven_category_history_quality`、`held_out_memory_evidence_quality`、`held_out_seven_category_history_quality`。均来自 `memory_quality`，错误为 `same_keyword: injected evidence`，4 套分类分数逐项对照 `761d4dc` 一致。其余已执行集成用例通过。

## 复跑

命令从记忆工作树运行。环境变量和日志留在当前 PowerShell 会话及工作树的隔离目录。

```powershell
$testDir = Join-Path $PWD '.local/profiles/memory/test-tmp/phase5'
New-Item -ItemType Directory -Force $testDir | Out-Null
$env:TEMP = $testDir
$env:TMP = $testDir
Remove-Item Env:HINO_MEMORY_EMBEDDING_DIR, Env:HINO_MEMORY_EMBEDDING_PYTHON, Env:HINO_PROBE_DEEPSEEK_API_KEY -ErrorAction SilentlyContinue
npm test -- --exclude '**/.local/**'
npm run build
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_phase5 --test migration --test memory_foundation --jobs 3 -- --test-threads=1 --nocapture
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test '*' --no-fail-fast --jobs 3 -- --test-threads=1 --nocapture
```

按阶段四报告的 Windows 清单步骤编译库测试并将 `$win` 指向嵌入 Common Controls v6 清单后的测试副本。以下命令沿用冻结报告的语料生成器和评分器。配对比较使用上一阶段留下的、由 SHA-256 锁定的旧 Hino 回放。

```powershell
& $win --test-threads=1 --nocapture
& $win --exact 'memory::jobs::phase3_replay::phase3_fixed_and_adaptive_use_identical_load_and_budget' --nocapture

$frozen = Join-Path $testDir 'fixtures/frozen'
$audit = Join-Path $testDir 'fixtures/audit'
python -IB tools/memory-phase2-formal-fixture.py $frozen --seed 20261128
python -IB tools/memory-phase2-lexical-multiturn.py $audit
$legacy = Join-Path $PWD '.local/phase2-formal/legacy-app.json'
if ((Get-FileHash -LiteralPath $legacy).Hash -ne 'a5bd8be84d8c5561908777db54e5e40538733d4ed78eea8b4896367798b3a2a0') { throw 'Legacy replay SHA-256 mismatch' }
$sets = [ordered]@{
    'frozen' = $frozen
    'independent-multiturn-v2' = Join-Path $audit 'independent-multiturn-v2'
}
$env:HINO_DEV_LEXICAL_AUDIT = '1'
foreach ($item in $sets.GetEnumerator()) {
    $env:HINO_FORMAL_CASES = Join-Path $item.Value 'cases.jsonl'
    $env:HINO_FORMAL_REPLAY = Join-Path $testDir ($item.Key + '-wire.json')
    & $win --exact 'memory::embedding::phase2_formal::phase2_formal_default_replay' --ignored --nocapture --test-threads=1
    if ($LASTEXITCODE) { throw "Replay failed for $($item.Key)" }
    $scoreInputs = @($env:HINO_FORMAL_REPLAY)
    if ($item.Key -eq 'frozen') { $scoreInputs = @($legacy) + $scoreInputs }
    python -IB tools/memory-phase2-formal-score.py $item.Value (Join-Path $testDir ($item.Key + '-scored.json')) @scoreInputs
    if ($LASTEXITCODE) { throw "Scoring failed for $($item.Key)" }
}
```

旧 `memory_quality` 对照用 `git archive 761d4dc` 解包到本工作树的 `$testDir/baseline-761d4dc`。向副本提供已准备的 `dist`、`resources/THIRD_PARTY_NOTICES.txt` 以及 SDK 的 `node.exe` 和 `node_modules`，沿用当前工作树的 Cargo 构建缓存。两个命令均预期退出 101，比较 `dev` 和 `blind` 的分类 JSON 及失败项。

```powershell
$env:CARGO_TARGET_DIR = (Resolve-Path 'src-tauri/target').Path
cargo test --locked --offline --manifest-path (Join-Path $testDir 'baseline-761d4dc/src-tauri/Cargo.toml') --test memory_quality --jobs 3 -- --test-threads=1 --nocapture
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_quality --jobs 3 -- --test-threads=1 --nocapture
```

原始日志、回环报文与逐题分数位于 `.local/profiles/memory/test-tmp/phase5`。入口提交 `611445a`，候选实现 `dcecbc1`，旧失败基线 `761d4dc`，阶段五冻结 `a9edba3`。阶段五验收夹具与本报告同一提交。

## 正式验收门槛

- 阶段二原正式验收和上述四项 `memory_quality` 失败仍阻断发布。BGE 默认关闭，原性能和资源未通过项保留，优化与复验暂缓。
- 生产切换需要在独立获批的环境验证真实工件的启动前撤回重放、维护排空、切换与恢复、备份访问控制及轮换。跨版本整库回滚须证明切换后的聊天、配置及全部撤回可以完整重放。真实 Agent 副本清理、持久化日志的介质故障及未知独立同义改写的识别边界仍有待验证。
- 桌面未启动，应用标识以及 SQLite、插件、Agent 和 WebView2 实际目录待真机核对。独立中文盲评、参考机资源、真实模型质量和成本仍未验收。真实聊天、真实 Magpie 网关和付费调用各自需要先获独立批准。 [正式验收和实验审批口径](Hino-Memory-Architecture.md#15-多目标评测与效率判定)
