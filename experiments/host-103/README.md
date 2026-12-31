# HOST-103 · 按压力、优先级与父预算调度（issue #103）

**结论先行。** 在真实 `harness resource run` 之上增加四类调度规则，并用确定性模拟器重放竞争轨迹：压力级别带迟滞（连续两次采样才变化，且受冷却窗口限制），突发轨迹里 6 个交互探测的 p95 等待从 FIFO/无策略基线的 **950 ms** 降到 **10 ms**，全部 16 个任务都在策略下获准；压力尖峰轨迹只发生 **2** 次级别变化（`ok → critical → ok`），单次尖峰不翻转准入；饥饿轨迹中低优先级任务在老化下等待 **2600 ms**（关闭老化 **4000 ms**）；父扇出轨迹把同一父的重型持有者限制在 2 个槽位，而另一个父的任务只等待 **10 ms**；死亡等待者被移出队列，不阻塞其后的任务。

所有数字来自 `sim.py` 的确定性离散事件模拟（与 `rust/src/commands/resource.rs` 的规则一致），不是模型或网络调用；Rust 集成测试和 `test_host103.py` 的二进制部分用夹具压力文件在临时 `HARNESS_HOME` 中验证真实二进制行为。

## 复现

```sh
sh experiments/host-103/replay.sh
python3 experiments/host-103/sim.py            # 人类可读的对比表
python3 experiments/host-103/sim.py --json     # 机器可读报告（schema harness.host103.replay/v1）
python3 experiments/host-103/tests/test_host103.py
```

`replay.sh` 末行可断言：
`host103-replay-ok tests=22/22 interactive_p95_ms=10 fifo_interactive_p95_ms=950 max_wait_ms=1800 pressure_changes=2 low_wait_ms=2600`。
`rust/tests/host_103.rs` 在 `make verify` 中运行同一套测试与回放，并把 cargo 构建的真实二进制经 `HARNESS_BIN` 传给夹具校验。全部离线、只用标准库、兼容 Python 3.9，绝不触碰真实 `~/.harness`。

## 模拟器镜像的规则（与 Rust 实现对应）

| 规则 | 模拟器（`sim.py`） | Rust（`resource.rs`） |
| --- | --- | --- |
| 压力级别与迟滞 | `Pressure.observe`：连续 `samples`（默认 2）次相同的新原始级别且距上次变化 ≥ `cooldown_ms`（默认 2000 ms）才切换 | `observe_pressure`，状态存于 `resources-v1/pressure.json`，记录 `changed_at`/`changed_ms`/`changes`/`pending` |
| 重型上限 | `heavy_limit(slots, level)`：`ok` = `slots`，`elevated` = `slots-1`，`critical` = 0，单槽恒为 1 | 同名的 `heavy_limit` |
| 交互保留 | 在 `slots` 个重型槽位之外追加 `reserve` 个交互专用槽位（单槽 0，默认 1，总数 ≤ 64）；交互任务可用任意空闲槽位，排序在任何重型等待者之前，且不计入重型上限 | `config()` 的 `reserve`；`acquire` 中 `total = slots + reserve`，交互任务取 `free_any` |
| 优先级与老化 | `score = base + waited_s × aging_per_sec`，base：interactive 300、normal 200、low 100；不符合者跳过而非阻塞 | `effective_priority` / `compare_waiters` / 准入循环中的 `continue` |
| 压力压住的有界等待 | 等待 ≥ `pressure_hold_ms` 且重型持有者低于 `slots` 时仍准入 | `overdue && heavy_holders < slots` |
| 父预算 | 同一父的重型持有者 ≥ `parent_slots` 时跳过其子任务，其他父的任务不受阻 | `parent_holds` 检查 |
| 死亡等待者 | 在 `deaths` 时刻标记，随后移除，永不被准入 | `pid_alive`（Linux `/proc/<pid>/stat` 的 `Z`/`X`，否则 `kill(pid, 0)`） |
| 无策略基线 | `policy="fifo"`：纯到达顺序、无保留位、无优先级/老化/压力 | 不适用（基线用于对照） |

## 五条竞争轨迹与结果

| 轨迹 | 场景 | 策略 | FIFO / 无策略基线 |
| --- | --- | --- | --- |
| `burst` | 10 个重型任务同时到达，6 个交互探测每 150 ms 到达；2 个重型槽位 + 1 个交互保留槽位 | 交互 p95 **10 ms**，重型最大等待 880 ms，全部 16/16 获准，重型持有者 ≤ 2、总持有者 ≤ 3 | 交互 p95 **950 ms**，最大等待 950 ms，2 个重型占满 |
| `spike` | 6 个重型任务 t=1000..1500 ms 到达；300 ms 单次 critical 采样（400 ms 回到 ok）；800–2600 ms 持续 critical；3400/3600/3800 ms 恢复 ok；2 槽位、无保留 | 级别变化 **2** 次：t=1000 `ok→critical`、t=3600 `critical→ok`；单次尖峰被忽略；6/6 获准，最长等待 3000 ms（有界等待 5000 ms） | — |
| `starvation` | 1 个 low 任务 t=0，随后 20 个 normal 任务每 80 ms 到达；单槽；aging 100/s | low 等待 **2600 ms**，21/21 获准 | 无老化时 low 等待 **4000 ms** |
| `fanout` | 父 `P-fan` 在 t=0 起 4 个重型子任务；`P-other` 在 t=10 ms 起 1 个；4 槽位、父预算 2 | `P-fan` 最多同时 2 个重型持有者，`P-other` 只等 **10 ms**，5/5 获准 | — |
| `dead_waiter` | 单槽被 `holder-0` 占用；交互等待者 `doomed` 在 120 ms 死亡；`after-0` 400 ms 到达 | 丢弃 1 个死亡等待者，`after-0` 在 600 ms 获准，2/3 获准（`doomed` 永不运行） | — |

**有界等待**：每条轨迹中策略下所有非死亡任务都被准入；`spike` 轨迹最长等待 3000 ms（持续 critical 下等待到恢复 + 有界等待规则），`burst` 重型最长 880 ms，`starvation` 最长 2600 ms。FIFO 基线在突发轨迹上因为交互探测排在重型后面 p95 达到 950 ms。
**无振荡**：迟滞要求连续 2 次相同采样且受冷却窗口约束；`spike` 轨迹恰有 2 次级别变化。`test_flapping_input_does_not_oscillate_admission` 中原始信号每次采样交替 critical/ok 持续 40 次，级别变化为 0。
**更好的交互 p95**：`burst` 轨迹 10 ms vs 950 ms（约 95 倍）。

## 文件

| 文件 | 内容 |
| --- | --- |
| `sim.py` | 确定性模拟器、五条轨迹、`run_all()` 报告与 `--json` 输出 |
| `tests/test_host103.py` | 22 个测试：压力与迟滞（6）、交互保留与 p95（2）、优先级与老化/有界等待（4）、父预算（3）、死亡等待者（1）、回放确定性/汇总（2）、真实二进制夹具与帮助校验（2） |
| `replay.sh` | 一条命令跑测试与模拟器，打印可断言末行 |
| `../../rust/tests/host_103.rs` | 在 `make verify` 中运行测试与回放，并断言 p95 与级别变化数 |
| `../../rust/tests/resources.rs` | 新增 8 个真实二进制集成测试（压力夹具与迟滞、elevated/critical 降低重型准入且不杀任务、有界压力等待、交互保留、优先级排序、老化、父预算、死亡等待者） |

## 局限（哪些是模拟、哪些是真实二进制）

- **模拟器验证规则与轨迹**：`sim.py` 是离散事件模型，不运行真实进程；真实二进制由 `rust/tests/resources.rs` 在临时 home 中用 `HARNESS_RESOURCE_PRESSURE_FILE` 夹具和真实 `sh` 子进程验证。
- **没有真实主机压力源被操纵**：测试不制造真实的 macOS 内存压力或 Linux PSI 峰值；macOS 路径由单元测试覆盖解析与阈值规则，Linux 路径由代码中的 PSI/cgroup 读取实现，CI 在 Linux 上运行真实 `resource status` 仍走真实读数（夹具只用于测试）。
- **压力是观测而非配额**：macOS 仅凭已用交换空间不能反映当前压力；容器内 Linux `/proc/pressure` 可能描述宿主机；同一账户恶意进程不在信任模型内。
- **Node 基准未改**：`scripts/resource-bench.py` 默认路径（`resource run --` 无新标志）行为兼容：`HARNESS_RESOURCE_SLOTS=2` 仍是 2 个重型槽位，`ok` 压力下重型并发上限为 2，满足 `peak <= slots` 断言；交互保留槽位是额外的，不会被重型任务占用。

## Workspace budgets (#538)

Run `python3 -B experiments/host-103/workspace.py` for a deterministic
millisecond replay and `python3 -B -m unittest discover -s experiments/host-103 -p test_workspace.py`
for pressure, watcher and disk checks. No product admission settings change.

Each job occupies one host slot through preparation and build. Direct starts
every job on arrival. Fixed uses host FIFO. Adaptive also enforces per-project
shares, keeping HOST-103 pressure holds and aging. At low pressure two or more
prior samples can promote work predicted to take at most 100 ms. Missing
samples keep the ordinary order. Prediction error is actual minus predicted.
The model holds durations constant and cannot estimate contention speedups.
In the example the short job waits 600 ms under FIFO and zero under adaptive,
but the project cap increases total time from 600 ms direct to 1000 ms adaptive.
Sustained critical pressure can delay even short jobs by the 5000 ms hold.

The local service fixture uses one coordinator per service, with nested
references per owner. The last release stops its child. Preview reports
retention reasons and allocated bytes. Apply only truncates an anonymous
scratch file after the service has stopped and Git confirms a clean checkout.
Released bytes are the decrease in allocated blocks on that file, not host
free-space estimates. This fixture neither removes worktrees nor manages
shared mounts or cross-process leases.
