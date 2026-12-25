# HOST-138 · 自适应前台准入与 P1-2 合并后的复测（issue #138）

**结论先行。** 在 current main（`f10fc83`，v0.2.8 之后、含 PR #139 的自适应准入与 PR #166 的 P1-2 压力/优先级/父预算）上复核：自适应准入确实尊重 CPU 负载、内存压力和显式上限（`HARNESS_RESOURCE_SLOTS`/`HARNESS_RESOURCE_JOBS` 作为上限），fixed 模式保留为默认 2 槽 × 2 worker，`--adaptive` 与 P1-2 一起生效。Mac arm64（14 逻辑核，Node 26.10.0）与两台 4 核 Linux VPS（x86_64，Node 22.22.2）各 12 轮、六种模式顺序轮换（每 6 轮遍历 6 种排列：三种顺序及其反向）的中位整批耗时：

| 主机 | Direct（8 worker） | Fixed（2 槽 × 2） | Adaptive | 自适应胜固定（12 轮） | 输出 sha256（各代理/模式一致） |
| --- | ---: | ---: | ---: | ---: | --- |
| Mac arm64，14 逻辑核，Node 26.10.0 | 0.233 s | 0.471 s | 0.394 s | 9/12 | `2e97fe859f1da8db5ca5bbcb8cda1ea4f3fe94a98d8875b06aad47c3612bcc5c` |
| Linux VPS `s4`，4 核，Node 22.22.2 | 2.799 s | 1.155 s | 0.707 s | 12/12 | `0abe558f5139e124e663a3212245ff46c1e91607442ae25cd191e1a9b917b8a8` |
| Linux VPS `s5`，4 核，Node 22.22.2（独立复跑） | 3.771 s | 1.669 s | 0.922 s | 12/12 | `0abe558f5139e124e663a3212245ff46c1e91607442ae25cd191e1a9b917b8a8` |

Linux 上 adaptive 比 fixed 快 1.63×（`s4`）和 1.81×（`s5`），比 direct 快 3.96×/4.09×；Mac 上 adaptive 比 fixed 快 1.20×（9/12 轮胜出），但仍慢于 direct（0.59×，12 轮只赢 1 轮），因为这台共享 Mac 的背景负载很高（运行期间 14 核上的 1 分钟负载 13–21，三轮时冲到 56）且内存压力处于 warning（vm pressure level 2）。单 worker 对照（六轮，四组都用 1 个 worker，fixed 用 4 槽）显示：减少内层并发是主要收益，固定预算在 Mac 上仍受背景负载影响（direct/fixed/adaptive 0.347/0.717/0.852 s），Linux 上三组接近（`s4` 0.456/0.562/0.545 s，`s5` 0.600/0.618/0.724 s）。

**产品代码无需修改。** 验收项①②③ 已由现有实现满足，本次 PR 只新增一个集成测试（`adaptive_ceilings_cap_slots_and_workers_and_keep_fixed_defaults`，补齐「显式上限限制 adaptive 槽位与 worker」以及「压力叠加在显式上限之上」的覆盖）、实验记录、文档和 CHANGELOG。

## 验收对照（issue #138 的每一条）

| issue #138 验收项 | 实现位置 | 证据 |
| --- | --- | --- |
| 自适应准入尊重 CPU（可用并行度、1 分钟负载：≥2×CPU 容量减半向上取整，≥1×CPU 不分配内层 worker） | `rust/src/commands/resource.rs` 的 `plan`、`sample_plan`、`acquire`（每 250 ms 重采样）；单元测试 `budgets_respond_to_pressure_and_never_stop_progress` | `cargo test -p harness --lib adaptive_tests`；`rust/tests/resources.rs` 新增测试验证默认计划下 4 个并发 adaptive 不超过 4 槽 |
| 尊重内存压力（macOS 压力级别 → 8/4/1 槽；Linux MemAvailable 与可见 cgroup 剩余 → 预留 512 MiB 后每 512 MiB 一槽，未知为 2） | `memory_slots()`（Linux / macOS 两个实现）、`plan` 中的 `memory_slots < capacity.min(8)` 降为单 worker | `budgets_respond_to_pressure_and_never_stop_progress`；`vps-jyfh` 运行期间无 cgroup `memory.max`、MemAvailable 5.6 GiB → 8 槽上限内按 CPU 取 4 槽 |
| 尊重显式上限（`HARNESS_RESOURCE_SLOTS`/`HARNESS_RESOURCE_JOBS` 在自适应模式下是上限） | `config(adaptive)`（默认 8）、`cmd_run` 的 `ceiling`、`plan` 的 `.min(ceiling.slots)` / `.min(ceiling.jobs)` | 新增测试 `adaptive_ceilings_cap_slots_and_workers_and_keep_fixed_defaults`：`SLOTS=1 JOBS=1` → 1 槽 1 worker；`SLOTS=2` 下 4 个并发 adaptive 最多 2 个同时运行；`JOBS=1` 永远 1 worker；`SLOTS=8` 默认不超过 8 |
| 保留 fixed 模式作对照（默认 2 槽 × 2 worker） | `config(false)` 默认 2、`jobs` 默认 2；`acquire` 在 `adaptive=false` 时直接用 `ceiling` | 同测试末尾：不设任何变量时 `resource run --` 得到 2 槽 2 worker；基准 `fixed` 组 12/12 轮 `slot_limits=[2,2,2,2]`、`workers_per_build=2` |
| 与 P1-2 合并后仍生效（压力/迟滞/优先级/交互保留/父预算） | `acquire` 中 `pressure_ok = heavy_holders < heavy_limit(cfg.slots, &level).min(slots) \|\| …`、`parent_holds`、`compare_waiters` | 既有测试 `an_adaptive_job_still_queues_under_pressure_and_keeps_its_priority` 通过（critical 压力下 low 优先级 adaptive 等待 ≥1 s，interactive 不等待）；新测试在 elevated 压力下两个槽被一个 holder 占据时第二个 adaptive 等待，恢复 ok 后获准；父预算 `HARNESS_RESOURCE_PARENT_SLOTS=1` 下同父第二个 adaptive 等待到第一个释放，其他父不受阻（实测 probe，见下） |
| 用四个代理、两个包、平衡模式顺序在 Mac 与 Linux VPS 上对比 direct/fixed/adaptive，不使用 hosted runner | `scripts/resource-bench.py --agents 4 --packages 2 --rounds 12 --compare-adaptive` | `results/mac-2026-12-24.json`、`results/linux-vps-2026-12-24.json`、`results/linux-vps-s5-2026-12-24.json`；`tests/check_results.py` 离线校验所有顺序与中位数 |
| 报告端到端时间、启动与排队成本、CPU、内存、输出等价；记录回退与局限 | 本 README 下表 + `docs/host-resources.md` 自适应节 | 结果文件的 `summary.modes` 逐字段由 `check_results.py` 从原始行重算比对 |

## 测量方法与主机事实

- **命令**（主测）：`python3 scripts/resource-bench.py <binary> --agents 4 --packages 2 --rounds 12 --compare-adaptive`；**单 worker 对照**：同上加 `--workers 1 --baseline-workers 1 --slots 4 --rounds 6`（`--workers`/`--slots` 只作用于 fixed 组，adaptive 不受影响）。
- **负载形态**：每个代理一个独立 worktree 与固定子模块；每个包用 Node `worker_threads` 压缩 16 个生成的 JS 文件，每构建 2 个包；Direct 每构建 8 worker，Fixed 2 槽 × 2 worker，Adaptive 在自己的上限内采样（本机上限 8 槽；实际 Mac 选 4 槽 × 1 worker，`s4` 6 轮 4 槽 + 6 轮 2 槽，`s5` 4 轮 4 槽 + 8 轮 2 槽，均为 1 worker）。
- **指标**：端到端为四个代理从启动到全部结束的单调时钟秒数；启动成本 `launch_to_script_ms`（提交到脚本入口的墙钟，含进程启动与监督进程准备）；排队成本 `admission_ms`（截至获得槽位锁）；CPU 为各 Node 进程 user+system 秒之和（不含监督进程）；内存为每进程峰值 RSS 的批内中位数再跨轮取中位数；输出一致性为所有代理、所有模式产物拼接后的 SHA-256（不同则脚本报错）。
- **二进制**：Mac `target/debug/harness`，sha256 `a068200999f9db4c2e9159d0e09d84ff499fa2bd0a140516a7209219d383c264`，版本输出 harness 0.2.8，源提交 `f10fc8346bd8794f6eed5dfd1562f8e6476f42fb`，cargo/rustc 1.96.0。Linux VPS 二进制 `4cab1d3872dbe56e0a392256f7aacc6fbd6cd7f54bdfb3c86d460c5b4cd91c1c`，版本输出 harness 0.2.8，在同一提交的源码上于 `uat` 主机用临时 rustc 1.101.0（`cargo build --locked`）构建并复制到 `s4`/`s5`；两端代码相同（`origin/main` 当日为 `f10fc83`）。
- **主机**：
  - Mac：Apple M4 Pro，14 逻辑核，48 GiB，macOS 27.4 / Darwin 27.4.0，Node v26.10.0，Python 3.9.6，git 2.54.0。共享机器：其他会话在跑 Rust 测试、Go 构建、headless Chromium、Defender 扫描；主测前后 1 分钟负载 13.33→19.96（14 核），swap 已用 8108/9216 MiB，内存空闲 47%→48%，`kern.memorystatus_vm_pressure_level=2`（warning）。此前同一命令在负载 17.66→56.08 时跑过一轮（结果保存在 `earlier_run_heavy_load`，未作为主表：fixed 0.608 s、adaptive 0.442 s、direct 0.283 s，adaptive 仍 9/12 胜 fixed）。
  - Linux `s4`（`vps-jyfh`）：Ubuntu 24.04 LTS，Linux 6.8.0-142-generic，x86_64，4 核（Intel Xeon E3-12xx v2），7.9 GiB 内存，Node v22.22.2，Python 3.12.3，git 2.43.0。静默主机：运行前后负载 0.21→6.05（后者为基准自身进程），MemAvailable 5643→5639 MiB，无可见 cgroup `memory.max`，PSI cpu 0.40→6.67、io 0.00、memory 0.00；后台服务占用 <10% CPU。
  - Linux `s5`：同一 VPS 集群第二台，Linux 6.8.0-146-generic，4 核，7.9 GiB，Node v22.22.2。运行前后负载 0.82→8.89（自身进程），MemAvailable 3533→3461 MiB，PSI cpu 4.17→53.69、io 1.81→1.29、memory 0.05→0.36；小量后台服务（minio、goweb）约占 20% 单核。`s4`、`s5` 是两个独立 4 核 VPS；`uat` 在测量时段有他人在跑 Go 编译与测试（负载 3–8，PSI io 40–70），未用于主表。

## 测量结果（2026-12-24，current main 构建的 v0.2.8 二进制）

### 主测：12 轮，4 代理 × 2 包

**Mac arm64，14 逻辑核，Node 26.10.0**（`results/mac-2026-12-24.json`）

| 模式 | 中位耗时 | 吞吐（构建/秒） | 相对 direct | 启动 ms | 排队 ms | Node CPU 秒 | 每进程峰值 RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Direct（8 worker） | 0.233 s | 17.18 | 1.00× | 98.0 | 0.0 | 1.442 | 111.2 |
| Fixed（2 槽 × 2 worker） | 0.471 s | 8.49 | 0.49× | 243.5 | 126.0 | 0.904 | 67.2 |
| Adaptive | 0.394 s | 10.16 | 0.59× | 219.0 | 87.5 | 0.735 | 57.6 |

`direct>fixed` 的吞吐为 0.49×；adaptive 相对 fixed 为 1.20×。Mac 上 direct 最快（14 核跑 4 个 8 worker 的构建，主线程池开销被多核吸收），adaptive 通过减少内层 worker 把 Node CPU 从 1.442 s 降到 0.735 s、峰值 RSS 从 111.2 MiB 降到 57.6 MiB，并胜过 fixed，但在高背景负载下仍不及 direct。`mac-2026-12-24 bench wins: adaptive>fixed 9/12, adaptive>direct 1/12, fixed>direct 0/12`。

**Linux VPS `s4`，4 核，Node 22.22.2**（`results/linux-vps-2026-12-24.json`）

| 模式 | 中位耗时 | 吞吐（构建/秒） | 相对 direct | 启动 ms | 排队 ms | Node CPU 秒 | 每进程峰值 RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Direct（8 worker） | 2.799 s | 1.43 | 1.00× | 71.5 | 0.0 | 10.589 | 137.9 |
| Fixed（2 槽 × 2 worker） | 1.155 s | 3.46 | 2.42× | 597.5 | 512.5 | 3.637 | 76.5 |
| Adaptive | 0.707 s | 5.66 | 3.96× | 136.0 | 52.0 | 1.529 | 59.0 |

Adaptive 相对 fixed 1.63×，相对 direct 3.96×；启动+排队成本从 fixed 的 597.5+512.5 ms 降到 136.0+52.0 ms；Node CPU 从 10.589 s 降到 1.529 s；峰值 RSS 从 137.9 MiB 降到 59.0 MiB。`linux-vps-2026-12-24 bench wins: adaptive>fixed 12/12, adaptive>direct 12/12, fixed>direct 12/12`。

**Linux VPS `s5`，4 核，Node 22.22.2（独立复跑）**（`results/linux-vps-s5-2026-12-24.json`）

| 模式 | 中位耗时 | 吞吐（构建/秒） | 相对 direct | 启动 ms | 排队 ms | Node CPU 秒 | 每进程峰值 RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Direct（8 worker） | 3.771 s | 1.06 | 1.00× | 81.0 | 0.0 | 13.133 | 127.8 |
| Fixed（2 槽 × 2 worker） | 1.669 s | 2.40 | 2.26× | 683.5 | 595.0 | 4.408 | 74.9 |
| Adaptive | 0.922 s | 4.34 | 4.09× | 165.0 | 5.5 | 1.695 | 57.7 |

与 `s4` 结论一致：adaptive 相对 fixed 1.81×，相对 direct 4.09×，Node CPU 13.133→1.695 s，峰值 RSS 127.8→57.7 MiB。`linux-vps-s5-2026-12-24 bench wins: adaptive>fixed 12/12, adaptive>direct 12/12, fixed>direct 12/12`。

### 单 worker 对照：6 轮，四组都用 1 worker，fixed 用 4 槽

把 direct 也限制为每构建 1 个 worker（去掉内层并行这一变量）后：

| 主机 | Direct 1 worker | Fixed 4 槽 × 1 | Adaptive | 胜场 |
| --- | ---: | ---: | ---: | --- |
| Mac arm64（`mac-2026-12-24.json`） | 0.347 s | 0.717 s | 0.852 s | adaptive>fixed 2/6, adaptive>direct 1/6, fixed>direct 0/6 |
| Linux `s4`（`linux-vps-2026-12-24.json`） | 0.456 s | 0.562 s | 0.545 s | adaptive>fixed 4/6, adaptive>direct 2/6, fixed>direct 1/6 |
| Linux `s5`（`linux-vps-s5-2026-12-24.json`） | 0.600 s | 0.618 s | 0.724 s | adaptive>fixed 2/6, adaptive>direct 2/6, fixed>direct 3/6 |

直跑也改单 worker 后，各模式差距主要来自启动/排队与背景负载：Linux 上三组在 0.46–0.60 s（`s4`）或 0.60–0.72 s（`s5`）之间，adaptive 的排队中位数只有 4 ms；Mac 上 direct 仍最快（0.347 s vs 0.717/0.852 s），说明该机 background 负载下内层 worker 不是唯一变量，且监督进程的启动与排队成本（Mac 约 180–460 ms）在短构建上占比大。

- `mac-2026-12-24 control wins: adaptive>fixed 2/6, adaptive>direct 1/6, fixed>direct 0/6`
- `linux-vps-2026-12-24 control wins: adaptive>fixed 4/6, adaptive>direct 2/6, fixed>direct 1/6`
- `linux-vps-s5-2026-12-24 control wins: adaptive>fixed 2/6, adaptive>direct 2/6, fixed>direct 3/6`

### 输出一致性

三份结果文件里，`bench` 与 `control` 的全部 12×3 / 6×3 轮、每个轮次四个代理的产物 SHA-256 各自唯一且等于 `summary.sha256`（Mac `2e97fe85…`，两台 Linux 均 `0abe558f…`；跨主机不同是因为 Node 版本不同）。`scripts/resource-bench.py` 在任何代理产物不一致时会直接报错。

## 与 P1-2 合并行为的实测核验

- **压力**：`HARNESS_RESOURCE_PRESSURE_FILE` 夹具 + `HARNESS_RESOURCE_SLOTS=2` 下，elevated 压力使 `heavy_limit` 从 2 降为 1；一个 holder 占用时第二个 heavy adaptive 等待，恢复 ok 后立即获准（`adaptive_ceilings_cap_slots_and_workers_and_keep_fixed_defaults` 与既有 `an_adaptive_job_still_queues_under_pressure_and_keeps_its_priority`：critical 下 low 优先级 adaptive 等待 ≥1 s，interactive 不等待）。
- **父预算**：`HARNESS_RESOURCE_SLOTS=4 HARNESS_RESOURCE_PARENT_SLOTS=1`，同父 `P-fan` 的第一个 adaptive 持有槽后，第二个 `P-fan` 的 adaptive 等待约 1.3 s 直到释放（`adm=1291`），另一父 `P-other` 不受阻立即运行（手工 probe，Mac 二进制）。
- **上限与压力叠加**：`SLOTS=1` 时第二个 adaptive 等待第一个释放（`adm=835`，手工 probe）；`SLOTS=2 JOBS=1` 时强制 1 worker；新增集成测试把这三类写入 `make verify`。
- **fixed 不受影响**：不设 `HARNESS_RESOURCE_SLOTS`/`HARNESS_RESOURCE_JOBS` 时 `harness resource run`（fixed 默认路径）为 2 槽 2 worker；P1-2 的压力/优先级/父预算既有测试全部通过。

## 可复现

```sh
# 离线校验已提交结果（make verify 内运行）
python3 -B experiments/host-138/tests/check_results.py
# 在当前机器重跑 3 轮（replay.sh 末行可断言；完整 12 轮见下）
sh experiments/host-138/replay.sh
# 完整主测与对照（手工，约数分钟；不要在忙碌主机上作为门禁）
python3 scripts/resource-bench.py target/debug/harness --agents 4 --packages 2 --rounds 12 --compare-adaptive
python3 scripts/resource-bench.py target/debug/harness --agents 4 --packages 2 --rounds 6 --compare-adaptive --workers 1 --baseline-workers 1 --slots 4
```

`replay.sh` 在临时目录重建 4 个工作树与固定子模块，用 `target/debug/harness`（或 `HARNESS_BIN`）跑 3 轮 direct/fixed/adaptive，校验每轮产物哈希一致与三模式齐全，末行打印：
`host-138-replay-ok agents=4 packages=2 rounds=3 modes=baseline,fixed,adaptive sha=<短哈希> adaptive_wins=<n>/3`。
默认只跑 `check_results.py` 作为 `make verify` 的一部分（`rust/tests/host_138.rs`）；`HOST138_REPLAY=1` 时才在测试里额外运行 `replay.sh`，完整 12 轮测量是手工/可选的，不进入 `make verify`，避免在共享机器上成为易波动门禁。

## 回退与局限

- **合成负载**：脚本只压缩生成的 JS 文件，不代表真实 Vite/Next/pnpm 构建、依赖安装或完整 CI；真实项目需要按同样方法在自己的机器上复测。
- **背景负载**：Mac 是共享机器，负载 13–56、swap 已用 8 GiB、内存压力 warning，12 轮中个别轮次被外部进程拖慢（如 adaptive 最大 0.606 s、fixed 最大 0.636 s）；Linux `s5` 运行中 PSI cpu 峰值 53.69（有后台服务）；`uat` 因他人 Go 编译未用。结果只声称当前主机与当前时段的对比。
- **Node 版本不同**：Mac 是 Node 26.10.0（新），VPS 是 Node 22.22.2；2026-12-23 表的 VPS 是 Node 24。不同 Node 和压缩库版本会产生不同输出字节，跨主机吞吐不能直接比较绝对值，只能各自主机内部比较。
- **手调 fixed 可能胜出**：单 worker 对照显示，只要 fixed 也降到 1 worker、给足槽位，它与 adaptive 的差距很小（Linux `s4` 0.562 vs 0.545 s）；adaptive 的价值在于无需为每台机器/负载手调，并且同时降低 CPU 与峰值 RSS。
- **12 轮不能隔离全部因素**：模式顺序已平衡（每 6 轮遍历 6 种排列：三种顺序及其反向），但背景负载随时间漂移、Linux 上 adaptive 选 4 槽还是 2 槽取决于采样时刻的 1 分钟负载（`s4` 6/12 轮 4 槽、6/12 轮 2 槽），无法完全归因。
- **启发式**：`memory_slots` 按 512 MiB 估算每个构建，嵌套配额、异构任务、滞后负载都会让估算失真；显式 `HARNESS_RESOURCE_SLOTS`/`HARNESS_RESOURCE_JOBS` 永远优先。已运行的 holder 不被抢占，缩容只限制新槽位编号。
- **未做的事**：没有在 hosted runner 上跑（issue 明确要求）；没有改产品代码；没有合并 PR 或关闭 issue。

## 文件

| 文件 | 内容 |
| --- | --- |
| `results/mac-2026-12-24.json` | Mac 主测（12 轮）+ 单 worker 对照（6 轮）原始行、summary、胜场、主机事实、二进制 sha256/版本，以及高负载时段那一轮的历史记录 |
| `results/linux-vps-2026-12-24.json` | Linux `s4`（vps-jyfh）的 12 轮主测 + 6 轮对照，同上字段 |
| `results/linux-vps-s5-2026-12-24.json` | Linux `s5` 独立复跑，同上字段 |
| `tests/check_results.py` | 离线校验：中位数/吞吐/CPU/RSS/启动/排队重算、全部顺序齐全、哈希一致、胜场复核、README 引用一致、无机器路径与邮箱 |
| `replay.sh` | 本机重跑 3 轮 direct/fixed/adaptive 并打印可断言末行 |
| `../../rust/tests/host_138.rs` | `make verify` 中运行 `check_results.py`；`HOST138_REPLAY=1` 时运行 `replay.sh` |
| `../../rust/tests/resources.rs` | 新增 `adaptive_ceilings_cap_slots_and_workers_and_keep_fixed_defaults` 集成测试 |
| `../../docs/host-resources.md` / `.zh-CN.md` | 自适应节更新为 P1-2 合并后的复测表与说明 |
