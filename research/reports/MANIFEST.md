# Research Repositories Manifest — Hino 记忆系统源码研究

> 五个参考项目的克隆档案。研究日期统一为 2026-11-27（Asia/Shanghai）。
> 克隆目录：`research/repositories/`（均以 `git clone --depth 50` 获取，保留最近 50 条提交）。

| # | 项目 | 来源 | 本地目录 | 分支 | Commit Hash | Commit 说明 | 提交日期(UTC) | 版本 | 许可证 | 报告 |
|---|------|------|----------|------|-------------|-------------|---------------|------|--------|------|
| 1 | Honcho | plastic-labs/honcho | `repositories/honcho` | main | `1747caf8a388a8efde8fecee9056fc5dc28c473d` | Merge pull request #1625 (graph-api) | 2026-11-25T20:23:56Z | 3.7.0 (pyproject.toml) | AGPL-3.0 | reports/Honcho.md |
| 2 | Hindsight | vectorize-io/hindsight | `repositories/hindsight` | main | `4c1727b0bc69449e5fecf30121af22afb05397cf` | fix(coding-agents): replay persistent-plugin session…(#6980) | 2026-11-27T11:46:38Z | 1.3.0 (hindsight-all/pyproject.toml 等) | MIT | reports/Hindsight.md |
| 3 | EverOS | EverMind-AI/EverOS | `repositories/everos` | main | `d2b74780a443c6d7304ca9aa1bfdf36fdc6d7c9b` | chore(release): v1.8.0 (#651) | 2026-11-25T11:58:34Z | 1.8.0 (pyproject.toml) | Apache-2.0 | reports/EverOS.md |
| 4 | Anima | AnimaLab/Anima | `repositories/anima` | main | `2eb746105cf5ce6d4a7d60a07e339d4ada9eaf48` | Merge pull request #36 (fix/build-warnings) | 2026-11-16T16:32:13Z | Cargo workspace（见 crates 下版本，Cargo.lock 锁定） | Apache-2.0 | reports/Anima.md |
| 5 | Graphiti | getzep/graphiti | `repositories/graphiti` | main | `2a4f079ccedf32c36693e503d0a1cdfa2821d223` | @goranai has signed the CLA in getzep/graphiti#2238 | 2026-11-26T23:22:34Z | 0.32.1 (pyproject.toml) | Apache-2.0 | reports/Graphiti.md |

## 克隆验证命令

```powershell
cd research/repositories
foreach ($d in @('honcho','hindsight','everos','anima','graphiti')) {
  git -C $d log -1 --format="%H|%ad|%s" --date=iso-strict
}
```

## 许可证说明

- **Honcho**：AGPL-3.0（强传染；直接复用代码需开源整个衍生服务）。
- **Hindsight**：MIT（宽松，可自由复用）。
- **EverOS**：Apache-2.0（宽松，含专利授权）。
- **Anima**：Apache-2.0。
- **Graphiti**：Apache-2.0。
- **EverAlgo**（补充克隆，EverOS 算法库）：Apache-2.0，commit `96e02762cf3e451727694faf1445cbb0470f61ea`（2026-11-20，everalgo-user-memory v0.10.1 线）。EverOS 的核心提取/切分/聚类算法与提示词均在此库。

## 报告草稿（drafts/）

- `Honcho-draft.md` → 已转正为 `reports/Honcho.md`。
- `Hindsight-draft.md` → 已转正为 `reports/Hindsight.md`。
- `EverOS-draft.md` → 已转正为 `reports/EverOS.md`。
- `Anima-draft.md` → 已转正为 `reports/Anima.md`。
- `Graphiti-draft.md` → 已转正为 `reports/Graphiti.md`。
- `Hino-current-notes.md`：Hino 现有记忆系统只读调研笔记（Summary 输入）。