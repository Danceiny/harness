# RSI-016 · 独立复验报告（issue #92）

**复验结论：`keep_original_policy`（维持原策略）。** 在冻结协议下（协议 sha256 见
`results/measurements.json` 与 `results/decision.json`），同一批 8 个冻结候选、同一观察截止日
（`2026-12-25T00:00:00Z`）、同一预算（1,000,000 Token / $2.50 / 600 人工分钟 / 3 日历天）：

| 臂 | 按期合格交付 | Token | 模型费用 (USD) | 人工分钟 | 总费用 (USD) | 等待分钟 | 复查 | 失败 | 返工 | 维护 | 未花预算（Token / $ / 分钟） | 每百万 Token 收益 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 原策略 `original-policy` | **8/8** | 840,000 | 2.35 | **350** | **352.35** | 0 | 0 | 3 | 59 | 31 | 160,000 / 0.15 / 250 | 9.52381 |
| 允许暂缓 `deferral-allowed` | **8/8** | **729,000** | **2.115** | 414 | 416.115 | 12,735 | 24 | 2 | 45 | 25 | 271,000 / 0.385 / 186 | 10.973937 |
| 同策略对照（原策略 × 原策略） | 8/8 | 840,000 | 2.35 | 350 | 352.35 | 0 | 0 | 3 | 59 | 31 | 同左 | 9.52381 |

**判定**（`decide.py` 按冻结顺序计算）：按期合格交付不减（8 = 8），但人工分钟 **+18.29%**、总费用
**+18.10%**，两项都恶化，未达到预设改善（人工分钟或总费用至少一项改善 ≥ 10% 且另一项不恶化）；
并且本批只有合成数据（`synthetic-frozen-unseen`），不是真实实测。因此 `keep_original_policy`，
原策略继续生效。Token 与费用更低（−13.2% / −10.0%）不能抵消人工分钟与总费用的恶化——这正是第二条
必须判输的反例。

对照运行无计量偏差（`control.ok = true`，`bias` 全为 0，逐候选完全一致）。

## 这份报告里哪些是真历史回放、哪些是情景测试、哪些无法验证

| 部分 | 性质 | 文件 / 来源 | 说明 |
|---|---|---|---|
| rsi-009 研究队列（20 个候选、4 个 upstream 分数/预算未知） | **真历史回放** | `experiments/rsi-009/results/queue-all.json` | 未知分数与预算保留 `{"unknown": …}`，不当 0；只读，不改写 |
| rsi-013 六条时机决定 | **真历史回放** | `experiments/rsi-013/timing.json` + 真实二进制 `harness evolve queue --timing` | 本实验的 `timing_decide` 与冻结的 6 条决定一致（6/6），二进制回放也一致 |
| rsi-014 暂缓时钟 5 个样本世界（8 条记录） | **真历史回放** | `experiments/rsi-014/samples/` | 7 条合法、1 条故意缺项被拒；`clock.validate/schedule` 复用 |
| rsi-007 真实模型运行（baseline / direct / fixed-gear） | **真历史回放** | `experiments/rsi-007/results/real/` | 重算 Token 与每百万 Token 收益；不重跑模型 |
| rsi-005 三轮演示 | **真历史回放** | `experiments/rsi-005/results/summary.json` | 第 1 轮 5 个手工步骤，第 2–3 轮自动化到 0 |
| rsi-011 独立复验五次运行 | **真历史回放** | `experiments/rsi-011/results/` | accept / reject / reject / reject / insufficient-evidence |
| rsi-009 唯一一条预计 vs 实际审核 `Q-1063a97f` | **真历史回放** | `experiments/rsi-009/results/reject-reopen-review.txt` | 预计费用未知，实际结算 $0.1365；未知不当 0 |
| rsi-010 等额预算决定 | **真历史回放** | `experiments/rsi-010/results/decision.json` | 上一轮结论：证据不足，维持原策略 |
| sell-07 复测（人工分钟已知/未知分开） | **真历史回放** | `experiments/sell-07/results/remeasure.json` | 未知人工分钟单列，不当 0 |
| 四个情景：上游如期改进 / 迟迟没来 / 客户窗口提前 / 先行者复用 | **情景测试（合成）** | `results/scenarios.json` | 明确标 `synthetic-scenario`；不进入判定 |
| 两条必须判输的反例 | **反例测试（合成冻结批）** | `results/counterexamples.json` | 全部暂缓到期 → 0 交付、账单近 0、收益不可计算、判 `veto`；少 Token 多人工复核 → 判 `keep_original_policy` |
| 同策略对照 | **计量校验** | `results/measurements.json#/control` | 两次原策略完全一致，无偏差 |
| #87 / #89 / #91 已公开例子 | **仅校准** | `calibration/calibration.json` | 7 个校准案例与 3 个公开来源，**不进入**冻结候选集与判定 |
| 冻结未见批 8 个候选的交付/等待结果 | **合成冻结（`synthetic-frozen-unseen`）** | `holdout/candidates.json`、`holdout/answers.json` | **没有真实模型调用、没有花钱**；因此按规则「只有合成数据 → 维持原策略」 |
| 真实世界是否「允许暂缓后少花人工/费用且不误期」 | **无法验证** | — | 需要下一批真实实测候选；本实验的冻结协议、计量与判定规则可直接复用 |

**没有改写的冻结结果**：`experiments/rsi-005/`、`rsi-007/`、`rsi-009/`、`rsi-010/`、`rsi-011/`、`rsi-013/`、
`rsi-014/`、`sell-07/` 均只读；本目录只新增 `experiments/rsi-016/` 与 `rust/tests/rsi_016.rs`。

## 协议与哈希

`protocol.json` 的 sha256 记录在 `results/measurements.json`、`results/decision.json`、
`results/selection.json`、`results/feedback-to-86.json` 的 `protocol_sha256` / `source_protocol_sha256`；
测试 `test_protocol_is_frozen_and_hashed` 校验一致。冻结候选集与答案的 sha256 也记录在
`results/measurements.json`（`batch_sha256`、`answers_sha256`），由
`test_batch_and_answers_hashes_are_recorded_and_match` 校验。

## 与 #90（RSI-015）的接入状态

`#90` 的 PR 在本实验冻结时尚未合入 main。按 issue 的说明，本目录在 `policy.py` 内冻结了自己的
「允许暂缓」策略语义层：`original-policy` 是开关关闭路径，`deferral-allowed` 是开关打开路径；
暂缓记录、复查时钟与到期退路复用 `experiments/rsi-014/clock.py`（#88），时机判断复用 #86 的
`timing_decide`（与 `rust/src/evolve/timing.rs` 同规则，并用真实二进制在 rsi-013 输入上交叉核对）。
没有改任何产品 CLI。**接入状态：本地冻结语义层；待 #90 合入后用它的时机策略开关替换 `policy.py`，
协议、计量与判定规则不变。**

## 独立复跑

从仓库根目录运行（离线、只用标准库 Python；历史回放会用 `target/debug/harness`，未构建时脚本会
在可用时用 `cargo build --locked --offline` 补建）：

```sh
sh experiments/rsi-016/replay.sh
```

末行可断言：

```text
rsi016-replay-ok tests=42/42 decision=keep_original_policy on_time=8/8 control_ok=true scenarios=5 counterexamples=2
```

单独重跑某一项：

```sh
python3 experiments/rsi-016/measurements.py
python3 experiments/rsi-016/decide.py
python3 experiments/rsi-016/replay.py --binary target/debug/harness
python3 experiments/rsi-016/backfill.py
python3 experiments/rsi-016/tests/test_rsi016.py
```

## 回填 #86（预计与实际等待代价）

`results/feedback-to-86.json`（schema `harness.rsi016.feedback86/v1`）按机会 ID 列出预计与实际等待
代价：7 个暂缓候选中 **0 个**的等待成本落在「一次复查」的预估内（实际共 24 次复查，一次复查估算
为 7 次）；真实历史的 `Q-1063a97f` 预计费用未知、实际 $0.1365，未知保持未知。提出一条可被下一批
数据推翻的规则修订 `R-86-wait-cost-budget`：比较等待时按**完整复查额度**计入复查成本，而不是按一次
复查；只有每个声明单位里 `save ≥ expected_wait_cost` 且没有单位恶化才建议等待。同时保存原策略、人工
采用路径与回退触发条件（`selection.json` 的 `adoption_path` / `rollback_conditions` /
`rollback_triggers`）。
