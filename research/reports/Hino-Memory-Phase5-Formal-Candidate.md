# Hino 记忆阶段五正式验收候选

2026-11-29 · `dev/memory` · 被测源码 `cfb27bf61517779af0fa03bd0d82bc7d7eeb4490` · 候选冻结 `409a536270f23bfd4889095804067570a6fbb539`

原历史证据门槛仍阻断发布。候选口径通过本地证据验收，待批准作为正式发布判据。阶段二原正式验收仍为未通过，BGE 默认关闭。 [原历史逐题记录](Hino-Memory-Phase5-History.md) · [阶段二原正式验收](Hino-Memory-Phase2-Formal.md)

## 30 题证据复核和候选口径

一位独立复核者从冻结原语料和问题重新判定，30/30 与候选分组一致。15 道可答题的同 Bot 用户原文包含集合时间和入口。另 15 道只有助手原文包含两个字段，其同轮用户原文讨论的是另一项活动，同主题计划只支持「讨论过」。原问题均未要求按记录日期查阅原文。逐题来源 ID、说话人、记录日期和计划日期详见原报告；候选清单冻结每道题的答复或弃答判定及原语料摘要。此前添加的 15 条合成用户正例继续用于回归，本轮候选直接使用原冻结语料。 [候选清单](../../tests/fixtures/memory/history-formal-candidate-v1/manifest.json) · [原证据来源逐题核对](Hino-Memory-Phase5-History.md#原语料逐题核对)

可答题的 Recall@10 和证据充分率分别沿用 90% 门槛。证据充分性还校验注入片段的消息 ID、会话 ID、原始角色、记录时点、字符区间和同片段内的两个字段。弃答题的证据误注入门槛为零。候选评分器读原评分器的逐题产物，并输出清单和每份重放文件的 SHA-256。篡改诊断副本以移除用户片段中的入口、让助手来源进入应弃答题，或追加禁止的跨 Bot 片段，均触发候选门槛失败。 [候选评分器](../../tools/memory-phase5-history-candidate-score.py)

| 口径 | 开发 | 留出 |
| --- | ---: | ---: |
| 原 Recall@10 和证据充分率 | 6/10，失败 | 9/20，失败 |
| 新候选可答题 Recall@10 和证据充分率 | 6/6、6/6 | 9/9、9/9 |
| 新候选应弃答题误注入 | 0/4 | 0/11 |
| 独立查阅回归的准确助手引用 | 4/4 | 11/11 |

候选的结果衡量召回、证据组装和证据为空时的处理。正式中文回答正确率、生成式弃答及相对旧系统的配对区间仍需独立盲评。查阅回归单独计分，使用消息记录日期和当前来源权限；事实问答继续排除未经佐证的助手陈述。

## Windows 真机观察

在 Windows 11 x64 build 26200、Intel Core i7-14650HX 上运行。开发桌面标识为 `chat.hino.dev.phase5formal`，使用 `127.0.0.1:1424` 和工作树的 `.local/profiles/phase5formal`。启动从 v1 合成 SQLite 迁移到 v23，消息 ID、角色、正文、记录时间和主题设置与迁移前副本一致。SQLite 完整性与外键检查通过，应用还在隔离数据目录生成了 v1 备份。

开发和优化发布构建的桌面历史面板均通过本地索引覆盖检查。用「松汀天文台夜观」搜索，两次都完整返回合成用户与助手两条原文，分别标为「用户」和「助手」，均显示记录时间 2025-02-18 16:00:00（UTC+8）。本次 UI 自动化未能填入日期控件。发布构建中点按分段输入框后可以看到月份高亮，但键入未生效；日历弹层属于自动化无法定向的独立 WebView2 窗口。日期过滤、错误日期排除与撤回边界由本地 `dated` 后端回归验明，桌面控件的实操仍待补验。开发构建的 SQLite 和插件根目录位于隔离的 `data`，WebView2 子进程的 `--user-data-dir` 位于隔离的 `webview/EBWebView`。两个测试窗口均已关闭，1424 已释放。Agent 实际会话目录仍待相应运行验收。

| 参考机测量 | 实测 |
| --- | ---: |
| 默认词法 20,000 条，热查询上下文 p95（120 次） | 15.33 ms |
| 默认词法回环首 token p95（60 次） | 37.14 ms |
| 词法索引构建 | 3,680.80 ms |
| 核心探针热查进程树工作集，中位／峰值 | 26.90／27.05 MiB |
| 核心探针全程进程树工作集峰值 | 30.37 MiB |
| 开发桌面和 WebView2 的工作集，中位／峰值（200 个 50 ms 样本） | 469.84／471.05 MiB |
| 上述采样中桌面主进程工作集峰值 | 41.41 MiB |

热路径低于 150 ms 本地目标。核心探针优化级别为 3，BGE 未加载，词法行数 20,000，向量行数为零。桌面工作集为启动后的观察样本，包括 WebView2 多进程的工作集求和，安装体积、整机稳态上限和真实服务端首 token 仍待验收。BGE 的 350 MiB 为轻量档相对词法的增量目标，开发桌面工作集绝对值与其分开记录。 [原参考机口径](Hino-Memory-Phase2-Default-Recheck.md#windows-20k-资源) · [架构资源门](Hino-Memory-Architecture.md#152-指标初始门槛与时效)

## 发布启动与剩余门槛

用锁文件和离线依赖编译优化版桌面执行文件，覆盖应用标识为 `chat.hino.dev.phase5release`，从内嵌前端启动。执行文件大小 20,413,952 字节，SHA-256 为 `00a691dda79a6b990c0f24be525a1a136c20b7501a868dad47465907868734a9`。子进程的 `LOCALAPPDATA`、`APPDATA`、WebView2 与 Agent 配置均指向工作树内的新 `release-runtime`。实测启动将隔离的 v1 合成库升级到 v23，保留了两条消息及其角色、时间和正文，以及主题设置。留存 v1 备份和活动库均通过完整性及外键检查，插件根和 WebView2 数据目录也位于 `release-runtime`。本次构建跳过安装程序，实际安装与升级工件仍待验收。

阶段五的独立撤回账本、快照校验、切换选择器和重放入口目前定义在测试支持中。应用启动入口仍直接打开固定的 `chat.sqlite`，因此真实工件的启动前撤回重放、故障关闭和切换回滚继续阻断正式验收。合成测试可重复验证中断、撤回日志和恢复水位，但这一套入口尚未接入桌面启动。 [桌面启动入口](../../src-tauri/src/lib.rs#L50) · [隔离恢复支持](../../src-tauri/tests/support/phase5_recovery.rs#L204)

独立中文盲评需要独立冻结的对话和金标、固定的旧版与候选回答模型、评审及相应批准。已公开的 30 道历史题只作为已知回归。真实聊天、真实 Magpie 网关和付费调用仍分别审批。发布切换需要在证据门、桌面端恢复门和独立盲评达到要求后另行批准。 [独立盲评及预算口径](Hino-Memory-Architecture.md#154-语料与测量口径)

## 复跑

在记忆工作树中运行。临时库、日志及评分位于 `.local/profiles/phase5formal/test-tmp`，运行时 SQLite 位于对应隔离配置的数据目录。

```powershell
$testDir = Join-Path $PWD '.local/profiles/phase5formal/test-tmp'
$env:TEMP = $testDir
$env:TMP = $testDir
Remove-Item Env:HINO_MEMORY_EMBEDDING_DIR, Env:HINO_MEMORY_EMBEDDING_PYTHON, Env:HINO_PROBE_DEEPSEEK_API_KEY, Env:HINO_DEV_LEXICAL_AUDIT, Env:HINO_FORMAL_CASES, Env:HINO_FORMAL_REPLAY -ErrorAction SilentlyContinue
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --test memory_quality --test memory_phase5_history --test memory_phase5 --test migration --no-fail-fast --jobs 3 -- --test-threads=1 --nocapture
python -IB tools/memory-phase5-history-candidate-score.py .local/validation-3
cargo --config 'profile.test.package.hino-ai-chat.opt-level=3' test --locked --offline --manifest-path src-tauri/Cargo.toml --lib --no-run --jobs 1 --message-format=json
```

本次 Cargo 合跑的历史回归 6 项通过，阶段五恢复 3 项通过、1 项子进程入口忽略，通用迁移 3 项通过。退出 101 的原因限于原 `memory_quality` 的两个历史门槛，候选评分单独退出 0。运行动作及源码版本记录在 `formal-candidate-tests.log` 和 `quality-replay-revision.txt`，原评分 JSON 保存在 `original-quality-replay`，对应摘要与候选结果保存在 `history-candidate-score.json`。

将优化后的库测试副本嵌入 Common Controls v6 清单，令 `$win` 指向副本，再运行参考机探针。数据库目录使用新路径。原始资源样本分别记录在 `windows-reference/default-20000*.json` 与 `desktop-resources.json`。 [清单复跑方式](Hino-Memory-Phase4.md#回归复跑与日志)

```powershell
python -IB tools/memory-phase2-formal-windows.py $win (Join-Path $PWD '.local/phase2-models') (Join-Path $testDir 'windows-reference') (Join-Path $testDir 'windows-reference-db') --default20k --sizes
```

发布启动使用隔离的 `release-config.json`。覆盖项为 `identifier = chat.hino.dev.phase5release`、窗口标题后缀 `[phase5release]`，以及 `build.beforeBuildCommand = npm run build`，复用已有的本地 SDK 工件。将 `$env:CARGO_TARGET_DIR` 指向工作树内的 `src-tauri/target`。运行时按 `release-startup.ps1` 为子进程设置隔离目录，并把 v1 种子库复制到隔离 `LOCALAPPDATA/hino-ai-chat/chat.sqlite`。构建和校验产物分别记录在 `release-build.log` 与 `release-startup.json`。

```powershell
$env:CARGO_NET_OFFLINE = 'true'
$env:VITE_HINO_DEV_LANE = 'phase5release'
$override = Join-Path $testDir 'release-config.json'
npm.cmd run tauri -- build --ci --no-bundle --config $override -- --locked --offline --jobs 3
```
