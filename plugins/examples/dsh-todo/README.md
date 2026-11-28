# DSH 待办清单的 Hino 适配

这是有独立设置页和持久化 Node 后台的移植样例。

- 上游为 [dennisrongo/dsh-plugins 的 dsh-todo](https://github.com/dennisrongo/dsh-plugins/tree/c6e06d6ee21dfd4955555ccb7036a8cb4d6355a4/plugins/dsh-todo)。
- `upstream/db.mjs` 由上游 `src/db.ts` 转译，`upstream/types.mjs` 只取任务模型相关部分。原 MIT 许可证随包保留。
- 可以添加、编辑、删除待办，更新状态与优先级。SQLite 数据位于插件专属数据目录的 `.dsh/todo.db`，修订号用来检测过期编辑。
- DSH 工作区、命令行、Agent 扫描及建议功能不在移植范围内。Hino 的插件设置页使用通用 iframe 桥，后台使用内置 Node 的 `node:sqlite`。

从 Hino 仓库根目录执行：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools/pack-plugin.ps1 -Source plugins/examples/dsh-todo
```

在 Hino 设置的插件管理器导入输出包并启用。停用后再次启用可看到原任务；删除时可选择保留数据后重装。
