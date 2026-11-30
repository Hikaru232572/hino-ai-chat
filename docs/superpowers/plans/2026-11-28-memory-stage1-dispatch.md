# 记忆阶段 1 出站边界实施计划

**目标**是在合成库中验证出站交付与隐私撤回的先后顺序。此里程碑对应架构 §6、§10 和 §12，阶段 1 的权威版本、来源组和迁移仍有独立交付。

**架构**沿用 AppState 的 SQLite 互斥边界。允许一次同步交接或一次传输轮询，Pending 时释放锁，下次轮询重新校验。助手依赖继续先于可见工具结果落库。已发出的字节及已进入下一级缓冲的结果只能取消后续传输。

**主栈**Rust、SQLite、Tokio，沿用现有依赖。依据 [架构报告](../../../research/reports/Hino-Memory-Architecture.md) 和 [阶段 0 报告](../../../research/reports/Hino-Memory-Phase0.md)。

## 本地出站栅栏

- [x] 在 `src-tauri/src/dispatch.rs` 内用内存数据库固定 MCP 构建后取消、撤回先于交付、交付先于撤回、错误轮次和阻塞管道恢复的回归。覆盖 CLI 启动交接与撤回竞争、SDK 用户答复及取消，以及 HTTP 首次轮询和等待响应两种边界。
- [x] 提供 `RequestDispatcher::send_tool_reply` 和 `RequestDispatcher::write_agent_input`，把当前轮次的资格与同一次同步交接或管道轮询放在 SQLite 互斥边界。普通 API 复用该校验，统一按 active 再 DB 的顺序加锁。HTTP 请求进入客户端的动作延至第一次合格轮询。
- [x] 接入两种 Agent 运行时的 MCP 回包与首次管道写入，同时保护携带系统提示的 CLI 启动，以及可能携带用户答复的 SDK 权限消息。CLI 启动早于草稿写入时保留原有草稿恢复语义。
- [x] 在 `dev/memory` 运行出站、Agent 与 MCP 定向单元测试，19 项通过。上下文、记忆基础、历史、任务、生命周期和检索集成测试共 159 项通过。数据来自内存库、合成夹具和回环假端点。

## 验证边界

本机 Windows 的 Rust 库测试程序缺少 Common Controls v6 清单，会在进入测试前报 `0xc0000139`。用 Windows SDK 的 `mt.exe` 只对 `.local/profiles/memory/test-tmp/` 下的测试程序副本嵌入 v6 清单，再运行库测试。独立集成测试程序可直接运行，生产构建及依赖保持原配置。

```powershell
cargo test --locked --manifest-path src-tauri/Cargo.toml --test context --test memory_foundation --test memory_history --test memory_jobs --test memory_lifecycle --test memory_retrieval
```

本次证据覆盖本地传输交接与合成测试。流式 UI 事件的交付边界、双时间权威版本、来源组和远程整理专用授权仍按阶段 1 继续验证。G4 真实抽取需要另行确认。
