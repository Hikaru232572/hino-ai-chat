# Hino 聊天附件交接

<!-- HINO-HANDOFF-BEGIN PH-20261203-hino-attachments-01 -->

## 接手入口

- 交接编号：`PH-20261203-hino-attachments-01`
- 状态：源码与自动化复验已更新
- 源对话：`01a23769-2701-7673-8950-ba89d616c495`。日期：2026-12-03，Asia/Shanghai。
- **在现有工作树继续**：`C:/Users/Hikaru/.codex/worktrees/hino-chat-attachments/hino-ai-chat-main`。分支 `codex/hino-chat-attachments`，基线 `d3aadafaef4b5e82a494f03f816de7561b48259c`。实现包含大量未提交的已跟踪修改和未跟踪文件。实际代码以这个工作树为准。
- 原仓库 `D:/hino-ai-chat-main/hino-ai-chat-main` 的 main 在同一基线，有另外的本地 BaiShou 开发改动。现用正式版在 `D:/hino-ai-chat-main/stable`，其记录的源码是 `a28b8f3`。使用独立数据目录和 WebView 配置验收。安装到现用环境、覆盖正式版、合并和发布都留给用户另行决定。
- 用户将自行转交材料，并在接手完成后回原对话让我独立审查。交接检查时未发现本任务的 Cargo、Rust、NSIS 或 Hino 测试进程仍在运行。接手时重新核对进程和工作树。

## 目标和边界

权威需求和方案见 [聊天附件开发方案](docs/superpowers/plans/2026-12-02-hino-chat-attachments.md)。完成 Windows 文件选择、Explorer 拖放、截图粘贴、混合及纯附件发送、预览、持久化、重启续问、授权与回收。格式为 PNG、JPEG、WebP、PDF、Markdown、TXT、CSV、DOCX、XLSX。继续复用 Claude Code SDK 与 Print，验收真实模型、Windows 客户端和最终 NSIS。旧 Office 二进制格式、通用 OCR、Excel 公式重算留在后续扩展范围。附带旧文件时可以明确引用后重新发送；自动读取旧附件遵守当前模型接收方的历史上下文授权。

实现选择：Hino 管理附件 ID、SQLite 来源关系和本地副本。原生 Read 通过每轮临时副本。含附件工具的回合使用短生命周期 Agent 会话，以免恢复旧文件数据。兼容端点及大 PDF 从页面图像读，Claude 官方默认端点也可以用原生 PDF 文档块。Word/Excel 使用打包的独立 Node 读取器。撤回来源同时约束后续读取、衍生答复和附件衍生的 Codex 任务内容。完整权限下的原生文件访问仍属于 Claude Code 的权限体系。

## 已有证据

- 隔离 Windows 调试版实测：PNG、PDF、DOCX、TXT 原生多选导入；图片预览；两页 PDF 翻页；Word 标题和段落预览；Excel 两个工作表切换及准确值；Paint 合成图片粘贴变成 PNG 附件。六个附件混发到本地模拟模型，重启保留原消息、附件和回复；历史 PDF 重新引用并纯附件发送成功。早先一次选 PDF 黑屏，按文件名加 Enter 成功复验，黑屏未复现。
- 2026-12-03 源码整理复验：`npm run check`、`npm run build` 通过，Vitest 61/61，Office 读取器 7/7。
- 本轮 Windows Rust 库单测 85 通过、4 个按配置忽略。另运行两项依赖打包运行件的读取器测试，PDF 分页渲染和 Office 受限环境读取均通过。先前记录的无授权接收方用例和 v20 升级用例均通过。
- 本轮附件、Agent、迁移及记忆回归集成测试 80 通过。两个真实 Magpie 用例和一个进程中断测试的子进程入口按配置忽略。SDK 和 Print 使用本地合成数据验证数据库重开后的附件读取、历史权限、撤回后的出站过滤和临时文件回收。
- 已用本机 Magpie `auto/glm-5.3-flash` 实际验证：模型逐字复述历史 Markdown，并读出 PDF 页面转成 PNG 后的英文标记。使用合成文件。保留了两个可选真实模型测试，端点、模型均用环境变量显式指定。
- 已有独立的 NSIS 构建与解包记录。安装器位于 `src-tauri/target/release/bundle/nsis`，安装、覆盖升级与卸载验收要求见本机 `.local/attachment-development/ISOLATION-ACCEPTANCE.md`。本轮源码整理使用自动化测试核验。

## 发布验收

1. 查看 `git status --short --branch` 和 `git diff --check`。Windows 客户端、安装与卸载验收使用隔离环境和合成文件。
2. 针对计划发布的源码重建 NSIS 候选，记录来源、绝对路径与 SHA-256。解包后用仅含 System32 的 PATH 验证 PDF 分页渲染与 XLSX 工作表读取。
3. 在隔离 Windows 环境核对 Explorer 跨窗口拖放、真实端点兼容性、旧版数据覆盖升级与卸载选项。以实际安装包和验收记录为准。
4. 如需交回原对话审查，提供分支及提交号或源码 diff、自动化结果，以及发布候选的核验记录。

## 关键路径和复验命令

- 前端：`src/App.tsx`、`src/components/Attachments.tsx`、`src/nativeFileDrop.ts`、`src/state/chat.ts`、`src/state/attachments.ts`。
- 宿主与出站：`src-tauri/src/attachments.rs`、`attachments_commands.rs`、`attachment_agent.rs`、`attachment_readers.rs`、`agent_egress.rs`、`claude.rs`、`claude_sdk.rs`、`codex_store.rs`。数据库迁移为 024 至 026，包含 Codex 委托时的附件来源快照。
- 运行件：`src-tauri/resources/office-reader`、`tools/prepare-attachment-readers.ps1`、`tools/pdf-runtime.lock.json`。开发构建依赖与打包流程见 [README](README.md)。
- Rust 集成：`cargo test --offline --locked --jobs 1 --manifest-path src-tauri/Cargo.toml --test agent_attachments --test migration --test agent_memory_boundary --test memory_foundation --test memory_phase5 --test memory_history --test memory_lifecycle --test memory_retrieval`。
- Windows Rust 单元：先用 `cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --lib --no-run`。复制输出指明的 `hino_chat_core-*.exe` 到独立测试路径，用 Windows SDK 的 `mt.exe -nologo -manifest <manifest> -outputresource:<exe>;#1` 注入 Common Controls v6，执行复制后的程序。现成清单位于 `.local/attachment-development/common-controls.manifest`。Office/PDF 资源专项再用单测程序的 `--ignored attachment_readers`。两个旧的 Python/BGE 忽略项需要各自环境。
- 可选真实模型：设置 `HINO_ATTACHMENT_LIVE_MAGPIE=http://127.0.0.1:3425`、`HINO_ATTACHMENT_LIVE_MODEL=auto/glm-5.3-flash`，然后 `cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --test agent_attachments real_magpie_reads -- --ignored --test-threads=1 --nocapture`。运行前确认本机该服务和模型仍可用。两项用例均由程序生成合成文件，不需要真实聊天或文件。

<!-- HINO-HANDOFF-END PH-20261203-hino-attachments-01 -->
