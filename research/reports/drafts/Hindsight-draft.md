# Hindsight（vectorize-io/hindsight）深度源码研究报告

## 0. 报告元数据（仓库头部信息）

| 项目 | 值 |
|---|---|
| 研究日期 | 2026-11-27 |
| 分支 | main |
| Commit Hash | `4c1727b0bc69449e5fecf30121af22afb05397cf`（tag 名称 "2026-11-27 commit: 4c1727b0..."） |
| Commit 说明 | `fix(coding-agents): replay a persistent-plugin session whose save failed before the host quit (#6980)` |
| 版本 | hindsight-all / hindsight-api / hindsight-embed 等 pyproject.toml 中 `version = "1.3.0"`（hindsight-api\pyproject.toml:7、hindsight-all\pyproject.toml:7、hindsight-embed\pyproject.toml:7） |
| 许可证 | MIT（根 LICENSE：`MIT License / Copyright (c) 2025 Vectorize AI, Inc.`） |

> 本报告中一切「源码确认的事实」均标注 `hindsight-api-slim/hindsight_api/...` 或 `hindsight-integrations/...` 等相对路径与行号，所在提交为上面的 `4c1727b0`。凡属官方文档声明或我的技术推断，会明确标注，不混同。

---

## 1. 整体架构与模块职责

### 1.1 Monorepo 布局（根目录 `pyproject.toml` / `CLAUDE.md` 顶层说明，以源码目录为准）

| 目录 | 职责 |
|---|---|
| `hindsight-api-slim/` | 核心 FastAPI 服务（Python/uv），内存引擎、检索、存储全部在此；源码实测约 395 个 Python 文件 |
| `hindsight-api/` | 发布用的发行包（`hindsight-api`、`hindsight-worker`、`hindsight-local-mcp`、`hindsight-admin` CLI 入口） |
| `hindsight-all/`、`hindsight-all-slim/` | 全量/精简独立发行捆绑包 |
| `hindsight-all-npm/` | Node.js 生命周期管理器，内嵌本地守护进程（发布为 `@vectorize-io/hindsight-all`） |
| `hindsight-control-plane/` | 管理 UI（Next.js） |
| `hindsight-cli/` | Rust CLI（用 progenitor 生成 API client） |
| `hindsight-clients/` | 生成的 SDK（Python / TypeScript / Rust / Go） |
| `hindsight-docs/` | Docusaurus 文档站（仅用于定位代码，不作为结论来源） |
| `hindsight-integrations/` | 框架集成：LiteLLM、CrewAI、LangGraph、Pydantic AI、AG2、Claude Code、coding-agents、hermes 等 |
| `hindsight-embed/` | 嵌入式 Python CLI 与本地 daemon 管理器 |
| `hindsight-system-tests/` | 黑盒端到端测试（驱动真实进程 + stub provider，无 LLM） |
| `hindsight-system-evals/` | 黑盒**质量**评测（真实 LLM + LLM-as-judge，见第 5 节） |
| `hindsight-integration-tests/` | 需要运行服务器的 E2E 测试 |
| `hindsight-extensions/` | 服务器扩展槽（租户/鉴权、HTTP 端点、MCP 工具、操作校验、memory defense） |

### 1.2 核心引擎（`hindsight-api-slim/hindsight_api/engine/`）

- **`memory_engine.py`（25,360 行）**：`MemoryEngine` 类（`engine/memory_engine.py:2987`）是主编排器，实现 `MemoryEngineInterface`。暴露 `retain_async`(:7170)、`retain_batch_async`(:7220)、`recall`(:9700)/`recall_async`(:9743)、`reflect_async`(:16318)、`update_memory_unit`(:13190)、`delete_memory_unit`(:12213) 等 250+ 方法，并承载后台任务分发（`_dispatch_task` :5287）、webhook、错误标记等。
- **`retain/`**：摄入管线 `orchestrator.py`（5,056 行，入口 `retain_batch` :1631）、`fact_extraction.py`（3,990 行，LLM 事实抽取 + chunking）、`fact_storage.py`、`entity_processing.py`、`link_creation.py`、`fold.py`（排队 retain 合并）、`memory_budget.py`、`chunk_storage.py`、`embedding_coalescer.py`。
- **`search/`**：多路检索 `retrieval.py`(:29 起为 4 路并行编排)、`fusion.py`（RRF/interleave）、`reranking.py`（cross-encoder + 组合加分）、`graph_retrieval.py`（抽象基类）、`temporal_extraction.py`、`bm25_term_selection.py`、`tags.py`/`tag_resolution.py`、`decision_reranker.py`、`recall_boost.py`。
- **`memories/`**：存储层。`base.py` 是接口（`MemoriesExtension` :1169），`postgres.py` 是默认 PostgreSQL 实现（`PostgresMemories` :85），`pg/` 子包是唯一允许直接命名表名的代码（`pg/recall.py`、`pg/retain.py`、`pg/entity_resolver.py`、`pg/links.py`、`pg/link_expansion.py`、`pg/consolidation.py`、`pg/curation.py`、`pg/graph.py`、`pg/writes.py` 等）。
- **`reflect/`**：agentic 反射 `agent.py`（3,000 行）、`prompts.py`（1,851 行）、`tools.py`（5 个工具回调）、`tools_schema.py`（OpenAI 格式工具定义）、`structured_doc.py`（结构化文档/markdown 模型）、`observations.py`、`retractions.py`、`delta_ops.py`。
- **`consolidation/`**：`consolidator.py`（4,353 行）+ `prompts.py`：把 world/experience 事实折叠成 observation（精神模型）。
- **`db/`**：数据库后端抽象（`base.py`、`postgresql.py`、`oracle.py`、`ops.py`/`ops_postgresql.py`/`ops_oracle.py`）。
- **`engine/sql/`**：SQL 方言（base/postgresql/oracle）。
- **`engine/llm_wrapper.py`**：LLM 抽象（约 20 个 provider，见第 6 节）。
- **`engine/embeddings.py`**：嵌入后端（local ST / onnx / tei / openai / cohere / zeroentropy / nvidia / litellm / gemini 等，见 `create_embeddings_from_env` :2570）。
- **`engine/cross_encoder.py`**：重排后端（local / tei / cohere / flashrank / nvidia / onnx / litellm / google / alibaba / jina-mlx / rrf passthrough，`MultiCrossEncoder` failover 链 :2171）。
- **`engine/query_analyzer.py`**：时间意图分析（`DateparserQueryAnalyzer` :277、`TransformerQueryAnalyzer` :480）。
- **`engine/maintenance.py`**：后台维护循环（`MaintenanceLoop` :148；retention 清理、操作清理、attachment 扫描、consolidation 对账、定时 mental-model 刷新）。
- **`engine/mental_model_refresh.py`**：mental model（Pages）刷新结果模型（full/delta 模式、失败原因枚举）。
- **`engine/directives/`**：Directive（行为硬规则）管理。
- **`engine/transfer/`**：bank 导出/导入/克隆。
- **`engine/storage/`**：附件对象存储（azure/gcs/s3/postgresql）。

### 1.3 API 层（`hindsight-api-slim/hindsight_api/api/`）

- `http.py`：FastAPI 路由（retain/recall/reflect/pages/entities/tags/llm-requests/audit……）。
- `mcp.py`：Model Context Protocol 服务器实现。

### 1.4 三个高层原语与文档的说法对照

文档（CLAUDE.md / docs）把记忆分为 World facts / Experience facts / Mental models。源码确认的分层是：

- **Retain** → `memory_units` 表（fact_type ∈ world/experience/observation），另存 `documents`、`chunks`、`entities`、`unit_entities`、`memory_links`。
- **Recall** → 4 路检索 + RRF + cross-encoder 重排（见第 4 节）。
- **Reflect** → 工具循环 agent，只读合成答案（`reflect_async` 的 docstring 明说 "Reflect is read-only... persists nothing"）。
- **Consolidation + Pages（mental models）** 是“反思与整合”真正的写入机制（见第 4.4 / 第 7 节）。

---

## 2. 完整记忆生命周期（形成 → 存储 → 召回 → 更新 → 遗忘/清理）

```
用户/Agent 会话
  │  retain(content, context, event_date, tags, metadata, document_id…)
  ▼
retain_batch_async (engine/memory_engine.py:7220)
  ▼
retain_batch (engine/retain/orchestrator.py:1631)
  │ 1) Memory Defense 筛查（redact/block）            extensions/memory_defense.py
  │ 2) chunk_text() 分块（fact_extraction.py:851，见 §8.1）
  │ 3) LLM 事实抽取（extract_facts_from_text :2793 / 批式 :3025）
  │ 4) embeddings 批嵌入（embedding_utils.generate_embeddings_batch）
  │ 5) [Phase1 事务外] 实体解析 + 语义 ANN 邻居       orchestrator.py::_pre_resolve_phase1 :706
  │ 6) [Phase2 事务内] insert_facts_batch + 实体/时间/语义/因果链接
  │                                           orchestrator.py::_insert_facts_and_links :891
  ▼
memory_units + documents + chunks + entities + unit_entities + memory_links
  │
  │  提交后异步副作用：_submit_post_insert_maintenance (memory_engine.py:7641)
  │    ├─ 若 enable_observations && enable_auto_consolidation → submit_async_consolidation
  │    ├─ 图维护任务（relink/prune 队列）
  │    └─ 向量索引覆盖对账（按行数阈值建/删 per-bank HNSW）
  ▼
consolidation 任务（engine/consolidation/consolidator.py::run_consolidation_job :1824）
  │   ∘ 批次上限 consolidation_batch_size=50（config.py:2239）
  │   ∘ 按 scope/分组 fetch_unconsolidated_rows（:1691）
  │   ∘ LLM 输出 create/update/delete 动作 → _apply_create_action/_apply_update_action/…（:3555/:3420）
  │   ∘ 折叠成 observation 行（memory_units fact_type='observation'，source_memory_ids 记录来源）
  │   ∘ 触发 mental-model 刷新（_trigger_mental_model_refreshes :2608）
  ▼
recall（engine/memory_engine.py::recall_async :9743 → _search_with_retries :10283）
  │   语义 / BM25 / 图 / 时间 4 臂 → 每 source 截断 → RRF/interleave 融合
  │   → trim（reranker_max_candidates）→ hydrate → cross-encoder/决策模型重排
  │   → 组合加分（recency×temporal×proof_count）→ MMR/去重 → token 预算截断
  ▼
reflect（engine/memory_engine.py::reflect_async :16318 → reflect/agent.py::run_reflect_agent :517）
  │   工具循环：search_mental_models → search_observations → recall → expand → done
  ▼
用户/Agent 读回答案（reflect 只读，不写库）
```

**更新路径**：
- 再次 retain 同一 `document_id` → delta retain（`_try_delta_retain` orchestrator.py:4077）：只重抽 content_hash 变化的 chunk；append 模式先读旧文并前置（:2006-2083）。
- `update_memory_unit`（memory_engine.py:13190）：支持编辑文本/时间/metadata、invalidate（移入 `invalidated_memory_units` 归档表）、revert 三种状态（:13235-13246 注释）；编辑后若 enable_auto_consolidation 会重投 consolidation。
- 文档删除/重打 → 级联删 observation 并重置 consolidated 标记（`delete_stale_observations_for_memories` fact_storage.py:146）。

**遗忘/清理**：
- 显式：`delete_memory_unit`/`delete_memory_units`/`delete_document`/`delete_bank`。
- invalidate 归档：`invalidated_memory_units` 表（migration `c9a1b2d3e4f5_add_invalidated_memory_units`），可 restore。
- 后台 retention：`maintenance.py::_run_retention :308` 只清 `audit_log` 与 `llm_requests`（保留天数配置），**不**按年龄删记忆（源码未见时间衰减式的自动遗忘）。
- 观察失效：consolidation 后证据被删 → observation 删除并把来源事实 requeue（`_fold_deleted_evidence` :3664）。
- 图维护：`memories/pg/graph.py` 的 relink_pass / entity_prune_pass（孤儿实体清理、失效链接重链接，`enqueue_relink_victims`/`enqueue_entity_prune_candidates` 在删除事务内入队）。

---

## 3. 核心数据结构（表 / 模型定义，文件:行号）

### 3.1 初始 Schema（`hindsight-api-slim/hindsight_api/alembic/versions/5a366d414dce_initial_schema.py`）

| 表 | 关键列（文件:行号） | 说明 |
|---|---|---|
| `banks` | bank_id(PK, text) :186 | 每个 bank 是一个隔离的“大脑” |
| `documents` | id+bank_id 复合 PK :201-213；original_text、content_hash、metadata jsonb | 原始文档体 + 内容哈希 |
| `async_operations` | operation_id(UUID PK)、status(check pending/processing/completed/failed)、result_metadata jsonb :218-243 | 异步任务与崩溃恢复（facts_committed checkpoint） |
| `entities` | id(UUID PK)、canonical_name、mention_count、first_seen/last_seen :246-263；唯一索引 `(bank_id, LOWER(canonical_name))` :263 | 实体消歧主表 |
| `memory_units` | id(UUID PK)、bank_id、document_id(FK)、text、embedding vector、context、event_date、occurred_start/end、mentioned_at、fact_type(check world/bank/opinion/observation)、confidence_score、metadata jsonb、created_at/updated_at :266-306 | 记忆单元单表；后经多处迁移新增 proof_count、source_memory_ids、tags、search_vector、updated_at 等 |
| `entity_cooccurrences` | (entity_id_1,entity_id_2) PK、cooccurrence_count、last_cooccurred :419-444 | 实体共现（实体解析信号） |
| `memory_links` | from_unit_id/to_unit_id(FK memory_units)、link_type(check temporal/semantic/entity/causes/caused_by/enables/prevents)、entity_id(可空 FK)、weight[0,1] :447-483；唯一索引 `(from,to,link_type,COALESCE(entity_id,'0000…'))` :478 | 记忆间边（时间/语义/因果/实体） |
| `unit_entities` | (unit_id,entity_id) 复合 PK :486-499 | 记忆↔实体多对多 |
| 物化视图 | `memory_units_bm25` :404-416（legacy，后被替换） | 早期 BM25 视图 |

### 3.2 后续关键迁移（文件名即含义）

- `b7c4d8e9f1a2_add_chunks_table.py:28-50`：`chunks(chunk_id text PK, document_id, bank_id, chunk_index, chunk_text)`；memory_units 增加 `chunk_id`。
- `b3c4d5e6f7a8_add_content_hash_to_chunks.py`：chunk 级 content_hash → delta retain 基础。
- `a2b3c4d5e6f8_add_gin_index_source_memory_ids.py`、`d5e6f7a8b9c0_add_bank_internal_id_and_per_bank_hnsw.py`：observation 的来源 id 与 per-bank HNSW 索引。
- `c9a1b2d3e4f5_add_invalidated_memory_units.py`：归档表。
- `a7b8c9d0e1f2_split_history_into_own_tables.py`：历史表拆分（observation_history、mental_model_history、document_history）。
- `e0a1b2c3d4e5_disposition_to_3_traits.py`：disposition 改为 3 个特质（skepticism/literalism/empathy）。
- 文本检索迁移：`c1a2b3d4e5f6_enable_pg_trgm_and_entities_trgm_index.py`、`b8c9d0e1f2a3_vchord_cosine_opclass.py`（VectorChord/vchordrq）、`a4b5c6d7e8f9_fix_per_bank_vector_index_type.py`。
- 全表由 Alembic 管理，`run_for_dialect(pg=…, oracle=…)` 双语种分发（CLAUDE.md 迁移规范 + `alembic/_dialect.py`）。

### 3.3 关键运行时模型

- `memories/base.py`：
  - `StoredMemory` :343（含 source_memory_ids/proof_count/tags/observation_scopes 等）。
  - `RecallArms` :858（semantic/bm25/graph/temporal 四臂结果）；`SemanticBm25Result` :883；`FullRecallRequest` :897。
  - `GRAPH_SEED_LIMIT = 20` :872；`GRAPH_MAX_EDGES = 10_000` :879。
  - 元数据键常量 `META_*` :110-172（context/document_id/chunk_id/observation_scopes/text_signals/created_at/updated_at/source_memory_ids/consolidated_at/consolidated…）。
- `retain/types.py`：`ExtractedFact`、`ProcessedFact`、`RetainContent`、`RetainBatchResult` 等。
- `retain/fact_extraction.py`：`Fact` :177、`ExtractedFact` :277（what/when/where/who/why 五维 + fact_type world/assistant + occurred_start/end + entities + causal_relations）、`ExtractedFactVerbose` :384、`VerbatimExtractedFact` :533。
- `reflect/structured_doc.py`：`Block` :69、`Section` :81、`StructuredDocument` :101、`CanonicalDocument` :493（markdown ↔ 结构化文档双向转换，delta 操作的基线）。
- `reflect/observations.py`：`Observation` :61（text/proof_count/trend/evidence_span）、`compute_trend` :115。
- `reflect/agent.py`：`ReflectToolTokenLimits` :96、`EvidenceIsSufficient` Protocol :65。
- `engine/response_models.py`：`RecallResultModel`、`LLMCallResult`、`TokenUsage` 等对外模型。

---

## 4. 关键算法及具体实现

### 4.1 Retain：分块、抽取、实体、链接

**分块**（`retain/fact_extraction.py`）：
- `chunk_text(text, max_chars=3000, structured_chunk_size, max_attachments_per_chunk)` :851。
- 输入分流：JSON 对话数组按轮次切（`_iter_conversation_chunks` :897）、JSONL 按行切（`_iter_jsonl_chunks` :1001）、普通文本用句感知递归切（`_iter_recursive_splits` :616，与 langchain RecursiveCharacterTextSplitter 逐字节对齐，有测试钉住边界）。含图片占位符的文本图片感知切分（`_iter_image_aware_chunks` :702）。
- **幂等性**：对任意 chunk 再切返回自身（:867-870 注释）→ chunk_id 与 delta 哈希稳定（issue #2301 系列修复都在注释中）。

**LLM 事实抽取**（`extract_facts_from_text` :2793）：
- 并行处理所有 chunk（`asyncio.gather`，:2904）；任一 chunk 抽失败 ⇒ 整个 retain 失败回滚（:2965-2971，"partial extraction is not acceptable"）。
- 容错分层：provider 内层传输重试、中层内容质量重试（`_extract_facts_from_chunk` :2149 的 outer loop，重试带 repair_hint 修正 key 漂移）、外层 auto-split（`_extract_facts_with_auto_split` :2654，输出超长时对半拆 chunk 递归）。
- **五维合并**：`what | When: when | Where: where | Involving: who | why`（:2401-2415），存进 `memory_units.text`。
- 时间：相对时间换算成绝对日期（提示词要求 + `_infer_temporal_date` :99 兜底正则）；粗粒度年份→整年区间（提示词）。
- 因果：`causal_relations` 只准引用本 chunk 内更早的事实（`FactCausalRelation.target_index < i` 校验 :2509-2514），落为 `memory_links` 的 causes/caused_by 边。

**实体解析**（`memories/pg/entity_resolver.py`，`EntityResolver` :453）：
- 三种候选策略：`full`（载入全 bank 实体 Python 匹配 :754）、`trigram`（pg_trgm GIN + LATERAL 取前 N :830）、Oracle `UTL_MATCH.JARO_WINKLER` :970；自动探测 pg_trgm 缺省时回退 full（:730-746）。
- 打分（`_resolve_from_candidates` :1169）：`score = 0.5*name_similarity + 0.3*共现 + 0.2*时间邻近`，阈值 0.6（:1343-1378，且以 trigram 为门槛、round(score,6)>=0.6 防浮点抖动）；同批近名聚类（:1402-1427，`intrabatch_merge_similarity=0.5`）。
- 标签类实体（entity_labels 配置）只做精确匹配（:1255-1273）。
- mention_count/last_seen 是**事务外**延迟刷新的（`flush_pending_stats` :545 在 retain 提交后执行，按 task id 隔离）。

**链接创建**（`memories/pg/links.py`）：
- 时间链接：批内同 fact_type、时间窗内双向边，权重 `max(0.3, 1 - hours/window)`（`_within_batch_temporal_links` :85），每单元最多 20 条（`MAX_TEMPORAL_LINKS_PER_UNIT = 20` :47）。
- 语义链接：Phase1 事务外 ANN（`compute_semantic_links_ann` :570，temp table + LATERAL 探 HNSW，top_k=50，阈值 `semantic_link_min_similarity=0.7`）＋ 批内内存矩阵（`compute_semantic_links_within_batch` :752，float32、分块、argpartition 顶 k）。
- 因果链接：`create_causal_links_batch` :935（LLM 提取的 relation 落边，权重常量见 `causal_links.py`）。
- **死锁规避**：所有并发写链接按规范化 lock-order key 排序（`_lock_order_key` :149-166，LEAST/GREATEST(from,to)+type+entity）。

### 4.2 Recall：四路并行检索

入口 `_search_with_retries`（memory_engine.py:10283）分 6 步（:10290-10296 注释）：

1. **查询嵌入 + 时间窗提取**（并行 `asyncio.gather` :10376；提取器在单线程 executor 跑，纯 CPU 不阻塞事件循环，见 `temporal_extraction.py:21-37` 的实测注释：单 worker 下 loop stall 从 1318ms→2.8ms）。
2. **4 臂检索**（`retrieve_all_fact_types_parallel` search/retrieval.py:129 → store 的 `recall_unified` memories/postgres.py:127）：
   - **语义**：`pg/recall.py::retrieve_semantic_bm25_combined_sql` :29，per-fact_type UNION ALL + 部分 HNSW 索引（`idx_mu_emb_*`）；`1 - (embedding <=> $1::vector)` 余弦距离。
   - **BM25**：同一 UNION 的 bm25 臂，`build_bm25_arm`；词选择用 `pg_stats.most_common_elems` 做 IDF 感知截断（`bm25_term_selection.py` :56-79，最长 OR tsquery 不再全库扫，防 60s+ 超时）；native 后端 `ts_rank_cd`、pg_search/pg_textsearch/vchord 用各自扩展。
   - **图**：`pg/link_expansion.py::LinkExpansionRetriever` :114，三条扩展：实体边（unit_entities 自连接，COUNT(DISTINCT entity_id)，per-entity LATERAL 上限 200）、语义 kNN 边（预计算，双向查）、因果边（+1.0 boost）；观察类走 `observation_sources` 溯源路径（`_expand_observations` :373）；得分 `tanh(count*0.5)` 相加 ∈[0,3]（:233-268）；超时降级（`link_expansion_timeout=10.0s`）。
   - **时间**：`pg/recall.py::retrieve_temporal_combined_sql` :377——先相似度排序取 pool(60)、时间窗覆盖选入口(每类型 10 个、8 桶 round-robin，`_select_with_temporal_coverage` :330)，再沿 temporal/causes/caused_by/enables/prevents 边做 BFS 传播（每跳 0.7 衰减、因果 boost 2.0/1.5，`_CAUSAL_BOOST` :312；`combined_temporal > 0.2` 才继续入队 :687），限制 5 跳、每源 10 邻居。
3. **融合**：`fusion.py`——RRF `score=∑1/(60+rank)`（:29）；consolidation 专用 interleave 轮询（:112，保每臂头部不被平均掉）。
4. **重排**：`CrossEncoderReranker.rerank`（search/reranking.py:394）：候选截断到 `reranker_max_candidates=300`（`trim_merged_candidates` recall_boost.py）；本地 CE 默认 `hindsight-ai/hs-rerank-1`（:320）；外部 API 重排器（Cohere 等）分数已在 [0,1] 直接透传，本地 logits 走 sigmoid（:542-552）；failover 链（`MultiCrossEncoder`）失败自动切下一个成员。
5. **组合加分**（`apply_combined_scoring` :181）：`combined = CE_norm × (1+α_recency×(recency−0.5)) × (1+0.2×(temporal−0.5)) × (1+0.1×(proof_norm−0.5))`；recency 可用 linear（365 天窗）/exponential（半衰 90 天）/none（:63-85）；粗粒度日期按周期**末端**记 recency 且封顶 0.5（`_recency_for_unit` :130，issue #3893）。
6. **token 预算截断**：`max_tokens` 只计 text 字段（:9810-9813）。

**预算映射**：`Budget.LOW/MID/HIGH = 100/300/1000`（`_resolve_thinking_budget` :1808，adaptive 模式按 max_tokens 比例）。

### 4.3 决策模型重排（可选）

- `search/decision_reranker.py`：`DecisionModelReranker`，用独立判断模型逐候选判“是否有帮助”（prune）+ 去重（dedup，需候选存储嵌入做相似对，`_candidate_embeddings` memory_engine.py:10258）。决策模型顺序被视作最终顺序、跳过组合加分（memory_engine.py:11025-11028）。
- Recall 本身**不调用 LLM**（除决策模型）；`reranking`/`min_scores` 均可按 bank 配置。

### 4.4 反思与整合：Consolidation + Pages

**Consolidation（observation 生成）**：
- 触发：retain/import/编辑/删除后 `submit_async_consolidation`（memory_engine.py:7667、11967、12196…）；轮询 worker 消费；`enable_observations && enable_auto_consolidation` 门控。
- 每批 ≤ `consolidation_batch_size=50`，LLM 每调用 ≤ `consolidation_llm_batch_size=8` 个事实（config.py:2239-2243）。
- 执行：`consolidator.py::_consolidate_batch_with_llm` :3957 → LLM 输出每个事实对应条目（`_FactBatchResponse` :960，含 `_CreateAction`/`_UpdateAction`/`_DeleteAction`/`_SkipAction`）→ `to_actions` :987 → 后处理（对比时间：`(stated after this fact)` 标记由**代码**比较 `mentioned_at` 而非模型比较 :152-162 注释）→ 写库（`insert_observation`/`rewrite_observation` pg/consolidation.py:320/:269）。
- observation 行也是 `memory_units.fact_type='observation'`，带 `source_memory_ids`（GIN 索引）、`proof_count`、tags、时间边界（最早 start/最晚 end），并有 `observation_history` 历史表（快照）。
- 语义近孪生合并：consolidation dedup（`_apply_dedup_create_fold` :377 / `_apply_dedup_update_fold` :435），用 interleave 召回保证“孪生”不被 RRF 压掉。
- 批原子性：一批响应在一个事务内应用（`consolidated_at` 戳，unit test `test_consolidation_batch_atomicity`）；失败批先二分再标记失败（README evals §consolidation）。
- triage：可选决策模型（TypeSafe Jev）先判定 restatement/chatter，无需 LLM（config `consolidation_triage`；README evals）。

**Pages（mental models，即“精神模型/合成文档”）**：
- 表 `mental_models`（含 content markdown、source_query、trigger、structured_content jsonb、refresh 时间戳列；migration 见 `a9b8c7d6e5f4_add_knowledge_pages.py`、`b3w4x5y6z7a8_add_structured_content_to_mental_models.py`、`c3d4e5f6g7h8_add_history_to_mental_models.py`）。
- 创建：`create_mental_model`（memory_engine.py:18474，带默认 trigger `refresh_after_consolidation: true` :20879）。
- 刷新：`_execute_mental_model_refresh` :18848——解析 scope → 全量 vs delta 决策（`ModeFallbackReason` mental_model_refresh.py:29-36）→ 用 reflect 管线在快照上跑 → delta 模式用 `STRUCTURED_DELTA_SYSTEM_PROMPT`（reflect/prompts.py:1217）输出结构化操作（add_section/update_block/delete…，`delta_ops.py`）→ 应用到 `StructuredDocument` → 渲染 markdown 存储。
- 触发方式：`refresh_after_consolidation`（consolidation 后刷新，consolidator.py:2608）、`refresh_cron`（cron）、手动；`min_refresh_interval` 冷却（memory_engine.py:4955）。

---

## 5. 记忆质量评测（hindsight-system-evals）

### 5.1 形态（README.md 实测）

- 黑盒质量评测：真实 hindsight-api 进程 + **真实 LLM**，只走公开 client，不碰引擎/SQL（README:1-5）。与 system-tests（stub LLM、确定性断言）互补。
- 判官模型独立（`judge.py`：`HINDSIGHT_EVAL_JUDGE_MODEL`，默认 Gemini，:54-105；trap 需多数确认 `confirm_met`，:123-143）。**禁止用被测同一模型当判官**（README:936-938）。
- 每个用例有类别：`<operation>/<category>/<case-id>`，`--full` 全量、默认 minimal。

### 5.2 评测集合（README 表格原文，随仓库提交存在）

| 操作 | 类别数 | 用例数 | 检查点（节选） |
|---|---|---|---|
| retain | 17 | 3+2+4+4+7+5+3+3+2+4+2+3+3+5+5+…（共 60+） | 选择性、完整性、归属、时间、语言、保真、范围、不发明、mission、模式、实体、标签、输入、chunk 边界、chunk 控制 |
| recall | 9 | 3+3+4+2+3+2+2+2+2（19 个能力用例 + 重复/池子） | 语义/关键词/时间/新旧/多跳/语言/精度/去重/区分 |
| consolidation | 10 | 3+4+2+2+2+2+4+3+3+3 | merge/update/recency/counts/entities/language/mission/scale/repetition |
| reflect | 5 | 3+2+2+2+4 + pages 2 | precision/update/aggregation/no_overreach/source_authority/pages |
| refresh_pages | 6 | 3+5+5+2+3+2 | precision/update/aggregation/no_overreach/stability/consistency |
| hermes | 4 | 2/2/2/2 | Hermes 插件端到端 |
| knowledge | — | 大量损坏文件 + 重量级文件 | 上传健壮性（45s 超时、内存上限断言） |

### 5.3 公开评测数字（**只列仓库 README/注释中真实存在的实测**，非我编造）

- retain 能力 35 例模型对比（README:129-136）：`gpt-6.1-sol` 35/35；`gpt-6-luna` 34/35；`gpt-5.6-luna` 33/35；`gemini-3.1-flash-lite` 32/35；`gemma-4-26b-a4b` 27–33/35（最近一次全 45 例 45/45）；`gemini-2.5-flash-lite` 26–27/35。**注意这些是 README 中的历史实测记录，会随模型迭代漂移，不是基准承诺。**
- chunk 上下文对 chunk_boundary 用例的影响（README:112-113）：0/5 无上下文、0/5 @50 tokens、2/5 @150、4/5 @300（deepseek-flash，一次测量）。
- recall 重排器对比（README:203-207）：本地 CE 6/19、纯 RRF 10/19、决策模型 `systemone-jev-latest` 19/19。
- BEIR SciFact 切片：**明确的基线而非 CI 门槛**（README:247-258）：50 查询 × 500 文档（51 条 gold），指标 nDCG@k/MAP@k/Recall@k/P@k/MRR@k/Hit@k/R-precision 全部自实现且用 `pytrec_eval` 交叉验证（`retrieval_metrics.py:114-190`）。此前 200 查询切片 nDCG@10=0.933 因太容易而被废弃（README:315-320）。**README 明确声明该数字不能与已发表的 SciFact nDCG@10 直接比较**（500≠5183，且排的是抽取后的 claims）。仓库内没有提交当前保留切片的最终数值。
- Hermes 端到端（2026-11-26 实测，README:748-757）：8/8 通过；前一版（无 #6931 首消息召回）3 例中 1 例通过（README:777-780）。
- 语言保持率评测在设计上按多次运行取 rate（`test_retain_language`，每输入重复 6 次计入）。

### 5.4 幻觉/防御相关评测

- retain `no_invention`（README:152-169）：给一个主体写日期/属主/地点，再给**另一个**主体写无日期声明——抽取不得把邻近值“借”过去（对应 issue #4457；`when/where/who/why` 从必填字符串改成可空字段）。
- reflect/refresh `no_overreach`：年份超出资料覆盖范围、只在某地区为真的规则——不得外推。
- reflect 防幻觉提示词“MUST ONLY use information from retrieved tool results”（prompts.py:257）；引用校验：答案中的 memory/observation/page id 必须来自工具结果集合（agent.py:745-748 `available_*_ids`，:2118-2146 唯一化与误引剔除）。
- 判官对 trap 的确认机制（judge.py:127-143）。

---

## 6. 模型调用策略（LLM / 嵌入 / 重排）

### 6.1 LLM 抽象与 provider（`engine/llm_wrapper.py` + `engine/providers/`）

- `LLMProvider`(:941)、`ConfiguredLLMProvider`(:2074)、`MultiLLMProvider`（fallback 链，`multi_llm.py`）。
- provider 枚举（`create_llm_provider` :548 + providers/ 目录实测）：openai（含 responses API `openai_responses_llm.py`）、anthropic、gemini、vertexai（google）、groq、minimax、ollama、lmstudio、litellm/litellm-router、claude-code（CLI 复用）、cursor、antigravity、github copilot、codex（openai-codex OAuth）、xai-oauth、fireworks、llamacpp、nous、none（显式禁用）、mock。
- 一次调用的参数与重试（`_call` :1409-1522）：默认 `max_retries=10`、`initial_backoff=1s`、`max_backoff=60s`（可配置）；`strict_schema` 逐调用覆盖全局 `llm_strict_schema`；scope 标记（retain_extract_facts 等）用于并发信号量（`_build_per_op_semaphores` :75 起的 `_SEMAPHORES` per-scope 限流）。
- 温度默认：retain / reflect / consolidation / mental_model_refresh 独立温度（config.py:3753-3757；reflect 0.9 默认，机械 passes 0.0）。

### 6.2 结构化输出

- `structured_output.py`：`strict_json_schema`(:159) 生成 OpenAI strict 子集（required 全列、additionalProperties:false、剥离 numeric bounds、剥离 $ref siblings）；判别联合必须以 `anyOf` 表达（`UnionSafeSchemaGenerator` :11，Gemini 拒绝 discriminator/oneOf）；`provider_json_schema`(:165) 非 strict 路径。
- retain 抽取：Pydantic 模型 `FactExtractionResponse`（{facts:[ExtractedFact]}）经 `response_format` 传 provider；**但实际先用 `skip_validation=True` 拿原始 JSON 再宽松校验**（fact_extraction.py:2275），并带 repair/re-ask 循环，防弱模型 schema 漂移。
- 严格模式开关：`HINDSIGHT_API_LLM_STRICT_SCHEMA_RETAIN` 可单独开启（错误信息提示，:2587-2589）。
- reflect 的 `response_schema`（用户传入 JSON Schema）→ `_generate_structured_output`（agent.py:288）转 Pydantic 模型 → 落库为 `structured_output`。
- 工具调用走 response schema 而非原生 tool calls（tools_schema.py:4-5 注释，`tools_via_schema.py`）。

### 6.3 嵌入后端（`engine/embeddings.py`）

- 默认 `local`：`LocalSTEmbeddings`（:328，SentenceTransformers，query/document 双编码；`SplitEmbeddings` :2422 允许 query 与 passage 用不同模型——非对称模型）。
- 其他：onnx、tei（远程）、openai、openai-codex、cohere（v3 `input_type=search_document/search_query`）、zeroentropy、nvidia、litellm/litellm-sdk、gemini/vertex。
- 批处理 + 并发信号量 + 重试预算（`_with_request_concurrency` :2524）；`embedding_model_id` 用于迁移一致性检查（:2560）。

### 6.4 重排后端（`engine/cross_encoder.py`）

- 默认 `local`：`LocalSTCrossEncoder`（:259，默认 `hindsight-ai/hs-rerank-1`）；`flashrank`（:1227）、`onnx`（:1425）、`jina-mlx`（:1842）。
- 远程：tei（:516，自带重试）、cohere（:858）、zeroentropy（:989）、siliconflow（:1031）、nvidia（:1092）、litellm（:1621）、google（:1973）、alibaba（:2129）。
- `rrf` passthrough（:1189）+ `MultiCrossEncoder`（:2171）failover 链（成员逐个尝试，最后一个可放 rrf）。

### 6.5 时间意图分析（`engine/query_analyzer.py`）

- `DateparserQueryAnalyzer`（:277）：dateparser 200+ 语言，~10-50ms/查询，加 `_DATEPARSER_LOCK` 防线程段错误；`TransformerQueryAnalyzer`（:480）: 本地 T5 模型（可选，规则+模型双通道）。
- 分析失败降级为“无时间约束”（temporal_extraction.py:100-115，issue #3217）。

---

## 7. 提示词与结构化输出设计（关键片段，均出自仓库源码）

### 7.1 事实抽取（`retain/fact_extraction.py`）

- `_BASE_FACT_EXTRACTION_PROMPT`（:1090）开头：“Extract SIGNIFICANT facts from text. Be SELECTIVE - only extract facts worth remembering long-term.”；五维格式、共指消解规则、fact_type 分类（world=用户偏好/规则/约束，assistant=助手行为）、时间处理（相对转绝对、粗粒度年份整年跨）。
- 选择性清单 `_CONCISE_GUIDELINES`（:1153）：只抽个人信息/偏好/重大事件/计划/专长/重要上下文/感官细节；**不抽**寒暄/客套/过程话/重复信息。
- 语言保持规则 `_DEFAULT_LANGUAGE_RULE`（:1069）：“Write every fact in the same language and script as the input text. Never translate…”。注释里记录了反复实测：英文 prompt 会让德语/日语输入漂回英语（issue #181/#4283）。
- 出货质量自问句（:1205）：“Would this be useful to recall in 6 months? If no, skip it.”

### 7.2 Consolidation（`consolidation/prompts.py`）

- 系统提示（`build_consolidation_system_prompt` :238）：“You keep a long-term memory. New facts arrive; you record what they say as observations…”。MISSION 优先于规则。
- 规则 `_RULES`（:112-150）：一观察一句话、一个主体一个侧面；对每个新事实逐条判断 closest observations 的 effect（unrelated/repeats/changes/ends）；“A lasting fact must end up somewhere… Otherwise it is lost.”；`deletes` 仅当两条既有观察一字不差时才删除（merged_into）。
- 时间规则 `_TIME_RULE`（:156-162）：代码已标记 `(stated after this fact)`，模型不得自行比大小；“The most recently stated value is the current one”。

### 7.3 Reflect（`reflect/prompts.py`）

- `build_system_prompt_for_tools`（:213）：开头即“CRITICAL: You MUST ONLY use information from retrieved tool results. NEVER make up names, people, events, or entities.”（:255-258）。
- 冲突消解协议（:297-335）：**同一侧面冲突 → 最新 `mentioned_at` 胜出**；但“DECISION 例外”——有理由的决策不被后到的无理由改动覆盖（:304，示例 net-30/net-45）；数字/名单 6 步审计清单（:327-333）。
- 未决歧义必须明说（:314-322）：“An honest 'the data is inconsistent about X' beats a confident wrong answer.”
- 层次检索策略（:337+）：search_mental_models → search_observations → recall（工具描述在 tools_schema.py:18-115 同样强调顺序）。

### 7.4 Pages delta（`reflect/prompts.py`）

- `STRUCTURED_DELTA_SYSTEM_PROMPT`（:1217）与 `STRUCTURED_RETRACTION_SYSTEM_PROMPT`（:1671）：增删改结构化块（add_section/update_block/delete_block 等），输出经 `delta_ops.py` 校验后应用到 `StructuredDocument`。

---

## 8. 记忆形成、召回、更新及演化

（§8 是对第 2/4 节的浓缩对照）

### 8.1 形成（Retain 管线详细链）

`retain_async`（memory_engine.py:7170）→ `retain_batch_async`（:7220）→ `retain_batch`（orchestrator.py:1631）：
1. `assert_writable(bank_id)` + bank 存活校验（:1693-1699）。
2. Memory Defense 屏检（redact/block/allow，`orchestrator.py:19-25` 导入，`extensions/memory_defense.py`：模式匹配信用卡/AWS key/API key/邮箱等，Luhn 校验，fingerprint 预览；webhook + audit 事件）。
3. 多文档分组（每文档并发上限 8，:1776）。
4. append 模式：读旧文前置合并，JSON 数组合并保持合法 JSON（`merge_json_array_parts` :225）；单调性守卫 `assert_append_extends_stored_body`（:296，防 #3989 截断）。
5. stale-request 检查（:2085-2125）：文档 `updated_at` 比本次开始新 → replace 语义跳过、append 语义抛 `ConcurrentAppendConflict` 让上层重试。
6. delta retain（:2127+、`_try_delta_retain` :4077）：按 chunk content_hash 分类（新增/变化/不变/删除），只重抽变化的。
7. 抽好后 `_pre_resolve_phase1`（:706，事务外实体解析 + ANN）、`_insert_facts_and_links`（:891，单事务写 memory_units + unit_entities + temporal/semantic/causal links）。
8. 提交后 `_submit_post_insert_maintenance`（memory_engine.py:7641）：consolidation + 图维护 + 向量索引对账。

### 8.2 召回（见 §4.2）与 Recall 的读路径

- 返回值可带：entities（`include_entities`，实体名解析）、chunks（`include_chunks`，从 top 结果按 token 预算批量拉 chunk 原文）、source facts（observation 的证据）。
- `prefer_observations`：observation 覆盖其来源原始事实（内存级去重，:11138-11192）。

### 8.3 更新与演化

- 事实层：`update_memory_unit`（:13190）支持文本/时间/标签/embedding 重嵌（`_reembed_memory_text` :13159）/metadata 编辑 + invalidate/revert 三态。
- 观察层：consolidation update/ends/delete 语义（见 §4.4）。
- 页面层：delta ops 结构化更新，历史存 `mental_model_history`。
- 趋同验证（evals refresh_pages）：页面文档跨波次累积，禁止把上一波内容当不存在（README:520-533 的两个回归案例）。

---

## 9. 错误处理及异常恢复（源码确认）

1. **异步操作 + 崩溃恢复**：所有重活走 `async_operations` 表；retain 流式路径写 `facts_committed`/`document_ids` checkpoint（orchestrator.py:111-147），worker 崩溃后由轮询器重放；`operation_id` 幂等（同 operation 重试不会重复入账）。
2. **连接错误重试**：recall 对 PG/Oracle 连接错误指数退避重试 3 次（memory_engine.py:10072-10105）；DB 层 `acquire_with_retry`/`retry_with_backoff`（db_utils.py）。
3. **LLM 故障分类**：传输层（超时/限流）在内层重试；`ProviderRateLimitResetError` 整体延迟重试（fact_extraction.py:2928-2937）；内容政策拒绝（ProviderContentPolicyError）与 401/403 凭证拒绝是**确定性失败**，直接失败不浪费重试（:2946-2963）。
4. **抽取失败即事务失败**：任一 chunk 抽不出 → 整个 retain 失败回滚（:2965-2971），杜绝“提交了 0 事实的文档”的静默丢失（issue #1833/#3708 加固：全 malformed 时抛错并给出 key 漂移信息）。
5. **重排超时/NaN**：`RerankTimeoutError` 部分评分（未评分候选按 RRF 顺序排尾部，reranking.py:518-521）；NaN 分数按 0 处理（:558-571）；初始化超时给出配置提示（:379-391）。
6. **图检索超时降级**：entity 扩展超时 → 只保留 semantic+causal（link_expansion.py:353-365）；observation 扩展超时 → 整臂放弃（:439-444）。
7. **temporal 分析失败降级**：视为无时间约束（temporal_extraction.py:107-115）。
8. **consolidation 失败批**：二分重试后标记 failed 行，`consolidation_failed_at` 字段（migration `a3b4c5d6e7f8`），可手动 `retry_failed_consolidation`（memory_engine.py:13037）重新入队。
9. **webhook/audit 非致命**：投递失败只记日志（orchestrator.py:420-421）。
10. **并发**：append 用 content_hash compare-and-set；链接批量写按 lock-order 排序防死锁（links.py:169-200）；实体统计按 task id 隔离 flush（entity_resolver.py:504-556）；银行状态缓存进程级 + 失败时回查 DB 防误报 404（memory_engine.py:10140-10217）。

---

## 10. 实际技术优势与局限

### 10.1 优势（源码确认的事实）

1. **单一 `memory_units` 表承载三种粒度**：原始事实（world/experience）与合成观察（observation）同表、同向量索引，检索链路统一（pg/recall.py 的 UNION 语法对比）。
2. **图结构一等公民**：`memory_links` 显式区分 temporal/semantic/causal/entity 边，检索时 LATERAL top-K + 传播评分；删除时 relink/prune 队列维护图一致性（pg/graph.py）。
3. **离线可见的工程化**：每个索引/查询形状都有注释说明为什么（HNSW 部分索引 per-fact_type、pg_trgm candidate 截断、死锁排序、pg_stats 词选择、temp-table LATERAL ANN）——绝大多数修的是线上真实故障（issue 号遍布注释）。
4. **强一致 + 可恢复的 retain**：事务内写事实+边，事务外只做可重试的统计；checkpoint 支持多文档批量崩溃恢复。
5. **全方位的非 LLM 确定性机制**：时间提取（dateparser）、实体消歧（trigram+共现+时序打分）、BM25 词选择、重排加分公式，都可离线回归测试。
6. **评测分级明确**：stub 系统测试（机制）与真实 LLM 评测（质量）分离，判官独立、trap 先断、数字只当基线——README 明说哪些数字不跨语料可比。

### 10.2 局限 / 未在源码中看到的部分（区分声明）

- **未见“主动遗忘”算法**：没有按年龄/访问频次的自动遗忘或记忆强度衰减写入路径；retention 只清 audit/llm 痕迹（maintenance.py:308-317）。文档风格的“记忆会遗忘”未在源码实现文件中发现对应机制。
- **LLM 依赖面大**：事实抽取、consolidation、页面 delta 都需要 LLM；`provide none` 时强制 `retain_extraction_mode=chunks`（config.py:4969）降级为存原文。
- **评测数字会漂移**：README 里的 35/35 等是特定日期的历史记录（标注了模型与日期），非持续承诺；BEIR 数字明确声明不可与发布论文比较。
- **性能数据（我未验证）**：`temporal_extraction.py:29-33` 注释里的 1318ms→2.8ms 与词选择注释里的 60s+ 超时是源码作者实测记录，本报告未复跑；**未在源码中发现**端到端延迟/吞吐的正式基准数据（perf 脚本存在，但数值未提交）。
- **多 bank 间检索是客户职责**：文档/接口明确单请求单 bank（CLAUDE.md API Design），跨 bank 查询需客户端编排（知识库关联除外 `include_documents`）。

### 10.3 我的技术推断（非源码断言）

- observation 与事实同表是刻意的折衷：检索链路简单（四臂不需要第二套 SQL），代价是 `fact_type` 过滤与 `prefer_observations` 逻辑复杂度转移到 recall 编排层。
- 每条记忆 20 条时间链接/50 条语义链接的上限（links.py:47、graph.py:63 的对称值）说明他们预先接受了图的不完备性——召回对“远邻”不保证，靠语义臂兜底。
- 决策模型（Judgment/判断模型）是一条正在扩大的路线：evals 里召回/consolidation/页面 delta 三处都有决策模型选项，未来可能取代部分 LLM 轮次。

---

## 11. 测试体系及公开评测结果

| 层 | 位置 | 内容 |
|---|---|---|
| 单元/集成（stub LLM） | `hindsight-api-slim/tests/`（~500 文件） | 确定性机制测试；`pytestmark = pytest.mark.hs_llm_core` 用真实 LLM + judge 断言模型行为（CLAUDE.md 规范） |
| 黑盒系统测试 | `hindsight-system-tests/` | stub provider + pg0，走公开 SDK 的能力故事 |
| 质量评测 | `hindsight-system-evals/` | 真实 LLM + LLM-as-judge（见 §5） |
| AMB 基准 | AMB_REF（vectorize-io/agent-memory-benchmark） | LoComo / LongMemEval / BEAM / PersonaMem / sde-bench + 知识库基准（ViDoRe V3 等） |
| 性能 | `scripts/benchmarks/run-perf-test.sh` | mock LLM + pg0 系统性能；数字未在仓库内提交 |

公开评测结果仅以 §5.3 列出的 README 实测为准；**仓库内没有**“发布版 nDCG@10=X.XX 可对外宣称”的硬指标文件（BEIR 模块里只有 floor 与断言，永不作 CI 门槛，读回数值需自行运行）。

---

## 12. 部署方式与依赖

- **数据库**：PostgreSQL + pgvector（默认，Alembic 迁移随启动自动执行；也支持 Oracle 23ai，`run_for_dialect` 双语种）。本地开发默认内置 pg0（嵌入式 Postgres，CLAUDE.md system-tests 前提 `uv sync --frozen --extra embedded-db`）。向量索引支持 pgvector HNSW / VectorChord / vchordrq / ScaNN（`_vector_index.py`、`b8c9d0e1f2a3_vchord_cosine_opclass.py`）；文本检索支持 native tsvector / pg_search / pg_textsearch / vchord BM25 / pgroonga / Oracle Text（config `text_search_extension`）。
- **运行**：`./scripts/dev/start.sh`（API+控制台）；`UV` 管理 Python；Node（Next.js 控制台）；Rust（CLI）。
- **入口**：pip 发布为 `hindsight-api` / `hindsight-worker` / `hindsight-local-mcp` / `hindsight-admin`；embed 分发 `hindsight-embed`（uvx 回退）；npm `@vectorize-io/hindsight-all` 本地 daemon。
- **LLM/嵌入/重排**：默认全部本地模型（sentence-transformers、`hindsight-ai/hs-rerank-1`、EmbeddingGemma 2 于 knowledge eval 提及），可切换为远程提供方（§6）。
- **多租户**：schema 级隔离（`database_schema`/tenant extension），`fq_table` 按当前 schema 限定（schema.py:51-98）。
- Docker/Helm/monitoring 目录存在（部署脚手架），未在本报告中深挖。

---

## 13. 许可证及代码复用条件（MIT）

根 LICENSE 为 MIT（Copyright (c) 2025 Vectorize AI, Inc.）。允许使用、复制、修改、合并、出版、分发、再许可与销售，前提是保留上述版权与许可声明；软件按现状提供，无任何明示或默示担保。**对 Hino 项目的参考价值上**：可以自由借鉴/移植，但若拷贝源码须保留版权声明；文档/商标另行注意（CODE_OF_CONDUCT、CONTRIBUTING、SECURITY 均存在，非许可证内容）。数据/评测语料（BEIR、LoComo 等）版权归各自数据集。

---

## 14. 对「私人 AI 聊天助手 Hino 的长期记忆系统」的潜在参考价值

针对 Hino（一个私人聊天助手）可抽取的高价值设计点（标注可迁移性与成本）：

1. **记忆分层模型（可直接借鉴）**：原始事实（events/preferences/rules）→ 自动合成的观察（observation，单一侧面一句话）→ 用户可查的医案式页面/精神模型。聊天助手只需要前两层，第三层可选。参考 `consolidation/prompts.py::_RULES` 的“一观察一侧面、MISSION 优先”配方。
2. **时间是一等信号**：`mentioned_at`（何时陈述）与 `occurred_start/end`（何时发生）分离，冲突时“最新陈述胜出”且保留旧值作历史。对聊天助手纠正记忆（“不，我不喜欢 X”）是刚需。参考 reflect/prompts.py:297-335 与 consolidation `_TIME_RULE`。
3. **四路检索可按需裁剪**：Hino 单用户量级下，语义 + BM25 两臂 + 轻量时间窗即可；图臂与决策模型重排可后置。默认参数（chunk 3000 字符、RRF k=60、reranker cap 300）可在小规模下直接套用。
4. **幂等与崩溃恢复**：`operation_id` 幂等、append 单调性守卫、checkpoint——聊天助手长期运行、随时可能被杀进程，这套做法值得抄（coding-agents 插件的磁盘游标 + orphan replay 正是本次 commit 的主题）。
5. **评测方法学**：LLM-as-judge + trap 断言 + 独立判官模型——Hino 要给“记忆系统没做坏”设门槛，这套是最经济的起点（尤其 retain no_invention 与 reflect no_overreach 两类幻觉用例）。
6. **注意成本**：每轮对话 retain 都会触发一次 LLM 抽取与（可选的）consolidation；单用户低量级建议降低批次、延长 consolidation 触发间隔、或只在 idle 时跑。consolidation 的 `llm_batch_size=8`/`batch_size=50` 可直接复用。
7. **不需要的部分**：bank 多租户隔离、图维护队列、BEIR 级基准、多 provider OAuth——对本地单用户助手是过度设计。

---

## 附录 A：本次 Commit（4c1727b0）专题——coding-agents 持久化插件的写回重放

- 主题：persistent-plugin（RuntimeCore 这类宿主）的会话写回在宿主退出前失败时，以前内存里的 retain 游标随进程消失、永不重试。修复把游标落盘（`session-cache.ts` 的 `fileCursorStore`，memoized 每进程每 harness 一份），并在每次成功写回后运行共享的孤儿重放 `replayOrphanedSessions`（`retain-hook.ts:211`，原为 #6097 引入），为持久化插件补了 `fetchTurns` 源：DSH 从 `ctx.sessionPersistence.open(id,'read')`、opencode/Kilo 从 `GET /session/{id}/message` 读回过往会话；没有该源的宿主不重放。
- 语义（源码确认）：`retain-hook.ts` —— 游标状态 `dirty/pending` 表示上次写失败（:196-205 注释）；重放只针对 idle ≥30 分钟（`ORPHAN_IDLE_MS` :192）、年龄 ≤3 天（`ORPHAN_MAX_AGE_MS` :194）的孤儿；读不回的会话记 `retain_replay_unavailable` 并保持“欠账”留待下次；重放写回走同一 cursor → 服务端操作幂等折叠；失败重放立即停止后续（:287-290）；宿主 kill 余量 `HOST_DEADLINE_MARGIN_MS=2000`（:41）。
- 涉及文件：`src/core/retain-cursor.ts`、`session-cache.ts`、`retain-hook.ts`、`chat.ts`、`runtime.ts`、`dsh.ts`、`harness/plugin-entry.ts` 与对应测试。

## 附录 B：referenced 术语速查

| 术语 | 含义（以源码为准） |
|---|---|
| bank | 隔离的记忆库（每用户/每 agent 一个） |
| memory unit / fact | `memory_units` 行；world/experience/observation 三种 |
| observation | consolidation 从事实合成的单侧面语句（fact_type='observation'），带证据 source_memory_ids |
| mental model / page | 用户可见的合成文档（Markdown），可触发式刷新 |
| directive | 行为硬规则，reflect 系统提示注入，优先于一般规则 |
| disposition | bank 个性/怀疑度等 3 特质，只影响 reflect |
| TEMPR | 文档中对 recall 的旧称（tools.py:503 注释），指本仓库的时间感知混合检索 |