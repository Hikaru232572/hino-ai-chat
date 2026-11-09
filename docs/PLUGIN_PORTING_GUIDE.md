# DSH 插件移植指南

更新于 2026-11-07。Hino 后续的应用插件统一从 DSH 移植。给 Agent 一个 DSH 插件链接，或者可唯一定位的插件名，并说「把这个 DSH 插件移植到 Hino」。Agent 负责读源码、适配、打包和验收，Hino 通过插件管理器安装产出的 `.hino-plugin`。

先按上游实际使用方式列出核心能力和宿主依赖，再对照 [Hino 插件规范](PLUGIN_SPEC.md)。已覆盖的能力在插件包内适配，日常安装和更新使用同一份 Hino 构建。若现有接口确实无法承载某项上游核心功能，交付时说明具体缺口、能否在插件内补足，以及哪些功能已用真实样本验证。以壁纸为例，DSH 支持 Scene 的实时渲染，Hino 1.4.4 对它仍是部分移植。Application 属于上游也排除的类型。

## 1. 先判断能否移植

按顺序回答四个问题：

1. **它依赖原宿主的什么？** 路由注册、Web 服务器、React/Vue 注入、原宿主 IPC、原宿主数据库、原宿主登录态、原宿主打包器。
2. **其中哪些是“宿主能力”，哪些是“插件自己的业务”？**
   - 宿主能力 → 换成 Hino 插件接口（见第 3 节）；
   - 插件业务（发现、解析、下载、渲染、缓存）→ 留在插件后台或前端，不要塞回宿主。
3. **它需要的系统能力是否只是本机文件/进程/网络？** Hino 后台是可信任本机 Node 进程，可以使用 `node:fs`、`node:http`、`node:child_process`；但没有 OS 沙箱承诺。
4. **哪些能力无法在不改变 Hino 架构的前提下提供？** 例如 GPU 独占、独立渲染进程、系统级覆盖窗口。这类能力必须单列评估，不能用静态预览或假 UI 冒充。

## 2. DSH → Hino 对照表（以 wallpaper-engine 1.4.2 为例）

| 上游（DSH） | Hino 移植 | 归属 |
|---|---|---|
| 宿主侧注册 webserver 路由，把媒体目录挂到 DSH 服务 | 插件后台自己监听 `127.0.0.1` 随机端口，token 放在路径前缀，支持 Range | 插件 |
| 客户端作为 `dsh-client-runtime` 注入 React 界面 | `ui/settings.html` 通过 sandbox surface 显示，`bridge.js` 访问宿主 | 插件 + 宿主接口 |
| DSH 设置 schema 驱动的配置面板 | `manifest.config` + `config.save`；复杂选择（壁纸列表）由插件设置页自己渲染 | 插件 + 宿主接口 |
| 直接把媒体路径塞进 React 状态 | 后台返回 `{origin, token, key}`，前端拼 `/p/<token>/<key>/<file>` | 插件 |
| 把背景直接挂到 DSH 页面 DOM | `appearance.kind: "surface"`，宿主提供固定背景层，`pointer-events: none` | 宿主 |
| 玻璃效果改 DSH 组件样式 | 宿主外观变量 `--plugin-panel-alpha/--plugin-panel-blur`，侧栏与输入区使用玻璃效果，聊天内容区保留半透明衬底；停用即恢复 | 宿主 |
| WebWallGL 捆绑渲染 Scene 壁纸 | 未移植：首版明确返回“不支持”，不以静态预览替代 | 不承诺 |
| X11（Linux）支持 | 未移植：当前只在 Windows/WebView2 验证 | 未验证 |
| 原插件的旋转播放、上传、忽略列表、属性编辑器 | 未移植：首版只保留选择、图片/视频/Web 渲染、基础外观参数 | 未实现（非缺陷） |

## 3. 移植步骤

1. **固定来源**：记录上游仓库、提交、许可、必须保留的功能和依赖宿主的功能。参考 `plugins/examples/declarative-appearance`、`plugins/examples/frontend-surface` 或 `plugins/examples/dsh-todo` 选择最小结构。自建插件目录只放 `manifest.json` 与实际需要的 `ui/`、`server.mjs`、`assets/`。
2. **拆清单**：能力只声明真实需要的（`appearance`/`ui`/`server`/`media`）；入口必须是包内相对路径。外观参数放进 `config`（`panelAlpha`/`panelBlur`），不要写死在清单里，否则用户无法调。
3. **搬后台**：把原宿主里的文件发现、扫描、转码、外部服务搬进 `server.mjs`，实现 `initialize` 握手与自定义方法；配置变化用 `config.changed` 通知，必要时重启插件生效。
4. **换媒体**：
   - 小文件、包内资源：相对路径即可；
   - 大媒体、用户数据：优先 `media.url`（宿主 loopback + token + data 目录 allowlist + Range）；
   - 需要“目录 + 相对资源”的 Web 内容（如 Web 壁纸、本地 HTML 应用）：插件后台自建 loopback 服务，把 token 放在路径前缀，否则相对 URL 会丢掉查询参数 token；
   - 无论哪种方式，只允许访问扫描到的项目目录或 `HINO_PLUGIN_DATA`，禁止变成任意磁盘读取接口。
5. **搬前端**：按需提供背景页或设置页；不要假设能读宿主 DOM；所有宿主交互走 `__hino:1` 桥。页面脚本就绪后主动发送带 `transport: "port"` 的 `ready`（可复制待办样例的 `ui/bridge.js`），否则宿主 10 秒后显示错误。
6. **安全**：所有来自 `project.json` / 用户输入的相对路径都要 拒绝字面越界路径，并在打开文件前用 `realpath` 检查实际目标仍在授权目录内；拒绝 `..`、绝对路径、反斜杠；不要信任插件包内符号链接（宿主安装时已拒绝）。
7. **打包自检**：用 `tools/pack-plugin.ps1`，确认清单在根、入口存在、无 `node_modules`、无本机绝对路径配置、无密钥。
8. **验收**：安装 → 启用 → 配置 → 停用 → 重启恢复 → 更新/回滚/删除；停止后检查进程、端口、页面、外观是否全部释放。

## 4. 壁纸插件移植记录

- 上游：`dsh-plugin-wallpaper-engine` 1.4.2，提交 `17f659a`，MIT，仓库 `https://github.com/elysia395/dsh-wallpaper-engine`。
- 已保留：Steam 注册表/`libraryfolders.vdf` 发现、`workshop/content/431960`、WE `projects/defaultprojects|myprojects`、`project.json` 的 `type/file/preview/preset(customdirectory/image/switchtimes)`/`schemecolor`、图片幻灯片、预览图、媒体 Range。
- 已替换：DSH webserver → 插件自有 loopback；React 注入 → sandbox surface + bridge；DSH 设置 schema → Hino `config` 与插件设置页。
- 未实现：Scene/Application 渲染（WebWallGL 与 WE 资产管线未移植）、WE 属性编辑器、播放列表轮换、上传/忽略列表、Linux/X11。
- 新增（Hino 特有）：`extraRoots` 配置，用分号分隔的附加扫描根，支持便携项目与夹具验证。
- 已知限制：Web 壁纸若在 HTML 中使用绝对路径 `/assets/...` 会落到媒体服务根而不是项目目录；首版未改写。Scene 不在兼容承诺内。

## 5. 第二个真实样本：DSH 待办清单

- 来源：[dennisrongo/dsh-plugins 固定提交](https://github.com/dennisrongo/dsh-plugins/tree/c6e06d6ee21dfd4955555ccb7036a8cb4d6355a4/plugins/dsh-todo)，MIT。Hino 版源码在 `plugins/examples/dsh-todo`。
- 保留上游任务模型、SQLite schema/迁移和存取实现；Hino 插件数据目录代替 DSH 工作区。用通用 `server.call` 处理列表、创建、编辑、完成与删除。插件进程内同步写入，修订号拒绝重复提交旧状态。
- 把 DSH 客户端注入改为独立设置页。工作区发现、CLI、会话关联、任务扫描与建议等宿主集成不在此移植范围内。
- 这份样本只声明 `ui` 和 `server`。交付包应附上游来源与许可证、已移植能力、未移植差异、打包命令和实际验收结果。

## 6. 验收清单（可直接复用）

- 安装后管理器显示正确 id/名称/版本，默认停用。
- 启用后后台 `running`；前端页面由包内资源加载，无需改 Hino 静态 import。
- 图片/视频/Web：实际渲染证据（图片 `naturalWidth`、视频 `loadedmetadata` + seek、Web 相对资源 + 嵌套目标）。
- 停用：页面移除、外观撤销、播放器停止、后台进程和端口释放、无孤儿进程。
- 配置保存并跨重启保留；同步修改 `panelAlpha/panelBlur` 即时生效。
- 背景层不拦截聊天输入、设置按钮、窗口按钮。
- 更新 v1→v2 保留配置；回滚恢复上一版本；同版本替换需显式确认；删除按选择保留/清理数据。
- 固定宿主 exe 与前端资源哈希，只换插件包即可完成全部操作。
- 不支持的子类型有明确“不支持”提示，且不以静态预览冒充。
