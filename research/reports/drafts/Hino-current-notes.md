# Hino 现有记忆系统源码调研笔记（只读）

> 本文档是 Summary.md 的输入材料，记录对 Hino 现有记忆系统的**只读**源码调研结论。
> Hino 项目根：`D:\hino-ai-chat-main\hino-ai-chat-main`；记忆系统位于 `src-tauri/src/memory/`（Rust，SQLite 本地架构）。
> 调研日期：2026-11-27。此笔记仅用于对照参考项目，不构成架构决策。

## 0. 总体印象（先给结论）

Hino 的记忆系统**起点相当高**，已具备：记忆分层（fact/episode）、认识论状态（asserted/plan/uncertain/hypothetical/roleplay）、生命周期状态（active/superseded/pending/invalid/forgotten）、版本与修订（revision）、来源证据引用（evidence_quote + message 绑定 + support 分级）、事件时间与有效期（occurred_* / valid_*）、时间失效机制、人工确认与隐私流、日常预算、后台任务队列提取。**不是从零开始的项目**。

主要短板（待 Summary 与其他项目对比后确认）：
1. **无向量语义检索**——纯词汇检索（FTS5 bm25 + instr + 中文分词），无 embedding，语义泛化能力受限。
2. **无高阶抽象层**——提取是"单层"（直接事实+episode），没有 Honcho 式 deductive/inductive 演绎归纳或 Graphiti 式知识图谱。
3. **无 agentic 多轮召回**——检索是单轮规则评分（retrieval.rs），不是工具循环。
4. **无惊讶度/优先级整合**——后台整理触发以"轮数阈值或 24h"为准，无内容级优先级。

## 1. 文件与行号索引（Hino 记忆模块总览）

`src-tauri/src/memory/`（全部只读调研）：
- `mod.rs`（30 行）：模块声明 + `content_digest()` 导出。
- `types.rs`（311 行）：**核心数据结构**（见 §3）。
- `store.rs`（~480 行）：SQLite 存储层；`MemoryStore`、`versions()`、`inspect()`、`sources()`、`check_draft()`、`validate_insert()`、`commit()`、`insert()`。关键 SQL：memory_items 写入（store.rs:435）、冲突检测 `content_fingerprint AND status='active'`（store.rs:422、425）。
- `retrieval.rs`（203 行）：`MemoryRetriever::search()`（11-202 行）——**全文检索 + 规则评分**（见 §4）。
- `policy.rs`（249 行）：`UpdatePolicy::validate()`（45-70 行）——proposal 结构/来源验证、`validate_inner`（71-249 行）：协议版本检查、content 长短、sources 数量（1-16）、evidence_quote 与用户消息绑定、角色验证（仅 user 可作 evidence）。
- `executor.rs`（166 行）：`MemoryExecutor` trait（124-132 行）；**`ORGANIZE_PROMPT`**（133-136 行，完整提取协议文本，见 §5）；`MemoryProposal`/`MemoryChange`/`ChangeAction`/`ChangeReason`/`TimeField`/`TimeEvidence`（41-73 行）；`MEMORY_PROTOCOL_VERSION = 2`（74 行）；`wire_messages()`（138-155 行）。
- `jobs.rs`（876 行）：**后台提取任务系统**（见 §6）：`enqueue_memory_jobs()`（209-241 行）、`enqueue_range()`（242-378 行）、`collect_organizer_candidates()`（379 行）、`claim_memory_job()`（416 行）、`validate_memory_job()`（527 行）、`reserve_memory_attempt()`（612 行）、`commit_memory_job()`（751 行）、`recover_memory_jobs()`（696 行）、`retry_memory_job()`（705 行）。
- `control.rs`（600 行）：**中文意图解析** `parse_memory_control()`（54-104 行，前缀表：不要再记住/纠正之前的记忆/我刚才说错了/更新记忆/记住/忘记）、`vague()`（105-123 行，模糊宾语拒绝）、`nature()`（124-142 行，keyword→Epistemic 推断：扮演→Roleplay、假如→Hypothetical、可能→Uncertain、计划→Plan、否则 Asserted）；`ControlCandidate`/`ControlOperation`/`ControlResolution`（8-52 行）。
- `time_evidence.rs`（161 行）：**字段级时间归一化** `normalize()`（68-160 行）：把 RFC3339 值绑定到 time_evidence 中的消息+表达式；`parse()`（18-45 行）解析相对日（今天/昨天/明天/前天/后天，基于 recorded_at 本地时区）；**区间一致性**（起点>终点则两端清空，107-116 行）；推导 time_precision（unknown/day/instant）与 time_zone（137-151 行）。
- `history.rs`（~540 行）：消息历史分块与索引（chunk 64-char stride、`history_fts`、generation 管理）、`history_eligible`、`INSERT OR IGNORE INTO history_work`（287 行）确定哪些消息需要重建索引块。
- `index.rs`（~150 行）：`memory_fts`（FTS5）增量维护：批量取 dirty=1 行（83 行）→ 删除旧行（88 行）→ 插入 `(rowid,scope,tokens)`（90 行）→ 清零 dirty（98 行）；`sync_memory_index()` 全量重建路径（117-120 行）。
- `privacy.rs`（~700 行）：隐私操作状态机（Locating→AwaitingConfirmation→…）、block/删除证据链、`content_fingerprint` 一致性、`manual_lock`/`origin='confirmed'`（privacy.rs:527, 548）、forgotten 状态设置（privacy.rs:402）。
- `scheduler.rs`（~160 行）：`ApiMemoryExecutor`——在 API 进程内异步执行记忆提取（`execute()`，106 行）；任务失败/恢复处理。
- `commands.rs` / `control_commands.rs` / `history_commands.rs` / `job_commands.rs`：Tauri command 层。
- 相关周边：`src-tauri/src/migrations.rs`（数据库迁移，Snapshot/升级回滚）、`src-tauri/src/dispatch.rs`（模型调用后的 proposal 解析，dispatch.rs:109：JSON 解析失败→InvalidProposal）。

## 2. 数据库表结构（从 SQL 反推）

- `memory_items`：id, bot_id, kind(fact/episode), content, status(active/superseded/pending/invalid/forgotten), epistemic(asserted/plan/uncertain/hypothetical/roleplay), topic_key, content_fingerprint, revision, manual_lock, created_at, updated_at, occurred_start, occurred_end, time_precision, time_zone, valid_from, valid_to, created_revision, origin(manual/automatic/confirmed), supersedes_id, row_id。写入 SQL 见 store.rs:435。
- `memory_sources`：记忆↔来源消息关系（SourceRef 含 source_ref/source_kind/live_message_id/conversation_ref/source_time/support/state，types.rs:269-277）。
- `memory_rules` / `bot_memory_state`（含 auto_from_seq、paused_reason）/ `memory_jobs`（pending/running/retry_wait/paused 状态）/ `memory_progress`（consumed_seq per conversation+lane）/ `memory_attempts`（配额记账）/ `message_ai_state`（evidence_allowed 标志、revision）/ `message_context_links` / `memory_controls` / `memory_restore_grants` / `memory_settings`（enabled、model_entry_id）/ `memory_daily_budget` / `memory_backfill_consent` / `search_documents`（FTS 布隆：doc_rowid/source_id/source_revision/chunk_index/char_offset/char_length/generation/dirty/kind）/ `memory_fts`（FTS5：rowid/scope/tokens）/ `history_fts` / `history_work` / `history_eligible` / `source_dependency_edges`（记忆↔消息依赖，供删除级联）；版本 v3 起加入（migrations.rs:56-69），v6 加 settings/budget/consent，v7 加 controls/restore。

## 3. 核心数据结构（types.rs）

- `MemoryKind`：Fact / Episode（34-39 行）。
- `Epistemic`：Asserted / Plan / Uncertain / Hypothetical / Roleplay（40-48 行）——**认识论层次**，比 Honcho/Graphiti 都细。
- `MemoryStatus`：Active / Superseded / Pending / Invalid / Forgotten（49-57 行）——含 pending（待用户确认）与 forgotten（被遗忘）**生命周期完整**。
- `MemoryDraft`（104-136 行）：kind/content/epistemic/topic_key/occurred_start/occurred_end/time_precision/time_zone/valid_from/valid_to/sources/algorithm_version；`MemoryDraft::fact()`（120-135 行）。
- `MemoryItem`（137-166 行）：实体态 + revision + manual_lock + origin + algorithm_version；`reference()`（160-165 行）。
- `UserMutation`（196-235 行）：Restore/ConfirmRemember/CorrectSource/Transition/Add/Correct/Delete/RemoveSource——用户可执行的变更。
- `PendingPrivacyOperation`（236-244 行）、`ReadRequest`（245-258 行）、`SourceMessage`（259-266 行）、`SourceRef`（268-277 行）、`MemoryView`（278-283 行）、`MemoryCursor`（285-299 行，游标分页+query_digest+index_revision）、`RecallItem`（300-306 行：memory+sources+score）、`RecallSet`（307-311 行）。

## 4. 检索算法（retrieval.rs `MemoryRetriever::search`）

1. 参数守卫：limit 1..=10，query ≤ 32768（17-19 行）。
2. 版本/限制读取、请求阻塞检查（restrictions.holds）（20-24 行）、`sync_memory_index`（25 行）。
3. **中文查询意图解析**：`historical`（以前/之前/当时/过去/曾经…，27-29 行）、`event_question`（那次/那天/当时/共同经历…，30-32 行）、`asks_plan`（计划/讨论/安排/说过，33-35 行）。
4. **停用词过滤**：generic 表（37-43 行）+"的了过在与和地得"字符过滤（47-48 行），保留 meaningful tokens。
5. **FTS5 主查询**（52 行）：memory_fts JOIN search_documents JOIN memory_items，`memory_fts MATCH ?` + bot 作用域 + `bm25()` 排序 + 只取 active（或 superseded 且 historical）+ LIMIT 200。单字符查询降级为 instr 字面匹配（56-58 行）。
6. **主题当前状态扩展**（61-88 行）：对候选内的 Fact topic_key 收集，逐一查同主题 active+asserted/plan + 有效窗内最新一条（73 行），把 not-in-候选 的补充进 ids，并记录 `current_topics[topic]=该 id`。
7. **评分前过滤**（89-166 行）：当前主题只保留代表 id（99-102 行）；epistemic 必须 asserted/plan（103-107 行）；**有效期内**（valid_from ≤ now < valid_to，116 行）；event_question 只留 Episode（120-125 行）；**维度词守卫**（127-138 行：query 含 价格/电话/密码/身份证/重量 类词而文本缺失则拒绝——防"话题词重合但细节缺失"）；**词重叠过滤**（144-150 行：meaningful 无重叠则拒）；**精确主题加成**与相关性下限（151-158 行：meaningful>4 且相关性<0.15 拒）；**去重**（159-168 行：kind+epistemic+content 压缩+occurred 区间）。
8. **评分公式**（170-182 行）：`score = relevance + exact_topic*2.0 + 精确文本包含*1.0 + evidence(manual_lock?0.2:0.1) + 0.05/(1+age_days/365)`。排序：score DESC → valid_from → updated_at → id（189-195 行），截断 limit。

> 实测要点：这本质是**词法+规则**检索；"过去/那次"等时间词有专门语义分支，但没有向量通道，同义/近义召回依赖 FTS5 分词质量。这是与参考项目差距最大的单一能力点。

## 5. 提取协议（executor.rs ORGANIZE_PROMPT，133-136 行）

要点（完整原文已在上文 read 输出中，此处摘要）：
- 输出：`{"protocol_version":2,"job_id":...,"changes":[]}`，**空 changes 是合法 no-op**；最多 8 个原子 change。
- change 字段：action（add/supplement/state_change/correction/pending）、target、draft、evidence_quote（**逐字用户证据**）、reason（durable/meaningful_episode/ordinary/uncertain）、time_evidence（字段→{message_id, expression} 映射）。
- **防幻觉纪律**："未结构化时间可空；不要把 recorded_at 复制为事件起点；观察中的事件不确立其起点；完成日期支撑终点而非发明起点；观察日期不是过期时间；年份级/近似时间保留在 content 而非结构化字段；绝不发明 1 月 1 日/时钟/时区"。
- **认识论纪律**：笑话/假设/角色扮演不提升为 asserted；计划恒为 plan 不是已发生；历史陈述保持历史语态；用户断言是"报告的事实"非外部验证；assistant 推测不确立用户现实；含限定条件的时间只进 evidence_quote 不裁剪。
- **动作语义**：同事实/近义改写→supplement 而非相加副本；保持不同事件时间与相反偏好；真实状态变化保留旧历史（state_change + 受支持的 valid_from）；"我上次说错了"是 correction 而非历史阶段；必需日期未知→pending 忠实内容而非发明；manual/confirmed/locked 候选不可覆盖；不确定冲突→pending；不发明证据、不恢复禁止数据。

## 6. 后台提取任务（jobs.rs）

- 触发（`enqueue_memory_jobs`，209-241 行）：每个 bot（memory_settings.enabled=1 且 paused_reason IS NULL），对每会话：`从 memory_progress.consumed_seq 起统计 user 轮数与最早时间`，若 `total_turns >= 3`（**至少 3 轮才提取**）或 `距今 >= 86400s（24h）` 则 enqueue_range("live")。backfill lane 来自 memory_backfill_consent（235-237 行）。
- `enqueue_range`（242-378 行）：若该 bot/conv/lane 已有 pending/running/retry_wait/paused 任务则跳过（252-255 行）；构建 ExecutionInput（260-275 行：job_id、model_entry_id、versions、input/output 预算从 ModelProfile 取）；**capability 检查**（277-279 行：无 output_parameter/output_limit → failure）；取最近 64 轮（280 行）；逐轮校验（282-328 行）：streaming 中→中断；跨轮拆分→split_turn；privacy 限制（301-305 行）；证据 flag（298-300 行）；>8192 字节→input_too_large（309-313 行）。
- 执行（scheduler.rs:106）：`ApiMemoryExecutor::execute` 把 wire_messages 发给模型网关 → dispatch 解析 JSON → `UpdatePolicy::validate_with_diagnostics`（scheduler.rs:110）→ `commit_memory_job`（jobs.rs:751）。
- **提交逻辑**（jobs.rs:773-834，从 SQL 反推）：content_fingerprint 精确去重（773 行）；locked_topic 检查（782 行：同 topic 已有 manual_lock 或非 automatic 起源）；supplement 复用/修订递增（797 行）；pending 转变（813 行）；supersede 旧行（832-834 行：`status='superseded', valid_to=draft.valid_from, revision+1`，仅限 manual_lock=0 AND origin='automatic'，新行 `supersedes_id` 指向旧行）。
- 恢复：`recover_memory_jobs`（696 行）、`pause_memory_jobs_on_exit`（701 行）、`retry_memory_job`（705 行）、`record_memory_diagnostics`（711 行）。

## 7. 隐私与人工控制（privacy.rs + control.rs）

- 隐私生命周期：Locating → AwaitingConfirmation → BlockedUntilResolution / Applying / Applied / Cancelled / Failed（types.rs PrivacyStatus，65-75 行）。
- 用户指令解析（control.rs `parse_memory_control`，54-104 行）：识别"不要再记住 X"→forget、"纠正之前的记忆"→correct、"我刚才说错了"→correct、"更新记忆"→state_change、"记住 X"→remember、"忘记 X"→forget；对疑问句式/泛化句式（"很正常/意味着/是一种/是什么意思"等）拒绝解析（76-95 行）。
- `nature()`（124-142 行）：关键词自动分类 epistemic，供人工"记住"指令建草稿。
- privacy.rs 关键行为：block 时把候选记忆 `content=''`、status=forgotten/pending、删除 FTS 行（402-404 行）——**证据级删除而非仅标记**；恢复（restore）需 Prior 版本校验（506/524/527/546-548 行：superseded+valid_to、invalid、confirmed+supersedes_id、manual_lock+origin='confirmed'）。

## 8. 与参考项目对照的关键差异（初判，最终以 Summary 为准）

| 能力 | Hino 现状 | Honcho | Graphiti | Hindsight |
|---|---|---|---|---|
| 存储 | SQLite 本地 | Postgres+pgvector | Neo4j+向量 | 云/自托管向量DB |
| 语义检索 | 无（FTS5 词法） | HNSW 向量 + RRF 混合 | 图+向量 | 多路+RRF |
| 记忆分层 | fact/episode | explicit/deductive/inductive/contradiction | episodic/entity/relationship 图 | 消息→episode→insight |
| 高阶抽象 | 无 | Dreamer 演绎/归纳 | 实体关系图谱 | Reflect 反思 |
| 更新 | supersede/correction/pending | strengthen/replace/delete+update 线索 | invalid_at 失效边 | 版本化 |
| 时间 | occurred/valid 双维 + 时间词意图 | 消息时间戳 + 提示词绝对时间 | valid_at/invalid_at 时序图 | 时间检索 |
| 检索形态 | 单轮规则评分 | agentic 工具循环 | 多跳遍历 | 混合+重排 |
| 隐私 | 强（人工确认/证据删除/手动锁） | 弱（软删） | 无特别 | 一般 |
| 本地优先 | 是（Tauri+SQLite） | 否（重型服务） | 否（Neo4j） | 否 |

> 结论倾向（不作为决策）：Hino 的**隐私/人工控制/时间语义/认识论建模**是其独有优势，应保留；**语义检索、高阶抽象、agentic 召回**是明确的提升空间，参考项目各有可借鉴实现（详见 Summary.md）。