# Hino AI Chat

Hino 是一款 Windows x64 个人 AI 助手。它使用 Tauri、React、Rust 和 SQLite，在 Claude Agent SDK 上提供独立的 Bot 人格、会话、长期记忆和工具审批界面。这个源码快照保留主应用、插件系统和壁纸引擎 1.8.1。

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

开发版的数据在仓库的 `.local/profiles/local`，包括独立的 SQLite 数据库和 WebView 配置。

## 自动测试

准备好上述依赖后，运行以下命令。前端构建会生成 Rust 测试所需的前端资源和第三方许可清单。

~~~powershell
npm test
npm run build
cargo test --locked --jobs 1 --manifest-path src-tauri/Cargo.toml --test migration --test agent_memory_boundary --test memory_history --test memory_lifecycle --test memory_retrieval
~~~

在这台 Windows 电脑上，Rust 库单测需先用 Windows SDK 的 mt.exe 将 Common Controls v6 清单嵌入临时测试程序副本。上面的 Rust 命令直接运行关键集成测试。

## 源码目录

- `src/` 是桌面界面。
- `src-tauri/` 包含宿主、数据库迁移和 Agent 桥。
- `plugins/` 包含壁纸引擎、DSH 待办和最小插件示例。
- `tests/` 与 `src-tauri/tests/` 保存测试和夹具。
- 插件开发参见[插件规范](docs/PLUGIN_SPEC.md)和[移植指南](docs/PLUGIN_PORTING_GUIDE.md)。壁纸运行件和打包命令见[壁纸插件说明](plugins/wallpaper-engine/README.md)。

第三方组件和许可材料见 [licenses](licenses/README.md) 及插件目录内的许可证。
