# Honcho 深度源码研究报告

> 本文档基于对 Honcho 官方 GitHub 仓库的源码级研读，用于为 Hino 长期记忆系统的架构决策提供技术依据。所有结论均标注来源文件与行号，供 Codex 直接核查。

## 仓库元数据

| 项目 | 值 |
|---|---|
| 仓库 | https://github.com/plastic-labs/honcho |
| 研究日期 | 2026-11-27 |
| 分支 | main |
| Commit Hash | `1747caf8a388a8efde8fecee9056fc5dc28c473d` |
| Commit 说明 | `Merge pull request #1625 from plastic-labs/eri/dev-3414-graph-api` |
| 提交日期 | 2026-11-25T15:23:56-05:00 |
| 版本 | pyproject.toml 第 3 行：`version = "3.7.0"` |
| 许可证 | **AGPL-3.0**（根 LICENSE 文件，GNU AFFERO GENERAL PUBLIC LICENSE Version 3） |

> **许可证要点**：AGPL-3.0 传染性强。若 Hino 直接复用 Honcho 代码并对外提供服务，需以 AGPL-3.0 开源整个衍生作品。作为"技术参考、重写实现"则不受此限，但**不得直接拷贝代码**。

---

## 1. 整体架构与模块职责

### 1.1 进程拓扑（两个协作进程 + 共享存储）

Honcho 以 **API 服务器 + 后台 worker（Deriver）** 双进程拓扑运行，共享 Postgres 与 Redis：

- **API 服务器**（`uv run fastapi dev src/main.py`）：处理 HTTP 请求、入队后台工作、立即返回；内联承载 **Dialectic** 对话型 agent。
- **Deriver worker**（`uv run python -m src.deriver`）：长驻队列消费者（uvloop），在队列上运行 **Deriver（记忆形成）**、**Summarizer（会话总结）**、**Dreamer（记忆整合/自我改进）**；进程内还托管 **Reconciler 调度器**（`src/reconciler/`），周期性地为 `sync_state='pending'` 的 MessageEmbedding 消息补充向量并清理过期队列项。

以上事实来源于 Honcho 源码 `CLAUDE.md`（Runtime Architecture 节）及 `src/deriver/queue_manager.py`。

### 1.2 核心概念（Peer 范式）

Honcho 采用"Peer（对等体）"模型，**用户与 AI agent 统一为 Peer**：

- **Workspace**（原 App）：根组织单元。
- **Peer**（原 User）：任何参与者（人或 AI）。
- **Session**：多 Peer 参与的会话上下文。
- **Message**：通信数据单元，也可能是 Peer 摄取的任意数据。
- **Collection 与 Document**：Peer 表示的内部向量存储。Collection 以 `(observer, observed)` 对为键——同一机制支撑"自我表示"（observer==observed）与"跨 Peer 建模"。
- **Conclusion**（代码中叫 observation）：通过 API 暴露的存储观察结论。

见 `docs/v3/documentation/core-concepts/representation.mdx` 与 `CLAUDE.md`（Key Architectural Decisions #1）。

### 1.3 四个 LLM Agent

| Agent | 角色 | 触发 | 位置 |
|---|---|---|---|
| **Deriver** | 记忆形成（摄取内容） | 消息创建入队 | `src/deriver/` |
| **Dialectic** | 分析与召回（回答查询） | `POST /v3/.../peers/{peer_id}/chat` | `src/dialectic/` |
| **Dreamer** | 记忆整合与自我改进 | 排程的 dream 任务 | `src/dreamer/` |
| **Summarizer** | 两级会话总结（直接 LLM 调用） | 队列管线 | `src/utils/summarizer.py` |

### 1.4 目录职责（项目结构）

```
src/
├── main.py          # FastAPI app: 中间件、路由、lifespan、异常处理
├── models.py        # SQLAlchemy ORM（Workspace/Peer/Session/Message/.../Document/QueueItem）
├── config.py        # Pydantic 配置（超大，见 README）
├── db.py            # Engine + session/context 管理（request_context var）
├── security.py      # JWT 认证
├── embedding_client.py # 嵌入提供方客户端
├── schemas/         # Pydantic 请求/响应 schema
├── crud/            # 各资源 DB 操作（collection/document/message/peer/deriver/...）
├── routers/         # FastAPI 路由（/v3 下）
├── dialectic/       # Dialectic agent（agentic_chat / agentic_chat_stream）
├── deriver/         # 后台队列消费者
├── dreamer/         # Dream 编排（specialists / surprisal / trees）
├── reconciler/      # deriver 内的进程内调度器
├── llm/             # 提供方无关 LLM 客户端子系统
├── cache/           # Redis 缓存（cashews 支持）
├── vector_store/    # 可选外部向量存储（pgvector 默认，lancedb/turbopuffer）
├── telemetry/       # 可观测性（CloudEvents、Prometheus、Sentry、Langfuse）
└── utils/           # 跨领域工具（agent_tools/search/representation/summarizer/...）
```

（来源：`CLAUDE.md` Project Structure 节）

---

## 2. 完整记忆生命周期

根据对 `src/deriver/`、`src/dreamer/`、`src/utils/summarizer.py`、`src/dialectic/` 的源码研读，Honcho 的记忆生命周期如下：

```
消息入库 (API immediate)
   │
   ▼
[Deriver] 单次 LLM 调用提取 observations (explicit 显式事实)
   │
   ├──► [RepresentationManager] 批量 embedding + 精确/语义去重 → Document 写入
   │        （documents 表 + pgvector HNSW 或外部向量库）
   │
   ├──► [Summarizer] 每 20 条消息生成短摘要；每 60 条生成长摘要
   │
   └──► [DreamScheduler] 达到 explicit 阈值或空闲超时 → 排队 dream
              │
              ▼
        [Dreamer 编排] run_dream()
            ├── (可选) Surprisal 采样：用 Cover Tree 计算几何惊讶度，选 high-surprisal 观察
            ├── DeductionSpecialist（自主 agent）→ 生成 deductive 结论、删除过时观察、更新 peer card
            └── InductionSpecialist（自主 agent）→ 跨观察归纳 pattern（偏好/行为/人格）
                    │
                    ▼
        [Retention] Document 带 times_derived 强化计数，语义重复合并
                    │
                    ▼
   [Recall: Dialectic] 按查询用工具循环 search_memory / search_messages / grep / 时间范围 / reasoning_chain
                    │
                    ▼
   [回答] 基于证据的、可质疑、可溯源的回答
```

关键事实：**记忆形成（Deriver）是"每批单次 LLM 调用"而非 agentic 工具循环**（`src/deriver/deriver.py` 中 `process_representation_tasks_batch()`），以换取成本与确定性。**Dreamer 的 specialists 是唯一真正的工具使用 agent**（`src/dreamer/specialists.py`）。

---

## 3. 核心数据结构

### 3.1 存储层核心表（`src/models.py`）

所有业务表采用 **Text ID（nanoid 格式）** 主键；服务表（queue）用整数标识。

**Collection**（`src/models.py:747-822`）：
- 字段：`tenant_id, id(nanoid), observer, observed, created_at, metadata(JSONB), internal_metadata(JSONB), explicit_count(计数), newest_explicit_at`。
- 唯一约束 `(tenant_id, observer, observed, workspace_name)`。
- `explicit_count` 是 Trigger 维护的计数，供 dream 阈值判断。

**Document**（`src/models.py:830-1081`）——这是**最核心**的记忆单元表：
- `content`（TEXT，≤65535），`level`（explicit/deductive/inductive/contradiction），`times_derived`（强化次数，默认 1）。
- `embedding`（pgvector Vector 列，可为 null——novel embedding 策略允许无向量的行）。
- `observer` / `observed` / `workspace_name` / `session_name`。
- `deleted_at`（软删除标记），`sync_state`（pending/synced），`sync_attempts`（向量同步重试计数）。
- **推理树链接**：`source_links`（→ `document_sources` 表，前置结论边）、`source_message_links`（→ `conclusion_source_messages`，证据消息边），两者都带 position 保序。
- 索引：`ix_documents_embedding_hnsw`（HNSW 余弦），`ix_documents_collection_derived`（times_derived DESC），`ix_documents_pending_claim`（部分索引，供 reconciler 认领）、`ix_documents_deleted_at`（部分索引，供清理）等。

**DocumentSource**（`src/models.py:1085-1129`）：一条推理树边 `derived_id → source_id`。注意 `source_id` **刻意不设为外键**（LLM 可能产出无法解析的 ID；来源可独立于子节点删除）。

**ConclusionSourceMessage**（`src/models.py:1133-1183`）：证据边 `conclusion_id → message_id`（一条结论引用多条证据消息）。

**QueueItem / QueueItemBatch**（`src/models.py:1187+`）：队列主表 + DB Trigger 维护的批次聚合。

### 3.2 LLM 结构化输出模型（`src/utils/representation.py`）

- `ExplicitObservation`（显式观察）：`source_indices`（引用的消息 idx，**cite-first 设计**）+ `content`。见 `ExplicitObservationBase`（95-106 行）。
- `DeductiveObservation`（演绎结论）：`source_ids`（前置观察 Document ID）+ `premises`（人类可读前提文本）+ `conclusion`（108-117 行）。
- `InductiveObservation`（归纳结论）：`source_ids` + `sources` + `pattern_type`（preference/behavior/personality/tendency/correlation）+ `confidence`（high/medium/low）（120-139 行）。
- `ContradictionObservation`（矛盾检测）：`source_ids` + `sources` + `content`（142-153 行）。
- `PromptRepresentation`（156-206 行）：仅含 `explicit` 字段（Deriver 只做显式提取）。并有针对 OpenAI 兼容提供方脏输出的规范化 validator（`normalize_explicit`）。
- `Representation`（359-776 行）：**可遍历、可 diff 的观察集合**——explicit + deductive + inductive + contradiction 四层，带 `diff_representation`（字面去重）、`merge_representation`（合并去重 + FIFO cap）、`from_documents` / `from_prompt_representation` 转换。

### 3.3 记忆层级与"结论级别"

4 个级别（level）构成记忆的**抽象层次**：
- `explicit`：直接陈述的事实（Deriver 产出；session-pure）。
- `deductive`：从前提出发**必然为真**的演绎结论（Dreamer 的 DeductionSpecialist 产出）。
- `inductive`：跨多个观察的模式/泛化/人格洞察（InductionSpecialist 产出）。
- `contradiction`：矛盾的陈述记录。

（来源：`Representation` 类的字段定义与 `from_documents` 的 level 分支。）

---

## 4. 关键算法及具体实现

### 4.1 Deriver：单次 LLM 调用的批处理记忆提取

实现：`src/deriver/deriver.py` `process_representation_tasks_batch()`（44-413 行）。

流程：
1. **消息排序与分组**：`messages.sort(key=lambda x: x.id)`（78 行）。
2. **格式化消息**：`format_deriver_message()` 用 `<message idx="N" peer="..." target="true|false" time="...">` 标签包住每条消息（`src/deriver/prompts.py:19-34`）。`target="true"` 标记目标 peer 的消息，`target="false"` 标记其他人。
3. **Token 预算**：`estimate_deriver_prompt_tokens()` + 消息 token 计数（128-139 行）。
4. **单次 `honcho_llm_call`**（188-216 行）：`response_model=PromptRepresentation`，`json_mode=True`，`retry_attempts=3`，`max_input_tokens=settings.DERIVER.MAX_INPUT_TOKENS`（默认 25000）。
5. **空输出防护**：`refuse_degraded_empty()`（163-183 行）——若 model 返回截断/过滤的空内容，把本次尝试计入失败并走 fallback 模型，防止静默空批。
6. **保存到多个 observer 的 collection**：对每个 observer 调用 `RepresentationManager.save_representation()`（260-294 行），单 observer 失败不影响其他 observer（save_errors 收集，最后若全部失败且含可重试错误则 raise）。
7. **遥测**：`RepresentationCompletedEvent` 上报 token 分解等（359-397 行）。

### 4.2 去重算法（精确 + 语义双层）

实现：`src/crud/document.py` `create_documents()`（688-1073 行）。

**精确去重（恒开）**：
- `_dedup_key()`（639-660 行）：`(normalized_content, level, session_name-if-explicit)`。**explicit 文档永不跨 session 去重**（会话纯度不变式，862-875 行）；deductive/inductive/contradiction 可跨 session 合并。
- 批内重复折叠（881-894 行）：重复文档的 citations 合并进第一条。
- 已有精确重复 → 强化（reinforce）：`pending_times_derived[id] = max(current+1, doc.times_derived)`（899-916 行），Records `_DocumentRowOp(kind="reinforce")`。

**语义去重（`deduplicate` 开关）**：
- `_SEMANTIC_DUP_MAX_DISTANCE = 0.05`、`_SEMANTIC_DUP_TOP_K = 1`（371-373 行）。
- `_semantic_dup_filters()`（376-385 行）：同 level；explicit 还需同 session。
- 候选解析：pgvector 路径 `_pgvector_dup_candidates()` 一次查询全部；外部存储用 `asyncio.gather` + `Semaphore(8)` 并发（754-785 行）。
- 结果判定 `_resolve_semantic_dup()`：
  - `REPLACED_EXISTING`：新文档继承旧行的 citations 与 times_derived，软删除旧行，写 `_DocumentRowOp(kind="replace")`（918-940 行）。
  - `REJECTED`：仅强化旧行并丢弃新文档（941-960 行）。

**并发安全**：`_apply_document_row_updates`（`SELECT ... ORDER BY id FOR UPDATE` + `populate_existing=True`），遵循"多行写必须显式 ORDER BY 主键"的锁顺序规则（`CLAUDE.md` Multi-row locking 节；实现见 document.py 900-1027 行附近）。

### 4.3 Dreamer：记忆整合编排

实现：`src/dreamer/orchestrator.py` `run_dream()`（127-424 行）。

编排流程：
1. **配置解析**（短生命周期 DB session，168-178 行）。
2. **Surprisal 采样**（可选，206-244 行）：`sample_observations_with_surprisal()` 计算几何惊讶度，产出 high-surprisal 观察作为 specialists 的探索 hints（`_create_queries_from_surprisal()`，601-622 行，截断 >200 字符、最多 10 条）。
3. **DeductionSpecialist 运行**（289-317 行）：发现逻辑蕴含、知识更新、矛盾，创建 deductive 观察、**删除过时观察**、更新 peer card。
4. **InductionSpecialist 运行**（322-345 行）：跨 explicit + deductive 归纳行为模式。
5. **工作列表/游标管理**（working_memory.py）：`advance_cursor` / `plan_cursor_move`，记录 work_list_backlog，触发后续 dream（`schedule_backlog_dream`）。
6. **DreamRunEvent 无条件发射**（即使在异常路径）（353-410 行）。

**Dream 调度门槛**（`src/dreamer/dream_scheduler.py` `check_and_schedule_dream()`，335-497 行）：
- 仅统计 **explicit 级**文档（dreamer 输出不计，避免反馈环，367-375 行）。
- `documents_since_last_dream >= DOCUMENT_THRESHOLD`（392 行）且距上次 ≥ `MIN_HOURS_BETWEEN_DREAMS`（408 行）。
- 队列中已有 pending dream 则不重复排（442-459 行）。

**Surprisal 算法**（`src/dreamer/surprisal.py`）：
- 采样策略：recall/random/all（`_fetch_*_observations`，197-233 行）。
- 构建 Cover Tree（`_build_tree`，375-396 行），计算每个 embedding 的惊讶度。
- Min-max 归一化到 [0,1]（`_normalize_scores`，431-472 行），取 top %（`_filter_by_percent`，475-494 行）。

**Cover Tree 实现**（`src/dreamer/trees/covertree.py`）：
- `insert()`：按尺度（scale）层级插入（36-75 行）。
- `surprisal()`（77-114 行）：沿树下行，累计 `-log(p_branch)`（分支概率的负对数）+ 距离惊讶项 `dim * log(dist_to_rep + 0.01)`。这是"几何惊讶度"（geometric surprisal）的核心公式。

### 4.4 检索（Dialectic 的召回）

工具集定义在 `src/utils/agent_tools.py`：
- `TOOLS` 总表（370-669 行，15 个工具：create_observations_deductive/inductive、update_peer_card、search_memory、get_observation_context、search_messages、grep_messages、get_messages_by_date_range、search_messages_temporal、get_recent_observations、delete_observations、get_reasoning_chain、search_memory_workspace、get_peer_card_by_name）。
- `DIALECTIC_TOOLS`（672-681 行，7 个）：search_memory、search_messages、get_observation_context、grep_messages、get_messages_by_date_range、search_messages_temporal、get_reasoning_chain。
- `DIALECTIC_TOOLS_MINIMAL`（685-688 行，2 个）：search_memory + search_messages（省 token）。
- `DEDUCTION_SPECIALIST_TOOLS`（729-738 行）：发现工具（get_recent_observations/search_memory/search_messages）+ 行动工具（create_observations_deductive/delete_observations/update_peer_card）。
- `INDUCTION_SPECIALIST_TOOLS`（744-751 行）：发现 + create_observations_inductive（**不写 peer card**）。
- `CARD_REFRESH_SPECIALIST_TOOLS`（757-763 行）：仅发现 + update_peer_card（**无任何观察变更工具**）。
- 工具参数细节（值得 Hino 参考的召回工具设计）：
  - `search_memory`（432-450 行）：top_k 默认 20、上限 40。
  - `search_messages`（466-484 行）：limit 默认 10、上限 20，返回前后各 2 条上下文，同会话邻近命中合并为单个摘要片段。
  - `grep_messages`（485-508 行）：不区分大小写的**精确文本**搜索（与语义互补），context_window 默认 2。
  - `get_messages_by_date_range`（509-536 行）：**知识更新问题的关键工具**（"Essential for knowledge update questions"），order asc/desc。
  - `search_messages_temporal`（537-568 行）：语义 + 日期过滤组合。
  - `get_reasoning_chain`（603-622 行）：direction=premises/conclusions/both——**推理树双向遍历**。
- **引用审计防幻觉**：`_filter_ungrounded_source_ids()`（770-789 行起）在持久化前解析每条 source_id，**丢弃不能解析为真实文档的伪造 ID**（模型会粘贴消息文本冒充 ID）；剩余真实源不足（contradiction 需 2，其余 1）则整条观察作为 ObservationFailure 拒绝而非存储。这直接防"永久假溯源"。

**混合检索（消息搜索）**：`src/utils/search.py` `search()`（515-667 行）：
- 语义搜索：pgvector 余弦（`_semantic_search_pgvector`，241-297 行）或外部向量库（`query_external_vector_message_ids`，172-216 行），limit*2 过采样去重。
- 全文搜索：Postgres FTS（tsvector + plainto_tsquery）+ ILIKE 回退（`_fulltext_search`，456-512 行）；含特殊字符查询走 ILIKE。
- **RRF 融合**：`reciprocal_rank_fusion()`（130-169 行），k=60，`1/(k+rank)` 累加。
- 时间预算：`search_db()` 上下文（以整个搜索为预算的 statement_timeout，51-92 行）+ `bound_search_statement()`（103-120 行）。

**RepresentationManager 的召回策略**（`src/crud/representation.py` `_get_working_representation_internal`，336-430 行）：
- 三路混合：语义相似（总预算的 ~1/3）+ "最被引用"（times_derived 排序，`_query_documents_most_derived`，535-571 行）+ 最近（`_query_documents_recent`，494-533 行），不足的容量逐级回收（`recent_observations = max(0, total - representation.len())`，420-426 行）。

### 4.5 证据链（get_reasoning_chain）

`_handle_get_reasoning_chain()`（`src/utils/agent_tools.py:2278`）遍历 `DocumentSource` 表向上查 premises、向下查 children，返回推理树。证据溯源（`src/utils/evidence.py`）被动收集：读路径把已加载的行交给 `EvidenceAccumulator`，回答结束时把 conclusions/messages/tool_calls 组装成 `Evidence` 结构返回（不做模型自引用，避免幻觉与额外开销，见 evidence.py 头注释）。

### 4.6 会话总结器（Summarizer，两级）

实现：`src/utils/summarizer.py`（共 1632 行）。
- `Summary` TypedDict（52-69 行）：`content / message_id / summary_type (short|long) / created_at / token_count / message_public_id`，**存储在 session metadata 的 `summaries` 键下**（`SUMMARIES_KEY`，104 行）。
- 阈值：短摘要每 `MESSAGES_PER_SHORT_SUMMARY`（默认 20）条消息、长摘要每 `MESSAGES_PER_LONG_SUMMARY`（默认 60）条（101-102 行）。
- 摘要目标 token 为每调用上限的 60%（`SUMMARY_TARGET_RATIO = 0.6`，109 行，防截断）。
- **退化检测**（#899）：模型循环到输出上限时会产生"看似非空但退化的重复文本"，空检查抓不住。用 **distinct-4-gram 比率**（`_DEGENERATE_NGRAM_N=4`，阈值 `_DEGENERATE_DISTINCT_RATIO=0.35`，125-126 行）检测；代码注释说明为何不用 zlib 压缩率（长度不稳定）。`_distinct_ngram_ratio()`（129-130 行）实现。
- 空摘要/内容过滤拒绝：`EmptySummaryError`（21 行导入），Prometheus 指标 `SUMMARY_REJECTION_CONTENT_FILTERED` / `SUMMARY_REJECTION_DEGENERATE`（34-35 行）。

### 4.7 消息入队与队列批次（Deriver 触发侧）

实现：`src/deriver/enqueue.py`。
- `enqueue()`（45-86 行）：把一 session 的消息加入 deriver 队列，独立事务；**fire-and-forget**（失败只记日志，不向调用方抛错，79-86 行）。
- `stage_enqueue()`（89-115 行）：在消息插入同一事务内排 queue 行（消息路由不用 `enqueue`，用 stage 保证一致性）。
- `cancel_dreams_for_activity()`（118 行起）：消息活动会取消该 (workspace, observed) 的 pending dream 定时器。
- `_ENQUEUE_DB_SLOTS` 信号量（37-39 行）：限制并发入队进程数，避免突发入队占满池连接。
- 队列批次（`src/crud/deriver.py` `batch_threshold_clause`，31-58 行）：token 目标或年龄门限（`oldest_created_at <= now - REPRESENTATION_BATCH_MAX_AGE_SECONDS`）双重触发；`claim_rows_query`（`FOR UPDATE SKIP LOCKED`）认领批次，`ActiveQueueSession` 记录在途认领。

### 4.8 时间语义

Message 有 `created_at`。Dialectic 提示词要求模型用绝对时间（`format_deriver_message` 带 `time` 属性）；更新检测用提示词引导（"changed"/"updated"/"rescheduled" 语言线索，`prompts.py` 297-311 行）。

---

## 5. 数据库与索引设计

- **Postgres + pgvector（默认）**，可选 turbopuffer/lancedb（`_uses_pgvector()`，`src/crud/document.py:363-367`）。
- **全表多租户哈希分区**（`TenantPartitioned` mixin，`models.py:127-135`）：`postgresql_partition_by="HASH (tenant_id)"`；RLS + tenant_context（CLAUDE.md Tenant isolation 节）。
- **MessageEmbedding 独立于 Message**：向量同步与消息创建解耦，`sync_state` 字段 + Reconciler 周期补向量（模型定义在 `models.py:644` 附近；`src/reconciler/sync_vectors.py`）。
- 关键索引：documents 的 HNSW 向量索引（m=16, ef_construction=64, vector_cosine_ops）、collection 组合索引、`queue_item_batches` 聚合表（DB Trigger 维护）。
- 消息搜索用 GIN（tsvector）+ pg_trgm（ILIKE）双索引，均以 (tenant_id, workspace_name) 打头缩范围（`CLAUDE.md` Key Architectural Decisions #7）。

---

## 6. 模型调用策略

- **统一 LLM 入口** `honcho_llm_call()`（`src/llm/api.py`，60-230 行区域）：解析配置 → 尝试计划（primary/fallback）→ tenacity 指数退避重试 → 工具循环委托或单次调用。
- Backends：anthropic/gemini/openai（`src/llm/backends/`），通过 registry 选择；每个 agent 有独立 `MODEL_CONFIG` 回退链（`src/config.py`）。
- **提示词缓存**：`src/llm/caching.py`（79 行），跨调用缓存静态前缀。
- 每个 agent 不同模型：Deriver 用 `DERIVER.MODEL_CONFIG`；Dialectic 有 5 个推理档位（minimal→max，`DialecticLevelSettings`）；Dream 有 DEDUCTION/INDUCTION 各自模型配置。
- **max_output_tokens**：Deriver 默认 `DEFAULT_MAX_TOKENS`；specialists 默认 8192（deduction/induction）或 16384（基类 `get_max_tokens`）。
- **工具循环**：`src/llm/tool_loop.py`（862 行）执行多轮工具调用，支持 budget_line（预算行提示）、write window（写作窗口）、final_call_tools（最后一轮仅允许写工具，`specialists.py:625-629`）。

---

## 7. 提示词与结构化输出设计

### 7.1 Deriver 提示词（`src/deriver/prompts.py` `minimal_deriver_prompt`，46-101 行）

核心要点：
- **EXPLICIT 定义**：直接可从目标 peer 消息推导的原子事实。
- **目标约束**：只从 `target="true"` 消息提取；`target="false"` 仅作解释上下文（78 行）。
- **"问答归属"规则**：目标 peer 回答他人问题（"yes"/"the first one"）时，问题/提议中的细节计入目标陈述；单纯的"ok"/"thanks"不算（79 行）。
- **source_indices 必填**（cite-first）：为每条观察引用支持的消息 idx（81 行）。
- **单事实规则**：每条结论只说一个独立事实，理由/目的/工具/地点/限定词附随该事实（83 行）。
- **绝对时间**：相对时间引用解析为绝对时间（72 行）。
- **不提取会话机制**：问候/感谢/应答等不算（82 行）。
- 标签防注入：`_MESSAGE_TAG` regex 把消息内容里的 `<message`/`</message` 中和掉（16、30 行）。

### 7.2 DeductionSpecialist 提示词（`specialists.py:874-940`）

- 阶段 1 发现：`get_recent_observations` / `search_memory` / `search_messages`。
- 阶段 2 行动：知识更新（HIGH PRIORITY）、逻辑蕴含、矛盾。
- **知识更新规则**："meeting Tuesday [old] → meeting moved to Thursday [new]" 时创建 deductive 更新观察并 **DELETE 旧观察**（901-905 行）。
- 输出 JSON：`create_observations_deductive`（content + source_ids + premises）。
- 规则：#5 空 source_ids 被拒；#6 删除过时观察；#8 结束只输出 DONE。

### 7.3 InductionSpecialist 提示词（`specialists.py:1019-1115`）

- 行为模式 / 偏好 / 人格特质 / 时间模式四类归纳目标。
- **置信度按证据数**：2 条=low、3-4=medium、5+=high（1071、1080 行）。
- 至少 2 条源观察（1078 行）。
- 不写 peer card（行为模式属于观察而非身份标记，1000-1001 行）。

### 7.4 Dialectic 系统提示词（`src/dialectic/prompts.py` `agent_system_prompt`，119-348 行）

- 定位："recall agent"，非参与者，回答是最终的（无人能回复）——**禁止反问/提供进一步帮助**（202 行）。
- 工作流：分析查询 → **先查偏好**（"prefer/like/want/always/never"）→ 策略性收集（search_memory → search_messages）→ 枚举/聚合类问题强制 grep + 多轮语义搜索 + 强制去重表（232-262 行）→ 总结类问题多词检索 → **用 reasoning chain 验证演绎/归纳结论**（270-274 行）。
- **矛盾处理**：sources 必须呈现 BOTH 版本，不挑一边（283-295 行）。
- **更新处理**：更新语言线索（"changed/rescheduled/updated/now/moved"），**更新值优先**（297-311 行）。
- **不虚构**：找不到就明确说"没有信息"，禁止猜测（313-341 行）。

### 7.5 结构化输出实现（`src/llm/structured_output.py`）

- `schema_instruction()`（30-43 行）：无原生 schema 强制的提供方追加 JSON schema 指令。
- `repair_response_model_json()`（46-112 行）：**JSON 修复**（`validate_and_repair_json`）+ tool-call envelope 解包（`_unwrap_tool_call_envelope`，158-191 行，处理 OpenAI 兼容代理把 json_schema 当强制工具调用的情形）+ 空对象检测。
- `StructuredOutputError` 携带 raw_content 的 SHA256 供遥测排查，不进日志正文（16-27 行）。

### 7.6 Summarizer 提示词（`src/utils/summarizer.py`）

- `short_summary_prompt()`（150-183 行）与 `long_summary_prompt()`（186-221 行）：
  - 短摘要：强调"尽可能多的显式事实"，含偏好/观点/问题、重要上下文与请求、核心话题；**必须并入 previous_summary 保留整段对话**（166 行）。
  - 长摘要：在短基础上增加"用户情绪状态与人格特质"（201 行）、"全局主题与模式"（202 行），要求更详尽（206 行）。
  - 两者都用 `<previous_summary>` 与 `<conversation>` 标签区分；**目标 token 按输入比例**（`target_tokens = min(input_tokens, cap) * 0.6`，290-292 行）。
  - 空/退化摘要防护：`_refuse_degraded_empty_summary()`（256-276 行）在重试内拒绝截断或过滤后的空摘要（空摘要回退文本永不保存，防止"边界被消费"）。
- **确定性回退**：`_basic_fallback_summary()`（138-147 行）——LLM 摘要不可用时生成确定性一句话（`Conversation with N messages about <preview>...`）。

### 6.4 关键配置默认值（`src/config.py`，供 Codex 评估成本/行为）

| 配置 | 默认值 | 含义 | 行号 |
|---|---|---|---|
| `DERIVER.DEDUPLICATE` | true | 语义去重开关 | 1011 |
| `DERIVER.MAX_INPUT_TOKENS` | 25000 | Deriver 批最大输入 | 1015 |
| `DERIVER.WORKING_REPRESENTATION_MAX_OBSERVATIONS` | ~默认 | 召回表示观察上限 | 1022 |
| `DERIVER.REPRESENTATION_BATCH_TARGET_INPUT_TOKENS` | 如 20000 量级 | 批次目标 token（触达即出批） | 1039 |
| `EMBEDDING.MAX_INPUT_TOKENS` | 8192 | 嵌入输入上限 | 880 |
| `DIALECTIC.MAX_INPUT_TOKENS` | 100000 | Dialectic 输入预算 | 1182 |
| `SUMMARY.MESSAGES_PER_SHORT_SUMMARY` | 20 | 短摘要间隔 | 1294 |
| `SUMMARY.MESSAGES_PER_LONG_SUMMARY` | 60 | 长摘要间隔 | 1295 |
| `SUMMARY.MAX_TOKENS_SHORT` | 1500 | 短摘要 token 上限 | 1321 |
| `SUMMARY.MAX_TOKENS_LONG` | 6000 | 长摘要 token 上限 | 1322 |
| `SUMMARY.MAX_INPUT_TOKENS` | 100000 | 总结输入预算 | 1329 |
| `DREAM.SURPRISAL.TREE_K` | 5 | 惊讶度树 k | 1491 |
| `DREAM.SURPRISAL.SAMPLE_SIZE` | 200 | 惊讶度采样数 | 1495 |
| `DREAM.SURPRISAL.TOP_PERCENT_SURPRISAL` | 0.10 | 取惊讶度最高 10% | 1498 |
| `DREAM.DOCUMENT_THRESHOLD` | 50 | 新增文档触发 dream 阈值 | 1514 |
| `DREAM.IDLE_TIMEOUT_MINUTES` | 60 | 空闲超时触发 dream | 1515 |
| `DREAM.MIN_HOURS_BETWEEN_DREAMS` | 8 | 两次 dream 最小间隔 | 1516 |
| `DREAM.ENABLED_TYPES` | ["omni"] | 启用的 dream 类型 | 1519 |
| `DREAM.NOTES_MODE` | off | 梦境工作笔记（off/shadow/on） | 1542 |
| `DREAM.BRIEF_ENABLED` / `BUDGET_ENABLED` | false | 工作列表/预算行 | 1201/1197 |

---

## 8. 记忆形成、召回、更新及演化

### 8.1 形成（Formation）
- 显式事实由 Deriver 每批单次 LLM 提取（`deriver.py`）。
- 归纳/演绎由 Dreamer 的 specialists 工具循环生成（`specialists.py`）。

### 8.2 召回（Recall）
- 两种路径：**RepresentationManager**（working representation 三路混合，`representation.py`）与会话级 **Dialectic agent 工具循环**（`dialectic/core.py`）。
- 搜索规格：`src/utils/search.py` 混合 RRF。

### 8.3 更新（Update）
- **强化机制**：重复事实 `times_derived+1`（精确去重路径）或语义重复时继承 counts（`document.py` 918-960 行）。
- **替换机制**：语义重复的 REPLACED 分支软删旧行、新行继承 citations（918-940 行）。
- **知识更新**：Dreamer 的 DeductionSpecialist 显式处理"同一事实不同值"，创建 update 观察 + 删除旧观察（`specialists.py` 901-905 行）。
- **Peer Card**：身份标记的持久层，由 deduction/card_refresh specialist 维护（`update_peer_card` 工具、`PEER_CARD_SYSTEM_SECTION` 191-245 行），提供 IDENTITY/ATTRIBUTE/RELATIONSHIP/INSTRUCTION 四类条目，六个月内易变的不能上卡（稳定规则）。

### 8.4 演化（Evolution）
- Dreamer 周期性巩固（consolidation）+ 归纳抽象（induction）。
- 惊讶度驱动探索优先级（surprisal.py）。
- 工作列表（work_list）与"写作窗口"（write window）预算控制 specialists 的探索-写作平衡（`specialists.py` 106-153 行）。

---

## 9. 错误处理及异常恢复

- **全局异常体系**：`src/exceptions.py`（HonchoException + ResourceNotFoundException/ValidationException 等子类），`main.py` 全局 handler。
- **DB 会话纪律**（CLAUDE.md 规则）：绝不跨外部调用（LLM/embedding/HTTP）持有 DB session；`tracked_db` 短生命周期。
- **读路径降级**：语义查询失败返回空列表而非报错，表示仍可从其他源构建（`representation.py` `_query_documents_semantic` 483-492 行，DBAPIError → rollback → 返回 []）。
- **向量同步失败**：`sync_attempts+1` 留下 pending，Reconciler 重试（`document.py` `_sync_created_documents`，1076-1175 行）。
- **队列重试**：`MAX_RETRYABLE_ATTEMPTS=3`、`RETRY_BACKOFF_SECONDS=1.0`（`queue_manager.py` 76-77 行）；`is_retryable_error()` 判定。
- **死锁处理**：消息写与 session 删除竞争时 `commit_with_retry` 重跑事务（CLAUDE.md Deadlock 节）。
- **Dream 失败**：specialists 各自 try/except，DreamRunEvent 仍发射（orchestrator.py 262-410 行）；process_dream 不重抛（不阻塞队列）。

---

## 10. 实际技术优势与局限

> 以下区分**源码确认**（S）、**官方文档声明**（D）与**技术推断**（I）。

### 优势
- **（S）形式逻辑分层记忆**：explicit→deductive→inductive 明确分层，每个结论带 premises/source_ids，可追溯（`representation.py`、`document_sources`）。
- **（S）Peer 观察者模型**：Same mechanism powers self-representation and cross-peer modeling（`(observer, observed)` collection 键）。
- **（S）精确+语义双层去重** 的工程细节完整（session 纯度、跨 level 隔离、强化 vs 替换）。
- **（S）惊讶度驱动记忆整合**：几何惊讶度公式 + Cover Tree，机制上超越简单"最近优先"。
- **（S）可审计证据**：`include_evidence` 的 EvidenceAccumulator 被动收集，无模型参与（确定性、无额外开销）。
- **（S）工程纪律极高**：多租户哈希分区、死锁规则、时间预算搜索、遥测零初始化。对生产级部署有强参考性。

### 局限
- **（S）单次 LLM 调用的 Deriver** 无法深度推理一个批次之外的事实交叉引用。
- **（S）依赖 Postgres+pgvector**：系统重，自托管需要 Postgres 与 Redis 双依赖（Docker 有 compose 示例）。
- **（S）AGPL-3.0** 代码复用受限。
- **（I）多租户与 JWT 权限体系对单人本地 Hino 是过度设计**。
- **（S）显式观察的 session-purity** 使跨 session 同事实产生重复行（有意为之，但存储冗余）。
- **（D）官方宣称"custom models trained for logical rigor"（Neuromancer XR）**：自托管时通用模型的效果可能不如宣称，需自行验证（文档声明而非源码可证）。

---

## 11. 测试体系及公开评测结果

- pytest 套件：`tests/` 镜像 src/（`tests/deriver/`、`tests/dialectic/`、`tests/dreamer/`、`tests/bench/`、`tests/integration/`、`tests/live_llm/`（--live-llm 门控）、`tests/unified/`）。
- 测试封闭性：非回环 socket 被 pytest-socket 阻止；provider key 为占位符（除非 --live-llm）。
- 著名测试：`tests/test_single_tenant_mode.py`、`tests/startup/`、`tests/deriver/test_queue_write_lock_policy.py`、`tests/deriver/test_derivation_pause.py`、`tests/routes/test_auth_route_policy.py`、`tests/integration/test_tenant_partition_pruning.py`、`tests/crud/test_ingest_fence.py` 等。
- **四大公开评测基准实现**（`tests/bench/README.md`）：
  - **LongMemEval**（`tests/bench/longmem.py`，30.6KB）：跨多会话记忆保持；数据 `tests/bench/longmemeval_data/longmemeval_oracle.json`。
  - **BEAM**（`tests/bench/beam.py`，20.0KB）："Beyond a Million Tokens"，10 项记忆能力综合评测；`--context-length 100K`。
  - **LoCoMo**（`tests/bench/locomo.py`，21.4KB）：多跳与时序问答；数据 `tests/bench/locomo_data/locomo10.json`。
  - **OOLONG**（`tests/bench/oolong.py`，21.3KB + oolong_common.py）：长上下文聚合，`synth`/`real` 两种变体。
  - 连配合 `locomo_baseline.py` / `longmem_baseline.py` / `beam_baseline.py`（基线对比）与 `molecular.py`（48.5KB，疑似更细粒度记忆 agent 评测）。
- 运行方式：`python tests/bench/harness.py` 起本地 Honcho + Docker Postgres，再用 `python -m tests.bench.<name> --data-file ...` 跑；`run_tests.py` 用 Claude 3.5 Sonnet 作 judge 判分（README.md:194）。
- **仓库内未发现 Honcho 自己的成绩数字**——评测框架齐全，但具体得分结果不在源码仓库中（可能是内部数据）。**不得虚构任何得分**。

> 说明：此前草稿中"未发现第三方评测对比数据"的说法不准确，已更正——Honcho 提供了 LoCoMo/LongMemEval/BEAM/OOLONG 的评测实现，只是结果数据不在仓库内。

---

## 12. 部署方式与依赖

- **Python**：pyproject/uv 管理，`.python-version` 指定版本；FastAPI + SQLAlchemy(async) + uvloop。
- **Postgres + pgvector**（必需）、**Redis**（缓存，可选但默认配置需要）、外部向量库可选。
- Docker：`Dockerfile`、`docker-compose.yml.example`；fly.toml 有 Fly.io 部署配置。
- 两种进程：API（fastapi dev）与 deriver（python -m src.deriver）；KEDA 伸缩示意（CLAUDE.md 提到 KEDA gauge）。

---

## 13. 许可证及代码复用条件

- **AGPL-3.0**。若把 Honcho 代码并入 Hino 并对外提供网络服务，整个衍生作品需 AGPL-3.0 发布。
- 对 Hino 的实操建议：**只做技术参考，不拷贝代码**；其算法（惊讶度、双层去重、推理树）可以独立实现。

---

## 14. 对 Hino 的潜在参考价值

### 14.1 最值得借鉴的实现（按价值排序）

1. **explicit→deductive→inductive 分层记忆 + 推理树证据链**（`document_sources`/`conclusion_source_messages`）：对 Hino 的"自然长期记忆"目标，这是最对口径的机制——回忆时可沿树核查前提。
2. **精确+语义双层去重 + 强化/替换语义**（`document.py`）：直接解决 Hino 记忆重复与过时问题；"更新值优先 + 删除旧观察"的 DeductionSpecialist 规则可移植。
3. **惊讶度驱动的后台整合调度**（`surprisal.py` + `dream_scheduler.py`）：比单纯定时/阈值更聪明的整合优先级。
4. **证据审计（EvidenceAccumulator）**：回答的每一步工具读取可被审计（audit surface），且不增加模型开销。
5. **Dialectic 的系统提示词工程**（枚举/聚合强制 grep、矛盾两版本呈现、更新语言线索、禁止虚构）：提示词级别的召回质量提升立即可用。

### 14.2 需要重新实现的
- Deriver 批处理提取、Dreamer specialists 工具循环（有依赖 Honcho 特有的 CRUD/工具层）。
- 向量存储（Hino 是 SQLite 本地优先，可参考 pgvector 之外的 lancedb 设计，`src/vector_store/lancedb.py`）。

### 14.3 引入过高复杂度的部分
- 多租户哈希分区 + RLS + 服务级认证三平面（对本地单用户 Hino 无用）。
- Postgres/KEDA/云部署体系（Anima 的 SQLite 方案更贴合 Hino 本地优先）。
- AGPL-3.0 许可约束（只能借鉴思想）。

### 14.4 与 Hino 现状的初步对照

> 详细对照见 Summary.md。此处仅列出 Honcho 侧结论。

- Hino 已有 `MemoryKind::Fact/Episode`、`Epistemic`（asserted/plan/uncertain/hypothetical/roleplay）、`MemoryStatus`（active/superseded/pending/invalid/forgotten）、版本/修订、来源引用、隐私操作流——**这些概念与 Honcho 的 level/epistemic/source/evidence 高度同构**，说明 Hino 记忆模型起点不低。
- Hino 缺的是：分层归纳抽象（deductive/inductive/contradiction 的**后台整合阶段**）、惊讶度/优先级整合、多轮 agentic 召回（目前 Hino 检索是单轮规则+评分，`retrieval.rs`；Honcho 是工具循环），以及"更新值优先+删除旧观察"的知识更新闭环。
- Hino 的 `Epistemic::Uncertain/Hypothetical/Roleplay` 比 Honcho 的 4-level 更细，可视为互补。