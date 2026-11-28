# Summary — 五项目开源记忆系统源码研究总报告

> 面向 Codex 的总汇。本篇假设读者已通读五份分报告（[Honcho.md](./Honcho.md)、[Hindsight.md](./Hindsight.md)、[EverOS.md](./EverOS.md)、[Anima.md](./Anima.md)、[Graphiti.md](./Graphiti.md)），本文档提供**横向对比、可借鉴实现索引、与 Hino 的差异、待核查关键问题**，使 Codex 可以通过本文定位到需要核查的具体源码位置。
>
> 研究日期：2026-11-27。所有结论以 `research/repositories/` 下克隆源码为准（各仓库 commit 见 [MANIFEST.md](./MANIFEST.md)）。Hino 现状来自只读调研（[drafts/Hino-current-notes.md](./drafts/Hino-current-notes.md)）。

---

## 0. 总览表

| | **Honcho** | **Hindsight** | **EverOS** | **Anima** | **Graphiti** |
|---|---|---|---|---|---|
| 版本 / Commit | 3.7.0 `1747caf8` | 1.3.0 `4c1727b0` | 1.8.0 `d2b74780` | 0.4.0 `2eb74610` | 0.32.1 `2a4f079c` |
| 许可证 | **AGPL-3.0** | **MIT** | **Apache-2.0** | **Apache-2.0** | **Apache-2.0** |
| 语言/形态 | Python FastAPI 服务 | Python 引擎 + FastAPI | Python 框架 + FastAPI | **Rust** 库 + axum 服务 | Python 库 + FastAPI/MCP |
| 存储 | Postgres + pgvector（可换 lancedb/turbopuffer） | PostgreSQL（多后端抽象） | **Markdown 真相 + SQLite 状态 + LanceDB 索引** | **SQLite + sqlite-vec(FTS5/自建倒排)** | **Neo4j(默认)/FalkorDB/Neptune/Relate 图库** |
| 记忆分层 | explicit→deductive→inductive→contradiction | world→experience→**observation**（精神模型） | episode→atomic_fact→profile/case/skill（情景+画像+程序性） | tier1 raw→tier4 induced（reflect/deduce/induce） | **Episodic→Entity/Edge(时序) →Community/Saga** |
| 形成 | Deriver 每批 1 次 LLM | retain 分块+抽取+实体 | 缓冲+判界+episode 提取（在线 2 次 LLM） | 写路径 + 后台 reflect 队列 | add_episode 4-6 次 LLM |
| 召回 | Dialectic agent 工具循环 | **4 路混合（语义/BM25/图/时间）** + RRF + cross-encoder | **5 法（keyword/vector/hybrid/agentic/llm_multiround）** | 向量+BM25+稀疏 加权融合 + 时间衰减 | BM25/向量/BFS 混合 + RRF/MMR/cross-encoder |
| 整合/演化 | Dreamer（惊讶度 + deduction/induction specialists） | Consolidation + Pages（精神模型刷新） | **OME 10 策略事件引擎 + Reflection 每周合并** | 后台 processor（聚类/校准/矛盾台账） | 摄取时边失效 + 社区更新 |
| 冲突处理 | 语义去重 强化/替换 | 版本化 + invalidate 归档 | Reflection 软归档 `deprecated_by` | correction + 反例校准 + supersede | **bi-temporal 双向时间失效**（不删除） |
| 评测 | LongMemEval/BEAM/LoCoMo/OOLONG 实现 | system-evals README 实测数字 | LoCoMo 94.61% 等（文档声明） | LoCoMo 87.73% 实测文件 | 仅评测框架（无成绩） |
| 本地部署 | 重（PG+Redis） | 重（PG） | **轻（全嵌入零外部服务）** | **最轻（SQLite 单文件）** | **重（必须图库）** |

---

## 1. 横向技术对比（按维度）

### 1.1 记忆形成（如何从对话产生记忆）

| 项目 | 机制 | 实现要点 | 关键位置 |
|---|---|---|---|
| Honcho | **每批单 LLM 调用**提取 explicit 原子事实 | 消息包 `<message>` 标签带 target 标记；只从目标 peer 消息提取；cite-first source_indices | `honcho/src/deriver/deriver.py:44-413`（`process_representation_tasks_batch`），`deriver/prompts.py:46-101` |
| Hindsight | **分块 + LLM 事实抽取**（五维 what/when/where/who/why） | chunk_text 幂等分块；失败即整体回滚；auto-split 递归兜底 | `hindsight-api-slim/hindsight_api/engine/retain/fact_extraction.py:851,2793`；orchestrator.py:1631 |
| EverOS | **缓冲 + LLM 判界切分，每 memcell 在线 2 次调用**（语言 + episode） | batch/step 双策略；65536 token/500 msg 上限先硬切；语言 1 次 + episode 叙事 1 次；其余后台补做 | `everos/src/everos/memory/extract/boundary/detection.py:124`；`extract/pipeline/user_memory.py:82`；算法在 `repositories/everalgo/packages/everalgo-boundary/` 与 `everalgo-user-memory/episode/_extractor.py:30-104` |
| Anima | **直接写入 + 后台 tier 2-4 加工**（reflect→deduce→induce） | 写入即建索引；后台有界队列 1024 + LLM 并发 2；语义聚类 cos≥0.6 上限 10 | `anima/crates/anima-server/src/processor.rs:1119-1176`；`handlers.rs:1071` |
| Graphiti | **add_episode 4-6 次 LLM**（实体→边→判重→摘要） | 单次 episode 常态 4-6 次；bulk combined 1 次；每实体/边各 1 次 embedding | `graphiti/graphiti_core/graphiti.py:1630-1950`；`utils/maintenance/` 各文件 |

**关键差异**：EverOS 先"判界再提取"（先切分对话为 episode 再处理）；Honcho/Graphiti 直接"批处理提取"；Anima 写后异步多阶段加工；Hindsight 分块保证幂等。对 Hino（逐对话长期相处）：**EverOS 的判界式**最贴合"自然分段"，**Honcho 的 target 标记**保证提取只针对用户本人。

### 1.2 记忆分层与抽象（记忆的"深度"）

| 项目 | 分层 | 抽象实现 |
|---|---|---|
| Honcho | explicit（事实）→ deductive（必然推论）→ inductive（模式）→ contradiction | Dreamer 的 DeductionSpecialist（知识更新/蕴含/矛盾，删旧观察）与 InductionSpecialist（≥2 证据，置信度 2=low/3-4=med/5+=high）`honcho/src/dreamer/specialists.py:838-1115` |
| Hindsight | world facts → experience facts → **observation**（consolidation 折叠）+ Pages（精神模型） | Consolidation LLM 输出 create/update/delete 动作，折叠成 observation 行；Pages 用结构化文档 + delta 操作刷新 `hindsight-api-slim/.../engine/consolidation/consolidator.py:1824`；`engine/mental_model_refresh.py` |
| EverOS | episode（情景叙事）→ atomic_fact → **profile**（画像）/case/skill（程序性） | user.md 整文件覆写合并显式事实/隐式特质；`pending` 机制等待重复证据；OME 10 策略驱动 `everos/src/everos/memory/strategies/__init__.py:47-58` |
| Anima | tier1 raw → tier2 reflected → tier3 deduced → tier4 induced | 后台 processor 分层加工；decided 用 LLM 决策 create/update/supersede/no_change `anima/crates/anima-consolidate/src/consolidator.rs` |
| Graphiti | episodic（原始）→ entity/edge（图事实）→ community/saga（聚合） | Extract 时直接入图；边带 fact 自然语言描述 + name embedding + summary 刷新 |

**对 Hino 的意义**：Hino 现有 `Fact/Episode` 两种记忆 + `Epistemic` 五种认识论状态，缺的是"更高阶抽象"。**Honcho 的 deductive/inductive 与 Hino 的 epistemic 体系天然兼容**（inductive≈Hino 的 pattern 推测）；**EverOS 的 profile 画像**是对"长期相处理解用户"最直接的产出物。

### 1.3 检索（如何召回）

| 项目 | 检索构成 | 融合/重排 | 关键位置 |
|---|---|---|---|
| Honcho | 语义（pgvector HNSW）+ FTS/ILIKE | RRF k=60 | `honcho/src/utils/search.py:130-169,515-667` |
| Hindsight | **语义+BM25 UNION、图（实体/语义/因果边）、时间（覆盖+因果 BFS）** | RRF k=60 + CE 组合加分 `CE×recency×temporal×proof_count` | `hindsight-api-slim/hindsight_api/engine/search/`；`pg/recall.py:29,377`；`pg/link_expansion.py:114`；`search/reranking.py:181` |
| EverOS | BM25 + episode 向量 + 原子事实 MaxSim 三通道 | 两级 RRF + LR 校准；agentic（聚类域）+ llm_multiround（decider 多轮） | `everos/src/everos/memory/search/manager.py:214`；`search/hierarchy.py:55`；`search/maxsim.py:26` |
| Anima | 向量（int8 量化）+ BM25 + **稀疏向量（BGE-M3 自建倒排）** | **加权融合**（非 RRF）+ 指数时间衰减 + 多路加分 | `anima/crates/anima-core/src/search.rs:135-217`（`HybridScorer::fuse`）；`temporal.rs:7-19` |
| Graphiti | **BM25 + 向量 + BFS 多跳** | RRF / MMR / cross-encoder / node-distance / episode-mentions | `graphiti/graphiti_core/search/search_utils.py:430-511`（BFS）；`search_config_recipes.py` |

**关键差异与借鉴**：
- **Hindsight 的时间臂**（先相似度选池→时间窗覆盖选入口→因果边 BFS 传播）是五个项目中最完善的时间感知检索，对 Hino 的"以前/那段时间"类查询最值得参考。
- **EverOS 的 MaxSim 通道**（用原子事实向量召回再 max-pool 回 episode）解决了"长 episode 单向量稀释细节"的问题，工程上很巧妙。
- **Anima 的稀疏向量**（BGE-M3 词项权重自建倒排）是对"精确关键词+语义"两全的轻量方案，SQLite 可落地。
- **Graphiti 的 BFS 多跳**实现了"查询→实体→邻接事实"，是关联检索的完整范式。

### 1.4 后台整合与记忆演化

| 项目 | 引擎 | 触发 | 核心机制 | 关键位置 |
|---|---|---|---|---|
| Honcho | Dreamer | 文档阈值 50 + 空闲 60min + 最小间隔 8h | **惊讶度（几何 Cover Tree）采样** → Deduction → Induction + 工作列表 | `honcho/src/dreamer/surprisal.py:46-167`；`trees/covertree.py:77-114` |
| Hindsight | 异步任务 | retain 后自动 | consolidation（batch 50）→ observation；mental-model 刷新 | `hindsight-api-slim/.../engine/consolidation/consolidator.py:1824`；`engine/maintenance.py` |
| EverOS | **OME 事件引擎** | Immediate/Cron/Idle 触发器 | 10 策略事件驱动；at-least-once + 崩溃恢复；Reflection 每周合并 | `everos/src/everos/infra/ome/engine.py:66`；`memory/reflection/orchestrator.py:129-160` |
| Anima | 后台 processor | 有界队列 | 聚类 → LLM 抽取 → 校准 → 批量入库；Retain 降 importance | `anima/crates/anima-server/src/processor.rs:1119-1176` |
| Graphiti | 摄取时增量 | 每次 add_episode | 边失效即时处理；concurrent ingestion（opt-in 乐观并发） | `graphiti/graphiti_core/utils/maintenance/edge_operations.py:762-830` |

**借鉴**：**Honcho 的惊讶度驱动**是最有想象力的整合优先级；**EverOS 的 OME 事件引擎架构**最工程化（可热配、可恢复、幂等）；**Graphiti 的摄取时即时失效**最实时；**Anima 的校准闭环**（confidence 线性回归 + 用户纠错反例）是唯一有"自我评估"的机制。

### 1.5 冲突/过期处理（记忆如何更新）

| 项目 | 机制 | 特点 | 关键位置 |
|---|---|---|---|
| Honcho | 强化（times_derived+1）/替换（语义重复软删旧行）；Deduction 显式处理"同一事实不同值"并删旧 | session 纯度：显式事实永不跨 session 去重 | `honcho/src/crud/document.py:688-1073`（create_documents）；`specialists.py:901-905` |
| Hindsight | update（编辑/时间元数据）；invalidate 归档表；consolidation 后证据删除→observation 重排 | 文档删除级联删 observation | `hindsight-api-slim/.../engine/memory_engine.py:13190`（update）；`invalidated_memory_units` 表 |
| EverOS | **只追加**；profile 整文件覆写；Reflection 软归档 `deprecated_by`（不删除） | markdown 是真相，可人工编辑；有损合并但原件保留 | `everos/src/everos/infra/persistence/records/episode.py:76`；`memory/reflection/orchestrator.py:577` |
| Anima | **覆写 + 全量版本历史**（claim_revisions 快照）；correction 新建更正版 + 反例入校准 | 可 ROLLBACK 到任意版本；PATCH/MERGE | `anima/crates/anima-db/src/store.rs:4046-4372` |
| Graphiti | **失效不删除**：`invalid_at=新事实.valid_at` 无缝衔接 + `expired_at=now` | **bi-temporal 双向时间模型**（有效时间 vs 事务时间） | `graphiti/graphiti_core/edges.py:228-259`；`edge_operations.py:795-830` |

**对 Hino 的意义**：Hino 已有 `supersede`（valid_to 截断）与 `correction`，**Graphiti 的 bi-temporal 模型**（valid_at/invalid_at + expired_at 双维度）是其"历史状态 vs 当前状态"问题的最完整答案；**Anima 的版本快照可回滚**是隐私/误删场景的强保障；**EverOS 的软归档不删除**（文件即真相）与 Hino 的 markdown 生态有亲和力。

### 1.6 错误处理与可靠性（共性亮点）

- **Honcho**：绝不跨外部调用持有 DB session；多行写强制 ORDER BY 主键防死锁；搜索语句级时间预算（超时→504）；向量同步失败留 pending 由 Reconciler 重试。（`honcho/CLAUDE.md`；`src/utils/search.py:51-120`）
- **Hindsight**：operation_id 幂等 + checkpoint；LLM 失败分类（传输/质量/截断分层重试）；append 单调性守卫。（`hindsight-api-slim/.../engine/`）
- **EverOS**：at-least-once + 崩溃恢复重投；连续 3 次切分失败会话进 quarantine；删除栅栏防在途写回。（`everos/src/everos/infra/ome/engine.py:241`；`boundary/quarantine.py:24`）
- **Anima**：事务化五表写入；死信队列；校准模型 300s 重算。
- **Graphiti**：LLM 10 层重试（4 次指数退避）；LLM 返回越界 id 防御性过滤；Neo4j 事务超时 `unit_of_work(timeout=...)`。（`graphiti/graphiti_core/llm_client/client.py:61-129`）

---

## 2. 各项目最值得借鉴的实现（★ 推荐等级）

### ★★★★★ 强烈推荐借鉴

1. **Graphiti 的 bi-temporal 时间模型**（`graphiti/graphiti_core/edges.py:228-259`；`edge_operations.py:795-830`）
   对 Hino 的记忆更新直接解决"用户改口/换工作/改偏好"的语义。`valid_at/invalid_at`（事实何时为真）+ `expired_at`（系统何时标记失效）双维度，配合"失效不删除"原则，历史永远可查。Hino 现有 `valid_from/valid_to/supersedes_id` 已接近此模型，缺 `expired_at`（系统撤销时间）这一维。

2. **Hindsight 的 4 路检索 + 组合加分**（`hindsight-api-slim/hindsight_api/engine/search/reranking.py:181`）
   `CE × (1+α·recency) × (1+β·temporal) × (1+γ·proof_count)` 的组合加分公式，把重排器的输出、时间新鲜度、证据强度统一进一个可调分数。对 Hino 的"最近相关"与"证据充分"平衡提供了可调参数化模板。

3. **EverOS 的 Markdown-真相 + 派生索引（可重建）**（`everos/docs/how-memory-works.md:299-318`；`infra/persistence/`）
   "删索引不丢记忆"的架构哲学。对 Hino（本地优先、用户可读）意味着：**记忆内容对用户透明、可手工编辑、索引可随时重建**。这是五个项目中对"用户拥有自己的记忆"理念最彻底的一个。

### ★★★★ 高度推荐借鉴

4. **Honcho 的惊讶度驱动整合**（`honcho/src/dreamer/surprisal.py:46-167`，Cover Tree 公式 `covertree.py:105-114`）
   用"这条记忆在记忆集合中多出乎意料"来优先整合，比简单阈值/定时更聪明。实现复杂度适中（纯 numpy）。

5. **EverOS 的 MaxSim 事实通道**（`everos/src/everos/memory/search/maxsim.py:26`）
   事实比 episode 稠密约 28 倍；用事实向量 ANN 后按 parent max-pool 回 episode。解决长叙事单向量稀释细节的经典技巧。

6. **Honcho 的 cite-first + 来源审计**（`honcho/src/utils/representation.py:95-106`；`utils/evidence.py:109-170`）
   每条结论先承诺证据（source_indices），召回时 EvidenceAccumulator 被动收集 agent 真实读取的行。回答可审计，且不增加模型调用。

7. **Anima 的本地嵌入+稀疏向量双通道**（`anima/crates/anima-db/src/quantize.rs:7-21`；`vector.rs:216-223`；`sparse.rs:61-109`）
   本地 ONNX 跑 BGE-M3，int8 量化向量（省 4 倍空间）+ 自建稀疏倒排（精确关键词）。全部 SQLite 内完成，是 Hino（本地 Rust+SQLite）最可直接移植的检索技术路径。

### ★★★ 特定场景借鉴

8. **EverOS 的 OME 事件引擎**（`everos/src/everos/infra/ome/engine.py:66`）
   若 Hino 要引入后台记忆加工，这是架构模板（策略注册、事件触发、崩溃恢复、at-least-once）。

9. **Graphiti 的三级实体去重**（`graphiti/graphiti_core/utils/maintenance/node_operations.py:844-984`；`dedup_helpers.py:259-380`）
   identity 精确 → 确定性相似度（MinHash+Jaccard）→ LLM 兜底。大部分去重在规则层解决，LLM 只处理歧义。

10. **Hindsight 的时间臂检索**（`hindsight-api-slim/hindsight_api/engine/memories/pg/recall.py:377`，覆盖选点 + 因果 BFS）

11. **EverOS 的 Reflection 闭环**（`everos/src/everos/memory/reflection/orchestrator.py:129-160`：Select→Merge→Re-extract→Deprecate，fact 未成功则不归档）

12. **Anima 的校准闭环**（`anima/crates/anima-db/src/store.rs:3510-3544`：confidence 线性回归 + 纠错反例）

---

## 3. 重要源码位置索引（Codex 核查用）

> 以下路径均相对 `research/repositories/<repo>/`。

### Honcho（commit 1747caf8）
| 主题 | 位置 |
|---|---|
| Deriver 批处理 | `honcho/src/deriver/deriver.py:44-413` |
| Deriver 提示词 | `honcho/src/deriver/prompts.py:46-101` |
| 双层去重（精确+语义） | `honcho/src/crud/document.py:688-1073`；`_dedup_key:639-660` |
| Document/Collection 模型 | `honcho/src/models.py:747-822`（Collection）、`830-1081`（Document） |
| Dream 编排 | `honcho/src/dreamer/orchestrator.py:127-424` |
| Dream 调度阈值 | `honcho/src/dreamer/dream_scheduler.py:335-497` |
| 惊讶度采样 | `honcho/src/dreamer/surprisal.py:46-167` |
| Cover Tree 公式 | `honcho/src/dreamer/trees/covertree.py:77-114` |
| Deduction/Induction 提示词 | `honcho/src/dreamer/specialists.py:838-1134` |
| Dialectic 系统提示词 | `honcho/src/dialectic/prompts.py:119-414` |
| Dialectic agent 核心 | `honcho/src/dialectic/core.py:81-200` |
| 消息混合检索 RRF | `honcho/src/utils/search.py:130-169,515-667` |
| 工作表示三路召回 | `honcho/src/crud/representation.py:336-430` |
| 证据审计 | `honcho/src/utils/evidence.py:109-170` |
| 结构化输出修复 | `honcho/src/llm/structured_output.py:46-112` |
| 配置默认值 | `honcho/src/config.py:880,1011-1039,1294-1337,1488-1542` |
| 评测基准 | `honcho/tests/bench/`（LongMemEval/BEAM/LoCoMo/OOLONG） |

### Hindsight（commit 4c1727b0）
| 主题 | 位置 |
|---|---|
| Retain 编排 | `hindsight-api-slim/hindsight_api/engine/retain/orchestrator.py:1631`；memory_engine.py:7220 |
| 分块 | `.../retain/fact_extraction.py:851` |
| 事实抽取 | `.../retain/fact_extraction.py:2793` |
| 实体消歧打分 | `.../memories/pg/entity_resolver.py:453`（score=0.5名+0.3共现+0.2时间；阈值 0.6） |
| 4 路检索 | `.../engine/search/retrieval.py:129`；`memories/pg/recall.py:29,377` |
| 图扩展 | `.../memories/pg/link_expansion.py:114` |
| 时间臂 BFS | `.../memories/pg/recall.py:330-377` |
| RRF | `.../engine/search/fusion.py:29` |
| 组合加分 | `.../engine/search/reranking.py:181` |
| Consolidation | `.../engine/consolidation/consolidator.py:1824,3957` |
| Pages 精神模型 | `.../engine/memory_engine.py:18848`；mental_model_refresh.py |
| Reflect agent | `.../engine/reflect/agent.py:517` |
| Schema | `.../alembic/versions/5a366d414dce_initial_schema.py:184-499` |
| 评测 | `hindsight-system-evals/`（judge.py:123；README 数字） |

### EverOS（commit d2b74780；算法在 everalgo repo 96e02762）
| 主题 | 位置 |
|---|---|
| 边界检测编排 | `everos/src/everos/memory/extract/boundary/detection.py:124`（batch/step 策略） |
| 边界算法（everalgo） | `everalgo/packages/everalgo-boundary/src/everalgo/boundary/_detector.py:68-150` |
| episode 提取（everalgo） | `everalgo/packages/everalgo-user-memory/src/everalgo/user_memory/episode/_extractor.py:30-104` |
| 摄入规范化 | `everos/src/everos/memory/extract/ingest/service.py:49` |
| 消息确定性 ID | `everos/src/everos/memory/extract/ingest/id_gen.py:36` |
| 聚类算法（everalgo） | `everalgo/packages/everalgo-clustering/src/everalgo/clustering/algorithm.py:35-121`（几何/LLM 双策略） |
| OME 引擎 | `everos/src/everos/infra/ome/engine.py:66,241`（崩溃恢复） |
| 10 策略注册 | `everos/src/everos/memory/strategies/__init__.py:47-58` |
| Reflection 编排 | `everos/src/everos/memory/reflection/orchestrator.py:129-160,577` |
| 软归档字段 | `everos/src/everos/infra/persistence/records/episode.py:76` |
| 检索管理 | `everos/src/everos/memory/search/manager.py:214` |
| hybrid 分层融合 | `everos/src/everos/memory/search/hierarchy.py:55` |
| MaxSim 通道 | `everos/src/everos/memory/search/maxsim.py:26` |
| decider 提示词 | `everos/src/everos/memory/search/llm_multiround.py:120,141` |
| 存储三件套 | `everos/docs/how-memory-works.md:299-318`；`infra/persistence/factories.py` |
| IVF_RQ 索引 | `everos/src/everos/infra/persistence/lancedb/_base/indexes.py:15-41` |
| 公开评测（文档声明） | `everos/benchmarks/README.md:14-17`（LoCoMo 94.61% 等） |

### Anima（commit 2eb74610）
| 主题 | 位置 |
|---|---|
| 混合打分（非 RRF） | `anima/crates/anima-core/src/search.rs:135-217` |
| 时间衰减 | `anima/crates/anima-core/src/temporal.rs:7-19` |
| int8 量化 | `anima/crates/anima-db/src/quantize.rs:7-21` |
| 向量表/检索 | `anima/crates/anima-db/src/vector.rs:33-38,216-223` |
| 稀疏倒排 | `anima/crates/anima-db/src/sparse.rs:61-109`；schema.rs:445-461 |
| 版本历史 | `anima/crates/anima-db/src/store.rs:4046-4372`（snapshot/patch/rollback/merge） |
| 纠错+校准 | `anima/crates/anima-server/src/handlers.rs:2814-2982`；store.rs:3510-3544 |
| 后台 processor | `anima/crates/anima-server/src/processor.rs:1119-1176` |
| 语义聚类阈值 | 同上（cos≥0.6、上限 10） |
| LoCoMo 实测 | `anima/benchmarks/results/`（FULL-RUNS.md:12-35 等） |
| 默认模型配置 | `anima/config.default.toml`；embed model.rs:98-152（BGE-M3 本地 ONNX） |

### Graphiti（commit 2a4f079c）
| 主题 | 位置 |
|---|---|
| Node/Edge 模型 | `graphiti/graphiti_core/nodes.py:98-784`；`edges.py:228-555` |
| 时间字段语义 | `graphiti/graphiti_core/edges.py:236-253` |
| 边失效算法 | `graphiti/graphiti_core/utils/maintenance/edge_operations.py:762-830` |
| 将来时规范化 | `graphiti/graphiti_core/utils/maintenance/temporal_edge_utils.py:39-71` |
| 节点三级去重 | `graphiti/graphiti_core/utils/maintenance/node_operations.py:844-984`；`dedup_helpers.py:259-380` |
| 边判重 | `graphiti/graphiti_core/utils/maintenance/edge_operations.py:429-663,928-1032` |
| 多跳 BFS | `graphiti/graphiti_core/search/search_utils.py:430-511,1569-1621` |
| 检索策略配方 | `graphiti/graphiti_core/search/search_config_recipes.py` |
| SearchFilters | `graphiti/graphiti_core/search/search_filters.py:55-79,122-280` |
| add_episode | `graphiti/graphiti_core/graphiti.py:1630-1950` |
| 默认模型 | `graphiti/graphiti_core/llm_client/openai_base_client.py:35-40`；`embedder/openai.py:24-66` |
| 评测框架（无成绩） | `graphiti/tests/evals/eval_e2e_graph_building.py:105-180` |

---

## 4. 与 Hino 的初步差异（只读对照结论）

> Hino 现状详见 [drafts/Hino-current-notes.md](./drafts/Hino-current-notes.md)。此处给出五个项目综合视角下的初步判断（**非最终决策**）。

### 4.1 Hino 已具备的类似能力（无需从零开始）

| Hino 能力 | 对应参考项目中的等价物 | 差异评估 |
|---|---|---|
| `MemoryKind::Fact/Episode` | 所有项目都有事实/情景分层 | 等价，保留 |
| `Epistemic`（asserted/plan/uncertain/hypothetical/roleplay） | 仅 Honcho 的"等级"近似；**Anima/Graphiti 无此维度** | **Hino 独有优势，保留** |
| `MemoryStatus`（active/superseded/pending/invalid/forgotten） | EverOS `deprecated_by` / Anima superseded/deleted / Graphiti expired | Hino 的 pending（待确认）是独有且好的设计 |
| `valid_from/valid_to` + `supersedes_id` | Graphiti bi-temporal / Anima 版本历史 | Hino 缺 `expired_at`（系统撤销时间）维度 |
| 来源证据（evidence_quote + message 绑定 + support 分级） | Honcho cite-first/source_message_ids；Graphiti episodes 列表 | Hino 的 `SupportKind::Full/Partial/Context` 比参考项目更细 |
| 隐私人工确认流（Locating→AwaitingConfirmation→Applied） | Honcho 软删 / Anima 无 / Graphiti 无 | **Hino 独有优势，参考项目普遍弱于 Hino** |
| 用户指令解析（control.rs：记住/忘记/纠正） | 参考项目均无中文自然语言记忆控制 | **Hino 独有优势** |
| 后台任务队列 + 配额（memory_jobs + daily_budget） | EverOS OME / Hindsight async_operations | Hino 已有完整任务体系 |

### 4.2 参考项目更优秀、Hino 明显落后之处

| 维度 | Hino 现状 | 参考项目最优做法 | 差距等级 |
|---|---|---|---|
| **语义检索** | 无 embedding，纯 FTS5 词法 + 规则 | Anima 本地 BGE-M3（int8+稀疏）；Hindsight 4 路混合 | **最大差距**。同义/近义、跨语言召回缺失 |
| **高阶抽象** | 无（提取即最终形态） | Honcho deductive/inductive；EverOS profile 画像 | 大差距。"长期相处理解用户"需要画像/模式级抽象 |
| **多轮 agentic 召回** | 单轮规则评分 | Honcho Dialectic 工具循环；EverOS llm_multiround | 中gap。复杂查询（枚举/比较/时间线）受限 |
| **跨会话整合** | 无显式聚类/合并 | EverOS Reflection；Honcho Dreamer；Anima induce | 中gap。Hino 记忆会随会话数量膨胀且不收敛 |
| **中文检索** | FTS5 porter unicode61 无中文分词（检索是英文分词器） | EverOS jieba 中文分词 + FTS；Anima 需调 | **Hino 中文场景硬伤**（虽然 memory 检索有 instr 兜底，但 FTS5 主查询分词是英文） |

> 注：Hino 用 `instr(content, ?)` 兜底字面查询（retrieval.rs:57），对中文仍可用但**无语义、无改写**。这是与参考项目差距最大的单点。

### 4.3 哪些技术适合直接参考（低风险）

1. **Anima 的 SQLite 本地向量方案**（sqlite-vec int8 + 稀疏倒排）——与 Hino 的 Rust+SQLite 架构同构，工程移植阻力最小；Apache-2.0。
2. **Graphiti 的 bi-temporal 字段扩展**（给 Hino 的 memory_items 加 `expired_at`）——纯 schema 级改造。
3. **Honcho 的 cite-first 提示词规则**（每条结论先承诺证据）——提示词级改进，可在 Hino 的 ORGANIZE_PROMPT 上追加。
4. **HN 的强化/替换语义**（重复事实 times_derived+1，语义重复替换旧行）——Hino 已有 supersede，可补"强化计数"。

### 4.4 哪些需要重新实现

- **Honcho 的 Dreamer specialists 工具循环**——依赖 Honcho 特有的 CRUD/工具层，只能借鉴思想（惊讶度、deduction/induction 提示词）。
- **Graphiti 的图遍历检索**——需要图存储；若 Hino 不引入图库，BFS 多跳需用 SQLite 邻接表自实现。
- **Hindsight 的完整 4 路检索**——其图臂依赖 memory_links 表（时间/语义/因果边），Hino 没有这些边，需先建链接层。

### 4.5 可能引入过高复杂度的方案

- **Honcho 的多租户哈希分区 + RLS + 服务级认证三平面**——对本地单用户 Hino 无用。
- **Graphiti 的 Neo4j 依赖**——增加外部服务，违背 Hino 本地优先；除非 Hino 走向服务化。
- **Hindsight 的完整 PostgreSQL 栈**——同样外部依赖。
- **Anima 的 telemetry 默认开 + 复杂校准循环**——本地个人助手不需要。

---

## 5. 值得 Codex 进一步核查的关键问题

### 5.1 必须核查（影响架构走向）

1. **Hino 是否要引入本地向量语义检索？**
   → 核查 Anima 的端到端嵌入栈：`anima/crates/anima-embed/src/model.rs:98-152`（BGE-M3 ONNX 本地推理）、`quantize.rs:7-21`（int8）、`vector.rs:216-223` 的查询 SQL。评估 Rust 侧集成 sqlite-vec 的可行性（sqlite-vec 是 0.1.7-alpha 的成熟度风险）与模型文件体积（BGE-M3 需 HF 下载，~2GB？需实测）。

2. **Hino 是否引入"高阶抽象层"（画像/模式）？**
   → 对比两条路线：(a) Honcho Dreamer（后台 agentic specialists，heavy）；(b) EverOS profile（LLM 增量合并进 user.md，轻）。若 Hino 想"长期理解用户"，EverOS 的 profile 模型（显式事实+隐式特质+pending 等待重复证据）可能是性价比最高的起点。核查 `everalgo-user-memory/profile/_extractor.py` 与 `everos/.../strategies/extract_user_profile.py:72`。

3. **Hino 的中文 FTS 分词问题如何解决？**
   → EverOS 用 jieba 在 app 层分词（`everos/.../component/tokenizer/jieba_provider.py`），写 `*_tokens` 列，FTS 用空白分词器。验证 Hino 的 rusqlite FTS5 中文方案（jipa/自定义 ICU tokenizer）或采纳"app 层预分词"模式。

### 5.2 值得核查（影响实现质量）

4. **Graphiti bi-temporal 与 Hino `supersedes_id` 的融合**：Hino 现有 supersede 已记录"被谁替代"，缺"系统何时标记失效"与"事实区间完整历史"。评估直接加 `expired_at` 列的迁移成本（`src-tauri/src/migrations.rs` 升级体系支持 schema 快照校验）。

5. **Honcho 惊讶度算法的可移植性**：Cover Tree 的 `-log(p_branch) + dim·log(dist)` 公式（`covertree.py:105-114`）是否适合 Hino 的记忆规模（几百~几千条）——还是简单"密度稀有度"近似即可。

6. **Hindsight 组合加分公式参数**：`CE × (1+α·recency) × (1+β·temporal) × (1+γ·proof_count)`（`reranking.py:181`）的默认参数与降级路径（无 CE 时纯 RRF），是否值得为 Hino 的召回打分引入多因子。

7. **EverOS Reflection 的有损合并风险**：每周合并会丢失细节（docs/reflection.md:41-43 自述"有损、勿频繁"）。Hino 若做整合，需设计"合并但保留原件可回溯"（EverOS 用 deprecated_by 软归档实现）。

### 5.3 开放式问题（代码不足以回答）

8. **各项目在真实中文长对话场景的效果**：评测（LoCoMo/LongMemEval）几乎全英文；EverOS 的 LoCoMo 94.61% 是英文数据。对 Hino 的中文场景需要自建评测集（可用 Honcho 的 `tests/bench/` 评测框架 + 中文数据）。
9. **Anima 的 LoCoMo 87.73% 实测量级**：其失败主因是"外部世界知识缺失、LLM 过度保守不推断"（REPORT.md:107-139）——这是所有本地小模型路线的共性瓶颈，需要 Hino 权衡"本地模型 vs 网关大模型"。
10. **Hino 现有 ORGANIZE_PROMPT 的协议版本演进**：`MEMORY_PROTOCOL_VERSION=2`（executor.rs:74），参考 Honcho 的 `PromptRepresentation` 演化（normalize_explicit 兼容脏输出）——建议 Hino 为未来协议变更预留兼容层。

---

## 6. 研究覆盖范围及尚未解决的问题

### 6.1 覆盖范围

- ✅ 五个仓库全部**源码级**研读（非仅 README），所有结论标注 文件:行号 + commit。
- ✅ 每个项目覆盖任务要求的 14 个分析维度（架构/生命周期/数据结构/算法/DB/模型调用/提示词/形成-召回-更新-演化/错误处理/优劣/评测/部署/许可/对 Hino 价值）。
- ✅ Hino 现有记忆系统只读调研（`src-tauri/src/memory/` 全部 17 个文件）。
- ✅ 补充克隆 EverAlgo（EverOS 算法库），因为 EverOS 的核心算法在其外部仓库。
- ✅ 评测数字严格区分"源码实测 / README 文档声明 / 未发现"，未虚构任何数据。

### 6.2 已知局限

- **未运行任何项目**（任务要求只读源码，不做大规模模型调用）：所有性能数字均来自项目自身文档/评测文件，未经本环境复测。
- **EverAlgo 是补充克隆**：EverOS 报告验证了它对 everalgo 包的依赖与调用方式，但 everalgo 的 ~8 个包的算法细节未像主项目那样逐行穷举（聚焦于 boundary/episode/clustering 三个核心）。
- **Hindsight 仅研究了 hindsight-api-slim 与 integrations**：monorepo 的 CLI/control-plane/extensions 未深挖（与记忆核心关系不大）。
- **Anima 的 sqlite-vec 版本是 alpha**：其向量方案的生产级成熟度存疑（报告中已标注）。
- **各项目中文场景效果均为推断**：无任何项目有中文长期记忆公开评测。

### 6.3 遗留建议

1. 若 Codex 需要精确数字（如各项目在 Hino 数据上的召回率），需自建评测集运行 Honcho 的 `tests/bench/` 框架。
2. 若决定引入向量检索，先做一次"Anima 方案的 Rust 集成原型"验证 sqlite-vec 在 Hino 的 Tauri 环境下的稳定性与模型下载策略。
3. 若决定引入画像/抽象层，强烈建议先读 `everalgo-user-memory/profile/` 全套（_extractor/_merge/_stages/_pending）——这是"渐进理解用户"的参考实现。

---

*本报告由对五个开源项目的源码级研究综合而成，与各分报告（Honcho.md / Hindsight.md / EverOS.md / Anima.md / Graphiti.md）配套使用。所有源码位置均可按 MANIFEST.md 中的 commit 在 research/repositories/ 下直接核查。*