# A10 · 要别人做的事先开口，不要最后才等

[English](A10-ask-first.md)

| | |
|---|---|
| 状态 | **已建成** |
| 版本 | 0.3 |
| 跟踪 | [#155](https://github.com/Danceiny/harness/issues/155)、[#156](https://github.com/Danceiny/harness/issues/156)、[#270](https://github.com/Danceiny/harness/issues/270) |
| 核对基准 | `61ef2efb`，2026-12-26 |

**任务需要别人做的事都有记录；还没问过任何人，就不能以“阻塞”为由放下任务。** 阻塞要指明承载它的那条已发请示，
发一条不相干的请示不再能换来放行。请示过了期限要有一个动作——跟进、约新期限、答复或撤回——每个期限只提醒一次。
`harness ask send` 不写编号时发出任务的全部草稿。

## 需求与范围

账号、权限、路由、评审，凡是要别人做的，都要尽早发现，马上发出，一直跟到有答复。
[基准案例](../case-hotel-benefits.zh-CN.md)第 5 行：供应商端点缺少路由，第 2 天提出，第 17 天才升级，第 25 天仍未解决。

不在范围内：不可撤销操作的批准（H5）；交给人决定的事项怎么排队（[#155](https://github.com/Danceiny/harness/issues/155)、[#156](https://github.com/Danceiny/harness/issues/156)）。

## 设计

### 现在怎么工作

- 任务记录旁的 `asks.json` 保存每条请示：做什么、找谁、为了什么、为什么这里做不了、何时要。状态从草稿到已发出，再到已答复或已撤回。
- 有四种发法：`notify` 运行工程师自己配置的命令，没有送达就报错；`engineer` 写进本机另一位工程师的邮箱；
  `human` 和 `other` 只是记下“已经交给人了”。
  `harness ask send` 写了编号就发那一条；不写编号就发出这个任务的全部草稿。
- 阻塞要指明承载它的请示：`harness task block --ask <id>`。这条请示必须在本任务上且已经发出；草稿、已答复或已撤回的会被拒绝并说明该怎么做。
  没指明请示、或指明的那条还没发出的阻塞，会被停止闸门拦下，并说明去添加请示、发出、再在阻塞上指明。
  不相干的已发请示不能换来放行。
- 请示过了 `by` 期限要有一个动作：跟进（`harness ask followup <id> --note "…"`，可带新期限 `--by`）、约新期限（`harness ask reschedule <id> --by <when>`）、
  答复（`harness ask answer`）或撤回（`harness ask withdraw --why`）。下一次检查——停止闸门或会话简报——会写明那个期限和这些命令一次；
  请示上记下该期限的 `reminded_by` 和 `reminded_at`，所以同一个期限不会再提醒，无论哪个检查先到。新期限到期前不出声，到期后提醒一次；
  已答复或已撤回的请示永不提醒。对过期请示的跟进本身就是对那个期限的处理。
- 简报会写“还没有请示”并附提醒，或写明几件事在等别人、最早从何时开始、几件已过期；过期还没提醒过的，会加上那一个动作。
- 停止闸门拦三种情况：阻塞没指明已发请示；草稿写了超过 30 分钟还没发；请示过期（每个期限一次）。
- `harness economics score` 把等别人的时间单独列出。同一小时里开着两条请示，只算一小时。

### 目标方案

1. 阻塞要指明对应哪条请示。发一条不相干的请示，不再能换来放行。**已建成。**
2. 请示过期后要有一个动作：跟进、改期、换一条不需要它的路线，或撤回。每个期限只提醒一次，不是每次停止都提醒。**已建成。**
3. 创建任务时，Agent 逐条想一遍验收项需要别人做什么。这一点仍是建议，因为 harness 不可能知道漏了什么。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 有记录，也有规则 | 发条聊天消息，口头答应跟进 | 口头答应随会话结束而消失。记录留在看板上，下一个 Agent 也看得到 |
| harness 不自动催 | 定时发送提醒 | 发给人的消息收不回来，由 Agent 在权限内决定 |
| 等待时间取并集 | 各条请示相加 | 同时问十个人，等的仍是一个小时 |

### 失效情形

- **说发了，其实没发。** 用 `human` 和 `other` 时，harness 只记 Agent 说的话，消息的出处可填可不填。
- **没人发现的需求。** 进行中的任务一条请示都没有，也不会被拦，只有提醒。
- **请示记录读不出来。** 这条规则就不作声，不会拦截。
- **答复没有解决问题。** 有答复，等待就结束。任务若仍然阻塞，闸门会再问一次：现在问了谁？阻塞指明的请示已答复或已撤回时会被拦下，并说明去解除阻塞或重新请示、指明新的那条。
- **提醒记了却被预算挤掉。** 过期提醒放在简报的必保部分（默认布局的正文、精简布局的必保块），所以记成已给出的提醒一定会显示。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 记录、发送、答复 | [asks.rs](../../rust/src/asks.rs) | `Ask`、`FollowUp`、`add`、`send`、`send_all`、`answer`、`withdraw` |
| 过期、等待时间、简报里的一行 | [asks.rs](../../rust/src/asks.rs) | `overdue`、`waiting`、`line` |
| 过期请示的一个动作，每个期限一次 | [asks.rs](../../rust/src/asks.rs) | `is_overdue`、`needs_reminder`、`due_reminders`、`record_overdue_reminders`、`reminder_text`、`followup`、`reschedule` |
| 阻塞指明它的请示 | [asks.rs](../../rust/src/asks.rs) | `block_ask_problem`、`require_for_block` |
| 把请示记在阻塞上 | [tasks.rs](../../rust/src/tasks.rs) | `Blocked`、`block_with_ask` |
| 停止规则和宽限期 | [asks.rs](../../rust/src/asks.rs) | `gate_problems`、`gate_problems_in`、`DRAFT_GRACE_MINUTES` |
| 规则在哪里生效 | [hooks.rs](../../rust/src/hooks.rs) | `crate::asks::gate_problems`、`crate::asks::record_overdue_reminders` |
| 简报里的提醒 | [brief.rs](../../rust/src/brief.rs) | `crate::asks::record_overdue_reminders` |
| 工程师之间的邮箱 | [brief.rs](../../rust/src/brief.rs) | `peer_pending`、`peer_reply` |
| 评分里的等待时间 | [economics.rs](../../rust/src/economics.rs) | `waiting_seconds` |

### 剩余工作

1. 目标方案第 3 点仍是建议；harness 不可能知道任务的验收项需要别人做什么。
2. 哪些事先送到人面前、什么时候送：[#155](https://github.com/Danceiny/harness/issues/155) 和
   [#156](https://github.com/Danceiny/harness/issues/156) 在产品之外有实验；在真实试点证明目标成立之前，默认仍是逐条提醒。

这两项都在 [#270](https://github.com/Danceiny/harness/issues/270) 之外；#270 的用例已建成并测试。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 多久开口 | 从首次记下需求到发出的时间，取中位数和最差值 | 中位数 10 分钟，最差 30 分钟 |
| 过期没人管 | 过期后一个工作日内没有任何动作的请示 ÷ 过期的请示 | 0 |
| 发现得晚 | 任务时间过半后才创建的请示 ÷ 全部请示 | 比基线下降 |
| 等待占比 | 等待时间 ÷ 墙钟时间，取自 `harness economics score` | 只报告，不设目标 |

### 用例

| 用例 | 预期 |
|---|---|
| 任务阻塞，没问过任何人 | 拦下，并给出发请示的命令 |
| 草稿写了 40 分钟还没发 | 拦下；只过了 10 分钟则放行 |
| 任务卡在路由上，却只发过一条借椅子的请示 | 拦下：阻塞没指明请示，借椅子的请示不算数。阻塞指明路由那条已发请示才放行 |
| 请示已过期，之后什么都没做 | 下一次检查（停止闸门或简报）要求处理一次；同一期限之后不再出声 |
| 同一条请示，已约好新的期限 | 到期之前不出声，到期后提醒一次 |
| 请示已答复，任务已解除阻塞 | 不出声 |
| `harness ask send` 不写编号，有两条草稿 | 两条草稿都发出，每条按单条发送的格式打印 |
| 没有请示也没有阻塞的任务 | 什么都不拦，什么都不写 |

### 已经跑过什么

2026-12-26 在 macOS 上，基于 `61ef2efb`：`cargo test --lib` 全部 1759 个单元测试通过，包括新增的
`a_block_names_its_ask_and_an_unrelated_sent_ask_does_not_release_it`、
`an_overdue_ask_is_reminded_once_per_date_and_followup_or_reschedule_moves_it`、
`a_blocked_task_is_released_only_by_the_ask_it_names`、
`an_overdue_ask_refuses_the_stop_once_and_a_new_date_silences_it_until_then`、
`an_overdue_ask_asks_for_one_act_in_the_brief_and_then_stays_quiet`、
`ask_send_with_no_id_sends_every_draft_of_the_task`、
`ask_followup_and_reschedule_record_the_act_and_move_the_date`、
`task_block_names_a_sent_ask_and_refuses_a_draft_unknown_or_answered_one`，
黄金语料、文档测试和 `make verify` 也都通过；证据编号见拉取请求。在临时主目录里用真实二进制和固定时钟跑过上面的用例：
借椅子的请示没有换来放行，指明已发的路由请示才放行；过期请示被拦一次、给出动作、之后安静；改期后的请示在新期限前不出声；
两条草稿在不写编号的 `ask send` 里一起发出；没有请示也没有阻塞的任务照常通过。所有引导 Agent 去阻塞的提示，现在都要求先发请示再用 `--ask <id>` 指明它。

[ATT-01](../../experiments/att-01/README.md) 用 20 条合成事件回放了一个待人决定的队列。它不联系任何人，也不属于产品。

[ATT-02](../../experiments/att-02/README.md) 在同一批合成事件流上对照逐条提醒与决策窗口：主事件流打断减少 50.3%，
没有新增超期或漏报，但另外 10,000 个合成日中有 10 天新增超期或漏报，因此默认仍是逐条提醒。处理分钟是模型假设，
不是实测，没有给任何真人计时。一条命令即可退回逐条提醒。

### 说明不了什么

这些运行没有问过任何真人，所以说明不了别人会不会更快答复。真实任务里多久才开口，也没有测过。
“不相干的请示不算数”是靠阻塞指明自己的请示来保证的；harness 不判断指明的请示是否对应当前需求。

## 待决问题

- 用 `other` 发送时，要不要必须填出处，例如消息链接？建议要，否则这条记录只是一句声明。
