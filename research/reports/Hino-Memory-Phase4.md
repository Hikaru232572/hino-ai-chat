# Hino 记忆阶段四本地验收

2026-11-29 · `dev/memory` · 入口 `ab83b04`

## 预设用例

依据架构 §7.4、§10、§12、§15.2。只使用合成 SQLite、回环 HTTP 和仓库夹具。

| 用例 | 合格标准 |
| --- | --- |
| 跨会话目标 | 同一 Bot、同一项目，两次可独立归属的第一人称目标陈述，事件家族、会话和记录日均不同。第一个证据时保持待定。两个证据时只提供限域归纳，标注意向及两条合法根。普通聊天实际回环请求须符合相同证据门槛。 |
| 反例与演进 | 同范围明确否认、强冲突立即停止提供旧归纳。明确发生变化时关闭旧阶段，只在合格历史查证中可用。不同场景的证据仅在本范围适用，模糊措辞保持待定。 |
| 思考方式与价值取向 | 各需三个符合独立门槛的决策场景。比较选项只支持相应决策方式。优先考虑可维护性只支持相应场景。临时脚本的交付例外不得生成普遍价值结论。 |
| 重复与未发生 | 同一事件在多个会话重述、同日多条、助手回声、假设或有条件的计划均不得凑足证据。目标在问是否已经完成时不得作为完成凭据。 |
| 隔离与撤回 | 同名项目在另一 Bot 独立计数。编辑或忘记根来源后，旧观察的检索、已准备请求和派生助手回声失效。SQLite 重开及索引重建不得恢复旧证据。剩余证据满足原门槛时重新证明。 |

## 复跑

```powershell
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_phase4 --jobs 3 -- --test-threads=1 --nocapture
```

## 实现与裁决

- 在原有已授权形成窗口成功提交时读取修订固定的第一人称证据，与原收据和连续水位同事务落盘。归纳采用本地规则，沿用阶段三的队列、预算、用途授权和出站审计。归纳没有额外模型调用。
- 目标意向至少需要两条支持，思考方式与价值取向各需三条。每条证明的会话、UTC 记录日及规范化事件名须互异。事件名相同或属于已知写法别名的重复只算一个家族。组合搜索检查最早的至多 128 条不同候选。证据不足时，SQLite 只保存带源修订的候选和复核状态，聊天拿不到观察。
- 范围限定在明确指名的项目或其临时脚本等场景。观察使用固定表达，附共同组成证明的原始消息引用和各自的记录时间。仅在问题明确点名适用范围并询问相应侧面时使用。单场景提问走原证查证。普通 API、Magpie 聊天及 Agent 补查沿用同一资格核验，提供给模型的观察带归纳类型和支持等级。目标额外标记意向并排除完成类问题。
- 同范围的明确否认或冲突陈述在聊天提交时暂停已有观察及其助手回声，待原形成事务复核。明确否认撤回原归纳。用户明确改变已知目标时，关闭该目标阶段，旧观察仅供合格历史查证。无关目标的变化不裁决当前目标。弱反例保留原证，集合观察继续限于总体适用范围。冲突尚未解决时保持待核，解除后需要门槛数量的新独立支持。
- 编辑、来源遗忘及直接遗忘沿用带 Bot 作用域的证据链和发送前复验。失去任一共同证据后原证明立即失效。编辑修复或来源移除后可从其他合法证据重新证明。直接遗忘写入已知内容限制，可阻止由新消息重建同一确定表达。已有助手回声不能成为检索、近期对话或后台形成的依据。人工纠正与确认继续使用既有版本和用户保护机制。

## 本地证据和边界

测试应答器回传确定的组织提案和聊天增量。它刻意注入了将目标写成已完成、将决策行为写成性格的提案，并在成功召回后回显观察，用于验证后续撤回。观察的语义范围由本地规则确认。固定语料只能测量该规则覆盖内的错误升格和撤回后误用，开放自然语言、未知同义改写及真实模型答复正确性仍待独立评测。

本阶段选择保守的中文场景语句和有限侧面作为首版。合格的已知形式包括具名场景里的当前目标、先比较选项再决定，以及优先考虑可维护性或交付速度。歧义、引用、假设和缺少可核对场景的陈述不参与自动升格。长期目标与反例按已知范围和可复算顺序处理。复杂条件的语义复核、开放式因果归纳及付费消歧保留给独立消融评测。

桌面界面未启动，未验证应用标识及 WebView2 运行目录。真实聊天、真实 Magpie 网关、付费请求、真实费用和模型语义能力均未执行。BGE 默认关闭，优化与复验暂缓。

## 回归复跑与日志

从记忆工作树运行，使用独立的临时目录。库测试清单只嵌入测试副本。生产程序和线上数据无需启动。

~~~powershell
$testDir = Join-Path $PWD '.local/profiles/memory/test-tmp/phase4'
New-Item -ItemType Directory -Force $testDir | Out-Null
$env:TEMP = $testDir
$env:TMP = $testDir
Remove-Item Env:HINO_MEMORY_EMBEDDING_DIR, Env:HINO_MEMORY_EMBEDDING_PYTHON -ErrorAction SilentlyContinue
npm test -- --exclude '**/.local/**'
npm run build
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test '*' --no-fail-fast --jobs 3 -- --test-threads=1 --nocapture
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib --no-run --jobs 1 --message-format=json > (Join-Path $testDir 'phase4-unit-build.jsonl')

$manifest = Join-Path $testDir 'common-controls.manifest'
Set-Content -LiteralPath $manifest -Encoding ascii '<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency></assembly>'
$artifact = Get-Content (Join-Path $testDir 'phase4-unit-build.jsonl') |
    ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { $_.target.name -eq 'hino_chat_core' -and $_.profile.test -and $_.executable } |
    Select-Object -Last 1
$win = Join-Path $testDir 'phase4-unit.exe'
Copy-Item -LiteralPath $artifact.executable -Destination $win
$mt = Get-ChildItem 'C:/Program Files (x86)/Windows Kits/10/bin' -Filter mt.exe -Recurse |
    Where-Object FullName -match '\\x64\\' | Sort-Object FullName | Select-Object -Last 1 -ExpandProperty FullName
& $mt -nologo -manifest $manifest "-outputresource:$win;#1"
& $win --test-threads=1 --nocapture
~~~

默认词法回放复用阶段二冻结夹具。夹具路径及生成方式见 [阶段二默认词法复验](Hino-Memory-Phase2-Lexical-Stability.md#语料与复现)。

~~~powershell
$env:HINO_DEV_LEXICAL_AUDIT = '1'
$frozen = Join-Path $PWD '.local/phase2-formal/frozen'
$independent = Join-Path $PWD '.local/profiles/memory/data/phase2-lexical-audit/independent-multiturn-v2'
$lexicalTest = 'memory::embedding::phase2_formal::phase2_formal_default_replay'
foreach ($item in @(@('frozen', $frozen), @('independent-multiturn-v2', $independent))) {
    $name, $fixture = $item
    $env:HINO_FORMAL_CASES = Join-Path $fixture 'cases.jsonl'
    $env:HINO_FORMAL_REPLAY = Join-Path $testDir "$name-wire.json"
    & $win --exact $lexicalTest --ignored --nocapture --test-threads=1
    python -IB tools/memory-phase2-formal-score.py $fixture (Join-Path $testDir "$name-scored.json") $env:HINO_FORMAL_REPLAY
}
~~~

原始日志及评分输出位于 `.local/profiles/memory/test-tmp/phase4`。

## 验收结果

| 侧面 | 错误升格 | 暂停或撤回后使用 |
| --- | --- | --- |
| 跨会话目标 | 门槛、重复、跨 Bot、假设和助手回声检查点均为 0。恶意完成提案保持待定，完成类回环请求收到 0 条目标观察。 | 纠正、当前轮冲突、编辑、遗忘、重启和索引重建后，10 次回环请求均未提供被撤回或已结束的目标观察。提前准备的旧请求复验失败。明确历史查证仍获准读取结束阶段。 |
| 思考方式 | 未达三条门槛的 2 个检查点均未升格。虚构性格提案保持待定。 | 弱反例的具名场景查询收到 0 条总体观察。 |
| 价值取向 | 未达三条门槛的 2 个检查点均未升格。错项目及临时脚本问题未带入原观察。 | 同范围明确否认后的回环请求收到 0 条被撤回观察，思考方式归纳仍可用。 |

- 阶段四专项 9 项通过。直接遗忘之后，来自新事件的同值支持也未再生成已忘观察。未授权回环未发送观察。选中合法证据的普通 API 回环保留出站审计，撤回后的旧准备包复验被拒绝。
- 前端 48 项通过，TypeScript 及 Vite 构建通过。Rust 库测试 67 通过、9 忽略，集成测试 227 通过、4 失败、1 忽略。合成数据迁移、聊天、Bot 人格、历史、插件、回环 Magpie 和打包 SDK/CLI 回归通过。
- Rust 集成命令的退出码为 101。失败仍是 `memory_quality` 中的 `development_memory_evidence_quality`、`development_seven_category_history_quality`、`held_out_memory_evidence_quality` 和 `held_out_seven_category_history_quality`，均为 `same_keyword: injected evidence`。4 份分类分数与阶段三记录逐项一致，阶段三已在 `761d4dc` 上复现。阶段二原正式验收仍未通过，相关发布门槛继续生效。 [阶段三本地验收](Hino-Memory-Phase3.md)

- 默认词法冻结集和独立多轮集各 400 题。两套均为 240/240 可答题证据充分、400/400 固定应答正确、0/160 应弃答或澄清题误注入。授权检查均为 0/400 误注入，错实体、旧值及未知来源误注入均为 0。阶段三固定批与动态批配对用例复跑通过。

## 阶段五入口

阶段四实现与专项测试提交为 `dcecbc1`，本验收记录另随 `dev/memory` 提交。阶段四专项本地验收通过。阶段五从架构 §13 的隔离迁移、撤销与回滚演练，以及 §15 的冻结盲测和真机三路回归开始。正式发布仍受阶段二验收、阶段五冻结与迁移门槛约束。 [阶段五验收口径](Hino-Memory-Architecture.md#12-实施顺序与阶段验收)
