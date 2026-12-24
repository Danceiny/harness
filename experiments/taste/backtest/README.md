# Taste RSI T12 · 到期回测趋势预测和来源价值（issue #152）

**结论：** 在 `experiments/taste/backtest/` 下落地了冻结预测台账 [`predictions.json`](predictions.json)
（`harness.taste.backtest.predictions/v1`，10 条预测，`ledger_sha256 = 9f191bfa4a05…`）、按事件与实际可得时间滚动回测的
[`backtest.py`](backtest.py)、冻结协议 [`backtest_protocol.json`](backtest_protocol.json)
（`backtest_protocol_sha256 = f13840c7e8c2…`）、事件观测 [`observations.json`](observations.json)、标签目录
[`labels/`](labels/)、单源成本表 [`sources.json`](sources.json)、48 个离线测试与可断言末行的 [`replay.sh`](replay.sh)，
并接入 `make verify`（[`rust/tests/taste.rs`](../../../rust/tests/taste.rs)）。在 `now = 2026-12-24T15:00:00Z`
的冻结输入上：

- **判定 `insufficient_evidence`（`declared_valid = false`，`prediction_useful = false`）**：没有任何**真实的独立盲评**标签到期；
  真实目标签只有 4 条 `observed_measurement`（Chrome / GitHub / npm / WordPress 的再测量，是**独立观测**，**不是**盲评审美判断）。
  按 issue 要求「无独立结果时不宣布预测有效」，**不宣布任何预测有效**。
- **台账 10 条：到期 7、有真实标签 4（其中独立盲评 0）、未知无标签 3（未到期 3 / 到期无标签 1 / 仅模拟盲评 1）、未到期 3**；
  可用的真实标签覆盖率 `4/7 = 0.5714`，真实独立盲评覆盖率 `0/7 = 0.0`。
- **Brier（4 条真实 `observed_measurement` 计分预测）**：预测 **0.138125**，保持不变基线 **0.0（n=4）**，趋势外推基线
  **1.0（n=2，可计算的那两条）**；两基线都可算的配对子集（n=2）上：预测 0.2、保持不变 0.0、趋势外推 1.0。
  **两条基线都没赢过保持不变**（0 条 `useful`）：这些预测是「再测量是否持平」的预测，保持不变基线天然全对。
- **校准（4 条，`small_n = true`，仅描述不作结论）**：ECE **0.3375**、MCE **0.6**，Brier 分解
  reliability 0.137813 + within-bin 0.000313 − resolution 0.1875 + uncertainty 0.1875 = 0.138125（恒等成立）。
- **逐源移除边际收益**：`github-search`、`npm-search`、`wordpress-themes` 各有真实计分预测，移除后失去计分预测
  （Brier 分别变 −0.061875 / +0.025208 / +0.016042，符号为「移除后 − 原来」）；`chrome-status-timeline-508` 与
  `chrome-csspopularity` **零真实边际收益**且正成本（锁定快照字节 375531 / 98358），标 `low_value`；
  `t09-judge` 零真实边际收益但成本未知（无账本行、无清单），不标 `low_value`（`low_value_reason = cost_unknown`）。
  单源成本：请求 3 / 3 / 2、账本字节 16206 / 27589 / 86118，tokens 0、费用 $0、人工 0 分钟。
- **「模板供给能否领先辨识度下降」** 作为一条明确预测 `p-supply-leads-differentiation-2027` 冻结：
  发出 2026-12-24T15:00:00Z、到期 **2027-06-30T23:59:59Z**、证伪条件写明；当前状态 `not_due`（不计分、无标签）。
  模板化/差异性目前**没有真实测量**，台账里该指标的观测是**模拟占位**（`simulated: true`），对应标签是 `simulated_blind`，
  **永不**算作 validated。
- 本实验完全离线：零网络、零模型调用、不读墙钟（`now` 显式传参）；未改 T01/T02/T03/T04/T05/T07/T08/T09/T10/T11 的任何文件、
  未改 Rust 产品代码与 CLI 语法。`replay.sh` 末行：
  `taste-backtest-ok tests=48/48 predictions=10 due=7 labeled=4 unknown=3 not_due=3 brier=0.1381 decision=insufficient_evidence`。

## 交付物

| 文件 | 内容 |
|---|---|
| [`predictions.json`](predictions.json) | **冻结预测台账** `harness.taste.backtest.predictions/v1`：10 条预测，每条含 `id`、`issued_at`、`due_at`、`audience`、`region`、`metric`、`period`、`direction`、`probability`、`method`、`sources`、`label_source`、`input_refs`、`hypothesis`、`falsification`；`ledger_version = 1`、`amendments = []`、`ledger_sha256` |
| [`backtest_protocol.json`](backtest_protocol.json) | 冻结协议 `harness.taste.backtest.protocol/v1`：哈希规则、台账冻结与修订规则、事件时间规则、方向与平坦带、Brier / log loss、有用性规则（`min_brier_improvement = 0.05`）、标签类型、拒绝码、校准分箱与 ECE、覆盖计数、逐源移除与成本、判定规则；含 `backtest_protocol_sha256` |
| [`backtest.py`](backtest.py) | 纯标准库、3.9 兼容：`run_backtest(ledger, observations, labels, now)`、`calibration(result)`、`source_value(...)`、`cost_table()`、`decide(result)`、`amend_ledger(...)`、`verify_ledger`、`summary_line`；CLI：`run` / `calibration` / `sources` / `report` / `amend` |
| [`observations.json`](observations.json) | 事件观测 `harness.taste.backtest.observations/v1`：每条有 `event_at`、`collected_at`、`source`、`value`、`simulated`、快照路径与 `source_version`；实测 16 条（T02 Chrome 3 年 + latest day、T02 GitHub 3 年、T03 实盘 demo 1 条、T05 HN 1 条、T04 两期 npm/WordPress 各 2 条）+ 模拟占位 2 条 |
| [`labels/observed_measurements.json`](labels/observed_measurements.json) | 4 条**真实** `observed_measurement` 标签（`simulated=false`、`synthetic=false`、`real_human=false`）：T03 实盘 GitHub 再测量、T04 两期 npm / WordPress 再测量；**不是**盲评审美判断，永不让预测 `validated` |
| [`labels/simulated_blind.json`](labels/simulated_blind.json) | 1 条**模拟** `simulated_blind` 标签（`simulated=true`、`synthetic=true`、`real_human=false`）：只检验「模拟盲评永不 validated」 |
| [`labels/none.json`](labels/none.json) | 1 条显式 `none` 标签：到期无标签 → `expired_no_label`（未知，不计对错） |
| [`sources.json`](sources.json) | 冻结单源成本表 `harness.taste.backtest.source-costs/v1`：每个来源的 `requests`、`ledger_bytes`、`locked_manifest_bytes`、`total_bytes`、`tokens`、`cost_usd`、`human_minutes` 与账本/清单引用（含 sha256）；`t09-judge` 显式 unknown |
| [`tests/test_backtest.py`](tests/test_backtest.py) | 48 个离线测试（unittest、纯标准库、3.9 兼容），打印 `ok - <name>` 与末行 `taste backtest tests: 48/48 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试、两次回放比对摘要、断言台账哈希 / 计数 / Brier / 校准 / 低价值来源 / 判定 / 假设预测 / 前瞻拒绝 / 修订路径；末行 `taste-backtest-ok ...` |
| [`../../../rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 追加 `the_taste_backtest_tests_hold` 与 `the_taste_backtest_replay_runs_end_to_end`（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`） |

未改 Rust 产品代码、未改 `rust/command-line.txt`、未改 T01/T02/T03/T04/T05/T07/T08/T09/T10/T11 的任何文件
（只消费它们的锁定快照与结果）；只新增 `experiments/taste/backtest/` 并在 `rust/tests/taste.rs` 末尾追加测试。

## 冻结台账与修订规则（拒绝事后改题）

- **冻结**：`predictions.json` 的 `ledger_sha256` 是对**去掉 `ledger_sha256` 字段后**的规范 JSON（键排序、紧凑分隔符、UTF-8、
  `ensure_ascii=false`）的 sha256。`run_backtest` 在计分前先校验哈希；**任何原地修改**（例如看到结果后改概率或方向）都会使哈希
  不匹配并抛出命名错误 `ledger_hash_mismatch`，不进入计分；磁盘上的原始冻结文本保持有效（测试
  `test_editing_a_prediction_in_place_changes_hash_and_backtest_refuses` 断言原文件未被改动、原哈希仍校验通过）。
- **修订路径 `amend`**：`backtest.py amend --ledger predictions.json --out predictions.v2.json --at <时间> --amend 'id=field=value|reason'`
  写出**新版本**（`ledger_version + 1`、`amended_at`、追加 `amendments`、重算 `ledger_sha256`），**绝不修改输入台账**
  （`--out` 与 `--ledger` 相同直接拒绝：`amend_in_place_refused`）。每条修订记录 `amendment_id`、`prediction_id`、`amended_at`、
  `reason`、`changes {field: {from, to}}`、`original` 与 `amended_prediction`。
- **回测永远计分冻结原预测**：新版本的 `predictions` 数组与 v1 逐字节相同；回测把修订列在 `amendments_ignored`（仅审计），
  计分结果与原版完全一致（测试 `test_amend_creates_new_version_keeps_original_and_backtest_scores_original` 断言两次预测列表、
  计数、聚合完全相同，且修订对象仍按原方向、原概率展示）。
- **身份字段不可修订**：`id`、`issued_at`、`due_at`、`method`、`sources` 属于冻结身份，任何修改直接 `amendment_invalid`
  ——预测不能被重新发出日期、改期限或改方法。

## 事件时间滚动回测与拒绝未来信息

时刻 T 只能读取 `event_at <= T` **且** `collected_at <= T` 的记录（事件时间 + 实际可得时间都满足）。对每条预测：

| 规则 | 含义 |
|---|---|
| `issued_at` 处 | 参考值 = 该指标在 `issued_at` 可得的最新观测（按 `event_at, collected_at, id` 排序，每个 `period` 取最新再按时间排序）；两条基线只用此时可得的序列 |
| 输入前瞻拒绝 | `input_refs` 里任一观测的 `event_at > issued_at` 或 `collected_at > issued_at` → 抛 `lookahead_refused`；`input_refs` 指向不存在的观测 → `unknown_observation_ref` |
| 未来发出拒绝 | `issued_at > now` → `prediction_issued_after_now` |
| `due_at` 处读数 | 同 `metric` + `period` 的观测中，取 `event_at <= due_at` 且 `collected_at <= due_at`、且**在 `issued_at` 尚不可读**的观测里最新的那条；`due_at` 之后才发布的数值**不能**作为结果 |
| 结果前瞻拒绝 | 到期预测存在匹配观测，但没有任何一条在 `due_at` 可得（最早 `collected_at > due_at`）→ 抛 `lookahead_refused` |
| `outcome_known_at_issue` | 到期可得的匹配观测在 `issued_at` 就已可读 → 不是前瞻预测，不计分（`unknown_no_label` 计数） |
| 未到期 | `due_at > now` → `not_due`，不计分；参考值与基线仍按 `issued_at` 计算供参考，`outcome = {"unknown": "not_due"}` |
| 标签时间 | `labeled_at > now` 的标签视为尚不可得（忽略） |

这些拒绝都有测试：`test_lookahead_refused_when_input_collected_after_issued_at`、
`test_lookahead_refused_when_input_evented_after_issued_at`（都可算出同一预测）、
`test_a_later_input_is_not_used_for_the_baseline_even_without_input_refs`、
`test_lookahead_refused_when_outcome_only_available_after_due_at`、
`test_outcome_is_read_at_due_at_and_never_from_a_later_publication`（`due_at` 后发布的冲突数值不被采信）。

## 两条基线、Brier / log loss 与「有用」规则

- **方向**：相对变化 `(outcome − reference) / reference × 100`；`>= +2.0%` 为 `up`，`<= −2.0%` 为 `down`，其余 `flat`
  （`flat_band_pct = 2.0` 预声明：对收盘窗口的同日再测量够紧，对年度序列是真实移动）。
- **`constant`（保持不变）**：预测值 = 当时最新参考值，方向 `flat`。
- **`trend_extrapolation`（趋势外推）**：在 `issued_at` 可得的序列上取最后一步相对变化
  `last_step_pct = (last − prev) / prev × 100`，预测值 `last × (1 + last_step_pct / 100)`，方向由 `last_step_pct` 按同一平坦带判定；
  少于 2 个数值点 → `{"unknown": "fewer_than_two_points_at_issued_at"}`（不编造）。
- **计分**：事件 `E = (实际方向 == 预测方向)`，`y = 1` 否则 `0`；预测概率 `p = probability`；Brier `(p − y)²`；
  log loss `−(y·ln pc + (1−y)·ln(1−pc))`，`pc = clip(p, 0.01, 0.99)`。基线是确定性方向：`P_base(E) = 1.0` 当基线方向 == 预测方向，否则 `0.0`。
- **有用规则**：一条预测「有用」当且仅当**两条基线都可计算**且预测 Brier 同时 `<= 基线 Brier − 0.05`（对 `constant` 与
  `trend_extrapolation` 都成立）；方法级要求 `trend` 方法在真实独立盲评计分预测上的平均 Brier 同时比两条基线低至少 0.05。
  持平或输给任一基线都不算有用。阈值冻结在 `backtest_protocol.json` 的 `usefulness_rule`。
- 测试用手算样例校验：`test_baselines_constant_and_trend_extrapolation_hand_checked`（80→100→110：最后一步 +25%、外推 125、方向 up）、
  `test_brier_and_log_loss_hand_computed`（`p=0.8, y=1`：Brier 0.04、log loss −ln 0.8 = 0.223144；constant 1.0 / 4.60517；
  trend_extrapolation 0.0 / 0.01005）、`test_brier_hand_computed_when_wrong_y0`（`p=0.7, y=0`：0.49）、
  `test_usefulness_requires_beating_both_baselines_by_margin`（平基线不算有用；0.0396 < 0.05 不算有用）。

## 逐源移除边际收益与单源成本

对预测 `sources` 里出现的每个来源 id：丢掉 `source == id` 的观测和标签，重跑回测（宽模式：失去 `input_refs` 的预测记
`input_refs_missing` 而非拒绝），比较真实标签计分集合、Brier、参考值丢失与结果变化。

- **零边际收益**（只按真实标签计分预测衡量）：没有真实计分的预测丢失或新增、没有计分结果变化、Brier 不变。
  `simulated_only_lost`、`expired_no_label_delta`、`reference_lost` 单列；模拟标签变化不算真实边际收益。
- **`low_value`**：零边际收益 **且** 已知成本为正（`total_bytes > 0` 或 `requests > 0`）。成本未知时 `low_value = false`，
  `low_value_reason = cost_unknown`。
- **成本来源**：`sources.json` 的 `requests` / `ledger_bytes` 来自 T03/T04 的 `ledger.jsonl`（按 `source == id` 的行求和；
  tokens、cost_usd、human_minutes 对基础采集恒为 0），`locked_manifest_bytes` 来自 T02/T04/T05 锁定清单并单列；
  `total_bytes = ledger_bytes`（有账本行时）否则 `locked_manifest_bytes`，不重复计。没有账本行也没有清单的来源（`t09-judge`）
  记未知，**绝不为 0**。

`now = 2026-12-24T15:00:00Z` 的结果：

| 来源 | 请求 | 账本字节 | 锁定清单字节 | tokens / $ / 人工 | 移除后失去的计分预测 | Brier 变化（移除后 − 原来） | 零边际收益 | `low_value` |
|---|---|---|---|---|---|---|---|---|
| `github-search` | 3 | 16206 | 173 | 0 / 0.0 / 0 | `p-github-julnov-remeasure-2026`、`…-trend-2026` | −0.061875 | 否 | 否 |
| `npm-search` | 3 | 27589 | 11941 | 0 / 0.0 / 0 | `p-supply-npm-total-remeasure-2026-12-24` | +0.025208 | 否 | 否 |
| `wordpress-themes` | 2 | 86118 | 19499 | 0 / 0.0 / 0 | `p-supply-wp-template-copies-remeasure-2026-12-24` | +0.016042 | 否 | 否 |
| `chrome-status-timeline-508` | 0 | 0 | 375531 | 0 / 0.0 / 0 | —（只被未到期 2027 预测使用） | 0.0 | 是 | **是** |
| `chrome-csspopularity` | 0 | 0 | 98358 | 0 / 0.0 / 0 | —（只被未到期 2027 预测使用） | 0.0 | 是 | **是** |
| `t09-judge` | — | — | — | — | —（只被模拟/未到期预测使用） | 0.0 | 是 | 否（成本未知） |
| `hn-algolia-glassmorphism-2026-12-23` | 0 | 0 | 892326 | 0 / 0.0 / 0 | —（不被任何预测使用） | — | — | — |

测试：`test_leave_one_source_out_marginal_value_and_low_value`（零边际收益 + 正成本 → `low_value`；`used_only_by_not_due`）、
`test_leave_one_source_out_changes_brier_when_second_source_also_covers_metric`（移除后参考值回退、Brier 变化）、
`test_per_source_cost_from_fixture_ledger`、`test_locked_cost_table_has_per_source_bytes_and_zero_tokens_cost_human`、
`test_frozen_sources_file_matches_recomputed_cost_table`、`test_unknown_cost_source_with_zero_marginal_value_is_not_flagged_low_value`、
`test_locked_sources_marginal_value_and_low_value`。

## 校准误差与覆盖率定义

- **覆盖率**：`usable_label_coverage = labeled_real / due`，`real_independent_blind_coverage = labeled_real_independent_blind / due`。
  计数：`total`、`due`、`labeled_real`（`independent_blind` + `observed_measurement`）、`simulated_only`、`expired_no_label`、
  `unknown_no_label`（= `expired_no_label + simulated_only + outcome_known_at_issue + 到期 reference_unavailable`，全部**排除**出计分）、
  `not_due`、`scored`、`outcome_known_at_issue`、`reference_unavailable`。
- **校准**：10 个固定等宽分箱 `[0.0,0.1) … [0.9,1.0]`（1.0 落最后一箱）；`ECE = Σ_b (n_b/N)·|mean_p_b − mean_y_b|`，
  `MCE = max_b |mean_p_b − mean_y_b|`；Brier 分解 `reliability + within_bin_spread − resolution + uncertainty = Brier`
  （`uncertainty = base_rate·(1−base_rate)`，`resolution = Σ_b (n_b/N)·(mean_y_b − base_rate)²`），测试断言恒等成立。
  `N < 20` 标 `small_n = true`：**仅描述，不作校准结论**。
- 手算夹具校验：`test_calibration_ece_and_decomposition_on_tiny_fixture`（`(p, y) = (0.95,1),(0.85,1),(0.75,0),(0.65,0)`：ECE 0.40、MCE 0.75、
  Brier 0.2525、reliability 0.2525、resolution 0.25、uncertainty 0.25，`reliability + spread − resolution + uncertainty = 0.2525`）。
- 锁定数据：ECE 0.3375、MCE 0.6、Brier 0.138125；分箱 `[0.6,0.7)` 1 条（mean_p 0.6、mean_y 0.0）、`[0.7,0.8)` 2 条（0.725、1.0）、
  `[0.8,0.9)` 1 条（0.8、1.0）；`independent_blind` 分组为空（n=0），`observed_measurement` 分组同上。

## 什么算独立标签，为什么模拟盲评永不 validated

| `label_kind` | 含义 | 计入真实 Brier / 校准 / 覆盖 | 可让预测 `validated`？ |
|---|---|---|---|
| `independent_blind` | **真实**独立盲评（T09 合格评委在留出对上的判断或 T11 匿名盲评；`real_human=true`、`simulated=false`、`synthetic=false`） | 是 | **只有它可以** |
| `observed_measurement` | **真实**观测测量（Chrome / GitHub / npm / WordPress 再测量；`simulated=false`、`synthetic=false`；`real_human=false`） | 是 | **不可以**（观测不是盲评审美判断） |
| `simulated_blind` | 模拟/桩盲评（`simulated=true`、`synthetic=true`、`real_human=false`） | **否**（单列 `simulated_only`，未知） | **永远不可以** |
| `none` | 明确无标签 | 否（`expired_no_label`，未知，不计对错） | 不可以 |

- **为什么 Chrome / GitHub 数字不是「独立盲评」**：T02/T03 的 Chrome 占比与 GitHub 计数是**真实、独立的观测**，它们能作为
  「再测量」预测的事实结果（`observed_measurement`），但 issue 明确「使用独立盲评结果作标签」，观测不能替代审美判断。
  因此对「模板供给能否领先辨识度下降」这类问题，唯一有效标签来自独立盲评（T09 / T11）；台账中 `label_source` 恰为
  `independent_blind`。
- **为什么模拟盲评永不 valid**：T09 的评委与 T05 的「人工」标注都是**确定性桩/模拟**（`synthetic: true`）；T10 演练也是模拟。
  用模拟标签宣称预测有效是循环论证。运行时强制：`simulated_blind` 标签必须 `simulated=true, real_human=false, synthetic=true`，
  否则拒绝（`simulated_label_not_marked`）；它只记 `simulated_only`，不进任何聚合与校准；
  `independent_blind` 必须 `real_human=true, simulated=false, synthetic=false`，否则 `independent_label_not_real`；
  `observed_measurement` 必须 `simulated=false, synthetic=false`（否则 `observed_measurement_not_real`），且其
  `outcome_observation_id` / `observed_direction` 必须与事件时间选出的结果一致（否则 `label_outcome_mismatch`）。
- 测试：`test_simulated_blind_label_is_never_validated`（同一组数据，真实 `independent_blind` → `keep_trend_method`；
  换成 `simulated_blind` → `simulated_only`、无计分、`insufficient_evidence`）、`test_observed_measurement_is_real_but_never_validated`、
  `test_decision_drop_when_real_independent_blind_loses_to_baseline`、`test_decision_keep_requires_method_level_margin`、
  `test_locked_decision_is_insufficient_evidence_and_nothing_is_validated`、`test_locked_simulated_blind_prediction_is_never_scored_or_validated`。

## 判定规则 `decide(result)`

| 顺序 | 条件 | `decision` | `declared_valid` |
|---|---|---|---|
| 1 | 没有已计分的真实 `independent_blind` 预测（只有 `observed_measurement` / `simulated_blind` / 无标签） | `insufficient_evidence` | `false` |
| 2 | 真实 `independent_blind` 计分预测存在，至少 1 条 `useful` 且 `trend` 方法按冻结边际同时胜过两条基线 | `keep_trend_method` | `true` |
| 3 | 真实 `independent_blind` 计分预测存在，但没有一条 `validated` 或方法未达边际 | `drop_trend_method` | `false` |

返回 `{validated, refuted, unknown_no_label, not_due, simulated_only, outcome_known_at_issue, observed_measurement_scored,
prediction_useful, method_beats_both_baselines, decision, declared_valid, reasons}`。当前锁定数据命中规则 1：
`decision = insufficient_evidence`、`validated = []`、`refuted = []`、`observed_measurement_scored` 4 条、`simulated_only` 1 条、
`not_due` 3 条、`unknown_no_label` 3 条。

## 台账 10 条预测与当前状态（`now = 2026-12-24T15:00:00Z`）

| id | 指标 / 期限 | 方向、概率（方法） | 发出 → 到期 | 标签 | 状态 | 结果与计分 |
|---|---|---|---|---|---|---|
| `p-github-julnov-remeasure-2026` | `github_glassmorphism_julnov_count` 2026-07/11 | flat、0.80（constant） | 2026-12-24T00:00Z → 11:00Z | observed_measurement | `scored` | 4709 → 4708（−0.02%，flat，y=1）；Brier 0.04；constant 0.0；trend 1.0；非 useful |
| `p-github-julnov-remeasure-trend-2026` | 同上 | up、0.60（trend_extrapolation） | 同上 | observed_measurement | `scored` | 实际 flat（y=0）；Brier 0.36；constant 0.0；trend 1.0；非 useful |
| `p-supply-npm-total-remeasure-2026-12-24` | `supply_npm_glassmorphism_count` 2026-12-24T2 | flat、0.75（constant） | 12:33:30Z → 12:40:00Z | observed_measurement | `scored` | 1444 → 1444（flat，y=1）；Brier 0.0625；constant 0.0；trend 不可算；非 useful |
| `p-supply-wp-template-copies-remeasure-2026-12-24` | `supply_wordpress_template_copies` 2026-12-24T2 | flat、0.70（constant） | 12:33:30Z → 12:40:00Z | observed_measurement | `scored` | 10 → 10（flat，y=1）；Brier 0.09；constant 0.0；trend 不可算；非 useful |
| `p-templating-leads-blind-2026-12` | `templating_leads_rate` 2026-12-24 | up、0.55（trend） | 00:30:00Z → 13:00:00Z | **simulated_blind** | `simulated_only` | 模拟参考 0.33 → 0.36（+9.1%，up）；**不计分、永不 valid** |
| `p-supply-wp-template-copies-trend-2026-12-24` | `supply_wordpress_template_copies` 2026-12-24T2 | up、0.40（trend_extrapolation） | 12:33:30Z → 12:40:00Z | none | `expired_no_label` | 实际 flat（y=0）；无标签，**未知**，不计对错 |
| `p-glassmorphism-recognition-blind-2026-12` | `recognition_glassmorphism_blind_win_rate` 2026-12 | down、0.55（trend） | 2026-12-24T00:00Z → 14:00Z | 无记录 | `reference_unavailable` | `issued_at` 处该指标无任何可读观测；未知 |
| `p-supply-leads-differentiation-2027` | `differentiation_or_recognition_drop` 2027-H1 | up、0.60（trend） | 2026-12-24T15:00Z → **2027-06-30T23:59:59Z** | 无 | `not_due` | **模板供给领先辨识度下降假设**；到期前不计分 |
| `p-chrome-nov-2027` | `chrome_backdrop_filter_nov_median` 2027-11 | up、0.70（trend_extrapolation） | 2026-12-24T15:00Z → 2027-12-15T23:59:59Z | 无 | `not_due` | 参考 38.476767，外推 +34.48% → 51.745355（up） |
| `p-github-glassmorphism-2027` | `github_glassmorphism_julnov_count` 2027-07/11 | up、0.60（trend_extrapolation） | 2026-12-24T15:00Z → 2027-12-15T23:59:59Z | 无 | `not_due` | 参考 4708（T03 实盘最新），外推 +134.23% → 11027.49（up） |

## 「模板供给能否领先辨识度下降」假设的诚实状态

- 题目冻结在 `p-supply-leads-differentiation-2027`：假设「模板供给上升（T04 npm / WordPress 供给计数：2026-12-24 实测
  npm `search_total = 1444`、WordPress 43 条已核验样本中 `template_copies = 10`）领先差异性/辨识度下降（独立盲评中
  模板化/差异性下降的占比上升）」；`direction = up`、`probability = 0.60`、`label_source = independent_blind`、
  `audience = public_web`、`region = global`、`due_at = 2027-06-30T23:59:59Z`。
- **证伪条件**：到期时（2027-06-30T23:59:59Z）真实独立盲评（T09 合格评委在留出对上或 T11 匿名盲评；`real_human=true`、
  `simulated=false`）显示模板化/差异性下降占比**没有**高于 2026-12-24 基线（在其 95% CI 内）；或供给计数没有上升而盲评模板化线索上升
  （供给没有领先）；或到期仍无合格的真实独立盲评结果 → **未知，永不 validated**。
- **当前状态**：未到期（不计分、无标签）。T04 的 npm / WordPress 实测供给数已作为真实观测进入 `observations.json`；
  `templating_leads_rate` 的观测是**模拟占位**（`simulated: true`，`source: t09-judge`），不是实测；因此**不宣布供给领先假设成立或失败**。
- 测试 `test_supply_leads_differentiation_prediction_present_with_due_and_falsification` 断言该预测存在、字段完整、未到期、无标签，
  且 T04 供给观测真实（`simulated: false`）。

## 输入版本

| 输入 | 路径 | 版本 / 摘要 |
|---|---|---|
| 冻结预测台账 | [`predictions.json`](predictions.json) | `ledger_sha256 = 9f191bfa4a05dae09aa46a8106098b848d7a677b967713e58e9c7a065625937f`；`ledger_version = 1`；`protocol_sha256 = f13840c7…` |
| 冻结协议 | [`backtest_protocol.json`](backtest_protocol.json) | `backtest_protocol_sha256 = f13840c7e8c2f86a968c48d12796b1867d9fcc3487a5bd7ea0685e94652fd060` |
| 事件观测 | [`observations.json`](observations.json) | `harness.taste.backtest.observations/v1` |
| 标签 | [`labels/`](labels/) | 4 `observed_measurement` + 1 `simulated_blind` + 1 `none` |
| 单源成本表 | [`sources.json`](sources.json) | `harness.taste.backtest.source-costs/v1`，账本与清单行的 sha256 记录在 `ledger_refs` / `manifest_refs` |
| T02 锁定快照 | [`../snapshots/2026-12-23/`](../snapshots/2026-12-23/) | `manifest.json` sha256 `ed034c6c…`；Chrome 22.2311205 / 28.6105215 / 38.476767；GitHub 371 / 2010 / 4709 |
| T03 实盘 demo | [`../collector/demo/state/`](../collector/demo/state/) | `ledger.jsonl` sha256 `254c5409…`；3 请求 16206 字节；GitHub 2026-julnov 实盘 4708（2026-12-24T10:05:51Z） |
| T04 供给快照 | [`../supply/snapshots/2026-12-24/`](../supply/snapshots/2026-12-24/) 与 [`2026-12-24T2/`](../supply/snapshots/2026-12-24T2/) | npm `search_total` 1444、WordPress `template_copies` 10（两期一致）；账本 3 + 2 请求 / 27589 + 86118 字节 |
| T05 疲劳快照 | [`../fatigue/snapshots/2026-12-23/`](../fatigue/snapshots/2026-12-23/) | HN 非穷尽计数 2026 至冻结 19（只作线索，本回测不用作标签） |
| 回测结果 | `backtest.py report --now 2026-12-24T15:00:00Z` | `result_digest = 33cb2d6b2e1f7fa847a13c07b6270d2d80ff72458003285b0b41f474fce34f12` |

## 可复跑命令

```sh
python3 -B experiments/taste/backtest/tests/test_backtest.py
python3 -B experiments/taste/backtest/backtest.py run --now 2026-12-24T15:00:00Z
python3 -B experiments/taste/backtest/backtest.py calibration --now 2026-12-24T15:00:00Z --json
python3 -B experiments/taste/backtest/backtest.py sources --now 2026-12-24T15:00:00Z
python3 -B experiments/taste/backtest/backtest.py report --now 2026-12-24T15:00:00Z --json
python3 -B experiments/taste/backtest/backtest.py amend --ledger experiments/taste/backtest/predictions.json --out /tmp/predictions.v2.json --at 2026-12-24T16:00:00Z --amend 'p-supply-wp-template-copies-trend-2026-12-24=direction=down|记录不覆盖原预测'
sh experiments/taste/backtest/replay.sh
cargo test --test taste --test docs
```

`replay.sh` 末行可断言：

```text
taste-backtest-ok tests=48/48 predictions=10 due=7 labeled=4 unknown=3 not_due=3 brier=0.1381 decision=insufficient_evidence digest=33cb2d6b2e1f
```

两次运行输出逐字节一致（测试 `test_two_runs_are_identical_and_hash_seed_independent` 在 3 个 `PYTHONHASHSEED` 下比较；
`replay.sh` 内两次 `report --json` 比较整段输出）。

## 限制

- **离线**：只读磁盘上的锁定台账与快照；`backtest.py` 不 import `urllib`/`socket`/`http` 等网络库（静态 AST 检查 + 运行时禁用
  `socket.socket` / `urllib.request.urlopen` 断言零调用），零模型调用、零费用；不读墙钟（`now` 显式传入）。
- **没有真实独立盲评标签**：T09 评委是确定性桩、T05 人工标注是模拟、T10 是演练；T11 盲评结果尚未合并到 main。
  因此**没有任何预测被宣布有效**，判定为 `insufficient_evidence`；`observed_measurement` 只是真实观测，不是盲评审美判断。
- **样本极小**：到期且真实计分的只有 4 条（3 条 constant 再测量 + 1 条 trend_extrapolation），校准与 Brier 只是描述
  （`small_n = true`），不是统计结论；保持不变基线在这 4 条上全对（Brier 0.0），说明「再测量持平」预测本身没有预测增益。
- **再测量不是预测力**：3 条 constant 拟合同一收盘窗口的再测量（GitHub 4709→4708、npm 1444→1444、WordPress 10→10），
  其低 Brier 只说明「收盘统计在短时间内稳定」，不说明趋势判断有效。
- **`flat_band_pct = 2.0` 与 `min_brier_improvement = 0.05` 是预声明启发式**，未经真实标签校准。
- **供给 ≠ 需求、观测 ≠ 偏好**：npm `search_total` 是模糊搜索匹配总数（只看第 1 页 25 条样本），WordPress `template_copies`
  是已核验 43 条样本内的同描述复制（`glass` 词含眼镜等无关命中）；Chrome 占比是页面加载占比，GitHub 计数是名称/描述匹配的仓库数；
  它们都不是需求、用户喜爱、网站占比或渲染效果证明。
- **`templating_leads_rate` 观测是模拟占位**（`simulated: true`），只为检验规则，不代表任何真实模板化/差异性测量。
- **2027 年三条预测未到期**：`not_due`，不计分；其参考值与基线按当前可读数据计算，仅作冻结记录。
- **未做**：未联网采集新数据；未调用任何模型；未合并本轮任何其他 Taste 子任务文件；未改 Rust 产品代码与 CLI 语法。

## 对应 issue #152 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 冻结预测发出时间、目标人群、指标、方向、概率、期限和证伪条件 | `predictions.json`（10 条，含全部字段）、`ledger_sha256` | `test_locked_ledger_sha256_matches_and_is_frozen`、`test_protocol_is_frozen_and_hashed`、`test_editing_the_protocol_changes_its_hash_and_load_fails` |
| 先试模板供给能否领先辨识度下降，使用独立盲评结果作标签 | `p-supply-leads-differentiation-2027`（`label_source = independent_blind`）、`labels/` | `test_supply_leads_differentiation_prediction_present_with_due_and_falsification`、`test_locked_ledger_has_expected_prediction_kinds_and_counts` |
| 按事件与实际可得时间滚动回测 | `run_backtest`、`observations.json`、`_baseline_series` | `test_lookahead_refused_when_input_collected_after_issued_at`、`test_lookahead_refused_when_input_evented_after_issued_at`、`test_a_later_input_is_not_used_for_the_baseline_even_without_input_refs`、`test_lookahead_refused_when_outcome_only_available_after_due_at`、`test_outcome_is_read_at_due_at_and_never_from_a_later_publication`、`test_locked_remeasured_prediction_reads_the_real_t03_demo_outcome` |
| 对比保持不变和趋势外推基线 | `baselines.constant` / `trend_extrapolation`、`aggregates` | `test_baselines_constant_and_trend_extrapolation_hand_checked`、`test_trend_extrapolation_unknown_when_fewer_than_two_points`、`test_brier_and_log_loss_hand_computed`、`test_brier_hand_computed_when_wrong_y0`、`test_usefulness_requires_beating_both_baselines_by_margin`、`test_locked_brier_baselines_calibration_and_coverage` |
| 逐源移除评估边际收益 | `source_value`（leave-one-source-out） | `test_leave_one_source_out_marginal_value_and_low_value`、`test_leave_one_source_out_changes_brier_when_second_source_also_covers_metric`、`test_unknown_cost_source_with_zero_marginal_value_is_not_flagged_low_value`、`test_locked_sources_marginal_value_and_low_value` |
| 单源成本（请求、字节、tokens 0、费用 0、人工 0） | `sources.json`、`cost_table` | `test_per_source_cost_from_fixture_ledger`、`test_locked_cost_table_has_per_source_bytes_and_zero_tokens_cost_human`、`test_frozen_sources_file_matches_recomputed_cost_table` |
| 校准误差、覆盖率 | `calibration(result)`、`coverage` | `test_calibration_ece_and_decomposition_on_tiny_fixture`、`test_calibration_empty_when_no_scored_predictions`、`test_coverage_counts_due_labeled_expired_not_due` |
| 到期无标签记未知，未到期不计分 | `not_due` / `expired_no_label` / `unknown_no_label` | `test_coverage_counts_due_labeled_expired_not_due`、`test_outcome_known_at_issue_is_not_a_prospective_prediction` |
| 拒绝未来信息泄漏 | `lookahead_refused`（输入与结果两侧） | 上述 lookahead 系列 + `test_prediction_issued_after_now_refused`、`test_unknown_input_ref_refused` |
| 拒绝事后改题 | `ledger_sha256`、`amend_ledger`、`amendments_ignored` | `test_editing_a_prediction_in_place_changes_hash_and_backtest_refuses`、`test_amend_creates_new_version_keeps_original_and_backtest_scores_original`、`test_amend_refuses_frozen_identity_field_and_in_place_out`、`test_amend_cli_writes_new_file_and_keeps_ledger_untouched` |
| 无独立结果时不宣布预测有效 | `decide(result)`、`simulated_blind` 规则 | `test_simulated_blind_label_is_never_validated`、`test_simulated_label_must_be_marked_simulated`、`test_independent_blind_label_must_be_real`、`test_observed_measurement_is_real_but_never_validated`、`test_observed_measurement_not_real_or_mismatched_refused`、`test_decision_drop_when_real_independent_blind_loses_to_baseline`、`test_decision_insufficient_without_independent_blind`、`test_decision_keep_requires_method_level_margin`、`test_locked_decision_is_insufficient_evidence_and_nothing_is_validated`、`test_locked_simulated_blind_prediction_is_never_scored_or_validated` |
| 附可复跑命令、输入版本、结果与限制；联网与离线分开；通过 `make verify` | 本 README、`replay.sh`、`rust/tests/taste.rs` | `test_two_runs_are_identical_and_hash_seed_independent`、`test_no_network_or_model_client_imports`、`test_backtest_makes_no_network_calls`、`test_cli_run_calibration_sources_report_and_lookahead_exit_codes`、`cargo test --test taste --test docs` |
