# 怎么算一笔合格交付花了多少

[English](deliveries.md)

## 日常工作不用登记

一次发布检查失败，随后格式检查通过。重新接手时，`harness brief --resume` 会同时给出最后一次通过和之前另一个检查的失败凭据。用同一命令重试通过后，接手提示自动消失，复核页仍能查到原失败。

- `harness review` 在能关联本地任务时直接展示检查，优先列出最近一次失败和重试。分支复核只展示凭据和版本关系，不回显命令参数。任务记录不能证明分支当前状态。
- `harness done` 复用当前项目的证据索引，按任务自动汇总。最后一次仍失败的检查会附一条查证入口，无需另建交付单。失败、重试和超时都保留，关单条件不变。
- `harness record` 在两个时间段分别报告有汇总的任务数、有检查的任务数、检查总数、非零退出数、重试后通过与最后一次失败的命令数。旧任务没有汇总时保留未知。按完整命令的本地摘要归并重试，旧索引的命令缩写相同时，会核对本地封存的完整命令。每次最多核对 64 条候选记录，每条元数据上限 64 KiB，封存链读取最后 4 MiB。记录缺失、被改动或超出范围时仍分开显示，历史关单不改写。命令相同也可能运行在不同版本和环境。

本地汇总默认生效。已有授权的[统计通道](telemetry.zh-CN.md)自动汇报关单数、有检查的关单数、检查数、非零退出数、重试通过的命令数和实际展示检查的复核次数。只发聚合计数，不发任务、命令、摘要、日志或凭据。没有已授权的接收端就留在本地，统计故障不会阻止工作。

只有需要把跨仓任务归到同一笔业务、计入真实人工时间或核对使用方验收时，才需要补充下文的业务事实。普通工作不必运行这些命令。等待时间、检查次数和任务完成都不能换算成人工节省或业务验收。

## 复算一批业务交付

在仓库根目录用开发版读[匿名样例](../rust/tests/fixtures/deliveries.json)。保留原始输入，JSON 结果里的尝试、事件和调用 ID 都可以回查。

```sh
cargo run --manifest-path rust/Cargo.toml -- record --deliveries rust/tests/fixtures/deliveries.json --json
```

安装支持该选项的版本后可以用 `harness record --deliveries FILE --json`，去掉 `--json` 看摘要。单独运行 `harness record` 仍按任务关单对比。交付报告的项目和时间来自文件，不要混用 `--project` 或 `--period`。这个命令只读本地导出，不会自行认定两条需求相同、联系客户或上传历史。

## 直接从任务准备复核材料

已有本地任务可以直接执行 `harness delivery review -t TASK`。它按任务整理成功和失败的运行、版本变化、工作区是否有未提交改动、完成条件及其凭据，标出需要独立核查的缺口。可以用 `--json` 交给下一个会话。无需先登记，不会重跑测试或签字。跨仓任务分别核对各仓。

需要显式关联业务交付时，每个任务登记一次。下例用的是示意编号，请换成可回查的短引用。默认作用于手头任务，关单后可用 `-t TASK` 补记。

```sh
harness delivery track --id order-9 --link request-9 --kind portal --complexity small --model m1
harness delivery review --record-use
harness delivery use --capability portal-probe --version abc123 --evidence probe-run-91
harness delivery effort --entry person-91 --activity review --minutes 4 --wait 45 --evidence note-91
harness delivery effort --entry person-92 --activity repair --minutes 2 --evidence note-92 --complete
harness delivery outcome --entry ship-9 --event delivered --source operator --evidence release-9
harness delivery outcome --entry accepted-9 --event accepted --source recipient --evidence receipt-9
harness delivery report
harness delivery report --export > cohort.json
harness record --deliveries cohort.json --json
```

- 同一交付有多个任务时沿用相同的交付编号和分组，每次尝试从该任务创建时算起。之前的准备工作也要关联进来。重试沿用同一条目编号，重复提交不重复计费，冲突值会报错。只有实际开展配对实验时才用 `--case` 和 `--arm`。
- 人工活动可填决策、审查、修复、维护或其他，主动分钟与等待分钟分别记录。尚未记全时只给已知小计。最后一笔加 `--complete`，也可原样重放最后一笔并加这个标记。追加新活动重新打开核对。确认全程无人参与才能用 `harness delivery effort --none --evidence receipt-0`。某笔时长缺失时总量仍然未知。
- `--record-use` 自动记录本次复核材料的生成凭据和工具版本，只能证明材料已生成。外部能力要记录实际调用、版本和该单的凭据。确认没有使用时才用 `harness delivery use --none --evidence inventory-0`。缺少清单时保留未知。
- 事件默认取当前时间，可用 `--at` 补录 RFC3339 时间。回访默认观察 7 天，可用 `harness delivery report --window 14` 查看 14 天口径。报告列出需要回访的单。发生回滚记 `--event rollback`，原缺陷重开记 `--event reopened`，失访记 `--event lost_followup`。
- 验收需要接收方或有权验收的负责人明确确认。CI、技术检查、合并、等待时间、用户沉默都不能作为验收。工具能过滤常见 CI 引用和来源标签，签收人的身份与授权由记录者核实。
- 数据只写入当前工程师的项目目录。报告会读取已关联的本地任务文件，清理任务前先导出。跨仓沿用同一交付编号，在相同截止时间合并各仓导出的交付行。不自动联系用户。无需录入原始命令或对话，共享前检查引用是否可披露。

验收事件的 `source` 需要明确写为 `recipient` 或 `owner`。旧文件仍可读取，来源不明的验收写入 `ignored_acceptance` 并注明原因，不计为合格。观察期内发生 `rollback` 计入返工并否决合格。只记录了部分人工活动时，给 `cost.decisions` 同级的 `decisions_complete` 填 false。

每次尝试的 `capabilities` 数组逐项写 `id`、`version`、`evidence`。空数组代表已确认没有复用，缺少清单则暂停归因。每个案例两次基线的能力清单都要一致，候选组要在全部案例中新增或升级相同的能力版本，并保留无关能力。难度、类型或模型未知时不比较。执行者实际调用能力与接收方后来复用交付物分开记录。

## 手算一次

| 交付 | 尝试 | 人工分钟 | 等待分钟 | 输入 / 输出 Token | 美元 | 送达耗时 | 七天后 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| A | 3 | 8 | 120 | 9000 / 3000 | 1.00 | 60 分钟 | 验收并采纳 |
| B | 1 | 4 | 0 | 2000 / 1000 | 0.25 | 30 分钟 | 验收后原缺陷重开 |

A 的前后端各关一个任务，一次失败测试仍有消耗。同一审批的两条提醒不增加介入次数。并行等待各一小时，累计为 120 分钟。首次送达只过了 60 分钟。两笔送达耗时中位数 45 分钟。

合格率和返工率各 50%。每笔合格交付的人工投入为 (8 + 4) / 1 = 12 分钟，另有 11000 输入、4000 输出和 1.25 美元。样例只有基线组，不能判断是否节省。删去 B 的 `human_minutes` 后，人工已知小计为 8，人工总量与单位投入为 `null`，其他列不变。

## 从实际记录准备输入

先选定一批工作，包含尚未交付和失败的尝试。每笔带齐截至 `as_of` 的全部投入，跨月任务保留前月尝试。不要把当月全体用量除以当月关单数。使用授权的导出，只填可回查的短引用。证据的真实性、关联和覆盖范围由整理人核对。

1. 文件根部给出 RFC3339 截止时间 `as_of`、正整数 `window_days` 和 `deliveries` 数组。每笔给出稳定的 `id`、双方认可的关联凭据 `link`、`kind`、`complexity`、模型版本 `model`、实验组 `arm`。跨仓行用相同 ID、凭据和分组。缺 ID 或关联凭据的尝试、事件单列。独立追问另开 ID。配对用 `case` 指明相同输入的版本或摘要。
2. 每个 `attempts` 条目有全局唯一的 `id`、`project`、`task`、`evidence`、`started_at`、`status`。状态可取 `running`、`failed`、`timed_out`、`merged`、`closed`、`reopened`。仅 `running` 省略 `ended_at`。时间用 RFC3339。可将本地日志的 `closure` 或旧版完成态 `task.state` 行放入根部 `journal` 数组，按项目、任务和结束时刻匹配 `closed`。能匹配时取验收证据号，未匹配的关单另列。工程关单不会产生业务验收。
3. 尝试的 `cost.usage` 可放入用量文件的原始调用行或样例中的计费行。普通输入不含缓存读写，缓存量在调用明细中单列。按调用 ID 补齐缺项，同一次调用跨主会话和委托会话只计一次。缺价格时费用保持未知。旧版计量可能已把未报告的数量写成零。原始凭据能确认缺失时，改用省略该字段的计费行导入。`cost.decisions` 用决策 ID 去重，人工和等待分别取明确记录的分钟数。没有记录用缺省或 `null`，确认没有发生才用 `[]`。同一事实不能划给两笔交付，已知数值冲突会报错。
4. 每个 `events` 条目带 `id`、`at`、`kind` 和 `evidence`。首次 `delivered` 开启观察窗，按 UTC 每天 24 小时，含起止时刻。窗内 `accepted` 且满窗、无失访和否决项才合格。`rejected` 与原缺陷 `reopened` 分别否决。`lost_followup`、缺验收或窗口未满时，未确定的结果留空。另记 `adopted`、`reused`、`recommissioned` 和有实收凭据的 `paid`。回访任务、文件交集、付款意向只能作为核查线索。严重漏验 `severe_miss`、越权 `unauthorized` 在截止日前始终否决。未来事件忽略，再次送达不重开观察窗。

## 解释对照结果

`groups` 按类型、复杂度、模型版本和实验组分别汇总，整份文件共用一个窗口。合格率、返工率各以该项结果已知的笔数为分母，同时列总样本、未知数和未满窗数。中位数只取有首次送达时间的样本，起点为最早尝试。单位投入取整组全部尝试的对应总量除以确认合格的笔数。没有合格交付或该项总量未知时不计算。

沿用 [VIS-19](../experiments/vis-19/README.zh-CN.md) 的已有执行结果。在一份文件中给同一批输入填 `baseline`、原条件重跑 `repeat`、复用后的 `candidate`，各自使用独立交付 ID 和调用 ID。每组至少三笔，组内 `case` 唯一，三组集合相同。

仅在样本可比、观察完整、同组无未关联的尝试或事件、尝试均已结束、基线每笔验收和返工结果稳定且无质量退步或严重事件时比较每笔合格人工分钟。候选与基线的绝对差不超过两次基线之差时，显示 `within_repeat_variation`。否则报告人工分钟升降。一次重跑只提供波动参考，不能证明因果、显著性或商业收益。费用、Token 与等待分列，结论不会改变授权。
