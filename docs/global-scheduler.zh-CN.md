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

## 派工与恢复

每位工程师的每日轮次预算按 UTC 结算。一轮对应一次执行器调用，可能包含多次模型请求。绑定计量轮次后，调度器还会查模型预算余量。服务商照常计费和限流。每次派工最多预留三轮，记录在工程师目录的 schedule 子目录中。重启后先核对预留记录，再复用相应容量。

调度器根据任务最近更新时间和依赖完成时间估算就绪时间。等待加分有上限，只影响同级顺序。即使等满四小时，普通任务也不能排到就绪的 P0 之前。阻塞紧急处置或交付承诺的前置任务可以继承相应优先级。工作目录被占用、人工暂停、等待答复或依赖未满足时都会跳过。调度器不会代办审批。若名下存在不宜交给当前执行器的项目，请勿启用全局执行。

## 协作式抢占

发生资源竞争时，调度器可请求较低优先级任务让出资源。普通执行器在轮末到达 L1 检查点。支持 L2 的执行器监测 `HARNESS_YIELD_REQUEST` 指向的文件，保存进度并确认外部操作结果后，将本轮请求标记复制到 `HARNESS_YIELD_ACK` 指向的文件，成功退出。进程组退出、证据和检查点持久化后才可释放工作目录。

让出的任务携带剩余时间和轮次重新排队。续跑前核对任务定义、证据和工作区。启动结果不明或旧执行器可能仍有写入时，相关资源可能继续被占用。人工核对调度台账、执行检查点、进程组和外部操作结果后再处理。仅凭 PID 消失无法证明交付。

## 复现

在 rust/ 下构建，从仓库根目录运行 `sh tests/global-scheduler.sh`。测试使用临时工程师、两个仓库和脚本执行器，覆盖两级检查点，不访问模型服务。

`cargo test --test unified_task_list` 用真实二进制在临时 home 里跑统一任务清单夹具：同一工程师的两个项目、每种等待及原因、损坏记录进 `gaps`，以及另一名工程师的 home 不被读取。
