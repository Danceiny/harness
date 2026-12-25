# HOST-105 · 合并确定性验证并学习命令耗时（issue #105）

**结论先行。** 在真实 `harness` 二进制上扩展了验证证据缓存的输入、运行中合并、在线测试旁路与 p95 耗时学习：声明输入（工具链命令、依赖文件、环境变量）或脏子模块任一变化都会强制未命中，未变化时命中同一回执；同一 checkout 内两个并发 `harness verify` 只运行一次命令，另一个加入运行并引用同一证据（`joined in flight: E-…`），被杀死的产出者由等待者接管重跑，失败的产出者绝不会让等待者得到通过；标为 `live = true` 的检查每次都运行、从不缓存或合并；每个缓存键从完成的样本学习最近秩 p95（少于 20 个样本为 `unknown`，从不是 0），每次命中或加入复用计为一次避免的执行。回放末行：
`host105-replay-ok tests=18/18 misses=3 hits=4 joined=1 p95=19.0 avoided_s=19.0`。

所有数字来自 `experiments/host-105/` 对真实二进制的离线运行（临时 `HARNESS_HOME`、本地临时 git 仓库与子模块，无网络、无模型调用，绝不触碰真实 `~/.harness`）。其中 p95 的样本列表是手工核对过的夹具（20 个样本 1..20 → 最近秩 rank = ceil(0.95 × 20) = 19 → 19.0 秒），写入该检出的 `dod-costs.json` 以便回放快速、确定；产品自己记录的样本（每次真实执行一个）单独列出。

## 复现

```sh
sh experiments/host-105/replay.sh
python3 experiments/host-105/tests/test_host105.py
HARNESS_BIN=target/debug/harness python3 experiments/host-105/measure.py
```

`replay.sh` 末行可断言：`host105-replay-ok tests=18/18 misses=3 hits=4 joined=1 p95=19.0 avoided_s=19.0`。
`rust/tests/host_105.rs` 在 `make verify` 中运行同一套测试与回放，并把 cargo 构建的真实二进制经 `HARNESS_BIN` 传进去。全部离线、只用标准库、兼容 Python 3.9。

## 改了什么（产品代码）

| 位置 | 内容 |
| --- | --- |
| `rust/src/config.rs` | `[[gates.input]]`（`kind = command\|toolchain\|file\|env`，`value`）；`[[dod.item]] live` 与 `[[gates.part]] live`（默认 false，保持 TOML 形状不变） |
| `rust/src/verif_cache.rs`（新） | 输入摘要（`inputs`：命令 stdout+退出码、文件内容或显式 `absent`、环境变量值或 `unset`、像密钥的名字忽略；失败命令为 `unknown` 并禁用该轮缓存）；子模块 HEAD 与脏状态摘要；运行中声明 `join`/`release`/`publish_receipt`/等待者记录；`record_cost`/`avoided`/`p95_of`/`costs_rows`（最近 50 个样本、最近秩 p95、少于 20 个为 `unknown`） |
| `rust/src/tasks.rs` | `Evaluation` 携带 `inputs` 与 `state_dir`；`command_key`/`part_keys`/`full_content` 纳入输入（无声明时与原键逐字节一致）；`gate`/`command` 经 `join_check` 合并运行、`live` 项与 part 旁路、命中与加入计 avoided、完成执行记录 `duration_s`；`content_unwritten` 纳入输入摘要；`workspace_state_dir` 公开 |
| `rust/src/contract.rs` | `[[dod.item]]` 的 `live` 从 true 改 false 需要人批准（能被缓存了，属于放松）；`live` 不进入 `[[gates.part]]` 的既有放松判定（只有放宽才问） |
| `rust/src/commands/resource.rs`、`rust/src/cli.rs` | 只读命令 `harness resource costs [--json]`（`schema: harness.resource.costs/v1`）；重新生成 `rust/command-line.txt` |
| `rust/src/commands/work.rs` | `harness dod check` 的 `joined in flight` 行随 `cached` 行一起显示 |
| `rust/src/snapshot.rs` | `harness.resource.costs/v1` |

## 验收项与实验覆盖

| 需求 | 测试 | 断言 |
| --- | --- | --- |
| 声明的文件输入变化未命中、不变命中、缺失为独立状态 | `test_a_declared_file_change_misses_and_the_same_file_hits` | `Cargo.lock` 改动 → 运行次数 +1 且无 `cached`；还原/缺失不同键；未变命中同证据 id |
| 工具链命令输出变化未命中，失败命令视为 unknown | `test_a_toolchain_command_change_misses_and_back_hits` | 输出 v1→v2 → 未命中；回到 v1 仍命中旧回执；`exit 3` 的命令每次未命中 |
| 环境变量变化未命中；密钥类名字忽略且不落盘 | `test_a_declared_env_value_change_misses_and_secret_names_are_ignored` | `RUSTFLAGS` 变化 → 未命中；状态文件不含原始值；`MY_API_TOKEN` 变化仍命中 |
| 子模块脏改动未命中，还原后命中 | `test_a_dirty_submodule_misses_and_a_revert_hits` | 子模块内改一行 → 第二节未命中；脏状态自身命中；还原命中干净回执 |
| 无声明项目行为不变 | `test_a_project_with_no_declarations_behaves_as_before` | 首轮 `PASS verify [E-…] N.Ns`；缓存行前缀 `cached: unchanged since <at>`；24 位摘要键 |
| 两个并发等价检查只运行一次、引用同一证据 | `test_two_concurrent_verify_run_once_and_cite_the_same_evidence` | 计数 1 行；两个进程都退出 0；同一 `E-…`；等待者输出 `joined in flight` |
| 被杀死的产出者由等待者接管 | `test_a_killed_producer_is_recovered_by_the_waiter` | 杀掉产出者进程组 → 等待者退出 0，计数 2 行，无 `joined in flight` |
| 失败的产出者不会给等待者通过 | `test_a_failing_producer_never_gives_the_waiter_a_pass` | 两个进程都 `FAIL verify`、非零退出；计数 2 行 |
| 等待者不占第二个 place 槽位 | `test_a_waiter_that_pass_joins_does_not_take_a_second_place_slot` | `HARNESS_PLACE_SLOTS=1` 下仍一次运行、等待者 `joined in flight`，无死锁 |
| 在线项每次运行、非在线项缓存 | `test_a_live_dod_item_runs_every_time_while_a_cached_one_hits` | 在线项目项两次 `dod check` 跑 2 次；非在线项 1 次；任务项默认缓存 |
| 在线门禁 part 总是运行、其余 part 缓存、不写整门禁回执 | `test_a_live_gate_part_always_runs_while_other_parts_cache` | 首次跑整条门禁；之后每次 `ran livepart`、`unchanged since they passed: cachedpart, otherpart`；整条门禁只跑 1 次；改 `cached/**` 后 `ran livepart, cachedpart; unchanged since they passed: otherpart` |
| 在线项失败不被缓存掩盖 | `test_live_items_can_still_fail_and_are_not_masked_by_a_cache` | 删掉 `ok` 后第二次 `dod check` 退出 2，`FAIL  liveness`，计数 2 |
| 样本上限 50、最近秩 p95、少于 20 为 unknown、avoided 统计、JSON 形状 | `test_a_hand_checked_p95_fixture_is_read_by_the_command`、`test_p95_and_avoided_executions_are_learned_and_shown`、`test_the_command_accepts_a_dod_check_hit_and_counts_it` | 20 个样本 1..20 → `p95_s=19.0`；50 个样本 1..50 → `48.0`；19 个 → `unknown: n<20`、`p95_s=null`；命中行 `(p95 19.0s, n=20; avoided 1 runs ≈ 19.0s)`；`avoided_s=null` 当 p95 未知 |
| 加入运行也算一次避免的执行 | `test_a_joined_waiter_counts_as_an_avoided_execution` | 一次真实执行（n=1）、`hits=1`、`avoided_runs=1`、`joined=1` |
| 无样本时 `dod check` 缓存行与之前完全一致 | `test_dod_check_cached_line_is_unchanged_without_samples_and_with_no_declarations` | 去掉成本文件后命中行恰为 `cached: unchanged since <ISO>` |
| 失败从不缓存 | `test_a_failure_is_never_cached_or_joined` | 两次失败检查运行两次 |

Rust 单元测试（`rust/src/verif_cache.rs`、`rust/src/tasks.rs` 末尾新增 4 个）：`p95_is_nearest_rank_over_the_last_fifty_samples`、`secret_looking_env_names_are_refused`、`costs_cap_samples_and_count_avoided_runs`、`inputs_miss_when_a_declared_file_or_env_changes_and_hit_when_unchanged`、`declared_inputs_move_the_cache_key_and_unknown_inputs_never_hit`、`a_live_dod_item_always_runs_and_is_never_cached`、`a_live_gate_part_always_runs_and_the_whole_key_is_not_remembered`、`a_cached_hit_counts_an_avoided_execution_and_prints_the_learned_cost`。

## 文件

| 文件 | 内容 |
| --- | --- |
| `fixture.py` | 临时 `HARNESS_HOME`、测试频道 engineer、git 仓库与子模块；`git` 用干净环境（`GIT_CONFIG_GLOBAL=/dev/null`，不受本机 `submodule.recurse=true` 等影响） |
| `measure.py` | 真实二进制计数未命中/命中/加入、注入手工核对的 p95 夹具并读取 `resource costs --json`，输出 `harness.host105.replay/v1` |
| `tests/test_host105.py` | 18 个测试：输入（5）、运行中合并（4）、在线旁路（3）、成本（4）、回归（2） |
| `replay.sh` | 一条命令跑测试与测量，打印可断言末行；`scripts/rust-test.sh` 将 `host_105` 排进较慢的测试清单，使 `make verify` 尽早启动它 |
| `../../rust/tests/host_105.rs` | 在 `make verify` 中运行测试与回放，断言 `tests=18/18 misses=3 joined=1 p95=19.0` |

## 局限

- **并行与稳定性**：并发测试用“产出者先记录开始并等待 release 文件”的握手来保证重叠，在负载高的机器上等待者启动可能超过 5 秒；测试等待声明文件里的写入者标记（`waiters`）后再放行，不依赖固定睡眠。
- **失败产出者的可见性**：等待者只会在声明被无回执释放、或进程/超时过期后接管；在那之前看不到产出者的输出日志。
- **p95 夹具**：回放里的 19.0 秒/48.0 秒来自手工注入的样本列表（与产品 `p95_of` 同一最近秩规则），不是 20 次真实长跑；真实执行样本由产品自己记录，测试中可观察到 `n=1`。
- **单机、单检出**：运行中声明、回执与成本都按 checkout 存在工程师 home；跨 checkout 或跨机器不共享。
- **输入命令超时 15 秒**，输出不确定（如带时间戳的版本号）会导致每次都未命中；这类输入应改用 `file`/`env`。
