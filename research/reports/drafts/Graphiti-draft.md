# Graphiti（getzep/graphiti v0.32.1）深度源码研究报告

## 报告元数据

| 项目 | 值 |
|---|---|
| 研究日期 | 2026-11-27 |
| 仓库 | getzep/graphiti（本地克隆） |
| 分支 | main |
| Commit Hash | 2a4f079ccedf32c36693e503d0a1cdfa2821d223（"@goranai has signed the CLA"） |
| 版本 | pyproject.toml `version = "0.32.1"`（graphiti_core 包名 `graphiti-core`） |
| 许可证 | Apache-2.0（根 LICENSE 文件；`graphiti_core/nodes.py:1-15` 头注释亦为 Apache-2.0） |
| README 论文 | [Zep: A Temporal Knowledge Graph Architecture](https://arxiv.org/abs/2501.13956)（README.md:92） |

> 全仓代码结论均基于 Commit `2a4f079c`；文中"源码：文件:行号"即可按仓库根目录相对路径直接核查。

---

## 1. 整体架构与模块职责

### 1.1 分层结构（源码确认）

```
Graphiti 客户端（graphiti_core/graphiti.py，Graphiti 类，约 2781 行）
  ├─ Namespace 薄封装（graphiti_core/namespaces/，如 graphiti.nodes.entity.save）  ← spec/driver-operations-redesign.md:25-26
  ├─ Operations ABC（graphiti_core/driver/operations/*_ops.py，纯 DB I/O 接口）
  │    └─ 各驱动实现：driver/neo4j/operations/、driver/falkordb/operations/、driver/neptune/operations/、driver/relate/operations/
  └─ GraphDriver（graphiti_core/driver/driver.py:90-211，连接 + 查询执行，含 search_interface / graph_operations_interface 两个遗留接口）
```

设计目标（`spec/driver-operations-redesign.md:5-13`）：数据模型类（`EntityNode`/`EntityEdge`）保持为纯数据 Pydantic 模型（Phase 1 仍保留 DB 方法以便向后兼容），DB 行为由 driver 的 Operations 承担。

### 1.2 核心模块清单（源码确认）

| 模块 | 路径 | 职责 |
|---|---|---|
| 数据模型 | `graphiti_core/nodes.py`、`edges.py` | Node/Edge Pydantic 模型（含 DB 读写 API） |
| 图模型查询 | `graphiti_core/models/nodes/node_db_queries.py`、`models/edges/edge_db_queries.py` | 各后端 Cypher 语句（MERGE/索引/返回列） |
| 驱动 | `driver/neo4j_driver.py`、`falkordb_driver.py`、`neptune_driver.py`、`relate_driver.py` | Bolt / Redis 模块 / Gremlin / Relate 连接 |
| 检索 | `search/search.py`（编排）、`search/search_utils.py`（bm25 / 向量 / BFS 原语 + 重排）、`search/search_config*.py`（策略配方）、`search/search_filters.py`（时间/端点过滤） |
| 摄取维护 | `utils/maintenance/node_operations.py`、`edge_operations.py`、`dedup_helpers.py`、`temporal_edge_utils.py`、`combined_extraction.py`、`dangling_endpoints.py`、`community_operations.py` | 提取→解析→去重→时间化→社区 |
| 批量工具 | `utils/bulk_utils.py` | 批量写入、批量去重、批量提取 |
| 并行摄取 | `ingestion/`（config / scheduler / phases / change_set / state_store / sqlite_state_store / delta / graph_reader） | 可选 opt-in 并发摄取（乐观并发） |
| LLM 客户端 | `llm_client/`（client.py、openai_client.py、openai_base_client.py、anthropic/gemini/groq/azure、llm_runtime.py、prompt_config.py、token_tracker.py、errors.py、cache.py） | 多提供方、结构化输出、重试、token 统计 |
| Embedder | `embedder/`（client.py、openai.py、gemini.py、voyage.py、azure_openai.py） | 默认 OpenAI `text-embedding-3-small`，1024 维截断 |
| Cross-Encoder | `cross_encoder/`（client.py、openai/gemini/bge_reranker） | 重排相关度 |
| 提示词 | `prompts/`（extract_nodes、extract_edges、extract_nodes_and_edges、dedupe_nodes、dedupe_edges、summarize_nodes、summarize_sagas、eval、lib.py 提示词库） | 全部 LLM 提示词与响应 schema |
| 查询助手 | `graph_queries.py`（索引创建、fulltext/向量函数）、`helpers.py`（semaphore_gather、Lucene 转义、日期解析） | 跨后端查询生成 |
| 遥测 | `telemetry/`（PostHog 事件）、`tracer.py`（OpenTelemetry） | Graphiti 初始化事件、span |
| 命名空间 | `namespaces/nodes.py`、`edges.py` | 对外的对象级 CRUD API |
| 服务器 | `server/graph_service/`（FastAPI REST） | messages / search / get-memory 等端点 |
| MCP | `mcp_server/src/` | Model Context Protocol 服务器（stdio / SSE / streamable HTTP） |

### 1.3 外部依赖（`pyproject.toml:13-64`，源码确认）

- 运行时必装：`pydantic>=2.11.5`、`neo4j>=5.26.0`、`openai>=1.91.0`、`httpx>=0.28.1`、`tenacity>=9.0.0`、`numpy>=1.0.0`、`python-dotenv>=1.0.1`、`posthog>=3.0.0`、`certifi`
- 可选 extra：`anthropic`、`groq`、`google-genai`、`falkordb`、`falkordblite`、`voyageai`、`gliner2`、`neo4j-opensearch`、`sentence-transformers`、`neptune`（langchain-aws + opensearch-py + boto3）、`relate`（relate-db 嵌入式，Python 3.11+）、`tracing`（opentelemetry）

---

## 2. 完整记忆生命周期

（源码：`graphiti_core/graphiti.py:1630-1950` `add_episode`，配合 `utils/` 各维护函数）

1. **摄取（add）**：调用方给 `add_episode(name, episode_body, source_description, reference_time, ...)`。`reference_time` 是事件发生时刻（bi-temporal 的"有效时间"维度），`created_at`（当前 UTC，`utc_now()`）是"事务时间"维度。
2. **取上文**：`retrieve_episodes(reference_time, last_n=RELEVANT_SCHEMA_LIMIT=10)` 取 `valid_at <= reference_time` 的最近 10 条（`graphiti.py:1774-1789`；`utils/maintenance/graph_data_operations.py:65-165` 的 Cypher `WHERE e.valid_at <= $reference_time`）。也可传入 `previous_episode_uuids` 显式指定。
3. **创建 EpisodicNode**：`EpisodicNode(uuid?, name, group_id, source, content, source_description, created_at=now, valid_at=reference_time)`（`graphiti.py:1792-1805`）。
4. **抽取节点**：`extract_nodes`（`utils/maintenance/node_operations.py:76-165`）→ 单次 LLM 调用（按 source 类型选 message/json/text 提示词）。
5. **节点解析（去重）**：`resolve_extracted_nodes`（`node_operations.py:844-984`）三级：identity 属性精确匹配 → 确定性相似度（精确名 + MinHash/LSH 模糊）→ LLM 裁决。
6. **抽取边**：`extract_edges`（`utils/maintenance/edge_operations.py:139-401`）→ 一次 LLM 调用返回 `ExtractedEdges`，包含 valid_at/invalid_at/relation_type/fact/episode_indices。
7. **边解析**：`resolve_extracted_edges`（`edge_operations.py:429-663`）：端点过滤搜索重复候选 + 全图失效候选 → `decide_edge_against_candidates`（LLM 判重）→ `_apply_temporal_invalidation` + `resolve_edge_contradictions`（时间冲突处理，见 §6）。
8. **属性与摘要**：`extract_attributes_from_nodes`（`node_operations.py:1061-1104`）：typed 属性 LLM 抽取 + 批量摘要 LLM + `create_entity_node_embeddings`（name 嵌入）。
9. **持久化**：`_process_episode_data`（`graphiti.py:1136-1248`）→ `build_episodic_edges`（MENTIONS 边）→ `add_nodes_and_edges_bulk`（`utils/bulk_utils.py:135-175`，单个 session `execute_write` 事务写全部）→ 可选 saga 关联（HAS_EPISODE / NEXT_EPISODE 边）。
10. **社区（可选）**：`update_communities=True` 时逐节点增量更新社区（`graphiti.py:1897-1913`）。
11. **搜索召回**：`graphiti.search` / `search_` → `search/search.py`。
12. **更新/失效**：后续 episode 摄取时通过边解析自动把被新事实覆盖的旧边标 `invalid_at` + `expired_at`（不删除）。
13. **显式删除**：`remove_episode`（`graphiti.py:2662-2781`）级联删除只被该 episode 支持的节点/边，并重建受影响节点摘要。

并发模式（`ingestion/`）：`ConcurrentIngestionConfig` 打开后走 Admit（写 episode 节点、分配 seq）→ Analyze（并发，最多 window 个单位，只读）→ Commit（按 seq 串行，读候选→修复→写 ChangeSet）→ Enrich（按序补属性/摘要）四阶段（`spec/concurrent-group-ingestion.md:18-33`，实现于 `ingestion/scheduler.py` + `ingestion/phases.py` + `ingestion/change_set.py`）。

---

## 3. 核心数据结构（Node / Edge / Episodic 模型）

### 3.1 Node 基类 —— `graphiti_core/nodes.py:98-242`（源码）

```python
class Node(BaseModel, ABC):
    uuid: str = Field(default_factory=lambda: str(uuid4()))
    name: str
    group_id: str          # 图分区标识（多租户/多知识域隔离）
    labels: list[str]      # 实体类型标签，校验只允许字母数字下划线开头（validate_node_labels）
    created_at: datetime = Field(default_factory=lambda: utc_now())
```

- `group_id` 是硬隔离：大多数查询都按 `e.group_id IN $group_ids` 过滤；FalkorDB 上不同 group 甚至存到不同 Redis 图中（`mcp_server/src/graphiti_mcp_server.py:188-203` `_driver_for_group` + `driver.clone(database=group_id)`）。
- `Node.__eq__/__hash__` 按 uuid（`nodes.py:149-155`）。

### 3.2 三种数据节点（源码）

| 类 | 位置 | 关键字段 |
|---|---|---|
| `EpisodicNode` | `nodes.py:245-496` | `source: EpisodeType`（message/json/text/fact_triple，`nodes.py:59-95`）、`source_description`、`content`（原始数据）、`valid_at`（原始文档/事件时刻）、`entity_edges: list[str]`（本 episode 关联的边 uuid）、`episode_metadata` |
| `EntityNode` | `nodes.py:499-784` | `name_embedding`（名字向量，存于图）、`summary`（region 摘要，随数据演化）、`attributes: dict`（按标签依赖，可自定义 schema） |
| `CommunityNode` | `nodes.py:787-964` | `name_embedding`、`summary`（成员节点区域摘要） |
| `SagaNode` | `nodes.py:967-1128` | `summary`、`first/last_episode_uuid`、`last_summarized_at`（摄取时间水位）、`last_summarized_episode_valid_at`（事件时间水位） |

实体名/摘要向量生成与加载：`EntityNode.generate_name_embedding`（`nodes.py:506-515` 调用 embedder.create）、`load_name_embedding`（`nodes.py:517-544`）；批量版 `create_entity_node_embeddings`（`nodes.py:1214-1223`，用 `create_batch`）。

### 3.3 Edge 基类与五种边 —— `graphiti_core/edges.py`（源码）

`Edge(BaseModel, ABC)`（`edges.py:48-105`）：`uuid`、`group_id`、`source_node_uuid`、`target_node_uuid`、`created_at`。

| 类 | 位置 | 图里的关系类型 | 用途 |
|---|---|---|---|
| `EpisodicEdge` | `edges.py:108-225` | `(Episodic)-[MENTIONS]->(Entity)` | episode 提到某个实体（溯源） |
| `EntityEdge` | `edges.py:228-555` | `(Entity)-[RELATES_TO]->(Entity)` | 事实三元组主边，**核心的时间管理载体** |
| `CommunityEdge` | `edges.py:558-669` | `(Community)-[HAS_MEMBER]->(Entity)` | 社区成员关系 |
| `HasEpisodeEdge` | `edges.py:672-802` | `(Saga)-[HAS_EPISODE]->(Episodic)` | saga 包含 episode |
| `NextEpisodeEdge` | `edges.py:805-937` | `(Episodic)-[NEXT_EPISODE]->(Episodic)` | saga 内 episode 时序链 |

### 3.4 EntityEdge 的时间字段（核心，源码 `edges.py:228-259`）

```python
expired_at:   datetime | None  # Graphiti 标记该边失效的时刻（事务时间）——"何时被系统打上失效标"
valid_at:     datetime | None  # 事实变真的时刻（有效时间起点）；将来时计划/承诺用 episode 参考时刻而非未来发生日期
invalid_at:   datetime | None  # 事实停止为真的时刻（有效时间终点）；软性截止日期不算 invalid_at
reference_time: datetime | None  # 产生该边的 episode 的参考时间戳
episodes: list[str]            # 引用该边的 episode uuid 列表（溯源 + MENTIONS 数量）
fact: str                      # 自然语言描述的完整事实（带全部具体细节）
fact_embedding: list[float] | None  # fact 的向量（存在边的属性里，Neo4j setRelationshipVectorProperty）
```

字段说明原文（`edges.py:236-253`）：`expired_at` = "datetime of when Graphiti marked the edge as invalidated (transaction time); use invalid_at to find when the fact stopped being true"；`valid_at` = "datetime of when the fact became true; future-tense plans/promises use the episode reference time rather than the future occurrence date"；`invalid_at` = "datetime of when the fact stopped being true; soft deadlines are not invalid_at"。

> 三个时间字段（valid_at/invalid_at/expired_at）+ created_at + reference_time，构成**双向时间（bi-temporal）**模型：valid_at/invalid_at 描述事实在现实世界何时为真（有效时间 / assertion 区间），expired_at/created_at 描述知识在系统中何时被写入/标记失效（事务时间 / ingestion 区间）。README.md:125-126 声明"当信息变化时旧事实被 invalidate 而非删除"。

### 3.5 图里实际持久化（源码确认）

- EntityNode 保存：`models/nodes/node_db_queries.py:109-157`，Neo4j 用 `MERGE (n:Entity {uuid:...}) SET n:labels SET n = $entity_data` + `CALL db.create.setNodeVectorProperty(n, "name_embedding", ...)`。
- EntityEdge 保存：`models/edges/edge_db_queries.py:52-100`，Neo4j 用 `MERGE (source)-[e:RELATES_TO {uuid:...}]->(target) SET e = $edge_data` + `setRelationshipVectorProperty`；FalkorDB 用 `vecf32()`；Neptune/Relate 用字符串拼接向量。
- 返回列：`edge_db_queries.py:170-206`（默认不返回向量，需 `load_fact_embedding` 显式加载）；`node_db_queries.py:260-270`。
- 索引：`graph_queries.py:21-110`（Neo4j 范围索引覆盖 uuid/group_id/name/created_at/valid_at/expired_at 等 + 4 个 fulltext 索引 `episode_content`/`node_name_and_summary`/`community_name`/`edge_name_and_fact`；FalkorDB 用 `CREATE FULLTEXT INDEX ... OPTIONS {stopwords:...}`）。

---

## 4. 关键算法及具体实现

### 4.1 实体解析（Entity Resolution）三级流水线

入口 `resolve_extracted_nodes`（`node_operations.py:844-984`）→ `resolve_nodes_with_candidates`（`node_operations.py:882-984`）：

1. **候选收集**（`_collect_candidate_nodes`，`node_operations.py:459-494`）：每提取到的名字并行跑三路：
   - identity 属性查询（`EntityNode.get_by_attribute_values`，`node_operations.py:497-541`，仅 Neo4j/FalkorDB）；
   - 精确名查询（`EntityNode.get_by_names`，`node_operations.py:544-586`）；
   - 名字向量相似度搜索（`node_similarity_search`，阈值 `NODE_DEDUP_COSINE_MIN_SCORE=0.6`，`node_operations.py:589-629`）。
2. **确定性规则**（`dedup_helpers.py`）：
   - identity 精确匹配：`_resolve_with_identity_properties`（`dedup_helpers.py:259-291`），按 `identity_properties`（如 {"Person": ["email"]}）精确等值；取最早创建者（`candidate.created_at` 排序）。
   - 相似度：`_resolve_with_similarity`（`dedup_helpers.py:321-380`）：精确归一化名匹配（唯一命中即合并；多个命中则交 LLM）；熵门控（`_has_high_entropy`，`dedup_helpers.py:80-86`，短名/低熵名不进模糊匹配）；模糊路径用 **3-gram shingles + MinHash（32 个 permutation） + LSH（每 band 4 个 hash） + Jaccard 阈值 0.9**（`dedup_helpers.py:89-147`）。
3. **LLM 兜底**：`_resolve_with_llm`（`node_operations.py:677-842`）把"候选未解决"的节点连同候选（id/name/entity_type/summary/attributes）交 `dedupe_nodes.nodes` 提示词，返回 `NodeResolutions`（每个节点 `duplicate_candidate_id` 或 -1），并防御性丢弃越界/重复 id（`node_operations.py:791-836`）。
4. 合并规则：`_promote_resolved_node`（`dedup_helpers.py:171-189`）合并非空属性并把更具体的标签提升到 canonical 节点；`uuid_map` 记录 extracted→canonical 映射用于后续边指针重映射。

批量去重（`dedupe_nodes_bulk`，`bulk_utils.py:487-653`）：先对每个 episode 各自与图解析，再在批内用 `_build_directed_uuid_map`（union-find 路径压缩，`bulk_utils.py:73-102`）压缩别名链。

### 4.2 边去重与矛盾处理（核心算法）

`resolve_extracted_edges`（`edge_operations.py:429-663`）流程：

1. **快速重名去重**：`find_exact_duplicate_edge`（`edge_operations.py:666-693`）——同 (source, target, 归一化 fact) 或反方向同 (target, source, 归一化 fact, 同 name) 视为重复。
2. **重复候选**：对每条 extracted edge 用 `EDGE_HYBRID_SEARCH_RRF` 搜索，但 `_pair_search_filter` 把候选限制在两端点（`edge_operations.py:404-416`），`_same_pair_edges` 过滤自环（`edge_operations.py:419-426`）；**复用 fact 向量避免再嵌入**（`edge_operations.py:514-537`）。
3. **失效候选**：另外做一次全图搜索，去掉重复候选重叠部分（`edge_operations.py:552-579`）。
4. **LLM 裁决**：`decide_edge_against_candidates`（`edge_operations.py:928-1032`）——`dedupe_edges.resolve_edge` 提示词返回 `EdgeDuplicate{duplicate_facts: list[int], contradicted_facts: list[int]}`（idx 连续编号：重复候选在前、失效候选在后）。fast-path：fact 文本与端点逐字相同则直接复用（不调 LLM）。
5. **时间失效**：`_apply_temporal_invalidation` + `resolve_edge_contradictions`（§6.2）。
6. 结果三元组 `(resolved_edges, invalidated_edges, new_edges)`，`entity_edges = resolved + invalidated` 一并持久化（`graphiti.py:1871`），使失效也写库。

### 4.3 多跳检索（BFS）实现

`edge_bfs_search`（`search_utils.py:430-511`）：

```
UNWIND $bfs_origin_node_uuids AS origin_uuid
MATCH path = (origin {uuid: origin_uuid})-[:RELATES_TO|MENTIONS*1..{bfs_max_depth}]->(:Entity)
UNWIND relationships(path) AS rel
WITH rel AS e, startNode(rel) AS n, endNode(rel) AS m
WHERE type(e) = 'RELATES_TO'
... RETURN DISTINCT ...
```

- 深度默认 `MAX_SEARCH_DEPTH=3`（`search_utils.py:67`）。
- 单条 Cypher 变长路径展开（`-[:RELATES_TO|MENTIONS*1..N]->`），经过 MENTIONS 允许从 episode 出发。
- `node_bfs_search`（`search_utils.py:723-794`）同理取节点；`node_distance_reranker`（`search_utils.py:1569-1621`）用最短路径距离给候选排序（直接在 Cypher 里 `MATCH (center)-[:RELATES_TO]-(n)` 判断一跳，未命中者按无穷远）。
- 编排层：`COMBINED_HYBRID_SEARCH_CROSS_ENCODER` 里若未显式给 `bfs_origin_node_uuids`，会用 bm25/向量命中的端点为种子再扩一层 BFS（`search/search.py:341-362`、`553-572`），实现"查询→实体→邻接事实"的多跳闭合。

---

## 5. 数据库与索引设计

### 5.1 支持的后端（源码确认）

`GraphProvider` 枚举（`driver/driver.py:59-63`）：`NEO4J / FALKORDB / NEPTUNE / RELATE`。

- **Neo4j**（默认，`neo4j_driver.py`）：`AsyncGraphDatabase.driver(uri, auth=(user, password))`（`neo4j_driver.py:73-76`），默认库名 `neo4j`（`neo4j_driver.py:70`）；启动时异步建索引（`neo4j_driver.py:92-99`）；真实事务 `transaction()`（`neo4j_driver.py:148-158`，commit/rollback 语义）；写路径用 `session.execute_write` 托管事务（`bulk_utils.py:163-175`）。
- **FalkorDB**（`falkordb_driver.py`）：Redis 模块 Graph；无真实事务（session 包装器直接执行，`spec/driver-operations-redesign.md:133-139`）；向量存 `vecf32`。
- **Neptune**（`neptune_driver.py`）+ Amazon OpenSearch（AOSS）做 fulltext；向量以字符串逗号拼接存储。
- **Relate**（`relate_driver.py`）：嵌入式 relate-db（Python 3.11+），`relate-db==1.0.1`。

### 5.2 索引（源码 `graph_queries.py:21-110`）

- Neo4j 范围索引：各对象 uuid / group_id / name / created_at / valid_at（Episodic）/ expired_at / valid_at / invalid_at（RELATES_TO）。
- Neo4j fulltext 索引（BM25）：`episode_content`（Episodic.content/source/source_description/group_id）、`node_name_and_summary`（Entity.name/summary/group_id）、`community_name`、`edge_name_and_fact`（RELATES_TO.name/fact/group_id）。
- FalkorDB 对应 fulltext 索引 + 明文 stopwords 列表（`spec`/`driver/falkordb`）。
- **向量索引位置**：node `name_embedding` 与 edge `fact_embedding` 直接作为图元素属性存储（Neo4j 向量属性）。**未发现**独立的向量索引基础设施（如 FAISS/OpenSearch kNN 作为一等检索后端）——Neo4j 的相似度走 `vector.similarity.cosine()` 表达式逐候选计算（`graph_queries.py:123-128`），FalkorDB 用 `vec.cosineDistance`。这属于架构事实，性能影响见 §12。

### 5.3 group_id 隔离

`get_default_group_id(provider)`（`helpers.py:77-85`）：FalkorDB 默认 `'_'`，其余 `''`；服务端 `_driver_for_group` 对每个非默认 group 克隆 driver（`graphiti_mcp_server.py:188-203`）；核心 `_resolve_request_scope`（`graphiti.py:1600-1628`）为并发调用提供 per-request driver（避免共享 self.driver 被并发换库，issue #1676）。

---

## 6. 新旧事实冲突处理 / 历史 vs 当前状态

### 6.1 失效字段在哪设置（源码确认，全部在代码里，非文档声明）

| 位置 | 逻辑 |
|---|---|
| `edges.py:236-253` | 字段定义与语义注释 |
| `edge_operations.py:762-792` `_apply_temporal_invalidation` | ① resolved_edge 自带 invalid_at 且未 expired → `expired_at = now`（本身已成历史）；② 候选（旧边）里存在 `valid_at > resolved_edge.valid_at` 的边 → resolved_edge 的 `invalid_at = 候选.valid_at`、`expired_at = now`（被更晚开始的事实压过） |
| `edge_operations.py:795-830` `resolve_edge_contradictions` | 对候选逐一判：若候选在 resolved_edge 开始前已失效（`edge.invalid_at <= resolved_edge.valid_at`）则不处理；若候选开始得更早（`edge.valid_at < resolved_edge.valid_at`）→ 候选的 `invalid_at = resolved_edge.valid_at`、`expired_at = expired_at or utc_now()`，加入 invalidated_edges |
| `edge_operations.py:826-828` | 上述两分支共同点：被推翻边标 invalid_at 为**新边 valid_at**（开始时刻），即"时间上无缝衔接" |
| `extract_edges.py:322-366` (`extract_edges`) | 抽取阶段 LLM 直接给的 valid_at/invalid_at 字符串被解析为 datetime，转 UTC |
| `temporal_edge_utils.py:39-71` `normalize_future_temporal_bounds` | **将来时正则**（`_FUTURE_ASSERTION_RE`：will/plans to/intends to/promises to/scheduled to/…）：将来时事实的 valid_at 强置为 reference_time；含软性 deadline 的无效化被清空（`invalid_at=None`），仅"持续到某时"（until/expires/ends/no longer…）才保留未来 invalid_at |

### 6.2 检索时如何只看当前状态（源码确认：**显式过滤字段，非默认行为**）

- 检索**不会自动**排除 expired 边——`edge_similarity_search` / `edge_bfs_search` 等查询没有 `WHERE e.expired_at IS NULL` 默认条件（`search_utils.py:311-427`、`398-499`）。是否过滤完全由调用方通过 `SearchFilters` 指定。
- `SearchFilters`（`search_filters.py:55-79`）：`valid_at` / `invalid_at` / `created_at` / `expired_at` 各自是 `list[list[DateFilter]]`（外层 OR、内层 AND），比较算子含 `IS NULL / IS NOT NULL`（`search_filters.py:27-35`）；`cypher_to_opensearch_operator` 只映射 4 个比较算子（Neptune 用）。
- 过滤在 Cypher 中展开：`edge_search_filter_query_constructor`（`search_filters.py:122-280`）逐个字段拼接 `e.valid_at >= $valid_at_0` 等。
- 因此"只看当前状态"的标准用法是调用方传 `expired_at=[[DateFilter(comparison_operator=is_null)]]`。这是 **源码确认的事实**：默认检索包含历史与当前全部边；**技术推断**：这可能是刻意的（让调用方选择"当时为真"的任意时点查询），但默认不筛历史事实意味着基础 `graphiti.search` 会把已失效事实一并返回，需业务层处理。
- `edges.py:236-253` 明确区分 `expired_at`（系统何时标失效）与 `invalid_at`（事实何时停止为真），因此"当时为真"查询应过滤 `invalid_at IS NULL OR invalid_at > t`，而"当前有效"查询应过滤 `expired_at IS NULL`。

### 6.3 并发摄取下的冲突（源码确认）

`ingestion/ingestion/change_set.py`：ChangeSet 记录 `operations`（`AddEpisodesToEdge` / `EndEdge` / `SetEdgeAttributes` / `PatchNode`，`change_set.py:30-74`）；`EndEdge` 带 `only_if_open` 标志与 `expired_at`（`change_set.py:38-45`）；`apply_edge_operation`（`change_set.py:293-326`）幂等应用；`_diff_edge_state`（`change_set.py:243-271`）对比分析前后状态生成操作；Commit 阶段用 `snapshot_seq` 判定候选分析是否过期并修复（`spec/concurrent-group-ingestion.md:25-33`）。**无 is_current 字段、无版本号**——"当前状态"完全用时间字段表达。

---

## 7. 模型调用策略（一次 add_episode 几次 LLM？）

（源码确认，基于默认串行路径 `add_episode`；不含并发模式额外修复调用）

| 步骤 | 提示词（`prompts/names.py:31-57`） | 响应模型 | model_size | 说明 |
|---|---|---|---|---|
| ① 实体抽取 | `extract_nodes.extract_message/json/text` | `ExtractedEntities` | medium | 1 次（非 bulk 路径不默认用 combined） |
| ② identity 属性预抽取（可选） | `extract_nodes.extract_attributes` | 用户 entity_type | small | 仅当配置 `identity_properties` 且存在 identity 节点 |
| ③ 节点去重（仅当有未决节点） | `dedupe_nodes.nodes` | `NodeResolutions` | medium | 一次调用处理所有未决节点 |
| ④ 边抽取 | `extract_edges.edge` | `ExtractedEdges`（含 valid_at/invalid_at） | medium | 1 次 |
| ⑤ 边判重 | `dedupe_edges.resolve_edge` | `EdgeDuplicate` | small | 每条边一次（fast-path 逐字相同则跳过） |
| ⑥ 边时间戳（可选） | `extract_edges.extract_timestamps` | `EdgeTimestamps` | small | 仅当边没有 valid_at/invalid_at 且 `_extract_edge_timestamps` 调用（`edge_operations.py:833-879`） |
| ⑦ 属性抽取 | `extract_nodes.extract_attributes` | 用户 entity_type | small | 每个有 schema 的节点一次 |
| ⑧ 摘要（批量） | `extract_nodes.extract_summaries_batch` | `SummarizedEntities` | small | 每 30 个节点一批（`MAX_NODES=30`，`node_operations.py:70`）；短摘要直接拼边 fact 跳 LLM |

结论（**源码确认的事实**）：默认单 episode 一般 **4–6 次 LLM 调用**（实体抽取、边抽取、边判重、摘要，加上可选属性/时间戳/节点去重；多条边判重按边数）。`add_episode_bulk` 的 `use_combined_extraction=True` 把①④ 合并为**每次 episode 一次 combined 调用**（`CombinedExtraction`，`utils/maintenance/combined_extraction.py:58-175`；含 `BatchEdgeTimestamps` 批量时间戳，`TIMESTAMP_BATCH_SIZE=20`）。

**Embedding 调用**：节点名向量 + 每条边 fact 向量（`create_entity_node_embeddings` / `create_entity_edge_embeddings`，`nodes.py:1214-1223`、`edges.py:1018-1026`），默认模型 `text-embedding-3-small`、维度 `EMBEDDING_DIM=1024` 截断（`embedder/openai.py:24-60`）。**未发现 zep-alpha 或其他 Zep 专有模型**——LLM 与 embedding 全部走调用方提供的提供方客户端，默认 OpenAI（`llm_client/openai_base_client.py:35-36` 默认 `gpt-6-luna` / small 也是 `gpt-6-luna`）。

### LLM 客户端细节（源码确认）

- OpenAI 结构化输出：`client.responses.parse(text_format=response_model)`；推理模型（GPT-5+）不送 temperature、送 `reasoning.effort`；`gpt-6` 送 `prompt_cache_options={mode:"explicit"}`（`llm_client/openai_client.py:79-107`、`openai_base_client.py:126-159`）。
- 非产 schema 的 JSON 输出：`response_format={"type":"json_object"}` + 把 `model_json_schema()` 追加进用户消息（`llm_client/client.py:226-232`）。
- 重试：基类 `tenacity` 装饰器 4 次指数退避，只对 RateLimit/EmptyResponse/JSONDecodeError/5xx（`client.py:61-71,119-129`）；OpenAI 具体实现里 2 次重试并在错误后把错误上下文以 user 消息追加（`openai_base_client.py:294-356`）。
- 多语言指令：系统消息追加"用原文语言返回抽取结果"（`client.py:37-55`）。
- 小模型路由：`ModelSize.small` 走 `small_model`（默认同 `gpt-6-luna`）；`LLMRuntime`（`llm_runtime.py:54-193`）支持按提示词跨提供方路由（`spec/llm-runtime.md`）。

---

## 8. 提示词与结构化输出设计

全部提示词位于 `graphiti_core/prompts/`，统一经由 `generate_prompt_response` → `llm_client.generate_response(..., response_model=...)` 调用；响应 schema 均为 Pydantic 模型（`response_model.model_json_schema()` 注入最后一条 user 消息，`client.py:226-232`；或 OpenAI responses parse 原生结构化输出）。

### 8.1 实体抽取（`prompts/extract_nodes.py`）

- Schema（`extract_nodes.py:29-43`）：`ExtractedEntity{name, entity_type_id (必须取 ENTITY TYPES 中 id), episode_indices}` → `ExtractedEntities.extracted_entities`。
- 排除清单（`extract_nodes.py:90-114`）：代词、抽象概念、裸通用名词、关系/亲属裸词（需带属主，如 "Nisha's dad"）、日期时间（"will be handled separately"）。
- 说话人抽取规则：冒号前的 actor 必抽为第一个实体（`extract_nodes.py:131-133`）。
- 最特异命名："road cycling" 而非 "cycling"、"wool coat" 而非 "coat"（`extract_nodes.py:160-166`）。
- message/json/text 三种变体各一份完整提示词（`extract_nodes.py:84-345`）。

### 8.2 边抽取（`prompts/extract_edges.py`）

- Schema（`extract_edges.py:26-57`）：`Edge{source_entity_name（必须来自 ENTITIES 列表，否则边被拒）, target_entity_name, relation_type (SCREAMING_SNAKE_CASE), fact（自然语言、保留全部细节、可独立成句）, valid_at, invalid_at, episode_indices}`。
- 时间规则（`extract_edges.py:179-194`）：
  - 现在时/持续态：`valid_at` = 所属 episode 时间戳；
  - 将来时计划/承诺：`valid_at` = episode 时间戳/REFERENCE_TIME，**不得**用未来发生日期；
  - 软性 deadline（"by March 2026"）**不得**作为 invalid_at；仅"持续到某时"（"unavailable until Dec 25" / "works at Acme until Jan 15 2027"）才用未来 invalid_at；
  - 无明确时间则两字段均为 null；仅日期默认 00:00:00；仅年份默认 1 月 1 日。
- 反冗余规则（`extract_edges.py:170-172`）：同特异性重复不抽；后 episode 补充具体细节（品牌/数量）则抽更详细的版本为新事实。
- 严格类型：`strict_edge_types` 时只能用 FACT_TYPES 里的 relation_type，否则跳过（`extract_edges.py:98-108`）。

### 8.3 边判重/矛盾提示词（`prompts/dedupe_edges.py`）

- Schema `EdgeDuplicate{duplicate_facts: list[int], contradicted_facts: list[int]}`（`dedupe_edges.py:25-33`），idx 跨两列表连续编号。
- 硬性约束（`dedupe_edges.py:54-64`）：duplicate_facts 只允许 EXISTING FACTS 范围；contradicted_facts 两列表均可。
- 反误判规则（`dedupe_edges.py:85-97`）：**不**因"recency / episode dates / 会议日期 / 周报章节标题"推断矛盾；角色/ownership/assignment 事实不被"在该项目上的工作进度"事实推翻；同一断言被显式改写（如职位变更）才可既重复又矛盾。

### 8.4 节点判重提示词（`prompts/dedupe_nodes.py`）

- `NodeDuplicate{id, name, duplicate_candidate_id}`（-1 = 无重复），`NodeResolutions.entity_resolutions`（`dedupe_nodes.py:26-39`）。
- 语义等价基准（`dedupe_nodes.py:84-94`）：只看是否指同一现实对象；名称相似但实例不同（"Java" 语言 vs 爪哇岛）不算；缩写（NYC vs New York City）算。

### 8.5 合并提取提示词（`prompts/extract_nodes_and_edges.py`）

- `CombinedExtraction{extracted_entities, edges}`（`extract_nodes_and_edges.py:26-74`），`CombinedFact` 无 valid_at/invalid_at 字段——时间戳走批量补充调用（`BatchEdgeTimestamps`）。
- 系统提示："You build the long-term memory of an AI agent…The original conversation will not be available later: only your entities and facts will remain, so each fact must stand alone."（`extract_nodes_and_edges.py:123`）。

### 8.6 摘要提示词

- 节点摘要（`prompts/summarize_nodes.py`）：成对合并与区域摘要；`MAX_SUMMARY_CHARS` 截断。
- Saga 摘要（`prompts/summarize_sagas.py:42-130`）：写事实简报（2–6 句、第三人称、保留数字/日期），禁止元语言动词（"mentioned"/"discussed"）；已有摘要时"当新消息与旧事实冲突，选更新的事实"。

### 8.7 提示词库可定制（源码确认）

`ChatPromptLibrary` / `PromptOverrides` / `LLMRuntime`（`prompts/lib.py`、`llm_client/llm_runtime.py`、`spec/configurable-prompts.md`）：可覆盖提示词文本，但**响应 schema 由 `BUILTIN_PROMPT_SPECS` 固定注册表决定、不可覆盖**（`prompts/models.py:81-92`、`spec/llm-runtime.md:17-19`）。AGENTS.md 要求：改提示词不得把评测数据拷进提示词硬编码。

---

## 9. 错误处理及异常恢复

（源码确认）

| 机制 | 位置 | 实现 |
|---|---|---|
| LLM 重试 | `llm_client/client.py:61-71,119-129` | tenacity：最多 4 次，随机指数退避 5–120s，仅重试 RateLimitError / EmptyResponseError / JSONDecodeError / 5xx |
| OpenAI 应用错误重试 | `openai_base_client.py:299-353` | 最多 2 次；把异常描述以 user 消息追加让模型自纠；RateLimit/Refusal 不重试 |
| 结构化输出长度 | `openai_client.py:238-239` | `LengthFinishReasonError` → 明确报错 |
| LLM 返回越界 id | `edge_operations.py:994-1026`、`node_operations.py:791-836` | 防御性过滤：重复/矛盾的 idx 越界则告警并忽略 |
| 并发摄取失败 | `ingestion/` | 单元租约+心跳（`UnitLease`，scheduler.py:157 起）；`StaleCommitError`/`UnitExpiredError`（`errors.py:106-135`）；ChangeSet 幂等 apply；`max_apply_attempts=5`（`ingestion/config.py:72`）；修复阶段只处理分析未见的候选（`spec/concurrent-group-ingestion.md:27-29`） |
| 写超时 | `bulk_utils.py:178-199` `execute_write_with_timeout` | Neo4j 用 `unit_of_work(timeout=...)` 事务超时；其他后端 `asyncio.wait_for` 取消 |
| 删除回滚 | `graphiti.py:2770-2776` `rebuild_node_summary` | 摘要重建失败时恢复旧摘要 |
| 索引并发建 | `neo4j_driver.py:200-213` | `EquivalentSchemaRuleAlreadyExists` 忽略（IF NOT EXISTS 竞态） |
| 自定义钩子 | `ingestion/config.py:25-28` | `before_commit_write` / `before_enrichment_write` 可拒绝 ChangeSet（`ChangeSetRejected`，errors.py:138-143） |

---

## 10. 检索管线细节（查询 → 实体 → 关系 → 上下文）

### 10.1 高层入口（源码确认）

- `Graphiti.search`（`graphiti.py:2315-2375`）：默认 `EDGE_HYBRID_SEARCH_RRF`（无中心节点）或 `EDGE_HYBRID_SEARCH_NODE_DISTANCE`（有中心节点），返回 `list[EntityEdge]`。
- `Graphiti.search_`（`graphiti.py:2391-2420`）：可指定任意 `SearchConfig`，返回 `SearchResults`（edges+nodes+episodes+communities 及各自分数）。

### 10.2 SearchConfig 策略（`search/search_config_recipes.py`）

| 常量 | 组合 |
|---|---|
| `COMBINED_HYBRID_SEARCH_RRF` | edges/nodes/communities = bm25+cosine → RRF；episodes = bm25 → RRF |
| `COMBINED_HYBRID_SEARCH_MMR` | 同上但 reranker=mmr（lambda=1） |
| `COMBINED_HYBRID_SEARCH_CROSS_ENCODER`（`search_` 默认） | bm25+cosine+**bfs** → cross_encoder 重排 |
| `EDGE_HYBRID_SEARCH_RRF` | 只用边 |
| `EDGE_HYBRID_SEARCH_EPISODE_MENTIONS` | 边按被 mention 到 episode 数排序（`edge_operations` 中用于去重候选） |

### 10.3 检索 pipeline（`search/search.py:98-256`）

1. 空查询短路；需向量时先 `embedder.create(query.replace('\n',' '))`（`search.py:138-151`，可传 `query_vector` 复用）。
2. `semaphore_gather` 并发跑 edge/node/episode/community 四个 scope（`search.py:169-231`）。
3. 每个 scope 内并发执行配置的检索方法（bm25 fulltext、cosine similarity、bfs），候选量 `2*limit`。
4. 重排：`rrf`（`search_utils.py:1551-1566`，reciprocal rank fusion）、`mmr`（`maximal_marginal_relevance`，`search_utils.py:1670-1708`，需先按 uuid 批量取向量）、`cross_encoder`（OpenAI/Gemini/BGE reranker，`cross_encoder/`）、`node_distance`、`episode_mentions`。
5. 返回截断 `limit`。

### 10.4 "当前状态 vs 历史状态"检索的具体手段（源码确认）

- 时间维度过滤只经 `SearchFilters`（§6.2），范畴含 valid_at/invalid_at/created_at/expired_at。
- `retrieve_episodes(reference_time)` 只取 `valid_at <= reference_time`（`graph_data_operations.py:138-156`）——提取上下文时天然"不向后看"。
- 语义维度：节点按 name 向量、边按 fact 向量；多跳维度：BFS（§4.3）/node_distance；关键词维度：BM25。

---

## 11. 测试体系与公开评测结果

### 11.1 测试体系（源码确认）

- 命令（Makefile / AGENTS.md）：`make test` = `DISABLE_FALKORDB=1 DISABLE_NEPTUNE=1 uv run pytest -m "not integration"`（注意**不设 DISABLE_NEO4J**，graph_driver fixture 默认按 Neo4j 参数化，无 Neo4j 时连接重试会挂起；需 `NEO4J_PASSWORD=testpass make test`）。
- CI（`.github/workflows/unit_tests.yml`）：三个 job——
  - `unit-tests`：`DISABLE_NEO4J=1 DISABLE_FALKORDB=1 DISABLE_NEPTUNE=1` + `--ignore` 列表（含 tests/driver/、tests/evals/ 等），**无数据库的绿灯门禁**；
  - `database-integration-tests`：起 Neo4j 5.26 + FalkorDB 容器，跑 `test_graphiti_mock.py / test_node_int.py / test_edge_int.py / test_bge_reranker_client_int.py / test_falkordb_driver.py`（用 mock LLM + 真实 DB，无需 API key）；
  - `relate-driver-tests`：Python 3.11 跑嵌入式 Relate。
- 集成测试命名 `_int` 后缀 + `@pytest.mark.integration`（AGENTS.md）。Neo4j 连接参数默认 `bolt://localhost:7687` / neo4j / test（`tests/helpers_test.py:70-72`）。
- `server/` 与 `mcp_server/` 测试是 live end-to-end（标记 integration），`OPENAI_API_KEY` 未设时自跳过（exit 5，AGENTS.md "Cursor Cloud" 节）。
- `tests/test_add_triplet.py` 有已知既有失败（mock embedder 缺 `create_batch`，zip(strict=True) 抛异常；CI 不跑此文件，AGENTS.md 注明与环境无关的 11 个失败）。
- mcp_server 自带独立测试套件（`mcp_server/tests/`，含 stress、transport、group routing 等）。

### 11.2 公开评测（只写真实存在的，代码中的）

- `tests/evals/eval_e2e_graph_building.py`：**图构建评测**——
  - 数据：LongMemEval（`tests/evals/data/longmemeval_data/README.md` 注明数据集为开源 HuggingFace `xiaowu0162/longmemeval` 的 `longmemeval_oracle` 变体，非 Zep 自建）；
  - 方法：`build_baseline_graph` 用 `gpt-6-luna` 建基线 → `eval_graph` 用候选配置建图 → 逐 episode 用 LLM（`prompts.eval.eval_add_episode_results`）对比基线与候选的抽取结果，判定 `candidate_is_worse`，得分 = 每个用户非更差比例的平均（`eval_e2e_graph_building.py:150-180`）。
  - **仓库内无任何分数/百分比结果文件**（未见 baseline/candidate 结果 json 提交）。评测是开发者本地跑的可复现框架，不是已发布成绩。
- **未在源码中发现**任何检索质量评测（召回/准确性数字）、任何性能基准数字、任何官方 Zep 评测数据文件（如 graphiti 论文中的一致率）。README/文档中的"sub-200ms""sub-second latency"等为官方文档声明（README.md:107,153），无仓库内基准佐证，须按文档声明处理而非源码事实。

---

## 12. 实际技术优势与局限

### 12.1 源码确认的事实（Fact）

1. bi-temporal 数据模型落地：Edge 五时间字段（§3.4），未来时语义收敛（§6.1），被推翻事实保留为历史边（`resolve_edge_contradictions` 只写 invalid_at/expired_at，不删除）。
2. 纯增量摄取：`add_episode` 只写本次 episode 的节点/边，无全图重算（`_process_episode_data` / `add_nodes_and_edges_bulk`）。
3. 混合检索四个 scope + 三种原语（BM25 / 向量 / BFS） + 五种重排（RRF / MMR / cross-encoder / node-distance / episode-mentions），全部可配置（`search_config_recipes.py`）。
4. 可插拔后端：Neo4j / FalkorDB / Neptune(+OpenSearch) / Relate，统一 Operations ABC（`spec/driver-operations-redesign.md`）。
5. LLM 输出全程结构化 schema（Pydantic） + 防幻觉护栏提示词（"NEVER hallucinate dates"、属性抽取前置段 `client.py:169-205`）；多语言抽取指令。
6. 并发摄取 opt-in：乐观并发 + 租约 + 幂等 ChangeSet（`ingestion/` + `spec/concurrent-group-ingestion.md`，已实现，默认关闭——spec 状态为 "Implemented as an opt-in mode"）。
7. 摄取上下文窗口：`EPISODE_WINDOW_LEN=3`（默认前文 3 条；`add_episode` 用 10 条 `RELEVANT_SCHEMA_LIMIT`），saga 摘要逐批 20 条 / 100k 字符 / 128KiB prompt 预算（`graphiti.py:146-151`）。

### 12.2 官方文档声明（Claim，未经仓库内验证）

- README.md:107,153：Zep 托管版 "sub-200ms"、"typically sub-second" 查询延迟（针对 Zep 的 Konig 服务，非本仓库实现；README.md:105 明确 Zep 用自研 Konig 图库）。
- README.md:135-136："Scalability: parallel processing, pluggable graph backends, suitable for enterprise workloads"。
- README.md:151-152：相对 GraphRAG 的时态/矛盾处理对比（营销性对比）。
- 论文 arXiv:2501.13956 描述的架构为本仓库的上一代/云端形态（README 仅链接，未内嵌评测）。

### 12.3 技术推断（Inference，需验证）

1. **向量检索扩展性**：`vector.similarity.cosine()` 表达式 + `min_score` 过滤意味着候选集=全 group 边扫描的开销随图规模线性增长；索引只有 `edge_name_and_fact` fulltext（BM25），没有独立 kNN/ANN 索引（Neo4j vector index 未配置）。小图可用，大图上相似度召回可能是瓶颈——需基准验证。
2. **默认搜索含历史事实**：`graphiti.search` 不过滤 expired_at/invalid_at，应用层必须显式加 `SearchFilters` 才能"只看当前"；对"私人聊天助手"这种以当前状态为主的场景，默认行为可能返回过时记忆。
3. **LLM 成本**：单 episode 常态 4–6 次 LLM 调用 + 每节点/每边各一次 embedding；私家部署需重点看 token 账（bulk/combined 路径可降低次数）。
4. **并发摄取依赖状态存储**：默认 `InMemoryIngestionStateStore` 是单进程内存；多进程/崩溃安全需 `SQLiteIngestionStateStore`（`ingestion/config.py:88-93` 与 spec §2）。
5. **摘要/属性由 LLM 刷新**：节点 summary 每次摄取重算（短摘要直接拼边 fact，长摘要走批量 LLM）；瓶颈在 LLM 而非图库。

### 12.4 局限（源码可证）

- FalkorDB/Neptune 无真实事务（`spec/driver-operations-redesign.md:133-139` + conftest/spec 证据表）。
- FalkorDB 后端并发查询会掉连接（AGENTS.md "Backend gotcha"：Graphiti.search 内 gather 并发查询时 "Connection closed by server"，建议本地混合检索用 Neo4j）。
- LLM 强依赖：README.md:170 明确"works best with LLM services that support Structured Output (OpenAI, Anthropic, Gemini)，小模型可能导致 schema 校验失败"。
- `add_triplet` 测试当前有既有失败（AGENTS.md），反映 mock 覆盖不完整而非核心缺陷。

---

## 13. 部署方式与依赖

### 13.1 部署形态（源码确认）

- **core 库**：`pip install graphiti-core`，自带 Neo4j 驱动必装。
- **REST 服务**（`server/`）：FastAPI，路由见 `server/graph_service/main.py:20-24`。端点（`routers/ingest.py`、`routers/retrieve.py`）：
  - `POST /messages`（异步队列 202）、`POST /entity-node`、`DELETE /entity-edge/{uuid}`、`DELETE /group/{group_id}`、`DELETE /episode/{uuid}`、`POST /clear`；
  - `POST /search`（facts）、`GET /entity-edge/{uuid}`、`GET /episodes/{group_id}?last_n=`、`POST /get-memory`。
  - 后端选择：环境 `db_backend`（neo4j | falkordb），`client` 按请求创建（`zep_graphiti.py:106-118`），启动时建索引（`main.py:11-15`）。
- **MCP 服务**（`mcp_server/`）：MCP 工具集（`src/graphiti_mcp_server.py`）——`add_memory`（异步队列，同 group 串行，`queue_service.py:12-120`）、`search_nodes`、`search_memory_facts`（支持 edge type + valid_at/invalid_at 区间过滤，`type_config.py:163-193`）、`add_triplet`、`summarize_saga`、`build_communities`、`get_episode_entities`、`get_entity_edge`、`get_episodes`、`delete_episode`（级联）、`delete_entity_edge`、`clear_graph`、`get_status`。传输：stdio / SSE / streamable HTTP（`/mcp/`，`run_mcp_server` 1334-1373）。预置实体类型（Requirement/Preference/Procedure/…，`models/entity_types.py:211-222`）与边类型（`models/edge_types.py`）。
- **Docker**：根 `Dockerfile` + `docker-compose.yml`（neo4j:5.26.2 服务 + graph 服务 + falkordb profile）；MCP `mcp_server/docker/` 各 compose（neo4j / falkordb / combined）；测试 `docker-compose.test.yml`。

### 13.2 Neo4j 依赖

- `neo4j>=5.26.0`（pyproject.toml:15）；README.md:165 要求 Neo4j 5.26+；默认库名 `neo4j`；写路径需要合法密码认证；启动后台建索引任务（`neo4j_driver.py:92-99`）。
- BOLT：`neo4j_driver.py` 经 `AsyncGraphDatabase.driver(uri=...)`（bolt://默认），`execute_query` 走 `client.execute_query(parameters_=params, database_=database)`（`neo4j_driver.py:160-180`）。

### 13.3 许可证及代码复用条件（Apache-2.0）

- 根 `LICENSE` = Apache License 2.0；各源文件头均为 "Copyright 2024, Zep Software, Inc. Licensed under the Apache License, Version 2.0"。
- 复用条件：保留版权声明与许可证副本；贡献者需签 CLA（`Zep-CLA.md`、`.github/workflows/cla.yml`；本 commit 信息即 CLA 签署记录）。
- README.md:79-119 明确 Graphiti 本体是自托管框架（bring-your-own LLM/embedder/图库），Zep 云端（Konig）是独立商业产品——复用代码不等于获得 Zep 托管能力。

---

## 14. 对 Hino（私人 AI 聊天助手）长期记忆系统的参考价值

### 14.1 可以借鉴的设计（源码确认的事实）

1. **双时间模型直接可用**：`Edge.valid_at/invalid_at/expired_at/reference_time` 已是"事实何时为真/何时被系统撤销"的成熟建模；对聊天记忆（用户换了工作、改了偏好）天然匹配，且历史可查。
2. **失效不删除**：`resolve_edge_contradictions`（`edge_operations.py:795-830`）用 `invalid_at = 新事实.valid_at` 无缝衔接时间线——比"覆盖旧记录"更适合对话历史一致性。
3. **三级实体去重**（identity → 确定性相似度 → LLM兜底）控制成本：大部分重复在规则层解决，LLM 只处理歧义项。
4. **检索管线可裁剪**：`SearchConfig` 可只取边 scope + RRF；`_pair_search_filter` 按端点预筛的思路对"同一对实体多条事实"场景有效。
5. **摄取前文窗口**（last_n 窗口 + 显式 previous_episode_uuids）避免全文重看。
6. **ConcurrentIngestion + SQLite 状态存储**：为本地多会话并发写入提供乐观并发骨架（租约、幂等 ChangeSet），不依赖图库事务。

### 14.2 需要注意/建议改进（技术推断，注明依据）

1. **默认检索含历史事实**（§6.2 源码事实）：Hino 若以"用户当前状态"优先，应在查询层统一注入 `expired_at IS NULL` 过滤，或封装一个"当前事实搜索"API。
2. **嵌入与索引规模**（§12.1.4/12.3.1）：若记忆规模达数十万边，Neo4j 表达式余弦扫描 + 四路 fulltext 可能成为瓶颈；Hino 可评估为边建 Neo4j vector index，或用 SQLite/FTS5 + 独立向量库换后端（驱动抽象允许无痛替换）。
3. **LLM 调用成本**：常态 4–6 次/条消息 + 图库操作；本地小模型若结构化输出不稳需降级策略（README.md:170 明确小模型风险）；建议默认 `use_combined_extraction=True` 减少调用数。
4. **单进程/本地部署**：默认状态存储是内存态（`ingestion/config.py:88-93`），Hino 若多进程需 `SQLiteIngestionStateStore`；FalkorDB 并发查询掉连接问题（AGENTS.md）在本地轮询/混合检索下会踩坑，优先 Neo4j。
5. **身份消解依赖 embedding 模型**：`NODE_DEDUP_COSINE_MIN_SCORE=0.6`、Jaccard 0.9、熵阈值 1.5 等超参对中文姓名/昵称效果需实测调参（源码为英文 NLP tuned）。
6. **摘要语言**：saga/节点摘要提示词为英文助记体系，Hino 中文对话需注入中文指令（`get_extraction_language_instruction` 已支持按 group 定制，`client.py:37-55`）。
7. **评估方法可移植**：`tests/evals/eval_e2e_graph_building.py` 的"基线 vs 候选 + LLM 裁判"框架可直接复用到 Hino 的记忆构建评测（仓库内无现成成绩，需自建数据集）。

### 14.3 结论

Graphiti 提供了一条"对话流 → 时态知识图 → 混合检索 → 增量演化"的完整、可审计（每边带 episode 溯源）的参考实现；Hino 可作为**设计蓝图 + 可选依赖**（Apache-2.0 允许自由改造与闭源集成，仅需保留版权声明），落地时重点做三件事：默认"当前事实"语义、中文抽出质量调优、向量/召回规模评估。若 Hino 想更轻量，可只取其数据模型与失效算法（§3.4、§6）而非整套图库栈。

---

## 附录 A：关键文件:行号速查

| 主题 | 位置（Commit 2a4f079c） |
|---|---|
| Graphiti 客户端 | `graphiti_core/graphiti.py:239-2781`（`add_episode` 1630-1950 等） |
| Node 模型 | `graphiti_core/nodes.py:98-242`（Node）、245-496（Episodic）、499-784（Entity）、787-964（Community）、967-1128（Saga） |
| Edge 模型 | `graphiti_core/edges.py:48-105`（Edge）、228-259（EntityEdge 时间字段）、1018-1026（批量向量） |
| 时间字段语义 | `edges.py:236-253`；提取端 `prompts/extract_edges.py:179-194`；规范化 `utils/maintenance/temporal_edge_utils.py:39-71` |
| 冲突失效 | `utils/maintenance/edge_operations.py:762-830`（`_apply_temporal_invalidation` / `resolve_edge_contradictions`） |
| 边去重管线 | `edge_operations.py:429-663`（`resolve_extracted_edges`）、928-1032（`decide_edge_against_candidates`） |
| 节点去重管线 | `utils/maintenance/node_operations.py:844-984`；`dedup_helpers.py:259-380`（identity/相似度规则） |
| 检索编排 | `search/search.py:98-256`；scopes `259-891` |
| 检索原语 | `search/search_utils.py:180-511`（bm25/向量/BFS）、1551-1708（RRF/MMR） |
| 过滤 | `search/search_filters.py:55-79, 122-280` |
| 策略配方 | `search/search_config_recipes.py:34-223` |
| 驱动 | `driver/neo4j_driver.py:61-235`；`driver/falkordb_driver.py:90-386`；`driver/driver.py:59-211` |
| 索引 | `graph_queries.py:21-110`；写查询 `models/nodes/node_db_queries.py:30-270`、`models/edges/edge_db_queries.py:19-206` |
| LLM 客户端 | `llm_client/client.py:61-310`；`openai_base_client.py:35-356`；`openai_client.py:27-140` |
| 默认模型 | `llm_client/openai_base_client.py:35-40`（gpt-6-luna）；embedder `embedder/openai.py:24-66`（text-embedding-3-small, 1024 维） |
| 提示词注册表 | `prompts/names.py:31-57`；提示词 `prompts/extract_nodes.py`、`extract_edges.py`、`dedupe_nodes.py`、`dedupe_edges.py`、`extract_nodes_and_edges.py` |
| 并发摄取 | `ingestion/config.py:31-94`、`scheduler.py:65-346`、`phases.py`、`change_set.py:88-326`、`spec/concurrent-group-ingestion.md` |
| REST | `server/graph_service/main.py:20-29`、`routers/ingest.py:51-111`、`routers/retrieve.py:17-63` |
| MCP | `mcp_server/src/graphiti_mcp_server.py:402-1189`（工具）、`services/queue_service.py:12-184`、`models/entity_types.py:211-222` |
| 评测 | `tests/evals/eval_e2e_graph_building.py:105-180`；数据来源 `tests/evals/data/longmemeval_data/README.md` |
| CI | `.github/workflows/unit_tests.yml:13-150` |
| 部署 | `docker-compose.yml:1-92`；`mcp_server/docker/*.yml` |

## 附录 B：源码事实 vs 官方声明 vs 推断 的三分清单（摘要）

- **源码确认**：数据模型与时间字段；失效算法（`edge_operations.py:762-830`）；检索管线；LLM 调用次数与提示词；默认模型与 embedder；索引定义；并发摄取实现与默认关闭；测试划分；REST/MCP 端点；Apache-2.0。
- **官方声明（仓库内文档）**：README.md:107/153 性能数字（Zep 托管服务维度）、README.md:125-152 相对 GraphRAG 对比；论文 arXiv:2501.13956 作为架构引用。
- **源码未发现**：zep-alpha 等专有模型调用；任何评测成绩（eval 为可运行框架）；任何性能基准；独立的 kNN/ANN 向量索引（相似度用表达式扫描）。
- **技术推断**：向量检索线性扫描的规模瓶颈；默认检索含历史边的产品影响；本地小模型结构化输出风险；中文超参需调优；并发模式单机建议 SQLite 状态存储。