# Hino 并行开发指南

Hino 是 Windows 上的 Tauri 桌面应用。除了分支上的源码，它还会使用 Vite 端口、Tauri 单实例标识、WebView2 配置和 SQLite 数据。每条开发路线都有自己的 Git 工作区和运行环境。Git 提交共享同一份本地历史，工作区里的未提交改动和运行数据各自保存在原目录。

## 本机入口

| 用途 | 分支 | 目录 | 开发端口 |
| --- | --- | --- | --- |
| 正式版 | `main` 管理可发布源码 | 打开 `D:\hino-ai-chat-main\stable\hino-ai-chat.exe` | 无 |
| Codex 记忆开发 | `dev/memory` | `D:\hino-ai-chat-main\worktrees\memory` | 1421 |
| DeepSeek Harness 功能开发 | `dev/dsh` | `D:\hino-ai-chat-main\worktrees\dsh` | 1422 |
| 集成验收 | `integration` | `D:\hino-ai-chat-main\worktrees\integration` | 1423 |

主仓库位于 `D:\hino-ai-chat-main\hino-ai-chat-main`。它以本机 v0.3.0 源码快照建立 Git 历史。当前正式版工件来自 `stable-v0.3.0`，继续读取 `%LOCALAPPDATA%\hino-ai-chat` 中原有的聊天、设置和插件数据。启动 EXE 时让其配套的 `resources` 保持在同一目录。运行正式版只需打开 EXE，源码提交和开发服务器随时可以独立变动。

在 Codex 中以 `memory` 目录为工作区，延续[记忆系统架构报告](../research/reports/Hino-Memory-Architecture.md)第 12 节的实施顺序和阶段验收。继续前核对[阶段 0 报告](../research/reports/Hino-Memory-Phase0.md)列出的剩余项。阶段 0 的大模型权重、生成环境和参考仓库仍在原源码目录的 `research` 下。运行研究脚本时按报告选择对应资产和目录。

在 DeepSeek Harness 里选择 `dsh` 目录作为工作区，然后发起图标、UI 动画或其它功能任务。给两边的任务都注明分支和工作目录，并要求在当前路线提交里程碑。

## 启动开发版

在所选工作区的 PowerShell 里运行相应命令。首次创建的新工作区先执行 `npm ci` 和 `npm run prepare:agent-sdk`。本表中的三个工作区已预置这两类依赖。

```powershell
# Codex 记忆开发
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-dev.ps1 -Lane memory -Port 1421

# DeepSeek Harness 功能开发
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-dev.ps1 -Lane dsh -Port 1422

# 集成验收
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-dev.ps1 -Lane integration -Port 1423
```

启动脚本把 SQLite、插件和 Agent 数据放在当前工作区的 `.local/profiles/<路线>/data`，把 WebView2 放在相邻的 `webview`，并使用工作区自身的 Cargo 构建目录。开发窗口的系统标题和侧栏包含路线名，应用标识为 `chat.hino.dev.<路线>`。第一次打开时开发数据为空，可用合成会话和项目夹具验收。开发版模型连接在各自窗口配置。测试提醒会创建 Windows 计划任务，退出前可在同一开发版取消测试提醒。停止开发版时，在对应启动终端按 Ctrl+C。

## 提交、同步与验收

1. 两条开发路线分别在自己的工作区用 `git add`、`git commit` 保存完成的改动。因为使用同一份本地 Git 历史，提交后另一边立刻能看到相关分支。需要同步近期正式版修复时，在各自已提交的开发分支执行 `git merge main`。
2. 在集成工作区选择本轮验收的提交。两条路线都准备好时，可分别合并，之后再进行整体验收。

   ```powershell
   Set-Location 'D:\hino-ai-chat-main\worktrees\integration'
   git merge main
   git merge --no-ff dev/dsh
   git merge --no-ff dev/memory
   npm run check
   npm test
   npm run build
   cargo test --locked --manifest-path src-tauri/Cargo.toml
   ```

   逐条运行。出现冲突时在集成工作区核对双方改动，解决后提交，再合并下一条线。可用 `git merge --abort` 撤销当前未完成的合并。需要协调时用 `git log --graph --oneline --all` 检查哪些提交已进入候选。

3. 用 1423 启动集成版，验收两边功能。若 DSH 功能准备先发布，而 `integration` 已含尚未发布的记忆改动，从 `main` 建独立的 `release/<版本>` 工作区，只合入本轮确认的提交。记忆系统的正式数据切换遵循架构报告第 5 阶段及其迁移、隐私和回滚要求。发布前按报告用独立测试数据验证迁移。
4. 验收通过后在候选工作区运行 `npm run tauri -- build --no-bundle`。从 `src-tauri/target/release` 保留 `hino-ai-chat.exe`、`resources` 和 `_up_` 作为本次工件，同时留存上一版。然后在主仓库执行 `git merge --ff-only <验收通过的候选分支>` 并给发布提交打版本标签。如果快进失败，先把最新 `main` 合入候选并重验。发布准备时退出正式版，备份完整数据目录（包括当时存在的 SQLite WAL 文件、插件和设置），并在隔离目录验证备份可用。正式版替换后保持 `stable\hino-ai-chat.exe` 的启动路径，Windows 提醒会引用此路径。遇到 schema 迁移失败时，按发布版本的恢复流程核对数据快照与隐私撤回水位后，成套恢复可用的旧数据及其对应工件。
5. 正式版发布后，各开发路线可在自己的工作区合并新的 `main`，继续原来任务。当前 Git 历史保存在本机，没有配置远程仓库。需要跨机器同步时，把已提交的代码和分支推送到你指定的私有远程，运行数据和本机密钥留在本地。

## 新增开发方向

从主仓库创建新的分支和同级工作区，然后在新目录安装依赖，用未占用的端口启动。路线名使用小写字母开头的字母数字串，并与其它运行实例区分。

```powershell
git -C 'D:\hino-ai-chat-main\hino-ai-chat-main' worktree add -b dev/export 'D:\hino-ai-chat-main\worktrees\export' main
Set-Location 'D:\hino-ai-chat-main\worktrees\export'
npm ci
npm run prepare:agent-sdk
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-dev.ps1 -Lane export -Port 1424
```
