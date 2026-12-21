# 给 #18 的测量要求（RSI-006 · 复现 #9 的并行验证卡点并隔离实验资源）

来源：Danceiny/harness#34（SELL-03）。用途：#18 的受控并发实验必须能直接回填本卡的四个指标，
让 #36/#37/#38 的定位、试用与排期有数字可用。**不是**要求 #18 改范围；如果某项测不到，记录原因并标未知。

对应卡片：[problem-card.md](problem-card.md)（`opp-20261221-parallel-verify-wait`）。

## 1. 四个必测指标（每个"合格交付"一行）

**合格交付（qualified delivery）**：一条 lane 上的一次提交，满足：该 lane 自己的 DoD 检查通过、退出码 0、
**证据 id 绑定的 head 等于该 lane 的提交**（不是另一条 lane 的结果）。一次交付从"lane 准备跑门禁"开始，
到"该 lane 拿到属于自己的通过结果"结束。

| # | 指标 | 字段 | 单位 | 定义与口径 | 怎么取数（建议） |
|---|---|---|---|---|---|
| M1 | **每次合格交付的等待分钟** | `wait_minutes` | 分钟 / 次 | 从 lane 准备跑门禁（命令发出或包装脚本启动）到它自己的门禁开始运行之间的**被阻塞墙钟**：锁等待 + 他人占用共享席位/端口的等待 + 因冲突而排队的等待。不含门禁自身运行时间（另记 `gate_minutes`）。串行基线里后一条 lane 的等待就是前一条的门禁墙钟。 | 包装脚本/调度器记录每 lane 的 `queued_at`、`started_at`、`finished_at`（UTC，秒级）；`ps -o lstart` 或脚本内 `date -u +%s`。**不要用日志 mtime 近似**。 |
| M2 | **重跑次数** | `rerun_count` | 次 / 交付 | 为同一次交付执行门禁的总次数减 1（首次不算重跑）。每一次都要有 `reason`：`test_failed`、`timeout`、`lock_or_seat_conflict`、`contaminated_result`、`interrupted`、`other`。首次通过记 0。 | 每条 lane 的门禁调用日志（脚本计数器或 `harness evidence list --task` 的条数）。**误用验证结果导致的重跑单独标 `contaminated_result`**。 |
| M3 | **人工分钟** | `human_minutes` | 分钟 / 交付 | 人在这条交付上实际花的时间：读报告、决定重跑、解冲突、核对证据属于哪条 lane、手工串行调度。不含人不在场时的等待（那已计入 M1）。由操作者用秒表或会话时间戳记录；至少记录"有人介入的事件"及各自分钟数。 | 实验时由操作者自报并写进结果 JSON（`human_events: [{what, minutes}]`）；自动部分（如脚本自己等待）记 0 并注明"无人介入"。 |
| M4 | **误用验证结果次数** | `misused_result_count` | 次 / 实验 | 一条 lane 采用了不属于自己提交/席位的验证结果的次数。判定任一即计 1：① 证据 id 的 `head` ≠ 该 lane 的 HEAD；② 结果里出现另一 lane 的席位路径/提交/工程师；③ 并发跑完后同一条 lane 在**不改变代码**的情况下串行重跑，结果改变（失败↔通过）；④ golden 输出里出现另一条 lane 的 case 名或 fixture 内容。**没有发生记 0，不要留空。** | 每条 lane 跑完后比对 `harness evidence show <id>` 的 `head`/`branch`/`dirty` 与 `git -C <worktree> rev-parse HEAD`；保存并发与串行两次的完整输出做 diff；保留 `/tmp/harness-golden/<case>` 的占用记录（可用 `experiments/sell-03/scripts/watch_seats.sh` 采样）。 |

**辅助字段（便于解释 M1–M4，不替代它们）**：

| 字段 | 说明 |
|---|---|
| `gate_minutes` | 门禁自身墙钟（从开始执行到退出），区分冷/暖 target（`compile_seconds` 单独记） |
| `gate_phase_seconds` | `lib_tests` / `docs_tests` / `golden_tests` 分段，用来判断等待来自共享席位还是门禁总时长 |
| `lock_wait_seconds` | 若使用机器级锁，包装脚本拿到锁前的等待；**排队拥堵**（多 worker 共享一把机器锁）可达数小时（本仓 2026-12-21 一次 305 分钟），须与门禁自身耗时分开报告 |
| `seat_overlap_seconds` | 两条 lane 的 golden 阶段重叠时长（由阶段耗时或采样推算） |
| `exit_code` | 每条 lane 门禁退出码（0/非 0），以及是否因冲突非 0 |
| `evidence_id` | 每条 lane 自己的证据 id（走包装脚本的 `make verify` 不产生证据 id —— 若要 M4 可核对，建议 #18 的脚本对每次运行用 `harness prove` 或显式写一条带 `head` 的记录） |
| `head` / `branch` / `dirty` | 该 lane 的提交与工作区状态（`dirty=true` 的结果不能算合格交付） |

## 2. 实验设计的最低要求（#18 现有验收之上）

1. **串行对照 vs 并发**：同一组提交、同一台机器，至少各跑一次：串行（lane A 完成后再跑 lane B）与并发
   （两个 worktree 同时启动）。记录冷/暖缓存（首次构建 vs 已有 target）并分开报告。
2. **每条 lane 有独立可核对的证据**：退出码、证据 id 的 `head`、`git rev-parse HEAD` 三者一致；
   并发实验里**至少一条 lane 有 ≥1 次重跑**或明确记录"0 次重跑、0 次串用"。
3. **中断实验**：中断一路（kill/SIGTERM 包装脚本或 cargo），另一路必须完成且退出码正确；记录中断到另一路完成的时间。
4. **样本量**：每个条件至少 3 次重复（串行 3 次 + 并发 3 次）；只有 1 次时在结果里标 `n=1`，不得写成稳定结论。
   每次重复记录 `M1–M4` 的原始值与均值/中位数/极差。
5. **区分排队与门禁**：报告 `wait_minutes` 时同时给出门禁自身 `gate_minutes` 与机器是否休眠/高负载（`pmset -g log` 或 `uptime`）；
   计时类断言（如 `rust/src/auth.rs` 里"长命令解析 <10 s"）在休眠/高负载下会误报为失败，应归为环境/资源因素并在结果里单列，不要算作串用或产品失败。
6. **不得以降低验收要求换取通过**：并发下若 golden 席位必须串行，就把它作为已知约束记录（等待时间进 M1），
   不得删减用例、放宽断言或跳过 golden。

## 3. 建议的结果文件（放 `experiments/rsi-006/` 或 #18 的交付目录）

```json
{
  "schema": "harness.sell.verify-metrics/v1",
  "experiment": "RSI-006",
  "issue": "Danceiny/harness#18",
  "card": "opp-20261221-parallel-verify-wait",
  "machine": {"platform": "...", "cores": 0, "memory_gb": 0},
  "runs": [
    {
      "mode": "concurrent",
      "repeat": 1,
      "cold_cache": true,
      "lanes": [
        {
          "lane": "A",
          "head": "<40-hex>",
          "branch": "rsi/18-parallel-verify",
          "dirty": false,
          "queued_at": "<ISO8601 UTC>",
          "started_at": "<ISO8601 UTC>",
          "finished_at": "<ISO8601 UTC>",
          "gate_minutes": 0.0,
          "compile_seconds": 0.0,
          "gate_phase_seconds": {"lib_tests": 0.0, "docs_tests": 0.0, "golden_tests": 0.0},
          "exit_code": 0,
          "evidence_id": "E-...",
          "qualified": true,
          "wait_minutes": 0.0,
          "lock_wait_seconds": 0.0,
          "rerun_count": 0,
          "rerun_reasons": [],
          "human_minutes": 0.0,
          "human_events": [],
          "misused_result_count": 0,
          "misuse_evidence": []
        }
      ]
    }
  ],
  "summary": {
    "wait_minutes_per_qualified_delivery": {"serial_mean": null, "concurrent_mean": null, "n": 0},
    "rerun_count_per_delivery": {"serial_mean": null, "concurrent_mean": null, "n": 0},
    "human_minutes_per_delivery": {"serial_mean": null, "concurrent_mean": null, "n": 0},
    "misused_result_count_total": {"serial": 0, "concurrent": 0}
  }
}
```

## 4. #18 交付时请明确回答

- [ ] 四个指标（M1–M4）各自的串行/并发数值、样本量与原始记录位置。
- [ ] 等待主要来自哪里：锁等待、golden 席位、还是门禁总时长（lib 单测）？—— 决定 #34 是改题（"门禁太慢"）
      还是继续（"共享席位/协调"）。
- [ ] 并发下是否观测到结果串用（M4 > 0）？若有，给出证据 id 的 `head` 与 lane HEAD 不一致的原始输出。
- [ ] 用现有 lease 或最小隔离措施后，M1/M4 是否下降；还缺什么才能让 `harness verify` 本身不再绕过锁。
- [ ] 人工分钟里有多少是"必须有人在"的，多少是脚本能替代的。

## 5. 与 #34 判定规则的关系

- **继续**需要 #18 满足：隔离后 `wait_minutes` 明显下降且 `misused_result_count` 可证为 0、中断一路另一路能完成。
- **改题**信号：#18 显示等待主要来自门禁总时长（21/23 分钟是单测）而非共享席位 → 改为"按 lane 的快速验证"。
- **停止**信号：#18 显示现有最小隔离已使 M1/M4 都可忽略。
- 无论结果如何，`n=1` 或单机数据都不能当作市场验证；市场验证仍需 ≥3 个外部来源（见卡片第 11 节）。
