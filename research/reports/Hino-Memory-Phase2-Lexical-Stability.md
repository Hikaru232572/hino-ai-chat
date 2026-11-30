# Hino 记忆阶段二默认词法稳定性复验

2026-11-29 · `dev/memory` · 对照 `de591d8`

**默认词法达到本轮本地质量门，可作为阶段三的本地默认基线。** 阶段二原正式验收结论仍为未通过，BGE 继续默认关闭，先前未通过的 BGE 性能和轻量档结论继续适用。本轮停在阶段三入口。 [阶段二原验收记录](Hino-Memory-Phase2-Default-Recheck.md)

## 修复范围

- 原 10 道弃答及独立多轮集中的 80 道弃答已由词法召回正确候选。修复前，句法规则把后续字段或动作拼进实体名，证据裁决随后拒绝了正确候选。现在用已核实的同 Bot 主题约束实体边界，已匹配到的分馆、分站等可区分后缀继续参与匹配。开发回归同时覆盖已知西馆、未知东馆和字面名称不同的机构。
- 具体字段的值由正文证明。事实和历史摘录都检查所问字段，已识别的通用字段类型仍需满足问题中的具体限定。收件标记、办公地址、巡检人员和没有给出字段值的近轮陈述分别有开发反例。合法近轮陈述仍可进入普通会话上下文。历史原文查找、已核实的邻接证据组和来源资格检查沿用原入口。
- 默认配置没有启动 embedding 工作器。复验使用独立内存 SQLite、合成语料和本机回环 HTTP。网关调用、真实聊天、付费调用和桌面资源测量沿用既有审批边界。

## 结果

| 指标 | 原固定集（修复前 → 复验） | 独立多轮集（修复前 → 复验） |
| --- | ---: | ---: |
| 可答题证据严格充分 | 230/240 → 240/240 | 160/240 → 240/240 |
| 可答题漏召回 | 10/240 → 0/240 | 80/240 → 0/240 |
| 无证据误注入（门槛 ≤2%） | 0/40 → 0/40 | 25/100 → 0/100 |
| 所有应弃答或澄清题的证据误注入 | 0/160 → 0/160 | 65/160 → 0/160 |
| 歧义题回环澄清 | 40/40 → 40/40 | 20/20 → 20/20 |
| 固定应答判分正确 | 390/400 → 400/400 | 295/400 → 400/400 |

原固定 10 道和独立多轮 80 道原问均恢复正确来源。独立集中的 25 道同实体错字段和 40 道合法背景误标全部停止入包。60 道歧义题保留多个内部候选，实际回环请求均无答案证据。核对了两套各 400 道的出站证据和未授权准备包，错实体、错时点旧值、撤回来源、跨 Bot 来源及无授权来源均为 0。66 项核心单元测试及 104 项集成测试通过，包含实际普通 API 回环请求、撤回竞态、回环 Magpie 及打包 Claude SDK/CLI。

按 §15.2–15.3 的既有口径，原固定集 160 道预定义难例相对旧 Hino 回放的严格证据充分率提升 75.00 个百分点，10,000 次分层配对 bootstrap 的 95% CI 为 [75.00, 75.00] 个百分点，超过 +10 个百分点且区间下界大于 0 的门槛。精确与当前状态两组充分率较 `de591d8` 的变化分别为 0 和 +12.50 个百分点，配对区间下界分别为 0 和 +2.50，均高于 −2 个百分点。独立集刻意覆盖前轮故障与边界，区间和通过状态限于冻结合成语料与固定应答。开放领域改写和线上模型回答仍在本轮验证范围之外。 [既有质量门槛](Hino-Memory-Architecture.md#152-指标初始门槛与时效) · [机器可读结果](Hino-Memory-Phase2-Lexical-Stability-results.json)

## 语料与复现

原固定集保持 400 道和 SHA-256 `1cf7cb854309ed1147fe12781dc28337aa947c7e43e44152f0b8876f8605d21f`。独立多轮集沿用上一轮冻结内容，SHA-256 为 `e74cc2627de87d24055e6834075912a0189fee384d6cc4cba8279d03b344090d`。每个独立样本有两个或三个已经完成的近轮，旧轮按当时未获聊天记忆授权的策略落库。另取原固定集中的 10 道原问与 10 道边界对照定位修复。对照题不进入固定集或多轮集分母。

命令在 `D:\hino-ai-chat-main\worktrees\memory` 的 `dev/memory` 执行。测试原始输出留在 `.local/profiles/memory/data/phase2-lexical-stability`。证据评分使用回环请求中的来源编号和原有固定应答器，歧义题另核对回环实际返回澄清。两套语料都在授予聊天用途权限前检查准备包没有历史或记忆来源。

~~~~powershell
git rev-parse --show-toplevel
git branch --show-current
git --no-optional-locks status --short --branch
git merge-base --is-ancestor de591d8 HEAD

$env:TEMP = Join-Path $PWD '.local/profiles/memory/test-tmp'
$env:TMP = $env:TEMP
Remove-Item Env:HINO_MEMORY_EMBEDDING_DIR, Env:HINO_MEMORY_EMBEDDING_PYTHON -ErrorAction SilentlyContinue
$frozen = Join-Path $PWD '.local/phase2-formal/frozen'
$audit = Join-Path $PWD '.local/profiles/memory/data/phase2-lexical-audit'
$out = Join-Path $PWD '.local/profiles/memory/data/phase2-lexical-stability'
python -IB tools/memory-phase2-lexical-multiturn.py $audit --fixed (Join-Path $frozen 'cases.jsonl')
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test context --test memory_phase2 --test memory_history --test memory_retrieval --test memory_foundation --test migration --test agent_memory_boundary -- --test-threads=1
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib --no-run --jobs 1 --message-format=json
~~~~

从 Cargo JSON 中取 `target.name=hino_chat_core` 且 `profile.test=true` 的可执行文件，复制到 `$env:TEMP`，将 Common Controls v6 清单嵌入副本，再令 `$win` 指向该副本。 [Windows 清单流程](../../docs/superpowers/plans/2026-11-28-memory-stage1-dispatch.md#验证边界)

~~~~powershell
$env:HINO_DEV_LEXICAL_AUDIT = '1'
& $win --test-threads=1
foreach ($name in @('original-controls', 'frozen', 'independent-multiturn-v2')) {
    $fixture = if ($name -eq 'frozen') { $frozen } else { Join-Path $audit $name }
    $env:HINO_FORMAL_CASES = Join-Path $fixture 'cases.jsonl'
    $env:HINO_FORMAL_REPLAY = Join-Path $out "$name-wire.json"
    & $win --exact 'memory::embedding::phase2_formal::phase2_formal_default_replay' --ignored --nocapture --test-threads=1
}
python -IB tools/memory-phase2-formal-score.py $frozen (Join-Path $out 'frozen-scored.json') .local/phase2-formal/legacy-app.json (Join-Path $out 'frozen-wire.json')
python -IB tools/memory-phase2-formal-score.py (Join-Path $audit 'independent-multiturn-v2') (Join-Path $out 'independent-scored.json') (Join-Path $out 'independent-multiturn-v2-wire.json')
~~~~
