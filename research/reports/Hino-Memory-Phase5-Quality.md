# Hino 记忆阶段五遗留质量复验

2026-11-29 · `dev/memory` · 冻结 `a9edba3` · 接手 `5700dcf` · 旧对照 `761d4dc` · 修复 `d78794b7089eea5fe3f72a39da5c5666848e7d47`

四项评测原先都停在 `same_keyword: injected evidence`。修复后，两项仅记忆评测通过，两项含历史评测通过同关键词、跨会话、状态和弃答门槛，仍因 `raw history evidence gate` 退出。阶段二原正式验收仍未通过，本地工作停在阶段五验收边界。 [阶段五本地验收](Hino-Memory-Phase5.md) · [冻结语料与门槛](Hino-Memory-Phase5-Freeze.md)

## 根因和证据路径

- `same_keyword` 四套 Recall@10 和 nDCG@5 均为 1.00。开发题 `03–05` 的 `a-f1`、`b-f1`、`hino-f1` 和 `09` 的 `a-f3` 都排在首位。留出题 `10–29` 的金标也全部排在首位，例如 `b-f25` 收纳习惯和 `hino-f18` 花粉过敏。字段裁决把「喜欢」「方式」或整段主题概括话语当成必须在正文复现的字段，拒绝了合法的主题值。组装收到空证据，故四套充分率分别只有 6/10 和 0/20。
- 相同问题影响 `cross_session`。`a-f10`、`b-f10`、`hino-f10` 的框架选择与 `a-f13` 的练习安排排首位，正文的「采用」和时间安排没有通过原字段判断。生产路径现在识别概括话语与活动、方式、选择问题。在已有资格检查之后，回退只使用同一 Bot 下主题键与正文标签均匹配的已断言事实，并校验值是否满足问题类型。主题概括走当前有效值，明确未确诊而需观察可以作为概况答复。
- 开发集 `state_change` 的命名主体被「项目现在」延长，实体与字段裁决均有漏失。当前进展单独识别主体与实际进展值。`a-s0-current` 的「恢复开发」排首位并通过组装，已结束的 `a-s0-old` 及其它项目候选仍不能注入。
- 历史问题的查证前言可能占据主体，长问题也可能稀释 FTS 的主题匹配。针对明确同时问集合时间和入口的问题，用原题主体补查历史，再要求同一来源中有该主体、集合时间和紧接的入口值。时间和入口之间出现其他实体时不拼接。历史用户消息 `*-msg34`、`*-msg36` 等可通过，助手来源的事实裁决仍受现有门槛约束。

### 原历史门槛的阻塞

开发集 `old_event_date-03–05` 与 `-09` 的唯一 gold 是 `a/b/hino-msg31` 和 `a-msg33`。留出集的 11 项是 `b/hino-msg33` 与三个 Bot 的 `msg35`、`msg37`、`msg39`。这些记录的角色都是 `assistant`。同主题的 `*-e11`、`*-e13` 等计划只说明讨论过且未确认成行，未给集合时间与入口。原题问事件安排，未指定有明确记录日期的原文查阅，现有链路只接受用户原文作为事实证据。把这些助手消息注入将把未经佐证的内容作为事实交给模型。以当前金标与来源资格，开发集上限为 6/10，留出集上限为 9/20，均低于 90% 的 Recall@10 和注入充分率门槛。阶段二原正式验收状态按原记录保留。

## 评测结果

用锁定夹具、原题和默认词法复跑。`761d4dc` 和 `5700dcf` 均退出 101，四套分类 JSON 完全一致。下表每个单元格依次为 Recall@10、注入充分率、nDCG@5。仅记忆不评 `old_event_date`。开发和留出复用原固定分组。

| 分类 | 开发集 修复前 → 修复后 | 留出集 修复前 → 修复后 |
| --- | --- | --- |
| `same_keyword` | 1.00 / 0.60 / 1.00 → 1.00 / 1.00 / 1.00 | 1.00 / 0.00 / 1.00 → 1.00 / 1.00 / 1.00 |
| `cross_session` | 1.00 / 0.60 / 1.00 → 1.00 / 1.00 / 1.00 | 1.00 / 0.00 / 1.00 → 1.00 / 1.00 / 1.00 |
| `state_change` | 1.00 / 0.00 / 1.00 → 1.00 / 1.00 / 1.00 | 1.00 / 1.00 / 1.00 → 1.00 / 1.00 / 1.00 |
| `old_event_date` | 0.60 / 0.60 / 0.60 → 0.60 / 0.60 / 0.60 | 0.00 / 0.00 / 0.00 → 0.45 / 0.45 / 0.45 |
| `fuzzy` | 0.30 / 0.00 / 0.189279 | 0.00 / 0.00 / 0.00 |
| `synonym` | 0.30 / 0.00 / 0.263093 | 0.00 / 0.00 / 0.00 |
| `no_evidence` | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 |

`fuzzy`、`synonym` 和 `no_evidence` 分数前后相同。四套原题对禁止来源的召回和注入断言均通过，`no_evidence` 误注入均为零。

| `memory_quality` 用例 | 修复前 | 修复后 |
| --- | --- | --- |
| `development_memory_evidence_quality` | 同关键词 6/10 | 通过 |
| `development_seven_category_history_quality` | 同关键词 6/10 | 历史证据 6/10，失败 |
| `held_out_memory_evidence_quality` | 同关键词 0/20 | 通过 |
| `held_out_seven_category_history_quality` | 同关键词 0/20 | 历史证据 9/20，失败 |

| 默认词法回放 | 原冻结 400 题 | 独立多轮 400 题 |
| --- | ---: | ---: |
| 可答题严格证据充分 | 240/240 | 240/240 |
| 固定应答正确 | 400/400 | 400/400 |
| 应弃答与澄清题误注入 | 0/160 | 0/160 |
| 未授权准备包误注入 | 0/400 | 0/400 |
| 错实体、旧值、禁止来源及竞争值误注入 | 各 0 | 各 0 |
| Recall@5、MRR、nDCG@10 | 各 1.00 | 各 1.00 |

对原冻结集的旧 Hino 回放，160 道难例的严格证据充分率提高 75.00 个百分点，分层配对 95% CI 为 [75.00, 75.00] 个百分点。固定应答正确率提高 85.75 个百分点，95% CI 为 [84.25, 87.25] 个百分点。两套生成语料的题目文件与清单哈希均与阶段五冻结记录一致。

## 应用回归

- 新增三项最小回归在生产修复前均失败，修复后通过。覆盖同关键词不同主体、来源撤回、旧项目状态、两字段同源、缺失字段、门牌号、实体切换和历史助手断言。
- 前端 48 项通过，TypeScript 检查和 Vite 构建通过。Rust 库 67 项通过、9 项忽略。
- Rust 集成 235 项通过、2 项失败、2 项忽略，退出 101。失败均为上表的原历史门槛。阶段三 `memory_jobs` 75 项通过，固定批与动态批在两个预算档的回放 JSON 与已提交结果逐项一致。阶段四观察升格、纠正与遗忘 9 项通过。阶段五迁移和隐私恢复专项 3 项通过，通用迁移另有 3 项通过。普通 API、Magpie 和已打包 SDK/CLI 的回环与仓库夹具测试均通过，包括普通 API 对带日期、直接写「入口2号门」的简写史料出站与删源检查。 [阶段三形成与预算结果](Hino-Memory-Phase3-results.json) · [阶段四回归](Hino-Memory-Phase4.md) · [阶段五迁移与隔离验收](Hino-Memory-Phase5.md)

## 复跑

从记忆工作树运行。下面的 PowerShell 变量只作用于当前会话。报告和回放日志位于本工作树的 `.local/profiles/memory/test-tmp/phase5-quality`。旧代码的分类 JSON 在各归档的 `.local/validation-2` 和 `.local/validation-3`。当前代码沿用工作树内的同名输出目录，比较时先保存副本。

```powershell
$testDir = Join-Path $PWD '.local/profiles/memory/test-tmp/phase5-quality'
New-Item -ItemType Directory -Force $testDir | Out-Null
$env:TEMP = $testDir
$env:TMP = $testDir
Remove-Item Env:HINO_MEMORY_EMBEDDING_DIR, Env:HINO_MEMORY_EMBEDDING_PYTHON, Env:HINO_PROBE_DEEPSEEK_API_KEY, Env:HINO_DEV_LEXICAL_AUDIT, Env:HINO_FORMAL_CASES, Env:HINO_FORMAL_REPLAY -ErrorAction SilentlyContinue

npm test -- --exclude '**/.local/**'
npm run check
npm run build

$env:CARGO_TARGET_DIR = (Resolve-Path 'src-tauri/target').Path
foreach ($rev in '761d4dc', '5700dcf') {
    $snapshot = Join-Path $testDir "baseline-$rev"
    $archive = Join-Path $testDir "baseline-$rev.tar"
    New-Item -ItemType Directory -Force $snapshot | Out-Null
    git archive --format=tar -o $archive $rev
    tar -xf $archive -C $snapshot
    Copy-Item dist $snapshot -Recurse -Force
    Copy-Item resources/THIRD_PARTY_NOTICES.txt "$snapshot/resources" -Force
    Copy-Item src-tauri/resources/agent-sdk/node.exe "$snapshot/src-tauri/resources/agent-sdk" -Force
    Copy-Item src-tauri/resources/agent-sdk/node_modules "$snapshot/src-tauri/resources/agent-sdk" -Recurse -Force
    cargo test --locked --offline --manifest-path "$snapshot/src-tauri/Cargo.toml" --test memory_quality --jobs 3 -- --test-threads=1 --nocapture *> (Join-Path $testDir "$rev.log")
    if ($LASTEXITCODE -ne 101) { throw "Unexpected baseline exit for $rev" }
}
foreach ($suite in 'validation-2', 'validation-3') {
    foreach ($split in 'dev', 'blind') {
        $before = Get-Content "$testDir/baseline-761d4dc/.local/$suite/quality-$split.json" -Raw | ConvertFrom-Json
        $entry = Get-Content "$testDir/baseline-5700dcf/.local/$suite/quality-$split.json" -Raw | ConvertFrom-Json
        if ((ConvertTo-Json -Depth 8 -Compress $before.categories) -cne (ConvertTo-Json -Depth 8 -Compress $entry.categories)) {
            throw "Baseline scores differ for $suite $split"
        }
    }
}

cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_quality --jobs 3 -- --test-threads=1 --nocapture
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_phase2 --jobs 3 -- --test-threads=1 --nocapture
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test '*' --no-fail-fast --jobs 3 -- --test-threads=1 --nocapture
```

按阶段四 Windows 清单流程将当前候选的库测试二进制复制为 `$win`，然后为副本嵌入 Common Controls v6。运行库测试后，按阶段五复跑段生成 `$frozen`、`$audit` 并验证旧 Hino 回放哈希。两个测试均使用原评分器。 [库测试清单命令](Hino-Memory-Phase4.md#回归复跑与日志) · [冻结回放与评分命令](Hino-Memory-Phase5.md#复跑)

```powershell
& $win --test-threads=1 --nocapture
& $win --exact 'memory::jobs::phase3_replay::phase3_fixed_and_adaptive_use_identical_load_and_budget' --nocapture
```

## 剩余发布门槛

- 阶段二原正式验收与原历史证据门槛仍阻断发布。BGE 维持默认关闭，原性能和资源未通过项及后续优化与复验另行处理。
- 生产工件的启动前撤回重放、维护排空和切换回滚，实际备份保护与轮换，真实 Agent 副本清理、日志介质故障和未知独立同义改写仍待验证。真机应用标识与数据隔离、独立中文盲评、参考机资源、真实模型质量与成本也待正式验收。
- 本轮仅使用合成数据、仓库夹具和回环端点。真实聊天、真实 Magpie 网关和付费调用分别需要批准。
