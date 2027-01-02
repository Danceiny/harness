# 多工作区主机资源管理设计

[English](host-resources.md)

P0 采用显式接入。参见[架构](architecture.zh-CN.md)和[按优先级拆分的任务](host-resource-issues.zh-CN.md)。调度单位是前台命令。代理读代码、等模型时无需占用构建槽位。目标是在交互延迟、内存压力和磁盘余量可接受时，提高每小时通过验收的任务数。

## 为什么前端子模块会放大资源竞争

父仓库的多个 worktree 共享 Git 对象，gitlink 指定子模块版本。每次初始化前端仍可能产生独立的依赖树、代码生成结果、文件监听、开发服务器和浏览器。盘点时应分别统计父工作区、已初始化子模块、嵌套包、活跃服务。只数根目录的 node_modules 容易漏算。

| 层次 | 可共享 | 应隔离或省略 |
| --- | --- | --- |
| Git | 可信的本地对象缓存 | 按需初始化到 gitlink 指定版本，核对 HEAD，报告本地改动 |
| 依赖 | 同卷且兼容的 pnpm 内容存储 | 虚拟存储链接、安装脚本产物、原生扩展和可写依赖 |
| 构建 | 输入完整匹配的不可变产物 | Vite 缓存、Next 输出、dist、TS 增量状态和生成文件 |
| 交互 | 按版本下载的浏览器 | 按任务、工作区和环境隔离端口、用户目录、Cookie、服务及监听器 |
| 验证 | 输入相同的确定性检查；联网、密钥、接口环境或有副作用的检查标记 `live = true` | 未提交或未跟踪文件、不同接口环境、敏感配置、在线和有副作用的测试 |

纯后端任务无需递归初始化前端。前端任务先核对父仓库 gitlink、子模块 HEAD 和子模块自身状态。发现冲突的本地改动时停止覆盖。使用固定的包管理器版本和冻结锁文件安装。即使命中内容缓存，也要为各工作区建立独立链接。避免跨工作区软链接整个可写依赖目录。

未来的缓存键应覆盖子模块内容及本地修改、锁文件、工作区清单、补丁、Node ABI、包管理器、操作系统、架构、libc、编译参数和相关环境。输入缺失时放弃复用。按键串行填充，完成后原子发布，处理构建中断。密钥不写入缓存键和日志。监听器排除生成目录，分别约束包并行度、测试线程和浏览器实例。保持系统安全软件策略。硬链接和写时复制可能导致目录占用重复统计，节省量以新增物理占用为准。

## 使用 P0

同一系统用户的代理使用相同的本地 HARNESS_HOME 和槽位限制。不同目录或账户各自独立。锁目录放在本机磁盘，修改上限前先等已有任务结束。初始值为两个槽位，每个任务两个工作线程，两个参数均接受 1 至 64 的整数。

```sh
export HARNESS_RESOURCE_SLOTS=2 HARNESS_RESOURCE_JOBS=2
harness resource status
harness resource run -- pnpm run build
harness resource run -- cargo test --workspace
harness resource disk --path web/node_modules --path web/dist
harness resource disk --apply
```

仅包装重型前台阶段。短检查、交互命令、常驻服务直接运行。`harness verify` 和 `harness queue run` 在门禁真正运行时先占一个整机重型槽位，再占位置槽位；缓存的通过两者都不占。已经持有槽位的嵌套调用不再占第二次。委派和普通 agent shell 不会自动被拦截，未包装的 `cargo test` 仍在这条队列之外。未接入 harness 的仓库也不会在这里排队。Cargo、Go 和 Rust 测试默认设置 CARGO_BUILD_JOBS、GOMAXPROCS、RUST_TEST_THREADS，保留已有环境覆盖和命令参数。Node 构建工具需要自行将 HARNESS_RESOURCE_JOBS 映射到线程设置。这里没有内核级 CPU 或内存硬限额。

- **准入。** 谁持有编号文件的排他 flock，谁就占有该槽位。排队的任务每 20 毫秒看一次，只有需要写入时才拿队列的锁（[原因](architecture.zh-CN.md#排队等主机槽位的任务看队列时不加锁)）。监督进程和子进程共同持有文件描述符，最后关闭时由内核释放。后代进程继承描述符会延迟释放。如果子进程主动关闭继承的描述符且监督进程退出，保护会失效。取消时应终止整个前台进程组。同一目录拒绝嵌套包装。P1-2 下重型等待者按优先级与等待时间排队，但仍拒绝同一主目录的嵌套包装。
- **观察。** JSON 列出 CPU 并行度、内存、文件系统、槽位、工程师、任务、目录、程序名、等待时间、开始时间和进程号。ps 仅采样直接子进程的 CPU 百分比和 RSS（KiB）。采样时进程可能退出，缺失值为 null。避免记录完整参数和环境变量，保护本地元数据。Linux procfs 可能显示宿主机数据，Mac 已用交换空间不能反映实时压力，交换区耗尽可以。`pressure`、`waiters`、`interactive_slots`、`parent_slots`、`aging_per_sec` 与 `heavy_limit` 是下文 P1-2 新增字段；原有键名与结构不变。
- **磁盘。** 每次提供独立的 HARNESS_RESOURCE_SCRATCH，仅放可丢弃数据。工具需显式使用此目录。普通源码和产物位置不变。du -sk 逐目录统计，可能较慢。额外指定的路径仅作测量。清理尝试获取调度锁，跳过忙碌槽位，校验真实目录和归属记录，仅在显式执行时删除闲置的托管临时目录。无保留期，不可撤销。预览是瞬时快照，任务结束后应重新查看。登记前崩溃的目录保留供人工检查。同一账户恶意篡改不在信任模型内。已有租约继续管理工作区和服务。

## 使用 P1-2：压力、优先级与父预算

在 P0 之上扩展：仍然使用同一批槽位和 `harness resource run` 包装，默认行为不变（`harness resource run -- <cmd>` 是 `normal` 重型任务）。只有下面列出的标志和环境变量会启用新策略；不给出它们时行为与以前相同，只是等待现在按公平规则排队。模拟器与竞争轨迹位于 [`experiments/host-103/`](../experiments/host-103/README.md)；`sh experiments/host-103/replay.sh` 可重放。

### 压力

压力快照取值为 `ok`、`elevated`、`critical`，或不可用（信号为 `null` 且 `available: false`）。缺失数据按 `ok` 处理，绝不阻塞准入。

* **Linux。** 读取 `/proc/pressure/{cpu,memory,io}` 的 PSI（`some`/`full` 的 avg10、avg60、avg300，以及相对上次采样的 `delta_total`），再读取进程自身 cgroup v2（`/sys/fs/cgroup` 拼接 `/proc/self/cgroup`：`memory.max`、`memory.current`、`cpu.max`、`cpu.stat`、`memory.events`、`memory.pressure` 及 `memory_ratio`）。阈值：内存 `avg10` ≥ 20 为 elevated、≥ 60 为 critical；CPU ≥ 60 / ≥ 85；I/O ≥ 50 / ≥ 80；cgroup 内存占比 ≥ 0.85 为 elevated、≥ 0.95 为 critical；`memory.events` 新增 `max` 为 elevated，新增 `oom`/`oom_kill` 为 critical。VPS 上 `/proc/pressure` 可能描述宿主机而 cgroup 描述容器，两者分别上报。
* **macOS。** 读取 `memory_pressure` 的 “System-wide memory free percentage”（≤ 20% 为 elevated、≤ 10% 为 critical）、`sysctl -n vm.swapusage` 的已用字节及两次采样间的增量（增 ≥ 128 MiB 为 elevated、≥ 1 GiB 为 critical），以及 `vm_stat` 的压缩页与 swapout 增量（页数 × 页大小，同一阈值）。**仅凭已用交换空间不能反映当前压力**：机器可能在交换很高时仍有健康的空闲比例，因此以空闲比例为主，增量只用于上调级别。交换区接近耗尽则是当前压力：剩余不足 1 GiB，或已用达到 95%，即使空闲比例看起来还健康，也判为 critical。
* **覆盖（测试与运维）。** `HARNESS_RESOURCE_PRESSURE_FILE` 指向一个 JSON 快照，如 `{"level":"elevated"}`（可选原始数值原样作为 `signals` 透传）。文件缺失或不可读时报告不可用并按 `ok` 处理。测试只通过这一方式让压力确定可复现，此时不读取真实主机传感器。

**迟滞。** 报告的级别只在连续 `HARNESS_RESOURCE_PRESSURE_SAMPLES`（默认 2）次采样都等于新原始级别、且距上次变化至少 `HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS`（默认 2000 ms，0 关闭冷却）时才变化。采样状态保存在 `$HARNESS_HOME/resources-v1/pressure.json`，含 `changed_at`、`changed_ms`、`changes` 与当前 `pending` 目标，便于重放断言单次尖峰没有翻转级别。`HARNESS_RESOURCE_PRESSURE_INTERVAL_MS`（默认 250 ms）限制重采样频率：准入探测与 `harness resource status` 复用尚未过期的采样；状态文件缺失时每次调用采样一次。一次只有一个进程采样；在繁忙的机器上这可能要几秒，期间排队的任务沿用上次记录的级别。压力**只会减少重型任务准入**，绝不终止或暂停正在运行的任务。

### 交互保留位、优先级与老化

`harness resource run --priority interactive -- <cmd>`（简写 `--interactive`）把前台命令标记为交互任务。交互任务：

* 跳过重型上限，可使用保留容量，因此即使重型槽位已满或压力升高，也不会排在重型任务后面；
* 排在任何重型等待者之前，无论重型任务已经等了多久。

保留位是**额外容量**：`HARNESS_RESOURCE_SLOTS` 仍表示重型槽位数（同 P0），`HARNESS_RESOURCE_INTERACTIVE_SLOTS`（`HARNESS_RESOURCE_SLOTS` ≥ 2 时默认 1，单槽时 0）在其后追加同样多的交互专用槽位（总数上限 64）。重型准入上限作用于重型槽位：`ok` → `slots`；`elevated` → `slots - 1`（最少 0）；`critical` → 0。单槽时没有可保留的余量，压力不会把它降到 1 以下。交互任务可使用任意空闲槽位（重型或额外），且不计入重型上限。被压力压住的重型等待者，等待达到 `HARNESS_RESOURCE_PRESSURE_HOLD_MS`（默认 5000 ms）且存在空闲重型槽位时仍会被准入，因此等待有界。

重型任务优先级为 `normal`（默认）或 `low`（另有 `interactive`）。准入分数为 `base + 等待秒数 × HARNESS_RESOURCE_AGING_PER_SEC`（默认 10；基数 interactive 300、normal 200、low 100；0 关闭老化）。分数最高且符合条件的等待者先被准入；不符合条件者（压力或父预算）被跳过，不会阻塞其他人。`harness resource status` 的 `waiters` 按准入顺序列出 `priority`、`base_priority`、`effective_priority`、`waited_ms` 与 `waited_s`。进程已消失的等待者会在下次探测或状态查询时被移出队列，绝不阻塞队列。僵尸进程算已消失；pid 已经发给别的进程的也算：认一个等待者，看它的 pid 和启动时间。

### 父预算

每个槽位持有者都记入一个父：优先 `--parent <id>`，否则 `HARNESS_RESOURCE_GROUP`（后代继承），否则任务 id（显式 `--task` 或当前焦点任务），最后才由任务自身 id 派生。被包装命令内部启动的子进程通过 `HARNESS_RESOURCE_GROUP` 继承该分组。一个父同时最多持有 `HARNESS_RESOURCE_PARENT_SLOTS`（默认 2，取值 1..64）个重型槽位；超出预算的该父子任务等待，而其他父的任务优先被考虑——子任务之间不会互相死锁。`harness resource status` 在每个持有者条目和等待者上显示 `parent` 与 `priority`。

### 环境变量（P1-2）

| 变量 | 默认值 | 含义 |
| --- | --- | --- |
| `HARNESS_RESOURCE_INTERACTIVE_SLOTS` | 1（单槽为 0） | 额外的交互专用槽位数（总数上限 64） |
| `HARNESS_RESOURCE_PARENT_SLOTS` | 2 | 一个父最多持有的重型槽位数（1..64） |
| `HARNESS_RESOURCE_AGING_PER_SEC` | 10 | 每秒等待增加的优先级分数 |
| `HARNESS_RESOURCE_PRESSURE_HOLD_MS` | 5000 | 压力最多压住重型等待者的时间 |
| `HARNESS_RESOURCE_PRESSURE_SAMPLES` | 2 | 级别变化前需要的连续采样次数 |
| `HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS` | 2000 | 两次级别变化之间的最小间隔 |
| `HARNESS_RESOURCE_PRESSURE_INTERVAL_MS` | 250 | 两次压力采样之间的最小间隔 |
| `HARNESS_RESOURCE_PRESSURE_FILE` | — | JSON 快照覆盖（测试与运维；`{"level":"ok\|elevated\|critical"}`） |

状态 JSON 保留 `slots`、`cpus`、`memory_kib`、`filesystem` 与 `entries` 不变，新增 `pressure`（级别、来源、`available`、`changed_at`、`changed_ms`、`changes`、原始 `signals`、迟滞设置）、`interactive_slots`、`parent_slots`、`aging_per_sec`、`heavy_limit` 与 `waiters`。绝不记录命令行参数、完整环境变量或压力快照之外的任何内容。

### 局限与重放证明

本地元数据属于隐私且仅作参考：探测与 exec 之间仍可能发生竞态（flock 才是事实），同一账户的恶意进程不在信任模型内。压力是对主机的观测，不是内核限额。macOS 仅凭已用交换空间不能反映当前压力，交换区耗尽可以。容器内的 Linux `/proc/pressure` 可能描述宿主机。

`experiments/host-103/sim.py` 镜像上述规则，把五条竞争轨迹与同轨迹的 FIFO/无策略基线对比重放。在突发轨迹（2 个重型槽位 + 1 个交互保留槽位，10 个重型任务 + 6 个交互探测）上，策略下交互 p95 为 **10 ms**，基线为 **950 ms**；所有任务都被准入（16/16）。压力尖峰轨迹恰好变化 **2** 次级别（`ok → critical → ok`），忽略单次尖峰。饥饿轨迹中低优先级任务在老化下等待 **2600 ms**，关闭老化则为 **4000 ms**。扇出轨迹把父限制在 2 个重型持有者，而另一个父的任务只等待 **10 ms**。死亡等待者轨迹丢弃死亡等待者并准入其后的任务。`rust/tests/resources.rs` 中的 Rust 测试用夹具压力文件通过真实二进制验证同样行为。

## 使用 P2-1：合并确定性检查并学习命令耗时

建立在 [架构](architecture.zh-CN.md#验证结果按代码树缓存) 所述的证据缓存之上：通过的检查按代码树标识记住。P2-1（#105）扩展了这个标识覆盖的输入，允许同一时刻运行的等价检查共享一次执行，允许项目把绝不能缓存的检查标为在线，并学习每条检查的耗时。所有新键都是可选的、纯增量的：不声明任何新键的项目保持原有的缓存键、回执和输出行不变。离线实验与重放在 [`experiments/host-105/`](../experiments/host-105/README.md)。

### 扩展缓存输入

项目在 `.harness/project.toml` 中声明工作树已跟踪和未跟踪文件之外的输入：

```toml
[[gates.input]]
kind = "toolchain"          # 或 "command"：都在仓库根目录运行 value
value = "rustc --version"

[[gates.input]]
kind = "file"
value = "Cargo.lock"

[[gates.input]]
kind = "env"
value = "RUSTFLAGS"
```

* `command` 与 `toolchain` 在仓库根目录用 `/bin/sh -c` 运行 `value`，短超时（15 秒），对其退出码和 stdout 取哈希。`toolchain` 是表达意图的同义词。失败或超时的命令视为 **unknown**。
* `file` 对 `value` 指向的文件内容（相对仓库根目录）取哈希；文件不存在是显式状态 `absent`，不是空哈希。
* `env` 对环境变量 `value` 的值取哈希；未设置是显式状态 `unset`。进入键的只有摘要——原始值从不写入任何状态文件。看起来像密钥的名字（含 `TOKEN`、`SECRET`、`PASSWORD`、`CREDENTIAL`、`API_KEY`、`ACCESS_KEY`、`PRIVATE_KEY`）会被**忽略**：既不取哈希，也不决定缓存复用。非密钥的构建参数（如 `RUSTFLAGS`、`CARGO_BUILD_JOBS`）才是合适的声明对象。
* **脏子模块**无需配置：对 `git submodule status --recursive` 报告的每个 git 子模块，把子模块路径、HEAD 以及其工作树状态与内容 id 的摘要折进键里。子模块里有未提交改动会让父仓库的键变化并强制未命中；还原后回到干净的键并命中。**未初始化**的子模块（状态字符为 `-`，其目录里没有自己的仓库）没有工作树可扫：只折入路径、固定的提交和一个 `uninitialised` 记号，不会在其目录里启动任何 git——父仓库的内容 id 已经覆盖了 gitlink。在固定的提交上初始化它之后，记号变成它自己的工作树摘要；旧任务记录里指向一个已不再是独立仓库的 baseline 路径（未初始化的子模块目录）按未改动报告，也从不向它询问 git。harness 读取仓库所用的 git 命令都带 `-c submodule.recurse=false`，所以 git 配置里的 `submodule.recurse=true` 既不改变结果也不放大开销，且从不修改你的配置。

所有声明输入和子模块状态在每次评估中只计算一次，并进入 `command_key`、每个 `part_keys` 条目，以及只读的树标识（`content_unwritten`）。任一输入变化——工具链输出变了、文件变了、环境变量变了、子模块脏了——都会改变键并强制未命中。**unknown** 输入（失败的命令、不可读的文件、格式错误的声明）会让这一轮禁用缓存：键为空，于是每条检查都运行、什么也不记——绝不产生假命中。没有声明也没有子模块时，键与 #105 之前逐字节一致。

### 合并运行中的等价检查与接管失败的产出者

同一检出里的两个进程（两个会话、`harness verify`、`harness dod check`、`harness done`）若在同一时刻算出同一个缓存键，不会都去运行命令：

* 第一个**产出者**在 `<engineer home>/projects/<project>/checkouts/<checkout>/inflight/<sealed key>.json` 写入运行中声明（pid 及该进程的启动时间、声明的开始时间、超时、标签以及正在等待的 pid）。它照旧取得 `verify` 的 place 槽位后运行命令；通过时在释放声明之前把回执发布到 `dod-cache.json`。
* 第二个进程**加入运行**：等待该声明，回执落地后复用产出者的证据 id，详情为 `joined in flight: E-…`。加入者不占用第二个 place 槽位；若它因同一次门禁的前一个 part 已持有槽位，等待时先释放。
* 声明对应的进程已退出，或其开始时间早于命令超时加一段宽限，就视为**过期**并可被接管。失败、以非零退出、超时或中途死亡的产出者不会发布回执，等待者于是接管声明、自己运行命令；失败的运行永远不会变成等待者的通过。
* 等待者最多等待命令超时加宽限，因此不会无限挂起。合并适用于 `harness verify`（整体与各 part）、`harness dod check`、`harness done` 以及门禁的各个 part。

`--whole` 仍然强制整条门禁运行，不会等待别人持有的声明。

### 在线测试从不缓存

会访问网络、需要密钥或依赖会变化的接口，或者有副作用的检查，可以标为在线，永远重新运行：

```toml
[[dod.item]]
id = "smoke"
text = "Staging smoke test passes"
run = "make smoke"
live = true

[[gates.part]]
id = "e2e"
run = "make test-e2e"
reads = ["e2e/**"]
live = true
```

在线项不从回执取答案，不写回执，不加入运行，在允许运行检查时每次都运行。在 `harness dod check --no-run`（以及什么都不运行的停止 hook）下报 `skip`，原因 `live check: always runs, never cached — run the check`，既不会永远挂着失败，也不是一个缓存的通过。在线门禁 part 同样每次都运行；非在线 part 仍按 part 缓存。含任何在线 part 的门禁不写整条门禁回执（这样下一轮不能跳过整条门禁），`harness prove` 也不会为它写入回执。把已接受的项从 `live = true` 改成 false 需要人批准，因为那会让它能被缓存。

### 学习 p95 耗时与避免的执行

每次完成的执行都会把证据里的耗时（`duration_s`）记录到对应缓存键的 `<checkout>/dod-costs.json`：每个键保留最近 50 个有效样本、被避免的执行次数和被避免的秒数。还没有完成的样本时，详情行与之前完全一样；有第一个样本之后，详情行带上学习到的耗时：

* **p95** 取最近 50 个样本的最近秩：rank = ceil(0.95 × n)，从 1 开始。样本 1..20 得 19.0 秒；样本 1..50 得 48.0 秒。少于 20 个样本报 `unknown`（`n<20`），从不是 0，遵循 [磁盘预算](disk-budget.zh-CN.md) 的约定。
* 每次缓存命中以及每次加入运行中的复用，都算作一次被**避免的执行**。该键的 p95 未知时只增加次数，`avoided_s` 保持 null；一旦已知，每次命中把当前 p95 加到 `avoided_s`。
* 缓存命中的行写为 `cached: unchanged since <at> (p95 12.3s, n=24; avoided 3 runs ≈ 36.9s)`，少于 20 个样本时为 `(p95 unknown: n=4<20; avoided 1 runs)`。
* `harness resource costs` 只读地列出每个键：part id 或 key、命令、样本数、p95（或 unknown）、命中数、避免的运行数、加入次数和避免的秒数；`--json` 给出 `schema: harness.resource.costs/v1`，每个键一行。

```sh
harness resource costs
harness resource costs --json
```

状态与回执缓存一样按检出保存在 `<engineer home>/projects/<project>/checkouts/<checkout>/` 下：同仓库的兄弟工作树不共享回执、运行中声明或学习到的耗时。

### 局限

* 等待者只有在声明在无回执的情况下被释放（或其进程或超时过期）时才知道产出者失败了；此时它自己运行命令。在那之前，客户端看不到产出者的输出日志。
* 在线检查每次都运行：从不缓存、从不合并，每次都占用 verify 槽位。
* 输入命令每次评估运行一次，超时 15 秒；按退出码和 stdout 取哈希，所以不确定的输出（比如版本横幅里的时间戳）会让每一轮都未命中——这类输入应改用 `file` 或 `env`。
* p95 按精确的缓存键学习。改动检查命令或任一输入都会得到没有样本的新键，因此新键最初的命中也报 `p95 unknown`，直到该精确键完成 20 次执行。
* 这些都是单机本地状态；不与其他工程师或其他机器共享。

## 推广与验证

先观察占用和遗留进程，再接入重任务。交替执行相同工作量的基线组和受控组，核对输出哈希、含排队的耗时、峰值并发、内存、失败和重试。线上试点同时观察交互延迟。若吞吐下降且压力未改善，增加槽位或移除包装。待任务排空再回收。

[离线实验](../scripts/resource-bench.py)依赖 Python 3.9+、Git 和 Node 18+。每个脚本代理都使用真实父仓库 worktree 和固定版本的本地前端子模块。无需联网或模型调用。每个包压缩 16 个生成的 JS 文件。基线每次构建使用 8 个线程，受控组同时改变槽位和内部并行度，无法单独归因。每轮核对所有代理的 SHA-256。计时包含启动和等待，不含环境搭建、旧输出清理和摘要检查。Node 的 maxRSS 是单进程峰值。结果不能直接外推到依赖安装和完整 CI。

```sh
(cd rust && cargo build --locked)
python3 scripts/resource-bench.py target/debug/harness
python3 scripts/resource-bench.py target/debug/harness --agents 8 --packages 12
python3 scripts/resource-bench.py target/debug/harness --agents 8 --packages 24 --slots 6
python3 scripts/resource-bench.py target/debug/harness --agents 8 --packages 12 --slots 8 --workers 1 --incremental
python3 scripts/resource-bench.py target/debug/harness --agents 8 --packages 12 --slots 8 --workers 1 --incremental --baseline-workers 1
```

Rust 集成测试在临时主目录中执行真实命令。Linux CI 通过 make verify 运行，耗时只记录，不作为易波动的通过标准。

## 远程 Linux worker（[#106](https://github.com/Danceiny/harness/issues/106)）

P3-1 目前是**设计与离线模拟器，还没有向真实主机路由**。模型在 [`experiments/host-106/`](../experiments/host-106/README.md)（合成的本地与 Linux worker 替身，不联网）；它镜像的纯策略函数在 `rust/src/remote_route.rs`，尚未接入任何命令或 I/O。

只有证明通过后才启用路由。输入被分为 `public`、`private` 或 `secret`：`private` 永不离开；`secret` 只有对该确切路径和确切内容 SHA-256 单独授权才可离开，内容一变即再次拒绝；`public` 路径必须在显式允许清单内。传输清单只含路径、大小和 SHA-256，不含值。接收方用收到的字节重算清单摘要，不匹配即在执行前拒绝；发送方校验返回的输出摘要，并要求它等于本地运行的摘要。兼容的 worker 必须满足任务的 OS、架构和 toolchain，平台敏感任务只在平台与本地一致处运行。字节数、秒数和请求数都有会话上限：预检估算超限就不发送任何内容、留在本地；尝试后再按实际耗时检查一次。凡是路由被拒绝、失败、被篡改、输出不等价或估算不优于本地，任务都在本地 worker 执行，溯源记录 worker、输入摘要、输出摘要、拒绝原因和各阶段耗时；本地回退仍计入已经花掉的远程阶段。

在合成 23 个用例中，6 个可路由任务的端到端路由耗时（含预检、传出、排队、远程计算、传回与校验）为 15.9 s，仅本地为 51.7 s（3.252×），全部 23 个输出摘要均等于仅本地运行的摘要。其余 17 个用例留在本地并带具名拒绝（`secret-local`、`data-boundary`、`platform-incompatible`、`cost-limit-bytes`、`cost-limit-time`、`cost-limit-requests`、`benefit-below-local`、`local-only`、`routing-not-proven`、`digest-mismatch-input`、`digest-mismatch-output`、`remote-failure`、`runtime-time-limit`、`non-equivalent-output`）。5 个注入的对抗性回退浪费 68.4 s，使包含全部用例的路由总耗时（869.9 s）高于仅本地总耗时（837.2 s）；这一成本如实报告、未隐藏。以上均未在真实远程主机或真实网络上运行。

## 首次本地测量

在 14 核、48 GiB、arm64 Mac 上使用 Node 26.9.0，每个配置运行 8 个脚本代理、四轮交替对照。下表为直接运行 → 受控运行的中位数。CPU 汇总各 Node 进程的用户态和内核态时间，不含监督进程。RSS 先按批取各 Node 进程峰值的中位数，再跨轮取中位数。每一对输出均逐字节一致。

| 每代理包数、槽位 × 线程数 | 整批耗时（秒） | Node CPU（秒） | RSS（MiB） |
| --- | --- | --- | --- |
| 12 包，覆盖写，8 × 1 | 1.379 → 0.729 | 12.145 → 4.609 | 135.5 → 117.2 |
| 同一输入，两组均用单线程 | 0.827 → 0.778 | 4.330 → 4.404 | 118.2 → 117.1 |
| 24 包，清空输出，6 × 2 | 2.264 → 3.569 | 22.864 → 16.874 | 143.2 → 90.5 |

单线程时由主线程压缩，省去启动线程池的开销。覆盖写仍然重新生成每个文件。8 个槽位允许 8 个工作区同时运行。这次主要收益来自减少内部并行，不能将首行 47.1% 的降幅归功于槽位准入。单线程对照耗时只差 6%，CPU 增加了 1.7%。更紧的限额降低了峰值内存，但推迟了整批完成。初期的双槽位试验也拖慢了短命令。测量期间有其他任务竞争，系统时钟出现跳变。样本有限，无法推断通用加速比或 VPS 表现。

拟议协议与上线门槛详见[磁盘预算设计](disk-budget.zh-CN.md)。

## 存量空间盘点

通过 `harness resource disk --path target` 传入已有 Cargo 构建目录。检测到普通文件
.rustc_info.json 时，分别测量 debug 和 release 下的 deps、incremental 和 build。
子项已包含在父目录总量中。自定义配置和交叉编译目录只计入父目录总量。每项单独执行 du，
硬链接和并发改动都会影响计量，不能据此预测实际可释放空间。

外部路径即使传入 --apply 仍为 observe_only。受管临时目录显示 idle、busy 或 removed。
removed 表示已删除目录，不能保证磁盘可用块数增加。

## 自适应前台调度（[#138](https://github.com/Danceiny/harness/issues/138)）

用 `harness resource run --adaptive -- pnpm run build` 显式启用。建议先取消
HARNESS_RESOURCE_SLOTS 和 HARNESS_RESOURCE_JOBS，已有设置作为上限。固定模式仍默认
2 个槽位、每任务 2 个 worker。同一主机的工作区应共用策略和机器目录。两种模式均保留
监督进程、槽位锁和所有者记录。Node 项目仍需主动读取 worker 预算。

先让各构建获得一个 worker，再考虑内部并行。新任务入队时采样，等待时每 250 毫秒重新计算。
最多 8 个槽位。一分钟负载达到可用 CPU 数后只用单 worker，达到两倍后将 CPU 容量减半并向上取整。
Mac 内存压力正常、警告和严重时分别最多用 8、4、1 个槽位。Linux 取 MemAvailable 和可见的
根 cgroup 剩余额度中的较小值，预留 512 MiB 后每槽按 512 MiB 估算。内存信号缺失时最多两个槽位。
至少保留一个槽位。这是启发式预算，嵌套配额、不同任务的内存差异和滞后负载都会影响准确度。
缩容限制新任务可选的槽位编号，已运行的任务自然退出，瞬时并发可能超过新预算。

使用 4 个独立 worktree 和固定版本的子模块复测反例。

```sh
python3 scripts/resource-bench.py target/debug/harness --agents 4 --packages 2 --rounds 12 --compare-adaptive
```

每六轮遍历三种模式的全部排列。每批计时包含启动和等待四个进程结束，在同一台机器上比较中位数。
准入计时截至获得槽位锁，提交到脚本启动的墙钟时间还包含进程启动和准备工作。Node CPU 和单进程
峰值 RSS 中位数不含监督进程。每台机器内部各组产物哈希必须一致。不同 Node 和压缩库版本可能产生不同字节。

`--adaptive` 与 [P1-2](#使用-p1-2压力优先级与父预算) 一起生效：自适应任务在同一队列中等待，遵守同样的优先级、压力级别和父预算；负载与内存估算只会进一步减少重型槽位和 worker。运行中的占用者计入这个更低的数量。共享同一父（例如同一任务）的作业仍受 `HARNESS_RESOURCE_PARENT_SLOTS`（默认 2）限制。合并后已于 2026-12-24 复测，记录在
[`experiments/host-138/`](../experiments/host-138/README.md)：显式槽位或 worker 上限同样约束自适应计划；两槽上限下 elevated 压力会让重型自适应任务排在一个占用者之后，直到压力恢复才获准。

### 四路并发反例复测

下面 2026-12-23 的表取自与 P1-2 合并之前，保留作历史。2026-12-24 用同一命令（`--rounds 12 --compare-adaptive`，四个代理、两个包）在 current main 构建上重跑（`f10fc83`，v0.2.8 加 P1-2；Mac 用 rustc 1.96.0 构建 debug，Linux 在 VPS 上用 rustc 1.101.0 构建 debug）。直跑每任务 8 个 worker，固定模式 2 槽 × 2 个 worker，自适应在默认上限内（Mac 每轮都是 4 槽 × 1 worker；Linux `s4` 6 轮 4 槽、6 轮 2 槽，`s5` 4 轮 4 槽、8 轮 2 槽）。下表为各主机 12 轮中每批四个构建的中位秒数，同机产物哈希一致：

| 主机 | 直跑 | 固定 | 自适应 | 自适应胜固定 |
| --- | ---: | ---: | ---: | ---: |
| Mac arm64，14 逻辑核，Node 26.10.0（负载 13–21，内存警告） | 0.233 | 0.471 | 0.394 | 9/12 |
| Linux x86_64 VPS `s4`，4 核，Node 22.22.2（静默） | 2.799 | 1.155 | 0.707 | 12/12 |
| Linux x86_64 VPS `s5`，4 核，Node 22.22.2（静默，独立复跑） | 3.771 | 1.669 | 0.922 | 12/12 |

同一批运行的启动 / 排队 / Node CPU / 峰值 RSS 中位数：

| 主机与模式 | 启动 ms | 排队 ms | Node CPU 秒 | 峰值 RSS MiB |
| --- | ---: | ---: | ---: | ---: |
| Mac，直跑 / 固定 / 自适应 | 98.0 / 243.5 / 219.0 | 0 / 126.0 / 87.5 | 1.442 / 0.904 / 0.735 | 111.2 / 67.2 / 57.6 |
| Linux `s4`，直跑 / 固定 / 自适应 | 71.5 / 597.5 / 136.0 | 0 / 512.5 / 52.0 | 10.589 / 3.637 / 1.529 | 137.9 / 76.5 / 59.0 |
| Linux `s5`，直跑 / 固定 / 自适应 | 81.0 / 683.5 / 165.0 | 0 / 595.0 / 5.5 | 13.133 / 4.408 / 1.695 | 127.8 / 74.9 / 57.7 |

自适应在 Mac 上比固定快 1.20×（但只有直跑的 0.59×：这台共享 Mac 较忙，每构建 8 worker 的直跑仍最快），在两台 VPS 上比固定快 1.63× / 1.81×（为直跑的 3.96× / 4.09×），同时 Node CPU 与峰值 RSS 更低。另一组六轮单 worker 对照（所有组都用 1 个 worker、固定用 4 槽）的直跑/固定/自适应中位数为：Mac 0.347/0.717/0.852 秒，`s4` 0.456/0.562/0.545 秒，`s5` 0.600/0.618/0.724 秒。说明收益很大一部分来自减少内层 worker，手调的固定预算可以追平或超过自适应。合成负载、背景负载、两端 Node 版本不同以及轮数有限仍是这些数字的局限；完整表格与原始行见 [`experiments/host-138/`](../experiments/host-138/README.md)。

2026-12-23 的表（与 P1-2 合并之前）：直跑每任务 8 个 worker，固定模式 2 槽 × 2 个 worker，

自适应实际均为单 worker。下表为各主机 12 轮中每批四个构建的中位秒数，同机产物哈希一致。

| 主机 | 直跑 | 固定 | 自适应 | 自适应胜固定 |
| --- | ---: | ---: | ---: | ---: |
| Mac arm64，14 逻辑核，Node 26 | 0.160 | 0.262 | 0.150 | 11/12 |
| Linux x86_64 VPS，4 核，Node 24 | 3.805 | 1.827 | 1.063 | 12/12 |

此前固定组吞吐只有直跑的 21.3%，该比例随背景负载波动。Mac 首版在内存警告时仅放行两个任务，
六轮吞吐仍只有直跑的 34.6%。警告时改为四槽后，Mac 准入等待中位数降至零。Linux 有四轮选四槽，
八轮选两槽。另做六轮单 worker 对照，固定组改用四槽。直跑、固定、自适应在 Mac 上分别为
0.147、0.234、0.152 秒，在 Linux 上分别为 1.031、0.928、0.975 秒。减少内层并发很重要，
手调预算也可能胜出。单 worker 路径还省去了创建 Node 线程池的开销。机器上有其他任务运行，
合成负载的数据无法外推到所有项目。

## 回收存量空间

在有权管理的工作树内先预览。每次执行都会重新扫描。维护期间停止其他写入者，包括旧版程序、
保留期清理任务和外部构建工具。仅使用支持可靠文件锁的可信本地文件系统。目录大小不能保证实际释放量。

```sh
harness resource archive
harness resource reclaim --path target
```

**会话证据**。查看预览后执行 `harness resource archive --apply`。仅处理本项目前一天及更早的日期目录下
的 sessions。跳过链接、超过 64 MiB 及压缩无收益的 JSONL 快照。保留日志、索引和保留期。
私有 gzip 文件同步后重新读取并逐字节比对，更新会话指针后才移除明文。中断后重跑同一操作。
若已有目标内容不一致则停止，保留该源文件，已完成的其他记录保持已提交状态。
用 `harness resource archive --restore` 预览还原（含当天），降级或使用只支持明文的读取器前执行
`harness resource archive --restore --apply`。每次转换需容纳新旧两份文件。

新会话快照默认使用 gzip 压缩。只有节省空间且解压后逐字节比对一致，才保留压缩结果。
设置 HARNESS_ARCHIVE_TRANSCRIPTS=0 可让新快照保持未压缩格式。
旧快照默认不自动迁移。另设 HARNESS_MIGRATE_TRANSCRIPTS=1 后，每次会话结束时可迁移至多
一份旧记录，候选内容合计不超过 8 MiB，单文件至少 1 KiB。
较大记录请用显式批处理。旧快照须可独立处理，仍与工具原文件共享
硬链接时跳过迁移。外部读取器需跟随 kept 路径或直接读取 gzip。上述选项不会启用构建清理。

**Cargo**。停止构建后执行 `harness resource reclaim --path target --apply`。可选仓库根目录下的
target 或 rust/target。仅回收 debug 或 release 下已完成的 rustc 增量会话。跟踪文件、锁占用、
未知内容和链接目录会阻止相应范围的回收。仅移除已识别的缓存文件，下次编辑可能增加编译耗时。
该操作保留 Cargo 锁、依赖、二进制、Go 模块、共享包存储和任意外部路径。旧构建目录不会自动纳管。

## 默认回收冷缓存

**默认按磁盘压力自动回收。** 会话开始、提交提示、停止、会话结束、`harness brief` 和
`harness resource run` 前台任务退出时，检查 ~/work 所在卷的可用空间。可用空间降至容量的
3% 或更低时，低优先级后台进程跨仓库发现六类缓存及符合条件的 Cargo 冷构建产物。
每批执行前复测，恢复到 4% 就停止。水位随卷容量变化，无常驻进程。压力持续时，
未完成的扫描在 30 秒后的下次事件重试，完成的扫描间隔 15 分钟。每台机器只允许一个回收进程
执行扫描。`harness resource status` 的 cache_recovery 显示实时水位和最近一次结果。

跳过链接、跨卷目录、证据目录，以及其他用户所有、组可写或全局可写的目录。受管构建的子进程
持有槽位，发现阶段遇到占用会让路，删除前在准入锁内复核。另用 lsof 检查独立占用，检测 Go
编译进程，遵守 Cargo 和 Gradle 锁。进程检查只能观察当时状态。要防止删除中途启动新构建，
各构建应共用同一机器目录并通过资源命令启动。

可在工程师配置 [resources] 下用 cache_workspace 指定其他受信任的绝对目录。使用非默认
HARNESS_HOME 时须显式指定。设置 auto_reclaim = false 或 HARNESS_HOUSEKEEPING=off
可停用后台回收。HARNESS_RESOURCE_AUTOCLEAN 的工具列表和 off 同样适用。

**盘点整个工作目录。** 在受信任的工作区外运行下面的命令。第一条只预览，第二条重新校验后执行。
结果按缓存目录列出条目数、逻辑字节、分配字节和跳过原因。分配字节按文件系统报告的块数计算，
快照、共享块或同期写入都会影响整盘可用空间。

```sh
harness resource prune --under ~/work --cold-builds
harness resource prune --under ~/work --cold-builds --apply
```

指定 --under 时默认选择六类工具，也可加 --go 等选项缩小范围。只扫描指定目录所在的文件系统，
跳过符号链接、Git 内部目录、.harness 和包存储。按缓存标记发现独立 Go 和 Gradle 缓存，其他栈按
Git 仓库识别。不会回退到工作区外的全局缓存。Go 按分片遍历，每批执行前检查占用、缓存标记及准入锁。
--cold-builds 还对 Harness 项目尝试下文的三种 Cargo 冷回收，遵守各自的 24 小时、锁和工作树条件。
检查独立占用需 lsof。结果中 incomplete 为真时查看各行和 scan_errors。非 Go 预览遇到批次上限时
标记 partial，执行会继续分批处理。不要在仍有独立写入者的目录上执行。前台构建无需等待工作区扫描。

`harness resource run` 还会为直接运行的工具回收已有缓存。Go 对应 go，TypeScript 对应
tsc、npm、pnpm、yarn、bun、npx，Rust 对应 cargo、rustc，Java 对应 gradle、gradlew，
PHP 对应 php、phpunit、composer，Python 对应 python、python3、pytest、py.test。
普通 shell 和 make 不推断内部命令。用 HARNESS_RESOURCE_AUTOCLEAN=off 关闭，
设为 auto 恢复默认。也可指定逗号分隔的 go、ts、rust、java、php、python，覆盖自动识别。
手动命令可任选一种或多种，默认预览，加 --apply 后重新检查并执行。

```sh
harness resource prune --go --ts --rust --java --php --python
harness resource prune --rust --java --apply
HARNESS_RESOURCE_AUTOCLEAN=off harness resource run -- cargo test
HARNESS_RESOURCE_AUTOCLEAN=go,ts harness resource run -- make test
```

单工具扫描仅在前台任务成功退出后触发。按选择项与实际根目录组合，每 24 小时完成一轮。
每批最多 512 项，或在候选逻辑大小达到 256 MiB 后停止。满批可于下一次任务成功后继续。
自动回收失败不改变构建退出码。删除期间持有准入锁，阻止新的协作构建启动。任何槽仍被占用
（包括子进程继承）都会推迟回收。所有写入者应共享同一本地 HARNESS_HOME 并使用该包装命令。
另有独立写入者时保持自动回收关闭，手动执行前先停止这些写入者。

* Go 读取 GOCACHE 或本机 Go 工具配置。要求缓存标记和两位分片匹配，核验动作键与数据
  SHA-256。跳过自定义缓存程序、可执行文件目录、超过 256 MiB 的数据文件、模块和模糊测试输入。
* TypeScript 仅处理当前 Git 工作树中已忽略、未跟踪的 .tsbuildinfo。校验编译元数据，
  跳过超过 16 MiB 的文件以及 node_modules、vendor、dist 和 release 目录。不清理包管理器存储、
  已安装依赖或输出文件。
* Rust 只回收 Git 忽略且无跟踪文件的 target 或 rust/target 中已完成的增量会话。
  需要 Cargo 和会话锁可用、全部文件可识别且都已冷却。保留二进制、依赖和锁。
  若对象另有一个硬链接且能核对到同一 profile 的 deps 内的 .rcgu.o，保留那一份。其他硬链接会阻止回收。
* Java 仅处理 GRADLE_USER_HOME（默认 ~/.gradle）下 caches/build-cache-1 中能核对缓存键的
  Gradle 任务缓存，执行前尝试获取文件锁。保留项目构建目录、Gradle 依赖和 Maven 仓库。
* PHP 仅处理 Git 忽略且未跟踪的 PHPUnit 结果 JSON（.phpunit.result.cache 或
  .phpunit.cache/test-results）。下一次按失败或耗时排序可能变化。保留 vendor 和应用缓存。
* Python 仅处理 Git 忽略且未跟踪、仍有对应源码的 __pycache__ 下 CPython 字节码。
  跳过 .venv、venv、site-packages 和仓库外的缓存。
* 以上均以七天未修改为准。Go 使用缓存时会刷新时间戳，TypeScript 读取元数据时可能不改写，
  下次构建可能需要重建元数据。跳过链接，逐文件删除前复核身份和时间戳。
  输出逻辑字节数，实际释放空间可能不同。中断后可重跑。

构建调试二进制后，在仓库根目录执行 tests/go-ts-stock.sh。需要 Go、Node 和 tsc（或通过 TSC
传入绝对路径）。脚本仅调旧隔离样本的时间戳，验证离线重建并比较应用输出。

### 闲置的 Cargo 注册表依赖

在目标工作区之外启动命令，将工作目录设为该工作区。先用
`harness resource reclaim --path target --cold-deps` 预览，再加 `--apply` 重新检查并清理。
此模式要求 Git 忽略 debug/deps，且目录和其中所有文件至少 24 小时没有修改。只处理文件头和
rustc 依赖记录都匹配的单链接注册表 rlib、rmeta。保留可执行程序、项目库和 release 产物。
下次构建可能重新编译依赖。通过 lsof 检查当前用户的打开文件和工作目录（包括终端），
再尝试非阻塞获取三个已有的 Cargo 锁。无法确认时跳过。无法检测没有打开文件的休眠
agent，也无法协调绕过 Cargo 的程序。仅用于闲置工作区。字节数指逻辑大小，实际释放空间可能不同。

### 旧 Cargo 测试程序

单独运行 `harness resource reclaim --path target --cold-tests` 预览。从工作区外启动进程，
将其工作目录设为闲置的关联工作区。确认工作区已停用后才加 `--apply` 重新检查并清理。
不能与 `--cold-deps` 同时使用。

工作区必须无改动、未锁定，且当前提交已包含在本地的 origin/main 中。进程命令引用该路径、
有打开的文件、进程停留在目录中或无法读取进程状态时跳过。debug/deps 中的文件都必须至少
24 小时未修改。清理依赖库也会修改目录时间，因此不单凭目录时间判断。仅回收 Cargo 测试指纹、
rustc 输出规则和二进制文件头都匹配的单链接可执行文件。以非阻塞方式获取 Cargo 锁。
普通程序、release 文件和构建脚本保留。下次测试时 Cargo 会重新构建。
进程检查只反映当时状态，无法识别没有可见引用的休眠 agent 或预知后续直接调用。
不要在共享或活跃工作区定时执行。

### 旧项目库

从已停用的关联工作区外启动进程，将子进程的工作目录设为该工作区，先用
`harness resource reclaim --path target --cold-project` 预览。每次只选一种模式，加
`--apply` 后重新检查。沿用测试程序模式的 Git、进程、文件年龄和 Cargo 锁检查。
仅处理本地 src/lib.rs 编译记录和库指纹都匹配的 rlib 与 rmeta 配对。每个库保留最新的
完整版本及时间相同的版本。存在硬链接或与顶层库大小相同的配对也保留。不删除指纹和源码。
下次切回旧编译配置时可能需要重新编译。

## 跨进程的 MCP stdio 实例

每个打开 stdio MCP 服务的会话都会为一条连接起一个子进程。客户端崩溃或重连时没有停掉旧服务端，
旧服务端就留了下来；一个 Codex 父进程下曾出现过 21 个 `kimi-cu` 实例（#637）。`harness resource mcp`
跨进程列出每个存活的 stdio 实例及其 RSS、CPU、父进程、stdio 持有者、归属和判断依据，并隐藏敏感参数。
扫描是显式的：任何 hook 都不会跑它（`ps` 和 `lsof` 比 hook 的时间预算慢得多）。在 macOS 上，扫描等待
`lsof` 的时间和等待 `ps` 一样长：机器空闲时五秒，机器繁忙时按 `HARNESS_PATIENCE`。

```sh
harness resource mcp
harness resource mcp --service kimi-cu
harness resource mcp --service kimi-cu --json
harness mcp relay -- kimi-cu mcp -s user
harness resource mcp --service kimi-cu --apply --grace 10m
```

**归属看证据，不看名字。** 只有启动回执（由 `harness mcp relay -- <服务端>` 写入；它是一次透明的
`exec`，stdio 原样保留）或匹配的进程租约（`harness lease add process <pid>`，包括 hook 自动登记的）
用**同一个启动记号**（Linux 的 `tick N`、macOS 的 `ps lstart`）命中该 pid，进程才算 `harness` 管理。
启动记号不同的记录已经陈旧（pid 被复用）：不会被匹配，`--apply` 只把它清掉，不发送任何信号。其余
都是 `external`，只做诊断。

**判断与不误杀。**

| 状态 | 含义 | 是否回收 |
|---|---|---|
| `active` | 父进程存活，或 stdio 对端仍被活着的消费者持有 | 否 |
| `idle` | 父进程存活但 stdio 对端已关闭（客户端断开了连接） | 父进程活着时不回收 |
| `shared` | stdio 对端被多个存活进程持有，或父进程消失后仍是带存活成员的进程组长 | 否 |
| `orphan` | 父进程已消失且没有存活的 stdio 持有者 | 仅 harness 管理的实例，宽限期后 |
| `unknown` | stdio 或租约无法检查 | 否 |

服务端自己继承描述符的子进程属于它的家族，不算外部消费者。同一服务的多个实例共用一个父进程时，
报告会把该组标为冗余，给出它们的来源（父进程的 pid 与启动时间）和处理办法：关闭多余会话或重启客户端，
或自行停掉多余的 pid；harness 绝不停止活跃或外部实例。

**回收有宽限期且幂等。** `--apply` 在 `$HARNESS_HOME/engineers/<name>/mcp-orphans.json` 里按
`pid:start` 记下每个由 harness 管理的孤儿的首次观察时间；只要它仍是孤儿，这个时间就不会变。只有过了
`--grace`（默认 10m）之后的 `--apply` 才会停掉它，走与租约归还相同的保护性停止（发信号前再次核对启动
记号，绝不碰 harness 自身及其祖先）。到期的进程租约改走 `harness lease release`。进程消失后回执被删除，
再次回收是空操作。`--apply` 报告动作之后的状态。原始参数既不打印也不落盘：名字像机密的选项值
（`--api-key`、`--token`、`password=` 等）、凭据形状和高熵片段沿用现有脱敏规则。测试用无害的替身进程和
临时 HARNESS_HOME 覆盖异常退出、存活消费者、共享 stdout 和 PID 复用；不接触真实的 `kimi-cu` 或真实
agent 的 MCP 进程。
