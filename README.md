# Hino AI Chat

Hino 是一款 Windows x64 个人 AI 助手。它使用 Tauri、React、Rust 和 SQLite，在 Claude Agent SDK 上提供独立的 Bot 人格、会话和工具审批界面。这个源码快照保留主应用、插件系统和壁纸引擎 1.8.1。

## 使用正式版

双击桌面的「Hino 正式版」，或运行本机发布目录 `D:\hino-ai-chat-main\stable\hino-ai-chat.exe`。该目录的 `SOURCE-REVISION.txt` 记录已部署版本。日常聊天、记忆、设置和插件使用 `%LOCALAPPDATA%\hino-ai-chat`。

## 从源码运行

在 Windows x64 上准备 Node.js、Rust MSVC 工具链、Visual Studio C++ Build Tools 和 WebView2 Runtime。在仓库根目录运行：

~~~powershell
npm ci
npm run prepare:agent-sdk
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-dev.ps1 -Lane local -Port 1420
~~~

在「设置 → 全局模型」填写自己的 Anthropic Messages 兼容端点、模型和 API Key。使用 `npm run tauri -- build` 构建 Windows 安装包。内置运行资源由锁文件和准备脚本获取。

开发版的 SQLite 数据在 `.local/profiles/local/data`，WebView 配置在 `.local/profiles/local/webview`。

## BaiShou 记忆

本工作树的默认构建使用 BaiShou。进入「设置 → 记忆」可查看自动写入、自动召回和本地服务状态，也可以关闭记忆。首次运行且没有环境变量覆盖时，两项功能都启用。已保存的开关优先于环境变量。开发时可用 `HINO_BAISHOU_MEMORY=0` 关闭新配置的记忆。

记忆按 Bot 在本机存储。默认自动写入会在对话完成后，将合格的本轮文本交给配置的模型端点抽取事实，再存入本地记忆库。召回相关片段时，Hino 将片段随本轮消息发送给当前模型。关闭记忆会暂停自动写入及召回，保留已存记录。删除来源会触发关联记忆的撤回。

开发版的 BaiShou 数据默认在 `.local/profiles/local/data/baishou`。调试时可用 `HINO_BAISHOU_BUNDLE` 和 `HINO_BAISHOU_EMBED_SERVER` 指定本地服务入口。Windows 打包使用锁定的本地后端输入，详见 [BaiShou 打包说明](tools/baishou-packaging.md)。当前分发状态见 [S7 许可清单](docs/baishou-s7-licenses.md)。

### 旧长期记忆

旧长期记忆需要 `legacy-memory` 构建功能。对话标题和历史原文仍可在本地搜索，原文索引可按需手动更新。旧记忆数据和 SQLite 迁移会保留。

需要恢复旧功能时，使用 `npm run tauri -- build --features legacy-memory` 构建，并用该构建打开原数据目录。旧记忆使用原有设置和授权，待处理任务按旧机制恢复。默认构建可随时替换回来，数据库版本相同。

## 自动测试

准备好上述依赖后，运行以下命令。前端构建会生成 Rust 测试所需的前端资源和第三方许可清单。

~~~powershell
npm run check
npm test
node --test tools/prepare-baishou.test.mjs
npm run build
cargo test --locked --jobs 1 --manifest-path src-tauri/Cargo.toml --test migration --test agent_memory_boundary --test baishou_host
cargo test --locked --jobs 1 --manifest-path src-tauri/Cargo.toml --features legacy-memory --test agent_memory_boundary --test memory_history --test memory_lifecycle --test memory_retrieval
~~~

在这台 Windows 电脑上，Rust 库单测需先用 Windows SDK 的 mt.exe 将 Common Controls v6 清单嵌入临时测试程序副本。上面的 Rust 命令直接运行关键集成测试。

## 源码目录

- `src/` 是桌面界面。
- `src-tauri/` 包含宿主、数据库迁移和 Agent 桥。
- `plugins/` 包含壁纸引擎、DSH 待办和最小插件示例。
- BaiShou 的宿主入口是 [baishou_host.rs](src-tauri/src/baishou_host.rs)，子模块处理设置、召回、后台写入、待写队列和来源撤回。
- 消息可用性检查位于 [db.rs](src-tauri/src/db.rs)，聊天接入位于 [chat.rs](src-tauri/src/chat.rs)，旧版记忆与历史索引位于 [memory](src-tauri/src/memory)。
- `tests/` 与 `src-tauri/tests/` 保存测试和夹具。BaiShou 的准备脚本测试由 Node 原生测试运行器执行。
- 插件开发参见[插件规范](docs/PLUGIN_SPEC.md)和[移植指南](docs/PLUGIN_PORTING_GUIDE.md)。壁纸运行件和打包命令见[壁纸插件说明](plugins/wallpaper-engine/README.md)。

第三方组件和许可材料见 [licenses](licenses/README.md) 及插件目录内的许可证。
