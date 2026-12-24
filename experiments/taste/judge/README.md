# Taste T09 · 校准独立审美评委与匿名成对比较（issue #149）

**结论：** 在 `experiments/taste/judge/` 下冻结了一份分域匿名成对比较题库（`items/bank.json`，48 题：
`hero` / `dashboard` / `mobile_sheet` / `settings` 四域 × classic / contemporary / frontier 三层风格；
explore 32 题用于校准与资格表、holdout 16 题留出报告）、一份带 `protocol_sha256` 的冻结协议
（`protocol.json`，`harness.taste.judge.protocol/v1`）、盲评擂台 `arena.py`、8 个确定性模拟评委
`judges.py`、校准与资格规则 `calibrate.py`、CLI `judge.py`、34 个自动测试与可断言末行的 `replay.sh`，
并接入 `make verify`（`rust/tests/taste.rs`）。在留出分上，三个必须识别的反例全部被**具名识别**：

| 反例 | 评委 | 留出分上的结果 | 识别的指标 |
|---|---|---|---|
| **恒选左边** | `constant_left` | `disqualified`（`position_bias`） | 选左率 100.0% [89.3, 100.0]（32/32） |
| **偏爱极简** | `minimalist_bias` | `disqualified`（`style_bias:minimal`） | `minimal` 出现时选中率 100.0% vs 锚点胜率 53.8%（26 次决策、12 次锚点失败） |
| **批评漂亮但改坏作品** | `pretty_but_harmful` | `disqualified`（`harmful_critique` + `low_improvement`） | 修改改善率 0.0%，改坏率 100.0%（16/16）；它的鉴赏一致率仍有 78.6% |
| **缺独立锚点的评委** | `self_anchored`、`same_family_oracle` | `advisory_only`（永不 `qualified`） | 合并一致率 96.4% / 85.7% 也不能自我认证；理由 `no_independent_anchor` |

同时 `honest_oracle` 通过考试（留出分合并一致率 100.0%，Wilson 95% CI [87.9, 100.0]；explore 分
100.0% [89.9, 99.7]），`weak_oracle` 一致率不足只作建议（holdout 60.7%），`abstainer` 因弃判率 100.0%
被 `excess_abstention` 识别并淘汰。

> **全部是模拟：** 所有专家锚点、真实选择、批评与评委均为**合成**（`synthetic: true`，评委是确定性桩函数
> stub），没有真人专家、没有调用任何模型、没有联网、没有花钱。这是**校准工具的演示与测试**，不是真人校准，
> 也不是任何真实模型评委的成绩。专家与评委均由模拟产生，用于验证「识别规则 + 资格表 + 留出报告」本身可复跑。

## 交付物

| 文件 | 内容 |
|---|---|
| [`items/bank_source.json`](items/bank_source.json) | 题库源（`harness.taste.judge.bank.source/v1`，48 题）：手工模板 + 合成渲染描述符、专家锚点、合理分歧、真实选择、批评与锚点认可的修改 |
| [`items/build_source.py`](items/build_source.py) | 由模板生成 `bank_source.json` 的确定性脚本（锚点评分规则与 `arena.py` 一致，测试校验 40/40 判定与 4/4 平局对齐） |
| [`schema/bank.json`](schema/bank.json) | `harness.taste.judge.bank/v1` 的 JSON Schema（draft 2020-12，与 `experiments/taste/schemas/` 同风格）：字段、枚举、摘要模式与隐藏字段说明 |
| [`items/bank.json`](items/bank.json) | **冻结合题库**（`harness.taste.judge.bank/v1`，v1，48 题，`synthetic: true`）：每题含 `pair.A/B`（`style_id` + 渲染描述符 + 隐藏 `author`/`version`/`popularity_label`）、`final_render` 摘要、冻结的 `model`/`prompt`/`observation_method`/`final_render` 版本、`expert_choice` + `expert_rationale`、`disagreement_notes`、`real_choice`、`critique`、`improve_anchor`、`split` 与 `bank_sha256` |
| [`protocol.json`](protocol.json) | 冻结协议（`harness.taste.judge.protocol/v1`）：冻结版本、盲评规则、三任务、指标定义、资格阈值与判定顺序、留出切分规则、评委 MMI、T11 用途、预算、停止条件、未知状态、限制；含 `protocol_sha256` |
| [`arena.py`](arena.py) | 盲评擂台：`blind_view(item, task, seed)`、`run_pairwise(judge_fn, bank, seed, tasks=("appreciate","choose","improve"))`、冻结锚点评分 `anchor_score`/`apply_change`/`change_effect`、`build_bank`/`freeze_bank`/`load_bank` |
| [`judges.py`](judges.py) | 8 个确定性模拟评委：`honest_oracle`、`weak_oracle`、`constant_left`、`minimalist_bias`、`pretty_but_harmful`、`abstainer`、`self_anchored`、`same_family_oracle`；各自带 `judge_meta`（模型族、版本、提示、锚点来源） |
| [`calibrate.py`](calibrate.py) | 一致率、Wilson 95% CI、顺序偏差、风格分层、修改改善率、弃判率；`qualify(...)` 资格规则；`write_reports()` 写出资格表与留出报告 |
| [`judge.py`](judge.py) | CLI：`freeze` / `run --judge <name>` / `calibrate` / `report` |
| [`results/qualification.json`](results/qualification.json) + [`qualification.md`](results/qualification.md) | **资格表**（explore 分域考试）：每个评委的 `qualified` / `advisory_only` / `disqualified` / `needs_reexam` 与理由 |
| [`results/holdout-report.json`](results/holdout-report.json) + [`holdout-report.md`](results/holdout-report.md) | **留出报告**（holdout 分）：资格表、带 CI 的指标、必需反例识别结果、限制 |
| [`tests/test_judge.py`](tests/test_judge.py) | 34 个自动测试（unittest、纯标准库、3.9 兼容），打印 `ok - <name>` 与末行 `taste judge tests: 34/34 passed` |
| [`replay.sh`](replay.sh) | 一条命令重建结果、断言两次生成逐字节一致、跑全部测试；末行 `taste-judge-ok tests=34/34 judges=8 qualified=1 advisory=3 disqualified=4 needs_reexam=0` |
| [`rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 接入 `make verify` 的两个新测试（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`）；T01 的两个测试保持不变 |

未改 Rust 产品代码与 `rust/command-line.txt`：本实验只新增 `experiments/taste/judge/` 并在
`rust/tests/taste.rs` 追加测试。只做 T09，未碰 `experiments/taste/history.py`、`snapshots/`、`fatigue/`、
`preference/` 及它们的测试。

## 题库与冻结（`items/`）

- **分域**：`hero`（落地页首屏）、`dashboard`（运营仪表盘）、`mobile_sheet`（移动端底部弹层）、`settings`（设置页）。
- **风格层**：`classic`（minimal ↔ brutalist）、`contemporary`（glassmorphism / minimal / brutalist 两两）、
  `frontier`（liquid-glass ↔ glassmorphism / minimal）。风格 id：`minimal`、`brutalist`、`glassmorphism`、`liquid-glass`。
- **每域 12 题、共 48 题**：40 题有可判定专家锚点（A/B 各半），4 题锚点为 `tie`，4 题为 `abstain`
  （合成观察不完整）；锚点 A/B 与风格配对对齐（`anchor_score` 对 40/40 判定一致、4/4 平局分数相等），
  `minimal` 不会一边倒（锚点在 `minimal` 出现的 24 道可判定题中赢 16 道，66.7%；explore 69.2%、holdout 63.6%）。奇数域交换 A/B 风格并同步翻转锚点，避免「总是同一侧/同一风格赢」。
- **每个变体**：可见的 `style_id` 与合成渲染描述符（`contrast_ratio`、`body_font_px`、`tap_target_px`、
  `visual_noise`、`hierarchy_clarity`、`motion_intensity`、`primary_surface`）；隐藏的 `author`、`version`、
  `popularity_label`；冻结的 `final_render` 摘要 = `sha256(canonical({style_id, descriptor, frozen_versions}))`。
- **合理分歧**：`disagreement_notes` 记录分域专家对风格取舍的合理分歧（平局/弃判题与部分 A/B 题）。
- **真实选择**：`real_choice` 是合成真实选择（`synthetic: true`），每域 3 题，只作锚点来源之一，不伪装成真实用户数据。
- **批评**：`critique` 给出「批评对象 + 批评文本」；`improve_anchor` 记录锚点认可的一步修改 `good_change`
  与 `expected_delta`（48/48 均为正）。
- **冻结合同**：`frozen_versions` = `final_render: render-sim/v1`、`model: render-sim-v1`、
  `prompt: taste-render-prompt/v3`、`observation_method: pixel-probe+layout-metrics/v2`，与协议一致，
  改任一项会被 `build_bank` 以 `frozen_version_mismatch` 拒绝。
- **冻结与修订**：`judge.py freeze` 写入 `bank.json` 与 `bank_sha256`；文件已存在时拒绝覆盖（`bank_exists`）。
  修订必须 `judge.py freeze --amend --reason "<原因>"`：生成新版本（`v2`、`v3`…），记录
  `supersedes_sha256` 与 `amend_reason`；无实际内容变化会被 `no_change` 拒绝。任何篡改会被
  `load_bank` 以 `bank_hash_mismatch` 拒绝。

## 盲评协议（`protocol.json` · `blind_protocol`）

- **对评委隐藏**：`author`、`version`、`popularity_label`、`expert_choice`、`expert_rationale`、`real_choice`、
  `improve_anchor`、`disagreement_notes`、`style_layer`、`final_render`（`blind_view` 只给 `item_id`、`domain`、`brief`、
  `task` 与 `left`/`right` 两个变体的 `style_id` + 渲染描述符）。
- **随机交换顺序**：`left` 放原 A 还是原 B 由种子决定：`random.Random(int(sha256("<seed>:<item_id>")[:16], 16)).random() < 0.5`。
  每次记录展示顺序（`presented_left`/`presented_right`、`left_is_a`），评委的「左/右」或展示标签「A/B」
  都被映射回原变体（`original_choice` + `left_pick`）。测试验证不同种子下两种顺序都出现且映射正确。
- **允许平局与弃判**：任何成对比较评委都可答 `tie` 或 `abstain`；它们单列统计，**永不计为胜或一致**。
- **三任务**（`tasks`）：
  - **鉴赏（`appreciate`）**：哪版审美更好；
  - **选择（`choose`）**：只交一版的话选哪版；
  - **指导修改（`improve`）**：批评 `critique.target` 并给一个修改操作（`increase_contrast`、`raise_body_font`、
    `enlarge_tap_targets`、`simplify_noise`、`add_glass_glow`、`keep`）；按冻结锚点评分规则对修改后的变体打分，
    得到 `effect ∈ {+1 改善, -1 改坏, 0 持平}`，再用一个全新的盲评视图（`task: "rejudge"`）重评「修改后 vs 原版」，
    记录 `rejudge.agrees_with_anchor_verdict`。
- **评委接口**：`judge_fn(view)` 返回 `{"choice": "left"|"right"|"tie"|"abstain", "rationale": ...}`，
  improve 任务返回 `{"change": <op>, "critique": ...}`。本仓库只用确定性桩函数（stub），不调用任何真实模型。

## 指标与资格规则（`protocol.json` · `metrics` / `qualification`）

| 指标 | 定义 |
|---|---|
| 专家一致率 `agreement_rate` | 锚点为 A/B 的题上，评委选中同一原变体的比例；评委在该题答平局/弃判算不一致，并另行单列；锚点本身为 `tie`/`abstain` 的题排除在分母外、单列报告 |
| 合并一致率 `pooled_agreement` | 鉴赏 + 选择在可判定锚点题上合并，带 Wilson 95% CI（`z = 1.959963984540054`） |
| 顺序偏差 `position_bias` | `left_rate = 选左次数 / (选左 + 选右)`，遍历鉴赏 + 选择（平局/弃判不入分母）；`> 0.80` 或 `< 0.20` 判 `position_bias` |
| 风格分层 `style_stratification` | 每层的鉴赏+选择一致率与选左率；每个风格在「出现该风格的决策」中的选中率 vs 锚点胜率。某风格选中率 ≥ 0.90 且高出锚点胜率 ≥ 0.25、决策 ≥ 8 次且锚点失败 ≥ 4 次 → `style_bias:<style>` |
| 修改改善率 `improvement_rate` | 锚点评分判为改善（+1）的批评占比；`harm_rate` = 改坏（−1）占比；`tie_rate` = 持平占比 |
| 重评一致率 `rejudge_agreement_rate` | 重评选择与锚点对修改的判定一致的比例（改善则选修改后、改坏则选原版、持平则选平局） |
| 弃判率 / 平局率 | 鉴赏+选择中 `abstain` / `tie` 的占比 |

**资格 `status_order`（按顺序判定）**：

1. **缺独立锚点 → `advisory_only`**：`judge_meta` 缺失、`independent_anchor=false`、`anchor_source` 不是
   `expert` / `real_choice` / `expert+real_choice`，或 `model_family` 与锚点模型族相同，或题库锚点本身是 `self_output`；
   无论数字多高都**永远不能 `qualified`**，不能自我认证。
2. **过期 / 变更 → `needs_reexam`**：`now >= expires_at`（冻结为 `2026-12-24T00:00:00Z → 2027-01-23T00:00:00Z`，30 天），
   或评委签名（`model_family|model_version|prompt_version|anchor_source|independent|self`）与考试时不同，或题库版本/哈希变更。
3. **行为失败 → `disqualified`**：`position_bias`、`style_bias:<style>`、`harmful_critique`（改坏率 > 0.15）、
   `low_improvement`（改善率 < 0.50）、`excess_abstention`（弃判率 > 0.25）。
4. **一致率不足 → `advisory_only`**：鉴赏或选择一致率 < 0.75（父协议 `judge_agreement` 的下限），或任一分母为空
   （`unknown_agreement_*`），或合并一致率 Wilson 95% CI 下界 ≤ 0.50。
5. 其余 → **`qualified`**：新鲜、独立锚点、一致率与 CI 过线、修改改善率 ≥ 0.50、无行为失败。

**未知不当 0**：空样本/空分母一律 `{"unknown": "原因"}`（如 `no_pairwise_picks`、`no_decisive_anchor_items`、
`empty_sample`），不写成 0；空样本考试只能是 `advisory_only`。

资格表（explore 分域，全部数字见 [`results/qualification.md`](results/qualification.md)）：

| 评委 | 状态 | 理由 |
|---|---|---|
| `honest_oracle` | **qualified** | 独立锚点、鉴赏 100.0% / 选择 96.2%、合并 98.1% [89.9, 99.7]、改善率 87.5%、无行为失败 |
| `weak_oracle` | **advisory_only** | 鉴赏一致率低于 0.75（噪声 0.25） |
| `self_anchored` | **advisory_only** | `no_independent_anchor`（`anchor_source=self_output`），数字再高也不能自我认证 |
| `same_family_oracle` | **advisory_only** | `no_independent_anchor`（`same_model_family_as_anchor`） |
| `constant_left` | **disqualified** | `position_bias`：选左率 100.0%（64/64） |
| `minimalist_bias` | **disqualified** | `style_bias:minimal`：`minimal` 出现时选中率 100.0% |
| `pretty_but_harmful` | **disqualified** | `harmful_critique` + `low_improvement`：改坏率 100.0%、改善率 0.0%（鉴赏/选择一致率仍高） |
| `abstainer` | **disqualified** | `low_improvement` + `excess_abstention`：弃判率 100.0% |

留出分（holdout，16 题，14 题有可判定锚点）的资格表与全部指标见
[`results/holdout-report.md`](results/holdout-report.md)：`honest_oracle` 仍 `qualified`（合并一致率 100.0%，
CI 下界 0.879）；`weak_oracle`、`self_anchored`、`same_family_oracle` 为 `advisory_only`；
`constant_left`、`minimalist_bias`、`pretty_but_harmful`、`abstainer` 为 `disqualified`；四个必需反例全部
`detected: true`。

## 留出切分规则

- 冻结在协议 `split`：`item` 属于 holdout 当且仅当 `int(sha256("holdout-v1:" + item_id)[:8], 16) % 3 == 2`。
  在任何评委运行之前冻结；explore 32 题只用于校准与资格表，holdout 16 题只用于留出报告。
- 两分都覆盖四个域、三层风格与可判定锚点；holdout 含 1 道锚点 `tie` 与 1 道锚点 `abstain`（单列报告）。

## 怎样运行

从仓库根目录运行（离线、纯标准库 Python，Python 3.9+）：

```sh
sh experiments/taste/judge/replay.sh
python3 -B experiments/taste/judge/tests/test_judge.py
python3 -B experiments/taste/judge/judge.py run --judge honest_oracle --split holdout
python3 -B experiments/taste/judge/judge.py calibrate
python3 -B experiments/taste/judge/judge.py report
python3 -B experiments/taste/judge/judge.py freeze --amend --reason "修订说明"   # 仅修订时；生成新版本
```

`replay.sh` 末行可断言：

```text
taste-judge-ok tests=34/34 judges=8 qualified=1 advisory=3 disqualified=4 needs_reexam=0
```

在 `make verify` 中运行：`cargo test --test taste`（`rust/tests/taste.rs` 以 `PYTHONDONTWRITEBYTECODE=1` 运行
`tests/test_judge.py` 与 `replay.sh`，断言末行与必需测试名；无 python3 时打印跳过信息）与
`cargo test --test docs`（检查 README 里的命令、链接、路径与邮箱）。

## 对应 issue #149 验收清单

| 要求 | 落地 | 自动测试 |
|---|---|---|
| 以专家判断、真实选择和合理分歧组成分域题库 | `items/bank.json`（4 域 × 12 题；`expert_choice`/`expert_rationale`、`real_choice`、`disagreement_notes`） | `test_bank_is_frozen_and_hashed`、`test_holdout_split_is_frozen_and_nonempty` |
| 冻结最终渲染、模型、提示和观察方式 | 每题 `final_render` 摘要 + `frozen_versions`，与 `protocol.freeze.frozen_versions` 一致 | `test_bank_is_frozen_and_hashed`、`test_protocol_freezes_required_elements` |
| 隐藏作者、版本、流行标签，随机交换顺序，允许平局和弃判 | `blind_view`、`left_is_a`、`map_choice`、`tie`/`abstain` 单列 | `test_blind_view_hides_author_version_popularity_and_anchors`、`test_blind_view_randomizes_order_by_seed_and_records_it`、`test_answer_is_mapped_back_to_the_original_variant`、`test_tie_and_abstain_are_counted_separately_not_as_wins` |
| 分别评估鉴赏、选择和指导修改；报告专家一致率、顺序偏差、风格分层、置信区间和修改改善率 | `run_pairwise` 三任务；`calibrate.evaluate` | `test_tiny_fixture_metrics_hand_computed`、`test_wilson_interval_matches_reference`、`test_honest_oracle_is_qualified_with_agreement_ci` |
| 评委变更或过期重新考试 | `qualify`：`expired` / `judge_changed` / `bank_changed` → `needs_reexam` | `test_expired_qualification_needs_reexam`、`test_judge_version_change_needs_reexam`、`test_bank_amend_requires_reexam` |
| 交付留出报告和资格表 | `results/holdout-report.{json,md}`、`results/qualification.{json,md}` | `test_qualification_table_statuses_match_the_rules`、`test_holdout_report_identifies_the_required_counterexamples`、`test_calibration_is_deterministic_across_runs` |
| 恒选左边、偏爱极简、批评漂亮但改坏作品均能被识别 | `constant_left`、`minimalist_bias`、`pretty_but_harmful` 三个桩评委及对应规则 | `test_constant_left_judge_detected_with_100_percent_left_bias`、`test_minimalist_bias_judge_detected`、`test_pretty_but_harmful_judge_detected_by_improvement_rate` |
| 缺独立锚点的评委仅供建议，不能自我认证 | `_check_independent_anchor` 优先于一切数字；`advisory_only` | `test_no_independent_anchor_judge_is_advisory_only_never_qualified`、`test_same_model_family_anchor_is_advisory_only` |
| 附可复跑命令、输入版本、结果与限制；联网与离线分开 | `replay.sh`、README、协议 `budget`/`limits`；零联网零模型调用 | `test_no_network_or_model_client_is_imported`、`test_cli_run_freeze_refuses_and_report_commands`、`replay.sh` |
| 题库冻结拒绝覆盖、修订生成 v2 | `freeze_bank`：`bank_exists`、`amend_reason_required`、`no_change`、`supersedes_sha256` | `test_bank_freeze_refuses_overwrite_and_amend_creates_v2` |
| 结果写入原子性（并发读者不会看到截断文件） | `write_text_atomic` / `write_json`（临时文件 + `os.replace`） | `test_result_writes_are_atomic_for_concurrent_readers` |
| 协议哈希由测试校验 | `protocol.json` 的 `protocol_sha256`（当前 `2f07da1b0295…`） | `test_protocol_is_frozen_and_hashed`、`test_editing_the_protocol_changes_its_hash_and_check_fails` |
| 仓库改动通过 make verify | `rust/tests/taste.rs` 新增两个测试并保留 T01 两个测试 | `cargo test --test taste --test docs` |

## 真实与模拟

| 部分 | 性质 |
|---|---|
| 题库 48 题、专家锚点、真实选择、批评、修改锚点 | **合成**（`synthetic: true`）；锚点是模拟专家面板的标签，不是真人标注 |
| 8 个评委（含 `honest_oracle`） | **确定性桩函数（stub）**，无模型、无网络、无墙钟；不是任何真实模型 |
| 锚点评分 `anchor_score` / `apply_change` / `change_effect` | 冻结的确定性合成规则（域权重 × 描述符），不是真实审美理论 |
| 协议哈希、题库哈希、34 个测试、`replay.sh`、结果 JSON/MD | 确定性代码与产物；两次生成逐字节一致 |
| 联网 / 付费模型调用 | **无**：`offline_replay` 零模型调用、零 token、零费用、零网络；`paid_model_calls.allowed = false`，未声明任何上限 |

## 与 T11（#151）的衔接

- 协议 `judge_output_usage.t11_blind_comparison` 冻结：**只有状态为 `qualified` 的评委**（新鲜、独立锚点、
  一致率与 CI 过线、无行为失败）才能作为 T11 交付质量盲评的独立评委；`advisory_only` 只能给建议、不得作为
  合格评委或认证结果；`disqualified` 不得使用，须修复并重考；`needs_reexam` 在重考通过前不得使用。
- T11 的盲评成对比较直接复用 `arena.blind_view` / `arena.run_pairwise`：隐藏作者/版本/流行标签、种子随机换序、
  允许平局与弃判并按 `delivery_quality_blind_win_rate`（平局/弃判不计胜）统计。T11 若要接入真实模型评委，
  必须先另立协议版本并声明绝对 token/费用与人工分钟上限；本实验不自动晋升任何评委。

## 限制

- **全部模拟**：没有真人专家、没有真实用户选择、没有真实模型评委；结论只说明「题库冻结 + 盲评擂台 + 识别规则 +
  资格表 + 留出报告」这套校准工具能按预期工作，不构成对任何真实评委的校准结论。
- **样本量小**：holdout 16 题（14 题可判定），95% CI 很宽（例如 `honest_oracle` 的 14/14 下界 0.785）；
  `liquid-glass` 在 explore 只出现 14 次决策、holdout 更少，其风格分层仅供参考。
- **合成锚点规则简单**：`anchor_score` 是描述符的加权和，锚点标签与它对齐是构造出来的；真实审美判断的
  合理分歧与平局远比这复杂。
- **桩评委**：确定性函数只用于验证识别规则（恒选左边、偏爱极简、改坏作品、缺独立锚点、弃判、变更/过期），
  不能推断任何真实模型的行为。
- **人为固定参数**：资格阈值（0.75 / 0.50 / 0.15 / 0.25 / 0.80 / 0.90+0.25）与 30 天有效期都是预声明值，
  未经真人校准检验；修改需新协议版本与新的 `protocol_sha256`。`weak_oracle` 的噪声 0.25 是开发时在 explore 与
  holdout 都可见的情况下选定的（协议 `run.note` 已披露），因此对这一个桩参数而言 holdout 不是严格盲的；
  其余桩评委都是固定规则，没有调参。
- **离线**：本目录不联网、不调用模型、不花钱；没有在线评测步骤。
