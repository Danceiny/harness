# REC-08 · 执行者存活检测、确认退出后按代次接管、去重告警与主动升级（issue #503）

**结论：一次执行者失败不必等人追问才被发现。纯函数分类器只用真实信号判定「正常完成、明确报错、进程死亡、长时间无进展、仍在运行」；失联先告警、同一执行实例只告一次；只有确认旧进程已经结束、退避已过、代次预算未耗尽，才把同一工作项按更高代次交给新实例，并把上轮记录（脱敏、按字段白名单）传下去；无法确认退出或预算耗尽只升级，绝不抢占，任何时刻最多一个代次可写。**

父路线图 #418，接续 #427（REC-07 认领租约）。本实验由两部分组成，刻意分开：

- **离线回放**（`liveness.py`、`synthetic.py`、`replay.py`）：33 个合成反例 + 11 个工作项的真实历史故障（脱敏，来自 `experiments/rec-07/history`，两种读法）。判定器不读时钟、环境、网络、文件，同一输入逐字节相同。
- **隔离真实子进程执行**（`real_exec.py`）：10 项检查，在临时目录里起真实子进程，用真实 pid 存活、真实 wait 状态、真实 `flock` 写锁、真实 JSONL 事件日志与真实 notify 命令验证接管、通知与停止条件。结果只报 `real_child_checks=10/10`，不混入回放计数。

Rust 侧 `rust/src/liveness.rs` 是分类器、退避/预算/写权限/脱敏的纯函数镜像，`rust/tests/rec_08.rs` 把它与 Python 参考实现逐信号对拍，并把本实验接入 `make verify`。没有改任何产品命令、lane 或 hook 的行为。

## 一类一判：五个状态

| 状态 | 含义 | 判定条件（按优先级） |
|---|---|---|
| `completed` | 正常完成，关闭工作项 | 有交付证明且无错误信号；`delivery_proven` |
| `explicit_error` | 明确报错 | `result.is_error == true` → `result_is_error`；非零退出码 → `non_zero_exit`；其余显式错误 → `error_reported` |
| `process_dead` | 进程死亡/退出但未交付 | 无交付证明与错误，且确认结束：退出码 0 → `ended_without_delivery`；被信号杀死/无退出码 → `process_gone` |
| `no_progress` | 长时间无进展 | 未确认结束，且静默 ≥ `stall_after`（30m）→ `silent_past_stall` |
| `running` | 仍在运行 | 未到静默阈值 → `progress_within_stall`；没有任何时间戳可量 → `no_reference_time` |

**交付证明只来自三处**：`delivered: true`、`checks_passed: true`、lane 记录 `standing == "done"`。`checks_passed: false` 会作废其他一切交付声明（`failed_checks_void_a_delivery_claim`）。**工具调用量只是诊断信息**，永远不是交付证明：500 次调用后退出 0 但没有通过检查，判 `process_dead / ended_without_delivery`（`tool_calls_alone_are_not_delivery`），随后进入告警与接管。

**退出码 0 不等于完成**（`exit_zero_without_delivery_is_lost_work`）：只有交付证明能让一版执行者「正常完成」。Claude Code 的 `result.is_error: true` 即使退出码为 0 也是明确报错（`claude_result_is_error_with_exit_zero_is_explicit_error`），且优先于退出码；若同时带着交付证明，判 `explicit_error` 并升级 `delivered_with_error`，**不接管**（争议交付由人决定）。

**静默参照时间**依次取 `last_progress_at` → `lane_updated_at` → `started_at`；三者都缺时保持 `running / no_reference_time`，不凭猜测杀。`pid_alive: true` 永远覆盖 `exit_confirmed: true`（`a_live_pid_overrides_a_confirmed_exit`）。

## 失联先告警；确认退出后才接管

一个**失败**是一个执行实例 `(work_item, generation)`。所有关于它的观测共用一把失败键，因此同一实例只产生一条 `alert`，重复观测记 `suppressed: duplicate_failure`，已换代的旧代次观测记 `suppressed: stale_generation`。持久日志 `EventLog` 按事件 `key` 去重，**重启后的 `Watch` 加载日志键也不会对同一次失败再告一次**。

| 情形 | 决策 | 事件 |
|---|---|---|
| 交付证明且无错误 | `completed`：关闭工作项，cancel 待接管 | `completed` |
| 失败且 `explicit_stop` 或 lane `stopped` | 升级 `human_stopped`，绝不接管 | `alert` → `escalation` |
| 交付证明 + 错误信号 | 升级 `delivered_with_error`，不接管 | `alert` → `escalation` |
| 失败但**未确认退出** | 只升级：`pid_alive == true` → `process_still_alive`；否则 `exit_unconfirmed`；**不抢占** | `alert` → `escalation` |
| 确认退出且 `generation >= max_generations` | 升级 `budget_exhausted`（`urgent: true`），不再生成新代次 | `alert` → `escalation` |
| 确认退出且在预算内 | 排定接管 `due_at = first_seen_at + backoff(generation)`；到点前 `wait_backoff`，到点后 `take_over` 到 `generation+1`，携带上轮记录 | `alert` → `takeover` |
| 正在运行 | `running`：取消同代次待接管，该代次可写 | 无 |

**退避**：`base 30s × 2^(generation-1)`，上限 10m → 30s、60s、120s…（`backoff_grows_with_each_generation`、`backoff_is_capped_at_backoff_max`）。**预算**：`max_generations = 3`（默认），即代次 1 加两次接管；第 3 代再失败时告警一次后紧急升级，不再生成第 4 代（`exhausted_budget_escalates_urgently`）。

**禁止并行双写**：`Watch.may_write(generation)` 只在工作项未关闭、没有待接管、代次等于 `active_generation` 且该代次尚未确认结束时为真——**待接管期间无人可写**；接管完成后旧代次永远不可写，新代次可写（`test_may_write_is_only_the_active_generation`）。回放全程 `parallel_writes=0`，每个历史/合成场景 `max_writable_at_once=1`。宿主按 REC-07 的边界，在写入前原子校验代次。

**上轮记录**：`carried_record` 只按白名单复制字段（`generation, run, state, reason, started_at, last_progress_at, lane_standing, lane_updated_at, tool_calls, exit_code, result_is_error, checks_passed, delivered, ended_at, note`），`note` 经脱敏。提示词、对话、命令、环境值、输出、stdout/stderr 从不进入判定、事件或记录。

## 告警、持久事件与脱敏

事件统一为 `harness.liveness.event/v1`，写入 JSONL 日志（`EventLog`，同一 `key` 只写一次）。`alert` 与 `escalation` 同时渲染为一行可见文本（`title` + `message`）并交给 notify 载荷——字段与 `notify.rs` 对齐：`kind, title, body, urgent, engineer, project, task, request, at, key, generation`。

**脱敏规则**（`redact`）：自由文本先压成单行、截到 200 字符，再替换：私钥块、`sk-/rk-/pk-`、`gh*_`/`github_pat_`、`AKIA…`、`xox*-…`、URL userinfo、`Bearer/Basic` 值、`password/passwd/secret/token/api_key/access_key/authorization` 的 `key=value` 或 `key: value`。合成场景的信号里都埋了提示词金丝雀、转录金丝雀和凭据金丝雀，回放审计 `leaked=0`；真实子进程检查里子进程真的把金丝雀打印到了 stdout/stderr/环境变量，事件与 notify 载荷里也一个都没有（`real_child_prompt_and_credentials_never_leak`）。

## 合成反例（33 个，固定时钟）

`results/synthetic.json`。起点 `2026-12-01T00:00:00Z`；每个反例逐步骤断言状态、原因、动作、事件序列、可写代次、待接管到期时间、抑制/拒绝原因、告警键、升级原因。共产生 29 条告警、11 次接管、9 次升级、5 次完成。

| 主题 | 反例 |
|---|---|
| 五类判定 | `checks_passed_is_a_normal_completion`、`tool_calls_alone_are_not_delivery`、`failed_checks_void_a_delivery_claim`、`a_done_lane_standing_proves_delivery`、`a_lane_not_done_is_not_delivery`、`claude_result_is_error_wins_over_delivery`、`claude_result_is_error_with_zero_exit_is_explicit_error`、`a_non_zero_exit_is_an_explicit_error`、`an_error_report_is_an_explicit_error`、`exit_zero_without_delivery_is_lost_work`、`a_signalled_process_without_exit_code_is_process_dead`、`an_interrupted_lane_is_process_dead`、`a_zero_tool_call_completion_is_still_completed` |
| 无进展 | `silence_past_the_stall_window_is_no_progress`、`progress_within_the_stall_window_is_running`、`lane_updated_is_the_reference_without_last_progress`、`started_at_is_the_last_silence_reference`、`no_reference_time_stays_running` |
| 告警与去重 | `the_same_failure_alerts_only_once`、`the_second_failure_is_a_new_failure`、`a_stale_signal_after_takeover_is_suppressed`、`a_second_completion_is_not_emitted_twice` |
| 接管与退避 | `a_lost_executor_alerts_first_then_waits_backoff`、`backoff_grows_with_each_generation`、`backoff_is_capped_at_backoff_max`、`running_cancels_a_pending_takeover`、`exhausted_budget_escalates_urgently` |
| 不抢占与停止 | `a_live_pid_overrides_a_confirmed_exit`、`unconfirmed_exit_escalates_and_never_preempts`、`a_human_stop_is_never_taken_over`、`completion_closes_the_item_against_later_failures` |
| 证据不全会拒绝 | `a_malformed_signal_is_refused`、`another_work_item_and_a_future_generation_are_refused` |

## 历史故障回放（推断，不是真实执行）

`history/episodes.json` 由 `history_adapter.py` 从 `experiments/rec-07/history/` 推导：84 个工作项、111 条认领，其中 **11 个工作项、16 条认领**说「原 worker 已不存在」。没有账号、没有 dispatch id、没有评论文本、没有提示词。源记录**没有** pid、退出码、`result.is_error` 或进度时间戳，所以这是**对记录之所言的推断**，不是当年真的跑过一个看门狗。

两种读法（`observation_time = 2026-12-26T16:00:00Z`）：

| 11 个工作项 | `comments_only`（评论里的「已不存在」只是评论） | `host_checks`（标注：按宿主确认旧进程结束处理） |
|---|---|---|
| 告警 | 11 | 16 |
| 接管（`takeover` 事件） | **0** | **16** |
| 被接管的工作项 | 0 | **11** |
| 仅升级的工作项 | 11（全部 `exit_unconfirmed`） | 0 |
| 完成 | 0 | 0 |
| 被抑制的观测 | 10 | 0 |
| 观察到的 `max_writable_at_once` | 1 | 1 |

- **只读评论时，一次也不能接管**：没有任何信号确认旧进程结束，看门狗只能告警并升级「退出未确认」——这正是「无法确认退出只升级，不抢占」。
- **把「已不存在」当作宿主确认后，11 个工作项全部完成接管**：共 16 次（5 个工作项有两次「已不存在」→ 代次 1→2、2→3；`harness#233` 两次相隔 60s，第一次接管退避 30s、第二次 60s）。代次 1 与代次 2 各自告警一次，共 16 条告警，0 次升级。
- **无人追问的时间**：从第一次认领到最后被记录的「已不存在」声明，中位 **11.32 小时**、最长 **11.44 小时**、最短 **2.74 小时**（`harness#41`）。这是记录里第一次有人写下失败的时刻，说明当时没有看门狗主动告警。
- **上轮记录不泄密**：每一条接管携带 `carried`（15 个白名单字段，`note` 脱敏）。

历史回放明确标着 `not_execution`：这些不是真实看门狗运行。

## 隔离真实子进程（10 项，是执行而不是回放）

`real_exec.py` 在 `tempfile.mkdtemp` 的临时目录里起真实子进程，`HOME` 与 `HARNESS_HOME` 都指向该目录，不碰真实 `~/.harness`，不联网。子进程的 argv、环境、stdout/stderr 都带有提示词与凭据金丝雀。

| 检查 | 真实发生了什么 |
|---|---|
| `real_child_that_delivers_completes` | 真实子进程通过检查并退出 0 → `completed/delivery_proven`，产生一条 `completed` 事件；同一代次 `may_write` 为假 |
| `real_exit_error_alerts_notifies_and_takes_over_after_backoff` | 真实子进程退出 3 → 告警一条，真实 notify 命令收到一行 JSON（键 `alert:rec08#real:g1`）；退避 1s 后 `tick` 接管到代次 2；重启 `Watch` 加载日志键后重复观测被抑制为 `stale_generation`，日志仍是 2 条 |
| `real_exit_zero_without_delivery_is_process_dead_and_taken_over` | 真实子进程退出 0 但未交付 → `process_dead/ended_without_delivery` → 接管 |
| `real_hanging_child_is_no_progress_escalated_never_preempted` | 真实子进程挂起 2.2s 无进展 → `no_progress`，升级 `process_still_alive`，进程仍存活、`tick` 不接管、代次仍为 1 |
| `real_unconfirmed_exit_escalates_and_never_preempts` | 宿主无法观测 pid 与退出状态 → 升级 `exit_unconfirmed`，不排接管 |
| `real_takeover_carries_previous_record_and_only_new_generation_writes` | 真实子进程用 `flock` 持写锁，**存活时**第二写者被 OS 拒绝；被 `SIGKILL` 后锁释放，确认退出 → 接管，`carried` 是代次 1 的记录（`exit_code: null`，无信号退出码），代次 1 不可写、代次 2 可写；代次 2 真实子进程交付完成 |
| `real_budget_exhausted_escalates_and_starts_no_third_generation` | `max_generations=2`：第二个真实子进程同样退出 3 → 紧急升级 `budget_exhausted`，真实计数文件停在 2 代 |
| `real_human_stopped_child_is_escalated_not_taken_over` | 真实子进程被 `SIGTERM` 停止且标 `explicit_stop` → 升级 `human_stopped`，不接管 |
| `real_child_prompt_and_credentials_never_leak` | 子进程确实把金丝雀打到 stdout/stderr；事件日志与 notify 载荷里 0 泄漏，告警正文含 `[redacted]` |
| `real_event_log_deduplicates_the_same_failure_across_restarts` | 同一失败写三次（含重启加载日志键）→ 日志只有 1 行 |

真实子进程检查用短策略（`stall_after=2s`、`backoff_base=1s`、`backoff_max=4s`），走同一份 `liveness.py` 代码路径；不读真实模型 API、不发真实通知。

## 复现

```sh
sh experiments/rec-08/replay.sh
```

末行可断言：

```text
rec08-replay-ok tests=88/88 cases=33/33 taken_over=16 escalated=11 parallel_writes=0 leaked=0 real_child_checks=10/10 determinism=ok
```

`taken_over=16`、`escalated=11` 是两种历史读法的结果（`host_checks` 接管 16 次、`comments_only` 升级 11 次），`cases=33/33` 是合成反例，`real_child_checks=10/10` 是隔离真实子进程执行；三者互不混入。

单独运行：

```sh
python3 -B experiments/rec-08/tests/test_rec08.py   # 88 项测试（1 项在 replay.sh 内跳过以避免递归）
python3 -B experiments/rec-08/real_exec.py           # 10 项真实子进程检查
python3 -B experiments/rec-08/replay.py              # 对照已提交结果，不写文件
python3 -B experiments/rec-08/history_adapter.py     # 从 rec-07 历史重新推导 history/episodes.json
cd rust && cargo test --locked --test rec_08         # 接入 make verify：Python 全套 + 回放 + Rust/Python 对拍
```

## 产物

| 路径 | 内容 |
|---|---|
| `protocol.json` | 冻结协议：状态、优先级、判定顺序、策略、事件、脱敏、来源区分、集成边界、不保证什么 |
| `liveness.py` | 参考实现：`classify`、`Watch`、`EventLog`、`redact`、`carried_record`、`notify_payload` |
| `synthetic.py` | 33 个合成反例（信号、时刻、期望） |
| `history_adapter.py` / `history/episodes.json` | 从 rec-07 脱敏历史推导的 11 个故障工作项（真实、脱敏） |
| `replay.py` / `replay.sh` | 回放合成与历史、确定性、泄漏与并行写审计；一条命令，末行可断言 |
| `real_exec.py` | 10 项隔离真实子进程执行检查 |
| `tests/test_rec08.py` | 88 项自动测试 |
| `results/` | 一次真实运行的产物：`synthetic.json`、`history-replay.json`、`decision.json` |
| `../../rust/src/liveness.rs` | 纯 Rust 分类器、退避/预算/写权限/脱敏镜像（含 11 个单元测试） |
| `../../rust/tests/rec_08.rs` | 接入 `make verify`；Rust 与 Python 逐信号对拍 |

## 限制与未做

- **不改产品命令**：`harness` 的 lane、hook、notify、ask 行为未动；宿主负责 pid 与启动时间校验、wait 状态收集、交付证明测量、原子代次校验与事件日志持久化（`protocol.json` 的 `integration_boundaries`）。看门狗本身不杀进程，只告警、升级、排定接管。
- **历史记录没有进程级信号**：不能用它验证 pid 死亡或 `result.is_error`；这两种只在合成反例与真实子进程检查里验证。历史回放验证的是**决策**：只读评论不能接管、标注为宿主确认后才能接管。
- **`Watch` 不替宿主决定「交付证明」**：它相信 `delivered` / `checks_passed` / lane `done`，这些必须由宿主真实测得；一个把 `checks_passed` 谎报为真的宿主无法被看门狗识破。
- **真实子进程不跑真实模型或 CI**：`real_exec.py` 用短策略与脚本替身子进程验证 pid 存活、wait 状态、写锁、事件日志与 notify；不调用 Claude Code、不联网。
- **告警通道只有一个**：`notify_payload` 与仓库 `notify.rs` 的 JSON 事件形状对齐，但这是实验里的 Python 实现，未接到真实 `[notify] command` 配置的代码路径上。
- **当前观测快照固定**：历史回放时刻为 `2026-12-26T16:00:00Z`；源历史更新后需重跑 `history_adapter.py` 并重新生成结果。
