# Hino｜内置 Claude Code 产品化路线（v0.2 已确认）

> 状态：**v0.2 已由用户确认并作为现行架构实施；本文保留方案/协议/验收依据，实施状态只读HINO_PROGRESS.md顶部。**
> 日期：2026-11-03
> 关联：`docs/HINO_MASTER_PLAN.md`、`docs/HINO_PROGRESS.md`、`.local/native-parity/sdk/SDK_REPORT.md`
> 本文只描述目标、架构、阶段与验收，不是第二份进度文档；实施状态仍只记在 `HINO_PROGRESS.md`。

## 修订记录

v0.2 按审核修正 7 项：

1. `canUseTool` 不是所有工具必经入口；Hino MCP 写操作在 Rust 执行前审批，Ask/Plan 必须始终可交互。
2. 模型切换不先尝试 resume：同端点同模型保留 session，换端点/模型直接重建，只换 Key 保留。
3. 独立配置不止 `CLAUDE_CONFIG_DIR`：显式构造环境、过滤继承认证/云厂商变量、验证实际端点/模型/认证。
4. 导入补齐 `.claude/rules/`，区分插件载荷与缓存，settings 按类别合并，导入后以实际加载验证。
5. 旧 transcript 清理必须记录配置根归属，只删 Hino 登记拥有的 session ID，禁止目录级误删。
6. 执行中失败不自动重放；用户主动降级只影响后续回合；print 回退使用内置 CLI/Hino 配置/当前模型。
7. Plan 正文只从当前 session 的真实来源获取，拿不到正文禁止批准；完整能力回归补入验收。

## 0. 已确认决策

| 编号 | 决策 | 说明 |
|---|---|---|
| D1 | 只使用用户自己的 API Key | 不做 Claude.ai 登录，不收集/代路由订阅凭证，不转售额度 |
| D2 | 安装包内置 Claude Code 运行组件 | SDK 自带 CLI + Node 运行时 + Node 桥；用户不需要预装 Claude Code 或 Node |
| D3 | Hino 独立配置目录 | 配置只属于 Hino；不读写用户全局 Claude Code 配置 |
| D4 | 导入本机 Claude Code 扩展 | 从全局配置单向复制到 Hino 配置目录；默认不覆盖，导入后不反向同步 |
| D5 | 全 Hino 共用一个全局 Agent 模型 | 所有 Bot/会话使用当前激活的模型；不做每 Bot 独立模型 |
| D6 | 支持 DeepSeek 等 Anthropic 兼容端点 | 直接在模型配置中填写 Base URL/Key/Model；不自建通用模型网关 |
| D7 | 仅自己与家人使用，不公开分发 | 不签名、不公证、不做自动更新；仍使用未修改的官方 CLI 和自己的 Key |

## 1. 目标

做到以下完整体验：

1. 在一台干净的 Windows 电脑上安装 Hino。
2. 打开 Hino，只需配置一个全局模型（Base URL、API Key、Model）。
3. 现有 Bot 能正常聊天，保留人格、长期记忆、会话归属和执行目录。
4. Claude Code 原生工具、AskUserQuestion、ExitPlanMode、工具权限审批正常工作。
5. Hino 不依赖用户预先安装 Claude Code、Node、CC Switch 或全局 `~/.claude` 配置。
6. 用户可以从本机 Claude Code 导入现有 Skills、Agents、Commands、Plugins、Hooks、`CLAUDE.md`、`.claude/rules/` 和用户级 MCP；导入是单向复制。
7. 停止、关窗、会话恢复、流式输出继续可用。
8. 执行中失败时只报告失败和已知结果，不自动重放本回合；用户主动降级后，后续回合才使用 `--print` 并明确标注 Ask/Plan 不可用。

## 2. 非目标

本轮明确不做：

- Claude.ai 登录、订阅凭证代管、订阅额度路由。
- 公开分发、商业售卖、代收费用、共享模型额度。
- 通用模型协议网关（OpenAI/Claude 互转）；只接 Anthropic 兼容端点。
- 每 Bot 独立模型。
- 用 Hino 配置目录替代 Hino 的 Bot 记忆、会话归属和消息数据库。
- 跨轮后台并发；后台工具仍沿用 CLI 原生行为，不声称跨轮常驻。
- 自动更新、代码签名、macOS/Linux 发布。
- 修改官方 Claude Code 二进制或删除其认证方式。

## 3. 最终架构

```text
Tauri / Rust
  ├─ chat.rs / commands.rs
  ├─ claude.rs                 现有 --print 路径，保留为显式回退
  ├─ claude_sdk.rs             新：SDK 运行时，管理 Node 桥与活动回合
  ├─ tool_permission.rs        现有审批语义，复用给 SDK canUseTool
  ├─ memory_mcp.rs             现有 Hino HTTP MCP，保持
  └─ Node bridge (bridge.mjs)
        └─ @anthropic-ai/claude-agent-sdk
              └─ bundled Claude Code CLI（SDK 自带 2.1.317）
```

### 3.1 Rust 侧

- `claude_sdk.rs` 负责：
  - 启动/停止 Node 桥；
  - 写入 turn 配置，读取 JSONL 事件；
  - 维护当前回合、请求 ID、取消令牌；
  - 把 SDK 事件映射为现有 `DispatchEvent`/聊天事件；
  - 处理 Ask/Plan/权限决策的往返。
- `claude.rs` 保留 `--print` 路径；与 SDK 路径共用上下文准备、Bot 人格、记忆 MCP 配置、执行目录、会话归属。
- `tool_permission.rs` 继续作为唯一原生工具审批入口；SDK 的 `canUseTool` 调用它。`canUseTool` 不是所有工具必经入口，Hino 写操作 MCP 工具（提醒、Codex 委托等）必须在 Rust 执行前自行审批，不能依赖回调兜底。
- Ask/Plan 始终走结构化交互，不因权限模式或工具预放行被跳过。
- `memory_mcp.rs` 不改协议；SDK 通过 `mcpServers` 直接加载现有 HTTP MCP。
- `chat.rs` 根据运行时选择 `sdk` 或 `print`；默认 `sdk`，回退必须可见。

### 3.2 Node 桥

第一版采用**每回合一个 Node 桥进程**：

- Rust 启动 `node bridge.mjs`，配置通过 stdin 传入，避免密钥出现在命令行。
- 桥内创建一个 SDK `query()`，输出 JSONL 事件；Rust 通过 stdin 发送决策/停止。
- 回合结束后桥退出；Rust 负责启动失败检测和进程树清理。
- 后续如果启动延迟明显，可改为常驻桥，但消息协议不变。

桥配置至少包含：

```json
{
  "type": "start",
  "turnId": "...",
  "prompt": "...",
  "cwd": "...",
  "resume": "...",
  "configDir": "...",
  "model": "...",
  "env": { "...": "..." },
  "systemPromptAppend": "...",
  "settings": { "autoMemoryDirectory": "..." },
  "mcpServers": { "...": {} },
  "allowedTools": ["..."],
  "permissionMode": "default",
  "includePartialMessages": true
}
```

桥事件至少包含：

- `init`：session_id、model、工具列表、权限模式
- `assistant_delta` / `assistant_message`
- `tool_use` / `tool_result`
- `permission_request`：kind=`tool` / `ask` / `plan`
- `result` / `error` / `stopped`

桥约束：

- 不实现自定义 Agent 循环，只做 SDK 事件与 Hino 事件翻译。
- 不自动回答 AskUserQuestion。
- 不自动批准 ExitPlanMode。
- 回合启动时固定端点、模型、Key、权限模式和 `env` 快照；回合中改设置只影响下一回合。
- 发出 Plan 请求前缓存当前 session 的 `ExitPlanMode` `tool_use`，作为计划正文唯一来源。
- 不吞错误；错误必须带 SDK/CLI 原始信息，密钥脱敏。
- 不记录完整 API Key、Bearer token、MCP token。

### 3.3 运行时来源

- 生产：SDK 自带 CLI，`pathToClaudeCodeExecutable` 不设置。
- 开发/回退：允许通过内部环境变量指向本机 CLI 2.1.312；不作为发布门槛，不暴露给普通用户。
- `--print` 回退保留，由用户主动选择并只影响后续回合；Ask/Plan 不可用时界面显示“降级模式”。

### 3.4 打包

- `src-tauri/resources/agent-sdk/` 存放：
  - `bridge.mjs`
  - `node.exe`（固定 Node LTS 版本）
  - `node_modules/@anthropic-ai/claude-agent-sdk` 及其平台 CLI 包
- Tauri `bundle.resources` 包含该目录。
- 构建前用准备脚本下载/校验 Node、安装固定版本 SDK；不把 `node_modules` 提交 Git。
- 安装包体积以最终构建实测为准，不把隔离安装的 323MB/361MB 当作最终数字。
- 私有使用，不做签名/公证/自动更新；但 CLI 必须保持未修改的官方版本。

## 4. 配置与模型

### 4.1 Hino 独立配置目录与环境隔离

- `CLAUDE_CONFIG_DIR = <Hino 应用数据>/claude-config`
- 只设置 `CLAUDE_CONFIG_DIR` 不够。SDK 的 `env` 会替换整个 CLI 子进程环境，必须显式构造，不能裸继承全部环境：
  - 保留系统运行必需变量：`PATH`、`SystemRoot`、`SystemDrive`、`windir`、`ComSpec`、`PATHEXT`、`USERPROFILE`、`TEMP`/`TMP` 等；
  - 注入当前激活模型的 `ANTHROPIC_BASE_URL`/`ANTHROPIC_API_KEY`；Claude 官方端点不设 Base URL；
  - 清除继承环境中的 `ANTHROPIC_*`、`CLAUDE_CODE_*` 认证/模型/配置覆盖变量，以及 `AWS_*`、`GOOGLE_*`、`VERTEX_*`、`BEDROCK_*` 等云厂商凭证变量；
  - 不注入 `CLAUDE_CODE_USE_BEDROCK`、`CLAUDE_CODE_USE_VERTEX` 等开关；
  - 不导入 settings 中的 `env`、`apiKeyHelper`、`model`；
  - 回合启动后记录实际端点、模型和认证来源（如 `apiKeySource`），用于验收和错误提示；不记录 Key。
- Bot 自动记忆仍使用现有按 Bot 目录，通过每回合 `settings.autoMemoryDirectory` 注入。
- 项目级 `.claude/`、`CLAUDE.md` 仍随执行目录加载，这是工作区能力，不是全局配置。
- Hino 不读写 `%USERPROFILE%/.claude`，除非用户主动执行导入。
- 导入为单向复制；Hino 后续修改不回写全局配置。

### 4.2 导入本机 Claude Code 扩展

导入源：

- `%USERPROFILE%/.claude/settings.json`
- `%USERPROFILE%/.claude/CLAUDE.md`
- `%USERPROFILE%/.claude/rules/`
- `%USERPROFILE%/.claude/skills/`
- `%USERPROFILE%/.claude/agents/`
- `%USERPROFILE%/.claude/commands/`
- `%USERPROFILE%/.claude/plugins/`
- `%USERPROFILE%/.claude.json` 中的用户级 `mcpServers`（可选，只提取该字段，不复制整个文件）

不导入：

- `.credentials.json`、订阅/OAuth 凭证；
- `projects/` 会话 transcript；
- `settings.local.json` 与项目级设置；
- 缓存、统计、todos、shell snapshots；
- `settings.json` 中的 `env`、`apiKeyHelper`、`model` 及 `ANTHROPIC_*` 认证/模型设置（统一由 Hino 全局模型注入）。

settings 按类别合并：

- 可导入：Hooks、`permissions.deny`、其他非认证非模型设置；
- 默认不导入：`permissions.allow` 自动放行规则，避免绕过 Hino 审批；
- 不导入：`env`、`apiKeyHelper`、`model`；
- 用户可在导入预览中勾选类别；同名目标默认跳过，显式覆盖需二次确认。

插件处理：

- 区分插件有效载荷（skills/agents/commands/hooks 等实际内容）与可丢弃缓存/下载临时目录；
- 只导入有效载荷与必要的登记信息，不整体复制缓存；
- 预览中报告绝对路径、外部依赖、需要登录或已失效的 marketplace；
- 导入后以 CLI 实际加载结果为准，不以“文件已复制”作为成功。

导入验收：

- 复制完成后在 Hino 配置目录实际加载一次，列出可用 Skills/Agents/Commands/Plugins/Hooks/`CLAUDE.md`/rules 与用户级 MCP；
- 明确报告未加载项及原因；
- 源全局配置在导入前后保持不变。

### 4.3 全局 Agent 模型

当前 schema 15：`015_agent_models.sql` 新增 `agent_models`；schema 14 已由 `014_agent_config_root.sql` 占用，不得复用编号：

- `id`
- `name`（显示名）
- `provider`（预设标签：claude / deepseek / ollama / custom）
- `base_url`
- `model_id`
- `key_blob`（复用现有 DPAPI 封装；不读 DPAPI 密钥）
- `created_at`

当前激活模型存在 `settings.agent_model_id`；所有 Bot/会话共用。

模型配置 UI：

- 列表 + 新增/编辑/删除 + “设为当前”；
- 预设只填 Base URL，模型 ID 和 Key 可编辑；
- 用户手动“测试连接”，不自动消耗额度；
- 报错展示原始 HTTP/CLI 错误，密钥脱敏。

预设：

- Claude：默认 `https://api.anthropic.com`，模型 ID 用户填写；
- DeepSeek：`https://api.deepseek.com/anthropic`，模型 ID 用户填写；
- Ollama：本地 Anthropic 兼容端点，模型 ID 用户填写；允许空 Key，但必须实际连接成功；
- Custom：任意 Anthropic 兼容 Base URL。

注入方式：

- `ANTHROPIC_BASE_URL`（Claude 官方可留空）
- `ANTHROPIC_API_KEY`（用户自己的 Key；Ollama 等本地端点可为空）
- SDK `model` 参数 = `model_id`

每个端点首次保存后必须完成一次最小真实验证：单轮回复成功，并至少完成一次工具调用。未通过则标记“未验证”，不默认可用；错误展示原始信息，不静默换模型。

思考能力：

- 第一版不强制设置 thinking/effort，沿用 CLI/提供商默认；
- 不因为 Hino 接入而关闭 Claude 原生 thinking；
- DeepSeek/Ollama 是否支持 thinking、工具调用、上下文长度，逐项实测，不承诺与 Claude 等价。

### 4.4 全局模型切换

- 同一端点 + 同一模型：保留原 CLI session，继续 resume。
- 换端点或换模型 ID：下一回合直接重建 session，不先尝试 resume。
- 只换 Key（端点与模型不变）：保留 session 和已保存的 `session_id`，下一回合使用新 Key。
- 激活模型在回合开始时快照；回合进行中修改设置不影响当前回合，下一回合生效。
- 重建时 Hino 消息记录保留，但明确提示“模型上下文已重新开始”，不能假装旧上下文仍在。
- 首次从 `--print` 迁移到 SDK 时：一次性清空 `agent_sessions` 的 session_id 并记录配置根变更，不删除 Hino 消息；旧 transcript 的归属与清理按 5.5 处理。

## 5. 交互、权限与会话

### 5.1 权限模式映射

| Hino 模式 | SDK `permissionMode` | 说明 |
|---|---|---|
| 请求批准 | `default` | 原生工具逐个回调审批 |
| 辅助批准 | `acceptEdits` | 文件编辑自动批准，其余仍按 SDK 语义 |
| 完全访问 | `default` + `canUseTool` 自动放行非交互工具 | 保留 Ask/Plan 交互；若 SDK 能证明 `bypassPermissions` 不跳过 Ask/Plan，才可改回 |

`allowedTools` 只预放行 Hino 只读 MCP 工具，但它不是 `canUseTool` 的保证：`acceptEdits`、已有 allow 规则、CLI 内部判断都可能在回调前直接批准工具。因此：

- 不把“审批卡一定出现”建立在 `allowedTools` 白名单上；
- Hino 写操作 MCP 工具（提醒、Codex 委托等）在 Rust 执行前自行审批，与回调是否触发无关；
- Ask/Plan 必须始终可交互；若某权限模式跳过 Ask/Plan 回调，必须调整映射或接入方式，不能静默跳过。

### 5.2 `canUseTool` 分支

- `AskUserQuestion`：
  - 显示问题卡片；
  - 支持多问题、`multiSelect`、自由文本/Other；
  - 返回 `updatedInput.answers`；
  - 不允许自动回答。
- `ExitPlanMode`：
  - 显示计划卡片；
  - 计划正文只从当前 SDK session 的真实 assistant `tool_use`（name=`ExitPlanMode`，`input.plan`）获取，由桥在发出请求前缓存；
  - 不从工作区任意文件猜测或兜底读取计划；
  - 拿不到正文时卡片明确显示“未能取得计划正文”，禁止批准，只能拒绝或等待；
  - 批准返回 allow，拒绝返回 deny + 用户理由。
- 其他工具：
  - 复用现有工具权限卡，展示真实 `tool_name` 和 `input`；
  - 允许/拒绝真实回传；
  - 不依赖 `approve_tool` MCP；Hino MCP 写操作在 Rust 执行前单独审批。

### 5.3 权限组合验收

必须在三种 Hino 权限模式下分别验证 Ask/Plan 与审批行为：

- 请求批准：Ask/Plan 回调可交互，原生工具逐个审批；
- 辅助批准：Ask/Plan 回调可交互，文件编辑按 `acceptEdits` 自动批准，但 Hino MCP 写操作仍需审批；
- 完全访问：Ask/Plan 仍可交互，非交互工具自动放行；Hino MCP 写操作按现有产品语义处理。

若某组合跳过 Ask/Plan 回调，必须修改映射（例如完全访问改用 `default` + `canUseTool` 自动放行）直到交互可用。不得以“标注该模式不支持交互”通过阶段 1 gate；确实无法实现时按阻塞项报告，不计通过。

### 5.4 流式、停止、恢复

- 流式：启用 `includePartialMessages`，映射到现有前端流式事件。
- 不设置整回合超时：回合时长由模型和工具决定，Hino 不因固定时长自动终止；只有用户主动停止、关窗或进程失败才终止。
- 停止：
  - Rust 向桥发送 stop；
  - Ask/Plan/权限等待中也要取消请求并清理卡片；
  - 桥调用 SDK abort；
  - 超时后 Rust 终止 Node/CLI 进程树；
  - DB 消息标记 `stopped`。
- 关窗：发送 shutdown，等待短暂超时后清理进程树，避免孤儿进程。
- 恢复：继续使用 `agent_sessions.session_id`；workspace 切换沿用现有失效逻辑。
- 后台：沿用 CLI 原生 `run_in_background`；跨轮并发仍标“未证明”，不写成已支持。

### 5.5 配置根归属与隐私清理

- `agent_contexts`/`agent_sessions` 增加 `config_root`（或等价的配置根标识），记录 transcript 所属配置根。
- 清理只删除 Hino 已登记拥有的 session ID；禁止目录级枚举所有 UUID 后删除。
- 旧 `legacy_cleanup`（用户全局配置目录）在首次迁移时一次性处理：只删除 Hino 在旧配置根登记过的 session，不扫描、不删除用户其他 Claude Code 会话；完成后写入 settings 标记。
- 隐私 epoch、人格变化、会话/Bot 删除、Bot 自动记忆清理继续沿用现有生命周期，且跨配置根仍能定位。
- transcript、debug/todos/session-env/file-history 等附带文件只在 Hino 拥有的根与已登记 session 范围内删除。
- 无法确定归属时明确报错并阻止清理，不猜测删除。

## 6. 分阶段实施与验收

阶段 1 是产品集成的 gate：未通过项不得以“后续修复”为由进入阶段 2；失败项按阻塞报告。

### 阶段 1：内置运行时兼容性（隔离探针，不改产品代码）

目标：确认 SDK 自带 CLI + Hino 独立配置能完成关键交互。

验收项：

1. SDK 0.3.317 自带 CLI 2.1.317 正常启动。
2. `AskUserQuestion` 单问题/多问题/多选/自由文本。
3. `ExitPlanMode` 批准/拒绝；计划正文来自当前 session 的真实 `tool_use`；正文缺失时禁止批准。
4. 原生工具权限允许/拒绝；`acceptEdits` 下文件编辑自动批准、Hino MCP 写操作仍需审批。
5. 三种 Hino 权限模式下的 Ask/Plan；完全访问仍可交互。
6. 证明 `allowedTools` 和已有 allow 规则不会绕过 Hino MCP 写操作审批。
7. 人格、Bot 自动记忆、项目 `CLAUDE.md`、Hino 记忆 MCP。
8. SDK session 创建与 resume；同端点同模型保留、只换 Key 保留、换端点/模型直接重建。
9. 思考参数不被 Hino 强制覆盖。
10. 独立 `CLAUDE_CONFIG_DIR` 生效，不写全局配置。
11. `env` 显式构造：保留系统变量，清除继承认证/云厂商/模型覆盖变量；记录实际端点、模型和 `apiKeySource`。
12. 用户自己的 Claude API Key 最小真实调用。
13. DeepSeek Anthropic 兼容端点最小真实调用（至少一次工具调用）。
14. 隔离配置根内验证 session 归属与精确清理，不误删其他 session。
15. 本机 CLI 2.1.312 仅做可选回退验证，不作为发布门槛。

证据：`.local/native-parity/sdk-embedded/` 下的 JSON 与报告；不把假 API 结果当作真实模型验收。

### 阶段 2：Node 桥 + Rust/UI 最小集成

验收项：

1. 现有 Bot 通过 SDK 正常聊天和调用原生工具。
2. 人格、长期记忆 MCP、会话归属、执行目录保持。
3. Ask 卡片显示、回答、Agent 继续。
4. Plan 卡片显示、批准/拒绝、Agent 继续或修改；正文缺失时禁止批准。
5. 原生工具权限卡允许/拒绝真实生效；三种权限模式语义与现有 Hino 一致。
6. Hino MCP 写操作在 Rust 执行前审批，不受 `allowedTools`/`acceptEdits` 影响。
7. 流式输出正常。
8. 停止（含 Ask/Plan/权限等待中）后无 Node/CLI 孤儿进程。
9. 关窗后进程正常退出。
10. 会话恢复；模型切换按 4.4 保留或重建。
11. `--print` 回退由用户主动触发、只影响后续回合；Ask/Plan 缺失明确标注，执行中失败不自动重放。
12. 独立配置根与实际 `env` 生效，不写全局配置。

### 阶段 3：模型配置、导入与自带运行环境

验收项：

1. 干净 Windows 用户环境，无 Claude Code/Node/CC Switch；CLI 不继承旧认证/云厂商/模型变量。
2. 安装 Hino 后可直接启动。
3. 配置一个全局模型后可聊天、调用工具。
4. 导入本机 Claude Code 扩展后，Skills/Agents/Commands/Plugins/Hooks/`CLAUDE.md`/rules/用户级 MCP 实际加载可用。
5. 导入区分插件载荷与缓存，报告未加载项；导入前后源全局配置不变。
6. 导入不写全局配置，不导入凭证、`permissions.allow`、`env`/`apiKeyHelper`/`model` 和会话 transcript。
7. 切换 Claude/DeepSeek 后新回合可用；同端点同模型保留 session，换端点/模型直接重建并提示。
8. 安装包内含 CLI 和 Node，不依赖系统安装。
9. 旧配置根 transcript 精确清理：只删 Hino 登记 session，不影响用户其他 Claude Code 会话。
10. 卸载/删除 Hino 配置目录后无全局配置残留。

### 阶段 4：日常使用验收

在隔离数据库和真实 GUI 中确认：

- 人格、记忆、Ask、Plan、权限、真实工具执行协同；
- 停止、关窗、恢复、模型切换；
- 错误可见、无静默回退；
- 不宣称未验证的并发/跨轮后台能力。

## 7. 测试矩阵

| 类别 | 用例 | 期望 |
|---|---|---|
| 启动 | 干净环境启动 | 无 Node/Claude 依赖错误 |
| 环境 | 继承 `ANTHROPIC_*`/云厂商变量 | CLI 不接收；实际端点/模型来自 Hino 设置 |
| 模型 | Claude Key | 正常回复 |
| 模型 | DeepSeek 兼容端点 | 正常回复 + 至少一个工具调用 |
| 模型 | 错误 Key/URL | 明确错误，不静默换模型 |
| 模型 | 只换 Key | session 保留 |
| 模型 | 换端点或模型 | 直接重建，不先 resume，提示上下文重开 |
| 人格 | 两个 Bot | 各自人格前缀不串 |
| 记忆 | Hino MCP 检索 | 真实调用并回答 |
| 配置 | 独立 config dir | 全局 `~/.claude` 不被写 |
| 导入 | 全局扩展（含 rules） | 复制成功，实际加载，源不变 |
| 导入 | 插件载荷/缓存 | 只导入载荷，缓存跳过并报告 |
| 导入 | 凭证/transcript/allow/env | 明确跳过 |
| Ask | 单选/多选/多问题/自由文本 | 回答回传，Agent 继续 |
| Plan | 批准 | 退出计划模式并继续 |
| Plan | 拒绝 | 不执行，模型可修改 |
| Plan | 正文缺失 | 禁止批准，明确提示 |
| 权限 | 允许/拒绝 | 文件真实写入/不写入 |
| 权限 | 三种模式 | 语义与现有 Hino 一致 |
| 权限 | `acceptEdits` + Hino MCP 写 | 仍走前置审批 |
| 权限 | 完全访问 + Ask/Plan | 仍可交互 |
| 停止 | Ask/Plan/工具等待中 | 取消并清理 |
| 关窗 | 回合进行中 | 无孤儿进程 |
| 恢复 | 重启后继续 | 同 session 或明确重建 |
| 清理 | 旧配置根 + 混合 session | 只删 Hino 登记 session |
| 回退 | 执行中失败 | 报告失败，不自动重放 |
| 回退 | 用户主动降级 | 后续回合 print，标注 Ask/Plan 缺失 |

## 8. 风险与待验证

| 风险 | 处理 |
|---|---|
| SDK 自带 CLI 2.1.317 与 2.1.312 行为差异 | 发布用自带 CLI；本机 CLI 只做开发回退 |
| `canUseTool` 可能被 `allowedTools`/`acceptEdits`/allow 规则绕过 | 不以回调为唯一入口；Hino MCP 写操作前置审批；三种模式单独验收 |
| `bypassPermissions` 可能跳过 Ask/Plan | 完全访问改用 `default` + `canUseTool` 自动放行；跳过即阻塞项，不作为“不支持”通过 |
| Plan 正文来源不稳定 | 只取当前 session 的真实 `tool_use.input.plan`；拿不到禁止批准，不读工作区文件兜底 |
| 继承环境泄漏旧认证/模型/云厂商变量 | 显式构造 `env`；清除相关变量；记录实际端点/模型/`apiKeySource` |
| 导入 settings 的 allow/env 绕过 Hino | 按类别合并；不导入 `permissions.allow`、`env`、`apiKeyHelper`、`model` |
| 插件缓存/外部依赖/失效 marketplace | 区分载荷与缓存；导入后实际加载验证；报告未加载项 |
| 旧 transcript 清理归属丢失 | 记录 `config_root`；只删 Hino 登记 session；禁止目录级枚举误删 |
| 导入扩展与 Hino 配置冲突 | 默认跳过同名；覆盖需确认 |
| DeepSeek/Ollama 兼容不等于能力等价 | 逐项实测，标“兼容模型”，不承诺原生同等 |
| Node/CLI 进程树残留 | 桥 stop + 超时 + Rust 进程树清理；关窗测试 |
| 回退被误解为自动重放 | 执行中失败只报告；用户主动降级仅影响后续回合 |
| 安装包体积 | 最终构建实测；不引用隔离安装数字 |
| SDK/CLI 更新 | 私有使用手动更新；SDK 与自带 CLI 锁定同版本 |
| 合规 | 未修改官方 CLI、仅自己/家人使用、自己 Key、不转售/不代登录 |

## 9. 回退策略

- 默认 `sdk`；执行中失败只报告失败和已知结果，不自动重放本回合。
- 用户主动选择“降级到 print”后，后续回合使用 `print`；界面标注“降级模式：Ask/Plan 不可用”。
- print 回退使用内置 CLI（或显式配置的开发 CLI）、Hino 配置目录和当前全局模型，不回到用户全局配置或旧模型。
- 不自动回退后继续假装是 SDK。
- 回退不改变 Bot 人格、记忆、会话归属；但 Ask/Plan 能力不可用；session 可能需要重建，必须明确提示。
- 本机 CLI 2.1.312 仅作为开发/临时回退，不作为产品承诺。

## 10. 预期改动文件

> 仅用于评审范围，不代表已授权实施。

后端：

- `src-tauri/src/claude_sdk.rs`（新）
- `src-tauri/src/claude.rs`（抽共享、保留 print）
- `src-tauri/src/claude_files.rs`（配置根归属与精确 session 清理）
- `src-tauri/src/chat.rs`
- `src-tauri/src/commands.rs`
- `src-tauri/src/db.rs`
- `src-tauri/src/migrations.rs`（schema 15：`015_agent_models.sql`；配置根字段属于已占用的 `014_agent_config_root.sql`）
- `src-tauri/src/models.rs`
- `src-tauri/src/tool_permission.rs`
- `src-tauri/src/lib.rs`（AppState / 运行时选择）
- `src-tauri/src/memory_mcp.rs`（仅配置传递与写操作前置审批，不改协议）

前端：

- `src/components/ChatPanel.tsx`
- `src/components/ToolPermissionCard.tsx`（复用/扩展）
- 新增 Ask/Plan 卡片组件（含“正文缺失禁止批准”状态）
- 设置页新增“Agent 模型”“导入本机 Claude Code”（含分类预览与加载结果）
- 相关类型与测试

资源与构建：

- `src-tauri/resources/agent-sdk/bridge.mjs`
- `src-tauri/resources/agent-sdk/node.exe` 与 SDK 依赖
- `src-tauri/tauri.conf.json`
- `tools/prepare-agent-sdk.ps1`

## 11. 成功标准

满足以下条件才算达到“日常使用”：

1. 干净 Windows 环境安装后，不装 Claude Code/Node 也能启动，且不继承旧认证/云厂商/模型变量。
2. 只配置一个全局模型即可对话。
3. 人格、Bot 记忆、会话归属、执行目录正常。
4. Ask/Plan/权限/真实工具结果在真实 GUI 中协同正常；三种权限模式均能交互。
5. Hino MCP 写操作始终走前置审批，不被工具预放行绕过。
6. Plan 正文缺失时不能批准，不伪造计划。
7. 停止、关窗无孤儿进程。
8. 恢复和模型切换行为明确，不伪造上下文。
9. 导入扩展（含 rules/插件载荷）实际可用，且不修改全局 Claude Code 配置。
10. 旧配置根 transcript 精确清理，不误删用户其他 Claude Code 会话。
11. 失败时只报告失败；用户主动降级后后续回合可见降级，不自动重放。
12. 未验证项在报告中如实标注。

## 12. 已确认事项与剩余边界

用户 2026-11-03 确认按本计划建议执行：

1. 完全访问模式沿用现有产品语义：只在需要审批的模式弹卡，提醒/Codex 委托不在完全访问下额外拦截。
2. 接受“每回合一个 Node 桥”的 MVP 形态；启动延迟明显时再改常驻桥，协议不变。
3. 导入默认不导入 `permissions.allow`，牺牲原有自动放行规则以保住 Hino 审批。
4. 首次从 print 迁移到 SDK 时清空 CLI session、保留 Hino 消息，接受。
5. DeepSeek/Ollama 预设只作为可编辑模板，不承诺能力等价，接受。

审核提出的 7 条修正已写入正文，不再列为待决问题。

历史阶段执行限制已由后续实际实施与验收记录取代，不再作为当前停步或开工指令。后续开发只执行用户当前授权；不要因本计划保留原始阶段清单而重跑已通过项目。
