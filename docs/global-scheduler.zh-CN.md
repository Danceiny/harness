# 全局调度

[English](global-scheduler.md)

用 `harness schedule --passes 12 --slots 2` 预览当前工程师的所有项目。JSON 列出就绪和等待任务、依赖、损害来源、占用的工作目录、容量和选中任务。预览不会启动执行器。省略轮次预算时只显示就绪情况。

用 `harness schedule --once --passes 12 --slots 2` 执行一批，或用 `harness schedule --watch --passes 12 --slots 2 --interval 15` 在前台持续运行。两者都不安装系统服务。另开终端执行 `harness schedule --stop` 可停止新派工，已启动的执行器继续收尾。再次显式启动会清除停止标记。普通 CLI 命令仍可独立使用。

## 跨项目统一任务清单

不带 `--watch`、`--once`、`--stop` 的 `harness schedule` 就是当前工程师的任务清单：列出该工程师跨项目全部未关闭任务，每个任务编号只占一行。`ready` 列出现在可以开始的任务，`waiting` 列出其余任务，每行带 `reasons`：

- 暂停的任务绝不会出现在 `ready`；人工保留写明 `human hold from M-9`（或 `hold by …`），普通暂停写明 `paused`；
- 受阻任务写明卡在哪里：`blocked: vendor console needs a login — needs the vendor login (ask A-7)`；
- 未满足的依赖写明等待的编号和状态：`needs T-… (queued)` 或 `missing`；
- 没有项目根目录或项目根目录已不存在的任务，写明 `workspace unavailable: no project root` 或 `workspace unavailable: project root missing (…)`。

无法信任的记录逐条报在 `gaps` 里，绝不作为任务列出：读不了的 JSON、缺失的 `task.json`、记录编号与目录不符、未知状态，或不是普通目录的任务目录。`harness govern scan` 与 `harness govern overview` 对同一工程师报出相同的 `gaps`。扫描只读当前工程师自己的目录（`<engineer home>/tasks/`）：同一台机器上其他工程师的任务不会被读取或列出，`gaps` 行也不带机器路径。

## 预览：选中、原因、依赖链与排序依据

预览（不带 `--watch`、`--once`、`--stop` 的 `harness schedule`）逐行解释自己，工程师或脚本都能看出为什么这个任务排第一、那个任务为什么没被选中：

- `selected` 按派工顺序列出选中的任务编号；其余就绪行带 `deferred`（原因代码：`capacity`、`workspace reserved`、`pass or model budget`、`paused`、`incomplete inventory`、`needs reconciliation`、`already reserved`）**以及** `not_selected`（同一原因的文字版）——例如 `capacity: higher-ranked T-a1, T-b1 took the 2 available slot(s) (cap 2, occupied 0)`、`workspace reserved: higher-ranked T-a1 took this workspace's slot first`、`pass or model budget: model_limit: over_budget`、`paused: stop (harness schedule --stop)` 或 `paused: governance (governance paused)`、`incomplete inventory: 1 corrupt or unreadable task record(s) in gaps; run \`harness govern overview\``；
- 每个就绪行带 `ordering_basis`，即比较器实际用到的依据。`--rank priority`（默认）下：`priority <级别> (<来源>): <理由>`、分数及其五部分（`impact`、`delay`、`dependencies`、`intent`、`waiting`）、`wait bonus <n> (ready since <何时>)`、`ongoing harm from …` 或 `dependencies satisfied`、`dependencies done: …` 或 `no dependencies`，以及平局规则行（`deadline`、人工消息、`created`、编号）和 `human stated order: position N of M`；回滚模式写 `legacy order: …`。`--rank rec05` 下：车道与规则（`排序依据：已提升（等待 ≥ 4h00m），提升后按就绪先后` 或 `排序依据：实际损害从大到小，同损害按就绪先后`）、损害分解（`实际损害 N = 直接 a + 继承 b（来源：…）`）以及相邻两两理由（`排在 X 之后：…` / `排在 X 之前：…`）；
- 每个就绪行**和**等待行都带 `dependency_chain`，沿 `needs` 展开到根：`T-mid needs T-root (done)`、`T-leaf needs T-mid (queued)` 接 `T-mid needs T-root (done)`、`T-gone needs T-missing (missing)`。循环依赖在回到环上的位置写成 `T-loop-b needs T-loop-a (queued, cycle)` 并停止该分支，`cycle` 保存闭合环路（`["T-loop-a", "T-loop-b", "T-loop-a"]`；`--rank rec05` 原有的 `死锁：` 理由保留）；
- 顶层 `ranking` 为 `priority` 或 `rec05`；既有等待原因（`reasons`）保持不变。

预览是确定且只读的：同一快照每次输出逐字节相同的 JSON（输出里不含随调用变化的时间戳或随机量；测试用 `HARNESS_NOW` 钉住时钟）。它不启动任何进程（不调用 `git`、`memory_pressure`，也不拉起执行器；压力采样在进程内直接读取内核计数，或用 `HARNESS_RESOURCE_PRESSURE_FILE` 指定夹具），不写工程师目录下的任何文件——任务记录、焦点（`tasks/focus-*`）、`schedule/ledger.json`、模型轮次文件，也不消耗模型额度（`model_room` 只读轮次预算、定价和调用记录）。`cargo test --test schedule_preview` 用真实二进制在临时 home 里逐项验证。

## 派工与恢复

每位工程师的每日轮次预算按 UTC 结算。一轮对应一次执行器调用，可能包含多次模型请求。绑定计量轮次后，调度器还会查模型预算余量。服务商照常计费和限流。每次派工最多预留三轮，记录在工程师目录的 schedule 子目录中。重启后先核对预留记录，再复用相应容量。

调度器根据任务最近更新时间和依赖完成时间估算就绪时间。等待加分有上限，只影响同级顺序。即使等满四小时，普通任务也不能排到就绪的 P0 之前。阻塞紧急处置或交付承诺的前置任务可以继承相应优先级。工作目录被占用、人工暂停、等待答复或依赖未满足时都会跳过。调度器不会代办审批。若名下存在不宜交给当前执行器的项目，请勿启用全局执行。

## 统一执行权

手动 `harness drive`、后台 `harness lane start` 与 `harness schedule --once` / `--watch` 派出的驱动在写入之前申请同一份执行权：每个任务、每个检出各一把（`<machine home>/execution/claims.json`，由文件锁串行）。对同一任务或检出的第二个申请会被拒绝，并写明持有者的代次、入口、pid 和 run。两个进程同时申请，只会有一个持有者。

授予与交接依据存活判定：活着的 pid 永不被抢占；驱动不在时，执行器的进程组仍算写入者；无法读取状态或没有记录 pid 的持有者会作为「状态未知」报告并拒绝，绝不当作已退出。任务上过期的租约只会在拒绝信息里点名，不能证明旧写入者已退出。只有确认退出（记录的进程及其进程组都已消失）才在下一代次交接。

每个持有者记录自己的代次；只有当前代次可以记录结果，旧代次的迟到结果会被拒。释放是幂等的，重复交接不会留下两个活跃写入者。

## REC-05 排序（`--rank rec05`）

`harness schedule --rank rec05` 按 REC-05 规则（`experiments/rec-05/`，issue #423）排列就绪任务：就绪等待满 `promote_after`（14,400 秒 = 4 小时）的任务进入提升道，排在所有更晚就绪的任务之前；其余就绪任务按实际损害从大到小、再按就绪先后、再按键名。默认（`--rank priority` 或不带参数）保持上面的优先级排序。

- **损害只来自观察到的损害。** 任务所在单元的损害是它服务的任务以及沿 `needs`/共享执行边被它挡住的任务正在承受的损害之和——不看 `--urgent`、硬窗口等优先级标签。每个来源任务只计一次（菱形依赖也只计一次）；互相阻塞的环在两侧都点名：`死锁：T-a → T-b → T-a`。共享同一执行（合并 leader）的任务算一个单元、只占一个槽位。
- **不饥饿界。** 一直就绪、未被撤回的任务，只可能被 `[就绪, 就绪 + promote_after)` 这四小时窗口内就绪的任务抢跑；提升之后，任何更晚就绪的任务都不会排在它前面。排序在 `ahead`/`behind` 与 `reasons` 里写明相邻两两的理由（`a-promoted`、`more-damage`、`older`、`key-order`），每个就绪行带 `rank`、`lane`、`promoted`、`rec05_damage`、`waiting`；等待行带 `rec05_damage`、`cycle`、`waiting_for`。
- **显式开启。** 不带 `--rank rec05` 时就绪顺序与所有既有字段保持优先级模型（#776）的结果（A3 #708 只追加上述解释字段）；`--rank priority` 与默认输出逐字节相同。开启后三个反例成立：循环依赖两方都阻塞并点名环路，环外独立任务照常就绪；声明 `--urgent`/P0 却无观察损害的任务损害为 0，排在有损害任务和已提升等待任务之后；持续有更高损害任务到达也挡不住等待任务满四小时后的提升。

复现：`cargo test --test schedule_rank` 在 Rust 侧重放 `experiments/rec-05/` 全部 17 个夹具与 2 个场景并对照各自手写期望（测试输出即对照表）；`cargo test --test rec05_rank` 用真实 `harness schedule --rank rec05` 二进制在临时 home 里验证同一组规则。

## 协作式抢占

发生资源竞争时，调度器可请求较低优先级任务让出资源。普通执行器在轮末到达 L1 检查点。支持 L2 的执行器监测 `HARNESS_YIELD_REQUEST` 指向的文件，保存进度并确认外部操作结果后，将本轮请求标记复制到 `HARNESS_YIELD_ACK` 指向的文件，成功退出。进程组退出、证据和检查点持久化后才可释放工作目录。

让出的任务携带剩余时间和轮次重新排队。续跑前核对任务定义、证据和工作区。启动结果不明或旧执行器可能仍有写入时，相关资源可能继续被占用。人工核对调度台账、执行检查点、进程组和外部操作结果后再处理。仅凭 PID 消失无法证明交付。

## 复现

在 rust/ 下构建，从仓库根目录运行 `sh tests/global-scheduler.sh`。测试使用临时工程师、两个仓库和脚本执行器，覆盖两级检查点，不访问模型服务。

`cargo test --test unified_task_list` 用真实二进制在临时 home 里跑统一任务清单夹具：同一工程师的两个项目、每种等待及原因、损坏记录进 `gaps`，以及另一名工程师的 home 不被读取。
