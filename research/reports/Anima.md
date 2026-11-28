# Anima（AnimaLab/Anima）开源记忆系统深度研究报告

## 报告元数据

| 项 | 值 |
|---|---|
| 研究日期 | 2026-11-27 |
| 分支 | main |
| Commit Hash | `2eb746105cf5ce6d4a7d60a07e339d4ada9eaf48`（"Merge pull request #36 from AnimaLab/fix/build-warnings"） |
| 版本 | workspace 5 个 crate 均为 **0.4.0**（`Cargo.lock`）；能力概述见 `README.md` |
| 许可证 | **Apache-2.0**（根 `LICENSE` 文件） |

> 源码事实标注规则：文中所有"源码确认"结论均给出相对路径与行号，所属提交即本报告头部 Commit（仓库已 checkout 到该提交，故所有路径/行号均指该提交状态）。

---

## 1. 整体架构与模块职责

### 1.1 Workspace 结构

`Cargo.toml:2-8` 声明 5 个 crate 成员：

```toml
members = [
    "crates/anima-core",
    "crates/anima-db",
    "crates/anima-embed",
    "crates/anima-consolidate",
    "crates/anima-server",
]
```

职责划分（源码确认）：

| crate | 职责 | 关键文件 |
|---|---|---|
| **anima-core** | 纯数据模型与检索算法（无 IO）：`Memory` 结构、`Namespace`、`SearchMode`、混合打分子 `HybridScorer`、时间衰减 | `memory.rs`、`namespace.rs`、`search.rs`、`temporal.rs` |
| **anima-db** | SQLite 存储层：schema（含幂等迁移）、连接池、vec0/sqlite-vec 向量表、FTS5、稀疏向量倒排、CRUD/搜索/版本历史/校准观测 | `schema.rs`、`pool.rs`、`vector.rs`、`fts.rs`、`sparse.rs`、`store.rs`（7789 行） |
| **anima-embed** | Embedding 与重排：本地 ONNX（ort）+ tokenizers、稀疏头、远程 OpenAI 兼容 API、模型下载、阻塞调用 offload | `model.rs`、`openai.rs`、`reranker.rs`、`download.rs`、`offload.rs` |
| **anima-consolidate** | 记忆合并（LLM 决策 create/update/supersede/no_change）与 LLM HTTP 客户端（Ollama / OpenAI 兼容） | `consolidator.rs`、`actions.rs`、`prompts.rs`、`llm_client.rs` |
| **anima-server** | 服务端：axum REST API、web UI 静态托管、后台处理器（worker 队列）、briefing、skills、校准循环、保留循环、遥测 | `main.rs`、`app.rs`、`handlers.rs`（7060 行）、`processor.rs`（2952 行）、`briefing.rs`、`config.rs` |

另有三个非 Rust 部分：`web/`（React + Vite 管理界面）、`mcp/`（TypeScript MCP bridge，`mcp/package.json`）、`benchmarks/`（Python 评测脚本）。

### 1.2 进程内拓扑

`crates/anima-server/src/main.rs:37-290` 启动自检顺序：数据库 → 向量索引 → embedding 模型（含 smoke test）→ consolidation LLM（可选）→ reranker（可选）→ 后台 processor。应用状态集中放在 `AppState`（`app.rs:27-56`），路由在 `build_router`（`app.rs:136-281`）上，约 70 个 REST 端点。

---

## 2. 完整记忆生命周期

源码确认的全生命周期（每步都有对应实现）：

```
写入入口
  ├─ POST /api/v1/memories（+batch）          → handlers.rs:1071 / 1284
  ├─ POST /api/v1/working-memory → 提交        → handlers.rs:3020 / 3065
  ├─ /chat 的 memory_add 工具调用               → handlers.rs:4338
  └─ extract_and_store_facts（聊天记录提取）    → handlers.rs:5118

(1) 形成/写入
    - 去重：find_by_hash（content SHA-256，memory.rs:140-145，
      store.rs:2023-2040）→ 命中则返回 "deduplicated"
    - 合并决策（可选 LLM）：consolidator.decide → create/update/
      supersede/no_change（handlers.rs:1116-1229）
    - 落库：insert_with_sparse / insert_many（store.rs:1869-2021）
    - 身份线索抽取：ingest_identity_hints（handlers.rs:765）
    - 入队反思：enqueue_reflect_batched（handlers.rs:375-446，
      微批量 64 条/80ms 冲刷）

(2) 后台加工（processor.rs:529 起 run_worker 循环）
    Reflect（tier-2）→ 语义聚类（semantic_cluster）→ LLM 抽取原子事实
    → 置信度校准 → 批量嵌入+批量入库
    Deduce（tier-3）→ 至少 2 条 reflected → LLM 交叉推断 + causal_edges
    Induce（tier-4）→ ≥5 条事实 → 行为模式，写入源命名空间公共祖先
    Reconsolidate → 近重复/矛盾 supersede（should_supersede，Jaccard≥0.92）
    Retain → 周期性降 importance（默认 45/180 天阈值）

(3) 召回
    混合检索 + 多路扩展 + 可选重排（详见 §7/§8 调用链）

(4) 更新/纠错
    - PUT /memories/{id}  update_content（重嵌入，store.rs:2052-2094）
    - PATCH /memories/{id}/patch（store.rs:4152-4267）
    - POST /corrections  capture_correction：新建更正版 → 旧条目
      superseded + correction_events + contradiction_ledger
      + 校准反例（handlers.rs:2814-2982）
    - rollback /revisions（store.rs:4269-4372）

(5) 遗忘/删除
    soft_delete（status='deleted'，从 vec/FTS/sparse 摘除）→
    purge_deleted 硬删（store.rs:2143-2201, 549-556）
    工作记忆 TTL 过期 → expire_working_memories（默认 2h，handlers.rs:3028）
```

---

## 3. 核心数据结构（文件:行号）

### 3.1 `Memory`（内存模型，`crates/anima-core/src/memory.rs:47-76`）

```rust
pub struct Memory {
    pub id: String,            // ULID
    pub namespace: String,     // 层级命名空间
    pub content: String,
    pub metadata: Option<serde_json::Value>,  // 存 tier/confidence 等
    pub tags: Vec<String>,
    pub memory_type: String,   // "raw" / "reflected" / "deduced" / "induced" / "merged"...
    pub status: MemoryStatus,  // Active | Superseded | Deleted (memory.rs:20-45)
    pub created_at / updated_at / accessed_at: DateTime<Utc>,
    pub access_count: u64,
    pub importance: i32,       // 1-10，默认 5
    pub episode_id: Option<String>,   // 会话期分组（episodic）
    pub event_date: Option<String>,   // 事件实际日期（一级索引列）
    pub hash: String,          // 归一化内容的 SHA-256
    pub category: String,      // identity/preference/environment/routine/task/inferred/general + 自定义
    pub confidence: f64,       // 0-1，按 source 定默认值: memory.rs:126-137
    pub source: String,        // user_stated/agent_observed/inferred/promoted/reflected/deduced/induced
}
```

默认置信度：`user_stated=1.0, promoted=0.8, agent_observed=0.7, reflected=0.6, deduced=0.5, induced=0.5`（`memory.rs:126-137`；README 同名表格 README.md:365-372 一致）。

### 3.2 内建类别衰减率（`memory.rs:7-18`）

| category | lambda（每小时的指数衰减率） | 半衰期 |
|---|---|---|
| identity | 0.00001 | ~2888 天 |
| preference | 0.0001 | ~289 天 |
| environment | 0.0005 | ~58 天 |
| routine | 0.0003 | ~96 天 |
| task | 0.005 | ~5.8 天 |
| inferred / general | 0.001 | ~29 天 |

### 3.3 `SparseVector`（`anima-embed/src/lib.rs:9-51`）

BGE-M3 稀疏头的输出：`Vec<(u32 token_id, f32 weight)>`，二进制编码 `[u32 count][(u32,f32) × count]`，默认 100-300 条。

---

## 4. 关键算法及具体实现

### 4.1 混合打分 `HybridScorer::fuse`（`crates/anima-core/src/search.rs:135-217`）

尽管名字里有 RRF，**实际实现不是 Reciprocal Rank Fusion**，而是"加权原始分融合"：源码注释自述 `Multi-signal fusion: weighted raw-score combination`（search.rs:158-160）。

- 单一信号源时直接用原始分（`score_single_source`，search.rs:221-263）。
- 多路时：向量相似度（已 [0,1]）直接用；BM25 与稀疏分按批次最大归一化到 [0,1]，再按 `weight_vector / weight_sparse / weight_keyword` 加权求和（search.rs:161-199，sparse 权重为 0 或空时对 vector/keyword 重新归一化）。
- 时间衰减：`final = raw * (1 - temporal_weight + temporal_weight * decay)`（`temporal.rs:17-19`），`decay = exp(-lambda * age_hours)`（`temporal.rs:7-9`）。
- 后处理加分（`apply_boosts`，search.rs:279-330）：访问频率 `0.02*ln(1+count)`、importance `0.03*(imp-5)/5`、tier 加成 `tier_boost*(tier-1)/2`（tier2=+0.025、tier3=+0.05，默认 tier_boost=0.05 见 config.default.toml）。全部加法、clamp [0,1]。

注意：配置里的 `rrf_k = 60.0`（config.default.toml）在 `fuse` 中未参与计算（该字段保留但未使用——`ScorerConfig.rrf_k` 存在，`search.rs:30`，但 fuse 全文未引用它；这是源码事实，文档 README.md:380 也写的是"weighted sum"）。

### 4.2 语义聚类（反射的分组，`processor.rs:1119-1176`）

- 贪婪质心法：余弦相似度 ≥ 0.60 归一组，组上限 10 条（`CLUSTER_THRESHOLD=0.60`、`MAX_CLUSTER_SIZE=10`）。
- 嵌入失败则单条成组。

### 4.3 近重复判定 `should_supersede`（`processor.rs:1256-1273`）

归一化（小写 + 非字母数字转空格）后完全相等 → 替换；否则 token Jaccard ≥ 0.92 且长度差 ≤16 且双方长度 ≥24 → 替换。

### 4.4 内容长度折扣（`store.rs:2599-2611`）

短记忆（<20 词）按 `0.5 + 0.5 * len/20` 线性打折扣，抑制短反射事实挤占长原始记忆。

### 4.5 置信度校准（`store.rs:3510-3544`）

`calibrated = slope * raw + intercept`（线性回归，存于 `calibration_models` 表），样本 <50 时按 `samples/50` 比例与原始分混合。校准观测由处理器各阶段（Extraction/Deduction/Induction）记录，用户纠错也会写入反例（handlers.rs:2937-2966）。校准模型每 300 秒重算（main.rs:490-535），并可用 `compute_optimal_hybrid_weights` 从检索观测自动调 vector/keyword 权重（>5% 变化才更新，main.rs:510-533）。

> 技术推断：整体上是一个"predict-calibrate"式的在线反馈闭环，但注意**检索校准现被禁用**（store.rs:2591-2597 注释掉：线性模型把分数压到 [0.50,0.70] 破坏区分度，需重新训练才启用）——这是源码明确注释的事实。

### 4.6 图检索增强（`store.rs:2572-2589`）

对 top-8 候选，查找 `causal_edges`（cause/effect/supersession 等），因果语气查询（"why/because/cause/reason..."，`is_causal_query` store.rs:2624-2643）全量加分，否则 ×0.3。

---

## 5. 数据库与索引设计（重点）

### 5.1 SQLite + WAL + 单写多读

- `PRAGMA journal_mode=WAL; foreign_keys=ON; busy_timeout=5000`（`schema.rs:19-21`）。
- `DbPool`：**单个 writer 连接（tokio Mutex）+ 按需新建只读连接**（`pool.rs:23-90`）；只读连接 `SQLITE_OPEN_READ_ONLY | NO_MUTEX`。
- `rusqlite 0.32` 用 `bundled` + `vtab` 特性（Cargo.toml:23）；sqlite-vec `0.1.7-alpha.10`（Cargo.lock；Cargo.toml 声明 `0.1.7-alpha.2`，lock 实际解析到 alpha.10）。

### 5.2 记忆主表（`schema.rs:26-45` + 幂等迁移）

`memories` 列：id(PK, TEXT), namespace, content, metadata(TEXT JSON), **embedding BLOB（f32 原始向量）**, status, 时间戳 ×3, access_count, hash, tags(JSON), memory_type, importance, episode_id, **event_date（索引）**, category, confidence, source（后 9 列由 `ALTER TABLE ... .ok()` 的幂等迁移加列，schema.rs:48-113）。

索引：namespace、status、`(namespace, hash)`、created_at、memory_type、`(namespace, episode_id)`、`(namespace, event_date)`、`(namespace, category)`（schema.rs:40-43, 63, 78, 87, 112）。

### 5.3 向量存储：sqlite-vec `vec0` 虚拟表 + int8 量化

- **查询用表** `vec_memories`：`CREATE VIRTUAL TABLE vec_memories USING vec0(memory_id TEXT PRIMARY KEY, embedding int8[{dimension}], namespace TEXT)`（`vector.rs:33-38`）。
- **来源真相表** `memory_vectors(memory_id, vector_name, embedding f32 BLOB, namespace)`（schema.rs:487-496，主键 (memory_id, vector_name)，FK ON DELETE CASCADE）——重新索引从它重建（`force_reindex_named` vector.rs:418-468）。
- 量化：`i8 = round(f32 * 127).clamp(-128,127)`（`crates/anima-db/src/quantize.rs:7-21`；注意该文件位于 anima-db crate 而非 anima-embed），写入用 `vec_int8()`。
- 距离换算：sqlite-vec 在 int8 上算 L2，除以 `INT8_DISTANCE_SCALE=127.0` 还原到 [0,2]，再 `similarity = 1.0 - dist/2`（`vector.rs:200-234, 2307`）。
- 检索：`WHERE embedding MATCH vec_int8(?1) AND k=?2 AND namespace=?3 ORDER BY distance`（vector.rs:216-223）。
- 命名向量：`[[vectors]]` 配置可为每条记忆存多个向量（如 content + summary），各建一张 `vec_{name}` 表，查询时按权重混合（`blend_named_vectors` search.rs:337-371），并按查询启发式调权重（短事实问题→summary×1.5、长查询→content×1.3、疑问句→summary×1.2，`adjust_vector_weights` search.rs:375-421）。

> 源码事实：**不是 sqlite-vss，也不是 vec0 之外的 SQLite 官方向量扩展**——用的是独立的 sqlite-vec（Alex Garcia）0.1.7-alpha 系列。

### 5.4 FTS5 全文检索（`fts.rs`，schema.rs:136-143）

```sql
CREATE VIRTUAL TABLE fts_memories USING fts5(
    memory_id UNINDEXED, namespace UNINDEXED, content,
    tokenize='porter unicode61');
```

查询 = FTS5 `MATCH ?1` JOIN memories 过滤 namespace 树（`GLOB ?1 || '/*'`）与 status='active'，取 `-rank`（negated BM25）；查询串先停用词过滤 + 逐词加引号防语法注入（`sanitize_fts_query` fts.rs:82-106）。注意：**FTS5 索引重建不随迁移自动发生**——写路径同步维护（insert/update/delete 各点都同步增删 FTS 行）。

### 5.5 稀疏向量：倒排 postings（`schema.rs:445-461`, `sparse.rs`）

- `sparse_vectors(memory_id PK, vector BLOB)` 存原始稀疏向量。
- **`sparse_postings(namespace, token_id, memory_id, weight) WITHOUT ROWID`** 倒排表，PK=(namespace, token_id, memory_id)。
- 检索：`WHERE namespace=? AND token_id IN (...)` 拉出交集，按 query_weight × doc_weight 累加 dot-product 排序（`search_sparse` sparse.rs:61-109；树范围版 `search_sparse_in_tree` sparse.rs:113-159）。

### 5.6 审计/演化表（schema.rs:146-439）

- `calibration_observations` / `calibration_models` / `calibration_bins` —— 校准闭环。
- `correction_events`、`contradiction_ledger` —— 纠错与矛盾台账。
- `causal_edges`、`state_transitions` —— 记忆图。
- **`claim_revisions`（每条记忆全量版本历史，含 embedding BLOB）**、`procedure_revisions`、`memory_audit_log`、`identity_entities` / `identity_aliases`、`working_memories`、`plan_traces` + checkpoints + recovery_branches + bindings、`processor_log`。

### 5.7 版本管理方式（回答"覆写还是版本化"）

**两者皆有**：主表覆写（UPDATE content/embedding），但每次写操作先在 `claim_revisions` 里快照完整旧状态（`snapshot_claim_revision_sync` store.rs:4046-4110，含 embedding、metadata、tags、status、superseded_by、actor、reason、provenance），version number 自增；支持 `patch`（store.rs:4152-4267）与 **`rollback`（恢复某版本 + 再快照一条 rollback 记录）**（store.rs:4269-4372），merge 时源记忆转 superseded 并留 revision（store.rs:4374-4505）。

---

## 6. 模型调用策略（本地 vs 远程）

### 6.1 Embedding：本地 ONNX（默认）或远程 API

- **本地**：`backend = "local"`（默认）。`EmbeddingModel`（`anima-embed/src/model.rs:98-152`）用 **onnxruntime（ort 2.0.0-rc.12，`with_intra_threads(2)`，GraphOptimizationLevel::Level3）** + HuggingFace **tokenizers 0.20.4（onig 特性）** 跑 ONNX 模型。默认模型 **BGE-M3（1024 维，mean pooling, `config.default.toml`）**；备选 Qwen3-Embedding-0.6B（512 维，last_token + query instruction，config 注释里给了完整配置）。
- pooling：mean / last_token 两种手工实现（`mean_pool` model.rs:450-474；`last_token_pool` model.rs:476-496）；输出可能已带 pooling 头（2D 输出直接使用，model.rs:312-334）；支持 Qwen3 这类 decoder 型 ONNX（动态拼 `past_key_values` 零张量，model.rs:268-292）。
- **远程**：`backend="openai"|"openai_compat"` 走 `OpenAiEmbedder`（openai.rs:62-201），POST `/embeddings`，批量 64 条一次；Matryoshka 模型发 `dimensions` 参数（可关）。
- **模型下载**：首次运行从 HF 拉 `model.onnx` + `tokenizer.json`（`download.rs:38-96`），自动探测 ONNX external-data 边车文件（`model.onnx.data`/`model.onnx_data`，字节搜索无需 protobuf，download.rs:108-120）并流式下载（`.part` 临时文件 + 原子改名，可断点不污染）。**models/ 目录仓库里只提交了 `models/bge-m3/sparse_linear.bin`（4104 字节，git ls-files 确认）**——这是 BGE-M3 稀疏头的权重 + bias（`scripts/extract_sparse_weights.py` 从 PyTorch checkpoint 导出：`[u32 count][f32×1024][f32 bias]`）。

### 6.2 稀疏向量：BGE-M3 稀疏头本地算

`compute_sparse`（model.rs:368-416）：每个非特殊 token（id>3）的 hidden state 与 `sparse_linear.bin` 的 1024 维权重点积 + bias，ReLU，同一 token 取 max；或直接从模型 `sparse_vecs` 输出读（model.rs:324-331, 431-448）。

### 6.3 LLM：全部走 HTTP，无本地推理

- `/ask`/`/chat` 与后台处理器都调 **Ollama `/api/generate`（format="json"）**或 **OpenAI 兼容 `/chat/completions`**（`llm_client.rs:196-371`），默认 Ollama `qwen3.5:4b`（config.default.toml）。**没有任何 ggml/candle/本地 LLM 推理代码**（源码确认：workspace 无 candle/llama.cpp 依赖）。
- 温度 0.2（后台）/ 0.0（ask 答案）；`ANIMA_LLM_MODE=mock` 时返回固定 JSON fixture（llm_client.rs:40-94），供离线测试。
- 多 provider profile：`[profiles]` + `[routing]` 让 ask/chat/processor/consolidation 各用不同端点（config.rs:78-125, 619-703）。
- 输出全部要求 JSON，解析时剥 ` 思考` 块、截 `{...}`（processor.rs:2031-2057 等）。

### 6.4 重排：本地 cross-encoder（默认）或远程 /rerank

- 本地：**bge-reranker-v2-m3 INT8（571 MB，config.default.toml 注明）**，`intra_threads(4)`，sigmoid 输出 [0,1]（`reranker.rs:118-318`）；长文档按 token 预算切窗（25% 重叠）逐块打分取 max（reranker.rs:189-236）。
- 远程：OpenAI 风格 `/rerank`（vLLM/TEI/Cohere/Jina/Voyage）（reranker.rs:60-114）。
- 接线：`/api/v1/memories/search` 里 top 命中分 >0.50 时跳过重排，否则对 top_n（默认 10）重排并叠加 0.03 关键词加成（handlers.rs:1734-1771）。

### 6.5 阻塞调用离场（`anima-embed/src/offload.rs`）

`OffloadingEmbedder` 把同步 ONNX 推理包进 `tokio::task::block_in_place`，避免占满异步 worker（main.rs:253-254 一律套用）；同类用途的 `block_on_outside_runtime`（openai.rs:18-28）在独立线程上 block_on，解决"runtime 内再起 runtime"panic。

---

## 7. 提示词与结构化输出设计（源码确认）

| 用途 | 模板位置 | 输出 schema | 关键约束 |
|---|---|---|---|
| 记忆合并（consolidation） | `anima-consolidate/src/prompts.rs:16-38` | `{action, target_id, merged_content, novel_content, reasoning}`，action ∈ create/update/supersede/no_change | "predict-calibrate"两步指令；no_change 仅当零新增细节 |
| 反射（事实抽取） | `processor.rs:1821-1861` | `{"facts":[{content,confidence,source_ids,corrections,event_date,location,category}]}` | 最多 12 条；置信度≥0.5；强制归因（谁做了什么）；禁元评论 |
| 演绎（跨事实推断） | `processor.rs:1863-1901` | `{"deductions":[{content,confidence,source_ids,reasoning,needs_confirmation,relation_type,cause_ids,effect_ids}]}` | ≥2 个源；confidence∈[0.5,0.9]；相对日期锚到源事实日期做算术 |
| 归纳（行为模式） | `processor.rs:1903-1924` | `{"patterns":[{content,confidence,source_ids,pattern_type}]}` | ≥3 个独立源；pattern_type ∈ personality_trait/behavioral_pattern/core_value/recurring_interest/relationship_pattern/lifestyle_habit；最多 6 条 |
| /ask 直接回答 | `crates/anima-server/src/prompts.rs:1-37` | 自由文本 1-3 句 | 只用记忆、保留精确细节、相对日期措辞、推断问题不许说"I don't know" |
| 聊天系统提示 | `handlers.rs:4085-4096`（preamble） | 文本 | 只在相关时引用记忆 |

所有 LLM 输出解析都做了容错：剥 thinking 块、找首个 `{`，用流式反序列化兜底（processor.rs:2048-2057）。

---

## 8. 记忆检索的完整调用链（/ask 与 /chat 共享）

源码确认的调用链（`run_ask_retrieval_pipeline` handlers.rs:1348-1548；`enriched_retrieval` handlers.rs:3900-4080 与之同构）：

1. **查询嵌入**：`embed_query_cached`（handlers.rs:325-357，256 条 LRU 缓存）→ `embed_query_with_sparse`（本地加 query_instruction + 稀疏头）。
2. **主混合检索**：`store.search`（store.rs:565-603 → `search_sync` store.rs:2233-2622）：
   - 候选上采样 `candidate_limit = limit*10`；
   - 向量路：每个命名向量 `vec0 MATCH`（int8）→ 相似度过滤 `min_vector_similarity`（默认 0.50）→ `blend_named_vectors` 混合 → **f32 精确复评 top `limit*5`**（从 `memory_vectors` 取原始 f32 算余弦，store.rs:2339-2369）→ 分数散布过滤 `min_score_spread`（默认 0）→ 短查询（≤2 字符）提高阈值 +0.10；
   - 关键词路：FTS5 BM25（candidate_limit）；
   - 稀疏路：倒排 dot（若 query_sparse 非空）；
   - 融合：加权原始分 + 指数时间衰减（fuse）；
   - 过滤：max_tier、event_date 区间、category；
   - 加分：access/importance/tier boost、confidence bonus（`0.03*(conf-0.7)`）、类别衰减校正、因果图加分、内容长度折扣。
3. **查询扩展**（零 LLM）：`extract_keyword_queries`（handlers.rs:549-617，停用词 + 实体/内容词启发式，至多 10 条）→ 每条再做混合检索合并。
4. **身份实体扩展**：`extract_candidate_entities`（handlers.rs:727-763，大写/非 ASCII 词）→ `resolve_identity` → 规范名再用 Keyword 模式搜（`{entity}` 和 `{entity} {topic}` 组合，handlers.rs:1435-1454）。
5. **合并去重**：每个 memory_id 取最高分，按内容去重，砍掉 <top×0.25 的结果。
6. **时间补充**：`detect_temporal_dates`（handlers.rs:622-725，"May 2023"/"in 2023"/"8 May 2023" 等）→ `find_by_date_range` 补 20 条。
7. **情节扩展**：收集结果中 episode_id（最多 3 个、每个 10 条）补上下文。
8. **实体链接检索**：`find_memories_by_entity_ids`（最多 30 条）。
9. **答案生成（/ask）**：`ASK_DIRECT_PROMPT` + 带日期前缀的上下文 → LLM；LLM 不可用 → `build_retrieval_only_answer` 降级（degraded=true）；"I don't know"且 top 分 >0.4 → 强制重试一次（handlers.rs:4930-4967）。
10. **回答附证**：`memories_referenced`、`needs_confirmation`（deduced 中的问题 + 身份歧义 + 低分不确定性，handlers.rs:4983-5008）、`conflicts`（追溯 contradiction_ledger，handlers.rs:5010-5039）。

braindump：工作记忆路径 `/api/v1/working-memory`（add_working_memory，TTL 默认 7200s）→ `/commit`（`commit_working_memory_sync` processor.rs:1275-1367：稳定词加分 / 不确定词减分，≥min_score 才提交为 tier-1 记忆并继续 Reflect→Deduce）。

---

## 9. 错误处理及异常恢复

1. **启动自检**（main.rs:91-290）：DB/向量索引/embedding/LLM/reranker 任一失败直接拒绝启动，错误信息带 domain（db/embedding/llm/reranker）。
2. **尽量降级而非崩溃**：LLM 不可用时 `/ask` 返回检索结果 + `degraded:true`（handlers.rs:4917-4924），`/chat` 返回 `safe_fallback_chat_reply`（handlers.rs:3824-3846）；consolidation LLM 失败默认 `create`（consolidator.rs:57-59）；reranker 失败回退原分数（handlers.rs:1766-1768）；稀疏权重缺失仅禁用 sparse（main.rs:204-220）。
3. **后台队列有界 + dead-letter**：`mpsc` 容量默认 1024，满/关时进死信队列（上限 2000 条内存，`record_dead_letter` processor.rs:442-456）；任务失败记录 `processor_log`（含错误文本）。
4. **优雅关停**：SIGINT/SIGTERM/Settings 重启 → 先 drain 后台队列（30s 超时）再退出（main.rs:610-663）。
5. **模型版本不匹配**：vec 维数不一致时不自动删表，返回 `DimensionMismatch`，服务照常起（旧维数继续检索），UI 提示手动 Re-index（vector.rs:22-24, 108-117; main.rs:144-150）。
6. **FTS/向量同步一致性**：所有写路径在**同一事务**里更新 memories + memory_vectors + vec0 + FTS + sparse + revisions（insert_memory_sync store.rs:1895-1956），避免索引漂移。
7. **外部调用超时上下文**：OpenAI 嵌入 `block_on_outside_runtime` 用独立线程防 worker 饿死（openai.rs:18-28）；query embedding 有 LRU 缓存。
8. **输入防护**：`is_likely_noisy_or_adversarial_input`（handlers.rs:3848-3889，>16KB、重复字符 ≥30、字母比 <10%、唯一词比 <15% 即拒）；元数据/内容 `redact_sensitive_text`（handlers.rs:877-950，邮箱/SSN/API key/信用卡正则）。
9. **安全**：API key 存 SHA-256 摘要 + 常数时间比较（auth.rs:73-89）；无 key 仅限 loopback 绑定且校验 Host（DNS rebinding 防护，auth.rs:143-178）；CORS 默认全关闭；namespace ACL（app.rs:358-445）。

---

## 10. 实际技术优势与局限

### 10.1 源码确认的事实

- **单文件 SQLite + WAL**，一个 writer + 按需 reader 连接池（pool.rs:23-90）。
- **纯本地方案**：embedding（ONNX/ort）与 rerank（ONNX cross-encoder）都本地跑；LLM 可选（Ollama/OpenAI 兼容），无 LLM 也能完成存储/检索（README.md:42-43）。
- 向量相似度走 **INT8 量化 L2**（`crates/anima-db/src/quantize.rs`），比 f32 省 4 倍空间；f32 原始向量另存内存表 `memory_vectors` 用于精确复评与重索引。
- **完整审计链**：claim_revisions + memory_audit_log + contradiction_ledger + correction_events + processor_log 全落 SQLite（schema.rs:146-310, 464-483）。
- 后台处理器：有界队列、并发 2（LLM）/批量嵌入、dead-letter、processor_log（含 token 用量与耗时）。
- 校准系统：observation → 线性模型 → `calibrate_confidence` 各阶段应用；混合权重 auto-tune（main.rs:489-535）。

### 10.2 官方文档声明（README/docs，未在本轮运行时复测）

- README.md:83：首次运行下载 BGE-M3 + bge-reranker-v2-m3（**571 MB**）。
- README.md:406-408：重排跳过时约 55 ms，歧义查询约 200 ms。
- README.md:214：briefing "built without an LLM in a few milliseconds"。
- README.md:491-499：LoCoMo 87.7%（Qwen3.5-27B）/ 86.0%（qwen3-32b）/ conv-26 93.4%。
- README.md:505：LongMemEval 无已发布分数。

### 10.3 技术推断（非源码直接断言，需注意）

- **资源占用特征（推断，基于源码结构）**：常驻开销 = ONNX Runtime 加载 BGE-M3（1024d int8 或 fp32）+ 可选 571MB int8 reranker，每个 ORT session 保持常驻；进程默认 `intra_threads(2)`（embedding）/`4`（reranker），加上 tokio 多线程 runtime。Rust + rusqlite 无 GC，内存增长主要来自模型权重与队列/dead-letter；DB 文件为 WAL 单文件。**仓库无内存/CPU 基准数值**，实测值须自行测量，勿引用文档外的数字。
- **中文检索**：FTS5 分词用 `porter unicode61`，对中文按字符丢进 FTS（unicode61 把 CJK 整串当一个 token 的退化情况常见）；向量+稀疏路径对中文仍有效。中文**并非一等公民**（无 jieba/停用词只覆盖英文，fts.rs STOPWORDS 全英文）——对 Hino（中文场景）是关键评估点。
- **写放大**：每次 update/patch/delete/merge 都写一条含 embedding blob 的 claim_revision 快照 + 审计日志；高频纠错会产生可观冗余。
- **query-time 每次都要读原始 f32 复评**（store.rs:2339-2369）：候选越多越贵，但换来 int8 粗糙度补偿。
- **SQLite 单写者**：高并发写入会排队（tokio Mutex + busy_timeout），个人助手场景足够。

### 10.4 局限（源码可见）

- 检索校准被显式禁用（store.rs:2591-2597 注释）。
- `rrf_k` 配置当前未参与打分（fuse 未引用，见 §4.1）——配置项名不准。
- FTS5 无自动 external content 同步（每次手工三表同写，存在遗漏风险，如 `merge_memories_sync` 只插了两张表外的 vec）。
- 全文索引中文分词弱（unicode61 + porter 面向英文）。
- mcp/ 的 TypeScript bridge 是独立实现（`mcp/src/index.ts` 15 个工具），需与 Rust 端 `anima-server mcp`（cli/mcp.rs）两份实现保持同步。
- Telemetry **默认开启**（config.default.toml `enabled = true`），上报模型名/记忆数/OS/特性开关（README.md:529-544；telemetry.rs）。

---

## 11. 测试体系及公开评测结果

### 11.1 单元/集成测试（源码确认计数）

全 workspace 约 **210+ 个测试**，按文件分布（`#[test]`/`#[tokio::test]` 统计）：

- anima-core/search.rs：39（混合打分、时间衰减、加权数学）；temporal.rs：11；memory.rs：3；namespace.rs：5。
- anima-db：store.rs 26、quantize.rs 6、sparse.rs 4、vector.rs 4（含 float→int8 迁移、事务内删除）、fts.rs 4、skills.rs 4、schema.rs 2。
- anima-embed：openai.rs 6（mock server 回归 v0.3.0 runtime panic）、download.rs 4、offload.rs 4（worker 饿死回归）、reranker.rs 3、lib.rs 2、model.rs 1。
- anima-server：handlers.rs 19、briefing.rs 11（同主题折叠/矛盾可见性/预算）、connect.rs 15（harness 配置幂等）、mcp.rs 8、updates.rs 6、setup.rs 6、service.rs 5、auth.rs 4、processor.rs 3 等。

测试重点：检索打分数学、事务一致性、迁移幂等性、LLM 输出解析容错、安全（Host/API key/CORS）。

### 11.2 公开评测（仅仓库内真实存在的文档）

**LoCoMo**（benchmarks/locomo/，全部真实数字，文档原样引用）：

- 全数据集 10 段对话 1540 题，最高准确率 **87.73%**（REPORT 汇编为 86.0%/0.864 judge 分；FULL-RUNS.md:12-35 为 87.73%/0.8412，Answer/Judge 均 Qwen3.5-27B，search-limit=50）：single-hop 86.88%、multi-hop 84.11%、**temporal 54.17%（最弱）**、open-domain 93.22%。
- 单会话 conv-26 152 题 **93.4%**（RESULTS.md:6-12，含 graph retrieval 的 v30）。5 类含 adversarial 时为 84.9%（adversarial 57.4%，RESULTS.md:81-93）。
- 消融（RESULTS.md:95-115）：反射 +0.7pp；graph retrieval +7.2pp、multi-hop +13.5pp；Qwen3-Emb-0.6B > BGE-M3（v27 vs v26）；judge 模型影响 ±19pt（v12/v13）——文档明示"不同 judge/规模不可直接比较"。
- 失败分析（REPORT.md:107-139）：temporal 类 30% 错误率，主因外部世界知识缺口（~9）、LLM 过度保守（~6）、检索漏召回（~8）、生成矛盾（~5）。

**LongMemEval**：仅评测 harness（benchmarks/longmemeval/run.py，500 题 ~40 会话，ICLR 2025 数据集），**无已发布分数**（README.md:505）。

> 未在源码中发现任何独立 benchmark 二进制或 precomputed storage/retrieval 延迟数据；不要引用仓库外的数字。

---

## 12. 部署方式与依赖

### 12.1 部署形态（源码确认）

- **本地服务进程**（默认）：`anima-server [config.toml]`，默认绑定 `127.0.0.1:3000`，同端口提供 REST + web UI + 静态包（app.rs:140）。
- **MCP server**：Rust 原生 `anima-server mcp`（stdio，JSON-RPC 2.0，`cli/mcp.rs:25-46`）与 TypeScript bridge（`mcp/`，需 ANIMA_BASE_URL 连 HTTP）。
- **CLI 集成**：`connect claude/codex/cursor/hermes/all` 写入 CLAUDE.md/AGENTS.md/技能并注册 MCP（cli/connect.rs）；`export/import`（JSON 无 embedding，或 `--full` SQLite 快照）、`recall`、`skills`。
- **系统服务**：`--install` 跨平台自装——Linux systemd（service.rs:36-96）、macOS launchd（service.rs:170-232）、Windows 计划任务（无管理员、conhost headless，service.rs:327-349）；模板在 service/。
- **Docker**：Dockerfile 绑定 0.0.0.0（必须 API key，README.md:455-464）。
- **进程内/嵌入**：**不提供库式嵌入**——必须起独立进程（MCP/HTTP 客户端形态；这是与"lib 嵌入"方案的关键差异）。

### 12.2 依赖清单（Cargo.toml:11-49 + Cargo.lock）

- 运行时：tokio、axum 0.8、rusqlite 0.32(bundled,vtab)、**sqlite-vec 0.1.7**、**ort 2.0.0-rc.12（download-binaries, ndarray）**、ndarray 0.17、**tokenizers 0.20（onig）**、reqwest 0.12(rustls)、serde/serde_json、chrono、ulid、sha2、thiserror、anyhow、tracing(+subscriber json)、toml、async-trait、uuid、dotenvy、tower-http。
- 明确**没有**：fastembed、sqlite-vss、candle、ggml、llama.cpp 绑定、huggingface_hub（Rust 侧下载是自写 HTTP）——这些是识别"本地推理栈"时的反例。
- 外部运行时（非源码依赖）：Ollama 或任何 OpenAI 兼容端点（LLM）；首次运行需联网下载 embedding/reranker ONNX（此后离线可用）。

---

## 13. 许可证及代码复用条件（Apache-2.0）

- 根 `LICENSE` 为 Apache License 2.0（README.md:546-548 同声明）。
- Apache-2.0 允许商业使用、修改、分发、再许可（保持版权声明 + NOTICE 若存在）；本仓库未见独立 NOTICE 文件（源码确认：根目录仅 LICENSE）。
- 子系统注意：sqlite-vec（Apache-2.0/MIT 类许可）、onnxruntime（MIT）、tokenizers/HF（Apache-2.0）均为宽松许可，无传染性 copyleft 组件（源码依赖面确认）。
- 数据面：benchmark 数据集不随仓库分发（DATASETS.md：LoCoMo 来自 snap-research/locomo，LongMemEval 来自 HF），模型权重从 HF 下载，不随仓库分发。

---

## 14. 对 Hino（私人 AI 聊天助手）长期记忆系统的潜在参考价值

### 14.1 可直接借鉴（源码级）

1. **SQLite 单文件 + WAL + 单写多读**：rustqlite bundled + sqlite-vec vec0（INT8 4 倍压缩）+ FTS5 + 自建稀疏倒排，五路索引（向量/f32 复评/FTS/稀疏/时间）在**一个文件**里共存——Hino 若要"记忆零运维"，这是现成的成熟蓝本（anima-db 整个 crate 约 34K 行 Rust，可直接移植）。
2. **写路径事务同步五表**：memories + memory_vectors + vec0 + fts + sparse + revisions 同事务提交，杜绝索引漂移——任何记忆系统都应照此做。
3. **可审计的覆写 + 版本化**：`claim_revisions` 全量快照 + `superseded_by` 链接 + `contradiction_ledger`，纠错不丢历史、可回滚——Hino 若担心"AI 乱改记忆"，这套机制直接可用。
4. **置信度 + 校准闭环**：source 默认置信度（user_stated=1.0 … induced=0.5）+ observation→线性回归校准 + 纠错记反例——把"这条记忆可信吗"变成可学习的数字（注意：检索校准当前被作者自己禁用，说明校准需谨慎设计）。
5. **零 LLM 也能跑的检索管线**：/(ask) 的 keyword/entity/temporal/episode 多路扩展全部启发式实现，不依赖 LLM——低成本高召回。
6. **后台处理器工程化**：有界队列 + 语义聚类（余弦≥0.60 上限 10）+ 批量嵌入 + dead-letter + processor_log——"反思记忆"写成有背压的后台管道而非同步阻塞。
7. **briefing 无 LLM 字符预算压缩**（briefing.rs：standing_rank + 同主题折叠 + budget fit）——Hino 的"开场白/会话注入"可直接复刻。

### 14.2 需要注意的差异/坑（对照 Hino 场景）

- **中文检索短板**：FTS5 porter+unicode61、停用词全英文、无中文分词——中文记忆的关键词召回会差，Hino 若抄这层需换 jieba/结巴切词或全靠向量+稀疏。
- **LLM 是外部服务**：reflection/deduction/consolidation 全走 Ollama/OpenAI 兼容 HTTP；本地 LLM 需自行配 Ollama（默认 qwen3.5:4b）。Hino 若要求全离线 LLM，需另接本地推理栈。
- **模型下载依赖 **HF**（BGE-M3 ~4xxMB? / reranker 571MB）**：国内网络需代理或改源；bge-m3-onnx 仓库为 aapot 镜像（config.default.toml）。
- **query 时 f32 复评开销**：候选×5 的余弦重算，记忆量大时是热点，可考虑只对 top-N 复评。
- **Telemetry 默认开**：若要隐私，需显式 `enabled = false`。
- **写放大**：每次变更一条含 embedding 的全量快照；高频更新场景（如训练时）需斟酌保留策略。
- 版本：仓库当前 0.4.0/API 均在演进中（HEAD 还在合并 build-warnings PR），依赖锁 0.1.7-alpha 的 sqlite-vec 属 alpha 品质，Hino 移植时应锁版本并做回归。

### 14.3 一句话结论

Anima 是目前少见的"**Rust + SQLite 全家桶本地记忆服务器**"实现，其最有价值的资产不是模型而是**工程骨架**：事务化多索引写入、可回滚版本历史、置信度校准闭环、有背压的后台记忆加工流水线、无 LLM 也能跑的混合检索——对 Hino 的长期记忆子系统是高质量参考蓝本；短板（中文 FTS、必需外部 LLM、HF 模型源）需要 Hino 按自身场景替换。

---

## 附：关键文件速查（路径 → 对应章节）

| 文件 | 章节 |
|---|---|
| `Cargo.toml` / `Cargo.lock` | §1.1, §6, §12.2 |
| `crates/anima-core/src/memory.rs` | §3.1, §3.2 |
| `crates/anima-core/src/search.rs` | §4.1 |
| `crates/anima-core/src/temporal.rs` | §4.1 |
| `crates/anima-db/src/schema.rs` | §5 |
| `crates/anima-db/src/vector.rs` / `quantize.rs` / `fts.rs` / `sparse.rs` | §5.3-5.5 |
| `crates/anima-db/src/store.rs` | §4.3-4.5, §5.7, §8, §9 |
| `crates/anima-db/src/pool.rs` | §5.1 |
| `crates/anima-embed/src/model.rs` / `openai.rs` / `reranker.rs` / `download.rs` / `offload.rs` / `lib.rs` | §6, §9 |
| `crates/anima-consolidate/src/*` | §6.3, §7 |
| `crates/anima-server/src/main.rs` / `app.rs` / `handlers.rs` / `processor.rs` / `briefing.rs` / `config.rs` / `auth.rs` / `setup.rs` | §1, §2, §6-§9, §12 |
| `crates/anima-server/src/cli/mcp.rs` + `mcp/src/index.ts` | §12.1 |
| `benchmarks/locomo/*`、`benchmarks/longmemeval/run.py`、`DATASETS.md` | §11 |
| `scripts/extract_sparse_weights.py`、`models/bge-m3/sparse_linear.bin` | §6.1 |
| `config.default.toml`、`README.md` | 全文对照 |

（本报告所有"源码确认"结论均基于 commit 2eb74610 的工作区文件；"官方文档声明"与"技术推断"已在正文显式标注。）