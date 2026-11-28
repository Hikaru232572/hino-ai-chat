# EverOS 深度源码研究报告（EverMind-AI/EverOS）

## 仓库元数据

| 项目 | 值 |
|---|---|
| 研究日期 | 2026-11-27 |
| 分支 | main |
| Commit Hash | `d2b74780a443c6d7304ca9aa1bfdf36fdc6d7c9b`（"chore(release): v1.8.0 (#651)"） |
| 版本 | `pyproject.toml` 第 3 行：`version = "1.8.0"` |
| 许可证 | Apache-2.0（仓库根 `LICENSE`） |
| 仓库路径 | `D:\hino-ai-chat-main\hino-ai-chat-main\research\repositories\everos` |

> 证据级别约定：**【源码】** = 直接来自 `src/everos` 代码（附相对路径 + 函数/类/行号）；**【文档】** = 官方 docs/README/CHANGELOG 声明；**【推断】** = 基于源码的推理；**【未验证】** = 未发现源码或文档支持的假设。

---

## 1. 整体架构与模块职责

### 1.1 技术栈定位

**【文档】** EverOS 是一个 **md-first（Markdown 为唯一真相源）** 的本地记忆提取框架，面向单用户/小团队（CLAUDE.md；docs/overview.md:5）。README.md:538 明确说明 **"EverOS (formerly called EverMemOS)"**，即 EverMemOS 的新一代架构（与旧版差异见 §11）。

### 1.2 分层架构

**【源码/文档】** DDD 分层，由 `import-linter` 强制依赖方向（docs/architecture.md:34-38；pyproject `[tool.importlinter]`）：

```
entrypoints → service → memory ← infra
                   cross-cutting: core / component / config
```

| 层 | 包 | 职责 |
|---|---|---|
| entrypoints | `entrypoints/` | CLI（`everos` 命令）、FastAPI HTTP API（v1/v2 路由）、TUI demo（仅协议翻译） |
| service | `service/` | `bootstrap.py`（唯一装配器）、`MemoryService`/`KnowledgeService`/`OpsService`/`PurgeService` 门面 |
| memory（domain） | `memory/` | 模型、端口（ports）、extract、search、strategies、reflection、custom_instructions、events |
| infra（adapters） | `infra/` | markdown / sqlite / lancedb / milvus 存储适配、cascade 引擎、OME 引擎、memtrace 追踪 |
| component | `component/` | 可注入 provider：llm / embedding / rerank / parser / tokenizer / yaml_loader |
| core | `core/` | 错误体系、观测（日志/指标/追踪）、上下文、`utils.datetime`（统一时间源） |
| config | `config/` | Settings 模型 + `default.toml` + 自定义指令 YAML |

### 1.3 与算法库 everalgo 的边界

**【源码/文档】** 提取/分割/排序的**提示词与算法本体全部在独立的 `everalgo` PyPI 包**中（EverAlgo 独立仓库），EverOS 以 `==` 精确固定版本（pyproject.toml）：

- `everalgo-core==0.7.0`、`everalgo-user-memory==0.10.1`、`everalgo-agent-memory==0.6.0`、`everalgo-boundary==0.5.0`、`everalgo-rank==0.5.0`、`everalgo-knowledge==0.3.0`、`everalgo-clustering==0.3.0`、`everalgo-parser==0.3.0`

EverOS 调用这些 operator（`BoundaryDetector`、`EpisodeExtractor`、`EpisodeReflector` 等），只负责编排、持久化与重试策略（docs/architecture.md:526-557）。**提示词正文存放在 everalgo 仓库中，未包含在本仓库**；EverOS 侧仅能通过 `custom_instructions` 追加要求（见 §7）。

### 1.4 装配

**【源码】** `src/everos/service/bootstrap.py:368` `build_application()` 是唯一装配点：构建 12 个 LLM task 客户端、embedding/rerank/tokenizer、Markdown+SQLite+LanceDB 存储、OME 引擎（注册全部 10 个策略）、cascade 编排器、事件总线、SearchManager/GetManager、PurgeService。`Application.start()`（bootstrap.py:224）顺序为：根锁 → SQLite schema → purge 恢复 → 索引启动 → retire 废弃 kind → cascade → OME → MemoryService（async 队列）→ purge runner。

---

## 2. 完整记忆生命周期（形成 → 存储 → 召回 → 更新 → 遗忘）

**【源码/文档】** 数据流核心图出自 docs/how-memory-works.md:107-132，经源码核实：

```
POST /memory/add  ──► unprocessed_buffer (SQLite, 每 session)
        │
        ├── boundary detector 触发（或 POST /flush 强制）─┐ 1 次 LLM 调用（切分）
        ▼                                               ▼
   MemCell ──► memcell 行 (SQLite, payload_json 存档)  提取（language 1 次 + episode 1 次）
        │
        ▼
   UserMemoryPipeline：episode .md 同步写盘（每个 user sender 一份副本）
        │                          （响应返回时 episode 已在磁盘上 → 强一致写）
        ▼
   ┌── Offline Memory Engine (OME) ──┐  异步策略写派生 .md：
   │ atomic_facts · summary · profile· │  agent cases · skills · reflection
   └──────────────┬───────────────────┘
                  ▼
   cascade 守护进程（watchdog + 30s 扫描）→ md_change_state 队列 (SQLite)
                  ▼
   LanceDB 行（向量 + BM25 + 标量）──► 可搜索（写后最终一致，亚秒~15s 延迟）
```

### 2.1 生命周期各阶段与代码位置

| 阶段 | 机制 | 源码位置 |
|---|---|---|
| **形成** | `/add` → ingest 规范化 → session 缓冲；切分触发时提取 episode | `service/memory/_memorize.py:113` `Memorizer.run`；`memory/extract/ingest/service.py:49` |
| **存储（真相）** | episode/atomic_fact/case 以 YAML frontmatter 日志文件写 **markdown**；memcell/缓冲/队列/聚类表存 **SQLite** | `infra/persistence/markdown/_writers/*`；`infra/persistence/sqlite/_tables/*` |
| **建立索引** | cascade 将 md 条目按 `content_sha256` 差异 → 分词 + 向量化 → upsert LanceDB | `infra/cascade/_projections/_daily_log_base.py:105`；`_worker/_worker.py:87` |
| **召回** | keyword(BM25) / vector(cosine ANN) / hybrid(3 通道) / agentic / llm_multiround | `memory/search/manager.py:214`；见 §5.3 |
| **更新** | OME 策略增量写 profile（整文件覆写）、summary（CAS）、聚类（几何/LLM合并）；Reflection 合并集群 | `strategies/extract_user_profile.py:72`；`memory/reflection/orchestrator.py:129` |
| **遗忘/覆盖** | Reflection 以 `deprecated_by` **软归档**旧 episode/facts（不删除）；搜索自动排除；显式删除经 `/memory/delete` 与 purge | `infra/persistence/records/episode.py:76`；`memory/search/filters.py:67`；`service/purge/_service.py` |

### 2.2 一致性模型

**【文档/源码】**（docs/how-memory-works.md:299-318）：写路径（/add、/flush 返回 `extracted`）为**强一致**——episode md 已落盘；读路径（/search、/get）为**最终一致**——LanceDB 落后于 md 的 cascade 处理时间（通常亚秒，高负载 10-15 秒）。索引丢失可随时从 md 全量重建（`everos cascade rebuild`）。

---

## 3. 核心数据结构（文件:行号）

### 3.1 域模型（`src/everos/memory/models.py`）

| 类型 | 行号 | 关键字段 | 说明 |
|---|---|---|---|
| `ToolCall` | 34 | id/function | OpenAI tool_call 原样保留 |
| `CanonicalMessage` | 42 | message_id, session_id, sender_id, role, timestamp, content_items, text, tool_calls | 摄入后的规范消息；`content_items` 保留原始多模态结构，`text` 为文本拼接 |
| `Episode` | 91 | owner_id, episode, summary, timestamp, subject; session_id, sender_ids, parent_id, parent_type("memcell"/"cluster"), language | 语义字段来自 everalgo，工程字段（session/parent/language）由 EverOS 补入；`parent_id` 指向源 memcell 或 cluster |
| `AtomicFact` | 169 | owner_id, content, timestamp; session_id, parent_id | 单句事实；`parent_id`= 源 episode entry_id |
| `AgentCase` | 223 | task_intent, approach, quality_score, key_insight; case_gate | Agent 轨迹提炼；`case_gate` 为正确性门控判定 |
| `ExplicitInfoItem`/`ImplicitTraitItem` | 253/274 | description, category/trait, evidence, observed_at | Profile 的显式事实/隐式特质条目 |
| `Profile` | 294 | summary, explicit_info, implicit_traits, primary_language, do_not_record, pending | `do_not_record`（用户要求不记的事）与 `pending`（待重复验证的模式）是 everalgo 状态，EverOS 原样存储回传 |
| `AgentSkill` | 399 | id, cluster_id, name, content, confidence, maturity_score, source_case_ids | `id` 在改名时保持不变以识别重命名 |
| `Cluster` | 417 | id(`cl_<12hex>`), centroid(float tuple), count, last_ts, preview, members | 冻结快照；SQLite 中 centroid 存 np.float32 bytes |
| `KnowledgeMemory`/`KnowledgeTopic` | 435/487 | doc_id, topic 树, depth, parent/children | 知识文档的主题树节点 |
| `MemcellRecord` | 522 | memcell_id, cell(完整 MemCell), raw_type, message_ids, sender_ids | 切分出的细胞记录 |
| `MemorizeTask` | 540 | id, status(queued/processing/success/failed), payload_json, attempt, last_error | async 队列行 |
| `ReflectionReport` | 564 | cluster_id, mode(init/update), source_members, merged_entry_id, deprecated_fact_count | Reflection 审计 |

### 3.2 SQLite 系统表（`src/everos/infra/persistence/sqlite/_tables/`）

| 表 | 行号 | 主键/关键列 | 用途 |
|---|---|---|---|
| `unprocessed_buffer` | 17 | PK(message_id, app_id, project_id)；索引 (app, project, session, track, timestamp) | session 待切分消息缓冲；**存在 = 待处理，无 consumed 列** |
| `memcell` | 33 | PK memcell_id；`payload_json`（完整 MemCell 存档）、message_ids_json、sender_ids_json、case_skip_reason | 边界切分账本；离线策略反序列化原始聊天 |
| `memorize_inbox` | 23 | PK id(auto)；status/attempt/last_error | async_mode 持久队列（见 §4.3） |
| `md_change_state` | 22 | PK md_path；kind/change_type/mtime/lsn/status/retryable/retry_count/error | cascade 工作队列 + 审计 + LSN 水位 |
| `cluster` + `cluster_member` | 22/71 | cluster_id；centroid_blob(np.float32 bytes)；member 反向索引 | 用户记忆/Agent case 聚类 |
| `conversation_status` |（见 `session_cut.py:114`） | (app, project, session, track) | 缓冲 last_message_ts / last_memcell_ts 水位 |
| `reflection_report` | 11 | cluster_id/owner_id/mode/source_members(JSON)/merged_entry_id | Reflection 合并审计 |
| `sender_name` |（`_tables/sender_name.py`） | (app, project, sender_id) → 最近显示名 | 跨消息稳定说话人名 |
| `purge_job` / `scope_purge` |（`_tables/purge_job.py`） | scope + 确认时间戳 | purge 任务墓碑 |

### 3.3 LanceDB 派生索引记录（`src/everos/infra/persistence/records/`）

- `Episode`（episode.py:19）：`PRIMARY_KEY = (app_id, project_id, id)`，`id = <owner_id>_<entry_id>`；`episode_tokens` 为 app 层预分词后的 BM25 索引源；`vector` 稠密向量；`deprecated_by` 软删除标记；`content_sha256` 只覆盖内容字段（Subject/Summary/Content），避免审计字段编辑浪费向量化（records/episode.py:55-74）。
- `AtomicFact`（atomic_fact.py:19）：同构，`fact_tokens`、`parent_id`、`deprecated_by`。
- 还有 `AgentCase`/`AgentSkill`/`UserProfile`/`KnowledgeTopic` 表。

### 3.4 消息 ID 与条目 ID

**【源码】** 消息 ID：`m_<session_id>_<timestamp_ms>_<sha256(sender,role,content,...)[:8]>`（`memory/extract/ingest/id_gen.py:36`），与消息在请求中的位置无关 → 重发/拆批/重组产生相同 ID，边界阶段据此去重（1.8.0 修复 #274 的基础）。md 条目 ID：`<prefix>_<YYYYMMDD>_<NNNNNNNN>`（如 `ep_20260601_00000001`），按每日文件内序号递增（`infra/persistence/markdown/_base/entries.py`）。

---

## 4. 对话分段与事件边界识别

### 4.1 两种切分策略

**【源码】** `src/everos/memory/extract/boundary/detection.py`：

- **策略选择**：`[boundary_detection] strategy`，`batch`（默认）或 `step`（config/settings.py:818-823）。
  - **batch**（detection.py:329 `_segment_batch`）：一次把所有已缓冲消息交给 everalgo `BoundaryDetector.adetect_batch`，返回所有切点 `Cuts`；先按 `hard_token_limit=65536` / `hard_msg_limit=500` 无模型硬切（settings.py:813-816）。
  - **step**（detection.py:353 `_segment_step`）：逐条新消息调用 `adetect_step` 判断"是否开启新 episode"，按返回的 `tail_start` 推进。
- **切分执行**：`apply_cuts`（messages.py:83）用 `to_memcells(items, cuts)` 把对话条目切成 MemCell，`tail`（未闭合尾部）继续留在缓冲等待下次切分或 flush 强切。
- **消息→条目映射**：`to_conversation_item`（messages.py:121）按 role 映射为 ChatMessage/ToolCallRequest/ToolCallResult。

### 4.2 切分触发器（何时切？）

**【源码】** 三个触发点：

1. `/add` 调用本身（`Memorizer.run` → `boundary.detect(ingested, mode, is_final=False)`，`_memorize.py:257`）——模型判断尾部已是完整 episode 则当场闭合提取，否则继续缓冲（docs/how-memory-works.md:139-144）。
2. `/flush` 强制闭合（`is_final=True`，`_memorize.py:387` `flush_payload`）。
3. `defer_extraction=true` 的 `/add` 只缓冲不切分（`_memorize.py:240`），供客户端攒批。

### 4.3 缓冲/重发/异常处理

- 缓冲去重：`merge_dedupe_sort`（messages.py:52）按 message_id 取并集、稳定排序；`_not_yet_cut`（detection.py:253）丢弃已被已完成 memcell 持有的重发消息（#609/#274）。
- 切分+落账原子性：`SessionCutRepo.cut`（`_repos/session_cut.py:49`）在一个事务里写 memcell 行 + 更新 conversation_status + 重写剩余缓冲。
- **会话隔离（quarantine）**：同一 session 连续 3 次切分失败（LLMOutputError 或模型拒绝的输入）后，缓冲移入 `quarantine` track，让该会话继续运行而不死锁（`boundary/quarantine.py:24` `POISON_CALLS=3`; `SessionBufferQuarantinedError`）。
- 重试：`retry_llm_output`（`extract/llm_retry.py:26`）对所有 `LLMOutputError` 重试 3 次（`OUTPUT_ATTEMPTS=3`）。
- 会话并发：`LOCKS.hold("session", ...)` 按 (app, project, session) 串行化整个读-合并-切分-写周期（`_memorize.py:181`，超时 360s，settings.py:930）。

---

## 5. 自主记忆形成、后台整理与检索

### 5.1 写入路径的 LLM 调用（同步部分）

**【源码】** `memory/extract/pipeline/user_memory.py:82` `UserMemoryPipeline.run_cell`，每个 memcell **恰好 2 次同步 LLM 调用**：

1. `decide_output_language`（`extract/language.py:32`）：`LanguageDetector.adetect(cell.items)` 判定对话语言（中/日/英，其他按英文），64 个输出 token、3 秒超时、不重试（settings.py:281-297 LLM_TASK_DEFAULTS.LANGUAGE）；失败只降级不阻断。
2. `EpisodeExtractor.aextract(cell, sender_id=None, output_language=..., tz=...)`（user_memory.py:164）：一次调用产出整段叙事，`sender_id=None` 让同一种 narrative 按每个 user sender 各写一份副本（fan-out 只在 markdown 层）。

Episode 落盘时 summary 先用 `placeholder_summary`（`memory/episode_summary.py:27`，episode 开头 120 个 ascii-width 字符 + "…"），模型正式 preview 由后台 `summarize_episode` 覆盖（CAS 只替换仍显示占位符的副本）。

### 5.2 OME：后台记忆整理与演化引擎

**【源码】** `src/everos/infra/ome/engine.py:66` `OfflineEngine`——基于 **APScheduler(AsyncIO)** 的进程内事件驱动策略引擎 + 事件总线（`Immediate`/`Cron`/`Idle` 触发器，`Counter` 门控，`StrategySpec` 契约见 `memory/ports/strategy.py:161`）。单实例文件锁（`OmeLock`，portalocker）；运行记录/计数器/Idle 状态在 `.index/sqlite/ome.db`，APS jobstore 单独 `.ome.aps.db` 避免写锁争用（config.py:80-87）。

**已注册的 10 个策略**（`memory/strategies/__init__.py:47` `STRATEGY_SPECS`）：

| 策略 | 触发器 | 动作 | 源码 |
|---|---|---|---|
| `extract_atomic_facts` | Immediate(EpisodeExtracted) | 一次 LLM 调用从 episode 提取单句事实，**每个 owner 副本各写一份**（挂到该 owner 的 episode 副本下），重试 2 次 | strategies/extract_atomic_facts.py:39 |
| `summarize_episode` | Immediate(EpisodeExtracted) | 离线生成模型 preview 覆盖占位符（仅 pipeline 来源） | strategies/summarize_episode.py:37 |
| `split_episode_by_owner` | Immediate(EpisodeExtracted) | 每份 owner 副本发一个 `EpisodeExtractedForOwner` 事件（无模型调用），供 profile 消费 | strategies/split_episode_by_owner.py:21 |
| `extract_user_profile` | Immediate(EpisodeExtractedForOwner) | 把该 episode 及该 owner 至多 `max_episodes_per_call-1`（默认 9）个未折叠 episode **一次调用** INIT/UPDATE 合并进 `user.md`（整文件覆写） | strategies/extract_user_profile.py:72 |
| `trigger_profile_clustering` | Immediate(EpisodeExtracted) | 对 episode 语义向量做**几何聚类**（`cluster_by_geometry`：cosine 阈值 0.65 + 7 天时间窗，settings.py:962-963）；按 owner 加锁，幂等防重放 | strategies/trigger_profile_clustering.py:30 |
| `extract_agent_case` | Immediate(AgentPipelineStarted) | 从 Agent 轨迹提炼 case（含正确的门控 `case_gate_enabled`），跳过原因持久化到 memcell 行 | strategies/extract_agent_case.py:66 |
| `trigger_skill_clustering` | Immediate(AgentCaseExtracted) | `should_extract_skill` 质量门 + `acluster_by_llm`（**LLM 决策**的合并）→ `AgentCase` 聚类 | strategies/trigger_skill_clustering.py:38 |
| `extract_agent_skill` | Immediate(SkillClusterUpdated) | 从 case 聚类提炼/更新 `AgentSkill`（md-first，改名回收） | strategies/extract_agent_skill.py:124 |
| `reflect_episodes` | **Cron `0 2 * * 1`（周一 02:00；默认关闭）** | 每周离线 consolidation | strategies/reflect_episodes.py:28 |
| `finish_reflection` | Immediate(AtomicFactsExtracted) | 合并 episode 的原子事实就绪后执行软化归档 | strategies/finish_reflection.py:31 |

**OME 可靠性**（infra/ome）：
- Runner 状态机 RUNNING→SUCCESS/FAILED/DEAD_LETTER，attempt 级重试 + 指数退避 + 抖动（`_dispatch/runner.py:65`；`config.py:120-156`）；每次 attempt 独立 run_id。
- 崩溃恢复：启动时把上次会话遗留的 RUNNING 行标记 CRASHED 并以原事件重投（`engine.py:241` `_run_crash_recovery`；`_background/crash_recovery.py`）。
- 30 分钟单次运行墙钟超时兜底（`config.py:100-118` `run_timeout_seconds`）。
- 策略返回事件必须先声明在 `emits` 集合，否则整包拒绝并死信（`ome/adapter.py:41`）。

### 5.3 检索：混合检索体系

**【源码】** `src/everos/memory/search/manager.py:214` `SearchManager.search`，5 种公开方法（`search/dto.py:31` `SearchMethod`）：

| 方法 | 机制 | 是否需要 provider | 关键实现 |
|---|---|---|---|
| `keyword` | BM25（Tantivy FTS，OR 子句一次合并） | 仅 LLM | `_ep.sparse_recall`；`_contract.py:126` `build_or_query` |
| `vector` | cosine ANN（IVF_RQ，1bit 编码 + refine） | +embedding | `dense_recall`；`_base/indexes.py:120` `ensure_vector_indexes` |
| `hybrid` | **BM25 + episode 向量 + atomic-fact MaxSim 三条通道**，两级 RRF 融合 + LR 校准打分 | embedding | `_search_episodes_hybrid`；`search/hierarchy.py:55` `fuse_lanes` |
| `agentic` | 聚类域内 MaxSim → hybrid → cluster-scopped → cross-encoder 重排 → LLM 充分性判定/多查询 | embedding+rerank+LLM | `search/agentic.py:88` |
| `llm_multiround` | LLM 决策的多轮检索（decider 选 core + 生成子查询），每子查询独立 RRF，core-first 组装 | embedding+LLM(decider) | `search/llm_multiround.py:355` |

**hybrid 的 4 层排序**（`search/hierarchy.py:1-18`）：
- L1 `rrf(sparse, dense)`；L3 `rrf(L1, fact_lane)[:top_k]`；L4 每个保留 episode 以 `cosine_to_lr_score(max(自身向量, 最佳原子事实向量), bm25)` 打分（LR 校准到 [0,1]，供 `min_score` 过滤）；episode 每秒至多携带一个事实（触发它得分的那条）。
- 通道规模：每通道 `max(top_k*2, 50)`，事实通道最多 200 条事实 max-pool 到 ≤50 个 episode（manager.py:142-145）。

**时间/噪声过滤**：
1. **软归档过滤**：`compile_filters`（`search/filters.py:51`）自动追加 `deprecated_by IS NULL`（user 类型）——被 Reflection 合并替代的记忆不再进默认搜索结果。
2. **cosine 半径**：`radius`（默认 `top_k=-1` 时 0.5）在融合前滤除低相似度稠密命中（manager.py:990 `_effective_radius`；`RecallResult.within_radius`）。
3. **标量过滤 DSL**：允许 `session_id`/`parent_type`/`parent_id`/`timestamp`/`sender_id` 及 AND/OR（`filters.py:38` `ALLOWED_FIELDS`），均转成后端无关的 Filter 树再由 LanceDB/Milvus 适配器渲染。

**MaxSim 通道**（`search/recall/maxsim.py:26`）：事实比 episode 稠密约 28 倍，用事实向量 ANN 后按其 `parent_id` max-pool 回 episode——长 episode 中被单向量稀释的细节得以通过事实召回；事实通道为空（未提取/未赶上）时 VECTOR 路径回退到 episode 自身 ANN。

### 5.4 索引维护

**【源码】** `infra/cascade/_worker/_maintenance.py:63` `IndexMaintainer`：
- **optimize**：写入后的节流压缩（`optimize_min_interval_seconds`），每 `optimize_prune_interval_seconds=300s` 的重度 beat 同时清理旧版本。
- **heartbeat**：60s 空闲扫描，合并重启遗留的未索引尾部。
- **rebuild**：每 12h 全量索引重建（collapse 增量片段）。
- **向量索引**：IVF_RQ，`num_partitions = rows//4096`，查询 `nprobes=64`、`refine_factor=5`（`_base/indexes.py:20-43`）：1bit/dim 编码（161k 行仅 24MB，原 IVF_FLAT 0.66GB），probe 后按存储向量重排，召回对齐精确检索（1.8.0 主要性能改进，见 §13.3 throughput）。
- 每表 <2000 行（`vector_index_min_rows`）用暴力扫描更划算（settings.py:1072-1080）。

---

## 6. 跨会话信息整合（合并/去重机制）

**【源码确认】** EverOS 没有传统意义的"实体图谱 + 事实级去重表"，而是**四层跨会话整合**：

1. **Cluster（语义相似聚类）**：同 owner 的 episode 向量按 cosine+时间窗聚成 cluster（SQLite `cluster`+`cluster_member` 表，成员反向索引支持"持有任意实体 ID 找其聚类"）。这是跨 session 关联的基础。
2. **Profile（跨会话个人画像）**：`user.md` 单文件覆写；增量调用把新 episode + Profile.timestamp 之后未折叠的 episode 批量合并进显式事实/隐式特质列表，`observed_at` 记录最后一次观测时间（`extract_user_profile.py:95-153`；`Profile.timestamp` 单调不回退）。`pending` 机制：只出现一次的模式挂起等重复证据。
3. **Reflection（集群内叙事合并/去重）**：一个 cluster 的多个时间点碎片 episode → LLM 按时间序合并为单一叙事，"保留事实、**保留最新状态解决矛盾**、去重、补全时间线"（docs/reflection.md:118-134；orchestrator.py:223）。init 模式下 **UPDATE 只有新碎片折叠进已有合并叙事**（`_reflect_update`，orchestrator.py:521-545）。
4. **AgentSkill（案例→程序性记忆）**：多个 agent case 经 LLM 聚类提炼出可复用技能，改名为"更新"而非新建（`extract_agent_skill.py:424`，`id` 在重命名后不变）。

**去重粒度**：entry_id 全局键 + `content_sha256` 决定是否重嵌入；**没有发现"extract-entity 实体级事实去重"**——同义事实的重复由 Reflection 的 LLM 合并与 profile 的 pending 机制间接处理。这是与"知识图谱型记忆系统"的根本差异。

---

## 7. 记忆抽象、归纳与更新（含 Reflection 完整流程）

### 7.1 Reflection：Select → Merge → Re-extract → Deprecate

**【源码】** `src/everos/memory/reflection/orchestrator.py`：

1. **Select**（:200 `_select_candidates`）：按 owner 列出聚类，条件"未合并且成员≥2，或已合并且又新增成员"；按成员数降序取 top 10（`_MAX_CLUSTERS_PER_RUN=10`）。
2. **Merge**（:314 `_reflect_cluster`）：有已合并 episode（`parent_type="cluster"`）则 UPDATE：`areflect(new_algo_eps, old_episode=合并中最新的一篇)`；否则 INIT `areflect(algo_episodes)`（everalgo `EpisodeReflector`）。语言跟随 owner profile（`_language.py`）。
3. **写合并叙事**（:358 `_write_merged_episode`）：普通 Episode 行（`parent_type="cluster"`、`parent_id=cluster_id`、`session_id=None`，作为"聚合产物"标记），发 `EpisodeExtracted(source="reflection")`。
4. **Re-extract**：`extract_atomic_facts` 对合并文本重新提取全部事实（完成后才允许归档）。
5. **Deprecate**（`ReflectionFinisher.finish`，:577）：在 owner 聚类锁下给被替换的 episode 与其原子事实打 `deprecated_by = merged_entry_id`（md frontmatter `deprecated_entries` 映射 + 索引列），把 cluster 成员替换成合并 episode 并重算 centroid/count/last_ts，写 `reflection_report` 审计。

**关键保证**：只要事实提取未成功，第二步永不发生 → 原片段保持可检索，绝不出现"没有事实支撑的合并叙事"（orchestrator.py:17-19）。合并有损（LLM 可能丢细节），原件软归档保留、不删除（docs/reflection.md:308-312）。

### 7.2 旧记忆如何被新记忆更新/覆盖

- **episode 层**：只追加，不覆盖（用户可手动编辑 md 触发 cascade 重索引）。
- **profile 层**：整文件覆写合并最新；`do_not_record`（用户禁止记录的话题）随每次调用回传 everalgo 强制遵守。
- **事实层**：Reflection 归档旧事实；profile 的 `pending` 等待重复证据。
- **软归档而非物理删除**：`deprecated_by` 仅标记，文件保留（可追溯、可重建索引）。

---

## 8. 数据库与索引设计

| 层 | 引擎 | 内容 | 可重建？ |
|---|---|---|---|
| 真相 | Markdown 文件（YAML frontmatter + 条目注释标记） | episode / atomic_fact / agent_case / skill / profile / knowledge | —（本身就是真相） |
| 状态 | SQLite（aiosqlite + SQLModel + Alembic 迁移，WAL） | cascade 队列、memcell 账本、缓冲、聚类、async 队列、审计 | ✅ 从 md 重建 |
| 检索 | **LanceDB**（默认，Arrow 嵌入式；可选 **Milvus** 远程） | 每 kind 一个表：**向量 ANN（IVF_RQ）+ BM25（Tantivy FTS）+ 标量列同库同查询** | ✅ 从 md 重建 |

- 索引键：所有业务表 `PRIMARY_KEY = (app_id, project_id, id)`（`records/*.py` `PRIMARY_KEY`）；`id = <owner_id>_<entry_id>`。跨表联结必须用 4 元组 `(app, project, owner_id, entry_id)`，因为 entry_id 按日文件序号重置（docs/storage_layout.md:234-237）。
- **BM25 中文支持**：`[tokenizer]` 默认 jieba 中文分词（settings.py:1206），分词在 app 层完成写入 `*_tokens` 列，LanceDB FTS 用 whitespace base_tokenizer + `with_position=False`（规避 lance#7653 压缩崩溃，`_base/indexes.py:75-97`）。agent 轨计数用 tiktoken o200k_base（1.8.0 打包进 wheel，`hatch_build.py`）。
- **原子写**：Markdown 写 = 同目录临时文件 + `os.replace`（docs/storage_layout.md:281-294）；SQLite 关键周期（切分、缓冲重写）单事务（`session_cut.py`）。
- **FD/资源治理**：LanceDB 索引缓存 64MB（软限制≥8192 时）/16MB、元数据缓存 1MB（`settings.py:966-1087` 详尽实测表格）；`max_concurrent_queries=32`；搜索等待 FD 余量。

---

## 9. 模型调用策略

### 9.1 12 个 LLM 任务（`config/settings.py:257` `LLMTask`）

`boundary`、`language`、`episode`、`summary`、`atomic_fact`、`profile`、`reflection`、`agent_case`、`agent_skill`、`knowledge`、`search`、`decider`。每个任务可单独配 `[llm.<task>]`（模型/端点/超时/重试/温度/extra），继承 `[llm]`；`resolve_llm_task`（`component/llm/factory.py:143`）逐字段分层解析（任务节 > 默认 > [llm]），相同配置共享连接池，decider 恒独享（factory.py:62-68）。

### 9.2 客户端 `OpenAIProvider`（`component/llm/openai_provider.py:90`）

- OpenAI 兼容 Chat Completions 端点（`openai.AsyncOpenAI`），也是唯一 LLMClient 实现（everalgo 参考实现只读不用）。
- **结构化输出**：`response_format_mode` ∈ `json_schema`（严格 schema）/ `json_object` / `prompt_only`，随 operator 的 pydantic `response_format` 发送（详 §7 提示词）。
- **回复修复**：JSON 尾逗号剥离（`_strip_trailing_commas:410`）、markdown 代码围栏剥离（`_strip_markdown_fence:439`）——DeepSeek 等模型在 JSON/Prompt 模式常见行为（1.8.0, #564/#627）。
- **双预算重试**：`invalid_reply_retries`（校验失败/无内容/abort）与 `truncated_reply_retries`（`finish_reason=length` 截断）**分池计数**（`_request_valid_reply:229`）；拒绝（refusal）与 content_filter 不重发。
- 每 attempt 之后观测 token 用量到 OTel span（`_observe:289`）。

### 9.3 Embedding / Rerank / Tokenizer

- **Embedding**：`OpenAIEmbeddingProvider`（`component/embedding/openai_provider.py`），默认 `dim=1024`（Matryoshka 截断），`batch_size=10`、`max_concurrent=10`、**查询专用池 `query_max_concurrent=16`**（避免写入突发饿死在线查询，settings.py:750-767），可选 API 级 `dimensions`。
- **Rerank**（cross-encoder）：DeepInfra / vLLM / DashScope 三实现（`component/rerank/`），默认模型 Qwen3-Reranker-4B（benchmarks README）。
- **Tokenizer**：jieba（默认，中英混合）或 nltk（英文，EverAlgo 评测复现）。

### 9.4 关键超参数（settings.py）

- 边界硬限制：65536 token / 500 消息（batch 模式，hard 切分不花模型）。
- session 锁超时 360s；删除等待 10s；OME 并发 20、单次运行 30min。
- reflex 默认关闭、周一 02:00 cron、建议每周最多一次（有损 LLM 合并，docs/reflection.md:41-43）。
- Profile 每次调用最多 10 episode（`max_episodes_per_call=10`）。

---

## 10. 提示词与结构化输出设计

> ※ 常规 operator 提示词本体在 **everalgo** 仓库；本仓库内可核实的有两类：EverOS 自有的 **decider 提示词**（完整代码内嵌）与 **custom_instructions** 追加机制。

### 10.1 llm_multiround decider 提示词（完整内嵌于源码）

**【源码】** `src/everos/memory/search/llm_multiround.py:141` `_DECIDER_PROMPT`（核心片段）：

```
You steer a multi-round memory search. Reply with ONLY a JSON object.
...
1. CORE (required): global indices of every candidate shown THIS ROUND that
could carry information the answer needs — favour RECALL over minimality.
   - A needed fact (an age, price, date, name, count) is often an INCIDENTAL
detail inside an episode about a DIFFERENT topic. Judge by whether the item
touches the same PERSON / ENTITY / PLACE / ACTIVITY / TIME-WINDOW ...
2. NEXT_QUERIES: KEEP SEARCHING (default) or STOP.
   - STOP (set "next_queries" to []) ONLY when the question is a SINGLE,
self-contained fact AND the core you already hold answers it unambiguously.
   - OTHERWISE ... one focused sub-query per still-missing aspect ...
Reply with ONLY this JSON object ...:
{"core": [<indices>], "next_queries": ["<q1>", "..."]}
```

- 结构化输出类型：`_DecisionReply`（`core: list[int]`, `next_queries: list[str]`，llm_multiround.py:218 `StrictOutputModel`），经 `parse_reply` 校验。
- 输入渲染：`[block: <sub-query>]` 分块 + 全局索引 + CORE-SO-FAR 标签（`_render_blocks:421`）。
- **RL 预留接缝**：`RoundDecider` 协议（:120）——Phase 2 端训练策略替换 `LLMRoundDecider`，该检索循环即 RL 环境本身（注释明确：手写环境与真实循环在 25/25 子查询上候选集 Jaccard 中位数仅 0.538）。

### 10.2 everalgo operator 的结构化输出

**【文档/源码证据】** 各 operator 以 pydantic 模型为 `response_format`（everalgo 侧定义），EverOS 在 provider 层用 `strict schema / JSON mode / prompt-only` 三档，本地 `model_validate_json` 校验，失败按预算重试。例如边界返回 `Cuts`，语言返回 `OutputLanguage`（中/日/英），profile 返回 `Profile{summary, explicit_info, implicit_traits, do_not_record, pending}`。

### 10.3 custom_instructions 追加机制

**【源码】** `src/everos/config/custom_instructions/`：`boundary_detection.yaml` / `episode_extract.yaml` / `profile_extract.yaml` / `reflect.yaml`，**默认全部禁用**（`enabled: false`, `instructions: ""`）。用户可写追加要求（如"谈论机票号改变即视为新话题"），运行时逐字附在 everalgo 内置规则后（`memory/custom_instructions/loader.py`；docs/custom_instructions.md）。只增不改、不改变输出形状。

---

## 11. 与旧版 EverMemOS 的架构差异

### 11.1 官方声明

**【文档】** README.md:538："EverOS (formerly called EverMemOS)"；CITATION.md:12 引用论文 **《EverMemOS: A Self-Organizing Memory Operating System for Structured Long-Horizon Reasoning》**（ACL 2026 Long Papers，aclanthology.org/2026.acl-long.2125/，arXiv:2601.02163）——MemOS 论文对应开源新架构 EverOS。docs/migration-to-1.0.0.md 明确：

> "EverOS 1.0.0 is a fresh architecture."（全新架构）

### 11.2 1.0.0 重写移除的组件（migration-to-1.0.0.md:22-27）

**【文档】** MongoDB、Elasticsearch、Milvus（默认后端移除，改为可选）、Redis、Kafka、longjob workers、旧 Docker Compose 栈，全部不在 1.0.0 OSS 仓库中；改为三件套 **Markdown + SQLite + LanceDB**，全嵌入、零外部服务。路由从 `/api/v1/memories*` 改为 `/api/v1|v2/memory/{add,flush,search,get,delete,purge,...}`；类型名 `episodic_memory` → `episode`。

### 11.3 演进关键节点（CHANGELOG 实证）

| 版本 | 关键变化 |
|---|---|
| 1.0.0 (2026-06-03) | 新架构（md-first 三件套、cascade、OME 雏形） |
| 1.1.x | Reflection（offline consolidation）、知识库 |
| 1.7.0 (2026-11-13 线) | **everalgo 2026-11 全终版**；每任务 LLM 节 `[llm.<task>]`；边界 batch/step；purge；发送者姓名表；profile 从 episode 叙事构建；移除 Foresight |
| 1.7.1 (2026-11-20) | 语言决策调用；episode 摘要离线化（占位符→CAS 替换）；hybrid 三条召回通道；设备路由 `/memory/device/add` |
| 1.8.0 (2026-11-25) | 跨站防护/CORS 收紧、**IVF_RQ 向量索引** + BM25 单 OR 查询（吞吐 4x+）、输入原始日志、MemTrace 可选追踪、截断回复重发 |

### 11.4 代码侧残留

**【源码】** 仍引用 EverMemOS 名称的位置全部在 docs/README/use-cases 的示例文案与 benchmark 适配器注释（`benchmarks/adapters/evermembench.py:503` 注释提到旧转换器）；`src/` 内无旧架构代码（`src_old/` 仅存在于 ruff exclude 配置残留中，pyproject `extend-exclude = ["src_old"]`，目录不存在）。

---

## 12. 错误处理与异常恢复

### 12.1 异常体系（docs/architecture.md:559-592；`core/errors.py`）

```
AppError
├── DomainError → 4xx（NotFound=404 / Conflict=409 / InvalidInput=422 / PathTraversal=400 / Unsupported=415 / TooLarge=413 / Saturated=429）
├── InfrastructureError → 503（Storage / VectorStore / ExternalService{LLM,Embedding,Rerank}）
├── CapabilityError → 503
└── ConfigurationError → 500（ProviderNotConfigured=422）
```

异常在检测层抛出、向上传播到能解释它的边界；entrypoints 的 `exception_handlers.py` 一张表完成 AppError→HTTP 映射，未映射异常一律 500 且不回显消息。

### 12.2 各环节恢复策略（源码实证）

| 环节 | 策略 | 源码 |
|---|---|---|
| LLM 回复不可用 | 3 次 operator 重试（`retry_llm_output`）+ provider 双预算重发 + 尾逗号/围栏修复 | `memory/extract/llm_retry.py:26`；`component/llm/openai_provider.py:229` |
| 请求中断 | `ExtractionSupervisor` 让提取任务脱离请求存活，drain 等待；同法保护内存删除 | `service/memory/_extraction.py:30` |
| async 队列投递失败 | 行标记 `failed`、保留 body（有界 64MB），跳过继续；崩溃重放 `processing` 行（at-least-once）；`memorize()` 非原子 → 默认单次尝试 | `service/memory/_queue.py:369` `_process`；`_queue_steps.py` |
| cascade 处理失败 | ExternalServiceError 内联重试（最多 MAX_TOTAL_RETRIES 跨周期预算），`mark_failed(retryable)`；`everos cascade fix` 人工重放；终态写失败重试防卡 `processing` | `infra/cascade/_worker/_worker.py:382` |
| OME 运行失败 | attempt 重试 + 退避；死信队列（DEAD_LETTER）；崩溃恢复重投 RUNNING | `ome/_dispatch/runner.py`；`ome/engine.py:241` |
| 恶心会话 | 边界连续 3 败 → quarantine track | `boundary/quarantine.py:24` |
| LanceDB 竞争 | "commit conflict" 视为良性、下个 beat 重试；FD 余量等待替代报错 | `_worker/_maintenance.py:43` |
| 删除竞争 | 删除栅栏（DeleteFence）防止在途 cascade 写回已删行；owner 删除计数+只写条件（`only_if`）防派生写复活源 | `infra/cascade/_fence.py`；`memory/ports/stores.py:70-78` |
| 模型端灾备 | harness：provider 缺失 → 逐 tier 降级（无 embedding → 纯 BM25/标量；无 rerank → hybrid 退 rrf） | `service/bootstrap.py:565-592`；`search/manager.py:902` |

### 12.3 幂等性声明（架构文档明确）

**【文档】** 架构文档明确"不承诺 exactly-once"：OME 与队列为 **at-least-once**（重放重复折叠由聚类幂等检查兜底：`trigger_profile_clustering` 的"成员已存在则跳过"、`ProfileBatcher` 标记）；策略体必须可安全重放（runner.py:13-17）。"写至少一次，非恰好一次"：`extract_atomic_facts` 文档原文（extract_atomic_facts.py:19-20）。

---

## 13. 测试体系与公开评测结果

### 13.1 测试体系（源码实证）

```
tests/
├── unit/       479 个 py 文件
│   ├── test_memory/     边界/摄入/策略/检索/反射 单元
│   ├── test_component/  LLM 超时与 extra、embedding 错误分类、decider 重试
│   └── test_properties/ 状态机性质测试（boundary/cascade/cluster/lancedb/OME 幂等律）
├── integration/ cascade 一致性、memorize 并发锁、OME 策略、Reflection、purge 交错、Milvus 远程
├── e2e/         全链路（add→flush→search/get→reflection），时区全链路
├── acceptance/  场景验收（T1-T23，含 MCP 驱动、Claude Code 插件、兆级性能）
└── fakes + fixtures
```

CI：`make ci` = ruff（check+format）+ import-linter（分层/禁反向依赖契约）+ pytest unit + integration；另有脚本门禁：CJK 检查（项目文档必须英文）、`datetime.now()` 禁用（统一走 `core.utils.datetime`）、单例模式检查。

### 13.2 四个公开 benchmark（benchmarks/README.md 表格，文档声明）

| Benchmark | 题数 | 准确率 | Decider | 作答模型 |
|---|---|---|---|---|
| LoCoMo | 1,540 | **94.61%*** | —（agentic 不用） | openai/gpt-4.1-mini |
| LongMemEval | 500 | **94.00%** | qwen3.6-27B | google/gemini-3.6-flash |
| EverMemBench | 2,400 | **66.67%** | qwen3.6-27B | google/gemini-3-flash-preview |
| SubtleMemory | 1,522 | **71.75%** | qwen3.6-27B | openai/gpt-5.4 |

\* LoCoMo 为 re-judged（99 道争议题按 locomo-audit 修正答案重判）。

**LoCoMo 按检索方法拆分**（benchmarks/locomo.md）：`keyword` 91.04、`vector` 92.73、`hybrid` 93.64、`agentic` 94.61（gpt-4.1-mini 列）；跨模型：`deepseek-v4.1-flash` agentic 达 95.52 / hybrid 94.61、`claude-haiku-5.5` hybrid 94.94；含阶段耗时（agentic 中位 4.0-14.8s，hybrid 0.27s、keyword 0.01s）。

### 13.3 检索吞吐（benchmarks/throughput.md，1.8.0 官方实测）

168,821 条记忆、4 核 8GB 服务器、provider 打桩（`throughput/stub_models.py` 用词哈希向量 + 重放记录延迟）：

| 检索 | 1.7.1 | 1.8.0 glibc | 1.8.0 jemalloc |
|---|---|---|---|
| hybrid 持续吞吐 | <4 req/s | 14 req/s | 16 req/s |
| keyword | 70 | 120 | 140 |
| hybrid p50 延迟 @4/s | 4.50s | 0.48s | 0.52s |

主因：IVF_FLAT（0.66GB，缓存放不下，每次查询重读 ~0.5GB）→ **IVF_RQ**（24MB，35-50ms + 59-130MB 内存）。1.8.0 起 CLI 在 Linux 有 jemalloc 时自动 `LD_PRELOAD` 预加载。

> 以上数字**全部来自仓库自带文档**（benchmarks/*.md，即官方公开声明）；**源码中不包含评测跑分脚本之外的自测结论**。跨项目数值不直接比较。

### 13.4 数据目录

`data/`：4 个示例聊天 JSON（`solo_chat_zh/en.json`、`team_chat_zh/en.json`），schema version 1.0.0：`session_meta{scene, scene_desc, name, description, user_details, tags}` + `conversation_list[{message_id, create_time, sender, sender_name, type, content, refer_list}]`——即 `/memory/add` 的投喂样本。

---

## 14. 部署方式与依赖

### 14.1 运行形态

- **零外部服务**：单一进程（FastAPI + uvicorn），内嵌 SQLite + LanceDB，一切可拷贝/备份/进 git 的目录（docs/how-memory-works.md:320-331）。`everos server start` 启动 HTTP API（cascade + OME 随之启动）；CLI 命令集：`init / server / cascade {status,sync,fix,rebuild} / config / demo / backfill / purge`。
- 无 Dockerfile（本仓库根）；`deploy/` 只含 `netlify_relay`（demo 中继：Netlify Function 转发到 EverOS Cloud，Upstash Redis 配额，仅放行 add/flush/search 三接口，deploy/netlify_relay/README.md）——proves 开源版与云版 API 同构。
- 根锁 `ome.db.lock` 防止双服务器进程（portalocker，跨进程互斥）。

### 14.2 依赖（pyproject）

- Python ≥3.12；`uv sync` 安装；关键依赖：pydantic v2 / sqlmodel / aiosqlite / alembic（迁移）/ lancedb==0.34.x（严格 `<0.35`，见下）/ pyarrow≥25.0.1 / openai<3 / watchdog<7 / fastapi+uvicorn / structlog / prometheus-client / typer / textual(TUI) / jieba / apscheduler<4 / portalocker / watchfiles / anyio + 8 个 everalgo 包（`==` 锁线）。
- 可选 extra：`[multimodal]`（everalgo-parser[svg]）、`[memtrace]`（smartcomment）、`[otel]`（OpenTelemetry OTLP）、`[milvus]`（pymilvus）、`[nltk]`（nltk==3.10.4）。
- Windows：自动注册 msvc-runtime DLL 目录（`everos/__init__.py`）。
- tiktoken o200k_base 编码在构建期打进 wheel（`hatch_build.py` 校验 sha256），离线可启动。

### 14.3 部署注意（源码确认）

- **lancedb 0.34 已知缺陷（1.8.0 已记录）**：写入后一个 optimize 间隔（默认 60s）内的行可能从 keyword（及 hybrid 的 keyword 腿）结果中缺失（重复词命中时）；向量检索不受影响，LanceDB 0.36 修复（CHANGELOG 1.8.0 Fixed；docs/how-memory-works.md:172-177）。
- 无内置认证：API 默认绑 127.0.0.1，不支持 0.0.0.0 裸奔（docs/api；config/settings.py:105-148，v1.8.0 起跨站 Origin/Host 白名单强制）。

---

## 15. 许可证及代码复用条件

- **Apache-2.0**（根 LICENSE + NOTICE；pyproject license 字段一致）。
- 复用要点：允许商业使用/修改/再分发/专利授权；须保留版权声明与 NOTICE；源码使用 `everalgo` 算法库（EverAlgo 独立仓库，也需单独按其许可评估）；模型商用时注意 EverMind 商标与论文引用建议（CITATION.md 提供 BibTeX）。
- 依赖链多为 Apache/MIT/BSD（openai、lancedb、watchdog、jieba 等），pymilvus/DeepInfra 等可选依赖按各自许可。

---

## 16. 实际技术优势与局限（事实 vs 声明 vs 推断）

### 16.1 源码确认的优势

1. **md 源真相 + 全可重建索引**：删掉 `.index/` 无记忆丢失（docs/how-memory-works.md:35-39；cascade 全 diff 重建代码 `infra/cascade/_projections/_daily_log_base.py`）。用户可直接 vim/Obsidian 编辑记忆文件并自动重索引——真实可用（watcher+scanner 双通道）。
2. **强一致的写 + 最终一致的读分层**，一致性和延迟被写死进文档与代码注释；删除用栅栏+only_if+owner 锁做成并发安全的软/硬混合。
3. **三层重试预算互不混淆**：SDK 传输层、provider 回复校验层（双预算）、operator 3 次、OME attempt 层、队列 at-least-once，每层都有上限，注释详述组合后果。
4. **检索回退完整**：无 embedding → 纯 keyword/scalar；无 rerank → hybrid 退 rrf；无 LLM → keyword/vector/hybrid 全部可用（Manager 组件门控 422 明确提示）。
5. **动力系统完整**：形成→缓冲→切分→同步提取→异步演化（facts/profile/skill）→聚类→每周 Reflection 合并→软归档，闭环可观测（结构化日志+OTel span+Prometheus 指标+MemTrace 执行图）。
6. **rl 阅读性细节**：decider 可插拔（RL 环境就位）；检索可解释性 trace（LLMMR_TRACE_DUMP）；Langfuse 召回分；`ip_network` 级 host 防护。

### 16.2 源码确认的局限

1. **无跨实例分布式**：单进程假设贯穿（内存里的 ExtractionSupervisor/ProfileBatcher marks/会话隔离计数/事件总线）；多进程跑同一 memory root 被根锁禁止——横向扩展仅限"多根多进程"。
2. **at-least-once 而非 exactly-once**：崩溃重放可能重复写（架构明说"unknown duplicate semantics"，docs/architecture.md:246）；文档提示"放弃引擎级幂等，靠应用层检查"。
3. **lancedb 0.34 的 keyword 新鲜度缺口** + `max_concurrent_queries`/FD 治理是性能换稳定性的折中。
4. **LLM 全程依赖**：切分、语言、episode、fact、profile、reflection 每个环节都调模型；每 memcell 在线 2 次 + 离线至少 3-4 次调用，token 成本随会话量线性增长；模型不可用则记忆只能缓冲不能落记忆。
5. **Reflection 有损**：官方承认合并丢失细节、无一键回滚（docs/reflection.md:319-329）。
6. **无实体级事实图谱**：不提供 "entity → facts 唯一化" 的表达；同义事实靠 LLM 合并间接去重（§6）。

### 16.3 官方声明（未完全由本次源码核验）

- benchmark 数字（§13）为仓库文档正式声明的官方结果，复现路径完整给出（benchmarks/README.md quick start）。
- EverMemOS 论文（ACL 2026）中的 SoTA 对比、自我组织记忆操作系统设计细节未在本仓库（论文在 arXiv:2601.02163）。
- `everalgo` 各库的具体提示词与算法实现细节（搜索/提取 prompt 全文、聚类阈值语义）在本仓库不可稽核（该代码在 EverAlgo 仓库）。

### 16.4 推断（未在源码/文档中直接证实）

- "ahybrid 通道性能"：hybrid 3 通道的 rrf 融合得分与 LR 校准系数 `cosine_to_lr_score` 的拟合过程（系数来源在 everalgo，未见于本仓库）。
- 每周一次 Reflection 的建议频率（docs）背后的数据支撑未在仓库给出。
- `_SUCCEEDED_KEPT=10_000`（重发判重缓存）与 15 msg/s 的换算注释是作者测算，非本次独立验证。

---

## 17. 对"私人 AI 聊天助手 Hino 的长期记忆系统"的参考价值

（面向 Hino 项目可操作借鉴清单，全部有源码锚点）

### 可吸收的工程模式

1. **md-真相 + 双派生索引**：把"用户看得到、改得动"的 Markdown 作为真相，SQLite 存状态、LanceDB 存检索，删索引不丢记忆（`infra/persistence/` + cascade）。对本地私人助手，Obsidian/VS Code 直接可读编辑是一等公民体验。
2. **两步写路径**：请求内只同步写"叙事"（episode），一切派生物（事实/画像/摘要）交给 OME 式异步策略引擎（事件总线 + APScheduler + 可热重载 toml）——聊天延迟只付一次 LLM 调用；回复期间不阻塞。
3. **边界检测的工程化**：batch/step 双策略、硬 token/消息上限防爆、3 次失败 quarantine 会话、确定性消息 ID 防重发重复切分（对 IM 型聊天断线重发极重要）。
4. **检索降级阶梯**：无 embedding/rerank 时 hybrid→rrf、vector→BM25 梯度降级，单用户跑通最低配置（纯本地小模型也可用）。
5. **soft-archive 更新语义**：新事实不物理覆盖旧事实，而是 `deprecated_by` 标记 + 搜索默认排除——可审计、可回滚、可重建，适合对"改错了"敏感的长期个人记忆。
6. **双池 embedding 并发**：写入嵌入与查询嵌入分池（`query_max_concurrent`），私人助手边聊边建库不拖垮搜索。
7. **结构化环境检查**：`make check-datetime` 一类纪律脚本 + 分层 import 门禁（import-linter）对长期维护的工程价值大。

### 需根据 Hino 场景调整/绕开的部分

1. **量级**：EverOS 面向"百 K 级记忆、单用户"；Hino 若走群聊多用户长期积累，需自建分租（EverOS 的 app/project 分区可为模型，但 SQLite 单写者假设要复核）。
2. **模型调用成本**：EverOS 每 memcell 在线 2 次 + 后台 3-6 次 LLM 调用；Hino 若预算敏感，可仅保留 boundary+episode 在线、其他全部延迟/夜里批次（EverOS 的 OME 本来就是跨进程协程，可整体脱机化）。
3. **不支持实体图谱**：若 Hino 需要"人物事实唯一化/冲突检测"，需要自研 entity/fact 层；EverOS 的 profile + Reflection 只能给近似方案。
4. **信任边界**：EverOS 无认证设计；Hino 若提供服务需自己加权限与多租隔离（EverOS 的 `allowed_hosts`/CORS 白名单思路可参考）。
5. **多模态**：EverOS 的多模态仅 text 解析为文本进记忆（`enrich_content_items`），图片长期记忆需自建。

---

## 18. 附：研究重点逐项结论（速查）

| 研究问题 | 结论（源码锚点） |
|---|---|
| 情景记忆实现 | MemCell（缓冲切分产物，SQLite payload 存档）→ Episode 叙事（md 每日日志，含 summary/subject/language），`memory/models.py:91`、`memory/extract/pipeline/user_memory.py:82` |
| 分割与事件边界 | `memory/extract/boundary/detection.py`（batch/step 双策略），切分本身由 everalgo `BoundaryDetector` 完成（`adetect_batch/adetect_step`），EverOS 负责缓冲、去重、硬限制、quarantine |
| 自主形成触发 | `/add` 触发边界判断（模型判尾部闭合即提取）；`/flush` 强制；`defer_extraction` 只缓冲；事件总线驱动 OME 异步继续（`_memorize.py`、`infra/ome/engine.py:404` `emit`） |
| 后台整理演化 | OME：10 策略（facts/summary/profile/clustering/skill/reflection），Immediate/Cron/Idle 触发 + 崩溃恢复 + 热重载（`memory/strategies/__init__.py:47`；`_background/crash_recovery.py`） |
| 跨会话整合 | cluster 几何/LLM 聚类（SQLite 表）+ profile 增量合并 + Reflection 集群内叙事合并 + AgentSkill 提炼；**无实体级去重**（§6） |
| 抽象/归纳/更新 | Reflection Select→Merge→Re-extract→Deprecate（`memory/reflection/orchestrator.py:129`）；`deprecated_by` 软归档（`records/episode.py:76`） |
| 与旧版差异 | 1.0.0 全新架构：去 Mongo/ES/Kafka/Docker 栈 → md+SQLite+LanceDB（`docs/migration-to-1.0.0.md`）；CHANGELOG 1.7/1.8 为最大重构波 |
| 生命周期闭环 | 形成→存储→索引→召回→更新→遗忘全在 §2 表中对位锚点 |
| 检索 | 向量(IVF_RQ ANN) + 全文(BM25/Tantivy) + 混合(3 通道 RRF+LR) + agentic + 多轮 LLM 检索；`deprecated_by IS NULL` + cosine radius + 标量 DSL 滤波（§5.3） |
| 模型调用策略 | 12 任务独立配置；OpenAI 兼容端点；json_schema/json_object/prompt_only 三档；双预算重试；嵌入/重排/tokenizer provider 化（§9） |
| data/ & benchmarks/ | data/=4 个示例聊天 JSON；benchmarks/=ADD→SEARCH→ANSWER→JUDGE 四阶段 runner + 4 数据集适配器 + 官方结果（§13） |