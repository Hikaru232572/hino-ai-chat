# Hino AI Chat

Hino 是一款 Windows x64 个人 AI 助手。它使用 Tauri、React、Rust 和 SQLite，在 Claude Agent SDK 上提供独立的 Bot 人格、会话、长期记忆和工具审批界面。这个源码快照保留主应用、插件系统和壁纸引擎 1.8.1。

## 使用正式版

双击桌面的「Hino 正式版」，或运行本机发布目录 `D:\hino-ai-chat-main\stable\hino-ai-chat.exe`。该目录的 `SOURCE-REVISION.txt` 记录已部署版本。日常聊天、记忆、设置和插件使用 `%LOCALAPPDATA%\hino-ai-chat`。

配置 Magpie 并选择支持工具调用的聊天模型后，可直接在输入框提出生图、改图或生成视频的要求。Hino 会展示选定的媒体模型、接收方、提示词与附件，经本次确认后提交。任务状态和产物会显示在对应的聊天回复下方。

## 聊天附件

在输入框选择「添加附件」、从 Explorer 拖入文件，或粘贴截图。支持纯附件发送，也可以与文字一起发送。点击附件卡片预览，PDF 可翻页，XLSX 可切换工作表。

| 格式 | 单文件上限 |
| --- | --- |
| PNG、JPEG、WebP、Markdown、TXT、CSV | 8 MiB |
| DOCX、XLSX | 32 MiB |
| PDF | 64 MiB |

一条消息最多可包含 12 个附件。在「设置 → 记忆 → 历史附件授权」确认当前 Agent 接收方后，可直接追问同一会话的旧附件。也可从历史消息把原附件明确引用到输入框再发送。图片和扫描页的理解取决于接收端点与模型对视觉输入的支持。Excel 读取保存的单元格值与公式缓存。

Hino 将导入副本放在应用数据目录的 `attachments` 子目录，在 SQLite 记录附件 ID 和消息来源。Agent 每轮按 ID 校验权限，原生读取使用 `attachments-turns` 下的临时副本。撤回来源后，后续请求会过滤已撤回附件及受影响的衍生回复和 Codex 任务内容。

## 从源码运行

在 Windows x64 上准备 Node.js、Rust MSVC 工具链、Visual Studio C++ Build Tools 和 WebView2 Runtime。后续开发使用本仓库的 `main` 分支。在仓库根目录运行：

~~~powershell
npm ci
npm run prepare:agent-sdk
powershell -NoProfile -ExecutionPolicy Bypass -File tools/prepare-attachment-readers.ps1
node tools/prepare-baishou.mjs
powershell -NoProfile -ExecutionPolicy Bypass -File tools/run-dev.ps1 -Lane local -Port 1420
~~~

在「设置 → 全局模型」填写自己的 Anthropic Messages 兼容端点、模型和 API Key。使用 `npm run tauri -- build` 构建 Windows 安装包。该命令会按同一套锁文件准备 Agent SDK、Office、PDF 和 BaiShou 运行件。

开发版的 SQLite 和附件数据在 `.local/profiles/local/data`，WebView 配置在 `.local/profiles/local/webview`。附件文件和 SQLite 记录共同组成会话数据，备份时应保留整个数据目录。

需验证原生模型或实时语音时，可在隔离开发实例中设置 `VITE_HINO_EXPERIMENTAL_CONTROLS=1` 显示试验入口，并用 `HINO_MODEL_OPERATIONS` 启用对应操作。

## BaiShou 记忆

默认构建同时提供 BaiShou 记忆和聊天附件。进入「设置 → 记忆」可查看自动写入、自动召回和本地服务状态，也可以关闭记忆。首次运行且没有环境变量覆盖时，两项功能都启用。已保存的开关优先于环境变量。开发时可用 `HINO_BAISHOU_MEMORY=0` 关闭新配置的记忆。

记忆按 Bot 在本机存储。默认自动写入会在对话完成后，将合格的本轮文本交给配置的模型端点抽取事实，再存入本地记忆库。召回相关片段时，Hino 将片段随本轮消息发送给当前模型。关闭记忆会暂停自动写入及召回，保留已存记录。删除来源会触发关联记忆的撤回。附件来源及继承其内容的回复保留在当前会话，自动记忆不会读取这些轮次。

开发版的 BaiShou 数据默认在 `.local/profiles/local/data/baishou`。调试时可用 `HINO_BAISHOU_BUNDLE` 和 `HINO_BAISHOU_EMBED_SERVER` 指定本地服务入口。Windows 打包使用锁定的本地后端输入，详见 [BaiShou 打包说明](tools/baishou-packaging.md)。当前分发状态见 [S7 许可清单](docs/baishou-s7-licenses.md)。

### 旧长期记忆

旧长期记忆需要 `legacy-memory` 构建功能。对话标题和历史原文仍可在本地搜索，原文索引可按需手动更新。旧记忆数据和 SQLite 迁移会保留。

需要恢复旧功能时，使用 `npm run tauri -- build --features legacy-memory` 构建，并用该构建打开原数据目录。旧记忆使用原有设置和授权，待处理任务按旧机制恢复。默认构建可随时替换回来，数据库版本相同。

升级后会自动使用内嵌 SDK。应用会移除旧的运行时偏好，首次续聊时从本地聊天记录重建模型上下文。聊天记录、附件和记忆数据继续保存在本地。

## 自动测试

准备好上述依赖后，运行以下命令。前端构建会生成 Rust 测试所需的前端资源和第三方许可清单。

~~~powershell
npm run check
npm test
node --test tests/attachment-readers.mjs tools/prepare-baishou.test.mjs
npm run build
cargo test --locked --jobs 1 --manifest-path src-tauri/Cargo.toml --test migration --test agent_attachments --test agent_memory_boundary --test baishou_host --test memory_foundation --test memory_phase5 --test memory_history --test memory_lifecycle --test memory_retrieval
cargo test --locked --jobs 1 --manifest-path src-tauri/Cargo.toml --features legacy-memory --test agent_attachments --test agent_memory_boundary --test memory_history --test memory_lifecycle --test memory_retrieval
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
- BaiShou 的宿主入口是 [baishou_host.rs](src-tauri/src/baishou_host.rs)，子模块处理设置、召回、后台写入、待写队列和来源撤回。
- 消息可用性检查位于 [db.rs](src-tauri/src/db.rs)，聊天接入位于 [chat.rs](src-tauri/src/chat.rs)，旧版记忆与历史索引位于 [memory](src-tauri/src/memory)。
- `tests/` 与 `src-tauri/tests/` 保存测试和夹具。BaiShou 的准备脚本测试由 Node 原生测试运行器执行。
- 插件开发参见[插件规范](docs/PLUGIN_SPEC.md)和[移植指南](docs/PLUGIN_PORTING_GUIDE.md)。壁纸运行件和打包命令见[壁纸插件说明](plugins/wallpaper-engine/README.md)。

第三方组件和许可材料见 [licenses](licenses/README.md) 及插件目录内的许可证。
