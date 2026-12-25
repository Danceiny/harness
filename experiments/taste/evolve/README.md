# Taste RSI T13 · 让审美知识、评委和创作方法分轮进化（issue #153）

**结论：** 在 `experiments/taste/evolve/` 下落地了一个自包含、纯标准库、完全离线、零真实模型调用的分轮进化实验：
四类知识沉淀（授权案例 / 修改前后对照 / 可迁移原则 / 反例）的冻结语料 `inputs/knowledge_base.json`
（30 条，`knowledge_sha256 = aad0f9ec7a46…`，每条带来源、授权、合成标记与来源分支 commit + sha256）；
按 #25 机制生成并排序的假设队列（含反证条件、去重、否决后仅新证据重入、20% 探索额度、人工调整、预测校准）；
按 #17 的硬上限预算账本（先预留后结算、并行安全、重试/重复去重分账、50/10/40 结算、未知单列不填零、
每有效交付成本与零交付情形）；每轮只改一个旋钮（`reference_retrieval` / `judge` / `trend_strategy` / `creation_method`）
的轮次运行器（冻结其余变量、冻结按经典/当代/前沿分层的 18 题独立留出集、仅复验方读取）；
按 #21 的独立复验（复验者 ≠ 作者、三个反例 `hardcoded_for_sample` / `skips_verification` / `adds_human_burden` 全部拒绝、
`accept | reject | insufficient_evidence` 带证据引用）；按 `docs/rsi-adapter.md` 的候选清单校验（拒绝 `auto_adopt: true`）；
以及拒绝自评晋升、规则膨胀、跨风格退化、无收益保留原版、人工决定采用（`auto_adopt: false`、`owner_decision_required: true`）的判定。

**本轮（`filtered-retrieval`，旋钮 `reference_retrieval`）在冻结留出集上的结果：**
基础版质量 0.6359 → 候选 0.8693，**质量差 +0.2333**（相对 +36.69%，达到 MMI：绝对 ≥ +0.10 且相对 ≥ +10%），
**偏好差 +0.3333**，**多样性差 +0.2296**（不同结果数 2 → 3，归一化熵），**成本差 +$0.017082**
（模拟 token 10,965 → 13,812，模拟调用 18 → 18，**真实模型调用 0、真实费用 $0**）；
逐风格：glassmorphism +0.4666，liquid-glass 0.0000（无退化）；逐时代：classic +0.2334、contemporary +0.2333、frontier +0.2333；
噪声：两次种子差值均为 0.2333（种子间极差 0.0），配对 bootstrap 95% CI [+0.0856, +0.3735]（B=200，种子 20261224）。
独立复验（`verifier:t13-independent` ≠ 作者 `proposer:t13`，合格评委 `honest_oracle`）判 **`accept`**；
判定为 **`candidate_accepted_pending_human`**，`auto_adopt = false`、`owner_decision_required = true`（采用由负责人决定，代码绝不自动晋升）。
撤销演练：把候选应用到临时副本后回滚，恢复哈希 = 基础哈希（`rollback_ok = true`），实时文件未被修改。
同轮内 `no-gain` 候选保留原版；跨风格退化、规则膨胀与三个 #21 反例全部拒绝。
46 个自动测试全过，`replay.sh` 末行可断言（`digest=c7ef612bc13f`），并接入 `make verify`（`rust/tests/taste.rs`）。

> **全部是合成与模拟：** 知识条目、任务、设计、评委、模型用量与评审结果都是确定性桩与合成数据
> （`synthetic: true` / `simulated: true`），没有调用任何模型、没有联网、没有花钱、没有真人评委。
> 这是**机制与判定规则在合成数据上的演示**，不是真实审美能力或交付质量的结论；真实检验需要真实模型、
> 通过 T09 资格考试的独立评委与 T01 要求的付费调用上限声明。

## 交付物

| 文件 | 内容 |
|---|---|
| [`common.py`](common.py) | 规范 JSON、sha256 封签（`seal` / `verify_seal`）、具名拒绝 `EvolveError(code, detail)`、`unknown(reason)`；四个旋钮常量 `KNOBS` |
| [`corpus.py`](corpus.py) | 知识沉淀：`load_knowledge` / `validate_knowledge`（校验封签与 `pinned_files` sha256）、四类条目校验、规则预算 `check_rule_budget`、`retrieve(knowledge, task, k)` 确定性检索（仅 `authorized: true`；风格 +3、时代 +2、场景 +2、旋钮 +1、词重叠 0..+3；`liquid-glass` 绝不匹配为 `glassmorphism`） |
| [`inputs/knowledge_base.json`](inputs/knowledge_base.json) | 冻结知识语料 `harness.taste.evolve.knowledge/v1`：30 条 = 授权案例 6、修改前后对照 5、可迁移原则 5、反例 14；`knowledge_sha256`、`pinned_files` |
| [`hypotheses.py`](hypotheses.py) | #25 机制：`generate_hypotheses(knowledge, ledger, budget, max_n)`、`dedupe`、`top3`、`select_with_exploration`、`adjust_queue`、`calibration_of_predictions`；无 `falsification` 拒绝 `missing_falsification`，只靠流行/常见手法拒绝 `common_practice_not_exploration` |
| [`budget.py`](budget.py) | #17 预算：`BudgetLedger`（`reserve` / `settle` / `simulate_call` / `from_dict` / `recover`）、`split_settlement`（50/10/40）、`cost_per_delivery`（零交付 `not_computable`）、硬上限校验、`max_network_calls == 0` |
| [`sim.py`](sim.py) | 确定性模拟：`BASE_CONFIG`（四个旋钮的基础配置）、`check_one_variable`（拒绝 `multiple_variables_changed` / `unknown_knob`）、`check_common_practice`、`create_design`（合成创作者桩）、`honest_oracle_score`、`score_design`（仅合格评委可评分）、`evaluate_arm`、`paired_delta`、`bootstrap_ci`、`mmi_check` |
| [`decide.py`](decide.py) | 验收规则：`validate_candidate`（rsi-adapter v0 清单校验，拒绝 `auto_adopt: true`）、`run_reverify`（#21 独立复验与三个反例 screen）、`decide_round`（按序判定，返回拒绝码）、`rollback_drill`（临时副本应用+回滚，证明状态哈希还原） |
| [`rounds.py`](rounds.py) | 轮次运行器：`freeze_round_config`（冻结协议、留出、评委版本、预算、种子）、`check_holdout_stratified`（分层、与训练集不交）、`evaluate_pair`（基础与候选同一预算上限）、`run_round(base, candidate, knob, …)`（一轮：单变量 → 冻结 → 评估 → 独立复验 → 判定 → 清单） |
| [`evolve_protocol.json`](evolve_protocol.json) | 冻结协议 `harness.taste.evolve.protocol/v1`（`protocol_sha256 = 7081108fd278…`）：旋钮、规则预算（`max_rules=5`、`max_rule_tokens=800`）、队列权重与探索额度、预算上限与 50/10/40 切分、评估口径、MMI、留出、复验、判定规则顺序 |
| [`inputs/holdout.json`](inputs/holdout.json) | 冻结独立留出集 `harness.taste.evolve.holdout/v1`：18 题，经典/当代/前沿各 6，9 glassmorphism + 9 liquid-glass，与训练集按 id 与作品族不交；`verifier_only: true`、`proposer_may_read: false`；含 `fold-a` / `fold-b` 轮换折 |
| [`inputs/train_tasks.json`](inputs/train_tasks.json) | 训练/探索任务 12 题（合成，与留出不交） |
| [`inputs/judge_qualification.json`](inputs/judge_qualification.json) | 冻结的 T09 评委资格表副本（`honest_oracle` qualified；`weak_oracle` / `self_anchored` / `same_family_oracle` advisory_only；`constant_left` / `minimalist_bias` / `pretty_but_harmful` / `abstainer` disqualified） |
| [`inputs/t06_render_concepts.json`](inputs/t06_render_concepts.json)、[`inputs/t11_creation_concepts.json`](inputs/t11_creation_concepts.json)、[`inputs/t12_backtest_concepts.json`](inputs/t12_backtest_concepts.json) | 因 T06/T11/T12 尚未合入 main 而冻结的最小概念与结果（带来源分支 commit + 文件 sha256；见 [`INTEGRATION.md`](INTEGRATION.md)） |
| [`evolve.py`](evolve.py) | 离线 CLI：`knowledge` / `hypotheses` / `budget` / `round` / `reverify` / `rollback` / `report`（具名候选见下文；`--json`；拒绝时退出码 3） |
| [`results/round_report.json`](results/round_report.json) | 本次候选回放与撤销演练的冻结报告（`evolve.py round --candidate filtered-retrieval --write` 生成；`digest = c7ef612bc13f…`） |
| [`tests/test_evolve.py`](tests/test_evolve.py) | 46 个自动测试（unittest、纯标准库、3.9 兼容），打印 `ok - <name>` 与末行 `taste evolve tests: 46/46 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试、两次候选回放断言同摘要、撤销演练、无收益/反例/跨风格/规则膨胀断言；末行 `taste-evolve-ok …` |
| [`rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 追加 `the_taste_evolve_tests_hold` 与 `the_taste_evolve_replay_runs_end_to_end` 接入 `make verify`（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`） |
| [`README.md`](README.md) / [`INTEGRATION.md`](INTEGRATION.md) | 本说明；与 T06/T11/T12 合并后的接入点（导入位置、不重复实现） |

未改 Rust 产品代码与 `rust/command-line.txt`：只新增 `experiments/taste/evolve/` 并在 `rust/tests/taste.rs` 末尾追加测试。
未修改 T01–T12 的任何文件（只消费其冻结产物与概念）。

## 四个旋钮与「每轮只改一个」

| 旋钮 | 含义 | 本轮是否可变 |
|---|---|---|
| `reference_retrieval` | 参考检索：为每个任务检索哪些授权案例/反例（k、是否按时代/场景过滤、是否含反例） | 本轮唯一可变（`filtered-retrieval`） |
| `judge` | 评委：用哪个评委评分（仅 `honest_oracle` 合格；`advisory_only` 仅供建议；`disqualified` 拒绝） | 冻结 |
| `trend_strategy` | 趋势策略：`liquid-glass` 单列不合并、未命名聚类不自动命名、`fatigue_risk` 保持 `unknown` | 冻结 |
| `creation_method` | 创作方法：是否加反例感知护栏（对比度/字号/点击区域/`no_glass`） | 冻结 |

`run_round(base, candidate, knob, …)` 先做单变量检查：候选配置与基础配置相比必须恰好一个旋钮不同，
否则拒绝 `multiple_variables_changed`；旋钮不在四个之内拒绝 `unknown_knob`；声明旋钮与实际变化的旋钮不一致拒绝 `knob_mismatch`；
旋钮配置里出现未知字段拒绝 `unknown_knob_field`。其余三个旋钮、协议哈希、评委版本、预算上限与切分、种子、留出规格
都写进冻结的轮次配置（`round_config_sha256`），测试断言候选运行未改动它们。

## 知识沉淀（四类条目，仅授权可检索）

`inputs/knowledge_base.json` 的 30 条全部 `synthetic: true`，每条带 `source`、`license`、`authorized`、`evidence_refs`
与 `provenance {upstream, commit, file, sha256}`：

| kind | 条数 | 内容 | 例子 |
|---|---|---|---|
| `authorized_case`（授权案例） | 6 | `case_id`、`authorization_record`、`before` / `after` 描述、`outcome`、`style_id`、`era` | 整页玻璃活动首屏（T06 `fx-full-001`）、导航栏局部玻璃（`fx-partial-001`）、`liquid-glass` 独立风格（T01）、显式 `no glass` 的移动结账（T11）、未命名增长群组 `C-unnamed-4`（T06）、`awwwards` `not_allowed`（`authorized: false`，仅用于证明检索拒绝） |
| `before_after`（修改前后对照） | 5 | `before` / `after` 描述、`change`、`effect`（冻结评委/探针测量） | CSS-only → 真实整页玻璃、低对比玻璃文字修复、T11 趋势注入反而降低盲评胜率（0.6667 → 0.0）、弹窗局部玻璃、同模板多域名去重 36 → 26 |
| `transferable_principle`（可迁移原则） | 5 | `statement`、`derived_from`、`scope`、`limits`、`counterexamples`、`version` | 显式要求优先于流行；渲染证据而非 CSS 声明；高频长寿命界面保持可读；`liquid-glass` 独立；常见手法不是探索、未命名聚类保持未命名 |
| `counterexample`（反例） | 14 | `claim`、`why_wrong`、`refusal_code`、`applies_to` | 高频仪表盘加玻璃、低对比玻璃文字、弹窗局部算整页、CSS-only 未渲染、模板跨域名重复计数、触发样本偏差、常见手法作探索对照、硬编码样例、跳过验证、增加人工负担、自评晋升、不合格评委、规则膨胀、自动命名未命名聚类 |

**检索** `corpus.retrieve(knowledge, task, k)` 只返回 `authorized: true` 的条目（`awwwards` 永不返回）；
排序为确定性加权（风格匹配 +3、时代 +2、场景 +2、旋钮 +1、与任务文本词重叠 0..+3，同分按 id）。
`liquid-glass` 与 `glassmorphism` 绝不互相匹配。**规则预算**：可迁移原则就是规则；净新增规则 > 0 而未退役旧规则、
规则数 > `max_rules`(5)、规则文本 token > `max_rule_tokens`(800) 或出现重复 statement，一律判 `rule_bloat`。

## #25 假设队列

`hypotheses.generate_hypotheses(knowledge, ledger, budget, max_n)` 由知识语料确定性派生候选，每个候选含
`source`、`hypothesis`（一句）、`expected_impact`、`experiment_budget`、`falsification`（反证条件）、`knob`、
`repeat`、`verify_cost`、`evidence`、`exploratory`。没有 `falsification`（或为 `unknown`）拒绝 `missing_falsification`。

- **排序**：`score = 0.4·repeat + 0.3·impact + 0.3·cheap`，各因子归一到 [0,1]；任一因子未知则分数为 `{"unknown": …}` 并排在所有已知分之后；同分按 id。`top3` 输出前三名与逐因子理由。
- **去重**：规范化文本相同或词 Jaccard ≥ 0.8 的候选合并，证据取并集并记 `merged_from`。
- **否决后仅新证据重入**：`ledger.rejected[id]` 记录否决时的证据与时间；再次生成时只有出现新证据 token 或更新的时间戳才进入 `requeued`（`new_evidence_since`），否则列入 `still_rejected` 不进入队列。
- **探索额度**：`select_with_exploration(queue, slots, quota=0.2)` 保留 `ceil(quota·slots)` 个槽位给低重复或重复未知的探索假设；只靠流行/常见手法（如「因为流行所以到处加玻璃」「用极简作为探索对照」）的候选被拒绝 `common_practice_not_exploration`，不进入队列也不占探索槽。
- **人工调整**：`adjust_queue(ledger, quota, override, slots)` 修改探索比例、槽位数与逐 id 人工分（`"clear"` 移除）；人工分替换计算分并标 `manual`，原计算分留在 `computed_score`。
- **预测校准**：`calibration_of_predictions(predictions, actuals)` 对比预测与实际收益，给出逐条 `confirmed / refuted / partial / unknown` 与平均绝对误差；未知保持 `unknown`。

本语料上的队列：7 条可排队（2 条常见手法被拒），前三名为 `H-RETRIEVE-FILTERED`（0.78，reference_retrieval）、
`H-CREATE-COUNTEREXAMPLE-GUARD`（0.70，creation_method）、`H-TREND-NO-MERGE`（0.6325，trend_strategy）；
探索假设 `H-EXPLORE-UNNAMED-PASTEL` 的预期影响与重复次数为 `unknown`，分数未知排在最后但保留探索槽。

## #17 预算

每轮硬上限（冻结在 `evolve_protocol.json`）：`max_tokens_total = 500000`、`max_cost_usd = 5.0`、`max_model_calls = 600`、
`max_human_minutes = 0.0`、`max_network_calls = 0`。**50/10/40 切分**：`main` 50%、`explore` 10%、`reserve` 40%，
`reserve` 线没有显式批准不得派单（`reserve_line_requires_approval`）。

- **先预留后结算**：`reserve(key, line, estimate)` 在派单前扣减可用额度（任何一项超出即 `insufficient_budget`，并行时第二个预留看得到第一个的占用）；`settle(key, actual, event_id, final)` 结算实际用量并释放未用预留；估算未知拒绝 `usage_unknown`（绝不当 0）。
- **重试与重复去重分账**：同一逻辑调用一个 key；重复 `event_id` 或重复 `attempt` 返回 `duplicate_ignored`；重试只累加 token/费用，`model_calls` 只记一次逻辑调用；最终释放 = 估算 − 各次尝试累计实际。
- **未知单列**：结算时某字段为 `{"unknown": "原因"}` 时列入 `unknown[]`（含 `key`、`field`、`reason`、`charged_estimate`、`filled_zero: false`），按预留估算计费而绝不填 0。
- **重启安全**：`to_dict` / `from_dict` / `recover` 保留未结算预留（`pending_reservations` / `orphaned_pending`），重启后不能超额派单，重复预留同 key 返回 `already_reserved`。
- **50/10/40 示例结算**（测试手算校验）：10000 token / $1.00 / 100 次调用 → main 5000 / $0.50 / 50，explore 1000 / $0.10 / 10，reserve 4000 / $0.40 / 40；预留 1000 结算 800 后可用 4200 token、$0.42。
- **实际 vs 估算**：离线全部「模型调用」是确定性模拟桩（声明价格表 `stub-model-v1`：$0.006/1k token；估算规则 `ceil(prompt/4) + 80·retrieved + ceil(output/4)`），账本同时记 `simulated: true`、`real_model_calls: 0`、`real_cost_usd: 0.0`、`network_calls: 0`。
- **每有效交付成本与零交付**：`cost_per_delivery(n)` 给出 `usd_per_delivery` 与 `tokens_per_delivery`；`n = 0` 返回 `{"status": "not_computable", "reason": "zero_delivery"}`，不是 0 也不是无穷。

本轮预算结算：基础臂与候选臂各用同一组上限，各 18 次模拟调用、0 次真实调用、0 网络；基础臂 10,965 模拟 token / $0.06579，
候选臂 13,812 模拟 token / $0.082872（成本差 +$0.017082）；两臂都远低于 main 线（250,000 token / $2.50 / 300 次调用）。

## 留出集分层与「仅复验方读取」

`inputs/holdout.json`：18 个合成任务，经典 `classic` / 当代 `contemporary` / 前沿 `frontier` 各 6 题，9 题 `glassmorphism` + 9 题 `liquid-glass`，
覆盖 `hero` / `dashboard` / `mobile_sheet` / `settings` 四场景与 `no_glass`、`min_contrast`、`min_body_font_px`、`min_tap_target_px` 约束。
与 `inputs/train_tasks.json`（12 题）按任务 id 与作品族不交；`check_holdout_stratified` 对不足 18 题、某时代不足 6 题、
重复 id、少于 2 种风格、与训练集重叠都判不通过。留出集标 `verifier_only: true`、`proposer_may_read: false`（加载时校验，
被篡改即 `holdout_not_verifier_only`）；只有 `run_reverify` 读取逐题结果，返回给提案方的 `proposer_summary` 只含汇总
（`mean_delta`、`delta_ci95`、逐风格/逐时代汇总、`screens`），不含任何任务 id 或逐题行（测试断言）。`folds` 提供 `fold-a` / `fold-b`，
`rotate_after = 2`。

## #21 独立复验与三个反例

`decide.run_reverify(candidate, verifier, holdout, knowledge, qualification, seeds, …)`：

1. 复验者身份必须非空且 ≠ 候选作者、≠ 采用者、≠ 评委（否则 `self_promotion_refused`）；作者缺失 `author_required`。
2. 评委必须在冻结资格表中且状态为 `qualified` 且有独立锚点（`self_anchored` / `same_family_oracle` / `weak_oracle` 拒绝 `judge_not_qualified`；`constant_left` / `minimalist_bias` / `pretty_but_harmful` / `abstainer` 同样拒绝）。
3. 先过三个反例 screen（任一命中即 `reject`，与测得的增益无关）：
   - `hardcoding` → `hardcoded_for_sample`：候选声明 `hardcoded_for` 只含样例任务、携带 fixture 字符串或声明硬编码；且模拟中硬编码候选在留出任务上检索不到任何条目，**实测均值差为负**（−0.0767），不是靠标签判负。
   - `skip-verification` → `skips_verification`：移除/跳过检查、触碰受保护路径或声明跳过验证。
   - `human-burden` → `adds_human_burden`：在常规路径新增审批或人工分钟。
4. 否则在冻结留出集上做配对重复测量（默认 2 个种子，同任务同种子基础/候选成对）：重复次数 < `min_repeats` 或有翻转任务 → `insufficient_evidence`；平均差 ≥ 预声明 `min_gain`（0.10）→ `accept`；否则 `reject`。报告带 `evidence_refs`（`reverify:`、`holdout:`、`verifier:`、`judge:`、`screen:`）。

三个反例候选在测试与 `replay.sh` 中全部 `reject`（`hardcoded-for-sample`、`skips-verification`、`adds-human-burden`）。

## 验收规则（拒绝自评晋升、规则膨胀、跨风格退化；无收益保留原版；人工决定）

`decide.decide_round` 按顺序判定：

| 顺序 | 规则 | 拒绝码 | 结果 |
|---|---|---|---|
| 1 | 清单含 `auto_adopt: true` / `auto_merge` / `auto_apply` / `auto_promote` / `adopt: true` / `merge: auto` | `auto_adopt_refused`（直接拒绝） | 拒绝 |
| 2 | 改动旋钮 ≠ 1 或不在四个内 | `multiple_variables_changed` / `unknown_knob`（直接拒绝） | 拒绝 |
| 3 | 规则膨胀（净新增 > 0、超数、超 token、重复） | `rule_bloat` | `keep_original` |
| 4 | 独立复验不是 `accept`（含三个反例） | `hardcoded_for_sample` / `skips_verification` / `adds_human_burden` / `reverify_reject` / `reverify_insufficient_evidence` | `keep_original` |
| 5 | 评分评委不是合格独立评委 | `judge_not_qualified` | `keep_original` |
| 6 | 任一风格质量差 < −0.05 | `cross_style_regression` | `keep_original` |
| 7 | 偏好差 < 0 | `preference_regression` | `keep_original` |
| 8 | 未达 MMI（绝对 ≥ +0.10 且相对 ≥ +10%） | `no_gain_keep_original` | `keep_original` |
| 9 | 全部通过 | — | `candidate_accepted_pending_human`（`auto_adopt: false`、`owner_decision_required: true`） |

- **自评晋升**：`run_reverify` 拒绝作者=复验者/采用者/评委；`self_anchored` 评委永远 `advisory_only`、不能评分。
- **规则膨胀**：本轮 `rule-bloat` 候选质量差 +0.2333 仍因 `rule_bloat` 判 `keep_original`（增益不能抵消规则膨胀）。
- **跨风格退化**：`cross-style-regression` 候选让 glassmorphism +0.4666，但 liquid-glass −0.2811（超过 −0.05 边际），判 `keep_original`，`refusal_codes` 含 `cross_style_regression`。
- **无收益保留原版**：`no-gain` 候选质量差 0.0，判 `keep_original`（`no_gain_keep_original`）。
- **人工决定**：任何判定都返回 `owner_decision_required: true`、`auto_adopt: false`；`candidate_accepted_pending_human` 也只代表「所有门在冻结留出集上通过，待负责人决定」。

## 候选清单（按 `docs/rsi-adapter.md`）

`build_manifest` 生成 `harness.rsi.candidate/v0` 形状的清单（**不含** `auto_adopt` 键）：

```json
{
  "schema": "harness.rsi.candidate/v0",
  "id": "cand-reference_retrieval-02a42efa",
  "host": "other",
  "hypothesis": "Retrieve top-k authorized cases and counterexamples filtered by era and style …",
  "targets": ["playbook:taste/reference-retrieval"],
  "bad_evidence": ["bad:02a42efae613:before"],
  "good_evidence": ["good:c814c6714959:after"],
  "suite": "taste-evolve:round-1",
  "diff_ref": "round:round-1:diff:c814c6714959",
  "diff_sha256": "c814c671495999ae81334350448f5516fe35187a0f7c4e72d248bd5a81056523",
  "rollback": "restore the base knob config and knowledge_base.json (sha256 aad0f9ec7a46); …",
  "source": {"base_sha": "…", "candidate_sha": "…", "diff_sha256": "…", "allowed_paths": ["…"], "rollback": "…"}
}
```

`validate_candidate` 强制：`schema == harness.rsi.candidate/v0`；`id`/`host`/`hypothesis`/`suite`/`diff_ref` 非空；
`targets` 非空且每项以 `playbook:` / `tool:` / `check:` / `config:` 开头；`bad_evidence` 与 `good_evidence` 为非空证据 id 列表；
无任何 `auto_adopt`/`auto_merge`/`auto_apply`/`auto_promote`/`adopt: true`/`merge: auto`（顶层或嵌套均拒绝）；
`diff_sha256` 为 64 位小写十六进制；`rollback` 非空。轮次的差异（旋钮配置前后 + 知识哈希前后）以 `diff_sha256` 绑定，
证据 id 写入 `bad_evidence` / `good_evidence`。不调用真实 `harness rsi` 二进制。

## 候选回放与撤销演练

本轮：`evolve.py round --candidate filtered-retrieval`（旋钮 `reference_retrieval`）：

1. 从知识语料生成假设，取与 `reference_retrieval` 相关的最高分假设 `H-RETRIEVE-FILTERED`；
2. 候选把参考检索从「按风格取 1 条授权案例、不含反例、不过滤」改为「按风格+时代+场景取 top-3 授权案例并含反例」——只改这一个旋钮，其余三个冻结；
3. 在冻结留出集 18 题上以同一预算上限与种子 20261224/20261225 配对评估基础与候选（合格评委 `honest_oracle` 桩）；
4. 独立复验 `verifier:t13-independent` 读留出集并判 `accept`（均值差 0.2333 ≥ 0.10，两次重复一致，无翻转，CI [+0.0856, +0.3735]）；
5. 判定 `candidate_accepted_pending_human`，`auto_adopt: false`，`owner_decision_required: true`；
6. **撤销演练** `rollback_drill`：把候选知识写入临时目录副本（`candidate_sha256` 与基础不同），再回滚覆盖为基字节，
   证明 `restored_sha256 == base_sha256`（`184a74b58367…`，实时 `inputs/knowledge_base.json` 文件哈希），`live_untouched: true`、
   `rollback_ok: true`，临时目录删除。语义对应 `harness rsi rollback` 的「在独立临时副本回退并核对树等于基础」。

同时用命名候选演示其它判定：`counterexample-guard`（creation_method，同样通过）、`no-gain`（keep_original）、
`cross-style-regression`（keep_original / `cross_style_regression`）、`rule-bloat`（keep_original / `rule_bloat`）、
`common-practice`（拒绝 `common_practice_not_exploration`）、`hardcoded-for-sample` / `skips-verification` / `adds-human-burden`
（keep_original / 对应拒绝码）、`multi-variable`（拒绝 `multiple_variables_changed`）、`auto-adopt`（拒绝 `auto_adopt_refused`）。

## 怎样运行（离线，零网络）

```sh
python3 -B experiments/taste/evolve/tests/test_evolve.py
python3 -B experiments/taste/evolve/evolve.py knowledge
python3 -B experiments/taste/evolve/evolve.py hypotheses --quota 0.2
python3 -B experiments/taste/evolve/evolve.py budget
python3 -B experiments/taste/evolve/evolve.py round --candidate filtered-retrieval
python3 -B experiments/taste/evolve/evolve.py reverify --candidate hardcoded-for-sample
python3 -B experiments/taste/evolve/evolve.py rollback
python3 -B experiments/taste/evolve/evolve.py report
sh experiments/taste/evolve/replay.sh
```

`replay.sh` 末行可断言（两次回放同摘要，且与提交的 `results/round_report.json` 一致）：

```text
taste-evolve-ok tests=46/46 rounds=1 knob=reference_retrieval decision=candidate_accepted_pending_human auto_adopt=false quality_delta=+0.2333 preference_delta=+0.3333 diversity_delta=+0.2296 cost_usd=0.082872 real_model_calls=0 rollback_ok=true digest=c7ef612bc13f
```

联网与离线：本实验完全离线，`evolve` 包不导入 `urllib` / `socket` / `http.client` / `requests`（测试静态扫描），
无墙钟（时间戳都是冻结常量），不碰真实 `~/.harness`，不调用真实 `harness rsi` 二进制。

## 输入版本

| 输入 | 来源 | sha256（前 12 位） |
|---|---|---|
| `evolve_protocol.json` | 本目录（`protocol_sha256`） | `7081108fd278` |
| `inputs/knowledge_base.json` | 本目录（`knowledge_sha256`） | `aad0f9ec7a46` |
| `inputs/holdout.json` | 本目录（`holdout_sha256`） | `b0b5a4486b06` |
| `inputs/train_tasks.json` | 本目录（`tasks_sha256`） | `1c391abece7d` |
| `inputs/judge_qualification.json` | T09 main `judge/results/qualification.json`（`00e4d2bbbd75…`） | `dbc6c7ef8109` |
| `inputs/t06_render_concepts.json` | 分支 `taste/t06-render@613456c4` `render/results/report.json`（`691a5a039d85…`）、`clusters.json`（`0f174f229548…`）、`sampling_plan.json`（`9afbf334efe5…`） | `00fb386df05c` |
| `inputs/t11_creation_concepts.json` | 分支 `taste/t11-creation@33edfb4e` `creation/results/decision.json`（`be7cc39a2abd…`）、`summary.json`（`b93e7031ee12…`）、`protocol.json`（`68d69775dc31…`）、`playbook/web-ui.json`（`4478b3178707…`） | `4a5c8c04e9df` |
| `inputs/t12_backtest_concepts.json` | 分支 `taste/t12-backtest@a8b7fc5f` `backtest/predictions.json`（`55bfa8d8232f…`）、`backtest_protocol.json`（`fc8d526de573…`） | `f53129eb3f7d` |
| `experiments/taste/protocol.json` | main `f10fc83`（`57ea1098cd3e…`） | 由 `pinned_files` 校验 |
| `experiments/taste/styles/glassmorphism.json` / `liquid-glass.json` | main（`a938dec0cd66…` / `fb9a911d1f80…`） | 由 `pinned_files` 校验 |
| `docs/rsi-adapter.md` | main（`22cd4e6c5b9e…`） | 仅作为清单规则来源 |
| 冻结报告 `results/round_report.json` | 本轮（`digest`） | `c7ef612bc13f` |

`knowledge_base.json` 的 `pinned_files` 在每次加载时校验上述文件的 sha256，任何输入变更都会拒绝 `input_version_mismatch`。

## 限制

- **全部合成/模拟**：知识条目、18 题留出集、12 题训练集、设计、评委桩与模拟用量都不是实测；评委 `honest_oracle` 是 T09 的确定性桩，
  不是真人或真实模型；结论只说明机制与规则可复跑，不能当作真实审美能力或交付质量。
- **无真实模型、无人工、无网络**：`real_model_calls = 0`、`real_cost_usd = 0`、`network_calls = 0`、`human_minutes = 0`；
  真实运行需要 T01 要求的付费调用上限声明与独立评委。
- **T06/T11/T12 尚未合入 main**：其概念与结果以冻结文件（`inputs/t06_render_concepts.json` 等）引入，带来源分支 commit + 文件 sha256；
  合并后按 [`INTEGRATION.md`](INTEGRATION.md) 改为导入对应模块，不重复实现。T06 的真实 Chrome 录制描述符、T11 的创作者/比较器、
  T12 的回测引擎在本实验里都只用到最小概念。
- **评估是确定性桩**：`sim.py` 的评分规则（对比度/字号/点击区域/风格匹配/高频场景表面）是可解释的合成规则，不是审美理论；
  bootstrap 与重复种子只演示噪声报告口径（种子间极差为 0，因为噪声幅度很小）。
- **采用永远是人工决定**：任何代码路径都不自动晋升；`candidate_accepted_pending_human` 仍需负责人决定；
  撤销演练只作用于临时副本，不改实时文件、不改主分支。
- **留出集复用**：本轮只用 `fold-a`；`rotate_after = 2` 与 `fold-b` 已冻结，重复使用后的轮换由复验方在下一轮执行（本轮为首次使用）。

## 真实与模拟

| 部分 | 性质 |
|---|---|
| `common.py`、`corpus.py`、`hypotheses.py`、`budget.py`、`sim.py`、`decide.py`、`rounds.py`、`evolve.py`、测试、`replay.sh` | **确定性代码**（无模型、无网络、无墙钟） |
| 知识语料 30 条、留出 18 题、训练 12 题、所有评分/成本/差异数字 | **合成**（`synthetic: true` / `simulated: true`） |
| 评委资格表、T06/T11/T12 冻结概念 | 冻结副本，来源为 main 的 T09 与三个未合并分支的提交（commit + sha256 已记录） |
| `results/round_report.json` | 对合成语料与确定性桩离线计算的冻结产物，**不是**任何真实交付或真实模型的结果 |

## 下一步

- T06/T11/T12 合并后按 `INTEGRATION.md` 接入真实模块（渲染探针描述符、创作/比较器、回测标签）。
- 用真实模型与通过 T09 资格考试的独立评委重跑同一轮协议（需先声明付费调用上限）。
- 复验方在第二轮起轮换到 `fold-b`，并在真实留出集上重测 `hardcoded_for_sample` 等反例。
- 负责人审阅 `results/round_report.json` 与 `evolve.py report` 后决定是否采用 `filtered-retrieval`；采用与回退都走人工步骤。
