# Hino 插件规范（v1）

更新：2026-11-07。适用宿主：Hino 0.3.0 内置官方 SDK 版本，插件 API 1。
本文是插件包、清单、生命周期、通信与配置的权威约定；实现在 `src-tauri/src/plugins/` 与 `src/plugins/host.ts`。

## 1. 能力与边界

插件包可以声明以下能力，宿主按声明加载，未声明即不存在：

| 能力 | 作用 | 入口 |
|---|---|---|
| `appearance` | 外观贡献（声明式 CSS 背景或隔离前端背景页） | 清单 `appearance` |
| `ui` | 插件自己的设置页面（在插件管理器卡片内嵌显示） | 清单 `ui.entry` |
| `server` | Node 后台进程（发现、下载、外部服务等） | 清单 `server.entry` |
| `media` | 通过宿主媒体入口访问插件数据目录内的大文件 | 无入口，运行时命令 |

宿主不提供：任意 DOM Hook、直接访问 zustand/React 内部、替换聊天消息组件、直接调用 Hino 内部 IPC、访问模型凭证或记忆上下文。后台进程是可信本机程序，不是 OS 沙箱。

## 2. 包格式

- 容器：ZIP，建议扩展名 `.hino-plugin`，清单 `manifest.json` 位于压缩包根目录。
- 上限：5000 个条目、解压后 100 MiB（压缩包也有同样上限），清单最大 256 KiB。
- 路径：只允许普通相对路径；拒绝绝对路径、`..`、反斜杠、符号链接、Windows 保留名称、尾随空格/点，以及大小写折叠后重复的条目。
- 安装不执行任何脚本，不运行 npm、不编译、不联网。
- 代码、配置与用户数据分离：包内文件是只读版本目录，用户数据在 `plugins/data/<id>/`。

目录布局（宿主数据根下）：

```text
plugins/
  installed/<id>/versions/<version>/    # 已安装版本，包内容
  staging/                               # 安装/更新暂存，成功后原子切换
  data/<id>/                            # 插件用户数据（删除时可选择保留）
```

## 3. 清单

```json
{
  "manifestVersion": 1,
  "pluginApi": 1,
  "id": "wallpaper-engine",
  "name": "壁纸引擎",
  "version": "1.4.4",
  "description": "可选",
  "capabilities": ["appearance", "ui", "server", "media"],
  "appearance": { "kind": "surface", "entry": "ui/background.html" },
  "ui": { "entry": "ui/settings.html", "title": "壁纸引擎" },
  "server": { "entry": "server.mjs" },
  "config": [],
  "restart": { "enable": false, "disable": false, "update": false, "config": false }
}
```

校验规则：

- `manifestVersion` 必须为 1，`pluginApi` 必须为 1；不兼容直接拒绝安装。
- `id`：小写字母、数字、连字符；`version`：`1.0.0` 形式；`name`：1–80 字符。
- `capabilities` 只接受 `appearance`/`ui`/`server`/`media`，重复或未知能力拒绝。
- 声明能力却缺少对应入口、或提供入口却未声明能力，拒绝。
- 入口必须是包内普通相对路径且实际存在。
- `config` 键唯一，类型只接受 `boolean`/`number`/`range`/`select`/`text`；`select` 必须有选项，默认值必须满足声明的类型和范围。
- `restart.enable/disable/update` 分别表示启用、停用、版本更新要等 Hino 重启；`restart.config` 只重启该插件的 Node 后台。默认全部为 `false`。

### 外观贡献

- `kind: "declarative"`：`background` 只能是渐变、`#hex`、`rgb()/rgba()/hsl()/hsla()`；禁止 `url(`、`<`、脚本。
- `kind: "surface"`：`entry` 指向包内 HTML，宿主以隔离 iframe 铺满窗口底层。
- `panelAlpha`（0–100）/`panelBlur`（0–100）是默认玻璃参数；若清单留空，则分别读取配置键 `panelAlpha`/`panelBlur`（`range`/`number`），从而允许用户在插件设置里实时调整。
- 同一时间只允许一个活动背景提供者；启用第二个会被明确拒绝。

## 4. 配置

- 配置值保存在 Hino settings 键 `plugin.config.<id>`，更新前的旧值备份在 `plugin.config.backup.<id>`。
- 安装后使用清单默认值；升级保留仍符合新清单的值，失效值恢复新默认值；删除时按用户选择清理或保留。
- 读取/写入命令 `plugin_config` / `save_plugin_config`；写入时按声明类型校验（`range` 检查 min/max，`select` 检查选项，`text` 限制长度）。
- 前端页面通过桥 `config.get` / `config.save` 读写，保存只提交本次变更字段。
- 配置变化通知后台 `config.changed`；`restart.config: true` 时改为重启后台进程。前端页面每次配置变化都会收到 `config` 消息。

## 5. 生命周期与状态

启用：

1. 检查清单与配置；
2. 若有 `server`，启动后台并以 `initialize` 握手，10 秒内未就绪则失败；
3. 后台就绪后才挂载前端页面（`ui` 与 `surface`）；
4. 状态 `running`（无后台插件为 `enabled`）。

停用：先停止接受新请求，再停止后台进程（先 `shutdown`，失败时结束进程树），移除页面与外观贡献，最后置为 `disabled`。

启动恢复：应用启动时对已启用插件重新执行启用流程；`--skip-plugins` 或环境变量 `HINO_SKIP_PLUGINS=1` 可整体跳过插件启动，用于某插件导致界面异常时进入管理器处理。

状态显示：

| 值 | 含义 |
|---|---|
| `disabled` | 未运行 |
| `enabled` | 已启用且无后台组件 |
| `running` | 必需组件（含后台）已就绪 |
| `error` | 启动失败，带可查看错误 |
| `pending-enable` / `pending-disable` | 用户意图已保存，等待重启生效 |
| `pending-update` / `pending-delete` | 文件被占用或运行限制，操作将在下次启动完成 |

更新与恢复：先完整解包并校验，再切换。已启用插件的新后台完成握手后才提交版本和配置；握手失败会尝试恢复旧后台。更新增加能力时先停用，由用户重新启用。跨版本更新保留上一版本与配置备份，`rollback_plugin` 恢复其版本和配置，插件自有数据迁移由插件负责。同版本再次安装需要显式 `replace: true`，成功后宿主重新挂载页面；同版本旧包仅保留至本次切换完成。声明重启更新时，跨版本候选包先暂存，重启后才切换，停用待重启期间旧后台仍运行。

## 6. 安装与管理命令

宿主命令（前端 `src/plugins/host.ts` 封装）：

| 命令 | 参数 | 说明 |
|---|---|---|
| `list_plugins` | — | 列表与状态 |
| `install_plugin` | `path`, `replace` | 安装/升级 `.hino-plugin`；默认停用 |
| `set_plugin_enabled` | `id`, `enabled` | 启停 |
| `delete_plugin` | `id`, `purgeData`, `purgeConfig` | 删除；可选择保留数据/配置 |
| `rollback_plugin` | `id` | 恢复上一版本 |
| `plugin_config` | `id` | 合并默认值后的配置 |
| `save_plugin_config` | `id`, `values` | 校验并保存 |
| `plugin_appearance` | — | 当前活动外观快照（含配置） |
| `plugin_media_url` | `id`, `path` | 插件数据目录内文件的可访问 URL |
| `plugin_server_call` | `id`, `method`, `params` | 调用插件后台方法 |
| `plugins_startup_skipped` | — | 本次启动是否跳过插件 |

## 7. 前端页面与通信

- 背景页与设置页均为 `<iframe sandbox="allow-scripts">`：不透明源、无 `allow-same-origin`，无法读取宿主 DOM，宿主也无法读取插件 DOM。表单交互由脚本校验并调用桥，例如待办样例使用 `type="button"` 和输入框的 Enter 处理；iframe 禁用原生表单提交。
- 页面内即使存在 `__TAURI_INTERNALS__`，调用也会被宿主拒绝（Origin 校验）；插件不得依赖 Tauri IPC。
- 通信使用 `postMessage`，消息必须带 `__hino: 1`：

| 类型 | 方向 | 说明 |
|---|---|---|
| `ready` | 页面 → 宿主 | 页面脚本就绪；宿主随后发送 `init` |
| `init` | 宿主 → 页面 | `{ pluginId, mode, config, theme }`，`mode` 为 `background`/`settings` |
| `config` | 宿主 → 页面 | 配置变化推送 |
| `theme` | 宿主 → 页面 | 当前主题变化，`payload` 为 `light` / `dark` |
| `request` | 页面 → 宿主 | `{ id, method, params }` |
| `response` | 宿主 → 页面 | `{ id, ok, result }` 或 `{ id, ok: false, error }` |

新页面建议发送 `{ __hino: 1, type: "ready", transport: "port" }`。宿主通过 `init` 的 `event.ports[0]` 传回 MessagePort，此后的请求和事件走该端口。原 API 1 页面继续支持窗口消息。页面接收窗口消息时检查 `event.source === parent`，宿主把调用绑定到页面所属的插件和运行代次。换包或停用后旧页面请求将失效。

开放方法：`config.get`、`config.save`、`media.url`、`server.call`。其他方法返回“宿主未开放插件方法”。

页面内引用包内资源请使用相对路径或者通过 `media.url` 获取数据目录文件 URL；不要把包含自定义协议版本段和 token 的 URL 写死。

## 8. 资源与媒体

- 包内文件：宿主自定义协议（Windows 为 `http://hino-plugin.localhost/<id>/<version>/<path>`），仅限 URL 指向的已安装版本目录，单文件最大 16 MiB，拒绝越界路径。
- 大媒体：宿主跑 loopback HTTP（`127.0.0.1` 随机端口），只向已启用且声明 `media` 的插件签发独立 token，后台停止或退出后撤销。只允许 `plugins/data/<id>/` 内文件、支持 Range，返回 206。前端应直接使用 `media.url` 返回值，不得自行拼接或把大文件塞进 JSON。
- 插件也可以在自己的后台进程里运行自有 loopback 媒体服务（壁纸插件即如此，因为 Web 壁纸的相对资源需要把 token 放在路径前缀）。这属于插件自身实现，宿主不代理、不保证；宿主媒体入口仍是通用推荐方式。
- 前端页面 10 秒内未就绪会显示错误，聊天入口不受影响。

## 9. 后台进程

- 使用 Hino 内置 `resources/agent-sdk/node.exe`，不依赖开发机全局 Node。
- 每个插件一个进程，工作目录为当前版本目录，`HINO_PLUGIN_ID/HINO_PLUGIN_VERSION/HINO_PLUGIN_DATA` 作为上下文。
- 环境变量被清理：不继承 `ANTHROPIC_*`、`CLAUDE_*`、模型凭证、记忆内容；只保留 Windows 基本运行变量。
- 协议：stdin/stdout 逐行 JSON-RPC 2.0。

握手与调用：

```text
宿主 → {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"pluginId","version","dataDir","config"}}
插件 → {"jsonrpc":"2.0","id":1,"result":{"ok":true,...}}
宿主 → {"jsonrpc":"2.0","id":5,"method":"<自定义方法>","params":{...}}   // 30 秒超时
宿主 → {"jsonrpc":"2.0","method":"config.changed","params":{"config":...}} // 通知，无 id
宿主 → {"jsonrpc":"2.0","method":"shutdown"}                                // 通知
```

- 插件可用 `{"jsonrpc":"2.0","method":"log","params":{"message":"..."}}` 回传日志（stderr 尾部也会作为错误证据保留）。
- `initialize` 必须 10 秒内返回 `{ok:true}`；方法调用 30 秒超时；单条消息上限 1 MiB，同时在途请求最多 16 条；异常退出会被检测并显示退出码与 stderr 摘要。
- 停止时先 `shutdown`，超时后结束进程树；应用退出时统一清理所有插件进程。

## 10. 打包

`tools/pack-plugin.ps1` 从准备好的插件目录生成包（ZIP 条目使用正斜杠，保证解压路径正确）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools/pack-plugin.ps1 `
  -Source plugins/wallpaper-engine `
  -Output .local/plugin-packages/wallpaper-engine-1.4.4.hino-plugin
```

脚本会检查清单、入口、包体大小和 Windows 路径。宿主安装时独立做最终校验。打包前自检：`manifest.json` 位于 Source 根；入口文件存在；不包含 `node_modules`、测试夹具、绝对路径配置或密钥。

## 11. 兼容与承诺规则

- 只承诺已验证的能力组合；未验证的壁纸类型、GPU/独立渲染、安装包（release）形态、生产数据库升级、非 Windows 平台必须显式标注“未验证”。
- 插件 API 或清单版本升级必须新增能力/字段而不是改变既有语义；旧包在旧 API 上仍应可安装或给出明确不兼容提示。
- 界面异常时的逃生入口是“跳过插件启动”，不是自动禁用插件或修改插件文件。

移植步骤和参考插件见 [插件移植指南](PLUGIN_PORTING_GUIDE.md)。
