# Hino 记忆阶段五本地验收冻结

2026-11-29 · `dev/memory`

候选入口 `611445a38e3d4b8384108fae14c88d8b85278327`，实现 `dcecbc114b3850b912e972a62522c7bb95768ec9`。形成与预算记录 `ab83b04c1bca3d8b6c5eb8274065dd0ea1eb5951`。已知失败对照 `761d4dc203e28d3442f24036c376f976b911c72a`。默认采用现有词法检索、实体和证据资格裁决。移除 `HINO_MEMORY_EMBEDDING_DIR` 与 `HINO_MEMORY_EMBEDDING_PYTHON`，BGE 不参与本轮比较。普通 API、Magpie 与 SDK/CLI 使用现有隔离端点或仓库夹具。

## 冻结语料与复跑入口

| 合成语料 | 复建 | `cases.jsonl` SHA-256 | `manifest.json` SHA-256 |
| --- | --- | --- | --- |
| 阶段二原固定集 400 题 | `python -IB tools/memory-phase2-formal-fixture.py $frozen --seed 20261128` | `1cf7cb854309ed1147fe12781dc28337aa947c7e43e44152f0b8876f8605d21f` | `5d884c68812a9bbb50991183473adcf2b508cafef267b9ea405a98b4a6d5b7ed4` |
| 独立多轮集 400 题 | `python -IB tools/memory-phase2-lexical-multiturn.py $audit`，取 `independent-multiturn-v2` | `e74cc2627de87d24055e6834075912a0189fee384d6cc4cba8279d03b344090d` | `bfdf8991742af9b54a40cd7cb3c0df80909aec88c9e3ea718dc3f727de16f265` |

将两个目录分别设为 `$fixture`，设置 `HINO_DEV_LEXICAL_AUDIT=1`、`HINO_FORMAL_CASES=$fixture/cases.jsonl`、`HINO_FORMAL_REPLAY=$wire`。按阶段四 Windows 清单流程生成 `$win` 后复跑。

```powershell
& $win --exact 'memory::embedding::phase2_formal::phase2_formal_default_replay' --ignored --nocapture --test-threads=1
python -IB tools/memory-phase2-formal-score.py $fixture $score $wire
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_quality -- --test-threads=1 --nocapture
```

原固定集的旧 Hino 回放如用于配对，沿用原始 `legacy-app.json`，SHA-256 `a5bd8be84d8c5561908777db54e5e40538733d4ed78eea8b4896367798b3a2a0`。评分器用实际回环请求的证据来源 ID 和固定应答器，按原可答性、有效时点和 gold 标注评分，记录分母、错误类别及证据排序。比较器使用原分层配对 bootstrap。两套语料已在阶段二到四使用过，本轮复跑原盲测冻结语料，不将其作为阶段五新增独立盲评样本。 [Windows 清单与复跑](Hino-Memory-Phase4.md#回归复跑与日志)

## 预设通过标准

- 本地词法每套要求 240/240 可答题严格证据充分、400/400 固定应答正确、0/160 弃答与澄清题误注入、0/400 未授权误注入。错实体、旧值、禁止来源和竞争值误注入要求零。另保留原正式质量门及配对指标。
- `memory_quality` 允许作为本地继承失败记录的只有 `development_memory_evidence_quality`、`development_seven_category_history_quality`、`held_out_memory_evidence_quality`、`held_out_seven_category_history_quality`。四项须仍与既有分类分数相符并报 `same_keyword: injected evidence`。任何新增失败须单独定性，四项旧失败仍阻断正式发布。
- 合成迁移保留原消息、会话、配置与授权约束。校验完整性、外键、旧内容对账和投影覆盖。迁移故障在切换前可回到验证过的副本。选择器的迁移阶段和有效库同事务切换，提交前中断保持旧选择，重启可读到已提交选择。
- 恢复控制在应用打开证据出口前校验快照和隐私水位。演练撤回已记录但 SQLite 未提交、SQLite 已提交但水位尚未回报、重新打开已追平的恢复库，以及清单丢失、损坏和重放不能证明的情况。已知事实、源修订和可识别回声保持不可检索与出站，同时保留合法对照。重建与从新来源摄入同一受限内容仍有明确断言。
- 复跑阶段三固定／动态形成预算及阶段四观察、纠正与遗忘。聊天、Bot 人格、历史、插件及三路隔离回归需通过。回滚优先保留当前库中的聊天及配置，停止自动形成与可选召回。降版需要额外证明新数据和撤回均能无损重放。

正式验收继续采用架构 §12–15 的硬门、质量及真机资源门。阶段二原正式验收、生产迁移恢复、独立盲评及实测，连同分别需批准的真实聊天、真实 Magpie 网关与付费请求，均保留其原有边界。 [架构验收口径](Hino-Memory-Architecture.md#12-实施顺序与阶段验收)
