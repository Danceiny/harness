# M13 · 长任务

[English](M13-long-tasks.md)

| | |
|---|---|
| 状态 | **已建成** |
| 版本 | 0.5 |
| 跟踪 | [#261](https://github.com/Danceiny/harness/issues/261) |
| 核对基准 | `0491cb0`，2026-12-24 |

**一个长任务可以跨会话、跨机器接着做，大任务也能拆成几块又合得起来。** 分叉（fork）让每一块有自己的记录和验收；
各块可以等兄弟分叉（循环依赖会被拒绝），有分叉没了结时父任务不能关闭，分叉绑定到接手它的检出并在那里检查，
导出父任务时可以带上它未完成的分叉。

## 需求与范围

几天的工作要拆成几块。每块有自己的完成标准，并知道自己要等哪几块。所有块完成、并且整体重新检查过，才算完成。
任何机器上的任何会话都能从最近一次检查点接着做。

不在范围内：同时推进多块（[A8](A8-front-desk.zh-CN.md)）；驱动长时间无人值守的目标，这仍由 LoopX 负责。

## 设计

### 怎么工作

- **拆块。** `harness task fork` 创建子任务，有自己的验收、截止时间、交接和检出绑定，并登记在父任务上。
  `--after <fork-id>`（或 `harness task needs <fork> -t <part>`）把一块排在兄弟分叉之后；会形成循环的依赖被拒绝，并写出循环。
  依赖未完成的分叉不会被队列或看板的下一个推荐，看板会写明它在等什么。
- **父任务要等。** 只要有分叉没了结，父任务的 `forks` 完成标准项就不通过，并指出每个未了结的分叉。分叉完成为 `done`，
  或写明理由取消（`harness task cancel <id> --why "<理由>"`），才算了结；没有理由的取消不算。理由会写进父任务的交接。
  没有分叉的任务没有 `forks` 项，行为不变。
- **每块有自己的位置。** 在同一仓库的另一个检出（链接工作树）里接手时，分叉随之移过去（`root`、`branch`、`checkout`、基线），
  它的改动从在那里开始的地方算起，并在那个检出里检查，而不是父任务的检出。
- **整体搬走。** `harness task export <父任务> --with-forks` 会带上未完成的分叉（各自带交接、请示和证据；已关闭的分叉不带）。
  `harness task import` 把父任务和分叉放进接收方的主目录，并把它们重指向本地检出；接收方可以接着做下一个就绪的块。
- **接着做。** `harness checkpoint` 写下交接，供下一个会话读取。分叉还能再分叉。父任务完成后，`harness task inquire`
  用来回答后来的提问，`harness task relate` 把同一件事的任务连起来（[任务谱系](../task-lineage.zh-CN.md)）。
- **无人值守。** `harness drive` 反复启动 Agent 工具，直到任务完成、受阻或预算用完。项目绑定 LoopX 后，每个新任务会映射成一个 todo，
  完成它时运行 `harness dod check`。

### 目标方案

**依赖。** 分叉可以按 id 写明需要哪几块。这几块全部完成后，它才就绪：

```text
schema ──► writer ──► 父任务：在合并后的树上跑完整闸门
   └─────► reader ──┘
```

队列和看板只推荐就绪的块，并说明其他块在等什么。会形成循环的依赖在建立时就拒绝。

**父任务要等。** 只要有分叉没完成，父任务就有一个未完成项，写明是哪个分叉。分叉完成，或写明理由取消，才算了结。
父任务自己的验收仍要在最终的树上运行：各块单独通过，不能证明合起来没问题。

**每块有自己的位置。** 在同一仓库的另一个检出里接手分叉时，分叉随之移过去，并在那里检查。它的基线是开始时的提交。

**整体搬走。** 导出父任务时可以带上未完成的块，每个文件仍和现在一样附摘要。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 扩展分叉 | 新建一种子任务记录 | 分叉已有父任务、验收、交接和写回，只缺先后关系 |
| 依赖写在任务记录里 | 先后关系交给 LoopX | 父任务能否关闭由这里决定，而且多数项目不用 LoopX |
| 由 Agent 提出怎么拆 | 由 harness 拆分 | 拆分需要判断，harness 自己没有模型 |
| 所有未完成的分叉都拦住父任务 | 只拦标为必需的 | 没做完的探索也是事实，值得写一句理由再取消 |

### 失效情形

- **拆得太碎。** 每块都要维护一份交接。回顾时会显示有多少块几分钟就关了。
- **某块取消了，但别的块需要它。** 依赖它的块保持未就绪，看板指出被取消的是哪一块。
- **两块改了同样的行。** 各自都能通过。冲突在合并时暴露，由父任务的闸门决定。
- **没有依赖字段的旧记录。** 照常读取，父任务的新检查项会立即列出未完成的分叉。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 分叉、写回、关闭 | [tasks.rs](../../rust/src/tasks.rs) | `fork`、`fork_after`、`spawn_lineage`、`writeback_to_parent`、`close`、`fork_gate`、`is_fork`、`fork_settled`、`forks_of` |
| 依赖与就绪 | [tasks.rs](../../rust/src/tasks.rs) | `add_dependency`、`drop_dependency`、`waiting_for`、`is_ready` |
| 检出绑定 | [tasks.rs](../../rust/src/tasks.rs) | `bind_checkout`、`fork_checkout` |
| 检查点和交接 | [handoff.rs](../../rust/src/handoff.rs) | `checkpoint`、`section_excerpt` |
| 搬运单个任务 | [bundle.rs](../../rust/src/bundle.rs) | `export`、`import`、`NOT_CARRIED`、`ExportOptions`、`prepare_export_task`、`Imported` |
| 无人值守循环 | [route.rs](../../rust/src/route.rs) | `drive`、`continue_prompt` |
| LoopX 桥 | [loopx.rs](../../rust/src/bridge/loopx.rs) | `push`、`validation_command`、`status_pull` |
| 停止时推荐下一个任务 | [hooks.rs](../../rust/src/hooks.rs) | `next_in_queue`、`session_task` |

### 已完成

1. 有未完成的分叉时拦住父任务：`tasks::evaluate` 里的 `forks` 项（`tasks::fork_gate`），完成或写明理由取消后放行。
2. 分叉绑定到接手它的检出：`focus_in` 调用 `tasks::bind_checkout`，创建时用 `tasks::fork_checkout`；改动检查使用分叉自己的基线和 root。
3. 依赖、就绪判断和拒绝循环：`tasks::fork_after`、`tasks::add_dependency`、`tasks::waiting_for`、`tasks::is_ready`；
   队列（`hooks::next_in_queue`）、`done` 的下一步提示、看板文本和看板 JSON 的 `waiting_for` 字段都会跳过或写明未就绪的分叉。
4. 导出父任务时带上未完成的块：`bundle::ExportOptions::with_forks`、嵌套的 `Bundle`、递归的
   `prepare_export_task` / `check_bundle_at` / `render_bundle`，以及 `Imported::forks`。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 父任务过早关闭 | 仍有分叉未了结就关闭的父任务 ÷ 全部有分叉且已关闭的父任务 | 0 |
| 推荐错误 | 推荐了依赖未完成的块的次数 ÷ 全部推荐 | 0 |
| 顺利接手 | 下一个会话不用问就说对下一步的中断块 ÷ 全部中断的块 | 不低于 90% |
| 晚发现的集成缺陷 | 由父任务闸门首次发现的缺陷 ÷ 该任务的全部缺陷 | 先只报告，不设目标 |

### 用例

| 用例 | 预期 |
|---|---|
| 父任务各项通过，还有一个分叉在排队 | 未完成，`forks` 项指出该分叉 |
| 写明理由取消该分叉 | 父任务可以关闭，交接里能看到理由 |
| B 要等 A，B 是 P0，A 是 P1 | 推荐 A，B 显示为在等 A |
| B 已依赖 A，又添加 A 依赖 B | 拒绝，并写出循环 |
| 在第二个工作树里接手分叉，并在那里改文件 | 这是该分叉的改动，在那里检查 |
| 两块各自通过，合并后有测试失败 | 父任务保持未完成 |
| 反例：没有分叉的任务 | 没有变化 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`，运行 `cargo test --lib`：`fork`（2 个通过）、`inquir`（3 个）、`bundle`（15 个）、
`route::tests`（38 个）和 `loopx`（21 个，用的是 LoopX 的替身）。三个缺口是在临时 home 中，用临时仓库的两个工作树看到的。
2026-12-28 四项都已实现，并在临时 `HARNESS_HOME` 下跑过对应测试（`cargo test --lib` 的分叉、循环依赖、就绪判断、
检出绑定和任务包测试，以及 `rust/tests/docs.rs`）。LoopX 桥以前用真实工具跑过（[集成](../integrations.zh-CN.md)），今天没有重跑。

### 说明不了什么

还没有真实任务这样拆过，不能说拆分节省时间。反面的经历有记录：[基准案例](../case-hotel-benefits.zh-CN.md)
在一个会话里经历了 54 次压缩。拆得再整齐，也可能从一开始就拆错了。

## 待决问题

- 没有自己验收标准的分叉，要不要在创建时就拒绝，而不是等到关闭时？建议：被别的块依赖时拒绝。
- LoopX 需要知道依赖吗？建议等它公开的接口支持时再映射。
