# T13 与 T06 / T11 / T12 的接入说明（INTEGRATION）

T13（`experiments/taste/evolve/`）在 `taste/t13-evolve` 分支上从 `origin/main` 出发时，T06（#146，分支 `taste/t06-render@613456c4`）、
T11（#151，分支 `taste/t11-creation@33edfb4e`）、T12（#152，分支 `taste/t12-backtest@a8b7fc5f`）**尚未合入 main**。
因此 T13 不导入 `experiments/taste/{render,creation,backtest}` 模块，只把用到的**最小概念与结果**冻结成带来源的 JSON：

| 冻结文件 | 来源分支与 commit | 源文件（sha256 前 12 位） |
|---|---|---|
| [`inputs/t06_render_concepts.json`](inputs/t06_render_concepts.json) | `taste/t06-render@613456c40bc2349b268bf4964bbb4ec1e251bc74` | `render/results/report.json`（`691a5a039d85…`）、`render/results/clusters.json`（`0f174f229548…`）、`render/sampling_plan.json`（`9afbf334efe5…`） |
| [`inputs/t11_creation_concepts.json`](inputs/t11_creation_concepts.json) | `taste/t11-creation@33edfb4e52cd1e2bc0c62e25165f8578c2f22450` | `creation/results/decision.json`（`be7cc39a2abd…`）、`creation/results/summary.json`（`b93e7031ee12…`）、`creation/protocol.json`（`68d69775dc31…`）、`creation/playbook/web-ui.json`（`4478b3178707…`） |
| [`inputs/t12_backtest_concepts.json`](inputs/t12_backtest_concepts.json) | `taste/t12-backtest@a8b7fc5f970033b416a8bb868663c7e04c719edd` | `backtest/predictions.json`（`55bfa8d8232f…`）、`backtest/backtest_protocol.json`（`fc8d526de573…`） |

每个冻结文件带 `provenance {upstream, commit, source_files: {path: sha256}}` 与自身封签 `frozen_input_sha256`；
`inputs/knowledge_base.json` 的 `pinned_files` 把它们的文件 sha256 钉住，加载时校验，变更即拒绝 `input_version_mismatch`。

## 合并后的接入点（导入而非重复实现）

三者合入 main 后，T13 在以下位置改为导入对应模块，删除冻结副本中的重复常量，**不复制它们的实现**：

| T13 现位置 | 合并后导入 | 用途 |
|---|---|---|
| `sim.py` 的 `retrieve_for_task` / `create_design` 中「渲染优先」概念（`K-TP-002`、`K-CX-003/004/005/006` 的判断） | `experiments/taste/render/probe.py`（`render_observation`）、`dedup.py`（`template_key`）、`bias.py`（触发偏差） | 用 T06 的渲染探针输出（`full_page_glass` / `partial_glass` / `modal_local_glass` / `css_only_not_rendered` / `not_glass`）与去重规则替代冻结阈值（0.60 / 0.25 / 10.0 / 3.0 / 0.95 / 0.15） |
| `sim.py` 的 `create_design`、`honest_oracle_score`、`preference_ok`；`rounds.evaluate_pair` | `experiments/taste/creation/brief.py`、`creator.py`、`constraints.py`、`budget.py`、`compare.py`（`run_comparison`）、`decide.py`（`decide_injection`） | 用 T11 的 brief 构造、创作者桩、约束检查与等额预算匿名成对比较替代 T13 的合成创作者与偏好检查；T11 的 MMI（相对 ≥ 10% 且绝对 ≥ +0.10）与 `auto_adopt: false` 规则与 T13 一致 |
| `inputs/t12_backtest_concepts.json` 的标签类型与 `insufficient_evidence` 判定 | `experiments/taste/backtest/backtest.py`（`run_backtest`、`decide`、`calibrate`） | 把 T13 每轮的「预测 vs 实际」校准（`hypotheses.calibration_of_predictions`）接到 T12 的冻结台账与标签规则：`simulated_blind` 永不 validated，`independent_blind` 是唯一可验证标签 |
| `inputs/judge_qualification.json` | `experiments/taste/judge/calibrate.py` / `results/qualification.json`（已在 main，无需等待） | 现在已是 main 文件的冻结副本；合并后可直接读取 `qualification.json`（或 `calibrate.qualify`）而不再钉副本 |
| `sim.py` 的 `BASE_CONFIG["trend_strategy"]` | `experiments/taste/trend/table.py`（`assess`）与 `experiments/taste/fatigue/classify.py` | 趋势策略旋钮的候选改为真正调用 T07 判定表（`fatigue_risk = unknown` / `leads_only` 护栏）与 T05 分类器 |

## 保持不变的部分（与 T06/T11/T12 合并无关）

- **知识沉淀与检索**（`corpus.py`、`inputs/knowledge_base.json`）：四类条目、授权过滤、规则预算、确定性检索是 T13 自己的逻辑；
  合并后把 `provenance.upstream` 从分支 commit 改为合入后的 main 文件（`pinned_files` 同步更新，重新封签）。
- **#25 假设队列**（`hypotheses.py`）、**#17 预算账本**（`budget.py`）：T13 自有，不依赖 T06/T11/T12。
- **轮次冻结、单变量规则、留出分层、#21 独立复验、三个反例 screen、rsi-adapter 清单校验、撤销演练**（`rounds.py`、`decide.py`）：
  T13 自有；合并后只需把 `sim.py` 的评估替身换成 T11 `compare.run_comparison` 与 T06 探针结果。
- **冻结输入文件**：合并前保留 `inputs/t06_render_concepts.json`、`inputs/t11_creation_concepts.json`、`inputs/t12_backtest_concepts.json`
  以保证离线可复跑；合并后的清理提交删除它们并更新 `knowledge_base.json` 的 `pinned_files` 与 `knowledge_sha256`，
  同时更新 `README.md` 的输入版本表。

## 顺序建议

1. T06、T11、T12 任一合入 main 后，先单独提交：`inputs/*_concepts.json` → 导入对应模块，并运行 `test_evolve.py` + `replay.sh` 确认 `digest` 按预期变化。
2. 三者全部合入后，重跑 `evolve.py round --candidate filtered-retrieval --write` 更新 `results/round_report.json`，
   并在 `rust/tests/taste.rs` 的 `the_taste_evolve_replay_runs_end_to_end` 中保持对 `tests=46/46` 与末行关键字段的断言。
3. 如需真实模型运行，先按 T01 协议声明付费调用上限（`per_call_max_tokens` / `per_call_max_cost_usd` / `per_run_*`），
   再把 `sim.py` 的模拟桩替换为真实调用与 T09 合格独立评委；在此之前 `real_model_calls = 0`。
