# RSI-014 · 给暂缓项设复查信号、最晚开工点和到期退路（issue #88）

**结论：暂缓不再等于无限期搁置。** 一条暂缓记录绑定组织、候选 ID 与假设版本，写清负责人、开始时间、
等什么、可核对的触发条件、下次复查、最晚等待期限、复查次数与成本上限、到期替代方案和到期退路执行人；
缺任何必要项都会被逐条点名拒绝（`refused`），不会静默挂起。有硬交付日时，
**最晚开工点 = 交付日 − 实施耗时 − 独立复验耗时 − 回退余量**（客户观察窗口同样倒排，取更早者）；
无硬期限也必须给出等待上限。计划复查取 **min(团队复盘节奏、最晚开工点、等待期限)**，首轮最迟 7 天，
企业可缩短（`cadence_days`）。相关变化到来时立即复查；复查只看变化，未达触发条件不重跑整轮实验。
到最晚开工点、等待上限或复查额度耗尽即交给有权限的人执行退路、停止或明确重订计划——**不会自动续等**。
固定时钟回放全部通过：离交付 48h、实施 16h、复验 4h、回退 4h、最多再等 24h 的场景下，第 6h 收到相关变更提前复查，
无变化则第 24h 走退路；第 30h 恢复运行识别为逾期 6h；重复信号与重启只产生 1 份退路任务。

所有数据均为合成样本；不接常驻服务、不调用模型、不花钱、不触碰真实 `~/.harness`。

## 交付物

| 文件 | 内容 |
|---|---|
| [`schema.json`](schema.json) | 版本化 JSON Schema（`$id: harness.rsi014.deferral/v1`）：必填字段、带时区时间、工时可为 `{"unknown": "原因"}`、`effort_estimate`（负责人估时或限额探测） |
| [`clock.py`](clock.py) | 纯函数规则：时间解析（必须带时区偏移）、缺口检查、最晚开工点/窗口倒排、计划复查、成本累计（`spend_micro`）、状态判定（`status_at`）；CLI `check` / `schedule` / `status` |
| [`engine.py`](engine.py) | 状态机与离线回放：事件（`signal` / `review` / `tick` / `decide` / `pause` / `resume` / `authorization_*` / `restart`）、幂等、持久化状态（`harness.rsi014.state/v1`）；CLI `replay` / `status` |
| [`transitions.json`](transitions.json) | 机器可读状态转换表（`harness.rsi014.transitions/v1`）：23 条转换、不变量 |
| [`samples/`](samples/) | 5 个本地样本：交付 48h 主场景、30h 重启、窗口倒排+未知工期+无期限、暂停/等授权/重订计划、缺必要项 |
| [`tests/test_deferral.py`](tests/test_deferral.py) | 27 个自动测试（含用真实二进制验证队列只读与否决项不自行恢复） |
| [`replay.sh`](replay.sh) | 一条命令跑通全部测试与 5 个样本回放，末行可断言 `rsi014-replay-ok tests=27/27 samples=5` |
| [`rust/tests/rsi_014.rs`](../../rust/tests/rsi_014.rs) | 接入 `make verify`：运行上面的测试与回放，并向 Python 传入 `CARGO_BIN_EXE_harness` |

未改 Rust 产品代码：本实验是 `experiments/rsi-014/` 下的规则、状态机、样本、测试与一条 Rust 集成测试；
`harness` 的 CLI 与行为不变，因此不改 `rust/command-line.txt`。

## 状态转换表

机器可读版本见 [`transitions.json`](transitions.json)；下表是同一内容的可读形式。事件均按显式时钟求值。

| 从 | 事件 | 条件 | 到 | 动作 |
|---|---|---|---|---|
| new | schedule | 必要项齐全 | `strategic_wait` | 计算最晚开工点与计划复查；保留原始起点 |
| new | schedule | 缺必要项 | `refused` | 逐条列出缺口；绝不静默搁置 |
| `strategic_wait` | `manual_pause` | — | `manual_pause` | 记录暂停时刻；暂停时间不计等待成本 |
| `manual_pause` | `resume` | — | `strategic_wait` | 恢复时钟；记录恢复人 |
| `strategic_wait` | `authorization_needed` | — | `awaiting_authorization` | 单独记录等授权，不与人工暂停/策略性等待混记 |
| `awaiting_authorization` | `authorization_granted` | — | `strategic_wait` | 记录授权；恢复时钟 |
| `strategic_wait` | `relevant_change` / `blockage_worsened` / `window_moved_earlier` | 非重复事件 | `recheck_due` | 立即复查；窗口提前时按新窗口重算最晚开工点 |
| `strategic_wait` | 时间到 `planned_review_at` | — | `recheck_due` | 计划复查 = min(节奏、最晚开工点、等待上限) |
| `recheck_due` | `review`，`trigger_met=true` | 额度未耗尽 | `trigger_met` | 记录复查次数与成本；等待成功，时间流逝不再使其到期 |
| `recheck_due` | `review`，`trigger_met=false` | 额度未耗尽 | `strategic_wait` | 记录次数与成本；排下次复查；**不重跑整轮实验** |
| `recheck_due` | 复查额度耗尽 | 次数或成本超限 | `expired_overdue` | 交给退路执行人；不得自动续等 |
| `strategic_wait` | `latest_start_reached` / `wait_cap_reached` | 到点 | `expired_overdue` | 交给退路执行人（退路/停止/重订计划）；不得自动续等 |
| `expired_overdue` | `execute_fallback` | 有权限的人决定 | `expired_fallback` | 记录决策、决策人、累计等待成本、每次改期 |
| `expired_overdue` | `stop` | 有权限的人决定 | `expired_stop` | 记录停止决策与决策人 |
| `expired_overdue` | `replan` | 具名决策人 + 理由 | `strategic_wait` | 记录理由、决策人、新期限；保留原始起点与累计成本 |
| 任意 | 重复事件 ID | 已处理过 | 不变 | 幂等：不产生第二份任务或第二次复查 |
| 任意 | `restart` | 从持久化状态重载 | 不变（逾期则 `expired_overdue`） | 识别逾期；不产生新任务 |

不变量：否决项不因时间过去恢复（只在新证据出现时重开，与 RSI-009 一致）；读队列只读；到期必须由人决定；
改期保留原始起点、累计等待成本、理由与决策人；`manual_pause`、`awaiting_authorization`、`strategic_wait` 三态分开。

## 最晚开工点与计划复查

| 场景 | 计算 | 结果 |
|---|---|---|
| 交付 48h 后，实施 16h、复验 4h、回退 4h | `delivery_at − (16+4+4)h` | 最晚开工点 = 开始后 24h（`2026-12-23T00:00:00Z`） |
| 同上，最多再等 24h | `min(最晚开工点, wait_cap_at)` | 24h |
| 团队节奏 7 天（首轮最迟 7 天） | `started_at + cadence_days` | 计划复查 = min(节奏, 最晚开工点, 等待上限) = 24h；节奏放宽时由节奏决定 |
| 客户观察窗口 `window_start_at`（与交付同一套耗时） | `window_start_at − (实施+复验+回退)` | 取窗口倒排与交付倒排的**更早者**（样本里 `2026-12-24T12:00:00Z`） |
| 工期未知且可能误期（硬期限） | 缺 `effort_estimate` 则拒绝 | 必须有 `owner_estimate_due_at` 或限额探测 `probe{question,max_hours,max_cost_micro,stop_if}` |
| 无硬期限 | 必填 `wait_cap_at` | 仍有等待上限；到点照样到期走退路 |
| 企业缩短节奏 | `cadence_days` ≤ 7 | 允许更短；>7 或缺省到 >7 天即报缺口 |

## 固定时钟回放（5 个样本）

运行：`sh experiments/rsi-014/replay.sh`（末行 `rsi014-replay-ok tests=27/27 samples=5`）。

| 样本 | 事件 | 结果 |
|---|---|---|
| `scenario-delivery-48h.json` | 06:00 相关变更信号 → 06:05 复查（未达触发，`rerun_experiment=false`）→ 06:10 重复信号 → 24:00 tick → 24:00 重复 tick → 24:10 执行退路 | `recheck_due_immediately`、`recheck_no_change`、`duplicate`、`expired_overdue`（`latest_start_reached`+`wait_cap_reached`）、`duplicate`、`expired_fallback`；**1 份任务**；复查 1 次 |
| `scenario-restart-at-30h.json` | 06:00 信号、06:05 复查、30:00 重启、30:00 重复重启 | `restart_expired_overdue`：**逾期 21600s（6h）**；重复重启 `duplicate`；**1 份任务** |
| `scenario-window-and-unknown-effort.json` | 无事件（仅倒排校验） | 窗口倒排 `latest_start=2026-12-24T12:00:00Z`；未知工期项 `effort_pending=owner_estimate`；无期限项 `latest_start=null` 但有 `wait_cap_at` |
| `scenario-pause-auth-wait.json` | 暂停 → 等授权 → 恢复 → 授权；另一项两次复查未达触发 | 暂停 2h 不计费（4h×1000=4000 micro）；第二项 `review_allowance_exhausted` 到期；到点后 `replan` 改期，保留原起点/成本/理由/决策人（`extensions=1`）；重订后进入 `recheck_due` 而非到期 |
| `scenario-missing-items.json` | 1 个 tick | 记录 `refused`，逐条列出 9 项缺口；**0 份任务** |

用真实二进制验证的两条（在 `tests/test_deferral.py` 的 `RealBinaryQueueTest`，scratch `HARNESS_HOME`）：
**读队列只读**——`evolve queue --json` 前后整棵 scratch 目录文件与大小完全一致，且 2026-12-22 与 2027-01-15 两个固定时钟读出的排名条目一致；
**原有否决项不会因时间过去自行恢复**——`evolve reject` 后把时钟拨到 2027-03-01 再读队列，仍在 `suppressed`、不在 `ranked`、`reopened=[]`，期限记录也不会把它重新武装。

## 复现命令

从仓库根目录运行（离线、只用标准库 Python；需要 `target/debug/harness` 或 `HARNESS_BIN`，未构建时 `replay.sh` 会在可用时用 `cargo build --locked --offline` 补建）：

```sh
sh experiments/rsi-014/replay.sh
python3 experiments/rsi-014/tests/test_deferral.py
python3 experiments/rsi-014/clock.py schedule --record experiments/rsi-014/samples/scenario-delivery-48h.json
python3 experiments/rsi-014/engine.py replay --world experiments/rsi-014/samples/scenario-delivery-48h.json
python3 experiments/rsi-014/engine.py replay --world experiments/rsi-014/samples/scenario-restart-at-30h.json
```

在 `make verify` 中运行：`cargo test --test rsi_014`（`rust/tests/rsi_014.rs` 调用上面的 Python 测试与回放）。

## 对应 issue #88 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 暂缓记录绑定组织/候选 ID/假设版本；负责人、开始时间、等什么、可核对触发条件、下次复查、最晚等待期限、复查次数与成本上限、到期替代方案、执行人 | `schema.json` + `clock.validate` | `test_record_binds_org_candidate_and_hypothesis_version`、`test_missing_required_items_are_named_never_shelved_silently` |
| 缺必要项指出缺口，不静默搁置 | `validate` 返回逐条缺口；状态 `refused` | 同上 + `scenario-missing-items.json` |
| 时间带时区，测试可固定当前时刻 | `parse_instant` 拒绝无偏移时间；所有函数接受显式 `now`/`at` | `test_times_must_carry_a_timezone_offset_and_clock_is_explicit` |
| 最晚开工点 = 交付日 − 实施 − 复验 − 回退 | `clock._schedule` | `test_latest_start_is_delivery_minus_implementation_reverify_and_rollback` |
| 工期未知且可能误期 → 负责人估时或限额探测 | `effort_estimate` 校验 + `effort_pending` | `test_unknown_effort_with_a_hard_deadline_requires_estimate_or_probe` |
| 客户观察窗口同样倒排 | `window_start_at` 与 `window_latest_start_at` | `test_customer_observation_window_is_back_scheduled_the_same_way` |
| 无硬期限也有等待上限 | 必填 `wait_cap_at`，到点仍到期 | `test_without_a_hard_deadline_there_is_still_a_wait_cap` |
| 计划复查 = min(节奏、最晚开工点、等待上限) | `review_bound_at` / `planned_review_at` | `test_planned_review_is_the_earliest_of_cadence_latest_start_and_cap` |
| 首轮最迟 7 天，企业可改短 | `cadence_days` ∈ (0, 7] | `test_first_review_is_at_most_seven_days_and_an_enterprise_may_shorten_it` |
| 上游能力实测变化、阻塞加重、客户窗口提前 → 立即复查 | `signal` 三类 `signal_kind` | `test_relevant_change_worsened_blockage_and_earlier_window_trigger_immediate_review` |
| 复查只看变化，未达触发条件不重跑整轮实验 | `review.trigger_met=false` 时 `rerun_experiment=false` | `test_review_compares_changes_and_does_not_rerun_the_experiment_when_trigger_is_not_met` |
| 到最晚开工点 / 等待上限 / 复查额度耗尽 → 交有权限的人执行退路、停止或明确重订；不得自动续等 | `expired_overdue` + `decide{execute_fallback\|stop\|replan}` | `test_reaching_latest_start_cap_or_review_allowance_hands_off_without_auto_extension`、`test_fallback_stop_and_replan_keep_original_start_cost_reason_and_decision_maker` |
| 保留原始起点、累计等待成本、每次改期理由与决策人 | `extensions` 记录 + `decisions` | 同上 |
| 人工暂停、等授权、策略性等待分开记录 | 三个状态与 `state_seconds` | `test_manual_pause_awaiting_authorization_and_strategic_wait_are_separate` |
| 固定时钟回放 48h/16h/4h/4h/24h、第 6h 变化、第 24h 退路、第 30h 逾期、幂等 | 两个回放样本 + 持久化状态重放 | `test_delivery_48h_scenario`、`test_restart_at_30h_recognises_overdue_and_never_creates_a_second_task`、`test_duplicate_signal_is_idempotent_across_a_persisted_state_reload` |
| 提交状态转换表、本地样本与自动测试 | `transitions.json`、`samples/`、`tests/test_deferral.py` | `test_transitions_table_is_machine_readable_and_complete`、`test_all_samples_are_valid_worlds_and_replay_cleanly` |
| 验证读队列不会顺带派工（只读） | 真实二进制 + scratch home | `test_reading_the_queue_is_read_only_and_does_not_dispatch` |
| 原有否决项不会因时间过去而自行恢复 | 真实二进制 + 固定时钟拨后 | `test_a_rejected_item_does_not_return_because_time_passed` |

## 真实与模拟

| 部分 | 性质 |
|---|---|
| 最晚开工点、计划复查、成本、状态机、回放 | **合成样本 + 确定性脚本**（无模型、无网络、无墙钟；所有时刻由事件 `at` 显式给出） |
| 读队列只读与否决项不恢复 | **真实二进制**（`target/debug/harness evolve queue/reject`，scratch `HARNESS_HOME`，固定 `HARNESS_NOW`） |
| 48h/16h/4h/4h/24h 等工时与成本数字 | **示例假设**，不是实测；样本里的组织、候选与负责人均为合成占位 |

## 未解决项与下一条假设

- **未接入产品 CLI**：本实验保持 `harness` 的 CLI 不变（issue #90 的 `loop.py` 排期策略与 #89 的窗口样本将消费这些规则与样本）。
  若下一轮要在产品里提供，可把 `clock.py`/`engine.py` 的规则做成 `harness evolve` 的只读子命令，语义与测试可直接复用。
- **多组织隔离**：记录带 `org` 字段并在 schema 必填，但本实验的样本只有单一合成组织，未做跨组织权限与隔离测试。
- **时钟与真实排程器**：回放依赖显式事件，不带定时器或后台进程；「首轮最迟 7 天」的节奏上限通过 `cadence_days` 校验与计划复查约束，
  不依赖真实调度服务——这与 issue「首版无需常驻服务、用本地记录和现有调度入口完成复查」一致。
- **下一条假设**：把本状态机接到 #90 的三轮实验筛选步骤后，暂缓项在等待期间不占 worker、不预留余额；
  可用同一批合成事件对比「允许暂缓」与「立即开工」的按期交付数、人工分钟与等待成本，检验是否真的少花了钱而没有漏交付。
