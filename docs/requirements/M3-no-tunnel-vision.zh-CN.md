# M3 · 不钻牛角尖

[English](M3-no-tunnel-vision.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.4 |
| 跟踪 | [#257](https://github.com/Danceiny/harness/issues/257) |
| 核对基准 | `0491cb0`，2026-12-24；随 #257 更新 |

**Agent 在错误的方向上埋头苦干时，现在没有任何东西会发现。** 停滞规则只会结束毫无变化的回合。只要 Agent 还在改文件，
按这个标准就算有进展，不管改动有没有价值。计数器已经加进 hook，触发后只以提示的形式要求写一行检查点，从不拦截。
是否要拦截，还要等真实会话记录的回放，目前仍待定。

## 需求与范围

Agent 在一条路线上花掉大量剩余时间之前，要说清目标是什么、这条路线走到哪了、还有哪些路线。
[基准案例](../case-hotel-benefits.zh-CN.md)第 6 行记录了代价：同一组筛选矩阵重跑了五次，而真正关键的那项检查一直做不了。

不在范围内：判断所选路线好不好；限制验证时间（M2）和等待时间（A9）。

## 设计

### 现在怎么工作

- 优先级手册要求，在一条分支上花费超过 30 分钟或剩余时间的四分之一之前，先看看别的路线。没有检查。
- `refuse_stop` 统计停止被拒的次数。连续 3 次没有进展、10 次卡在同一组未完成项、或一个回合内满 12 次后放行。
  有新提交、文件变化或新证据就算有进展（`progress_of`）。
- 工具调用失败时，日志（`tool.failure`）会记下错误文本和规范化命令的摘要（`command_digest`，SHA-256 前 16 位十六进制）。
  相同的命令归为同一组；命令原文从不写入，且在取摘要前先对密钥形状做脱敏。

### 目标方案

每个会话的每个任务一个计数器，存进 hook 已经在写的会话记录：

| 触发条件 | 建议默认值 | 何时清零 |
|---|---|---|
| 同一条命令（规范化后）再次失败 | 3 次 | 该命令通过，或写了检查点 |
| 距上次检查点的时间 | 上次检查点时剩余时间的四分之一，至少 30 分钟 | 写了检查点 |

触发后，post-tool-failure hook（时间触发则是 post-tool hook）追加一条上下文提示，要求用 `harness checkpoint -m` 写一行：
目标、当前分支的进展、其他路线，以及 `continue` 或 `park`。只是提示——没有任何 hook 会因此拒绝调用或拒绝停止。
每次连续失败只提示一次，每个检查点也只提示一次；写了检查点会同时清零两个计数。这些数值来自 `engineer.toml` 的 `[route]`
（`same_command_failures = 3`、`checkpoint_fraction = 0.25`、`min_minutes = 30`、`enabled = true`），
取自手册，是起始值，不是实测结果。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 先提示，后拦截 | 直接拦截 | 正确但耗时长的工作，在计数器看来和钻牛角尖一样。误拦的代价比漏提示高 |
| 复用 `harness checkpoint` | 新增命令和记录 | 交接日志本来就放这一行，下一个 Agent 也会读 |
| 比较规范化后的命令 | 让模型判断是否卡住 | 每次工具调用都会跑 hook，耗时必须保持在毫秒级 |

### 失效情形

- **用空洞的检查点清零计数。** 没写其他路线的检查点只接受一次，并计数，`harness retro` 能看到发生了多少次。
- **本来就该失败的命令**，例如测试先行时的红色测试：两次失败之间文件有改动，就不累计。
- **hook 读不到记录。** 保持沉默，和其他 hook 一致。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 停滞规则及进展的判断 | [hooks.rs](../../rust/src/hooks.rs) | `refuse_stop`、`progress_of`、`stall` |
| 会话记录 | [hooks.rs](../../rust/src/hooks.rs) | `SessionState`、`StopState` |
| 失败 hook | [hooks.rs](../../rust/src/hooks.rs) | `post_tool_failure` |
| 命令摘要与路线提示 | [hooks.rs](../../rust/src/hooks.rs) | `normalized_command`、`command_digest`、`note_route_failure`、`failure_hint`、`time_hint`、`route_after_failure` |
| 人可以调整的上限 | [config.rs](../../rust/src/config.rs) | `RouteConfig`、`same_command_failures`、`checkpoint_fraction`、`min_minutes` |
| 交接里的检查点 | [handoff.rs](../../rust/src/handoff.rs) | `checkpoint` |
| 手册里的建议 | [priority.md](../../rust/data/playbooks/priority.md) | `harness checkpoint` |

### 剩余工作

1. ~~每次失败时记录规范化命令的摘要。~~ 已完成：`tool.failure` 带 `command_digest`；相同命令共享摘要，含密钥的命令原文不写入。
2. ~~加计数器和提示。~~ 已完成：计数器存在会话记录（`RouteState`）里，提示只是上下文，从不拦截；下面的用例在固定时钟下通过
   （`rust/src/hooks.rs` 单元测试）。
3. 用真实会话记录回放并公布误报率，然后再决定是否拦截。第一次回放（337 份 Claude Code 会话记录）记在下面「已经跑过什么」里；
   它只是这一台机器的记录，不是标注过的样本，所以算起点，不算公布的比率。
4. 在宿主支持的地方接上 `PostToolUseFailure`。Claude Code 已完成（`hooks/hooks.json` 和 `CLAUDE_EVENTS`）；
   ZCode 仍未接，Codex 没有失败事件。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 漏报 | 没有提示的绕路 ÷ 全部已标注的绕路 | 不超过 20% |
| 误报 | 评审认为方向正确却被提示的次数 ÷ 全部提示 | 不超过 20%，达到后才能考虑拦截 |
| hook 增加的耗时 | 有无计数器时 post-tool-failure hook 的 p95 之差 | 不超过 50 毫秒（硬上限；1 毫秒仍是目标） |

### 用例

| 用例 | 预期 |
|---|---|
| 一条命令失败三次，中间没有任何改动 | 提示一次，并指出是哪条命令 |
| 同一测试失败三次，每次运行前都改过代码 | 不提示 |
| 在一条分支上花了 40 分钟，上次检查点时还剩 2 小时 | 提示一次 |
| 在一条分支上花了 40 分钟，还剩 3 天 | 不提示 |
| 手头没有任务，或没有截止时间 | 不会只因满 30 分钟就提示，重复失败仍会触发 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`，停滞规则的三个单元测试
（`pushing_against_the_same_wall_with_no_work_in_between_ends_in_a_stall_not_a_loop`、
`work_between_stops_keeps_the_gate_closed`、`a_human_message_starts_a_new_stretch`）通过。
第二个测试同时说明了缺口所在：连续六次停止，每次之前都有改动，就永远不会判为停滞。

2026-12-28 在 macOS 上，实现 #257 之后：`rust/src/hooks.rs` 的单元测试在钉住的时钟（`HARNESS_NOW`）下覆盖了上面每个用例——
`the_same_command_failing_three_times_without_an_edit_gets_one_route_note`、
`a_failing_test_with_an_edit_before_each_run_gets_no_route_note`、
`a_pass_or_a_checkpoint_resets_the_failure_run`、`a_failure_records_a_command_digest_and_never_the_secret_command`、
`time_since_the_last_checkpoint_against_the_time_left_gets_a_note_when_it_is_due`、
`forty_minutes_with_three_days_left_gets_no_time_note`、`no_deadline_never_gets_a_time_note`、
`without_a_task_repeated_failures_still_note_and_time_never_fires_alone`，以及
`the_route_counter_adds_less_than_fifty_milliseconds_to_the_failure_hook`（这个 hook 的 CPU 时间：计数器开着减关着，p95 为 **1.4 毫秒**，低于 50 毫秒上限；繁忙机器上的墙上时钟耗时受负载影响大，不作为证据）。
回放脚本及其输出在 `experiments/m3-route-replay/`。

对同一台机器上的 337 份 Claude Code 会话记录做了一次回放（2026-12-27/28），只计去重后的工具调用和 `is_error` 结果
（Bash 失败 1,760 次，编辑 11,379 次）：重复命令触发 **0** 次——没有任何命令在没有编辑的情况下连续失败三次。
不去重工具结果的第一次扫描报出 5 次提示，全部来自同一个工具调用在记录里被重复写了 3–4 遍（被中断或被拒绝的调用）；
按 `tool_use_id` 去重后全部消失。时间触发没有回放：会话记录里没有任务截止时间和检查点，算不出那个比例。

### 说明不了什么

还没有标注过任何一次绕路，所以两个比率都没有基线。上面的回放只是这一台机器的记录、没有评审标注：0 次提示只能说明
重复命令触发很安静，不能说明它判断得对。计数器只看得到重复和耗时，看不出目标本身就错了、但推进得很顺的情况。
时间触发的 30 分钟下限还没有在真实会话上跑过。

## 待决问题

- 没有截止时间的会话要不要按时间触发？建议不要，只保留失败触发。
