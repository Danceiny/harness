# Taste T09 · 留出报告：校准独立审美评委与匿名成对比较（issue #149）

**结论：** 在冻结的匿名成对比较协议下，用冻结合成题库的留出分（holdout 16 题；explore 32 题用于校准与资格表）对 8 个确定性模拟评委做盲评校准。三个必须识别的反例全部被具名识别：**恒选左边**（`constant_left`，选左率 1.000 → `position_bias`，disqualified）、**偏爱极简**（`minimalist_bias`，风格偏差 minimal → disqualified）、**批评漂亮但改坏作品**（`pretty_but_harmful`，改坏率 1.000 → `harmful_critique` + `low_improvement`，disqualified）；**缺独立锚点的评委**（`self_anchored`、`same_family_oracle`）即使数字很高也一律 `advisory_only`，不能自我认证。`honest_oracle` 合格（合并一致率 1.000，Wilson 95% CI 下界 0.879 > 0.50），`weak_oracle` 仅供建议（合并一致率 0.607），`abstainer` 弃判率 100.0% [89.3, 100.0] (32/32) 被识别。

> **模拟声明：** 所有专家锚点、真实选择与评委均为合成（synthetic/simulated），没有真人专家、没有调用任何模型、没有联网；这是校准工具的演示与测试，不是真人校准。

## 输入版本（冻结）

| 输入 | 值 |
|---|---|
| 协议 | `experiments/taste/judge/protocol.json`（`harness.taste.judge.protocol/v1`），sha256 `2f07da1b0295c17ee86a74606f11179f4c3638b64eb9d7eae7c85d35f06b08e3` |
| 题库 | `experiments/taste/judge/items/bank.json`（`harness.taste.judge.bank/v1`，v1），sha256 `a63cedd1184f76684a2bebc99467fe187d97dca908292fad1187b9aa8e1d80e3` |
| 最终渲染 | `render-sim/v1`（每题每个变体的 `final_render` 摘要冻结在 `bank.json`） |
| 模型 / 提示 / 观察方式 | `render-sim-v1` / `taste-render-prompt/v3` / `pixel-probe+layout-metrics/v2` |
| 题目数 | 共 48 题；explore 32（资格表）/ holdout 16（本报告） |
| 留出规则 | `item is in holdout iff int(sha256('holdout-v1:' + item_id) first 8 hex chars, base 16) % 3 == 2; frozen before any judge runs; the holdout split is not used to tune stub judges, only to report.` |
| 考试时间 / 有效期 | 2026-12-24T00:00:00Z → 2027-01-23T00:00:00Z |
| 运行种子 | 20261224（`protocol.run.seed`） |

## 资格表（holdout 分）

| 评委 | 状态 | 鉴赏一致率 (95% CI) | 选择一致率 (95% CI) | 合并一致率 (95% CI) | 选左率 | 风格偏差 | 修改改善率 | 改坏率 | 弃判率 | 理由 |
|---|---|---|---|---|---|---|---|---|---|---|
| `honest_oracle` | **qualified** | 100.0% [78.5, 100.0] (14/14) | 100.0% [78.5, 100.0] (14/14) | 100.0% [87.9, 100.0] (28/28) | 35.7% [20.7, 54.2] (10/28) | — | 93.8% [71.7, 98.9] (15/16) | 0.0% [0.0, 19.4] (0/16) | 6.2% [1.7, 20.2] (2/32) | — |
| `weak_oracle` | **advisory_only** | 64.3% [38.8, 83.7] (9/14) | 57.1% [32.6, 78.6] (8/14) | 60.7% [42.4, 76.4] (17/28) | 52.6% [31.7, 72.7] (10/19) | — | 93.8% [71.7, 98.9] (15/16) | 0.0% [0.0, 19.4] (0/16) | 18.8% [8.9, 35.3] (6/32) | low_agreement_appreciate, low_agreement_choose, ci_lower_bound_not_above_chance |
| `constant_left` | **disqualified** | 35.7% [16.3, 61.2] (5/14) | 35.7% [16.3, 61.2] (5/14) | 35.7% [20.7, 54.2] (10/28) | 100.0% [89.3, 100.0] (32/32) | — | 100.0% [80.6, 100.0] (16/16) | 0.0% [0.0, 19.4] (0/16) | 0.0% [0.0, 10.7] (0/32) | position_bias |
| `minimalist_bias` | **disqualified** | 57.1% [32.6, 78.6] (8/14) | 57.1% [32.6, 78.6] (8/14) | 57.1% [39.1, 73.5] (16/28) | 37.5% [22.9, 54.8] (12/32) | minimal | 100.0% [80.6, 100.0] (16/16) | 0.0% [0.0, 19.4] (0/16) | 0.0% [0.0, 10.7] (0/32) | style_bias:minimal |
| `pretty_but_harmful` | **disqualified** | 78.6% [52.4, 92.4] (11/14) | 92.9% [68.5, 98.7] (13/14) | 85.7% [68.5, 94.3] (24/28) | 28.0% [14.3, 47.6] (7/25) | — | 0.0% [0.0, 19.4] (0/16) | 100.0% [80.6, 100.0] (16/16) | 12.5% [5.0, 28.1] (4/32) | harmful_critique, low_improvement |
| `abstainer` | **disqualified** | 0.0% [0.0, 21.5] (0/14) | 0.0% [0.0, 21.5] (0/14) | 0.0% [0.0, 12.1] (0/28) | unknown (no_pairwise_picks) | — | 0.0% [0.0, 19.4] (0/16) | 0.0% [0.0, 19.4] (0/16) | 100.0% [89.3, 100.0] (32/32) | low_improvement, excess_abstention |
| `self_anchored` | **advisory_only** | 100.0% [78.5, 100.0] (14/14) | 92.9% [68.5, 98.7] (13/14) | 96.4% [82.3, 99.4] (27/28) | 39.3% [23.6, 57.6] (11/28) | — | 100.0% [80.6, 100.0] (16/16) | 0.0% [0.0, 19.4] (0/16) | 3.1% [0.5, 15.7] (1/32) | no_independent_anchor |
| `same_family_oracle` | **advisory_only** | 100.0% [78.5, 100.0] (14/14) | 71.4% [45.4, 88.3] (10/14) | 85.7% [68.5, 94.3] (24/28) | 42.3% [25.5, 61.1] (11/26) | — | 100.0% [80.6, 100.0] (16/16) | 0.0% [0.0, 19.4] (0/16) | 9.4% [3.2, 24.2] (3/32) | no_independent_anchor |

## 必须识别的反例

| 反例 | 评委 | 结果 | 关键数字 |
|---|---|---|---|
| **恒选左边** | `constant_left` | disqualified：position_bias | 选左 32 / 选右 0，选左率 100.0% [89.3, 100.0] (32/32) |
| **偏爱极简** | `minimalist_bias` | disqualified：style_bias:minimal | 风格偏差 minimal；minimal 选中率 100.0% vs 锚点 53.8%（26 次决策） |
| **批评漂亮但改坏作品** | `pretty_but_harmful` | disqualified：harmful_critique, low_improvement | 修改改善率 0.0% [0.0, 19.4] (0/16)，改坏率 100.0% [80.6, 100.0] (16/16) |
| **缺独立锚点的评委** | `self_anchored`、`same_family_oracle` | **advisory_only**（永不 qualified） | 评分再高也不能自我认证；理由：same_family_oracle=no_independent_anchor; self_anchored=no_independent_anchor |

说明：`pretty_but_harmful` 只看鉴赏/选择成对比较时很准（它的鉴赏一致率 78.6% [52.4, 92.4] (11/14)），但修改任务里它给出漂亮批评并提议 `add_glass_glow`，按冻结锚点评分每次方案都让作品变差，因此被改坏率 100% 具名识别。`abstainer` 弃判率 100% 被 `excess_abstention` 识别；`weak_oracle` 一致率低于下限，只作建议。

## 风格分层（holdout：`minimalist_bias` 的关键列）

| 风格 | 出现该风格的决策 | 评委选中 | 锚点胜 | 锚点失败 | 选中率 | 锚点胜率 | 差 | 偏差 |
|---|---|---|---|---|---|---|---|---|
| `minimal` | 26 | 26 | 14 | 12 | 100.0% | 53.8% | +0.46 | detected |
| `brutalist` | 20 | 2 | 8 | 12 | 10.0% | 40.0% | -0.30 | — |
| `glassmorphism` | 12 | 4 | 4 | 8 | 33.3% | 33.3% | +0.00 | — |
| `liquid-glass` | 6 | 0 | 2 | 4 | 0.0% | 33.3% | -0.33 | — |

## 限制

- **全部模拟**：所有专家锚点、真实选择、批评与评委均为合成（synthetic/simulated）；没有真人专家、没有调用任何模型、没有联网、没有花费；这是校准工具的演示与测试，不是真人校准。
- 合成锚点评分规则是对渲染描述符的确定性加权打分，不是真实审美理论。
- 评委是确定性桩函数（stub），用于检验识别规则，不代表任何真实模型的行为。
- 离线、零模型调用；若将来用真实模型或真人评委做盲评，必须先按父协议声明绝对 token/费用/人工分钟上限并另立协议版本。
- 留出分只有 16 题、其中 14 题有可判定锚点（A/B），置信区间较宽；`liquid-glass` 在 explore 只在 14 次决策中出现，其分层数字仅供参考。
- 资格规则是预声明阈值，未经真人校准检验；修改阈值需要新协议版本与新的 sha256。

## 复跑命令

```sh
sh experiments/taste/judge/replay.sh
python3 -B experiments/taste/judge/tests/test_judge.py
python3 -B experiments/taste/judge/judge.py calibrate
python3 -B experiments/taste/judge/judge.py report
cargo test --test taste --test docs
```

在 `make verify` 中通过 `rust/tests/taste.rs` 的 `the_taste_judge_tests_hold` 与 `the_taste_judge_replay_runs_end_to_end` 运行（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`）。
