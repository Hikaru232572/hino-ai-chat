# Hino AI Chat

Hino 是一款 Windows x64 个人 AI 助手。它使用 Tauri、React、Rust 和 SQLite，在 Claude Agent SDK 上提供独立的 Bot 人格、会话、长期记忆和工具审批界面。这个源码快照保留主应用、插件系统和壁纸引擎 1.8.1。

## 使用正式版

双击桌面的「Hino 正式版」，或运行本机发布目录 `D:\hino-ai-chat-main\stable\hino-ai-chat.exe`。该目录的 `SOURCE-REVISION.txt` 记录已部署版本。日常聊天、记忆、设置和插件使用 `%LOCALAPPDATA%\hino-ai-chat`。

## 聊天附件

附件功能可在本开发工作树构建的 Windows 客户端使用。在输入框选择「添加附件」、从 Explorer 拖入文件，或粘贴截图。支持纯附件发送，也可以与文字一起发送。点击附件卡片预览，PDF 可翻页，XLSX 可切换工作表。

| 格式 | 单文件上限 |
| --- | --- |
| PNG、JPEG、WebP、Markdown、TXT、CSV | 8 MiB |
| DOCX、XLSX | 32 MiB |
| PDF | 64 MiB |

一条消息最多可包含 12 个附件。当前模型接收方获得历史上下文授权后，可直接追问同一会话的旧附件。也可从历史消息把原附件明确引用到输入框再发送。图片和扫描页的理解取决于接收端点与模型对视觉输入的支持。Excel 读取保存的单元格值与公式缓存。

Hino 将导入副本放在应用数据目录的 `attachments` 子目录，在 SQLite 记录附件 ID 和消息来源。Agent 每轮按 ID 校验权限，原生读取使用 `attachments-turns` 下的临时副本。撤回来源后，后续请求会过滤已撤回附件及受影响的衍生回复和 Codex 任务内容。

## 从源码运行

在 Windows x64 上准备 Node.js、Rust MSVC 工具链、Visual Studio C++ Build Tools 和 WebView2 Runtime。在仓库根目录运行：

~~~powershell
npm ci
npm run prepare:agent-sdk
powershell -NoProfile -ExecutionPolicy Bypass -File tools/prepare-attachment-readers.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-dev.ps1 -Lane local -Port 1420
~~~

在「设置 → 全局模型」填写自己的 Anthropic Messages 兼容端点、模型和 API Key。使用 `npm run tauri -- build` 构建 Windows 安装包。内置运行资源由锁文件和准备脚本获取。

开发版的 SQLite 和附件数据在 `.local/profiles/local/data`，WebView 配置在 `.local/profiles/local/webview`。附件文件和 SQLite 记录共同组成会话数据，备份时应保留整个数据目录。

## 自动测试

准备好上述依赖后，运行以下命令。前端构建会生成 Rust 测试所需的前端资源和第三方许可清单。

~~~powershell
npm run check
npm test
node --test tests/attachment-readers.mjs
npm run build
cargo test --locked --jobs 1 --manifest-path src-tauri/Cargo.toml --test migration --test agent_attachments --test agent_memory_boundary --test memory_foundation --test memory_phase5 --test memory_history --test memory_lifecycle --test memory_retrieval
~~~

在这台 Windows 电脑上，Rust 库单测需先用 Windows SDK 的 mt.exe 将 Common Controls v6 清单嵌入临时测试程序副本。上面的 Rust 命令直接运行关键集成测试。

## 附件源码与迁移

- 界面和输入见 [Attachments.tsx](src/components/Attachments.tsx)、[nativeFileDrop.ts](src/nativeFileDrop.ts) 及 [草稿状态](src/state/attachments.ts)。发送和重试由 [chat.ts](src/state/chat.ts) 处理。
- 宿主导入、持久化和清理见 [attachments.rs](src-tauri/src/attachments.rs) 及 [attachments_commands.rs](src-tauri/src/attachments_commands.rs)。[attachment_agent.rs](src-tauri/src/attachment_agent.rs) 处理 Agent 工具与每轮临时副本，[attachment_readers.rs](src-tauri/src/attachment_readers.rs) 接入 PDF 和 Office 读取器。
- 迁移 [024](src-tauri/migrations/024_attachments.sql) 建立附件及消息关系，[025](src-tauri/migrations/025_attachment_task_scope.sql) 记录 Codex 任务的附件来源范围，[026](src-tauri/migrations/026_codex_attachment_sources.sql) 固定委托时实际使用的附件 ID 与来源消息 ID。
- [运行件准备脚本](tools/prepare-attachment-readers.ps1) 安装 Office 读取依赖并按 [锁文件](tools/pdf-runtime.lock.json) 准备便携 Poppler。Windows 安装包构建会自动运行该脚本。

## 源码目录

- `src/` 是桌面界面。
- `src-tauri/` 包含宿主、数据库迁移和 Agent 桥。
- `plugins/` 包含壁纸引擎、DSH 待办和最小插件示例。
- `tests/` 与 `src-tauri/tests/` 保存测试和夹具。
- 插件开发参见[插件规范](docs/PLUGIN_SPEC.md)和[移植指南](docs/PLUGIN_PORTING_GUIDE.md)。壁纸运行件和打包命令见[壁纸插件说明](plugins/wallpaper-engine/README.md)。

第三方组件和许可材料见 [licenses](licenses/README.md) 及插件目录内的许可证。
