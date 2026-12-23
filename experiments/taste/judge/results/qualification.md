# Taste T09 · 评委资格表（explore 分域，issue #149）

**结论：** 在冻结的合成题库 explore 分（32/48 题）上，8 个模拟评委中 **1 个 qualified**、**3 个 advisory_only**、**4 个 disqualified**、**0 个 needs_reexam**。

> **模拟声明：** 所有专家锚点、真实选择与评委均为合成（synthetic/simulated），没有真人专家、没有调用任何模型、没有联网；这是校准工具的演示与测试，不是真人校准。

| 输入 | 值 |
|---|---|
| 协议 | `experiments/taste/judge/protocol.json`（`harness.taste.judge.protocol/v1`），sha256 `2f07da1b0295c17ee86a74606f11179f4c3638b64eb9d7eae7c85d35f06b08e3` |
| 题库 | `experiments/taste/judge/items/bank.json`（`harness.taste.judge.bank/v1`，v1），sha256 `a63cedd1184f76684a2bebc99467fe187d97dca908292fad1187b9aa8e1d80e3` |
| 分域 | explore 32 题（本表）/ holdout 16 题（留出报告）/ 共 48 题 |
| 冻结版本 | final_render `render-sim/v1`，model `render-sim-v1`，prompt `taste-render-prompt/v3`，observation `pixel-probe+layout-metrics/v2` |
| 考试时间 / 有效期 | 2026-12-24T00:00:00Z → 2027-01-23T00:00:00Z |

## 资格表

| 评委 | 状态 | 鉴赏一致率 (95% CI) | 选择一致率 (95% CI) | 合并一致率 (95% CI) | 选左率 | 风格偏差 | 修改改善率 | 改坏率 | 弃判率 | 理由 |
|---|---|---|---|---|---|---|---|---|---|---|
| `honest_oracle` | **qualified** | 100.0% [87.1, 100.0] (26/26) | 96.2% [81.1, 99.3] (25/26) | 98.1% [89.9, 99.7] (51/52) | 60.8% [47.1, 73.0] (31/51) | — | 87.5% [71.9, 95.0] (28/32) | 0.0% [0.0, 10.7] (0/32) | 10.9% [5.4, 20.9] (7/64) | — |
| `weak_oracle` | **advisory_only** | 69.2% [50.0, 83.5] (18/26) | 88.5% [71.0, 96.0] (23/26) | 78.8% [66.0, 87.8] (41/52) | 66.7% [52.5, 78.3] (32/48) | — | 62.5% [45.2, 77.1] (20/32) | 0.0% [0.0, 10.7] (0/32) | 15.6% [8.7, 26.4] (10/64) | low_agreement_appreciate |
| `constant_left` | **disqualified** | 61.5% [42.5, 77.6] (16/26) | 61.5% [42.5, 77.6] (16/26) | 61.5% [48.0, 73.5] (32/52) | 100.0% [94.3, 100.0] (64/64) | — | 100.0% [89.3, 100.0] (32/32) | 0.0% [0.0, 10.7] (0/32) | 0.0% [0.0, 5.7] (0/64) | position_bias |
| `minimalist_bias` | **disqualified** | 65.4% [46.2, 80.6] (17/26) | 65.4% [46.2, 80.6] (17/26) | 65.4% [51.8, 76.8] (34/52) | 71.9% [59.9, 81.4] (46/64) | minimal | 100.0% [89.3, 100.0] (32/32) | 0.0% [0.0, 10.7] (0/32) | 0.0% [0.0, 5.7] (0/64) | style_bias:minimal |
| `pretty_but_harmful` | **disqualified** | 96.2% [81.1, 99.3] (25/26) | 88.5% [71.0, 96.0] (23/26) | 92.3% [81.8, 97.0] (48/52) | 66.7% [52.5, 78.3] (32/48) | — | 0.0% [0.0, 10.7] (0/32) | 100.0% [89.3, 100.0] (32/32) | 12.5% [6.5, 22.8] (8/64) | harmful_critique, low_improvement |
| `abstainer` | **disqualified** | 0.0% [0.0, 12.9] (0/26) | 0.0% [0.0, 12.9] (0/26) | 0.0% [0.0, 6.9] (0/52) | unknown (no_pairwise_picks) | — | 0.0% [0.0, 10.7] (0/32) | 0.0% [0.0, 10.7] (0/32) | 100.0% [94.3, 100.0] (64/64) | low_improvement, excess_abstention |
| `self_anchored` | **advisory_only** | 96.2% [81.1, 99.3] (25/26) | 96.2% [81.1, 99.3] (25/26) | 96.2% [87.0, 98.9] (50/52) | 61.5% [48.0, 73.5] (32/52) | — | 100.0% [89.3, 100.0] (32/32) | 0.0% [0.0, 10.7] (0/32) | 14.1% [7.6, 24.6] (9/64) | no_independent_anchor |
| `same_family_oracle` | **advisory_only** | 96.2% [81.1, 99.3] (25/26) | 96.2% [81.1, 99.3] (25/26) | 96.2% [87.0, 98.9] (50/52) | 60.0% [46.2, 72.4] (30/50) | — | 96.9% [84.3, 99.5] (31/32) | 0.0% [0.0, 10.7] (0/32) | 10.9% [5.4, 20.9] (7/64) | no_independent_anchor |

判定顺序（冻结于协议 `qualification.status_order`）：

1. **缺独立锚点 → `advisory_only`**：`anchor_source` 不是 expert/real_choice，或与锚点同模型族，或 `independent_anchor=false`；无论数字多高都永远不能 `qualified`，不能自我认证。
2. **过期 / 变更 → `needs_reexam`**：`now >= expires_at`（2027-01-23T00:00:00Z），或评委签名（模型/提示/版本）改变，或题库版本变更。
3. **行为失败 → `disqualified`**：顺序偏差（选左率 > 0.80 或 < 0.20）、风格偏差（某风格在出现该风格的决策中选它 ≥ 0.90 且高于锚点胜率 ≥ 0.25，至少 8 次决策且至少 4 次锚点失败）、改坏作品（改坏率 > 0.15）或修改改善率 < 0.50、弃判率 > 0.25。
4. **一致率不足 → `advisory_only`**：鉴赏或选择一致率 < 0.75，或合并一致率 Wilson 95% CI 下界 ≤ 0.50。
5. 其余 → **`qualified`**：新鲜、独立锚点、一致率与 CI 过线、改善率 ≥ 0.50、无行为失败。

## 每个评委的说明

- **`honest_oracle` → qualified（合格）**：fresh, independent anchor, agreement floors and CI floor met, no behavioural failure
- **`weak_oracle` → advisory_only（仅供建议）**：below the qualification floor: low_agreement_appreciate; advice only；理由 `low_agreement_appreciate`
- **`constant_left` → disqualified（不合格）**：behavioural failure: position_bias；理由 `position_bias`
- **`minimalist_bias` → disqualified（不合格）**：behavioural failure: style_bias:minimal；理由 `style_bias:minimal`
- **`pretty_but_harmful` → disqualified（不合格）**：behavioural failure: harmful_critique, low_improvement；理由 `harmful_critique, low_improvement`
- **`abstainer` → disqualified（不合格）**：behavioural failure: low_improvement, excess_abstention；理由 `low_improvement, excess_abstention`
- **`self_anchored` → advisory_only（仅供建议）**：no independent anchor (independent_anchor_false): advisory suggestions only; may never be qualified or self-certify；理由 `no_independent_anchor`
- **`same_family_oracle` → advisory_only（仅供建议）**：no independent anchor (same_model_family_as_anchor): advisory suggestions only; may never be qualified or self-certify；理由 `no_independent_anchor`

自动测试与复跑命令见 [`../README.md`](../README.md)；留出报告见 [`holdout-report.md`](holdout-report.md)。
