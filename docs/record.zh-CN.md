# 关闭记录（Closure record）

[English](record.md)

成长属于工程师，而记录在模型更换后仍然存在。harness 在每次任务关闭时，从它已持有的事实里写下发生了什么——绝不来自模型自己的描述——`harness record` 则把这份记录以只读报告的形式读回来。

## 关闭行

`harness done` 关闭任务之后，二进制立即向工程师主目录的日志（`journal/YYYY-MM.jsonl`）追加一条 `closure` 行——该目录位于授权保护清单上，Agent 无法写入。这一行包含：

| 字段 | 保存什么 |
|---|---|
| `task`, `project`, `head`, `closed_at` | 任务 id、项目 id、检查运行时的提交、关闭时间 |
| `agent`, `model` | 会话的 Agent 和模型，来自 hook 写入的会话文件（`session.start` 也记录模型） |
| `dod` | 每个完成标准判定的条目：`id`、`source`、`status`、`evidence`（证据 id）、`exit_code`、`head`——直接复制到行上，使事实在证据保留期之后仍然存在 |
| `signals` | 该任务的 evolve 信号计数：`hand-fix`、`stall`、`correction`、`claim`（来自 `harness evolve list`） |
| `blocks` | 记录在该任务上的停止闸门拒绝（`stop.block` / `stop.stall`） |
| `messages` | 归因到该任务的人类消息：`total`、`decision`、`feedback`（来自收件箱） |
| `auth` | 该任务提交的授权请求：`requests`、`approvals`、`denials` |
| `layer`、`areas` | 任务写明的层级，以及它改动了哪些领域的文件（`[[owners.area]]`）；没有就不写 |
| `harness`、`knows` | 关闭时的 harness 版本，以及这位工程师当时有多少条教训、记忆和自己的 playbook |

日志只追加，这一行永不被改写。没有 closure 行的旧日志同样可用：`harness record` 会从任务留下的记录中，为每个 `task.state` done 行推导出一条 closure。

## 报告

```sh
harness record                       # last 7 days vs the 7 days before, every project
harness record --period 14d          # any duration: 7d, 14d, 30d, 2w ...
harness record --project demo        # one project id
harness record --json                # the same facts as JSON
```

按项目，把当前周期与上一个等长周期对比：

- **已关闭任务**——其他所有数字的分母。
- **每个已关闭任务的计数**——纠正、停止闸门拒绝、无支撑断言、决定、手工修复、停滞。
- **保留的检查**——每个用 `harness evolve keep` 保留的检查（或提升为检查的教训），按证据索引中标签为该检查 id 的行，分为受阻（非零退出）和通过（退出 0）。
- **授权使用情况**——请求、批准、拒绝、自动授予、按策略拒绝以及创建的长期授权。

**没有单一综合分**，也不会自动放松任何限制：报告是只读的，每个数字各自成立。

一个周期内关闭任务少于 3 个时**不可比较**——报告会明说，而不是用两个数据点算一个比率。跨越模型更换的周期**按模型分别并列报告**，绝不跨模型当作一条趋势：模型只与自身可比，且只有在两个周期内都至少有 3 个已关闭任务时才可比。

## 谁做过这样的事

```sh
harness engineer record                               # every engineer on this machine
harness engineer record --area payments --layer P7    # who has done P7 work, or above, on payments
```

一位工程师靠两样东西成长：harness 本身变好，以及自己积累的上下文。两样都会体现在做成的事上。这一页列出本机每位工程师在哪些领域、哪个层级关闭过任务：多少件没有被纠正，多少件经过别人评审，用的是哪个 harness 版本和模型，以及最近的任务。领域是一个项目，或项目在 `[[owners.area]]` 里写明的一块。同一位工程师可以在一个领域站得很高，在另一个领域还没有记录。

- 它帮你选谁来接下一件事。由你决定：不会自动分配，不打分，也不晋升。
- 层级是任务写明的。harness 不判断当时的思考是不是真到了那个高度。
- “没有被纠正”指没有人提反馈、没有重复纠正、没有退回结论、也没有人接手做完。没人看过的工作也算在内，所以要和评审数一起看。
- 这个版本之前关闭的任务没有层级和领域，列在所属项目下。
- 不读取其他组织的工程师，也不读取其他机器。

## 它不做什么

- 不做任何决定：记录不会改变任何自主权限、长期许可或闸门。
- 不重新打开已完成的任务，也不写收件箱。
- 保留检查上的来源键（`learned_by`、`learned_on`、`learned_from`、`door`、`measured`）属于另一个步骤。
