# RSI-015 · 在预留 Token 前执行排期，让暂缓项让出位置（issue #90）

**结论：排期真的改变了下一笔投入。** 在 RSI-005 的三轮研究循环里加了一个可关闭的时机策略
（[`loop.py`](../rsi-005/loop.py) 的 `--timing-policy off|on`，默认 `off`）：策略为 `on` 时，在
`candidate` 步骤构建候选、`economics reserve` 预留余额或发起任何付费调用**之前**，先读取真实的
`harness evolve queue --timing FILE --json` 决定（#86）、显式的候选到队列/时机案例映射、#88 暂缓时钟的
触发状态、授权、余额、人工暂停和父轮建议。首位候选暂缓时，选择下一个符合条件且有映射方案的候选，
并保留探索位置（`exploration` 槽位）；全都暂缓时正常结束本次调度，报告下一次复查时间、触发信号和
负责人——**等待不占 worker、不预留余额、不消耗实验机会**。缺映射或关键证据一律报告原因并拒绝，
绝不默认放行。策略为 `off` 时原 #22 路径逐字节不变（现有 14 个循环测试与冻结结果不变）。

三次调度（隔离数据，真实 `evolve queue --timing` 与真实账本）：

| 调度 | 时间（固定时钟） | 时机决定 | 结果 | 真实账本（committed tokens） |
|---|---|---|---|---|
| 1 | `2026-12-22T10:00:00Z` | A（排名第 1）= `wait`，B（探索位）= `now` | **A 暂缓；B 开始**：只有 B 的 candidate 预留并结算 | 0 → 14,000 |
| 2 | `2026-12-22T10:05:00Z` | 同钟、无新证据 | **不重复做 B，也不为 A 预留**：B `already_started`，A 仍 `wait`；正常结束并报告下次复查 `2026-12-23T09:00:00Z`、信号与负责人 `rsi-owner` | 14,000 → 14,000（无新调用） |
| 3 | `2026-12-23T08:05:00Z` | A 收到相关证据且 #88 重评 `trigger_met`，时机决定变为 `now` | **A 恰启动一次**（`via=re_review`） | 14,000 → 28,000 |
| 4 | `2026-12-23T08:05:00Z` | 重复触发 | 谁也不启动（A、B 均 `already_started`） | 28,000 → 28,000 |

所有数据均为合成样本；不接常驻服务、不调用模型、不花钱、不触碰真实 `~/.harness`。

## 交付物

| 文件 | 内容 |
|---|---|
| [`policy.py`](policy.py) | 策略核心：映射校验（`harness.rsi015.policy/v1`）、真实 `evolve queue --timing` 输出解析、#88 暂缓时钟与事件（复用 [`experiments/rsi-014/clock.py`](../rsi-014/clock.py) 与 `engine.py`）、预算/授权/暂停/父轮检查、候选选择；CLI `check-mapping` / `select` |
| [`schema.json`](schema.json) | 版本化 JSON Schema（`$id: harness.rsi015.policy/v1`）：显式候选映射（`candidate_id` ↔ `queue_id` / `timing_case_id`、`authorization`、`pilot`、`plan`、可选 `deferral` 模板） |
| [`demo.py`](demo.py) | 三次调度（+ 重复触发）的离线演示：真实二进制 `evolve queue --timing` + 真实 `economics round/reserve/settle/reconcile`，输出逐轮决定、被跳过的候选、实际预留与结算、有效交付、人工分钟与下一步 |
| [`samples/`](samples/) | 隔离样本：队列日志夹具（两个真实队列条目 `Q-edb47abb`（排名）与 `Q-f03f9710`（探索位））、[`mapping.json`](samples/mapping.json)、[`timing.json`](samples/timing.json)、[`timing-s3.json`](samples/timing-s3.json)、[`events.json`](samples/events.json)、[`protocol.json`](samples/protocol.json) |
| [`case.py`](case.py) | 把 `cases/` 下的**真实待决案例**送进策略（`--all` 跑全部）：真实 `evolve queue --timing`、真实账本、真实 `policy.select`，外加对冻结结果的离线算术；不预留、不花钱 |
| [`cases/rsi-005-three-rounds/`](cases/rsi-005-three-rounds/README.md) | **真实案例（非合成）**：#14 为 #90 点名的那笔钱——**issue #22 / RSI-005** 三轮循环下一次运行的排期决定、证据与证伪条件 |
| [`cases/rsi-002-round-2/`](cases/rsi-002-round-2/README.md) | **真实案例（非合成）**：**issue #20 / RSI-002** 第 2 轮对跑的同样一套（简报曾把它误称为 #22，见该 README 开头） |
| [`results/`](results/) | 运行产物：[`summary.json`](results/summary.json) 与逐次调度的状态/决策/账本对账快照（`results/state/`） |
| [`tests/test_rsi015.py`](tests/test_rsi015.py) | 48 个自动测试（纯策略 23、循环集成 18、真实二进制 1、真实案例 6） |
| [`replay.sh`](replay.sh) | 一条命令重跑演示、全部测试与结果断言，末行可断言 `rsi015-replay-ok tests=48/48 schedulings=4 cases=2 all_ok=true`；设 `RSI015_OUT=<目录>` 时把产物写到该目录并与 `results/` 逐字节比对（`make verify` 用这种方式，不改写被跟踪文件） |
| [`rust/tests/rsi_015.rs`](../../rust/tests/rsi_015.rs) | 接入 `make verify`：运行上面的测试与回放，并向 Python 传入 `CARGO_BIN_EXE_harness` |

`experiments/rsi-005/loop.py` 的改动只新增了开关与策略分支：`--timing-policy off|on`（默认 `off`，
也可写在轮次定义的 `timing_policy`）、`--timing`（#86 时机文件）、`--timing-map`、`--now`（固定时钟）、
`--events`（#88 时钟事件）、`--deferral-state`、`--started`。未改 Rust 产品代码与 CLI 语法
（`rust/command-line.txt` 不变），因此不加 CHANGELOG 条目；未改写任何历史冻结结果
（`experiments/rsi-005/results/`、`experiments/rsi-016/results/`）。

## 策略在什么时候检查什么

检查顺序（全部发生在 `candidate` 步骤构建候选、`economics reserve` 预留和付费调用**之前**）：

1. **人工暂停**：状态目录的 `PAUSE` 文件或 answered ask 说 pause → `human_pause`，正常结束本次调度
   （exit 2），不构建候选、不预留。
2. **真实队列与 #86 决定**：调用 `harness evolve queue --json` 取当前队列（ranked / exploration /
   reopened），再调用 `harness evolve queue --timing FILE --json` 取每个条目在 `as_of` 的真实决定
   （`now | pilot | wait | stop | owner_review`）。没有 `--timing` 文件或文件缺失：记录原因，不默认放行。
3. **显式映射**：每个候选必须由映射文件给出 `candidate_id` ↔ `queue_id`（真实 `Q-…` 或 `external:*`）
   ↔ `plan`（patch、hypothesis、reserve_tokens）。队列里出现但未映射的条目报 `missing_mapping`；映射里
   指定但不在活跃队列里的真实 id 报 `missing_key_evidence`；映射文件缺失或校验不通过时全部报
   `missing_mapping` / 细节缺口。`timing_case_id` 必须就是该候选自己的 `queue_id`（只有独立的
   `external:*` 案例可以不同，且不得是另一个被映射候选的 `queue_id`）：借用别人的 #86 决定在
   `validate_mapping` 里是缺口，策略本身也以 `borrowed_timing_case` 拒绝，绝不选中。
4. **关键证据**：#86 决定里缺少该 `timing_case_id` → `missing_timing_case`；`--timing` 文件里没有
   显式声明该案例时同样是 `missing_timing_case`——`evolve queue --timing` 会为无人裁定的队列条目
   合成一个默认决定（`rust/src/evolve/timing.rs` 的 `Case::default()`，表现为 `owner_review` /
   “no demonstrated advantage”），合成的默认值不是证据，不得当成 `owner_review` 结论或放行；`pilot` 缺
   `question/max_tokens/max_cost_micro/stop_if` → `pilot_invalid`；#88 暂缓记录校验不通过（缺负责人、
   触发条件、等待上限、退路或执行人等）→ `deferral_refused`（逐条列出缺口）。这些都不是放行。
5. **#88 暂缓时钟状态**：用持久化在 `<state-dir>/deferrals.json` 的 RSI-014 引擎状态和 `clock.status_at`：
   到计划复查点自动记一次“只看变化”的复查（没变化就不重跑，`rerun_experiment=false`，排下一次复查）；
   收到相关变化 / 触发达成（`trigger_met`）/ 最晚开工点 / 等待上限 / 复查额度耗尽 / 到期退路都在这里
   判定。到期（`expired_overdue`）时不自动开工，报 `expired_requires_owner` 并给出退路执行人；
   到期后不再报“下次复查时间”（`next_review.at = null`），改报 `expired_at` / `overdue_by_seconds`
   与退路执行人（原先那个已过去的复查时间只留在 `stale_review_at` 里备查）——任何上报的复查时间
   都不会早于 `now`。
6. **授权**：映射或时机决定里的 `authorization` 为 `required` / `unknown` → 拒绝（`authorization_required`
   / `authorization_unknown`），never default to allow。两处取更严的一方：映射写 `granted` 不能放行时机决定仍要求授权的候选。
7. **余额与绝对上限**：账本读不出来（`harness economics reconcile` 失败，`{"error": ...}`）时报
   `missing_key_evidence` 并点名该失败，不记作预算/仅回放状态（`checks.budget.reconcile_error` 保留原文）；
   能读出来时看 `economics reconcile` 给出的 rsi 份额上限与已承诺额；没有同时设定绝对 Token 上限
   和绝对费用上限（`capped=false` 或任一为 null）→ **只允许离线回放**（`offline_only`），绝不派发付费任务。
   余额不够本次 `reserve_tokens`（含按内置价目表估算的费用）→ `budget_insufficient`。
8. **`pilot`（先试）**：只允许执行登记的小实验，受 `max_tokens` / `max_cost_micro` 双上限约束；每一步
   预留前检查剩余额度，超出即不预留并停在 `cap_would_be_exceeded`。比较给出 `candidate-better` /
   `candidate-worse` / `no-difference` 才算拿到答案（`question_answered`，答案记在 `pilot_stop.answer`）；
   `reverify`（噪声内）或没有运行记录不算。没有答案时，可在 `pilot.max_attempts`（默认 1，即不重试）和同一上限内
   再比较一次，每次用自己的 call id 预留与结算；次数用完停在 `attempts_exhausted`，不沿用任何下一条假设。
   用量含缓存 Token，与账本一致；用量未知时按整笔预留计入上限。停止后关闭该轮任务。
9. **父轮建议**：父轮状态里的 `next_hypothesis` 与本轮 `hypothesis` 不一致 → 在决定与选择结果里记
   `parent_hypothesis_mismatch` 警告（报告，不静默放行）。符合条件的候选里若有一个的 `plan.hypothesis`
   就是父轮建议，优先选它，不再警告；建议本身不会让不符合条件的候选变得可选。
10. **已启动候选**：`<state-dir>/started.json` 记录已经启动（已预留/已进入 compare）的候选；再次调度
    报 `already_started`，不重复做，不二次预留。

### 本轮结束的几种结果（彼此区分）

| `status`（`scheduled_*`） | 含义 | 预留/派发 | 下一步 |
|---|---|---|---|
| `scheduled_deferred_this_round` | 所有可映射候选本轮暂缓（或已启动+暂缓），无人可开工 | 无 | 报告 `next_review.at`、`signal`、`owner`、`fallback`、`fallback_executor` |
| `scheduled_no_candidate` | 真实队列没有任何活跃候选（且映射里无 `external:*` 独立项） | 无 | 不派发；等待新信号 |
| `scheduled_no_eligible_candidate` | 有候选但全部已启动 / 被拒绝等，无可选者 | 无 | 报告各候选原因 |
| `scheduled_budget_insufficient` | 候选符合条件但剩余绝对额度不够本次预留 | 无（不发起 reserve） | 提高额度或另起一轮 |
| `scheduled_human_pause` | 人工暂停（PAUSE 文件或 answered ask） | 无 | 人工解除后重新触发 |
| `scheduled_authorization_required` | 授权为 `required` / `unknown` | 无 | 向负责人取授权 |
| `scheduled_missing_mapping` / `scheduled_missing_evidence` | 缺映射、缺时机决定、缺关键证据或暂缓记录被拒 | 无 | 补齐映射/证据 |
| `scheduled_offline_only` | 未设绝对 Token 与费用上限 | 无（仅离线回放） | 设定绝对上限后重跑 |
| `scheduled_expired_requires_owner` | 暂缓项到期，交给退路执行人 | 无 | 由有权限的人执行退路 / 停止 / 重订 |
| `pilot_stopped` | 先试到达登记停止步骤或上限/答案 | 仅登记步骤的真实预留与结算 | 按答案决定是否进入原流程 |
| `awaiting_owner` / `stopped_*` | 策略选中并走完原流程（或原流程停机） | 真实账本 | 采用、合并、授权仍由原流程（`rsi adopt` owner ask）控制 |

一次“调度正常结束”不是终态：它把 `resume_from` 留在 `select`，下一次触发会在当前时钟重新评估；
停止文件 / answered ask 的暂停记录在 `pausings` 之外的 `scheduling`、`schedulings` 里，不阻断任务
（`task block` 只在原流程的停机里发生）。

### 选择语义：首位暂缓 → 下一个符合条件且有方案的候选

- 候选顺序 = 真实队列的 `ranked` → `exploration` → `reopened`，然后是映射里独立的 `external:*` 项。
- 逐个评估；跳过项记录 `candidate_id`、`queue_id`、`slot`、`decision`、`reason`、`detail`，暂缓项还带
  `deferral`（状态、下次复查、最晚开工点、等待上限、复查次数、负责人、触发条件、退路与执行人）和
  `next_review`。
- 第一个 `eligibility=eligible` 的候选被选中并以它的 `plan` 替换本轮候选；`exploration` 槽位保留
  （选择结果里 `slot` 为 `exploration`，`exploration_slot_preserved=true`）。
- 如果暂缓项在后续调度里仍被 `evolve queue --timing` 判为 `wait`，但 #88 状态已 `trigger_met`
  （相关证据到达且重评通过），或已 `expired_fallback`（退路执行），则它可被选中：`via=re_review`
  或 `via=fallback`。

## 三次调度（隔离数据）与逐轮报告

运行：`sh experiments/rsi-015/replay.sh`（或 `python3 experiments/rsi-015/demo.py`）。

样本是一份隔离的 journal 夹具：同一任务上两个反复出现的墙折叠成两个真实队列条目——
`Q-edb47abb`（`claims:alpha`，3 次、2 个 session，进入 ranked）与 `Q-f03f9710`（`claims:gamma`，2 次、
1 个 session，进入 `exploration`）。队列设为 `--slots 2 --explore 50`（1 个排名位 + 1 个探索位）。

| 轮次 | 决定 | 被跳过的候选 | 实际预留与结算（真实账本） | 有效交付 | 人工分钟 | 下一步 |
|---|---|---|---|---|---|---|
| 调度 1 `s1` | `selected`：B（探索位）`now` | A：`wait`（附下次复查 `2026-12-23T09:00:00Z`、信号、负责人 `rsi-owner`） | B：`s1:candidate` 预留 15,000 → 结算 14,000 tokens / 66,000 micro-USD；A 无任何预留 | 0（未做复验） | 0（自动化，未计人工） | B 进入原流程 |
| 调度 2 `s2` | `deferred_this_round`，正常结束 | A：`wait`；B：`already_started` | 无新预留/结算（committed tokens 14,000 不变，held 0） | 0 | 0 | 下次复查 `2026-12-23T09:00:00Z`，信号 “upstream release notes show the cached schema index”，负责人 `rsi-owner`，退路 “start immediately with the current reader”，执行人 `tech-lead` |
| 调度 3 `s3` | `selected`：A `via=re_review` | B：`already_started` | A：`s3:candidate` 预留 15,000 → 结算 14,000 tokens / 66,000 micro-USD | 0（未做复验） | 0 | A 恰好启动一次 |
| 调度 4 `s4` | `no_eligible_candidate` | A、B 均 `already_started` | 无新预留/结算（28,000 不变） | 0 | 0 | 无 |

**有效交付据实为 0**：本调度演示没有运行 `rsi reverify`、`rsi pr`、`rsi adopt`，所以账本里没有有效
交付；账本对账靠 `harness economics reconcile --round econ-rsi015-demo --json` 的真实输出（每次调度前后
各一份，存在 `results/state/s*.reconcile.json`）。**模拟用量与实测分开**：`simulated_usage` 记录的是
候选提案的 fixture 声明用量（12,000 input + 2,000 output，无模型调用）；`measured_usage` 来自真实
`economics settle` 结算（tokens、cost_micro、cost_kind=estimate）。两者在 `results/summary.json` 的
每次调度记录中分列，不混算。

## 测试覆盖（`tests/test_rsi015.py`，52 个）

纯策略（`policy.py`，真实二进制输出的形状）：

- 首位暂缓 → 选下一个符合条件且有方案的候选，记录跳过原因与下次复查，保留探索位；
- 全部暂缓 → 正常结束并报告下次复查时间、信号、负责人；无任务、无预留；
- 缺映射 / 缺时机决定 / 缺关键证据 / 映射校验缺口 → 拒绝，绝不默认放行；
- 四种结果区分：本轮暂缓 vs 没有候选 vs 预算不足 vs 人工暂停；
- 授权 `required` / `unknown` 不派发；没有绝对 Token 与费用上限 → 仅离线回放；
- 父轮建议不匹配被报告；已启动候选不再被选；
- #88 触发状态：复查到期无变化不重跑并排下次复查；相关证据 + 复查通过 → `trigger_met` 释放候选；
  最晚开工点 / 等待上限 / 复查额度耗尽 → `expired_overdue` 交退路执行人（不自动开工）；
- 重复事件幂等；`now` 之后的事件不生效；
- `pilot` 需要登记的 `max_tokens`/`max_cost_micro`/`stop_if`，预留超过上限被拒。

循环集成（真实 `loop.py` 对 `tests/stub_harness.py`，秒级）：

- **策略 OFF 复现原 #22 路径**：状态里没有 `timing_policy`/`timing_decision`/`selected_candidate`/
  `scheduling` 字段，只有 candidate + compare 两个真实调用，从不调用 `--timing`，不写 `deferrals.json`
  与 `started.json`；
- 策略 ON 可由轮次定义或 `--timing-policy on` 打开；
- 首位暂缓 → 选探索位的 B 开始，A 无任何预留/构建/结算，状态里留有 A 的合法 #88 暂缓记录；
- 全部暂缓 → `scheduled_deferred_this_round`，无 candidate 步骤、无 reserve、无实验槽位消耗（任务仍
  active），输出里带下次复查时间/负责人/信号；
- 没有候选、预算不足、人工暂停在循环里各自不同状态；缺映射 / 缺证据在 reserve 前拒绝；
- 授权 `required` 结束调度且无派发；无绝对上限（`--uncapped`）走 `scheduled_offline_only` 且账本无调用；
- 父轮 `next_hypothesis` 不一致被报告但不阻断；
- **崩溃恢复**：`--crash-after-reserve` 与 `--crash-after submission` 恢复后不二次预留/结算；
- **重复触发**：完成后重复触发为 `duplicate_noop`，账本不变；
- **`pilot`**：只跑登记步骤（compare）并在拿到答案时停；token 上限不够下一步预留时不发起 reserve；
- **三次调度演示**（隔离数据）：调度 1 A 暂缓、B 开始；调度 2 无新证据，不重复做 B 也不为 A 预留，
  报告下次复查；调度 3 A 得到相关证据并通过重评，只启动一次；调度 4 重复触发谁都不启动。

真实二进制（`RealBinaryTest`，scratch `HARNESS_HOME`）：

- 种子 journal 折叠出的真实 `harness evolve queue --json` 条目进入 ranked 与 exploration；用真实的
  `harness evolve queue --timing FILE --json` 输出驱动策略：排名第一的条目判 `wait` 被暂缓，探索位条目
  判 `now` 被选中；`--timing` 读取是只读的（前后文件快照一致）。

## 复现命令

从仓库根目录运行（离线、只用标准库 Python；需要 `target/debug/harness` 或 `HARNESS_BIN`，未构建时
`replay.sh` 会在可用时用 `cargo build --locked --offline` 补建）：

```sh
sh experiments/rsi-015/replay.sh
python3 experiments/rsi-015/tests/test_rsi015.py
python3 experiments/rsi-015/policy.py check-mapping --mapping experiments/rsi-015/samples/mapping.json
python3 experiments/rsi-015/demo.py --out experiments/rsi-015/results --samples experiments/rsi-015/samples
```

在 `make verify` 中运行：`cargo test --test rsi_015`（`rust/tests/rsi_015.rs` 调用上面的 Python 测试与回放）。

## 对应 issue #90 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 真实队列输出 + 显式候选映射；在进入候选构建、预留和付费调用之前检查 #86 决定、#88 触发状态、授权、余额、人工暂停、父轮建议 | `policy.select` / `loop.py:step_select_policy` / `timing_policy_eval` | `test_policy_on_is_switchable_by_round_definition_or_flag`、`test_deferred_first_candidate_skipped_next_starts_and_nothing_reserved_for_it`、`test_authorization_required_and_unknown_never_dispatch`、`test_parent_suggestion_mismatch_is_reported`、`test_real_evolve_queue_timing_is_read_only_and_matches_policy_selection` |
| 缺映射或关键证据时报告原因，不默认放行 | `missing_mapping` / `missing_timing_case`（含二进制合成的默认决定）/ `missing_key_evidence`（含账本读不出来）/ `borrowed_timing_case` / `deferral_refused` / `pilot_invalid` | `test_missing_mapping_and_key_evidence_are_refused_never_allowed`、`test_missing_mapping_or_evidence_refused_before_any_reserve`、`test_timing_error_is_reported_and_never_defaults_to_allow`、`test_a_default_decision_synthesized_by_the_binary_is_not_evidence`、`test_a_mapping_cannot_borrow_another_candidates_timing_decision`、`test_an_unreadable_ledger_is_missing_key_evidence_not_replay_only` |
| 首位暂缓时选下一个符合条件且有方案的候选，保留探索位置 | `policy.select` 按 ranked → exploration → reopened 评估并记录 `slot` / `exploration_slot_preserved` | `test_first_deferred_next_eligible_selected_with_reason_and_exploration_kept`、`test_deferred_first_candidate_skipped_next_starts_and_nothing_reserved_for_it` |
| 全都暂缓正常结束并报告下次复查时间、信号、负责人；等待不占 worker、不预留余额、不消耗实验机会 | `ScheduleEnd` → `finalize_schedule_end`；无 reserve、无 started 记录、任务不 block | `test_all_deferred_ends_scheduling_with_next_review_signal_owner`、`test_all_deferred_ends_scheduling_normally_without_reserve_or_task_work` |
| 区分本轮暂缓、没有候选、预算不足、人工暂停 | `scheduled_deferred_this_round` / `scheduled_no_candidate` / `scheduled_budget_insufficient` / `scheduled_human_pause` | `test_four_outcomes_are_distinguished`、`test_no_candidate_and_budget_and_pause_are_distinct_in_the_loop` |
| “先试”只执行登记的小实验，达上限或拿到答案即停；复查、失败、重试据实结算 | `pilot` 分支：`_pilot_may_reserve` / `_record_pilot_step`；真实 `economics reserve/settle` | `test_pilot_decision_requires_a_registered_cap_and_respects_caps`、`test_pilot_runs_only_registered_step_and_stops_at_question_or_cap`、`test_pilot_token_cap_stops_before_a_step_would_exceed_it` |
| 没有绝对 Token 与费用上限时只离线回放，不派发付费任务 | `caps_absent` / `offline_only`；`--uncapped` round 仅回放 | `test_no_absolute_caps_allows_offline_only_never_paid_dispatch`、`test_no_absolute_caps_offline_only_never_dispatches_paid_task` |
| 三次调度隔离演示：A 暂缓 B 开始；无新证据不重做 B 也不为 A 预留；A 得到证据并通过重评只启动一次 | `demo.py`、`samples/`、`results/summary.json` | `test_three_scheduling_demo_a_deferred_b_starts_then_no_redo_then_a_once`、`replay.sh` |
| 重复触发、崩溃恢复、超预算、人工暂停、全部暂缓到期测试 | 见上；到期走 `expired_overdue` 交退路执行人 | `test_duplicate_write_trigger_does_not_add_events_or_double_count`、`test_crash_after_reserve_resumes_without_double_reserve_or_settle`、`test_interrupted_candidate_submission_resumes_without_new_reserve`、`test_expiry_hands_off_to_fallback_executor_not_auto_start`、`test_review_allowance_exhausted_expires`、`test_an_expired_deferral_reports_the_handoff_not_a_stale_review_time` |
| 报告逐轮决定、被跳过的候选、实际预留与结算、有效交付、人工分钟、下一步；模拟用量与实测分开 | `results/summary.json` 每次调度的字段 | `replay.sh` 的逐条断言 + `test_three_scheduling_demo_...` |
| 能关闭新策略复跑原 #22 路径；采用、合并和授权仍由原流程控制；不改写历史冻结结果 | `--timing-policy off` 默认；策略只选择候选，后续 `rsi compare/reverify/decide/next` 不变（`rsi adopt` 仅 owner ask） | `test_policy_off_reproduces_original_path_unchanged`；`experiments/rsi-005/tests/test_loop.py` 14/14 仍通过 |

## 真实与模拟

| 部分 | 性质 |
|---|---|
| `harness evolve queue`（可选 `--timing FILE`、`--json`） | **真实二进制**（scratch `HARNESS_HOME`，固定 `HARNESS_NOW`）；`--timing` 只读，不改队列 |
| `harness economics round`、`harness economics reserve`、`harness economics settle`、`harness economics reconcile` | **真实二进制**与真实账本文件；预留、结算、对账、去重都是产品行为 |
| RSI-014 暂缓时钟/状态机、策略选择 | **确定性规则**（`experiments/rsi-014/clock.py`、`engine.py`、`experiments/rsi-015/policy.py`），显式时钟 `--now` |
| 候选提案 14,000 token 用量 | **模拟**：fixture 在映射 `plan.proposal_usage` 中声明（12,000 input + 2,000 output），没有模型调用；记账走真实 `economics reserve/settle` |
| 调度演示中的队列条目、时机案例、等待成本、负责人 | **合成样本**（`samples/`），不是实测 |
| 循环集成测试 | `loop.py` 对 `tests/stub_harness.py`（确定性替身），秒级可复现；`RealBinaryTest` 与 `demo.py` 走真实二进制 |
| 崩溃恢复、重复触发 | **模拟**：`--crash-after-reserve` / `--crash-after submission` 在步骤边界退出（exit 75）后恢复，状态与账本是真实的 |

## 未解决项与下一条假设

- **未改产品 CLI**：排期开关只在 `experiments/rsi-005/loop.py` 与 `experiments/rsi-015/policy.py` 里；
  若要把规则做成产品能力，可把 `policy.py` 的选择规则移到 `harness evolve` 的只读/受控子命令，
  语义与测试可直接复用。
- **`pilot` 只覆盖本循环的 candidate/compare 两个真实账本调用**：未做模型调用的真实 pilot；它的
  “拿到答案即停”以登记的 `pilot_stop_after_step`（默认 `compare`）为准。
- **调度演示未接复验与采用**：有效交付为 0 是据实记录；把调度 3 的 A 接上 `rsi compare`、
  `rsi reverify`、`rsi pr`/`rsi adopt` 需要真实 scope 候选，留给下游（#92 的冻结协议已把选择策略与
  计量分开）。
- **下一条假设**：在真实候选批上用同一份映射与时钟对比“原策略”与“允许暂缓”（#92 协议），检验
  人工分钟或总费用至少一项改善 ≥ 10% 且按期合格交付不下降；未达门槛就保留原 #22 路径。

## 2026-12-24 复核与修补（main `ec499cd`，harness 0.2.8）

路线图 #14 的独立复核在本实验上找到四处缺口，已按上面的规则修补并补了测试（测试数 38 → 42）：

1. 映射可以借用别的候选的 #86 决定（`timing_case_id` 未校验）→ `validate_mapping` 报缺口 +
   `borrowed_timing_case` 拒绝。
2. 二进制为无人裁定的队列条目合成的默认决定被当作显式 #86 案例 → 按 `--timing` 文件声明的案例 id
   判断，合成的报 `missing_timing_case`。
3. 到期的暂缓仍上报已经过去的复查时间 → 改报退路交接（`next_review.at = null` + `expired_at` /
   `overdue_by_seconds`）。
4. 账本读不出来（`reconcile={"error": ...}`）被归为 `offline_only`“没有绝对上限” → 改报
   `missing_key_evidence` 并点名该失败。

**结果文件按原命令重新生成**（`python3 experiments/rsi-015/demo.py --out experiments/rsi-015/results`，
见“复现命令”）：唯一变化是每次调度的决策记录新增两个上报字段
（`checks.budget.reconcile_error`、`checks.timing_cases_declared`），出现在
`results/state/s1..s4.json`；`results/summary.json` 与全部实测数字（14,000 / 28,000 token、
66,000 micro-USD、`effective_deliveries=0`、下次复查 `2026-12-23T09:00:00Z`）都没有变化。
`replay.sh` 现在也可以把产物写进临时目录并与被跟踪的 `results/` 比对，`make verify` 因此不再改写它们。

## 2026-12-25 · 两个真实待决案例：在预留预算之前各执行一次排期

第 1 轮修的是策略“谎报自己证据”的四处毛病；它一直没做过的事，是**裁一个真实的待决案例**。
本次裁了两个，都在预留预算之前，都由真实二进制给出 #86 决定、真实账本给出余额状态。

> **编号更正。** 交给本次工作的简报把 RSI-002 这个实验称作“#22”。**#22 是 RSI-005**
> 《连续跑三轮研究》，**#20 才是 RSI-002**《同一任务对跑两版 harness》。#14 给 #90 的勾选项
> （“在 #22 的三轮实验预留预算前执行排期”）点名的是 **#22**，所以本次**补做了 #22 的那个案例**，
> 并把先做的那个按它真正的编号 **#20** 存档（分析与数字未改）。两份 README 都写明了这件事，
> 免得下一个读者照着简报再错一次。

| 案例 | 实验 | #86 决定 | 策略结果 | 先试（0 成本）的答案 |
|---|---|---|---|---|
| [`cases/rsi-005-three-rounds/`](cases/rsi-005-three-rounds/README.md) | **#22 / RSI-005** 三轮循环的下一次运行 | **`pilot`**（先试） | `authorization_required`，预留 0 | **这条假设是两半**：真实提案调用三轮 **0.1980 USD**（sonnet）、不改计划即可买；比较器换真实工程师 **1.52–18.70 USD**，且先被计划自己的上限卡死（`budget_usd: 0.05` 比最便宜一次实测真实运行还低 2.5 倍，`timeout_s: 60` 会砍断 6 次里的 5 次）。**先买便宜那半，贵那半抬上限后再报预算。** |
| [`cases/rsi-002-round-2/`](cases/rsi-002-round-2/README.md) | **#20 / RSI-002** 第 2 轮对跑 | **`pilot`**（先试） | `authorization_required`，预留 0 | 分句 a（更高预算下出现 `timed_out`）**可达但参数给低了**（活到 600 s 需 2.3802 USD，2.50 只留 5%）；分句 b（多跑几次推出噪声带）**加次数做不到，应当停掉**（带宽是 A/A 样本极差，需从 1.2578 降到 0.5540 USD 以下）；同参数实际 **8.84–14.73 USD**，高于 7.5–12.5 的报价。 |

**两个案例卡在同一处，所以不是偶然：**

- **策略缺口**：定案的那次检查成本为 0，而 `pilot` 必须登记正数 `max_tokens`、`plan.reserve_tokens >= 1`，
  于是 0 成本离线检查在**有额度的轮上也被判 `pilot_invalid`**（对真实账本输出直接调用 `budget_check`
  量出，见两份 `decision.json` 的 `policy_limits`）。表里最便宜的那个改变排期的动作，策略做不了，
  只能上报。最窄的修法是加一类“不预留的离线检查”，但那会改变“登记上限”的含义，应当单独立项。
  **（已立项并已补：见文末 2026-12-25 补记“0 成本检查现在有合法形状”；那条补记也更正了这里并列的
  两条要求里，实际只有 `pilot.max_tokens >= 1` 拦住过这两个案例。）**
- **缺证据，但缺得诚实**：两个案例都没有交付日、都没有已排期的上游变化，于是 #86 余额都是
  `Uncertain`：策略判得了“下一步是先试”，判不了“值不值”，**“等”这一格也按 #14 的依据判不出来**
  （没有被减数就没有最晚开工点）。**一次零成本的补齐**：负责人给出（或明确否认）这两笔运行的交付日。

  > **2026-12-25 补记（负责人已回答）**：交付日 = **今天（2026-12-25）**。最晚开工点因此可算了，
  > **但余额仍是 `Uncertain`**，详见下一节——交付日给了 `delay`，没给 `save`。

**都不是 `insufficient_evidence`**：两次先试都给出了答案。

一条命令复跑：

```sh
python3 experiments/rsi-015/case.py --all
sh experiments/rsi-015/replay.sh   # 演示 + 全部测试 + 两个案例，末行 cases=2
```

## 2026-12-25 补记 · 负责人给了交付日，两个决定按 #14 的减法重算

上一节把“没有交付日”记为唯一的零成本补齐项。负责人回答了：**两笔钱的交付日都是今天
（2026-12-25）**（由启动本次工作的会话转述；**本地无法独立核实，所以两份案例记录都点名了来源**）。
两个决定按 #14 的规矩重算了一遍——不是推演“如果有交付日会怎样”，而是把日期写进
`protocol.json` 的 `commitment`，由 `case.py` 做减法，再把同一个案例原样拿去问真实二进制。

| 案例 | 实施 | 独立复验 | 回退 | **最晚开工点** | 现在过期了吗 |
|---|---|---|---|---|---|
| **#20 / RSI-002 第 2 轮** | 52.28 min（**实测**墙钟 178.8 + 66.7 s + 退化臂 600 s，×3 轮，加实测 10 min 暖构建） | 52.28 min（**假设**：本仓没有“独立重跑 `rsi compare`”的实测时长） | 5.00 min（**假设**） | **`2026-12-25T22:10:26Z`**（工作日 17:00Z 读法：`15:10:27Z`） | **没有**，真实时钟下余约 13.6 h / 6.6 h |
| **#22 / RSI-005 三轮** | 54.97 min（**实测** `run_demo.sh` 475.7 − 71.9 s，加 12 × 实测 241.2 s） | 4.01 min（**实测** `rsi reverify` 75.5/72.0/83.1/90.5 s，均值 ×3） | 5.00 min（**假设**） | **`2026-12-25T22:55:59Z`**（工作日读法：`15:56:00Z`） | **没有**，真实时钟下余约 14.3 h / 7.3 h |

**三条用真实二进制量出来的结论（不是读代码推的）：**

1. **交付日没有让“等”变得可判。** 把案例原样拿掉 `pilot`、补上完整的 `wait`（负责人、触发条件、
   复查时间、退路）——“等”能有的最有利形状——真实二进制答 **`owner_review`**
   （`unknown costs or conflicting units`），**不是 `wait`**。`rust/src/evolve/timing.rs` 的 `wait`
   分支只在 `Balance::Wait` 下走，而 `balance()` 只要 `save`/`delay`/`review` 有一个 unknown 就返回
   `Uncertain`。交付日补的是 `delay`，**`save` 仍然 unknown**——没有任何已排期的上游变化会让这次
   测量更便宜。所以缺的从来不止交付日，上一节那句“一次零成本补齐”说少了。
2. **那个减法没有已经过期。** 两种读法下最晚开工点都还在今天前方。
3. **决定没变，但被定了日期。** 两个案例今天仍是**先试**；把同一个案例拿到各自的最晚开工点去问，
   真实二进制答 **`now`（现在做）**，理由 **`latest start reached`**，下一步交给退路执行人。
   也就是说：**#14 表里那条“最晚开工点到了就现在做”的规则，是产品自己执行的，不是本记录的主张。**

**对买什么的影响**：#22 便宜那半（0.1980 USD、不改计划）放得进今天；**贵那半不因交付日而解锁**，
挡它的是 `plan-template.json` 的 `budget_usd: 0.05` 与 `timeout_s: 60`，那是计划问题不是钱的问题。
#20 的分句 b 与交付日无关，**仍然是死的**（噪声带是观测极差）；只剩分句 a（`--only degraded`，约
5.49 USD）值得买。

**新的证伪条件**：如果这三项时长中任何一项的实测值把总和推过案例时钟下的余量（#20 为 1,330 min、
#22 为 1,376 min），最晚开工点就已在身后，按表应立刻变成**现在做**或**停止**，而不是继续先试；
三项里 **回退时长是两个案例共有的唯一纯假设值**，也是最先该测的一项（#20 另有一项假设的独立复验
时长，占其总额的 52%，是它最不牢的部分）。`case.py` 会在时机文件的 `latest_start` 与这个减法不一致
时直接拒绝运行，所以两者不会悄悄走散。

**没有改写任何冻结结果**：两个案例读到的每个冻结产物（`experiments/rsi-002/results/report.json`、
`experiments/rsi-005/rounds.json`、`experiments/rsi-005/compare/plan-template.json`）都在运行前后比对
sha256；`experiments/rsi-015/results/state/s1..s4.json` 与 `summary.json` 一字未动；案例产物写在新目录
`results/cases/`。`experiments/rsi-002/README.md` 与 `experiments/rsi-005/README.md` 只在末尾各追加了
一节带日期的复核，原结论与原 `plan_sha256 c320a2b195077cce` 都留在原处。

## 2026-12-25 补记 · 0 成本检查现在有合法形状（issue #365）

上面两个真实案例共同卡住的那一处“策略缺口”，立成了
[issue #365](https://github.com/Danceiny/harness/issues/365)，今天按它列的第一种形状补好了。

**规则**：`pilot` 的两个绝对上限**同时为 0**，就是“这次检查不花钱”的登记形状。`budget_check` 返回
`ok`、理由 `zero_spend_pilot`：**不预留、不派发**，计划里的任何一步都不在它下面跑；计划自己的
`reserve_tokens` 不拿来和 0 上限比，也不要求是 0——那是检查答完、真要开工时才检查的那笔钱。
不花钱的检查在**没有绝对上限的轮上**也通过：`pilot` 之下的每一道门（账本读不出、没有绝对上限、
份额不够）都是花钱的门，而一次不花钱的检查碰不到它们。

**相邻的新规矩**：0 在两条轴上意思相同，所以不许一边 0 一边不是 0。`max_tokens: 0` 配
`max_cost_micro: 500` 既不是付费先试也不是免费检查，判 `pilot_invalid`——否则读的人会从一次免费检查里
读出一笔花钱的额度。

**`plan.reserve_tokens >= 1` 原样保留，而且它从来没有拦住过这两个案例。** 上面那条缺口把两条要求
并列成原因，实际只有 `pilot.max_tokens >= 1` 触发过：两个案例的预留分别是 13,000,000 和 14,000,000
token，是免费检查答完之后**那一轮**的钱，从来不是 0。一个要打补丁、要对跑的方案不可能一分钱不花，
所以预留写 0 仍然判**映射不完整**。

**执行侧只改了一个名字**：`experiments/rsi-005/loop.py` 的 `_pilot_may_reserve` 本来就会让 0/0 先试在
第一步前停住、一分钱不预留（0 里装不下任何预留），但它把这件事记成 `cap_would_be_exceeded`——
“额度用完了”，和“从没要过额度”正好相反。现在记成 `zero_spend_pilot`，行为不变。

**两个案例的结论没有变**：都还是**先试**、`authorization_required`、预留 0、花费 0。变的是判不了的
那一项少了一个：剩下的是负责人的授权，那是**缺证据**，不是缺形状。两份 `decision.json` 的
`policy_limits` 已按今天的策略重新量过（`sh experiments/rsi-015/replay.sh`），有上限与无上限两种轮
都是 `zero_spend_pilot`。
