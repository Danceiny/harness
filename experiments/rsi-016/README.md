# RSI-016 · 用等额预算盲测等待策略，把错过的交付也算进去（issue #92）

**结论：本批维持原策略（`keep_original_policy`）。** 在冻结协议下，比较「原选择策略」与「允许在选题时暂缓」：
两组都按期合格交付 **8/8**，但允许暂缓组的 **人工分钟 +18.29%**（350 → 414）、**总费用 +18.10%**
（$352.35 → $416.115）；Token 与模型费用虽然更低（840,000 → 729,000；$2.35 → $2.115），但
**没有达到「人工分钟或总费用至少一项改善 ≥ 10% 且另一项不恶化」**。而且本批只有合成数据
（`synthetic-frozen-unseen`），按冻结规则「样本不足、只有合成数据或反事实无法验证 → 维持原策略」。
同策略对照无计量偏差（`control.ok = true`，逐候选完全一致）。负结果同样可验收：协议、计量、判定与
复验都已冻结并可复跑，下一批真实实测候选可直接沿用。

## 怎样算输（先于运行写定）

`protocol.json` 在第一次运行前写定，sha256 记在 `results/measurements.json`、`results/decision.json`、
`results/selection.json`、`results/feedback-to-86.json`，由 `test_protocol_is_frozen_and_hashed` 校验。

| 判定顺序 | 条件 | 结果 |
|---|---|---|
| 1. 对照 | 原策略对原策略出现任何计量差异 | 实验作废，维持原策略 |
| 2. 否决 | 新策略造成**硬期限失守**、**客户窗口错过**、**授权信息丢失**（待审批编号丢失）或**质量下降**（低于共享下限或低于原策略） | **立即否决（`veto`）**，原策略生效 |
| 3. 交付 | 按期合格交付减少 | 维持原策略 |
| 4. 改善 | 人工分钟或总费用至少一项改善 ≥ **10%** 且另一项不恶化 | 未达到 → 维持原策略 |
| 5. 证据 | 样本 ≥ 6 个候选、**真实实测**（非只有合成数据）、反事实可验证 | 不满足 → 维持原策略 |
| 6. 结论 | 2–5 全部满足 | `worth_trying_on_next_batch`（仅「值得在下一批再试」，仍须复查与负责人授权） |

- **比较对象**：原策略（选排名最高的合格候选并立即开工）vs 允许暂缓（选题时时机判断为 `wait` 则暂缓，
  不占 worker、不预留预算、不占实验名额；复查、最晚开工点与到期退路用 RSI-014 冻结时钟规则）。
- **冻结**：同一批 8 个候选（`holdout/candidates.json`，排名 1–8）、同一观察截止日
  `2026-12-25T00:00:00Z`、同一预算（1,000,000 Token、$2.50、600 人工分钟、3 日历天）、同一复验标准
  （RSI-011：`min_gain 2.0`、`min_repeats 2`、反例 screen）、同一最低有效改善（10%）、同一退出条件
  （`protocol.json` 的 `exit_conditions`）。
- **共享底线**：两组共享止损、授权与质量底线（`shared_guards`）。
- **逐条披露**：答案按时间顺序披露，策略在时刻 T 只读取 `at ≤ T` 的输入；不能提前看发布日、未来客户
  结果或留出答案（`disclosure`，测试 `test_future_answers_do_not_change_earlier_decisions`）。
- **校准与未见分离**：已公开的 #87、#89、#91 例子只用于校准（`calibration/calibration.json`，7 个
  校准案例），**不进入**冻结候选集与判定；另留未见任务批 `holdout/` 独立复验。

## 结果（逐候选清单见 `results/measurements.json`）

| 臂 | 按期合格交付 | 未完成 | 错过窗口/期限 | Token | 模型费用 (USD) | 人工分钟 | 总费用 (USD) | 等待分钟 | 复查 | 失败 | 返工 | 维护 | 未花预算（Token / $ / 人工分钟） | 每百万 Token 收益 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 原策略 `original-policy` | **8/8** | 0 | 0 | 840,000 | 2.35 | **350** | **352.35** | 0 | 0 | 3 | 59 | 31 | 160,000 / 0.15 / 250 | 9.52381 |
| 允许暂缓 `deferral-allowed` | **8/8** | 0 | 0 | **729,000** | **2.115** | 414 | 416.115 | 12,735 | 24 | 2 | 45 | 25 | 271,000 / 0.385 / 186 | 10.973937 |
| 同策略对照 | 8/8 | 0 | 0 | 840,000 | 2.35 | 350 | 352.35 | 0 | 0 | 3 | 59 | 31 | 同左 | 9.52381 |

- **分母**包含全部 8 个原始候选；`status_lists` 列出按期合格交付、未完成、错过窗口、错过期限与质量下降
  的候选 ID（本批全部按期合格）。
- **总费用** = 模型费用 + 人工分钟 × $1.00/分钟（同一费率、冻结于运行前；见 `protocol.json`
  `minimum_meaningful_improvement.total_cost`）。人工分钟单列，Token 或机器时间节省不能抵消人工或
  总费用的恶化。
- **未花预算单列**，不算已实现收益（`unspent_budget_note`）。
- **每百万 Token 收益** = 按期合格交付数 / (Token / 1,000,000)；无支出或 Token 未知时记
  `{"status": "not_computable", "reason": …}`，不是 0 也不是无穷（`test_no_spend_gain_is_not_computable_not_zero_or_infinity`）。
- **未知不当 0**：任何未知值记 `{"unknown": "原因"}`；需要未知数才能证明的改善一律不能成立
  （`test_unknown_is_not_zero`、`test_unknown_metering_cannot_prove_an_improvement`）。

## 两条必须判输的反例与同策略对照

| 测试 | 结果 |
|---|---|
| 全部暂缓到到期（`counterexample_wait_all`） | 按期合格交付 0、错过 8 个（5 期限 / 3 窗口）、Token 0、账单近 0、每百万 Token 收益 `not_computable`；判定 **`veto`**，确属判输 |
| 少用 Token 却增加人工复核（`counterexample_review_burden`） | Token 840,000 → 729,000（−13.2%），但人工分钟 350 → 414（+18.3%）、总费用 +18.1%；判定 **`keep_original_policy`**，确属判输 |
| 同策略对照（`control`） | 原策略跑两次：`on_time_qualified`、Token、费用、人工分钟、等待、复查、失败全部差值为 0，逐候选一致，`ok = true` |

## 情景测试与真实历史回放

- **四个情景**（`results/scenarios.json`，全部标 `synthetic-scenario`，不进入判定）：上游如期改进
  （`deferred_triggered`，2 次复查，82,000 Token）、上游迟迟没来（到期走退路，3 次复查，
  2,880 等待分钟）、客户窗口提前（仍塞得下 → 按期；塞不下 → `missed_window` → `veto`）、先行者带来复用
  （前一个交付后触发后一个，51,000 → 54,000 Token，无手写文件）。
- **真实历史回放**（`results/history-replay.json`，只读，不改写冻结结果）：rsi-009 队列 20 个候选
  （4 个 upstream 分数/预算未知，不当 0）；rsi-013 六条时机决定 6/6 一致（真实二进制
  `harness evolve queue --timing` 回放也一致）；rsi-014 暂缓时钟 5 个样本世界 7 条记录（6 合法、
  1 条故意缺项被拒）；rsi-007 真实模型运行三臂重算；rsi-005 三轮演示；rsi-011 独立复验五次运行；
  rsi-009 审核 `Q-1063a97f`（预计费用未知、实际 $0.1365）；rsi-010 决定；sell-07 复测。

## 回填 #86（`results/feedback-to-86.json`）

按机会 ID 列出预计与实际等待代价：7 个暂缓候选 **0 个**落在「一次复查」的预估内（实际 24 次复查，
一次复查估算 7 次）；真实历史 `Q-1063a97f` 预计费用未知、实际 $0.1365，未知保持未知。提出一条可被下一批
数据推翻的规则修订 **`R-86-wait-cost-budget`**：比较等待时按**完整复查额度**计入复查成本（
`expected_wait_cost = delay + min(max_reviews, ceil(wait_minutes / interval_minutes)) × per_review`），
只有每个声明单位里 `save ≥ expected_wait_cost` 且没有单位恶化才建议等待。文件同时保存原策略、人工采用
路径（`human_adoption_path`）与回退触发条件（`rollback_triggers`）。

## 与 #90（RSI-015）的接入状态

`#90` 的 PR 在本实验冻结时尚未合入 main。按 issue 的说明，`experiments/rsi-016/policy.py` 冻结了
自己的「允许暂缓」策略语义层：`original-policy` 是开关关闭路径，`deferral-allowed` 是开关打开路径；
暂缓记录、复查时钟与到期退路复用 `experiments/rsi-014/clock.py`（#88），时机判断复用 #86 的
`timing_decide`（与 `rust/src/evolve/timing.rs` 同规则，并在 rsi-013 输入上与真实二进制交叉核对）。
**没有改任何产品 CLI**；待 #90 合入后用它的时机策略开关替换 `policy.py`，协议、计量与判定规则不变。

## 复现命令

从仓库根目录运行（离线、只用标准库 Python；历史回放会用 `target/debug/harness`，未构建时脚本会在
可用时用 `cargo build --locked --offline` 补建）：

```sh
sh experiments/rsi-016/replay.sh
```

末行可断言：

```text
rsi016-replay-ok tests=42/42 decision=keep_original_policy on_time=8/8 control_ok=true scenarios=5 counterexamples=2
```

单独重跑：`python3 experiments/rsi-016/measurements.py`、`python3 experiments/rsi-016/decide.py`、
`python3 experiments/rsi-016/replay.py --binary target/debug/harness`、
`python3 experiments/rsi-016/backfill.py`、`python3 experiments/rsi-016/tests/test_rsi016.py`。

在 `make verify` 中运行：`cargo test --test rsi_016`（`rust/tests/rsi_016.rs` 运行上面的测试与回放，
并向 Python 传入 `CARGO_BIN_EXE_harness`）。

## 对应 issue #92 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 比较原选择策略与允许暂缓的策略；冻结同一批候选、观察截止日、资源上限、复验标准、最低有效改善、退出条件；两组共享止损、授权与质量底线；按时间逐条披露输入；不能提前看发布日、未来客户结果或留出答案 | `protocol.json`（`arms`、`batch`、`observation_deadline`、`budget`、`shared_guards`、`disclosure`、`minimum_meaningful_improvement`、`exit_conditions`）；候选与答案分离 | `test_protocol_is_frozen_and_hashed`、`test_protocol_freezes_every_required_element`、`test_future_answers_do_not_change_earlier_decisions`、`test_release_dates_and_customer_results_are_not_in_candidate_records` |
| 真实历史记录回放能核对的部分；其余明确标记的情景测试（上游如期改进、迟迟没来、客户窗口提前、先行者复用）；对照缺失记未知；已公开的 #87/#89/#91 只用于校准，另留未见任务独立复验 | `replay.py`（`real_history`、`scenarios`）；`calibration/calibration.json`；`holdout/` | `test_real_history_replays_and_keeps_unknowns`、`test_all_scenarios_pass`、`test_calibration_cases_produce_expected_decisions`、`test_calibration_and_holdout_are_disjoint`、`test_history_replay_does_not_modify_frozen_results` |
| 分母包含所有原始候选，展示按期合格交付、未完成与错过窗口的清单；按候选记 Token、费用、人工分钟、等待时长、复查、失败、返工和维护；未花预算单列不算收益；无支出时每百万 Token 收益记不可计算 | `policy.py` 的 `summarize_arm` / `gain_per_million_tokens`；`results/measurements.json` | `test_metering_has_every_required_field_per_candidate`、`test_unspent_budget_is_listed_separately_and_never_a_gain`、`test_no_spend_gain_is_not_computable_not_zero_or_infinity`、`test_unknown_is_never_zero`、`test_unknown_metering_cannot_prove_an_improvement` |
| 两条必须判输的反例（全等到期账单低却漏交付；少机器时间却增加人工复核）+ 同策略对照校验计量无偏差 | `replay.counterexample_wait_all`、`counterexample_review_burden`；`policy.run_control` | `test_wait_all_until_expiry_is_judged_a_loss`、`test_fewer_tokens_but_more_human_review_is_judged_a_loss`、`test_same_policy_control_has_no_metering_bias`、`test_control_bias_fails_the_experiment` |
| 硬期限失守、授权信息丢失或质量下降 → 立即否决；按期合格交付不减，人工或总费用至少一项达到预设改善且另一项不恶化才值得再试；样本不足、只有合成数据或反事实无法验证 → 维持原策略 | `decide.py` 的 `veto_reasons` / `improvement_verdict` / `evaluate` | `test_hard_deadline_miss_is_vetoed_immediately`、`test_customer_window_miss_is_vetoed`、`test_authorization_loss_is_vetoed`、`test_quality_drop_is_vetoed`、`test_quality_below_original_arm_is_vetoed`、`test_deliveries_decreased_is_keep_original`、`test_minimum_meaningful_improvement_must_be_met`、`test_one_dimension_improves_and_the_other_does_not_worsen`、`test_insufficient_sample_keeps_original_policy`、`test_synthetic_only_data_keeps_original_policy`、`test_unverifiable_counterfactual_keeps_original_policy` |
| 预计与实际等待代价按机会 ID 回填 #86；提出可被下一批数据推翻的规则修订；保存原策略、人工采用路径及回退条件（含触发条件） | `backfill.py`、`results/feedback-to-86.json`、`results/selection.json` | `test_backfill_fields_are_complete`、`test_backfill_unknowns_stay_unknown`、`test_backfill_matches_recomputation`、`test_committed_selection_record_carries_path_and_rollback` |
| 独立复验报告写清真历史回放 / 情景测试 / 无法验证；复验脚本可独立重跑 | `reverify.md`、`replay.sh` | `test_committed_decision_matches_recomputation`、`test_committed_measurements_are_reproducible`、`test_rsi016_replay_runs_end_to_end`（Rust） |
| 不改写 `experiments/` 历史冻结结果；不改 Rust 产品行为；`rust/tests/rsi_016.rs` 接入 `make verify` | 只新增 `experiments/rsi-016/` 与 `rust/tests/rsi_016.rs` | `cargo test --test rsi_016` |

## 产物

| 路径 | 内容 |
|---|---|
| `protocol.json` | 冻结协议：两臂、候选批、观察截止日、预算、共享底线、逐条披露、最低有效改善、样本要求、退出条件、判定顺序、计量口径、必做检查、复查与回退条件 |
| `policy.py` | 策略引擎：`timing_decide`（#86 同规则）、RSI-014 暂缓记录、两臂与同策略对照模拟、计量与每百万 Token 收益 |
| `decide.py` | 冻结判定规则：对照、否决、交付、改善、证据、结论；下一批复查与回退 |
| `measurements.py` | 生成 `results/measurements.json`（两臂 + 对照 + 协议/候选/答案哈希） |
| `replay.py` | 真实历史回放、五个情景测试、两条必须判输的反例 |
| `backfill.py` | 生成 `results/feedback-to-86.json`（预计 vs 实际等待代价、规则修订、采用路径、回退条件） |
| `holdout/candidates.json` | 冻结未见候选批（8 个，合成，`synthetic-frozen-unseen`） |
| `holdout/answers.json` | 按时间披露的答案（与候选分离） |
| `calibration/calibration.json` | #87/#89/#91 公开例子的校准集（仅校准，不进判定） |
| `tests/test_rsi016.py` | 42 个自动测试 |
| `replay.sh` | 一条复跑命令，末行可断言 |
| `reverify.md` | 独立复验报告：真历史回放 / 情景测试 / 无法验证分列 |
| `results/` | 一次真实运行的产物：`measurements.json`、`decision.json`、`selection.json`、`recheck.json`、`history-replay.json`、`scenarios.json`、`counterexamples.json`、`feedback-to-86.json` |
| `rust/tests/rsi_016.rs` | 接入 `make verify` |

## 真实与模拟

| 部分 | 性质 |
|---|---|
| 冻结候选批与答案（8 个候选的交付/等待结果） | **合成（`synthetic-frozen-unseen`）**：没有模型调用、没有花钱、没有联系客户、没有发布、没有遥测 |
| 四个情景、两条反例、同策略对照 | **合成 / 确定性脚本** |
| 历史回放（rsi-005/007/009/010/011/013/014、sell-07） | **真历史记录只读回放**，不改写 |
| 时机判断与 rsi-013 交叉核对 | 本实验 `timing_decide` 与真实二进制 `harness evolve queue --timing` 在 rsi-013 输入上 6/6 一致 |
| 工时、费率（$1.00/人工分钟）、预算与阈值 | **示例假设**，冻结于运行前，不是实测 |

## 局限与下一条假设

- **只有合成数据**：按冻结规则，只有合成数据就不能采用新策略，因此本批结论是 `keep_original_policy`。
  下一批把 8 个候选换成**真实实测**（同一预算、同一复验标准、同一观察截止日），重跑
  `measurements.py` / `decide.py` / `backfill.py`；若仍判 `keep_original_policy`，原策略继续生效；
  若判 `worth_trying_on_next_batch`，按 `selection.json` 的采用路径交负责人授权，并在下一批再复查。
- **人工分钟费率**：$1.00/分钟是冻结假设，不是市场价；换费率只需改 `protocol.json` 一处并重算，但协议
  哈希会变，属于新协议。
- **#90 未合入**：本目录的 `policy.py` 是本地冻结语义层，待 #90 合入后替换；协议与判定不变。
- **「每百万 Token 收益」不是主判据**：本批允许暂缓组该值更高（10.97 vs 9.52），但人工与总费用恶化，
  按冻结规则不能胜出——这正是本轮要检验的「把错过的交付和人工复核也算进去」。
- **未改 Rust 产品行为**：只新增 `experiments/rsi-016/` 与 `rust/tests/rsi_016.rs`，`harness` 的 CLI 与
  行为不变，因此不改 `rust/command-line.txt`、`docs/` 与 `CHANGELOG`。
