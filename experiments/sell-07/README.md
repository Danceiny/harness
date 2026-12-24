# SELL-07 · 让市场反馈改变一次 Builder 排期并验证决定（issue #38）

Issue [#38](https://github.com/Danceiny/harness/issues/38)（路线图 #14，依赖 #18、#36、#37 已合入）。
本目录交付**离线反馈闭环**：运行前冻结预算、观察期、最小有意义差异与停止条件；用 SELL-06 的漏斗工具和
SELL-05 的计时试用动作，在合成数据上演练一轮 `#9` 试点比较（两种定位 A/B，固定受众、渠道、版本与试用动作）；
输出一份**决策记录**（理解偏差改表达、启动失败改上手流程、真实交付失败给 #25 形成候选、无需求证据就暂停扩张，
附反例与负责人）；再对**同一指标**做下一轮复测，记录**保留 / 撤回 / 证据不足**。

**结论先行**：合成样例（as_of `2026-12-21T12:00:00Z`，固定渠道 `github`、harness `0.2.0`、试用动作
`sh experiments/sell-05/try.sh` → `sell05-try-ok`）里，变体 A `A-coordination-cost` 42 个成熟合格用户中 21 个
7 天内首次合格交付（**50.00%**）→ `demand_signal` → `continue_next_round`；变体 B `B-locate-the-wait` 40 个
合格用户中 **0 个合格交付、18 次不合格尝试**（比例 0.45 ≥ 0.25）→ `delivery_failure` → `candidate_for_25`：
Builder 接受工程建议，RSI 复核确认，生成候选 **`Q-sell07-6551e9c5`** 交给 #25 研究队列（1 worker-session 预算，
验证时间/Token/费用为 unknown，不是 0），并**停止扩张变体 B** 直到候选被评审。下一轮复测（合成演练，
`as_of=2026-12-28T12:00:00Z`）：变体 B 40 个合格用户 12 个合格交付 = **30.00%**，相对基线 0.00% 为
**+30.00 pp ≥ 10 pp** → **keep**。全程**只用合成数据**：市场验证保持待办（`market_validation.todo = true`），
**不把试用当购买**（`purchase_claimed = false`，付费证据 0），未发布、未联系客户、未启用遥测、未改 Rust 核心命令行。

## 目录

| 路径 | 内容 |
|---|---|
| [FREEZE.json](FREEZE.json) | 运行前冻结：预算（1 worker-session，已花 1）、观察期（7 天成熟队列）、最小有意义差异（10 pp）、阈值、停止条件、固定设计、规则哈希、样例生成器哈希、`freeze_digest`；`frozen_at = 2026-12-21T16:54:00Z`，早于首次演练 `started_at` |
| [rules.json](rules.json) | 决策规则（`harness.sell.feedback.rules/v1`）：7 种结果到具名动作/负责人/排期影响/反例的映射、评估顺序、主优先级、下一轮判定规则、护栏；哈希写入 `FREEZE.json` |
| [feedback.py](feedback.py) | 标准库脚本：`check-freeze`（冻结校验）、`digest`、`decide`（应用规则并写决策记录 + #25 候选）、`remeasure`（同指标复测 → keep / revert / insufficient）；退出码 0 正常、1 拒绝、2 文件不可读或参数错 |
| [check_freeze.py](check_freeze.py) | 薄包装：`python3 experiments/sell-07/check_freeze.py` 校验冻结与“冻结早于演练” |
| [run_dry_run.sh](run_dry_run.sh) | 离线演练：冻结校验 → 重新生成样例并逐字节比对 → 3 份 SELL-06 漏斗报表 → SELL-05 计时试用（临时目录）→ 决策记录 + 候选 → 下一轮复测 → 冻结早于运行检查；末行 `sell07-dry-run-ok …`。结果默认写到 `<out>/results`，只有显式 `--results experiments/sell-07/results` 才刷新提交的 `results/` |
| [samples/make_sample.py](samples/make_sample.py) | 合成样例生成器（确定性）：round-a / round-b / next-round 事件与聚合曝光、`round.json`、`next-round/round.json` |
| [samples/](samples/) | 提交的合成样例（全部 `source: synthetic: …`）：`round.json`、`round-a/`、`round-b/`、`next-round/` |
| [next-round-template.md](next-round-template.md) | 下一轮复测模板：同指标、同冻结阈值、输入格式、命令、记录格式（keep / revert / insufficient）与真实（经授权）轮次的操作步骤 |
| [test_feedback.py](test_feedback.py) | 17 条测试（2026-12-24 起；原为 15 条）：样例可复现、冻结校验与篡改检测、冻结早于演练、试用的 harness 版本与冻结版本不符记为偏差、演练默认只写临时目录、演练决策/候选/复测、7 条规则分支、Builder 驳回与 RSI 质疑、来源护栏、确定性、三种复测判定、跨冻结拒绝 |
| [results/decision.json](results/decision.json) · [results/decision.md](results/decision.md) | 演练产生的决策记录（`harness.sell.feedback.decision/v1`）与 Markdown 版 |
| [results/candidate-for-25.json](results/candidate-for-25.json) | 真实交付失败分支生成的 #25 候选（`harness.sell.feedback.candidate/v1`），含 `evolve_entry`（与 `harness::evolve::queue::Entry` 同形，`rust/tests/sell07.rs` 校验；它是一个文件，没有进入真实队列，见下文） |
| [results/remeasure.json](results/remeasure.json) · [results/remeasure.md](results/remeasure.md) | 下一轮复测记录（`harness.sell.feedback.remeasure/v1`），判定 `keep` |
| [results/dry-run.json](results/dry-run.json) · [results/trial-signal.json](results/trial-signal.json) · [results/trial.log](results/trial.log) | 演练记录（起止时间、冻结摘要、结果、`frozen_before_dry_run: true`）、SELL-05 计时试用信号与脱敏日志 |
| [results/evidence/](results/evidence/) | `harness prove` 证据元数据副本（临时 `HARNESS_HOME`，head `7062178`，dirty=false）：`E-20261221-b610a9`（冻结校验 + 15 条测试，1.95 s，exit 0）、`E-20261221-10cd05`（`--no-trial` 演练重放，0.5 s，exit 0） |

## 运行前冻结（FREEZE.json）

冻结于 **2026-12-21T16:54:00Z**，先于首次离线演练（`results/dry-run.json` 的 `started_at` 为
`2026-12-21T18:20:38Z`）。`check_freeze.py` 校验：`rules.json` 哈希、`samples/make_sample.py` 哈希、
`freeze_digest`（冻结字段的规范化哈希）、冻结与规则文件必须位于冻结路径，以及演练开始时间晚于 `frozen_at`
且携带同一 `freeze_digest` / `rules_sha256`。任何一项被改动即退出 1。

| 冻结项 | 值 |
|---|---|
| 预算 | 1 worker-session（本分支 `rsi/38-feedback-loop`，Orca dispatch `ctx_36f670a1ed0c`），已花 1；Token/费用按轮次账本记账，不在此处；外部服务、发布、客户联系、遥测均为 0 |
| 观察期 | 7 天（沿用 SELL-06：ISO 周队列，`as_of >= 该周周一 + 14 天` 才成熟；未成熟队列单列，绝不进分子分母） |
| 主指标 | `first_qualified_delivery_rate_within_7d`（SELL-06 定义，`experiments/sell-06/funnel.py report` 计算） |
| 最小有意义差异 | **10 个百分点**（下一轮与基线同臂比较，两轮合格样本均 ≥ 20） |
| 阈值 | `min_eligible_users_per_arm = 20`；`demand_signal_min_qualified_rate = 0.30`；`delivery_failure_max_unqualified_rate = 0.25`；`launch_failure_min_failed_runs = 1`；复述测试 `readers >= 5`、复述率 `>= 0.60`、记得试用动作 `>= 0.40`、`claim_leaks = 0` |
| 停止条件 | `delivery_failure` → 给 #25 候选并停止扩张该变体；`launch_failure` → 改上手流程并停止对该变体的定位投入；`understanding_gap` → 改表达；`no_demand_evidence` / `weak_demand` → 暂停扩张；`insufficient_evidence` → 不改排期、等待成熟后复测 |
| 固定设计 | 受众：2–5 人小团队里并行跑 2–4 个 coding agent 的技术负责人（SELL-05 定位 v1 假设）；渠道 `github`；版本 `0.2.0`；试用动作 `sh experiments/sell-05/try.sh` → `sell05-try-ok`；两变体 `A-coordination-cost`（`sell07-2026-w48-a`）与 `B-locate-the-wait`（`sell07-2026-w48-b`）；`as_of = 2026-12-21T12:00:00Z`，下一轮 `as_of = 2026-12-28T12:00:00Z` |
| 授权 | 仅离线（`authorization.status = offline_only`）；真实发布与试用需另行授权 |

## 决策规则（rules.json + feedback.py decide）

按 `evaluation_order` 依次判定，第一条命中的即该臂结果；整轮决策取所有臂里 `primary_priority` 最高者。
每条规则都有具名动作、负责人、对下一轮 Builder 排期的影响和**反例**（出现什么情况说明这条规则判错了）。

| 结果 | 动作 | 负责人 | 规则（阈值来自 FREEZE.json） | 对 Builder 排期的影响 |
|---|---|---|---|---|
| `understanding_gap` 理解偏差 | `change_the_message` 改表达 | Seller（定位） | 复述测试跑了（`readers > 0`）且未过线：复述率 < 0.60，或记得试用动作 < 0.40，或 claim leak > 0 | 重写该变体首屏与首段（改信息，不改产品） |
| `launch_failure` 启动失败 | `change_onboarding` 改上手流程 | Builder（上手）与 Seller | `trial_runs.started > 0` 且（失败 ≥ 1 或到达预期输出 < 启动数） | 先修计时试用的上手（前置条件、失败处理、回滚），停止该变体定位投入 |
| `delivery_failure` 真实交付失败 | `candidate_for_25` 给 #25 形成候选 | RSI（#25 研究队列）；Builder 接受或驳回工程建议 | `eligible >= 20` 且（（`qualified == 0` 且 `unqualified > 0`）或 `unqualified / eligible >= 0.25`） | Builder 接受且 RSI 确认 → 把候选（1 worker-session 预算）写入 #25 队列，并停止扩张该变体直到候选评审；Builder 驳回或 RSI 质疑 → 排期不变并记录原因；未表态 → `pending_roles`，暂不改排期 |
| `insufficient_evidence` 证据不足 | `hold_and_remeasure` | RSI | `eligible < 20`（含分母 0）或复述样本 < 5，且前三项未命中 | 不改排期；等观察期成熟后复测同一指标 |
| `no_demand_evidence` 无需求证据 | `pause_expansion` 暂停扩张 | 负责人（accountable）；Seller 汇报 | `eligible >= 20` 且 `qualified == 0` 且 `unqualified == 0` | 暂停该变体扩张；在出现需求证据前不再投入 |
| `weak_demand` 需求偏弱 | `pause_expansion` | 负责人；Seller 汇报 | `eligible >= 20` 且 `0 < rate < 0.30` 且前项未命中 | 暂停扩张；下一轮先复测同一指标 |
| `demand_signal` 需求信号 | `continue_next_round` | Seller；负责人决定扩张 | `eligible >= 20` 且 `rate >= 0.30` 且前项未命中 | 保留该变体，下一轮按同阈值复测同一指标；扩张仍需另行授权 |

**护栏（脚本强制）**：合成来源的轮次里每臂只能含 `synthetic` 来源，`authorized_import` 轮次不能含合成来源且必须
写明获准导入来源（二者绝不混用）；复用基线轮次的 `campaign_version` 被拒绝；固定设计（受众/渠道/版本/试用动作/预期
输出）与冻结不一致被拒绝；变体必须是冻结的 SELL-05 两变体之一；预算里不能估的项写 `unknown`（不是 0）；
决策记录必须有负责人、反例、Seller 判断、Builder 接受/驳回、RSI 复核；合成数据时 `market_validation.todo = true`、
`purchase_claimed = false`——**试用不是购买**。

## 离线演练（run_dry_run.sh，合成数据）

```sh
sh experiments/sell-07/run_dry_run.sh --out /tmp/sell07-dry-run
```

（2026-12-24 起这条命令把结果写到 `/tmp/sell07-dry-run/results`；当时的默认是直接覆盖提交的 `results/`，下面记录的输出即那次刷新。）

本次实跑输出（`results/dry-run.json` 记录 `started_at=2026-12-21T18:20:38Z`，`duration_s=16`，exit 0）：

```text
# SELL-07 dry run (synthetic data only; no publishing, no customer contact, no telemetry)
started_at=2026-12-21T18:20:38Z out=/tmp/sell07-dry-run
step=freeze_check ok=yes
step=sample_regenerated identical=yes
step=funnel_reports arms=2 next_round=1
step=trial_action status=pass last=sell05-try-ok duration_s=15
step=decide wrote=results/decision.json
step=remeasure wrote=results/remeasure.json
sell07-dry-run-ok started_at=2026-12-21T18:20:38Z frozen_at=2026-12-21T16:54:00Z arm_a=21/42=0.5000(demand_signal->continue_next_round) arm_b=0/40=0.0000(delivery_failure->candidate_for_25) candidate=Q-sell07-6551e9c5 next_round=12/40=0.3000 delta=+30.00pp verdict=keep trial=pass duration_s=16
```

演练步骤：① `check-freeze`；② 重新生成合成样例并与提交的 8 个文件逐字节比对；③ 用 **SELL-06 `funnel.py report`**
出 3 份报表（A、B 的 `as_of=2026-12-21T12:00:00Z`，下一轮的 `as_of=2026-12-28T12:00:00Z`）；④ 跑 **SELL-05 计时试用**
`try.sh`（临时 `--root`，热构建复用仓库 `target/`，末行 `sell05-try-ok`，本次 15 s，trial 日志记录的 commit 为 `dedfc0a`），把结果写成 `trial_runs` 信号；
⑤ `feedback.py decide` 写决策记录与 #25 候选；⑥ `feedback.py remeasure` 写下一轮复测；⑦ 复查冻结早于演练。
`--no-trial` 跳过第 ④ 步并用已记录的 `results/trial-signal.json`；`--results DIR` 指定结果目录。

**2026-12-24 复核（main `ec499cd`，harness 0.2.8）**：

- **默认不再改动已提交文件**：此前 `--results` 默认是 `experiments/sell-07/results`，照上面的命令跑一遍会重写
  `decision.json`、`decision.md`、`dry-run.json`、`remeasure.json`、`remeasure.md`（跑试用时还有 `trial-signal.json`、
  `trial.log`），只变时间戳。现在默认写到 `<out>/results`；要刷新提交的副本须显式传 `--results experiments/sell-07/results`。
- **冻结的版本与实际试用的版本**：`FREEZE.json` 固定 `harness_version: 0.2.0`，而试用跑的是当前检出的构建。现在
  `trial-signal.json` 记录试用构建的版本（`try.sh` 打印的 `version=`，即 `rust/Cargo.toml`，golden 测试跑的就是这次构建），
  `dry-run.json` 的 `trial_action.harness_version` 记下它；`check-freeze --dry-run` 输出 `trial_harness_version` 与 `deviations`，
  版本不符记为**偏差**（不判失败：冻结的阈值与规则照样适用，但这次试用没有在冻结的构建上跑）。末行多了
  `harness_version=… deviations=N`，每条偏差另起一行 `sell07-deviation …`。提交的 `dry-run.json` 早于这个字段，
  `check-freeze` 退回读同目录 `trial.log` 的 `version=0.2.0`：与冻结一致，无偏差。在今天的构建上跑完整演练：
  `step=trial_action status=pass … harness_version=0.2.8`，末行 `… verdict=keep trial=pass … harness_version=0.2.8 deviations=1`，
  `sell07-deviation harness_version: the trial built 0.2.8, the freeze fixed 0.2.0`，退出 0。

### 合成样例（`samples/`）与结果

| 臂 | 变体 | campaign | 成熟合格用户 | 7 天内首次合格交付 | 不合格尝试 | 未成熟 | 付费证据 | 结果 → 动作 |
|---|---|---|---|---|---|---|---|---|
| A | `A-coordination-cost` | `sell07-2026-w48-a` | 42 | 21（**50.00%**） | 4（0.095） | 6 | 0 | `demand_signal` → `continue_next_round` |
| B | `B-locate-the-wait` | `sell07-2026-w48-b` | 40 | 0（**0.00%**） | 18（0.450） | 5 | 0 | `delivery_failure` → `candidate_for_25` |
| 下一轮 | `B-locate-the-wait` | `sell07-2026-w51-b`（`as_of=2026-12-28T12:00:00Z`） | 40 | 12（**30.00%**） | 4 | 4 | 0 | 相对基线 0.00% **+30.00 pp** → **keep** |

`decision.md` 的完整逐项判定见 [results/decision.md](results/decision.md)；要点：

- **整轮决策**：`delivery_failure` → `candidate_for_25`，臂 `B-locate-the-wait`（两臂中主优先级最高）。
  负责人：`RSI (research queue #25); Builder accepts or rejects the engineering suggestion`。
- **反例**（规则自带，写入记录）：“不合格尝试若是与产品无关的原因被拒（评审者失误、重复提交或生成器缺陷），
  则失败是测量假象，动作应是重新测量，而不是给 #25 候选。”
- **三方表态**（合成演练中由 `samples/round.json` 的 `roles` 给出）：Seller 判断 B 卡在真实交付而非信息或启动；
  Builder **接受**对 B 的 1 worker-session 上手/任务模板工程建议；RSI 复核 **确认**（合成来源、仅计成熟队列、
  无付费事件、不把试用当购买）。
- **#25 候选** `Q-sell07-6551e9c5`（[results/candidate-for-25.json](results/candidate-for-25.json)）：
  `source_kind = repeated-failure`，`impact = 18`（不合格尝试数），`repeat = 3`（出现不合格尝试的成熟队列
  W48/W49/W50），`budget` 为 1 worker-session 且验证时间/Token/费用均为 `unknown`，带可证伪条件；
  `evolve_entry` 与 `harness::evolve::queue::Entry` 同形（`rust/tests/sell07.rs` 反序列化校验），但它只是一个文件，
  **没有进入真实队列**：`harness evolve queue` 没有导入路径；`harness evolve queue --manual` 与 `harness evolve reject`
  自 RSI-009 起拒绝真实队列里没有的 id。本轮未改 Rust 核心。（2026-12-24 更正：此前这里写的是「RSI 可直接把它并入
  `harness evolve queue --json` 的 `ranked` 列表，或作为 `--manual` 的人工评分输入」，在 main 上不成立。）
  候选 id 的格式也不同：真实队列的 id 是 `Q-` 加 `<source_kind>|<key>` 的 SHA-256 前 8 位；这里是 `Q-sell07-` 加
  `sell07|<变体>|<campaign>|unqualified=…|eligible=…|qualified=…` 的前 8 位。记录里的 `Q-sell07-6551e9c5` 保持原样，
  因为改格式就要重写已记录的演练结果，而它反正不进真实队列。
- **下一轮复测**（[results/remeasure.md](results/remeasure.md)）：同一指标
  `first_qualified_delivery_rate_within_7d`，基线 B 0/40（0.00%）→ 当前 12/40（30.00%），**+30.00 pp ≥ 10 pp**
  → **keep**（保留该变体）；记录含反例与 `market_validation.todo = true`。

## 复现

在仓库根目录，只需 Python 3 标准库；全部输出写到临时目录，不触碰真实 `~/.harness`，不联网：

```sh
# 0. 冻结校验（含“冻结早于演练”检查）
python3 experiments/sell-07/check_freeze.py

# 1. 全部 17 条测试（规则分支、冻结篡改检测、版本偏差、来源护栏、复测判定）
python3 experiments/sell-07/test_feedback.py

# 2. 完整离线演练（含 SELL-05 计时试用；约 20 s 热构建；结果写到 /tmp/sell07-dry-run/results）
sh experiments/sell-07/run_dry_run.sh --out /tmp/sell07-dry-run

# 3. 不跑试用、复用已记录试用信号（约 1 s）
sh experiments/sell-07/run_dry_run.sh --no-trial --out /tmp/sell07-notrial --results /tmp/sell07-results

# 3b. 只有要刷新提交的结果时才写进仓库
sh experiments/sell-07/run_dry_run.sh --out /tmp/sell07-dry-run --results experiments/sell-07/results

# 4. 单独应用决策规则 / 下一轮复测（读提交的合成样例）
python3 experiments/sell-07/feedback.py decide --freeze experiments/sell-07/FREEZE.json --rules experiments/sell-07/rules.json --round experiments/sell-07/samples/round.json
python3 experiments/sell-07/feedback.py remeasure --freeze experiments/sell-07/FREEZE.json --rules experiments/sell-07/rules.json --baseline experiments/sell-07/results/decision.json --round experiments/sell-07/samples/next-round/round.json

# 5. 重新生成合成样例（结果应逐字节相同）
python3 experiments/sell-07/samples/make_sample.py --out /tmp/sell07-samples
```

Rust 侧测试 `rust/tests/sell07.rs` 在 `make verify` 里运行：跑 `test_feedback.py`、以 `--no-trial` 重放
`run_dry_run.sh`、并把提交的 `candidate-for-25.json` 的 `evolve_entry` 反序列化为
`harness::evolve::queue::Entry` 校验（`budget_*` 均为 unknown、`score` 为 null）。

## 数据来源与真实性

- **合成**：`samples/` 下所有事件与聚合曝光由 `samples/make_sample.py` 生成，每条记录 `source` 为
  `synthetic: sell-07 sample generator (make_sample.py)`；`feedback.py` 对合成轮次强制只允许 `synthetic` 来源，
  并把 `provenance: synthetic` 写进决策、候选与复测记录。
- **未导入真实数据**：没有导入任何 X、GitHub 或第三方数据，没有网络调用；`samples/next-round/` 是下一轮路径的
  合成演练，不是真实复测。
- **未做（需另行授权）**：真实发布、联系读者做复述测试、真实用户试用、真实数据导入、启用遥测。`FREEZE.json`
  的 `authorization.status = offline_only` 记录了这一点。
- **市场验证待办**：`market_validation.status = open`、`todo = true`、`purchase_claimed = false`、
  `paid_evidence_users = 0`——只用模拟数据时市场验证保持待办，**不将试用视为购买**。

## 已知局限

- 合成样例的数值是为了让每条规则分支都能被演练到而构造的（A 50% 合格、B 0% 且 18 次不合格尝试），不是对真实
  定位效果的预测；`#25` 候选是**真实交付失败分支的演练输出**，不是已证实的真实交付失败。
- 10 pp 最小有意义差异与 20 个合格用户/臂的下限是运行前冻结的判断值（基于 SELL-06 合成样例规模），不是从真实
  数据估出的统计功效；真实试点前若需调整，应另立新冻结（新 `frozen_at` 与新 `freeze_digest`），不能事后修改。
- 复述测试（SELL-05 `restatement-test.md`）与真实计时试用都未对真人执行；`understanding_gap` 与
  `launch_failure` 规则只在测试夹具与 `--trial-signal` 路径上验证过。
- `feedback.py decide` 不调用 `harness evolve queue`：候选以 `evolve_entry` JSON 输出，形状与真实队列的条目相同，
  但 `harness evolve queue` 没有导入路径，这个候选进不了真实队列，也不能用 `--manual` 打分（2026-12-24 更正此前
  「由 RSI 并入 #25 队列」的说法）；要进队列，得先有导入路径或由 RSI 在真实记录里复现这次失败。
- 计时试用的时长（热构建约 15–20 s）来自本机 14 核 macOS、n=1；冷构建更慢。

## 实耗

| 项 | 实耗 |
|---|---|
| 预算 | 1 worker-session（分支 `rsi/38-feedback-loop`，Orca dispatch `ctx_36f670a1ed0c`）；Token/费用按本轮账本记账 |
| 离线演练 `run_dry_run.sh`（含 SELL-05 计时试用） | 16 s（`results/dry-run.json` `duration_s=16`，其中试用 15 s），exit 0 |
| `run_dry_run.sh --no-trial` | 1 s，exit 0 |
| `test_feedback.py`（15 条） | 约 1 s，exit 0 |
| 证据 `E-20261221-b610a9`（`harness prove`，临时 `HARNESS_HOME`） | 1.95 s，exit 0：`check_freeze.py` + `test_feedback.py` → `feedback tests: 15/15 passed` |
| 证据 `E-20261221-10cd05`（`harness prove`，临时 `HARNESS_HOME`） | 0.5 s，exit 0：`run_dry_run.sh --no-trial` 重放 → `sell07-dry-run-ok … verdict=keep` |
| 外部服务 / 发布 / 联系客户 / 遥测 | 0（全程离线） |

## 下一条假设

如果在经授权的真实试点里，对变体 B `B-locate-the-wait` 采用 A 的同一固定设计（受众、`github` 渠道、0.2.0、
同一计时试用）并补上首次合格交付的上手引导，那么下一轮同指标
`first_qualified_delivery_rate_within_7d` 相对基线 0.00% 至少提高 10 个百分点且不合格尝试比例低于 0.25；
若提高不足 10 pp 则记录 `insufficient` 并延长观察，若下降 10 pp 以上则 `revert`。可证伪：真实数据下 B 的合格率
仍为 0% 且不合格尝试比例 ≥ 0.25（交付失败不是上手问题），或复述测试显示读者根本没记住 B 的那句话（应先改表达）。
在此之前不发布、不联系客户、不启用遥测；真实试点需单独的授权 ask。
