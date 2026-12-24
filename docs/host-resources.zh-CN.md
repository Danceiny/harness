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
| 验证 | 输入相同的确定性检查 | 未提交或未跟踪文件、不同接口环境、敏感配置、在线和有副作用的测试 |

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

仅包装重型前台阶段。短检查、交互命令、常驻服务直接运行。可在现有验证命令内显式接入，普通 shell、验证和委派不会自动被拦截。Cargo、Go 和 Rust 测试默认设置 CARGO_BUILD_JOBS、GOMAXPROCS、RUST_TEST_THREADS，保留已有环境覆盖和命令参数。Node 构建工具需要自行将 HARNESS_RESOURCE_JOBS 映射到线程设置。这里没有内核级 CPU 或内存硬限额。

- **准入。** 对编号文件尝试非阻塞排他 flock，失败后每 20 毫秒重试。监督进程和子进程共同持有文件描述符，最后关闭时由内核释放。后代进程继承描述符会延迟释放。如果子进程主动关闭继承的描述符且监督进程退出，保护会失效。取消时应终止整个前台进程组。同一目录拒绝嵌套包装。当前不保证先到先得、抢占或防饥饿。
- **观察。** JSON 列出 CPU 并行度、内存、文件系统、槽位、工程师、任务、目录、程序名、等待时间、开始时间和进程号。ps 仅采样直接子进程的 CPU 百分比和 RSS（KiB）。采样时进程可能退出，缺失值为 null。避免记录完整参数和环境变量，保护本地元数据。Linux procfs 可能显示宿主机数据，Mac 已用交换空间不能反映实时压力。
- **磁盘。** 每次提供独立的 HARNESS_RESOURCE_SCRATCH，仅放可丢弃数据。工具需显式使用此目录。普通源码和产物位置不变。du -sk 逐目录统计，可能较慢。额外指定的路径仅作测量。清理尝试获取调度锁，跳过忙碌槽位，校验真实目录和归属记录，仅在显式执行时删除闲置的托管临时目录。无保留期，不可撤销。预览是瞬时快照，任务结束后应重新查看。登记前崩溃的目录保留供人工检查。同一账户恶意篡改不在信任模型内。已有租约继续管理工作区和服务。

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
