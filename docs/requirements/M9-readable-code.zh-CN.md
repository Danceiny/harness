# M9 · 编码：可读优先，性能是习惯

[English](M9-readable-code.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.4 |
| 跟踪 | [#190](https://github.com/Danceiny/harness/issues/190)、[#185](https://github.com/Danceiny/harness/issues/185) |
| 核对基准 | `00f1765` 加上 #190 的改动，2026-12-25 |

**有风险的改动由另一个会话读过，承诺变快的任务要拿出两次可比的运行，配置了却没人跑的 linter 会被点名。** 还不知道的是：
在别的仓库里，这些检查有多少次是白问；评审能不能真的找出缺陷。

## 需求与范围

代码是写给下一个人读的，好不好读不能由作者自己说了算。声称更快，就要拿出证据。靠三样东西落实：仓库自己的 linter、
中等以上风险的改动由他人独立评审、改动前后各跑一次基准。

不在范围内：另立一套代码风格；风险怎么算（[#185](https://github.com/Danceiny/harness/issues/185)）；注释（[M15](M15-comment-sicko.zh-CN.md)）。

## 设计

### 现在怎么工作

- `detect_gate` 只选一条命令：先找 `verify`、`check`、`test`、`ci` 目标，再用该语言常见的测试命令。
- **linter。** harness 认识 13 种 linter 的配置文件。顺着脚本往下看，闸门和项目检查项都没跑到的，`harness init` 和 `harness doctor`
  会说出来。`harness bootstrap --linters` 起草 `[[dod.item]]`：仓库有自己的 `lint` 脚本就用它，并说明配置里有没有限制复杂度。
  由人决定是否放进去，之后 Agent 没法悄悄去掉。
- **注释。** `harness comments scan --changed` 只看这个任务新增的注释（[M15](M15-comment-sicko.zh-CN.md)）。同一份草稿里有对应的检查项，默认注释掉。
- **独立评审。** `reviewed` 项记录任务自身改动的摘要：检出里比 `origin/main` 多出来的内容、本检出自任务开始以来提交且默认分支已收下的提交，加上未提交的改动；任务自身没有改动且工作树干净时跳过（#407）。P7 及以上的任务、涉及数据、契约、生产环境、钱、权限或 `[core]` 的改动，以及 `[risk.high]` 里的路径，都要求它，这就是本页说的「中等以上风险」。只有另一个会话或人能签字，再改动就重新打开。
- **数据。** 改动了代码，且标题承诺更快或更省，或交接里写了提升多少，就要求 `measured` 项：两次标明是基准的运行都通过，
  一次在改动所从读起的那个提交上，一次在当前代码上，命令和平台相同。也可以在交接里写 `## Measurements`。
- `[gates] interrogate_layers` 要求高层级任务提交对抗性评审报告，作者自己写也可以。
- `[dod] disable = ["measured"]` 或 `["reviewed"]` 可以关闭其中一项，会先问人。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 用项目自己的 linter | harness 自带一套规则 | 团队已经选好了规则，再来一套只会引发争论 |
| 扩展 `dod review` 已有的记录 | 新建评审记录 | 摘要、签字人和重新打开，在交付文件上都已可用 |
| 按会话区分评审人，不按模型 | 要求换一个模型 | 去掉作者视角靠的是全新的上下文；评审角色本来就分配给旗舰档 |
| 只看标题和交接里的性能说法 | 读每一条最终消息 | 两者都留在记录里，判断错了也容易看出来 |
| 两次有记录的运行 | 搭建基准测试服务 | 证据记录已经保存命令、输出、提交和机器信息 |

### 失效情形

- **评审人没看就签字。** harness 会要求写明读了什么、找了什么，但分不清是不是真的读了。每次评审发现多少问题，目前还没有统计。
- **一个人只有一个会话。** 可以由人在聊天或终端里签字，和放宽检查时一样。
- **linter 报的是历史问题。** 草稿会提醒先跑一遍。可以用工具自带的基线。
- **基准结果有波动。** harness 列出两次用时，但不作比较。波动范围要由基准程序自己打印。
- **标题只是听起来像性能。** 在 `## Measurements` 里如实写一行即可通过。
- **会话 id 不可靠。** 不报告会话的工具不能签字。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| linter：识别、未使用的、起草 | [linters.rs](../../rust/src/linters.rs) | `find`、`unused`、`render` |
| 改动的评审，以及性能结论的数据 | [fundamentals.rs](../../rust/src/fundamentals.rs) | `review`、`risky`、`gain`、`compared` |
| 识别验证命令 | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`、`node_command` |
| 带摘要、可要求他人签字的评审 | [tasks.rs](../../rust/src/tasks.rs) | `dod_review`、`attest_review`、`producer` |
| 交付文件的评审 | [delivery.rs](../../rust/src/delivery.rs) | `require` |
| 放宽检查时由另一个会话查看 | [loosened.rs](../../rust/src/loosened.rs) | `look`、`found` |
| 按层级要求的对抗性评审报告 | [interrogate.rs](../../rust/src/interrogate.rs) | `gate_problems_for`、`none_found` |
| 需要证据的结论 | [claims.rs](../../rust/src/claims.rs) | `SAYS`、`problems` |
| 方法 | [coding.md](../../rust/data/playbooks/coding.md) | `Without a comparable baseline, give the observation and the reason, never a gain` |

### 剩余工作

1. 在本仓库之外统计误报。完成标准：每项检查都公布比率。
2. 统计每次评审发现的问题数，让从不发现问题的评审人一眼可见。
3. 只在最终消息里出现的性能结论，现在没人发现。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 独立评审 | 由另一个会话或人签字的中等以上风险改动 ÷ 全部此类改动 | 100% |
| 评审发现的缺陷 | 评审发现的缺陷 ÷（评审发现的 + 合并后才发现的） | 只公布，不设目标 |
| 误报 | 评审认为不对的拦截和提示 ÷ 全部拦截和提示，按检查分别统计 | 不超过 10%，达到后才能拦截 |
| 有数据的性能结论 | 引用了两次可比运行的性能结论 ÷ 全部性能结论 | 100% |

### 用例

| 用例 | 预期 |
|---|---|
| 写了高风险改动的会话给 `reviewed` 签字 | 拒绝 |
| 另一个会话签字后，代码又改了一行 | 评审重新打开 |
| P5 任务改动 `[risk.high]` 里的路径 | 要求 `reviewed`；那里的测试和文档不要求 |
| 标题是「Speed up the order list」，没有基准记录 | `measured` 未完成，并说明两次怎么跑 |
| 两次运行的命令不同 | 不能比较 |
| 交接里写「The list endpoint is 3x faster」 | 要求 `measured` |
| 仓库配置了 linter，却没有任何地方运行 | `harness doctor` 提示一行，需要时可起草 |

### 已经跑过什么

2026-12-25，在 Linux 上：

- 上面的用例都是 `fundamentals` 和 `linters` 里的测试；`rust/tests/comments.rs` 用编译好的程序跑注释检查。
- **真实改动。** 重放了本仓库最近 182 次合并。注释检查只报了一次，而且报错了（「9 build flags」）。383 个提交标题里没有一个像性能结论，
  所以 `measured` 一次也没有要求。
- **别人的代码。** 在 3,175 个事先没看过的 Go、Python、Rust 和 JavaScript 文件里，扫描标出 102 条不同的注释。一位读者（Agent）看了其中
  100 条，约 12 条应该保留。精度 88%，低于要求的 90%，所以这个检查项默认关闭，由项目自己决定是否放进去。

### 说明不了什么

还没有比较过他人评审和作者自评，所以不知道能多发现多少缺陷。linter 只能量出它有规则的部分，量不出读者是否看得懂。

## 待决问题

- 对抗性评审报告是否也要由另一个会话来写？建议是，沿用同样的签字规则。
