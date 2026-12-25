# SELL-08 · 把客户试用窗口和延误损失带进 RSI 排期（issue #89）

Issue [#89](https://github.com/Danceiny/harness/issues/89)（路线图 #14，接 #38 反馈记录、#86 决策格式、#88 暂缓时钟）。
本目录交付**离线试用窗口演练**：一份可回放的请求（问题证据、观察窗口起止与时区、准备/复验耗时、错过窗口会失去什么、
最小替代动作、负责人，首次合格交付 / 再次使用 / 付费分开记，未知金额不填零），同一个需求的两份只差时间窗口的样本，
两组反例（用户没看懂 → 先改说明；没有需求证据 → 停止扩张；只有真实交付受阻且可复现才交 Builder；互动量不折成收入），
同一机会只入队一次的幂等队列条目，以及窗口到期后的结果保存（错过 / 如期 / 未知）、下轮相同动作的等待损失核对与决策前后记录。

**结论先行**：合成样例（`as_of=2026-12-22T12:00:00+08:00`，下次复查 `2026-12-28T09:00:00+08:00`，全程 `Asia/Shanghai`，
复用 SELL-07 的 `opportunity_id=opp-parallel-verify-wait`、受众、`github` 渠道、试用动作 `sh experiments/sell-05/try.sh`
→ `sell05-try-ok`）里：

- **同一需求的窗口尚有余量**（`same-need-slack`：窗口 2027-01-04 09:00 → 2027-01-08 18:00 +08:00，晚于下次复查）且
  上游已有可核对的改动（`4c53dae` 的 `rust/tests/support/mod.rs` 里 `fn private_seat_root`，是 `HEAD` 的祖先）→
  `defer_full_build`：**允许暂缓完整开发**，窗口到期只复验，重型功能继续等（`full_build=wait`）；若错过窗口预计等待
  **34020 分钟**（窗口结束到下一个窗口开始）。
- **同一个需求只把窗口提前到下次复查之前**（`same-need-urgent`：窗口 2026-12-23 09:00 → 2026-12-25 18:00 +08:00）→
  `schedule_small_trial`：**立即重评**并安排可回退的小试验（`sh experiments/sell-05/try.sh`，回退 = 丢弃临时试验目录，
  15 分钟）；准备 + 复验 + 回退余量都塞不下时改交负责人（`hand_to_owner`）；重型功能仍继续等（`full_build=wait`）；错过窗口
  预计等待 **13860 分钟**。
- **两个反例与两条护栏**：`counter-message` 复述测试未过 → `change_the_explanation_first`（先改说明，不排期）；
  `counter-no-demand` 合格交付 0 且不合格尝试 0 → `stop_expansion`（停止扩张）；`counter-builder` 真实交付受阻且可从
  记录的命令复现 → `hand_to_builder`（不可复现或非真实交付受阻都落回窗口决策）；`interaction_counts` 拒绝任何
  `revenue`/`amount`/`price`/`paid` 键（互动量绝不折成收入）。
- **同一机会只入队一次**：五份样本都指向同一个 `opportunity_id`，入队后是**一个**条目 `Q-aefc97d3`
  （`source_kind=trial-window`，`observations=5`，证据 token 取并集，`score=null`，所有预算/影响/重复度都是 `unknown`），
  与 #25 队列 `harness::evolve::queue::Entry` 同形（`rust/tests/sell08.rs` 校验）；同一机会再次入队只合并、不新增。
- **窗口到期后**（三份结果样本）：`missed` 的观察等待损失 13860 分钟 = 预计等待损失 13860（`confirmed`），
  **改变了下一次排期**（`schedule_small_trial` → `hand_to_owner`）；`on_time` 损失 0（`not_incurred`），排期不变
  （`defer_full_build` → `defer_full_build`）；`unknown` 保持 `unknown`（不是 0），排期不变、下轮同动作复核。
- **和 #86 的决策格式互通**：`samples/timing.json` 经真实二进制 `harness evolve queue --timing` 给出 6 条决策
  （`wait` / `now` / `stop` / `now` / `owner_review` / `owner_review`，其中 `unknown-cost` 的节省额是 `unknown` 不写 0）。

全程**只用合成数据**：未发布、未联系客户、未启用遥测、未花钱；付费金额是 `{"unknown": "…"}`，**试用不是购买**；
市场验证保持待办。未改动 Rust 产品代码与命令行。

## 目录

| 路径 | 内容 |
|---|---|
| [trial_window.py](trial_window.py) | 标准库引擎：`validate`、`decide`、`enqueue`、`close`、`batch` 五个子命令；退出码 0 正常、1 拒绝、2 文件不可读或参数错 |
| [samples/make_sample.py](samples/make_sample.py) | 确定性样例生成器（同输入逐字节相同） |
| [samples/requests/](samples/requests/) | 五份可回放请求：`same-need-slack`、`same-need-urgent`、`counter-message`、`counter-no-demand`、`counter-builder` |
| [samples/outcomes/](samples/outcomes/) | 三份窗口到期结果样本：`same-need-urgent-missed`、`same-need-slack-on-time`、`same-need-slack-unknown` |
| [samples/timing.json](samples/timing.json) | RSI-013（#86）格式的 6 个外部案例：复用同一窗口事实，`harness evolve queue --timing` 可直接回放 |
| [samples/schedule.json](samples/schedule.json) | 回放期望：五个决策、队列条目 id、两份窗口、三份到期结果、六条 timing 决策 |
| [test_sell08.py](test_sell08.py) | 22 条测试（2026-12-24 起；原为 20 条）：契约与分开计数、未知金额不为 0、同一需求只差窗口、允许暂缓 / 提前立即重评、交负责人、反例、上游可核对、时区与边界（含 DST）、入队去重、条目形状、到期结果与排期改变、#88 暂缓时钟（缺口 / 到期交负责人）、浅克隆下上游提交可核对（本地 file:// 浅克隆回归）、暂缓记录交给 RSI-014 自己的校验器、声明的 commit 在本检出里只读核对（仅完整克隆且已有该提交时；否则 skipped）。上游规则一律对临时目录里离线构建的夹具仓库核对，不联网、不碰本检出的 `.git` |
| [replay_sell08.sh](replay_sell08.sh) | 一键重放：重新生成并逐字节比对 10 个样例 → 引擎测试 → 批量决策 / 入队 / 到期结果 → 断言；末行 `sell08-replay-ok …`。默认写到 `<out>/results`、上游规则对夹具核对（`--upstream fixture`）；只有显式 `--results experiments/sell-08/results --upstream real` 才刷新提交的结果 |
| [results/](results/) | 一次真实回放的产物（`--upstream real`，完整检出）：五份 `decision-*.json`、三份 `outcome-*.json`、`queue.jsonl` / `queue.json`、`timing.json`、`overview.json`；2026-12-24 起另有 `rsi014-deferral-same-need-slack.json`（见下文 #88 一节） |

## 请求格式（`harness.sell.trial-window.request/v1`）

一份请求 = `need`（需求，两份同需求样本逐字节相同）+ `observation_window`（观察窗口）。复用字段由 SELL-07 的
`FREEZE.json` 核对：`opportunity_id`、`audience`、`channel`、`harness_version`、`trial_action`、`expected_output`
任一不等即拒绝。

| 字段 | 含义 |
|---|---|
| `need.problem_evidence[]` | 问题证据：`Danceiny/harness#9`（issue）、`experiments/sell-03/results/observation.json#/lanes/2/lock_wait_s`（689 秒被动观测）、`experiments/rsi-006/results/full-gate-metrics.json#/answers/m1_wait_minutes`（串行均值 5.061 分钟，n=6） |
| `need.prep_minutes` / `verify_minutes` / `rollback_minutes` | 准备 30、复验 20、回退余量 0；最晚开工点 = 窗口结束 − 三者之和（本样例 = 窗口结束 − 50 分钟） |
| `need.loses_if_missed.items[]` | 错过窗口会失去什么（窗口作废、689 秒等待仍在、首次合格交付 / 再次使用 / 付费各自顺延） |
| `need.minor_alternative` | 最小替代动作：`sh experiments/sell-05/try.sh`，回退 = 丢弃临时目录，15 分钟 |
| `need.owner` | 负责人：Seller（窗口排期决策）、Builder（并行验证路径的工程改动）、RSI（队列条目与下轮排期核对） |
| `need.counts.first_qualified_delivery` / `.reuse` / `.payment` | **分开记**：状态 `not_yet` 时 `count` 必须是 `null`（不是 0）；`payment.amount` 是 `{"unknown": "…"}` 或 `null`，数字（含 0）一律拒绝 |
| `need.interaction_counts` | 互动量单列，含 `revenue`/`income`/`amount`/`usd`/`price`/`paid` 任一子串的键直接拒绝 |
| `need.upstream_change` | 上游可核对改动：40 位 commit、`path`、`symbol`；核对规则：声明的 commit 必须存在（浅克隆里按 SHA 向仓库自己的 `origin` 拉取该提交，拉不到即不可核对，绝不因 HEAD 有符号就通过），且必须是 `HEAD` 的祖先（浅克隆里 `merge-base --is-ancestor` 受截断影响时先 `git fetch --unshallow origin` 补全历史再判，仍无法判定即不可核对），该符号须同时出现在 commit 的 `path` 与 `HEAD`（或工作区文件）里 |
| `need.demand_evidence` | 需求证据：`present` 且合格交付 > 0，或 `absent`；`absent` 或合格 = 0 且不合格 = 0 → 停止扩张 |
| `need.restatement` | 复述测试（可空）：`readers`、`restated_core_concept`、`recalled_trial_action`、`claim_leaks`，阈值读 SELL-07 冻结值 |
| `need.delivery_blocker` | 真实交付阻碍（可空）：`real_delivery_blocked`、`reproducible`、`command`、`observed`、`reproduce`。两个布尔值是**请求方声明的**，引擎不执行 `reproduce` 命令去复现；决策记录里的 `real_delivery_blocked=… reproducible=…` 即这份声明 |
| `need.deferral` | 与 #88 暂缓时钟兼容的字段（见下节）：`org`、`candidate_id`、`hypothesis_version`、`owner`、`wait_kind`、`started_at`、`waiting_for`、`trigger`、`next_review_at`、`wait_deadline`、`review_limit`/`reviews_used`、`cost_limit_minutes`/`cost_used_minutes`、`fallback` |
| `observation_window` | `start`、`end`、`timezone`、`next_window_start`；必须 `start < end < next_window_start`，时间戳必须带偏移且与声明的时区在该时刻一致（缺偏移、偏移与时区不符、未知时区都拒绝） |

## 决策顺序（第一条命中即结论）

| 顺序 | 信号 | 决策 | 对重型和完整开发的影响 |
|---|---|---|---|
| 1 | 复述测试未过（阈值来自 SELL-07） | `change_the_explanation_first` 先改说明 | 不排期 |
| 2 | 无需求证据（`absent`，或合格 = 0 且不合格 = 0） | `stop_expansion` 停止扩张 | 不排期 |
| 3 | 真实交付受阻且可复现 | `hand_to_builder` 交 Builder | 完整开发等修复 |
| 4 | 窗口在下次复查之前结束，或最晚开工点已过 | 小试验在窗口结束前塞得下（且仍有准备余量 `room`）→ `schedule_small_trial` 立即重评并安排可回退小试验；否则 → `hand_to_owner` 交负责人 | **重型功能继续等**（`wait`） |
| 5 | 窗口晚于下次复查，且有可核对的上游改动 | `defer_full_build` 允许暂缓完整开发，窗口到期只复验 | 完整开发等（`wait`） |
| 6 | 窗口晚于下次复查，但上游改动不可核对 | `owner_review` 请负责人确认 | 完整开发等（`wait`） |

`room`（准备余量）在 `as_of < 最晚开工点` 时为真；空间仍够、窗口尚未开始或已经打开都可以立即安排小试验。窗口已打开但在最晚开工点及之后则 `room=false` → `hand_to_owner`。

### 与 #88 暂缓时钟的兼容字段（`need.deferral`）

#88（RSI-014）要求暂缓记录绑定组织、候选 ID 和假设版本，写下负责人、开始时间、等什么、可核对的触发条件、
下次复查、最晚等待期限、复查次数与成本上限、到期替代方案；缺必要项须指出缺口，不能静默搁置；到期交负责人、不自动续等。
本节最初写于 #88 合入之前，SELL-08 在 `need.deferral` 里按这套语义预留兼容字段（不依赖 #88 的代码）：

- 计划复查 = 团队复查、最晚开工点（最晚开工点 = 硬交付日 − 实施耗时 − 独立复验 − 回退余量，本样例即窗口结束 − 50 分钟）、
  等待期限三者中最早者；首轮复查最迟 7 天。
- `wait_kind` 区分 `strategic_wait`（策略性等待）、`human_pause`（人工暂停）、`awaiting_authorization`（等授权）。
- `reviews_used >= review_limit`、`cost_used_minutes >= cost_limit_minutes`、`now >= wait_deadline`、`now >= 最晚开工点`
  任一成立即到期：`hand_to_owner`，由负责人执行 `fallback`，**不自动续等**。
- 缺任一必填项（或 `candidate_id` 不是该机会的队列条目 `Q-aefc97d3`）→ `owner_review` 并在 `gaps` 逐项列出，绝不静默暂缓。
- `now >= planned_review` 时仍 `defer_full_build` 但 `review_due=true`，只核对触发条件（`trigger`），未达触发不重跑整轮。

无 `need.deferral` 的请求按原决策顺序工作（字段可空）；有该字段时以上规则叠加在「完整开发等待」的决策上。

**2026-12-24 复核（main `ec499cd`，harness 0.2.8）**：#88 已于 PR #98（`56759c1`）合入，记录格式是
`harness.rsi014.deferral/v1`（[`experiments/rsi-014/`](../rsi-014/README.md)）。原先的 `need.deferral` 直接交给
`python3 experiments/rsi-014/clock.py check` 会缺 5 项：`schema`、`id`、`fallback_executor`、`wait_cap_at`、`review_budget`。
现在 `trial_window.py` 的 `rsi014_deferral()` 把它转成 RSI-014 记录，`batch` 为允许暂缓的决策写出
[`results/rsi014-deferral-same-need-slack.json`](results/rsi014-deferral-same-need-slack.json)，样例本身不变：

- `id` = `D-sell08-aefc97d3-<sample_id>`；`wait_cap_at` = `wait_deadline`；`fallback_executor` = 暂缓的 `owner`（SELL-08
  到期交负责人、由负责人执行 `fallback`）；`review_budget.max_reviews` = `review_limit`（4）；`status` 由 `wait_kind` 映射
  （`human_pause` → `manual_pause`）；`commitment.delivery_at` = 窗口结束，工时 = 准备 / 复验 / 回退分钟 ÷ 60，不写
  `window_start_at`（小试验在窗口**内**跑），所以 RSI-014 算出的最晚开工点与 SELL-08 相同（`2027-01-08T09:10:00Z`）。
- SELL-08 的成本上限按复查次数和人工分钟（`cost_limit_minutes` 120）记，**没有记录任何金额**；RSI-014 的
  `max_cost_micro`、`per_review_micro`、`wait_per_hour_micro` 是微美元整数。这三项按约定写 `{"unknown": "…"}`，不编数字、
  不写 0。RSI-014 对金额没有 unknown 写法，所以 `clock.py check` 仍返回 `ok: false`，**只**点名这三项：

```sh
python3 experiments/rsi-014/clock.py check --record experiments/sell-08/results/rsi014-deferral-same-need-slack.json
```

- `test_sell08.py` 的 `test_deferral_is_an_rsi014_record_its_validator_reads` 用 RSI-014 自己的 `clock.validate` 核对：
  缺口恰好是这三项；只在测试里把三项临时填成整数时无任何缺口，`schedule` 的最晚开工点与 SELL-08 一致，状态
  `strategic_wait`；`same-need-urgent` 的记录被 RSI-014 拒绝（下次复查晚于最晚开工点），与 SELL-08 不暂缓、改排小试验一致。
  要让 RSI-014 接受，负责人须给这次暂缓定一个金额预算；这是待补的输入，不是脚本能推出的值。

## 到期结果与下轮核对（`close`）

- 结果只接受 `missed` / `on_time` / `unknown`；`observed_at` 必须不早于窗口结束；下轮动作必须是**同一个**试用动作与
  预期输出（`sh experiments/sell-05/try.sh` → `sell05-try-ok`），否则拒绝。
- `expected_wait_loss` = 窗口结束到 `next_window_start` 的绝对分钟数；`observed_wait_loss`：`missed` 用结果里
  实际的下一个窗口开始计算并与预计比较（相等 `confirmed`，不等 `mismatch` 并记录）；`on_time` 为 0（`not_incurred`）；
  `unknown` 保持 `{"unknown": "…"}`（不是 0）。
- 同时写 `schedule_before` 与 `schedule_after`：`missed` 且之前是窗口类决策时改为 `hand_to_owner`（`changed_next_schedule=true`）；
  `on_time` 回到 `defer_full_build`（不改变则 `false`）；`unknown` 不改排期。非窗口决策（如 `stop_expansion`）不被结果覆盖。

| 样本 | 结果 | 预计等待损失（分钟） | 观察等待损失（分钟） | 下轮核对 | 决策前 → 决策后 | 是否改变下一次排期 |
|---|---|---|---|---|---|---|
| `same-need-urgent-missed` | `missed` | 13860 | 13860 | `confirmed` | `schedule_small_trial` → `hand_to_owner` | **是** |
| `same-need-slack-on-time` | `on_time` | 34020 | 0 | `not_incurred` | `defer_full_build` → `defer_full_build` | 否 |
| `same-need-slack-unknown` | `unknown` | 34020 | `unknown` | `unknown` | `defer_full_build` → `defer_full_build` | 否 |

## 幂等入队（`enqueue`，复用 #25/#86 队列语义）

- 条目 id = `Q-` + sha256(`trial-window|<opportunity_id>`) 前 8 位 = **`Q-aefc97d3`**；与 `evolve::queue::candidate_id`
  同法（`<source_kind>|<key>`），字段与 `harness::evolve::queue::Entry` 同形（`rust/tests/sell08.rs` 反序列化校验）。
- 同一 `opportunity_id` 只保留一条：第二次、第三次入队都按 id 合并（`observations` 累加、`source` 与 `marks` 取并集、
  保留首次的假设与窗口），`queue.jsonl` 始终只有一行；五份样本入队后 `observations=5`、`queue_size=1`。
- 所有估算都是 `{"unknown": "…"}`：影响（窗口是一次机会不是重复次数）、重复度（还没有第二次观察）、验证秒数 / Token /
  成本；`score` 与 `effective_score` 为 `null`，理由写明「任一因子未知则分数未知，绝不写 0」。

## 与 #86 决策格式互通（`samples/timing.json`）

六个 `external:trial-window:opp-parallel-verify-wait:*` 案例复用同一份窗口事实，由真实二进制
`harness evolve queue --timing experiments/sell-08/samples/timing.json --json` 回放（临时 `HOME`/`HARNESS_HOME`）：

| 案例 | 决策 | 原因 |
|---|---|---|
| `slack` | `wait` | 节省超过延误 + 复查，且有有效的复查计划 |
| `urgent` | `now` | 延误 + 复查超过节省 |
| `no-demand` | `stop` | 需求消失 |
| `builder` | `now` | 交付已经受损 |
| `understanding-gap` | `owner_review` | 没有已证明的优势（先改说明） |
| `unknown-cost` | `owner_review` | 未知成本（节省额 `unknown`，不是 0） |

## 复现

在仓库根目录，只需 Python 3 标准库；输出写到临时目录，不触碰真实 `~/.harness`，不联网：

```sh
# 0. 22 条引擎测试（上游规则对离线夹具核对；只需 git，不联网）
python3 experiments/sell-08/test_sell08.py

# 1. 一键重放（重新生成并逐字节比对 10 个样例、跑测试、批量决策 / 入队 / 到期结果、断言；含 #86 timing 回放）
#    结果写到临时目录下的 results/，上游规则对夹具核对（--upstream fixture）
sh experiments/sell-08/replay_sell08.sh --bin target/debug/harness --out /tmp/sell08-replay

# 2. 不带二进制时（timing 步骤显示 skipped）
sh experiments/sell-08/replay_sell08.sh --out /tmp/sell08-replay --results /tmp/sell08-results

# 3. 刷新提交的结果：对本检出的真实历史核对声明的 commit（浅克隆里会向 origin 拉取）
sh experiments/sell-08/replay_sell08.sh --bin target/debug/harness --upstream real --results experiments/sell-08/results

# 4. 单个请求决策 / 单个窗口到期（对本检出的真实历史核对上游改动）
python3 experiments/sell-08/trial_window.py decide --request experiments/sell-08/samples/requests/same-need-urgent.json
python3 experiments/sell-08/trial_window.py close --request experiments/sell-08/samples/requests/same-need-urgent.json --outcome experiments/sell-08/samples/outcomes/same-need-urgent-missed.json

# 5. 重新生成合成样例（结果应逐字节相同）
python3 experiments/sell-08/samples/make_sample.py --out /tmp/sell08-samples
```

末行可断言：`sell08-replay-ok as_of=2026-12-22T12:00:00+08:00 decisions=slack:defer_full_build,urgent:schedule_small_trial,message:change_the_explanation_first,no-demand:stop_expansion,builder:hand_to_builder queue=Q-aefc97d3 entries=1 outcomes=missed:hand_to_owner/on_time:defer_full_build/unknown:defer_full_build wait_minutes_if_missed=13860 timing=6/6 upstream=fixture`
（2026-12-24 起末尾多了 `upstream=fixture|real`，说明上游改动对什么核对）。

**上游核对的两种模式（2026-12-24 起）**：`--upstream fixture`（重放默认，测试一律如此）在临时目录里用 git 离线建一个小仓库：
基线提交 → 加入声明的 `path` 与 `symbol` 的提交（代替声明的 commit，身份、日期与内容固定，所以哈希处处相同）→ 之后的 `HEAD`；
核对规则（存在、是 `HEAD` 祖先、符号在 commit 与 `HEAD` 里）照旧走 `verify_upstream`，只是对夹具跑，决策记录在
`signals.upstream_check.stand_in` 里写明代替用的提交，理由写「verifiable in a fixture repository standing in for main」。
这样 `make verify` 在 `origin` 不可达的深度 1 克隆里也只需要离线的 git，测试不再对本检出 `git fetch` / `--unshallow`，
也不再写 `.git/harness-sell08-upstream.lock`。夹具只证明规则与记录路径，不证明声明的 commit 在 main 上：那是
`--upstream real` 的事（PR #107 修好的浅克隆路径仍在，提交的 `results/` 就是在完整检出里用它生成的；完整克隆里
`test_declared_upstream_commit_in_this_checkout_read_only` 也会只读核对一次）。两种模式得出的决策相同；队列、到期结果、overview、timing
与 RSI-014 记录逐字节相同，`decision-*.json` 只差上游核对细节（slack 还差那句理由）。

Rust 侧测试 `rust/tests/sell08.rs` 在 `make verify` 里运行：跑 `test_sell08.py`、以真实二进制重放 `replay_sell08.sh`（`--upstream fixture`，
结果写到临时目录）、把 `results/queue.jsonl` 的唯一条目反序列化为 `harness::evolve::queue::Entry` 校验（未知估计保持 `unknown`，`score` 为 `null`），
并检查提交的 RSI-014 暂缓记录（金额三项保持 `unknown`）。

## 数据来源与真实性

- **合成**：`samples/` 下全部请求、结果与 timing 样例由 `samples/make_sample.py` 生成，`provenance` 为
  `synthetic: sell-08 sample generator (make_sample.py)`；时间、分钟数和人员角色都是为演练每条分支而设的示例值。
- **复用（均为仓库内既有产物，未改）**：`opportunity_id=opp-parallel-verify-wait` 与受众 / 渠道 / 版本 / 试用动作来自
  [`experiments/sell-04/opportunity.json`](../sell-04/opportunity.json) 与 [`experiments/sell-07/FREEZE.json`](../sell-07/FREEZE.json)；
  问题证据引用 `#9`、`experiments/sell-03/results/observation.json`、`experiments/rsi-006/results/full-gate-metrics.json`；
  上游可核对改动是 `experiments/rsi-006/` 记录的私人席位根修复（commit `4c53daedb073a19c554819a4e77f5448e9fa80f0`，2026-12-24 更正：此前这里少抄了一位，
  `rust/tests/support/mod.rs` 的 `fn private_seat_root`，用本地 `git cat-file`、`git merge-base --is-ancestor`
  与 `git show` 核对；浅克隆里先按 SHA 向仓库自己的 `origin` 拉取该提交、必要时 `git fetch --unshallow origin`
  补全历史，拉不到或仍无法判定祖先关系即不可核对，绝不因 `HEAD` 有符号而通过）；
  决策格式来自 [`experiments/rsi-013/timing.json`](../rsi-013/timing.json) 与 `harness evolve queue --timing`。
- **未导入真实数据、未做外部动作**：不发布、不联系客户、无遥测；核对我们自己的上游提交时，仅在浅克隆里、且是对真实历史核对
  （`replay_sell08.sh --upstream real`、或直接用 `trial_window.py decide` / `close`）时会向仓库自己的
  `origin` 做只读 `git fetch`（不拉取也不改动任何外部数据；测试与默认重放只用离线夹具），没有真实客户窗口或付款数据；真实发布、联系客户、收集遥测仍需
  另行授权。合成结果中的「合格交付 21/42」「需求证据」等是 SELL-07 演练样例的引用，不是真实市场验证。
- **市场验证待办**：结论只证明规则、去重、边界和记录路径在合成数据上成立；真实客户是否会为试用窗口给出可核对的
  起止时间、以及错过窗口的真实损失，需要经授权的真实试点来验证。

## 已知局限

- 合成样例的日期（2026-12-22 起）、窗口时长和「错过会失去什么」是为覆盖分支构造的示例，不是对真实客户排期的预测；
  预计等待损失只是两个时间戳相减，不含机会成本金额（金额始终 `unknown`）。
- `understanding_gap` 的复述测试、`delivery_blocker` 的复现命令都没有对真实用户或真实环境执行，只在测试夹具上验证
  （`counter-builder` 声明的阻碍「`try.sh` 失败」是样例设定，在 main 上 `try.sh` 实际通过）；
  上游改动的核对只保证「声明的 commit 存在且是 `HEAD` 祖先，符号在 `HEAD` 与声明的 commit 里都存在」（浅克隆里经
  `git fetch <sha>` / `--unshallow` 取回历史），不证明该改动真的解决了客户问题。
- `enqueue` 写的是本地 JSONL 队列：形状与 `harness::evolve::queue::Entry` 相同（`rust/tests/sell08.rs` 能反序列化），但它**没有进入
  真实队列**。`harness evolve queue` 没有导入路径，不会产出也不会接受这条条目；`harness evolve queue --manual` 与
  `harness evolve reject` 自 RSI-009 起拒绝真实队列里没有的 id（`--manual Q-aefc97d3=5` 退出 1：`no hypothesis Q-aefc97d3 in the queue`）。
  （2026-12-24 更正：此前这里写的是「RSI 可把它并入 `evolve queue --json` 视图或用 `--manual` 打分」，在 main 上不成立。）
- `timing.json` 的 6 个案例是 `external:` 离线案例（#86 的既有约定），不进入真实队列排序；真实队列条目上的 timing 决策
  仍需 #88 的暂缓时钟与真实候选数据。
- 新增了 `rust/tests/sell08.rs`（仅测试），无产品代码、命令行或依赖变化；`make verify` 的时长增加约 4 秒。
