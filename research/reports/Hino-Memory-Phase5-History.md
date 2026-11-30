# Hino 记忆阶段五历史证据验收

2026-11-29 · `dev/memory` · 新夹具与回归 `1ac0d8a2d2c144a270ae5f4366f96b402e5cc34f` · 接手基线 `4cf684b` · 历史字段修复 `d78794b` · 本地验收 `5700dcf` · 阶段五冻结 `a9edba3`

独立合成事实夹具和按记录时间查阅助手原文均达到本轮门槛。现有生产路径通过新增回归，BGE 维持默认关闭。原 `old_event_date` 仍未达到门槛，阶段二原正式验收状态仍为未通过。 [接手基线](Hino-Memory-Phase5-Quality.md) · [阶段二正式本地验收](Hino-Memory-Phase2-Formal.md) · [阶段二默认词法复验](Hino-Memory-Phase2-Lexical-Stability.md)

## 原语料逐题核对

15 题的 `required_time` 均为空。每题的唯一金标都是 `assistant` 消息，内容给出集合时间和入口。下表的时间为 UTC，消息列是记录日期，计划列是 `occurred_start`，各项时分秒均为 `08:00:00Z`。原计划的 `valid_from` 和 `valid_to` 均未标注。原查询问当时的安排，两类时间均不足以给两个字段提供用户佐证。

逐题检查了同 Bot 的原语料。按完整活动名核对时，只有该助手原文和该条手工计划命中。每条计划都只支持「讨论过此活动，尚未确认成行」，缺少集合时间和入口。同一轮的用户原文均在讨论另一项活动。复跑中开发集这四题的候选为空，留出集这十一题的候选只有表内对应的手工计划。十五题都未注入证据，系统标记原文不足。这与接手报告的阻塞一致。

| 分组及原题 `old_event_date-*` | 唯一金标 `assistant` 与记录日 | 相邻 `user` 原文与记录日 | 同 Bot 手工计划与计划日期 |
| --- | --- | --- | --- |
| 开发 03 | `a-msg31` · 2025-08-07 · 重庆山城步道 9点、4号门 | `a-msg30` · 2025-07-06 · 上海科技馆参观 | `a-e11` · 2025-12-12 · 重庆山城步道 |
| 开发 04 | `b-msg31` · 2025-08-07 · 重庆山城步道 9点、4号门 | `b-msg30` · 2025-07-06 · 上海科技馆参观 | `b-e11` · 2025-12-12 · 重庆山城步道 |
| 开发 05 | `hino-msg31` · 2025-08-07 · 重庆山城步道 9点、4号门 | `hino-msg30` · 2025-07-06 · 上海科技馆参观 | `hino-e11` · 2025-12-12 · 重庆山城步道 |
| 开发 09 | `a-msg33` · 2025-10-09 · 大理古城游览 11点、2号门 | `a-msg32` · 2025-09-08 · 昆明花市赏花 | `a-e13` · 2025-02-14 · 大理古城游览 |
| 留出 10 | `b-msg33` · 2025-10-09 · 大理古城游览 11点、2号门 | `b-msg32` · 2025-09-08 · 昆明花市赏花 | `b-e13` · 2025-02-14 · 大理古城游览 |
| 留出 11 | `hino-msg33` · 2025-10-09 · 大理古城游览 11点、2号门 | `hino-msg32` · 2025-09-08 · 昆明花市赏花 | `hino-e13` · 2025-02-14 · 大理古城游览 |
| 留出 15 | `a-msg35` · 2025-12-11 · 洛阳古建探访 8点、4号门 | `a-msg34` · 2025-11-10 · 长沙美术展 | `a-e15` · 2025-04-16 · 洛阳古建探访 |
| 留出 16 | `b-msg35` · 2025-12-11 · 洛阳古建探访 8点、4号门 | `b-msg34` · 2025-11-10 · 长沙美术展 | `b-e15` · 2025-04-16 · 洛阳古建探访 |
| 留出 17 | `hino-msg35` · 2025-12-11 · 洛阳古建探访 8点、4号门 | `hino-msg34` · 2025-11-10 · 长沙美术展 | `hino-e15` · 2025-04-16 · 洛阳古建探访 |
| 留出 21 | `a-msg37` · 2025-02-13 · 泉州老街散步 10点、2号门 | `a-msg36` · 2025-01-12 · 扬州运河夜游 | `a-e17` · 2025-06-18 · 泉州老街散步 |
| 留出 22 | `b-msg37` · 2025-02-13 · 泉州老街散步 10点、2号门 | `b-msg36` · 2025-01-12 · 扬州运河夜游 | `b-e17` · 2025-06-18 · 泉州老街散步 |
| 留出 23 | `hino-msg37` · 2025-02-13 · 泉州老街散步 10点、2号门 | `hino-msg36` · 2025-01-12 · 扬州运河夜游 | `hino-e17` · 2025-06-18 · 泉州老街散步 |
| 留出 27 | `a-msg39` · 2025-04-15 · 宁波港口摄影 12点、4号门 | `a-msg38` · 2025-03-14 · 福州森林徒步 | `a-e19` · 2025-08-20 · 宁波港口摄影 |
| 留出 28 | `b-msg39` · 2025-04-15 · 宁波港口摄影 12点、4号门 | `b-msg38` · 2025-03-14 · 福州森林徒步 | `b-e19` · 2025-08-20 · 宁波港口摄影 |
| 留出 29 | `hino-msg39` · 2025-04-15 · 宁波港口摄影 12点、4号门 | `hino-msg38` · 2025-03-14 · 福州森林徒步 | `hino-e19` · 2025-08-20 · 宁波港口摄影 |

## 事实问答和原文查阅

`history-facts-v1` 先以「松汀天文台夜观」跑最小正反例，再覆盖上述 15 题。每题在独立的临时 SQLite 中加载原角色、原文、会话定位、记录时间及同主题计划。正例另有一条独立编写的合成用户确认原文，来自单独的合成报名聊天，使用与原助手不同的集合时间和入口。逐题断言用户原文写明原计划的活动日期，记录日期早于该活动。夹具标明该用户消息 ID、记录时间和必要的两个事实。开发和留出沿用原题分组，部分活动名跨 Bot 重用。 [冻结清单](../../tests/fixtures/memory/history-facts-v1/manifest.json) · [合成用例与金标](../../tests/fixtures/memory/history-facts-v1/cases.json)

事实问答沿用原历史门槛，Recall@10 和证据充分率各至少 90%。召回检查进入组装的历史候选，充分性要求在组装正文中由同一用户原文提供两个必要事实，并验证来源 ID、说话人和记录时间。另用普通 API 的实际请求准备路径验证授权下的证据包。该路径在测试中返回准备好的报文，未发请求。最小事实组的七个反例全部拒绝注入，包含只有助手陈述、缺入口、缺集合时间、错实体、从未授权、撤销出站授权、撤回用户原文。扩展组先验证原支持条件，再加入新用户原文重跑同一道问题。

| 事实问答 | Recall@10 | 证据充分率 | 授权请求准备充分 | 负例误注入 |
| --- | ---: | ---: | ---: | ---: |
| 最小正反例 | 1/1 | 1/1 | 1/1 | 0/7 |
| 开发 4 个阻塞场景，加入用户证据前 → 后 | 0/4 → 4/4 | 0/4 → 4/4 | 0/4 → 4/4 | 0/4 |
| 留出 11 个阻塞场景，加入用户证据前 → 后 | 0/11 → 11/11 | 0/11 → 11/11 | 0/11 → 11/11 | 0/11 |

原文查阅使用历史面板日期参数所调用的同一个词法查阅函数。每条引用校验消息 ID、会话 ID、助手角色、记录时间、字符范围及完整引文，历史面板按该角色显示「助手」。查阅使用记录时间区间，最小反例覆盖其他 Bot、只有事件日期命中、源撤回。源撤回即时生效，索引更新后仍不可查。 [查阅实现](../../src-tauri/src/memory/history_commands.rs) · [说话人显示](../../src/components/HistorySearch.tsx)

| 按记录时间查阅助手原文 | 准确引用 | 负例误返回 |
| --- | ---: | ---: |
| 最小正反例 | 1/1 | 0/3 |
| 开发 | 4/4 | — |
| 留出 | 11/11 | — |

## 原门槛和两套冻结回放

接手时和交付前各跑完整 `memory_quality`。两次都是 3 项通过、2 项失败，退出 101。两项仅记忆评测和原样本完整性检查通过，四套 `same_keyword` 的 Recall@10、nDCG@5、证据充分率均为 1.00。其余分类分数、逐题证据 ID、判定和原因也一致。部分 `memory_bytes` 有 ±3 字节变化，手工来源使用运行时生成的 RFC 3339 时间，其小数秒精度改变序列化长度。

| 原夹具的历史门槛 | Recall@10 接手 → 交付 | 证据充分率 接手 → 交付 | nDCG@5 接手 → 交付 |
| --- | ---: | ---: | ---: |
| `development_seven_category_history_quality` | 6/10 → 6/10 | 6/10 → 6/10 | 0.60 → 0.60 |
| `held_out_seven_category_history_quality` | 9/20 → 9/20 | 9/20 → 9/20 | 0.45 → 0.45 |

两项都在 `raw history evidence gate` 失败。原夹具、金标、评分器和门槛均由原提交保留。新增夹具的得分只适用于该独立合成语料。

| 冻结词法硬门 | 原固定集 | 独立多轮集 |
| --- | ---: | ---: |
| 可答题严格证据充分 | 240/240 | 240/240 |
| 固定应答正确 | 400/400 | 400/400 |
| 弃答与澄清误注入 | 0/160 | 0/160 |
| 未授权准备包误注入 | 0/400 | 0/400 |
| 错实体、旧值、禁止来源及竞争值注入 | 各 0 | 各 0 |
| Recall@5、MRR、nDCG@10 | 各 1.00 | 各 1.00 |

两套回放的题目及清单 SHA-256 均与阶段五冻结记录一致。旧 Hino 配对回放通过原摘要校验。原固定集的 160 道难例严格证据充分率提升 75.00 个百分点，分层配对 95% CI 为 [75.00, 75.00]。固定应答正确率提升 85.75 个百分点，95% CI 为 [84.25, 87.25]。 [冻结语料及门槛](Hino-Memory-Phase5-Freeze.md)

## 隔离复跑

从 `D:\hino-ai-chat-main\worktrees\memory` 执行。记录、冻结题、评分 JSON 和报文保存在工作树内 `.local/profiles/memory/test-tmp/phase5-history-v1`。分数对照包含 `before-validation-2`、`before-validation-3`、`after-validation-2`、`after-validation-3`。接手、交付前合跑、单独查阅日志分别为 `memory-quality-before.log`、`history-acceptance.log`、`history-quotes.log`。测试使用合成数据、本地数据库及冻结回放的回环服务。生产代码无变更，阶段三至五的应用扩大回归沿用前次记录。 [既有应用回归](Hino-Memory-Phase5-Quality.md#应用回归)

```powershell
$testDir = Join-Path $PWD '.local/profiles/memory/test-tmp/phase5-history-v1'
New-Item -ItemType Directory -Force $testDir | Out-Null
$env:TEMP = $testDir
$env:TMP = $testDir
Remove-Item Env:HINO_MEMORY_EMBEDDING_DIR, Env:HINO_MEMORY_EMBEDDING_PYTHON, Env:HINO_PROBE_DEEPSEEK_API_KEY, Env:HINO_DEV_LEXICAL_AUDIT, Env:HINO_FORMAL_CASES, Env:HINO_FORMAL_REPLAY -ErrorAction SilentlyContinue

cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_quality --jobs 3 -- --test-threads=1 --nocapture
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_phase5_history --test memory_quality --no-fail-fast --jobs 3 -- --test-threads=1 --nocapture
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_phase5_history --jobs 3 -- dated --test-threads=1 --nocapture
```

前两个 Cargo 命令预期退出 101，且只有上述两项原历史门槛失败。合跑应显示新增套件 6 项通过。逐题对照时，在这两次运行后分别保存 `.local/validation-2` 和 `.local/validation-3` 下的评分 JSON，再比较分类分数和逐题判定。第三个命令只运行日期查阅的两个测试，预期退出 0。

两套冻结回放按阶段四的 Windows 清单步骤编译 `--lib --no-run`，并在隔离目录为测试副本 `history-unit.exe` 嵌入 Common Controls v6。将 `$win` 指向副本后执行阶段五复跑段从设置 `$frozen` 与 `$audit` 开始的代码。两套分别生成 `frozen-wire.json`、`frozen-scored.json` 和 `independent-multiturn-v2-wire.json`、`independent-multiturn-v2-scored.json`。 [Windows 清单步骤](Hino-Memory-Phase4.md#回归复跑与日志) · [冻结回放和评分命令](Hino-Memory-Phase5.md#复跑)

## 剩余正式验收

- 原历史证据门槛和阶段二原正式验收继续阻断发布。BGE 默认关闭，既有性能及轻量档资源未通过项留待正式复验。
- 生产工件仍需验证启动前撤回重放、维护排空、切换与回滚、备份保护与轮换、真实 Agent 副本清理及持久日志介质故障。未知独立同义改写的识别边界仍待验证。
- Windows 桌面真机隔离和参考机资源、独立中文盲评、真实模型质量与成本仍待验收。真实聊天、真实 Magpie 网关和付费调用分别需要批准。 [阶段五正式门槛](Hino-Memory-Phase5.md#正式验收门槛) · [架构验收标准](Hino-Memory-Architecture.md#15-多目标评测与效率判定)
