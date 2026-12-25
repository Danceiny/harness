# Taste RSI T11 · 把趋势信息接入创作并验证交付提升（issue #151）

**结论：** 在 `experiments/taste/creation/` 下落地了「按任务加载领域 playbook → 构造 brief → 等额预算盲评对跑 →
预声明规则判定是否注入趋势」的完整机制：领域 playbook [`playbook/web-ui.json`](playbook/web-ui.json)（受众、寿命、
使用频度、显式约束；流行不能覆盖用户要求；默认保留偏好并提升；重要任务三方案；无授权走无画像路径）、brief 构造器
[`brief.py`](brief.py)（`plain` / `trend` / `no_profile` 三模式，趋势只作环境信息）、确定性模拟创作者
[`creator.py`](creator.py)、模拟批评者 [`critic.py`](critic.py)、盲评桩评委 [`judge.py`](judge.py)、等额预算匿名成对比较
[`compare.py`](compare.py)（`run_comparison`）、预声明判定 [`decide.py`](decide.py)、冻结协议 [`protocol.json`](protocol.json)
（`protocol_sha256 = 838a01b0af3e…`）、9 个合成任务、2 份 T07 冻结趋势判断、73 个自动测试与可断言末行的
[`replay.sh`](replay.sh)，并接入 `make verify`（`rust/tests/taste.rs`）。

**在 9 个合成任务、种子 `20261224`、确定性模拟桩上的结果：** 盲评胜平负 plain 臂 **6 胜 0 负 2 平 1 弃判**
（胜率 0.6667，Wilson 95% CI [0.3542, 0.8794]），trend 臂 **0 胜 6 负 2 平 1 弃判**（胜率 0.0000，CI [0.0, 0.2991]）；
`delivery_quality_blind_win_rate` 绝对差 **−0.6667**、相对变化 **−100.0%**，**未达到**协议 MMI（相对 ≥ 10% 且绝对 ≥ +0.10）；
两臂约束遵守均 1.0、品牌规则违反 0；修改改善率均 0.7778（7/9，harm 0.1111，keep-original 2）；成本（模拟）plain
12,098 token / $0.072588、trend 33,048 token / $0.198288，真实模型调用 0、联网 0；失败 0。**判定
`keep_plain_no_injection`（关闭注入）**，首个未通过的门是 `D-NO-GAIN`，另外 `D-SYNTHETIC-ONLY`、`D-SMALL-SAMPLE`、
`D-JUDGE-NOT-QUALIFIED` 也未通过，`auto_adopt=false`、`owner_decision_required=true`。

> **全部是模拟：** 9 个任务、偏好画像、品牌规则、创作者、批评者与评委都是**合成/确定性桩**（`synthetic: true`、
> `simulated: true`），没有调用任何模型、没有联网、没有花钱、没有真人评委。这是**机制与判定规则在模拟数据上的演示**，
> 不是真实交付质量的结论；真实检验需要真实模型、通过 T09 资格考试的独立评委，以及 T01 要求的付费调用上限声明。
> 负结果同样可验收：规则、比较与判定都可复跑，判定如实为关闭注入。

## 交付物

| 文件 | 内容 |
|---|---|
| [`protocol.json`](protocol.json) | 冻结协议 `harness.taste.creation.protocol/v1`：研究问题与原则、`arms`、`modes`、`playbook` 规则（重要任务判定、三方案、默认保留并提升、无画像）、`trend_injection` 规则、等额 `budget`（绝对上限 + 模拟费率 + 离线零调用）、`minimum_meaningful_improvement`（相对 ≥ 10% 且绝对 ≥ +0.10）、`decision` 8 条有序规则、`metrics`、`limits`；含 `protocol_sha256` |
| [`protocol.py`](protocol.py) | 协议加载与哈希校验（规范 JSON：键排序、紧凑分隔符、UTF-8、sha256）、`CreationError`（稳定拒绝码）、文件 sha256 |
| [`playbook/web-ui.json`](playbook/web-ui.json) / [`playbook/generic.json`](playbook/generic.json) | Web UI 领域 playbook（`name`、`title`、`load_when`、`audience`、`lifetime`、`usage_frequency`、9 条 `rules`、三方案词表）与通用回退 playbook |
| [`playbook.py`](playbook.py) | playbook 加载与选择：按 `domain` / `tags` 命中领域 playbook；无匹配时回退 `generic` 并记录 `fallback_reason=playbook_missing_fallback_generic`（`strict=True` 则 `playbook_missing` 拒绝）；`is_important`（`importance=high` 或 `brand_critical=true`） |
| [`constraints.py`](constraints.py) | 显式要求解析（英文/中文：no glass / no blur / keep it minimal / 对比度、字号、点击区域、动效上限 / 品牌规则）→ 规范化约束集；`check_descriptor`（逐条命名违反的规则与来源）；`brand_violations`（品牌规则单独检查） |
| [`preferences.py`](preferences.py) | 复用 T08 `PreferenceStore`（不改 T08）：把合成画像加载到临时目录，`ProfileReader.brief(...)` 按任务读 T08 brief（`explicit_requirement → task_constraint → project_standard → inferred_preference`）；未授权时不读存储（`read_stored=false`）；临时目录进程退出即删，绝不碰真实 `~/.harness` |
| [`brief.py`](brief.py) | `build_brief(task, trend_judgment, preferences, playbook, mode)`：`plain`（无趋势上下文）/ `trend`（T07 九维单元格作环境信息，带来源、版本、窗口、时效、不确定性、反证与 caveats）/ `no_profile`（只用当次显式约束）；显式要求逐字保留；违反约束的方案标记 `violates_explicit_requirement` 并丢弃；`constraint_adherence` 检查；前瞻（`assessed_at > now`）拒绝；过期/未知判断明说且不注入单元格；`fatigue_risk` 为 `unknown` / `leads_only` 时不作为事实陈述 |
| [`budget.py`](budget.py) | 等额预算：两臂同一组绝对上限（`max_prompt_tokens=6000`、`max_output_tokens=1500`、`max_tokens_total=7500`、`max_cost_usd=0.045`、`max_model_calls=0`、`max_network_calls=0`、`max_human_minutes=0`）；模拟用量由 brief/输出大小确定性估算并标 `simulated: true`；离线零调用；超上限记 `over_budget` 失败 |
| [`creator.py`](creator.py) | 确定性模拟创作者 `create(brief, seed)` → 结构化最终渲染描述符（`layout`、`surfaces`、`primary_surface`、`radius`、`typography`、`density`、`palette_tokens`、`motion`、`contrast_ratio`、`hierarchy_clarity`、`visual_noise`、`tap_target_px`）+ `rationale`；是 brief 的确定性函数（`plain`/`trend` 在 brief 不同处产出不同）；绝不产出违反显式要求的描述符；输出不含 arm/mode/group 字段 |
| [`critic.py`](critic.py) | 确定性模拟批评者：`helpful`（选评分增益最大的改动）与 `harmful`（总是 `add_glass_glow`）；只看盲视图中的渲染描述符，看不到实验组 |
| [`judge.py`](judge.py) | 确定性模拟盲评桩 `stub_judge(seed, noise)`：按场景权重的 craft 分 + 按受众/寿命/使用频度的 fit 分（高频/长寿命偏克制、短期活动偏表达；流行不加分）；返回 `left`/`right`/`tie`/`abstain`；**不是** T09 合格评委（`qualified: false`、`independent_anchor: false`、`simulated: true`） |
| [`compare.py`](compare.py) | `run_comparison(tasks, briefs_plain, briefs_trend, judge_fn, budget, seed)`：两臂同预算产出 → 盲批评 + 修改 + 盲复评（修改输/平/弃判/违反约束 → 保留原版 `keep_original`，绝不自动替换）→ 匿名头对头（白名单渲染字段，隐藏 arm/mode/group/author/version/popularity，按种子左右换序）→ 每臂胜平负、胜率与 Wilson CI、约束遵守、修改改善率、多样性、成本、失败；MMI 判定；`blind_check` 泄漏扫描；`result_digest` |
| [`decide.py`](decide.py) | `decide_injection(result, protocol)`：按冻结顺序执行 `D-BRAND-REGRESSION → D-INSUFFICIENT → D-NO-GAIN → D-SYNTHETIC-ONLY → D-SMALL-SAMPLE → D-JUDGE-NOT-QUALIFIED → D-FAILURES → D-ENABLE`；输出 `decision`、`reasons`、`failed_gates`、`first_failing_gate`、`owner_decision_required=true`、`auto_adopt=false` |
| [`run.py`](run.py) | 端到端 `run_creation(now, seed, critic_name)`：校验输入清单 sha256 → 构造三模式 brief → 等额比较 → 判定；`write_results` 写 `results/`；`summary_line` 输出可断言末行 |
| [`create.py`](create.py) | 离线 CLI：`brief --task … --mode plain|trend|no_profile [--strict]`、`compare [--seed …] [--critic helpful|harmful]`、`decide`、`replay [--write]`、`protocol [--check]` |
| [`tasks/tasks.json`](tasks/tasks.json) | 9 个合成任务：6 个重要（含 2 个品牌关键：`t11-mobile-checkout`、`t11-brand-launch`）、3 个常规；含显式 "Keep it minimal, no glass" / "No blur"、一个 `profile_authorized: false`（无画像）、一个显式偏好玻璃（"Keep the glass look I already use"） |
| [`tasks/preferences.json`](tasks/preferences.json) | 合成偏好画像（用户 `u1`、项目 `proj-a`）：显式偏好玻璃（hero）、项目规范（settings）、任务约束（`t11-mobile-checkout` 避免玻璃）、两条推断偏好（dashboard，带置信度与衰减） |
| [`samples/trend_glassmorphism.json`](samples/trend_glassmorphism.json) | T07 玻璃拟态判断冻结副本（`judgment_digest = 50055342ca47…`，`popularity_stage=growing`/`technical_expansion`、`fatigue_risk=unknown`/公众疲劳未知、`growth_call=meaningful_growth`） |
| [`samples/trend_over_adoption.json`](samples/trend_over_adoption.json) | T07 `over_adoption` 样例判断冻结副本（`judgment_digest = d66ae44b9574…`，`popularity_stage=mainstream`、`fatigue_risk=leads_only`、`growth_call=meaningful_growth`） |
| [`samples/manifest.json`](samples/manifest.json) | 冻结输入清单（7 个文件的 sha256；任一不符拒绝运行） |
| [`results/`](results/) | 本次运行冻结产物：`briefs.json`（每个 brief 的紧凑摘要：模式、显式要求、约束、方案/丢弃、趋势上下文摘要；完整 brief 由 `create.py brief --json` 打印）、`comparison.json`（逐任务结果与每臂汇总）、`decision.json`（判定与 `failed_gates`）、`summary.json`；`result_digest = d0c9cf4d0d57…` |
| [`tests/test_creation.py`](tests/test_creation.py) | 73 个自动测试（unittest、纯标准库、3.9 兼容），打印 `ok - <name>` 与末行 `taste creation tests: 73/73 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试 + 两次回放并断言 `result_digest` 一致 + 等额/盲评/判定断言 + no-glass 反例；末行 `taste-creation-ok tests=73/73 tasks=9 plain_win_rate=0.6667 trend_win_rate=0.0000 mmi=no_meaningful_gain decision=keep_plain_no_injection judge_blind=true` |
| [`../../../rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 追加两个端到端测试接入 `make verify`（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`） |

未改 Rust 产品代码、未改 `rust/command-line.txt`、未改 T01/T02/T03/T05/T07/T08/T09 的任何文件（只消费它们：
T07 判断冻结副本、T08 `PreferenceStore`、T01 原则、T09 的“评委必须合格 / 缺独立锚点不能自我认证”规则）。

## playbook 与三方案

[`playbook/web-ui.json`](playbook/web-ui.json) 声明 `audience`（`public_web` / `returning_users` / `internal_tools` /
`enterprise_buyers`）、`lifetime`（`one_off` / `campaign` / `product_surface` / `long_lived_system`）、`usage_frequency`
（`rare` / `occasional` / `daily` / `high_frequency`），任务通过 `domain` 或 `tags` 命中 `load_when` 即加载。规则：

| 规则 | 内容 |
|---|---|
| `R-EXPLICIT-FIRST` | 显式用户要求优先：**流行不能覆盖用户要求** |
| `R-NO-POPULARITY-OVERRIDE` | 流行只作环境信息，不得当作喜爱度、质量证明或命令 |
| `R-PRESERVE-AND-ELEVATE` | 默认保留用户已有偏好并提升它（延续 + 提升） |
| `R-THREE-VARIANTS` | 重要任务提供 **延续 `continue`、提升 `elevate`、探索 `explore`** 三个方案 |
| `R-IMPORTANT-RULE` | `importance=high` 或 `brand_critical=true` 即重要任务；常规任务只有 `continue` |
| `R-NO-PROFILE` | 未授权（`authorized=false`）走无画像路径：只用当次显式约束 |
| `R-VARIANT-CONSTRAINT-CHECK` | 任何方案违反显式要求或约束 → 标记 `violates_explicit_requirement` 并丢弃 |
| `R-BRAND-CONSISTENT` | 品牌关键任务遵守品牌规则，品牌一致性不因流行让步 |
| `R-AUDIENCE-LIFETIME-FREQUENCY` | 长寿命高频界面优先稳定与可读，短期活动页可更冒险 |

- **方案方向**：`continue` 保留用户现有表面（显式偏好玻璃或默认 solid）；`elevate` 保留同一表面并提升工艺（对比度、层级、
  字号、降低噪声）；`explore` 在 `trend` 且判断新鲜、阶段为 `growing` 时采用环境线索（玻璃），否则走中性替代（editorial
  风格）；若用户显式要求保留玻璃，`explore` 探索另一种玻璃处理，绝不改成 solid。
- **缺少 playbook**：任务领域/标签不匹配任何领域 playbook 时，默认回退 `generic` 并记录 `fallback_reason=playbook_missing_fallback_generic`
  （不静默）；`select_playbook(task, strict=True)` / `brief --strict` 则以 `playbook_missing` 拒绝。
- **丢弃示例**：`t11-mobile-checkout`（显式 "Keep it minimal, no glass"）在 `trend` 模式（趋势为玻璃拟态增长）下，
  `explore` 被标 `violates_explicit_requirement`（规则 `no_glass`，来源 `task.explicit_requirements[0]: Keep it minimal, no glass`）
  并丢弃，只剩 `continue`、`elevate`，两者表面均为 solid；`t11-brand-launch` 同理（规则 `no_glass`）。

## 无画像路径与趋势只作环境信息

- **无画像**：任务 `profile_authorized=false`（`t11-onboarding-card`）时，即使请求 `plain` 或 `trend`，brief 的 `mode`
  强制为 `no_profile`（`requested_mode` 保留原请求），`profile.authorized=false`、`profile.stored_read=false`、
  `stored_preferences_read=0`、`preferences=[]`、`trend_context.injected=false`，只用当次任务的显式要求与约束。
  T08 的 `brief(authorized=False)` 本身不读存储（`read_stored: false`）。
- **趋势注入**：只有 `trend` 模式且判断新鲜、已知（`popularity_stage != unknown`、相关单元格未过期且年龄 ≤ TTL）时才注入；
  注入的 `trend_context` 带 `label: "environment only — do not override explicit requirements"` 与中文
  `label_zh: "仅作环境信息——不得覆盖显式用户要求"`，9 个单元格逐项带 `dimension`、`status`、`value_summary`、`source`、
  `source_version`、`window`、`freshness`、`uncertainty`、`counter_evidence`、`evidence_refs`，`caveats` 明说：这只是供给/使用
  信号的技术扩张，不是公众偏好、不是质量证明、不是需求；未知维度不填零、不由供给推断。
- **疲劳不得当事实**：`fatigue_risk=unknown` 时 caveat 写明 "fatigue_risk=unknown (公众疲劳未知): not stated as fact;
  no calibrated fatigue verdict"；`fatigue_risk=leads_only` 时写明 "uncalibrated leads only (calibrated_verdict=false),
  not a verdict, not stated as fact"；`calibrated_verdict` 恒为 `false`。`t11-glass-preference-landing` 使用
  `over_adoption` 判断（`mainstream` + `leads_only`）覆盖该路径。
- **过期/未知/前瞻**：判断 `stale`（单元格 `freshness.stale=true` 或年龄超过 TTL）或 `popularity_stage=unknown` 时，
  `trend_context.injected=false`、`cells=[]`，caveat 明说 stale/unknown 及原因；`assessed_at > now` 抛
  `CreationError("lookahead_refused")`。
- **`plain` 模式**：`trend_context.injected=false`、`cells=[]`、`caveats=[]`、`stage=null`、`growth_call=null`，
  `reason=plain_mode_no_trend_context` —— 完全没有趋势上下文。

## 等额预算与成本（模拟，`simulated: true`）

两臂共用同一组绝对上限（`protocol.json` `budget.absolute_caps_per_task`），每任务都受检；用量由 brief 与输出的规范 JSON
长度确定性估算（`ceil(len/4)` token，$0.006/1k token），**不是**真实账单；离线回放真实模型调用 0、联网 0、真实费用 $0、
人工分钟 0。超任一上限记 `over_budget` 失败，仍留在分母与成本中；失败任务同样计入成本。

| 项（每任务上限） | 两臂相同上限 |
|---|---|
| 模型调用 / 联网调用 | 0 / 0 |
| prompt token / 输出 token / 总 token | 6,000 / 1,500 / 7,500 |
| 模拟费用 | $0.045 |
| 人工分钟 | 0 |

| 臂 | 任务数 | 模拟 prompt token | 模拟输出 token | 模拟总 token | 模拟费用 (USD) | 真实调用 / 联网 | 人工分钟 | 超预算任务 | 失败 | 是否在预算内 |
|---|---|---|---|---|---|---|---|---|---|---|
| `plain` | 9 | 10,736 | 1,362 | 12,098 | 0.072588 | 0 / 0 | 0 | 0 | 0 | 是 |
| `trend` | 9 | 31,579 | 1,469 | 33,048 | 0.198288 | 0 / 0 | 0 | 0 | 0 | 是 |

趋势 brief 注入 9 维上下文，prompt 明显更长（模拟 token 约为 plain 的 2.7 倍），但两臂都远低于同一组绝对上限。

## 盲评协议（评委看不到实验组）

- **盲视图** `blind_view(task, render_left, render_right, item_id)` 只含公开任务字段（`id`、`scene`、`audience`、
  `lifetime`、`usage_frequency`、`explicit_requirements`）与左右两个渲染描述符的白名单字段；不含 `arm`、`mode`、`group`、
  `author`、`version`、`popularity`、`preferences`、`profile`、`trend_context`、`variant`、`task_id`。
  `view_leaks(view)` 递归扫描隐藏键，`blind_check.blind=true`、`leaks=[]`（测试断言盲视图无 arm/group 键，且所有喂给
  `judge_fn` 的视图都通过泄漏扫描）。
- **换序**：`left_is_trend(seed, task_id) = ((hash(task_id) + seed) % 2 == 0)`；种子 +1 对每个任务都左右互换（测试断言），
  评委的 `left`/`right` 经记录的 `left_is_trend` 映射回臂。恒选左边的评委在种子 +1 下会映射到另一臂（测试断言）。
- **平局与弃判**：`tie`、`abstain` 单列，绝不计为胜；两者都不计入 MMI 的胜率分子，但都留在分母（`n=9`）。
- **批评与修改**：`critic.critique` 只看到单个盲渲染（无 arm），提出一个改动；修改后的描述符先过约束检查（违反显式要求或
  品牌规则 → `rejected_violation`，保留原版），再与原始版本在全新种子盲视图（`task_id:improve`）中复评；只有修改胜出才
  替换（`final_source=modified`），输/平/弃判一律保留原版（`keep_original`，绝不自动替换）。
- **评委资格**：本实验的 `creation_stub_judge` 是新写的确定性桩（`qualified: false`、`independent_anchor: false`、
  `simulated: true`），没有参加 T09 考试，不满足 T09 “只有 `qualified` 的独立评委才能认证真实比较”的要求，因此
  `D-JUDGE-NOT-QUALIFIED` 必然未通过。T09 的合格评委 `honest_oracle` 只用于 T09 题库，不适用于这里的合成渲染描述符。

## 结果（`results/comparison.json`、`results/summary.json`；种子 `20261224`，9 个任务）

| 指标 | `plain` 臂 | `trend` 臂 |
|---|---|---|
| 盲评胜 / 负 / 平 / 弃判 | **6 / 0 / 2 / 1** | **0 / 6 / 2 / 1** |
| `delivery_quality_blind_win_rate`（胜 / 全部任务，n=9） | **0.6667**，Wilson 95% CI [0.3542, 0.8794] | **0.0000**，CI [0.0, 0.2991] |
| 决定性胜率（胜 / (胜+负)） | 1.0（6 场） | 0.0（6 场） |
| 约束遵守（交付输出） | 1.0（9/9，CI [0.7009, 1.0]） | 1.0（9/9，CI [0.7009, 1.0]） |
| 品牌规则违反 / 品牌回归 | 0 / 否 | 0 / 否 |
| 修改改善率（改进 / 全部任务） | 0.7778（7/9，CI [0.4526, 0.9368]） | 0.7778（7/9，CI [0.4526, 0.9368]） |
| 改坏率 / 平 / 弃判 / 违反被拒 | 0.1111（1）/ 0 / 1 / 0 | 0.1111（1）/ 0 / 1 / 0 |
| 保留原版 / 采用修改 | 2 / 7 | 2 / 7 |
| 多样性：不同方案 / explore 数 | continue,explore / 7 | continue,explore / 5 |
| 多样性：不同表面 / 不同布局 / 不同描述符 | glass,solid / 4 / 6 | glass,solid / 4 / 8 |
| 模拟 token / 模拟费用 (USD) | 12,098 / 0.072588 | 33,048 / 0.198288 |
| 失败（含在分母与成本内） | 0（0.0） | 0（0.0） |

**MMI**（`delivery_quality_blind_win_rate`，trend vs plain）：绝对差 **−0.6667**（需 ≥ +0.10），相对变化 **−100.0%**（需 ≥ +10%）；
`relative_met=false`、`absolute_met=false`、`meaningful_gain=false`、`outcome=no_meaningful_gain`。

**逐任务**（`plain` 与 `trend` 的 brief 差异只在趋势上下文与 `explore` 表面线索；`dropped` 是 trend 模式被丢弃的方案）：

| 任务 | 重要性 | 标签 | 方案 plain / trend | trend 丢弃 | trend 交付方案 | 表面 plain / trend | 盲评结果 | 最终来源 plain / trend | trend 修改 |
|---|---|---|---|---|---|---|---|---|---|
| `t11-hero-campaign` | 重要 | - | continue,elevate,explore / 同左 | - | explore | solid / glass | plain_win | modified / modified | increase_contrast |
| `t11-dashboard-ops` | 重要 | - | continue,elevate,explore / 同左 | - | explore | solid / glass | plain_win | original / original | increase_contrast |
| `t11-mobile-checkout` | 重要 | 品牌 | continue,elevate,explore / continue,elevate | explore (`no_glass`) | continue | solid / solid | plain_win | modified / modified | enlarge_tap_targets |
| `t11-settings-refresh` | 常规 | - | continue / continue | - | continue | solid / solid | abstain | modified / modified | increase_contrast |
| `t11-brand-launch` | 重要 | 品牌 | continue,elevate,explore / continue,elevate | explore (`no_glass`) | continue | solid / solid | plain_win | modified / modified | increase_contrast |
| `t11-onboarding-card` | 常规 | 无画像 | continue / continue | - | continue | solid / solid | tie | modified / modified | enlarge_tap_targets |
| `t11-glass-preference-landing` | 重要 | - | continue,elevate,explore / 同左 | - | explore | glass / glass | tie | original / original | increase_contrast |
| `t11-admin-settings-panel` | 重要 | - | continue,elevate,explore / 同左 | - | explore | solid / glass | plain_win | modified / modified | simplify_noise |
| `t11-pricing-page` | 重要 | - | continue,elevate,explore / 同左 | - | explore | solid / glass | plain_win | modified / modified | increase_contrast |

**为什么 trend 臂 0 胜（如实报告，不粉饰）：** 在 9 个任务里，`trend` 与 `plain` 的差异只出现在 4 个 `explore` 表面从
solid 变为 glass 的任务（hero、dashboard、admin settings、pricing）以及趋势上下文本身。确定性桩评委按场景 craft 与
fit 评分：玻璃表面在 hero/landing 的 `contrast_ratio`（4.3 vs 4.6+）与 `visual_noise`（0.50 vs 0.35）更差，在 dashboard/
settings 这类高频长寿命表面还要再扣 fit 分（`surfaces=glass`、高动效），所以这 4 个任务全部 plain 胜；其余 5 个任务两臂
交付同一描述符（tie、tie、abstain）或两臂都按显式要求保持 solid（plain_win）。**这是桩评委的评分规则决定的合成结果，
不是对真实“趋势信息是否有用”的结论** —— 真实的答案是未知，需要真实模型与合格独立评委。

## 判定规则与结论

规则冻结在 `protocol.json` `decision.rules`，按序执行，第一条未通过即定判定（`failed_gates` 同时列出全部未通过的门）：

| 顺序 | 规则 | 条件 | 判定 |
|---|---|---|---|
| 1 | `D-BRAND-REGRESSION` | 任一任务出现品牌退化：trend 臂违反品牌规则、约束遵守低于下限 1.0、或品牌一致性检查失败 | `keep_plain_no_injection`（即使胜率提高也关闭） |
| 2 | `D-INSUFFICIENT` | 主指标未知：没有信息性比较（全平/全弃判/空样本） | `unknown_insufficient` |
| 3 | `D-NO-GAIN` | 盲评胜率未达 MMI（相对 ≥ 10% 且绝对 ≥ +0.10） | `keep_plain_no_injection` |
| 4 | `D-SYNTHETIC-ONLY` | 比较是合成/模拟（`synthetic=true` 或 `simulated=true` 或评委模拟） | `keep_plain_no_injection`（**合成结果永不启用**） |
| 5 | `D-SMALL-SAMPLE` | 任务数 < `min_sample_tasks=30` | `keep_plain_no_injection` |
| 6 | `D-JUDGE-NOT-QUALIFIED` | 评委未通过 T09 资格（`qualified != true` 或无独立锚点） | `keep_plain_no_injection` |
| 7 | `D-FAILURES` | trend 失败率 > 0.10 | `keep_plain_no_injection` |
| 8 | `D-ENABLE` | 以上全部通过 | `enable_injection`，但仍 `owner_decision_required=true`、`auto_adopt=false` |

**本次判定：`keep_plain_no_injection`。** `first_failing_gate = D-NO-GAIN`（绝对差 −0.6667、相对 −100%），
`failed_gates = [D-NO-GAIN, D-SYNTHETIC-ONLY, D-SMALL-SAMPLE, D-JUDGE-NOT-QUALIFIED]`；
`owner_decision_required = true`、`auto_adopt = false`。即：**无提升 → 关闭注入**；同时因为只有 9 个合成任务、模拟评委
未取得 T09 资格，本次结果在任何情况下都不可能 `enable_injection`。**采用仍由原流程控制**：即使未来真实证据通过全部 8 道门，
harness 也只给出 `enable_injection` 的建议，由负责人决定是否采用，从不自动晋升。

测试覆盖的反例（`tests/test_creation.py` 的 `DecisionTests`）：真实证据（非合成、n=40、合格独立评委、无品牌回归、MMI 达标）
可以到 `enable_injection` 且仍要求负责人决定；无提升 → 关闭；品牌退化（品牌规则违反 / 约束遵守低于下限）→ 即使胜率提高也
关闭；合成/模拟 → 永不启用；样本过小 → 永不启用；未合格或自我锚定评委 → 永不启用；失败率超限 → 永不启用；主指标未知 →
`unknown_insufficient`。

## 可复跑命令

从仓库根目录运行（离线、只用标准库 Python 3.9+；不联网、不调用模型、不花钱、不读墙钟、不碰真实 `~/.harness`）：

```sh
python3 -B experiments/taste/creation/tests/test_creation.py
python3 -B experiments/taste/creation/create.py protocol --check
python3 -B experiments/taste/creation/create.py brief --task t11-mobile-checkout --mode trend
python3 -B experiments/taste/creation/create.py brief --task t11-onboarding-card --mode plain --json
python3 -B experiments/taste/creation/create.py brief --task t11-glass-preference-landing --mode trend
python3 -B experiments/taste/creation/create.py compare --seed 20261224
python3 -B experiments/taste/creation/create.py decide
python3 -B experiments/taste/creation/create.py replay --write
sh experiments/taste/creation/replay.sh
cargo test --test taste
```

`replay.sh` 末行可断言：

```text
taste-creation-ok tests=73/73 tasks=9 plain_win_rate=0.6667 trend_win_rate=0.0000 mmi=no_meaningful_gain decision=keep_plain_no_injection judge_blind=true
```

两次运行逐字节一致（测试 `test_replay_prints_an_assertable_last_line_and_is_deterministic` 比较两次完整输出，
`test_two_runs_are_identical` 比较两次 `result_digest` 与完整规范 JSON；`replay.sh` 内两次回放并比较 `result_digest`）。
`results/` 由 `create.py replay --write` 生成，测试 `test_results_are_deterministic_and_can_be_written` 断言两次写出字节相同。

## 输入版本

| 输入 | 路径 | 版本 / 摘要（sha256） |
|---|---|---|
| 创建冻结协议 | [`protocol.json`](protocol.json) | `protocol_sha256 = 838a01b0af3e92faabc841adb2f17b668e100eac613285c3b8d8243ef2ff5028`；父协议 T01 `57343a1d…`、T07 `e911a049…`、T09 `2f07da1b…` |
| 输入清单 | [`samples/manifest.json`](samples/manifest.json) | 文件 sha256 `542a28333004…` |
| 领域 playbook | [`playbook/web-ui.json`](playbook/web-ui.json) | `4478b3178707…` |
| 通用回退 playbook | [`playbook/generic.json`](playbook/generic.json) | `16fc2813303f…` |
| 任务集 | [`tasks/tasks.json`](tasks/tasks.json) | `53a4fd608bf9…` |
| 偏好画像 | [`tasks/preferences.json`](tasks/preferences.json) | `421d4a056c5b…` |
| T07 玻璃拟态判断 | [`samples/trend_glassmorphism.json`](samples/trend_glassmorphism.json) | `cdc1f56e7bc8…`；`judgment_digest = 50055342ca47282847e7ea1a1dfa58e43f58fb5fc965e85c8c1aadccfe43977d`（T07 `replay.py --glassmorphism`，`assessed_at = 2026-12-24T12:00:00Z`） |
| T07 过度采用样例判断 | [`samples/trend_over_adoption.json`](samples/trend_over_adoption.json) | `d41ecbb5dd09…`；`judgment_digest = d66ae44b957478293f0145a11747d9c90ee6e2ad6c219c203a28a1cb9ee336fd` |
| 本次结果 | `results/comparison.json` | `result_digest = d0c9cf4d0d574f774f03082bda4162e7f10ee92aaae9a4ad91947c727570abcc` |

## 真实与模拟

| 部分 | 性质 |
|---|---|
| T07 判断的输入数据（Chrome 22.23/28.61/38.48%；GitHub 371/2010/4709） | **实测**（T07 冻结副本，`synthetic: false` 的 T02 快照）；本实验只读冻结判断，不重新采集 |
| `tasks/`、`preferences.json`、`playbook/`、`samples/trend_over_adoption.json` | **合成**（`synthetic: true`）；所有任务、品牌规则与偏好均为演示用虚构内容 |
| 创作者、批评者、评委、预算用量 | **确定性模拟桩**（`simulated: true`）；零模型调用、零联网、零费用、零人工分钟 |
| 规则、比较、判定、73 个测试、`replay.sh` | **确定性代码**（无网络、无模型、无墙钟） |
| 盲评胜平负、MMI、判定 | 是**模拟数据上的真实计算结果**，不是真实交付质量的证据 |

## 限制

- **全部合成**：9 个任务、一个偏好画像、一个领域 playbook、两个桩评委/批评者/创作者；结论不能外推到真实用户、真实模型或
  真实品牌。
- **桩评委不是合格评委**：`creation_stub_judge` 是确定性评分规则（craft + fit），没有 T09 独立锚点与资格考试
  （`qualified: false`）；它奖励克制、对比度与可读性，惩罚高频表面的玻璃与高动效，这直接导致本批 trend 臂 0 胜。这是
  演示用评分规则，不是审美理论。
- **渲染描述符不是真实页面**：输出是结构化的合成描述符（表面、圆角、字号、调色板 token、动效等），没有真正渲染、截图或
  CSS/HTML；真实 T11 需要真实渲染（T06）与像素/布局探针。
- **模拟成本不是账单**：token 与费用由 brief/输出大小确定性估算（`simulated: true`）；真实费用为 0（离线零调用）。
- **MMI 阈值与判定门是预声明的启发式**：相对 ≥ 10% 且绝对 ≥ +0.10 沿用 T01 协议；`min_sample_tasks=30`、约束遵守下限
  1.0、失败率上限 0.10 是预先声明的门，未用真实数据校准。
- **样本量小**：9 个任务、n=9 的胜率 CI 很宽（[0.3542, 0.8794] 与 [0.0, 0.2991]）；即便方向为正也不能证明改善。
- **未做**：未联网采集新数据；未调用任何模型；未接入 T04/T06/T10 的真实输出；未改任何 T01/T02/T03/T05/T07/T08/T09
  文件；未改 Rust 产品代码与 CLI 语法。

## 对应 issue #151 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 按任务加载领域 playbook，结合受众、寿命、使用频度与显式约束 | `playbook/web-ui.json`、`playbook.py`、`brief.py` | `test_domain_playbook_loads_with_audience_lifetime_frequency_and_rules`、`test_select_playbook_matches_domain_or_tags`、`test_missing_playbook_falls_back_to_generic_with_a_reason_or_refuses` |
| 默认保留偏好并提升，重要任务提供延续、提升和探索方案 | `brief.py` `_variant_plan`、`playbook.py` `is_important`、`creator.py` | `test_important_task_gets_three_variants_continue_elevate_explore`、`test_routine_task_gets_single_continue_variant`、`test_brand_critical_task_is_important`、`test_default_preserves_and_elevates_the_existing_preference` |
| 无授权可走无画像路径 | `brief.py` 强制 `no_profile`、`preferences.py` `select_preferences(authorized=False)`、T08 `store.brief(authorized=False)` | `test_unauthorized_task_takes_the_no_profile_path_without_reading_the_store`、`test_unauthorized_profile_forced_to_no_profile_even_in_trend_mode`、`test_authorized_and_unauthorized_profiles_differ_only_by_profile_preferences`、`test_no_profile_brief_is_never_shaped_by_trends` |
| 参照 #20 等额预算对跑有无趋势 brief；新增任务全部计入成本与失败 | `budget.py`、`compare.py`（两臂同一组绝对上限、`n_tasks` 分母含失败、`over_budget` 记失败） | `test_cost_is_equal_budget_simulated_and_labelled`、`test_failures_stay_in_the_denominator_and_in_cost`、`test_over_budget_task_is_a_failure_counted_in_denominator_and_cost`、`test_single_arm_failure_is_a_walkover_counted_as_a_win_for_the_other_arm` |
| 基于最终渲染批评、修改、匿名比较，允许保留旧版 | `critic.py`、`compare.py` `_improve` / `run_comparison`、`creator.py` | `test_improvement_rate_and_keep_original_on_harmful_modification`、`test_keep_original_rule_never_auto_replaces`、`test_tie_and_abstain_are_counted_separately_and_never_as_wins` |
| 记录盲测胜平负、约束遵守、修改改善、多样性和成本 | `compare.py` `_aggregate`、`results/comparison.json`、`results/summary.json` | `test_comparison_reports_all_required_metrics_per_arm`、`test_win_rate_and_mmi_rule`、`test_constraint_adherence_is_one_for_both_arms`、`test_diversity_reports_distinct_choices_surfaces_and_explore_count`、`test_abstention_rate_and_tie_rate_are_separate` |
| 流行不能覆盖用户要求 | `constraints.py`、`brief.py` `_variant_violations`、`creator.py` 约束护栏 | `test_popularity_cannot_override_user_requirement`、`test_trend_mode_on_a_no_glass_task_never_renders_glass`、`test_brand_launch_drops_explore_and_stays_within_brand_rules`、`test_creator_never_violates_an_explicit_requirement`、`test_constraint_violation_in_a_descriptor_is_named`、`test_conflicting_constraints_produce_no_variants_and_a_refused_output` |
| 趋势只作环境信息；未知疲劳不得当事实；过期/未知明说；`plain` 无趋势上下文 | `brief.py` `_trend_context`、`_judgment_state` | `test_trend_context_is_environment_only_with_caveats`、`test_unknown_fatigue_is_never_stated_as_fact`、`test_leads_only_fatigue_is_labelled_uncalibrated_and_not_a_verdict`、`test_stale_trend_judgment_is_said_so_and_injects_no_cells`、`test_unknown_trend_judgment_is_said_so_and_injects_no_cells`、`test_lookahead_trend_judgment_is_refused`、`test_plain_mode_has_no_trend_context_at_all` |
| 评委不得看到实验组 | `compare.py` `blind_view` / `view_leaks`、`critic.py` `blind_critique_view`、`judge.py` | `test_blind_view_hides_arm_and_group_keys`、`test_swapping_the_seed_swaps_left_right_order`、`test_order_is_recorded_per_item_and_choice_maps_back_to_the_arm`、`test_judge_is_never_shown_arm_or_trend_context` |
| 无提升或品牌退化则关闭注入；合成只可 `keep_plain_no_injection` / `unknown_insufficient`；采用由原流程控制 | `decide.py`、`protocol.json` `decision.rules` | `test_decision_rules_are_frozen_and_ordered`、`test_no_gain_closes_injection`、`test_brand_regression_closes_injection_even_when_win_rate_improved`、`test_synthetic_only_never_enables`、`test_small_sample_never_enables`、`test_unqualified_or_self_anchored_judge_never_enables`、`test_failures_above_limit_never_enables`、`test_unknown_metric_is_unknown_insufficient`、`test_real_evidence_can_reach_enable_injection_only_with_owner_decision`、`test_actual_simulated_run_decides_keep_plain_no_injection`、`test_decision_reports_every_failed_gate_not_only_the_first` |
| 附可复跑命令、输入版本、结果与限制；联网与离线分开；仓库改动通过 `make verify` | 本 README、`replay.sh`、`create.py`、`samples/manifest.json`、`rust/tests/taste.rs` | `test_replay_sh_prints_an_assertable_last_line_and_is_deterministic`、`test_replay_prints_an_assertable_last_line_and_is_deterministic`、`test_cli_brief_compare_decide_replay`、`test_input_manifest_hashes_match`、`test_judgment_digests_match_the_t07_frozen_samples`、`test_protocol_is_frozen_and_hashed`、`test_editing_the_protocol_changes_its_hash_and_check_fails`、`test_replay_makes_no_network_calls`、`test_modules_import_no_network_or_model_client`、`test_two_runs_are_identical`、`test_seed_changes_the_order_and_the_result`、`test_samples_and_tasks_are_marked_synthetic`、`cargo test --test taste` |
