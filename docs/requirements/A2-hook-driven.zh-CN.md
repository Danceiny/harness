# A2 · 由 hook 驱动，不靠人催

[English](A2-hook-driven.md)

| | |
|---|---|
| 状态 | **已建成** |
| 版本 | 0.1，0.3 加强 |
| 跟踪 | [#196](https://github.com/Danceiny/harness/issues/196)、[#199](https://github.com/Danceiny/harness/issues/199) |
| 核对基准 | `0491cb0`，2026-12-24 |

**活没干完就想停的 Agent 会被拦下，并被告知接着做什么。** 目前在 Claude Code 和 Codex 上确实能拦。ZCode 按公开契约接入，
没有在这里端到端跑过。没有 hook 的工具要用 `harness drive` 从外部反复启动。催促是有上限的：一直没有进展的 Agent 会停在“停滞”状态，交给人处理。

## 需求与范围

工作要一直推进，直到完成、卡在人身上，或者人发话放下。不该再有人去敲“继续”。
[基准案例](../case-hotel-benefits.zh-CN.md)第 1 行：76% 的墙钟时间没有 Agent 在运行，人发了 23 次“继续”之类的催促，问了 49 次进度。

不在范围内：同时跑几个任务（A8）；发现方向走错（M3）。

## 设计

### 现在怎么工作

- 有下列情况之一，`stop` 就会拦住：任务有未完成项、人的消息没有分类、完成声明背后没有运行记录、任务阻塞了却没问过任何人、
  最后一条消息形式不合格（X1）。拦下时会说明下一步。
- 手头没有任务时，只有本轮明确要求推进队列，`advance_queue` 才会拦一次并点名下一项可执行的任务。
  普通问答和单项交付不会因此被打断。既不发送提问也不附带答复的宿主保留原有的一次提醒。
- 任务已完成、任务阻塞且已向某人发出请示，或人说了停，就放行。
- 防止死循环：没有进展被拦 3 次、卡在同一组未完成项被拦 10 次，或一个回合内被拦 12 次，下一次停止放行，
  任务标为停滞并通知人。ZCode 一个回合最多拦 3 次。
- 会话在等后台 Agent，或在等 harness 运行的检查时，可以停一次，那项工作结束后会唤醒它。
- `harness drive` 启动工具的无界面命令，评估完成标准，然后再次启动，默认最多 6 轮或 2 小时。结束时任务仍未完成，就标为停滞并通知人。

各级别的含义见[集成文档](../integrations.zh-CN.md)：

| 级别 | 工具 | 靠什么约束 |
|---|---|---|
| `enforced` | Claude Code、Codex | 停止闸门，在真实客户端里跑过 |
| `documented` | ZCode | 同一道闸门，用记录下来的事件格式测过，没有真实会话 |
| `experimental` | Gemini CLI、OpenCode、GitHub Copilot 等 | 公开契约或借用的适配器，没有人验证过 |
| `contract` | Qoder、MiniMax Code、dsh | 只有文字约定，要配合 `harness drive` |

### 目标方案

以下几点必须一直成立：

1. 停止时不运行任何慢命令。带命令的验收项，只认同一份文件内容上的运行记录。
2. 闸门读不到记录时，要说出来并拦住，但最后仍交到人面前，不会死循环。
3. 只有留下真实运行的记录和工具版本，级别才能上调。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 用工具自己的停止 hook | 起一个守护进程，监视并重启 Agent | 工具本来就知道回合何时结束。守护进程是 harness 不该长出来的部分 |
| 到上限就标为停滞 | 一直拦下去 | 关不掉任务的 Agent，最终必须让人知道 |
| 其余工具用 `harness drive` | 每个工具写一个驱动 | 每个工具一行启动命令，配置即可。harness 永远不当 Agent |

### 失效情形

- **没有会话就没有 hook。** 工具关了或配额用完，没有东西会重新启动它。看板上看得到未完成的工作，但要靠人或定时器来启动。
- **工具设置里有 `disableAllHooks`。** 什么都拦不住。`harness doctor` 读得到这个配置时会警告。
- **drive 只补上停止闸门，不补授权闸门。** 没有 hook 的工具，在某一轮里仍可能执行不可撤销的命令。
- **动了，但没有推进。** 每次停止前改一点也算进展，靠同一组未完成项最多 10 次的上限来结束。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 停止闸门、上限和停滞 | [hooks.rs](../../rust/src/hooks.rs) | `stop`、`refuse_stop`、`progress_of`、`stall` |
| 下一个任务、后台工作 | [hooks.rs](../../rust/src/hooks.rs) | `next_in_queue`、`background_waits` |
| 配置 | [config.rs](../../rust/src/config.rs) | `StopConfig`、`max_blocks_without_progress`、`max_blocks_same_gaps`、`max_blocks_per_turn` |
| 外层循环 | [route.rs](../../rust/src/route.rs) | `drive`、`continue_prompt`、`runner_argv` |
| 命令 | [commands/route.rs](../../rust/src/commands/route.rs) | `cmd_drive` |
| 工具及其级别 | [integrations.rs](../../rust/src/integrations.rs) | `enforced`、`documented`、`experimental` |

### 剩余工作

1. 在真实会话里跑 ZCode，再用 drive 给 Qoder 和 MiniMax Code 各跑通一个任务。完成标准按
   [#196](https://github.com/Danceiny/harness/issues/196)，没有触发的也要写明。
2. 测出最要紧的数：真实任务里人催了几次。完成标准：[#199](https://github.com/Danceiny/harness/issues/199) 给出人工介入的次数和分钟数。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 催促次数 | 与任务关联、不含决定的短消息数，例如“继续”，由 `harness economics score` 统计 | 基准任务上为 0，原来是 23 |
| 有活却闲着 | 有进行中的任务但没有 Agent 在跑的时间（不含等人）÷ 墙钟时间 | 不超过 10% |
| 误拦 | 评审认为本该放行的次数 ÷ 复核过的拦截次数 | 不超过 5% |
| 死循环 | 拦截超过 12 次的回合数 | 0 |

### 用例

| 用例 | 预期 |
|---|---|
| 有一个未完成项时停止 | 拦下，并指出是哪一项 |
| 拦了三次，什么都没变，第四次停止 | 放行，任务标为停滞并通知人 |
| 任务阻塞，且已向某人发出请示 | 放行 |
| 人说“停”，消息已按此分类 | 放行，任务暂停 |
| 无界面工具每次都以 0 退出，却从不关闭任务，限 2 轮 | 2 轮后结束，标为停滞，退出码 2 |
| 从未运行 `harness init` 的仓库 | 保持沉默 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`：`hooks::` 选中的 103 个测试、`route::` 选中的 38 个测试和 `golden_hooks_v1` 都通过，
包括 ZCode 的 `three_refusals_then_the_turn_ends` 和 drive 的
`an_agent_that_never_finishes_ends_stalled_and_the_human_is_told`。又在临时主目录里用真实二进制跑了第二和第五个用例，
任务状态和退出码与预期一致。当时没有配置通知渠道，无界面工具是一个替身脚本。

更早的时候，用脚本模拟的模型接口跑过真实的 Claude Code 客户端，记录在[集成文档](../integrations.zh-CN.md)里。
当时的 harness 还是 Python 版，换成二进制后没有重跑。

### 说明不了什么

这些运行里，没有模型真的自己把任务做到完成。基准案例的数字来自没有 harness 时的工作，对照运行还没有做。

## 待决问题

- 有未完成工作却没人启动时，要不要由定时器拉起？建议交给操作系统或 Agent 工具，只在文档里给出 `harness drive` 的用法。
