# RSI-015 · 在预留 Token 之前跳过暂缓项（issue #90）

**结论：暂缓项不再被送进候选构建、预留和付费调用。** `experiments/rsi-005/loop.py` 新增一个默认关闭的时机策略开关
（`timing_policy.enabled: true`）；开启后，`step_select` 的时机策略在进入 `step_candidate` 之前读取真实队列
（`harness evolve queue --timing`，#86 决定）、#88 的暂缓世界（`experiments/rsi-014/engine.py` 回放到固定时刻）、
授权、余额（真实账本 `economics reserve --no-write`）与人工暂停，并核对父轮建议与显式候选映射；**缺映射或关键证据时报告原因、
拒绝放行**，绝不默认放行。首位暂缓时选下一个符合条件且有方案的候选，探索位（exploration）保留在候选中可被选中；
全暂缓时正常结束本次调度并报告下次复查时间、信号与负责人，等待不占 worker、不预留余额、不消耗实验机会。
四种停止原因分开：`deferred`（本轮暂缓，含全部暂缓到期 `expired`）、`no_candidate`、`budget`（含 `replay_only`）、
`manual_pause`；另有 `refused` 表示缺映射/缺关键证据。

三次隔离调度演示（真实二进制，固定时钟）：**第一次 A 暂缓、B 开始（含预留后崩溃恢复与重复触发无操作）；第二次无新证据，B 不重复、A 仍暂缓且无预留；
第三次 A 得到相关证据并通过重评，只启动一次。** 登记的「先试」小实验跑两次尝试（第一次失败、第二次拿到答案），每次据实结算并停在上限或答案。
开关关闭（默认）时原 #22 路径逐字节不变，rsi-005 的 14 个测试与两条新测试全部通过。

所有样本均为合成数据；不接常驻服务、不调用模型、不花钱、不触碰真实 `~/.harness`（一律临时 `HARNESS_HOME`）。

## 交付物

| 文件 | 内容 |
|---|---|
| [`selection.py`](selection.py) | 时机策略核心：候选映射、真实队列与 #86 决定、#88 世界回放、授权/暂停/预算/父轮检查、选择下一个候选、停止原因分类、pilot 闸门与账本 |
| [`schema/selection.schema.json`](schema/selection.schema.json) | 选择决定 `harness.rsi015.selection/v1`：选中项、跳过表、候选检查、等待/预留不变量 |
| [`schema/mapping.schema.json`](schema/mapping.schema.json) | 显式候选映射 `harness.rsi015.mapping/v1`：队列 id → 轮次计划/#86 时机 id/#88 暂缓 id，pilot 登记块 |
| [`schema/pilot-ledger.schema.json`](schema/pilot-ledger.schema.json) | 登记小实验账本 `harness.rsi015.pilot-ledger/v1`：每次尝试一条、按 event_id 幂等 |
| [`schema/report.schema.json`](schema/report.schema.json) | 三次调度报告 `harness.rsi015.report/v1`：逐轮决定、跳过、预留、结算、有效交付、人工分钟、下一步 |
| [`schema_check.py`](schema_check.py) | 标准库 JSON Schema 子集校验器，把映射与报告按 schema 校验 |
| [`samples/`](samples/) | 隔离样本：队列 home、显式映射、轮次计划（含 `rsi-015-pilot`）、三份 #86 时机文件、三份 #88 世界、父轮状态 |
| [`tests/test_selection.py`](tests/test_selection.py) | 36 个自动测试：策略决定、停止原因、缺证据拒放行、探索位、pilot 闸门与结算、真实二进制下的 loop 集成、开关关闭原路径不变 |
| [`demo.py`](demo.py) | 三次调度 + 登记 pilot 演示（真实二进制、固定时钟），写 `results/report.json` |
| [`results/report.json`](results/report.json) | 演示报告（`harness.rsi015.report/v1`，已清洗无本机路径） |
| [`replay.sh`](replay.sh) | 一条命令跑通全部测试与三次调度演示，末行可断言 `rsi015-replay-ok tests=36/36 schedules=3 pilot=pilot_complete` |
| [`rust/tests/rsi_015.rs`](../../rust/tests/rsi_015.rs) | 接入 `make verify`：用 `CARGO_BIN_EXE_harness` 运行测试与回放 |

`experiments/rsi-005/loop.py` 的改动是**可关闭**的：新增 `timing_policy` 配置读取、`step_plan` 在开启时不提前建任务/账本轮、
`step_select` 调策略并落盘决定、`step_candidate` 守卫（无策略选择不预留）、`step_pilot`（`plan -> select -> pilot` 三步）、
`drive`/`finalize_stop` 处理可复查停止与 pilot 终态、CLI 增加 `--now --timing --world --mapping`。
未改 `rust/src` 产品代码，因此不改 `rust/command-line.txt`。

## 开关与用法

配置中显式开启（默认缺省或 `enabled: false` 时走原 #22 路径）：

```json
{
  "schema": "harness.rsi005.rounds/v1",
  "timing_policy": {
    "enabled": true,
    "mapping": "experiments/rsi-015/samples/mapping.json",
    "timing_file": "experiments/rsi-015/samples/timing-schedule1.json",
    "deferral_world": "experiments/rsi-015/samples/world-schedule1.json",
    "parent_state_dir": "experiments/rsi-015/samples/state"
  },
  "rounds": [ "…" ]
}
```

`loop.py run` 的命令行参数 `--now`、`--timing`、`--world`、`--mapping` 覆盖配置中的对应值；`--now` 同时把
`HARNESS_NOW` 固定给真实二进制（预留/结算时间戳与策略时刻一致）。开启策略后：

- 到达 `select` 之前不建任务（不占 worker）、不建经济学轮次（不预留余额）、不写任何账本；
- 策略选中的候选必须是本轮的候选，否则停在 `stopped_not_selected`（另一候选优先）或 `stopped_no_candidate`；
- 策略停止并不会变成终态：`stopped_deferred`、`stopped_no_candidate`、`stopped_refused`、`stopped_not_selected`
  在下次触发时重新评估（进入 `stop_history` 与 `selection_stops`），等待期间重复触发不产生任何任务/预留/结算；
- 到期的暂缓项交给退路执行人（`expired: true`、`expired_candidates`、`fallbacks`），不自动开工；
- 人工暂停用 `state_dir/PAUSE` 文件或已回答的 ask；暂停期间再次触发只记录 `still_paused`；
- 「先试」轮次（`mode: "pilot"` 或映射中该候选 `role == pilot`）只跑 `plan -> select -> pilot`：
  登记块必须有 `question`、`max_tokens`、`max_cost_micro`、`stop_if`（以及可选的 `max_attempts`、`simulated_attempts`）；
  达到次数、Token 或费用上限，或拿到 `outcome: "answer"` 即停（`pilot_complete` 终态，任务 checkpoint/attest/done 关闭）；
  没有答案的尝试停在 `pilot_retry_ready`，再次触发跑下一次登记尝试；每次预留按声明的 usage 结算，重复 event_id 幂等；
- 没有绝对 Token 与费用上限（缺 `tokens` 或 `cost_usd`）时，轮次以 `--uncapped` 创建（replay-only），
  真实账本拒绝一切预留，策略停在 `budget`（`budget_kind: "replay_only"`），不派发任何付费任务。

## 停止原因（分开，不合并）

| `stop_reason` | 轮次状态 | 含义 | 是否终态 |
|---|---|---|---|
| `deferred` | `stopped_deferred` | 全部剩余候选暂缓；报告 `next_review_at`、`signals`、`owners`；到期后 `expired: true` 并交退路执行人 | 否（到期后重新评估） |
| `no_candidate` | `stopped_no_candidate` | 无符合条件候选（都已完成或被跳过） | 否 |
| `budget` | `stopped_budget` | 余额不足或被拒（`budget_kind: over_budget`），或没有绝对上限（`replay_only`） | 否 |
| `manual_pause` | `stopped_human_pause` | 人工暂停（PAUSE 文件或已回答的 ask） | 否（解除后重新评估） |
| `refused` | `stopped_refused` | 缺映射、缺显式 #86 决定、缺 #88 暂缓记录、授权未知、缺父轮状态、pilot 未登记/缺声明 | 否（修正后重新评估） |
| `not_selected`（轮级） | `stopped_not_selected` | 另一候选在本轮优先；本候选被跳过（`deferred` 时用 `stopped_deferred`） | 否 |
| — | `pilot_complete` | 登记小实验拿到答案或到上限 | 是 |
| — | `pilot_retry_ready` | 登记小实验本次无答案、仍可重试 | 否 |
| — | `awaiting_owner` / `stopped_no_qualified_candidate` / `stopped_budget`（原 #22 路径） | 原流程不变 | 是 |

## 字段说明（选择决定 `harness.rsi015.selection/v1`）

| 字段 | 说明 |
|---|---|
| `at` | 固定时刻（RFC 3339，带时区） |
| `stopped` / `stop_reason` / `detail` / `refused_reason` | 是否停止、停止原因、原因文本；`refused` 时 `refused_reason` 点名缺口 |
| `selected` | 选中项：`queue_id`、`candidate_id`、`round_id`、`queue_kind`（`ranked`/`exploration`/`external`）、`kind`（`candidate`/`pilot`）、`exploration_slot_retained`、`parent_relation`（`matches_parent`/`parent_suggestion_skipped`）；pilot 时带 `pilot` 登记块 |
| `parent` | 父轮状态核对：`round_id`、`suggestion`（父轮 `next_hypothesis`）、`suggested_candidate_id`、`relation` |
| `skipped` | 被跳过候选：`queue_id`、`reason`、`detail`（原因码：`deferred`、`deferral_expired`、`already_completed`、`not_selected`、`authorization_required`、`timing_stop`、`owner_review`、`pilot_only`、`pilot_exhausted`、`pilot_unregistered`、`pilot_invalid`、`pilot_not_advised`、`missing_evidence`、`missing_mapping`、`manual_pause`、`budget`） |
| `candidates` | 每个候选的完整检查（`checks.timing` / `checks.deferral` / `checks.authorization` / `checks.parent` / `checks.pilot`），来自真实二进制与 #88 回放 |
| `next_review_at` / `signals` / `owners` | 全暂缓时的下次复查时间、触发信号与负责人 |
| `expired` / `expired_candidates` / `fallbacks` | 到期标记、到期候选、退路方案与执行人 |
| `budget_kind` | `over_budget` 或 `replay_only` |
| `pause` | 人工暂停的来源与原因 |
| `reservation.made` | 恒为 `false`：策略本身不预留，选中的轮次在 `step_candidate` / `step_pilot` 才预留 |
| `waiting` | 恒为 `occupies_worker: false`、`reserves_balance: false`、`spends_experiment_opportunity: false` |

报告 `harness.rsi015.report/v1` 的 `schedules[]` 每项含：`decisions`（逐轮决定、选中、停止原因、跳过表）、
`triggers`（每次触发的退出码与状态）、`reservations`（实际预留）、`settlements`（实际结算）、`effective_deliveries`（有效交付）、
`human_minutes`（人工分钟）、`next_step`（下一步）；`pilot` 含两次尝试、预留、结算、限额与终态；`totals` 汇总。

## 三次调度演示结果（`results/report.json`）

| 调度 | 时刻 | 决定 | 跳过 | 预留 / 结算 | 有效交付 | 人工分钟 | 下一步 |
|---|---|---|---|---|---|---|---|
| 1 | `2026-12-23T00:00:00Z` | A 暂缓（不建任务/账本轮），选 B（父轮建议被跳过） | A、E = `deferred` | 2 笔（B:candidate、B:compare），均 settled；预留 15000+15000 Token，结算 14000+13200 Token / 66000+54000 micro-USD；B 预留后崩溃恢复复用已持预留、只结算一次；重复触发无操作 | `rsi-015-b:cand_rsi015_b`（1） | 0.0 | 审阅 B 的 owner-decision ask；A 等 `2026-12-24T00:00:00Z` 复查（负责人 `rsi-owner`） |
| 2 | `2026-12-23T12:00:00Z` | 无新证据：B 重复触发无操作，A `stopped_deferred`、无选中；B = `already_completed`，A、E = `deferred` | B、A、E | 0 笔；未为 A 建账本轮，B 账本不变 | 无 | 0.0 | 等下次复查 `2026-12-24T00:00:00Z`；信号：A 的相关证据到达并复查满足触发条件 |
| 3 | `2026-12-24T00:30:00Z` | A 的相关证据到达并通过重评：选 A（`matches_parent`） | B = `already_completed`，E = `deferred` | 2 笔（A:candidate、A:compare），均 settled；结算 66000+54000 micro-USD；重复触发无操作（只启动一次） | `rsi-015-a:cand_rsi015_a`（1） | 0.0 | 审阅 A 的 owner-decision ask；E 等 `2026-12-25T00:00:00Z`；采用/合并仍由 owner 决定 |

**登记小实验（先试）**：`rsi-015-pilot` 在 `2026-12-23T00:00:00Z` 选中（B 为 `pilot_only`，A/E 为 `deferred`）；
第 1 次尝试预留后模拟崩溃、恢复后复用预留并按声明 usage 结算 2700 micro-USD（outcome `failed`）→ `pilot_retry_ready`；
第 2 次尝试结算 3300 micro-USD（outcome `answer`）→ `pilot_complete`（任务关闭），总 6000 micro-USD / 1000 Token，
达到登记上限（`max_cost_micro: 6000`）；重复触发无操作。

**汇总（`totals`）**：`rounds_started=2`、`reservations=4`、`settled_tokens=54400`、`settled_cost_micro=240000`、
`effective_deliveries=2`、`human_minutes=0.0`。

## 模拟与实测（分开）

| 部分 | 性质 |
|---|---|
| 选择策略、停止原因、pilot 闸门与账本、schema 校验 | **确定性脚本**（`selection.py`、`tests/test_selection.py`），不调模型、不花钱 |
| 队列与 #86 时机决定（`evolve queue --timing`）、#88 世界回放 | **真实二进制**（`target/debug/harness`，scratch `HARNESS_HOME`，固定 `HARNESS_NOW`）+ 确定性 #88 引擎 |
| 经济学账本（上限、预留、结算、去重、对账、有效交付） | **真实二进制 + 真实账本**：上限/预留/结算/对账是实测；被结算的 usage 数字是样本声明 |
| 候选与对照的 usage（`proposal_usage`） | **模拟**：样本 `rounds.json` 声明 |
| `rsi compare` 的 4 次运行 usage | **模拟**：确定性离线假代理 `experiments/rsi-005/scripts/fake_agent.sh` 的 stream-json 用量 |
| pilot 两次尝试的 usage 与结果 | **模拟**：样本 `mapping.json` 的 `simulated_attempts` 声明；结算经真实账本 |
| 人工分钟 | **实测口径**：自动轮次 0.0；owner 审阅待办未计入 |
| 样本中的 D1 墙、候选与负责人 | **合成示例**，不是真实测量 |

## 复现命令

从仓库根目录运行（离线、只用标准库 Python；需要 `target/debug/harness` 或 `HARNESS_BIN`，未构建时 `replay.sh` 会在可用时用 `cargo build --locked --offline` 补建）：

```sh
sh experiments/rsi-015/replay.sh
python3 experiments/rsi-015/tests/test_selection.py
python3 experiments/rsi-015/demo.py --out experiments/rsi-015/results/report.json
python3 experiments/rsi-015/schema_check.py report.schema.json experiments/rsi-015/results/report.json
sh experiments/rsi-005/run_demo.sh
```

`replay.sh` 末行：`rsi015-replay-ok tests=36/36 schedules=3 pilot=pilot_complete`。
在 `make verify` 中运行：`cargo test --test rsi_015`（`rust/tests/rsi_015.rs` 调用上面的测试与回放；
回放约 1 分 40 秒，含两次真实 `rsi reverify` 的全轮构建/运行）。开关关闭时原 #22 路径由 `tests/test_selection.py` 的
`SwitchOffTest`（stub 快速路径）与既有 `experiments/rsi-005/tests/test_loop.py` 14/14 共同守护；
真实二进制的原路径仍由 `experiments/rsi-005/run_demo.sh`（约 8 分钟）验证。

## 对应 issue #90 验收清单

| 验收项 | 落地 | 自动测试 / 演示断言 |
|---|---|---|
| 使用真实队列输出与显式候选映射 | `queue_order` 调真实 `evolve queue --json`；`mapping.json` 显式映射每个队列项 | `test_missing_mapping_refuses_with_the_queue_id_named`；demo schedule 1-3 |
| 进入候选构建、预留和付费调用前检查 #86 决定、#88 触发状态、授权、余额、人工暂停 | `evaluate_policy` 在 `step_candidate` 前执行；`_checks_for` 读 #86 `--timing` 决定与 #88 世界；`probe_budget` 真实账本 `--no-write`；`detect_pause` | `test_reading_the_queue_and_probing_the_ledger_are_read_only`、`test_over_budget_is_its_own_stop_reason`、`test_manual_pause_is_its_own_stop_reason`、`test_deferred_round_holds_no_worker_no_balance_and_spends_no_opportunity` |
| 父轮建议也要检查 | `parent_expectation` 必须存在且映射到唯一候选；`matches_parent` / `parent_suggestion_skipped` | `test_missing_parent_state_refuses`、`test_unmappable_parent_suggestion_refuses`、`test_first_candidate_deferred_starts_the_next_mapped_candidate` |
| 缺少映射或关键证据时报告原因，不能默认放行 | 缺映射、缺显式 #86 案例（二进制合成的默认决定不计证据）、缺 #88 记录、授权未知 → `refused` 并点名 | `test_missing_explicit_timing_case_is_refused_not_defaulted`、`test_missing_deferral_record_is_refused`、`test_unknown_authorization_is_missing_evidence_and_refused`、`test_refused_round_reports_the_reason_and_creates_nothing` |
| 首位暂缓时选择下一个符合条件且有对应方案的候选，仍保留探索位置 | 按队列序（ranked + exploration + external）选第一个 eligible，父轮建议优先；探索位保留在候选池 | `test_exploration_slot_stays_in_the_running_and_can_be_selected` |
| 若全都暂缓，正常结束本次调度并报告下一次复查时间、信号与负责人 | `_classify_stopped` → `STOP_DEFERRED` + `next_review_at`/`signals`/`owners`；到期交退路执行人 | `test_all_deferred_reports_next_review_signal_owner_and_holds_nothing`、`test_all_deferred_expiry_hands_off_to_the_fallback_executor`、`test_all_deferred_expiry_reports_the_fallback_through_the_loop` |
| 等待不得占用 worker、预留余额或消耗一次实验机会 | 开启策略时 `step_plan` 不建任务/账本轮；`policy_stop` 不预留；`waiting` 三项恒为 false | `test_deferred_round_holds_no_worker_no_balance_and_spends_no_opportunity`、`test_second_schedule_without_new_evidence_does_not_restart_or_reserve`、demo schedule 2 |
| 区分本轮暂缓、没有候选、预算不足、人工暂停 | 四种 `stop_reason` 与对应轮次状态分开 | `test_over_budget_is_its_own_stop_reason`、`test_budget_stop_is_distinct_from_deferred`、`test_manual_pause_is_its_own_stop_reason`、`test_manual_pause_stops_everything_and_resumes_to_re_evaluate` |
| “先试”只允许执行登记的小实验 | `pilot_gate` 要求登记块四项；未登记/缺声明 `refused` 或 `pilot_unregistered`；只有 `pilot` 决定才放行 | `test_pilot_only_selection_when_the_small_experiment_is_registered`、`test_unregistered_pilot_is_refused_before_any_reservation`、`test_pilot_round_refuses_an_undeclared_attempt_before_reserving` |
| 达到上限或拿到答案即停 | `pilot_gate` 次数/Token/费用上限与 `outcome == answer` → `pilot_complete` | `test_pilot_gate_stops_at_an_answer_or_a_limit`、`test_pilot_gate_stops_at_the_attempt_and_token_limits`、`test_pilot_stops_at_the_limit_without_an_answer`、`test_pilot_resumes_after_a_reserve_crash_and_stops_at_the_answer` |
| 复查、失败和重试据实结算 | 每次尝试独立 call id，`reserve`→`settle` 按声明 usage；重复 event_id 幂等 | 同上 + demo pilot 断言（2700 + 3300 micro-USD） |
| 没有设定绝对 Token 与费用上限时只离线回放，不派发付费任务 | `ensure_policy_round` 以 `--uncapped` 建轮；`probe_budget` 返回 `replay_only`；真实账本拒预留 | `test_no_absolute_cap_is_replay_only_and_dispatches_nothing` |
| 三次隔离调度演示：第一次 A 暂缓、B 开始；第二次无新证据不重复 B、不为 A 预留；第三次 A 得证据并重评只启动一次 | `demo.py` 同一隔离 `HARNESS_HOME` + 固定时钟 | `replay.sh` 中 24 条 `ok - schedule …` 断言与 `report totals` 断言 |
| 重复触发、崩溃恢复、超预算、人工暂停、全部暂缓到期的测试 | 见上 | `test_pilot_resumes_after_a_reserve_crash_and_stops_at_the_answer`、`test_duplicate_trigger_is_a_no_op`（rsi-005 既有 + demo）、`test_budget_stop_is_distinct_from_deferred`、`test_manual_pause_stops_everything_and_resumes_to_re_evaluate`、`test_all_deferred_expiry_reports_the_fallback_through_the_loop` |
| 报告逐轮决定、被跳过的候选、实际预留与结算、有效交付、人工分钟和下一步 | `results/report.json`（`harness.rsi015.report/v1`） | `schema_check.py report.schema.json` + `replay.sh` 末尾报告断言 |
| 模拟用量与实测分开 | `provenance.usage` 与 `simulated_vs_measured` | `test_selection_decisions_validate_against_the_selection_schema`、`replay.sh` |
| 能关闭新策略复跑原 #22 路径 | `timing_policy.enabled` 缺省/`false` 时原路径 | `test_switch_absent_runs_the_original_22_path`、`test_switch_false_runs_the_original_22_path_even_with_broken_policy_paths`、`experiments/rsi-005/tests/test_loop.py` 14/14 |
| 采用、合并和授权仍由原流程控制 | 沿用 `step_decide` 的 `rsi pr` / `rsi adopt`：成立 owner-decision ask，未采用未合并 | `SwitchOffTest.check_original_round` 断言 `adopted=false`、`merged=false`、`owner_decision_ask` 已建；demo 断言 `awaiting_owner` |
| 不改写历史冻结结果 | 未触碰 `experiments/rsi-005/results/` | 仅新增 `experiments/rsi-015/` 与 `rust/tests/rsi_015.rs` |
| 按仓库惯例加 `rust/tests/rsi_015.rs` 接入 `make verify` | `rust/tests/rsi_015.rs` | `make verify` |

## 未解决项与下一条假设

- **未改 `rust/src` 产品代码**：时机策略留在 `experiments/rsi-015/selection.py`，由 `loop.py` 按配置开关加载；若要在产品里提供，
  可把 `evaluate_policy` 的规则做成 `evolve` 的只读子命令，语义与测试可直接复用。
- **模拟用量**：候选与 pilot 的 usage 是样本声明、compare 是假代理；真实模型的 token 费用与人工分钟仍需下一批实测补齐。
- **多组织与并发**：样本只有单一合成组织 `harness`；多个调度同时运行时的跨进程锁未针对策略层单独测试（沿用 `loop.py` 的 round 文件锁）。
- **下一条假设**：用同一批合成世界对比「开启策略」与「关闭策略（原 #22）」两组，检验等待是否真的减少了无谓预留、且不增加按期交付缺口（与 RSI-016 的等额比较协议一致）。
