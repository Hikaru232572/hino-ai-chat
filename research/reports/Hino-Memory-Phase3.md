# Hino 记忆阶段三本地验收

2026-11-29 · `dev/memory` · 入口基线 `761d4dc`

阶段三覆盖增量形成、编辑修复和预算调度。阶段二默认词法的本地质量复验给出了本阶段入口。阶段二原正式验收仍为未通过，相关发布门槛继续生效，BGE 默认关闭，优化及复验暂缓。 [阶段二默认词法复验](Hino-Memory-Phase2-Lexical-Stability.md) · [实施顺序和验收门槛](Hino-Memory-Architecture.md#12-实施顺序与阶段验收)

## 实现口径

- 继续使用同一 SQLite 队列。形成键包含 Bot、会话、用途及授权范围、有序来源版本与摘要、窗口边界和协议版本。重入受事务和唯一索引约束。成功窗口的事务收据和连续水位一起提交，重启会换租约并保留已发生尝试的计量。
- 已完成窗口的来源编辑会先使旧证据失效，再按原范围形成新作业。编辑修复沿用原用途、当前授权和出站校验。原收据与新增内容水位保留。再次确认同一事实时，更新来源版本并撤下受影响的旧支持组。独立的情景保留各自主要证据，即使文字相同。
- 动态批以完整轮次为单位，按估算输入及预计输出收窗。普通窗口最多八个有正文的用户轮，输入软目标为保守估算 6,000，硬上限继续由模型配置裁决。尾批接续当前积压，零散 live 窗口在 23 小时 45 分进入调度，预留 15 分钟供空闲调度。已编辑窗口超出硬限时仍保留为待处理。
- 保留空闲工作器和发送前原子预留。同一 Bot 内先新聊天后回填，Bot 服务顺序跨重启保存。每日封套沿用试验前的全局 20 次请求、160,000 输入和 20,000 输出。20:00 本地时间前，将一半容量留给新聊天。能结算的字段记首次有效提供方用量，未知用量保留原预留。
- 碰到 429 时按授权路由共享退避。有效 `Retry-After` 至少等待 60 秒，缺少有效时间的 429 等到下个本地预算日。网络、服务端错误和限流共用一次自动重试上限。明确的提供方额度错误暂停，等用户处理。本地日预算不足时窗口延期到下个预算日，延期不消耗重试或请求。
- 合法空结果提交成功收据并推进相应水位。失败、延期、过期租约和截断保持各自的作业状态，有出站尝试时保留对应审计及计量。

## 故障注入

| 项目 | 验收证据 |
| --- | --- |
| 同源重入 | 四个 SQLite 连接同时入队、领租约，仅产生一个窗口和一个可提交租约。重复放入已成功来源保留同一收据。另有回填重复授权和同一收据重放回归。 |
| 编辑与去重 | 在同会话提交两个窗口后编辑第一个。仅重开其范围，旧值退出检索，第二个收据及连续水位保留。同一事实改写仍可用新来源修订召回。不同来源的三条同文情景分别保存和召回。 |
| 部分失败、重启 | 已提交首窗口，次窗口注入失败并在有保守预留时模拟中断。重开 SQLite 只恢复次窗口，旧租约失效，原预算仍计入。另校验非法结果、事务回滚、截断与合法空结果。 |
| Bot 公平 | 单个 Bot 有多会话积压时，另一 Bot 在第二次领租约获服务，重新打开数据库后仍生效。只有已授权回填的 Bot 也能轮转。 |
| 429 与预算耗尽 | 回环 429 写入一次审计和计量，同路由另一 Bot 延期，模拟时钟跨过日界后可领租约。耗尽本地请求额度后不新增尝试，跨重启保留原窗口，在下一预算日恢复可领取。输入和输出上限另有回归。合成时钟另验证 20:00 回填余量释放。 |

## 固定批与动态批配对回放

夹具 `phase3-formation-v1` 含两个 Bot、五个会话和 37 个合成轮次。金标有 25 条事实、9 条情景和 3 个应为空的普通轮次。两组共享数据库结构、到达顺序、模型输出上限、授权路由、预留规则和相同观察时点。固定批最多四轮，仍服从硬输入限制。动态批使用生产策略。各组在同一回环接口调用按来源 ID 返回金标的确定性应答器。它验证排程、持久化、证据资格及检索，模型语义质量和真实报价留待批准后的独立评测。

每个模拟调度拍为 15 秒，最后一拍在 240 秒开始，观察至该拍结束。延迟为从合成来源提交到成功窗口结束的逻辑时间，仅统计最终通过证据校验且能词法召回的条目。预算紧张组预占了当日 16 次请求，仍可用 4 次，观察结束时保留尚未消化的轮次。账本用量来自回环应答的模拟 token。成本单位为输入 token 加四倍输出 token，实际费用为零。

| 当日可用请求 | 策略 | 事实 | 情景 | 有证据精度 | 请求 | 模拟输入 / 输出 | 模拟成本 | 形成 p50 / p95 | 未处理轮次 | 合法空 / 执行失败 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 20 | 固定批 | 25/25 | 9/9 | 34/34 | 11 | 17,871 / 3,785 | 33,011 | 60 秒 / 90 秒 | 0 | 1 / 0 |
| 20 | 动态批 | 25/25 | 9/9 | 34/34 | 16 | 28,496 / 3,960 | 44,336 | 45 秒 / 165 秒 | 0 | 1 / 0 |
| 4 | 固定批 | 12/25 | 4/9 | 16/16 | 4 | 5,328 / 1,740 | 12,288 | 30 秒 / 60 秒 | 21 | 0 / 0 |
| 4 | 动态批 | 17/25 | 6/9 | 23/23 | 4 | 6,121 / 2,440 | 15,881 | 30 秒 / 60 秒 | 14 | 0 / 0 |

完整预算组的 34 条应记证据均在 24 小时内形成并可召回。动态批在短轮次突发时吞吐更高，四次请求组多保留 7 条证据。在完整预算组，长轮次的保守输出估算使动态批更早收窗，模拟成本增加 34.3%，p95 延长 75 秒。该夹具给出当前策略的成本和时效取舍。 [机器可读回放结果](Hino-Memory-Phase3-results.json)

## 复现与本地回归

命令在 `D:\hino-ai-chat-main\worktrees\memory` 执行。桌面无需启动。本地开发测试只使用回环接口、合成 SQLite 与仓库夹具。

~~~~powershell
git rev-parse --show-toplevel
git branch --show-current
git status --short --branch
git merge-base --is-ancestor 761d4dc HEAD

$testDir = Join-Path $PWD '.local/profiles/memory/test-tmp'
New-Item -ItemType Directory -Force $testDir | Out-Null
$env:TEMP = $testDir
$env:TMP = $testDir
Remove-Item Env:HINO_MEMORY_EMBEDDING_DIR, Env:HINO_MEMORY_EMBEDDING_PYTHON -ErrorAction SilentlyContinue
npm test
npm run build
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test '*' --no-fail-fast --jobs 3 -- --test-threads=1
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib --no-run --jobs 1 --message-format=json > (Join-Path $testDir 'phase3-unit-build.jsonl')
~~~~

库测试沿用本机 Windows Common Controls v6 清单流程。用 Cargo JSON 的 `target.name=hino_chat_core`、`profile.test=true` 和 `executable` 找到测试程序。复制到隔离临时目录，仅对副本用 Windows SDK `mt.exe` 嵌入清单，再运行以下命令。stdout 中的 `PHASE3_REPLAY` 为配对结果。 [Windows 清单流程](../../docs/superpowers/plans/2026-11-28-memory-stage1-dispatch.md#验证边界)

~~~~powershell
& $win --test-threads=1 --nocapture
& $win --exact 'memory::jobs::phase3_replay::phase3_fixed_and_adaptive_use_identical_load_and_budget' --nocapture
~~~~

- `npm test` 通过 48 项。`npm run build` 完成 TypeScript 检查、前端构建和第三方通知生成。
- Rust 库测试 67 通过、9 忽略，其中包含固定批与动态批配对回放、插件运行和隔离数据迁移。Rust 集成测试 218 通过、4 失败、1 忽略，阶段三新增的 11 项全部通过。聊天、Bot 人格、历史、回环 Magpie 和打包 SDK/CLI 的隔离回归通过。
- 4 项失败均来自旧 `memory_quality` 夹具，测试名为 `development_memory_evidence_quality`、`development_seven_category_history_quality`、`held_out_memory_evidence_quality` 和 `held_out_seven_category_history_quality`。它们在 `761d4dc` 上也均触发 `same_keyword: injected evidence`。基线与本提交的 4 份分类分数逐项一致，旧门槛保留。
- 默认词法原固定集与独立多轮集各 400 题，分别为 240/240 可答题证据充分、400/400 固定应答正确、0/160 应弃答或澄清题误注入。两个回环回放均核对未授权准备包、错实体、旧值和来源资格，异常计数均为 0。

基线复跑从 `git archive 761d4dc` 取源码，解包到本工作树的 `.local/profiles/memory/test-tmp/phase3-baseline-761d4dc`，并复制本地构建所需的前端和 SDK 资源。命令使用该副本的 Cargo 清单，并复用记忆工作树的 Cargo 构建缓存。

~~~~powershell
$env:CARGO_TARGET_DIR = (Resolve-Path 'src-tauri/target').Path
$baselineManifest = Join-Path $testDir 'phase3-baseline-761d4dc/src-tauri/Cargo.toml'
cargo test --locked --offline --manifest-path $baselineManifest --test memory_quality --jobs 3 -- --test-threads=4
~~~~

默认词法按阶段二记录中的 `HINO_DEV_LEXICAL_AUDIT=1` 流程，使用 `phase2_formal_default_replay` 和 `tools/memory-phase2-formal-score.py`，沿用 `frozen` 与 `independent-multiturn-v2`。原始测试日志、回放和评分输出留在隔离的 `.local/profiles/memory/test-tmp`。 [默认词法复现命令](Hino-Memory-Phase2-Lexical-Stability.md#语料与复现)

## 阶段四入口

阶段三实现与测试提交为 `930757a`。本验收记录及机器可读结果另随同分支提交。阶段三专项本地验收通过。

阶段四从架构 §7.4 的认知证据门槛和 §12 的观察升格、反例及遗忘传播验收开始。本次停在该入口。阶段三本地覆盖限于合成回放、隔离迁移及代码级回归。桌面应用标识、WebView2 运行资源和正式发布迁移仍待对应验收。真实聊天、真实 Magpie 网关、付费模型、实际费用和模型语义质量均未执行。后台当前使用固定已授权普通 API 档及本地日封套，实际计费金额、按周及分端点配额、模型升档和自然情景分段未验证。 [架构中认知的证据和撤回约束](Hino-Memory-Architecture.md#74-用户认知的数据升格和撤回)
