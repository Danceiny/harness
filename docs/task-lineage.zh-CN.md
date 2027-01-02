# 任务脉络——动态粒度、分叉、回写

[English](task-lineage.md)

**任务**是看板上的承诺单位（标题、目标、完成标准、截止时间）。真实工作不会停留在单一粒度：一次对话会派生出探针、子 Agent、并行假设和侧线。harness 对这一点的建模，既不强迫「一个巨型任务」，也不强迫「一堆无关的新任务」。

## 按责任分诊

用 `harness inbox route M-4 --input - --dry-run --json` 预览 Agent 提交的意图，默认只允许预览。
统一升级后，在 `.harness/project.toml` 的 `[project]` 下设置 `task_lifecycle = true`，去掉 --dry-run 后写入。
移除配置可停止新分诊和重开，已有记录仍可恢复、读取和履约。
格式见 `harness playbook task-lifecycle`。查询版本只记录动作，调查账差新建一个排队任务，询问已有故障的进展则给原任务增加答复责任。分诊本身不会执行业务命令。

用 `harness task obligations <id> --json` 查看本期责任。调查需要结论和可复核依据。
若用户提供反证，用 `harness task reopen <id> --cycle 1 --from M-7 --why "同批次仍有差额"` 让原任务重新排队，
旧结论保存在 closures。不同批次的独立事件另建任务。共用工程师目录的写入端需统一升级后再启用写入，
旧客户端无法执行新增约束。升级前只使用预览模式。

## 两层

| 层 | 角色 | 何时关闭 |
|-------|------|-------------|
| **父任务** | 叙事锚点、产品级完成标准、对人可见的承诺 | 父任务自己的 `harness done` |
| **分叉（Fork）** | 派生的会话/线程——探针、调查、委派运行 | 分叉更窄的完成标准；**回写**到父任务 |

分叉运行时，父任务保持**打开**。关闭分叉**不会**关闭父任务——而且只要有分叉未了结，父任务就不能关闭：
它的 `forks` 完成标准项不通过，并指出每个未了结的分叉。

## 分叉

```sh
# Parent is the task in hand (or `--task <parent-id>`)
harness task fork "Spike circuit breaker library" \
  --goal "pick one approach without blocking the main line" \
  --dod "Conclusion in handoff with evidence id"
```

- 与父任务属于同一仓库；在兄弟工作树里创建时分叉绑定到那个检出（`root`、`branch`、`checkout`、基线），
  改动从在那里开始时算起。`base` 在分叉时固定。
- **更轻的完成标准**——只包含这条线程必须证明的内容。
- 默认：**焦点移到分叉**；父任务变为 `paused`。用 `--no-focus` 让分叉排队。
- 在父任务上登记为 `forks[]`；子任务带有 `parent`。
- **依赖：** `--after <fork-id>`（可重复）或 `harness task needs <fork> -t <earlier-fork>` 把分叉排在兄弟分叉之后。
  会形成循环的依赖被拒绝，并写出循环。依赖未完成的分叉不会拿到焦点，也不会被队列或看板的下一个推荐，
  看板会写明它在等什么（`waiting for: …`）。
- **了结：** 分叉完成为 `done`，或写明理由取消（`harness task cancel <fork> --why "<理由>"`）才算了结；
  理由会写进父任务的交接。没有理由的取消不算了结。
- **整体搬走：** `harness task export <父任务> --with-forks` 会带上未完成分叉的交接、请示和证据；
  `harness task import` 把它们放进接收方的主目录，并重指向本地检出。

### 分叉 ID（召回）

```text
{parent-id}-F-{slug}[-{n}]
```

`-F-` 片段是刻意设计的：在 `tasks/` 下 `rg 'T-payments-20260301-.*-F-'` 可以列出挂在当天父任务下的每条线程。顶层 ID 形态见[任务 ID](task-ids.zh-CN.md)。

实现：[`tasks::fork`](../rust/src/tasks.rs)、[`tasks::task_id_fork`](../rust/src/tasks.rs)。

## 回写

当分叉得出结论时，事实必须向**上**流回父任务——否则父任务的交接会腐烂，而真相留在侧线对话里。

在分叉的 **`harness done`** 时（分叉全部完成标准项通过），harness 会：

1. 在**父任务** `HANDOFF.md` 日志中追加一行带日期的记录（`writeback from fork …`）。
2. 若分叉存在 **Current state** 小节，提取一段简短摘录。
3. 在分叉上设置 `writeback_at`（幂等）。

手动重试：

```sh
harness task writeback --task <fork-id>
```

人的经验法则：回写之后，**重新聚焦父任务**，把分叉的结论并入父任务交接的 **Decisions** / **Next steps**——回写是审计轨迹，不是集成的替代品。

## 无界深度

分叉可以再分叉（`parent` 链）。看板优先级和完成标准保持**按记录**；召回使用：

- `index.json` 的 `parent` 字段
- `rg -F '-F-'` 或父任务 slug 前缀
- `harness task show` → Parent / Forks

## 关闭后的追问（你的「later someone asked」循环）

父任务已经 **`done`**——承诺已交付——但问题仍会到来。每个问题是一条简短的**追问（inquiry）**线程，而不是重新打开父任务。

```sh
harness task focus T-payments-20260301-add-retry   # or --task on inquire
harness task inquire "当时为什么没选 HedgingStrategy B？" \
  --goal "新同事在复盘邮件里问的"
```

| 组成 | 行为 |
|-------|----------|
| **ID** | `{parent-id}-Q-{slug}`——`rg '…-Q-'` 列出后续每个问题 |
| **上下文前缀** | 新追问的交接 **Current state** 包含父任务的 **`## Inquiry archive`**（此前所有问答） |
| **回答** | 你在追问线程里工作（读代码、日志、证据）；答案写好时 `harness done` |
| **回写** | 把 **Q + A** 追加到父任务的追问档案与日志——档案会成为**下一次提问的前缀** |

父任务记录保持 `done`；档案无限增长。分叉（`-F-`）用于父任务**打开期间**的工作；追问（`-Q-`）用于**关闭之后**。

### 问题横跨多个任务时

真实故事会跨任务（支付重试**和**网关上线）。两种机制：

1. **`related`**——任务记录上的持久链接：

   ```sh
   harness task relate T-gateway-… T-payments-…
   ```

   此后对网关任务的每次 `inquire` 都会加载**两边的**结论与追问档案（先父任务，再按顺序加载 `related`）。

2. **`--context`**——仅针对本次问题的一次性额外任务：

   ```sh
   harness task inquire "端到端超时谁拍板的？" \
     --task T-gateway-… \
     --context T-payments-… --context T-oncall-…
   ```

   追问记录在 `context_tasks` 中保存拼接后的集合，便于查看本次范围。回写仍然落在**追问父任务**（`--task` 或焦点所在的任务）上；其他任务保持只读上下文，除非你单独对它们发起追问。

### 语义建议（运行时桥，不是内核图）

**无向的**「这些任务属于同一件事」需要**语义检索**——而不是 `root`/日期启发式。内核暴露命令；**索引与搜索在运行时**（[任务召回桥](task-recall-bridge.zh-CN.md)）。

| 机制 | 角色 |
|-----------|------|
| `task relate` / `--context` | 你愿意背书的**显式**边 |
| `task suggest-context "<question>"` | 向桥询问排序后的本地 `T-…` id |
| `inquire --suggest` | 把桥的命中并入本次追问的上下文（不会静默 `relate`） |
| `[task_recall] suggest` / `index` | 一行子进程 hook（OpenClaw 式易用性） |

`provider = auto`：先跑自定义 `suggest` 命令，否则 OpenViking，否则带文档链接的 fail-closed。在配置桥之前，只用显式 `relate` 和 `--context`。

实现：[`task_recall.rs`](../rust/src/task_recall.rs)、[`tasks::inquire`](../rust/src/tasks.rs)、[`handoff::multi_inquiry_context`](../rust/src/handoff.rs)。

## 这不是什么

| 模式 | harness 方式 |
|---------|---------|
| 从收件箱新建顶层任务 | `harness task new --from M-n` |
| 没有脉络的侧线工作 | 对独立任务执行 `harness done --task <id>` |
| 关闭整个工作 | 分叉回写关闭或显式豁免后，父任务 `done` |

## 相关

- [概念——任务](concepts.zh-CN.md)
- [任务 ID](task-ids.zh-CN.md)
- [交接](concepts.zh-CN.md#交接)

## 评估项目试用

本地运行 `python3 scripts/task-lifecycle-replay.py labels.jsonl capture.jsonl`。
每行一个消息对象，按 id 和 parts 中的 part_id 对齐。独立标注 route 及已有任务的 target，
采集同一组标识下的分诊预览 JSON。停止检查用例需标注布尔值 released。
测试程序实测后可在采集文件中补充 released、manual_calls、duplicate_tasks 和
unauthorized_releases。工具读取这些测量值，不从消息推断。退出码 0 表示测量齐全且无差异，
1 表示发现错误，2 表示输入非法，3 表示测量不全。采集结果留在本地。
用 `python3 scripts/task-lifecycle-replay-test.py` 验证评估程序。
