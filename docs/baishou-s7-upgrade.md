# BaiShou S7 安装、升级与卸载证据

Windows x64，2026-12-02。实机均安装到 `.local/s7/app`，并使用其下独立的 `profile/local` 和 `profile/roaming`。旧候选中的四条已提交记忆和一条待写任务都来自真实 Magpie 上的合成对话。邻近应用文件是测试哨兵。

| 安装包 | Windows 安装器版本 | 大小 | SHA-256 |
| --- | --- | ---: | --- |
| S6 | 0.3.0 | 471,776,401 字节 | `33F3292C710BBA09AA904C1895C085F4BF3FF6B455E79FE3ADEB432E80B706EF` |
| S7 | 0.3.1 | 471,905,043 字节 | `9B422A734DF0DF7B6BB6B02804F138A45182F8086D1AA7242440B40F6B322D8A` |

S7 使用安装验收候选版本号，工作树的常规版本配置保留。两包后端均是 `aca7c89fd5cfa87457df7a4a18d83514d63bc8ba`，安装目录的 `index.cjs` 均为 `3AD480A4E930B1D0A55F8653649D5459156E9D340F6AAB22F432D94CE8C472FE`。S7 更新了 Hino 二进制、NSIS 卸载逻辑与随包声明，后端资源保持指定版本。

## 实机快照

| 操作 | 实测结果 | JSON 证据位置（仓库根相对路径） |
| --- | --- | --- |
| 默认卸载旧候选 | 应用移除，53 个数据文件路径、长度、SHA-256 全相同。 | `.local/s7/before-default-uninstall.json`、`.local/s7/after-default-uninstall.json` |
| 旧候选的 `/UPDATE` 卸载 | 向导中实际勾选「删除应用程序数据」。应用移除，53 个数据文件全部保留且字节相同。 | `.local/s7/before-checked-update.json`、`.local/s7/after-checked-update.json` |
| 0.3.0 → 0.3.1 | 重装旧候选后执行新候选的 `/S /UPDATE`。注册版本变为 0.3.1，`chat.sqlite`、BaiShou 数据、Bot 映射及含 1 项的队列在内共 53 个文件字节相同。后端摘要匹配固定值，安装后的声明摘要发生预期变化。 | `.local/s7/before-version-upgrade.json`、`.local/s7/after-version-upgrade.json` |
| 升级后读取与重放 | 读取旧聊天中的已完成轮及全部 4 条旧记忆。旧候选产生的陈旧锁经显式确认恢复，保留下来的待写任务重放恰好一次，队列清空，Bot 映射不变。连续 4 次关闭和再开启均正常，最后关闭无后台锁残留。 | `.local/s7/upgrade-read-evidence.json` |
| 0.3.1 普通勾选卸载 | 实际勾选并看到「卸载完成」。43 个文件缩减为 8 个，35 个 Hino 范围内文件被清理，包括聊天库、BaiShou 库、队列、映射和测试日志。两个预置目录联接被移除，两个联接目标的哨兵均保留，8 个范围外文件的路径、字节和 SHA-256 全一致。 | `.local/s7/before-checked-uninstall.json`、`.local/s7/after-checked-uninstall.json`、`.local/s7/checked-uninstall-verified.json` |

## 验收中发现的缺陷

- 旧候选关闭记忆后偶发陈旧锁。实机诊断复现了约 5 秒后被强制结束。子进程已收到 stdin EOF，`server.close()` 却仍在等最后的 RPC TCP 连接，因而尚未执行数据库关闭和锁清理。S7 唯一相关运行时改动是 Hino 给本地 BaiShou RPC 加 `Connection: close`，后端保持锁定构建。诊断轨迹在 `.local/s7/exit-diagnostics.jsonl`。
- 旧卸载钩子的 `RMDir /r` 跟随目录联接，NSIS 实测删掉了一个相邻的合成文件。S7 只对普通目录遍历，对重解析点移除联接本身。编译生产钩子的隔离 NSIS 回归中，`/UPDATE` 保留 7/7 个文件和 2 个联接，普通勾选分支移除 5 个 Hino 文件和 2 个联接，两个外部目标的内容与 SHA-256 均一致。证据在 `.local/s7/checked-junction-evidence.json` 和 `.local/s7/checked-hook-tracked.json`。

验收工具为 `tools/baishou-s7-lifecycle.ps1` 与 `tools/test-baishou-uninstall.ps1`。原始快照留在 `.local/s7`，内容均来自隔离目录。

13 项 Rust 集成测试通过，含 `ignored` 的真实后端和 ONNX；嵌入守卫、打包失败路径及 NSIS 钩子回归通过。跨版本走本地 NSIS 安装器，未测试在线更新服务器或签名更新链路。
