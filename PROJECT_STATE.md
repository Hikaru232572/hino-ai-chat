# Hino 统一开发入口

以后从主仓库的 `main` 分支继续开发。统一版本自 0.4.0 起包含 BaiShou 记忆和聊天附件，`legacy-memory` 构建仍可读取旧长期记忆并使用附件功能。运行、测试与打包命令见 [README](README.md)。

## 合并基线

- BaiShou 记忆工作保存于 `2a030c0`。功能路径与内部打包条件见 [BaiShou 打包说明](tools/baishou-packaging.md)。
- 附件工作保存于 `ac7b5ea`。附件单独开发阶段的交接材料可从该提交读取，原始需求见 [聊天附件开发方案](docs/superpowers/plans/2026-12-02-hino-chat-attachments.md)。
- 合并后的 SQLite 数据库使用迁移 026，包含 Codex 委托时的附件来源快照。升级与卸载验证使用隔离 Windows 配置和合成文件。

## 继续开发

- 修改聊天、Agent 或记忆逻辑时，复验普通会话续聊、附件授权、来源撤回、附件衍生回复的记忆隔离，以及两个构建配置。
- 打包使用主仓库的统一源码，安装包来源以 Git 提交号和 SHA-256 为准。当前许可状态见 [S7 许可清单](docs/baishou-s7-licenses.md)。
