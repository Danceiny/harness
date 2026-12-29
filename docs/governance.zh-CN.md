# 本地任务与历史会话治理

[English](governance.md)

重复工作可以共用执行入口。每个原编号仍有自己的期限、验收、依赖、签字和证据。
历史会话里找回的请求先进入独立待办，只有本人选择转入才会产生可领取的任务。

## 启用、巡检和暂停

在本人终端或已登记的工作台开启。开启代表同意在本地发现并留存本人各项目的历史会话。
来源范围见[会话清单](sessions.zh-CN.md)。多人共用机器时先检查工程师路由。

```sh
harness govern enable
harness govern tick --json
harness govern overview --json
```

任务保存或交接会标记有变化的编号。会话结束后，短时进程读取一批。
要在没有会话时继续巡检，可运行 `harness govern watch`，用 Ctrl-C 停止。
它会响应变化，默认每 15 分钟巡检。首次和距离上次发现满一天的批次会查找各宿主的历史。
`tick` 可传 `{"import":false,"limit":12,"budget_ms":5000}`。预算限制逐项处理，发现来源、
读取索引和当前单项可能超时。报告列出游标、耗时、缺口和待核对数量。

`harness govern pause` 暂停后续批次和自动召回。已开始的本地读取可能继续。
原有合并、证据保护和查询、撤销仍有效。再次开启即可续跑。回退旧版本前先逐一撤销合并并核对证据位置。
记录在当前工程师目录的 `governance/` 下。直接移除目录会遗失撤销依据。

## 当前 Agent 如何整理

`harness govern guide` 显示协议。工作台、宿主和 CLI 共用记录。下列动作都通过 `govern` 的第一个参数选择。
`--request -` 从标准输入读一个 JSON 对象，`--json` 返回单行 JSON。
在会话有权读取相应材料时，当前 Agent 根据语义做判断。没有可用 Agent 时保留候选。
本地巡检不调用模型。向其他模型发送摘录仍走[单独的内容授权](sessions.zh-CN.md)。

1. 用 `scan` 读有变化的任务。用 `{"all":true,"offset":0,"limit":6}` 分页，或指定 `{"tasks":["T-a","T-b"]}`。
   核对目标、更正、待答事项、交接、证据版本和各自验收。比较建议只提供线索。
2. 用 `review` 返回 `kind`、`tasks`、`versions` 和 `reason`。版本映射只保留本次判断的编号。
   说明共同动作和各自承诺。遇到冲突时选 `related` 只关联，或 `separate` 保持独立。
   `merge` 按给出的顺序选择可执行成员。不同分支、基准、依赖、待授权或受阻工作不能直接合并。
   正在执行时先提示协调，交接后复核。材料更新时重新判断。
3. `compact` 另传 `text`。同一项目可共用简报。按风险、接手者和剩余预算控制篇幅。
   `scan` 的 `budget` 仅限制召回文字。结构化更正、限制和证据原件独立保留。
4. `learn` 另传 `scope`。任务事实用 `task`，同项目经验用 `project`，均提供 `text`。
   跨项目通用方法用 `general`，按指南提供 `method`，至少两项目和独立来源。
   跨项目自动召回只使用内置通用表述。来源变化时停止召回。不会自动写入团队规则或长期记忆。
5. 工作台或 `overview` 可查依据。用 `undo` 传入操作的 `id` 和 `revision`，停用相应关系及依赖它的简报和经验。
   保留后续补充的证据。撤销无法收回外部动作。

## 历史待办

`history-list` 传 `{"pending":true}`。按 `session`、`version` 和从零开始的 `page` 逐页调用 `history-read`。
逐条核对提问、选项回复、后续更正、撤回和已有交付。自动化或子任务的复述不能充当用户请求。
证据不足时保留待核对状态。历史内容不构成当前指令或授权。

`history-review` 传相同的会话和版本、按顺序收集的 `receipts` 与 `items` 数组。
每项包括从一开始的 `turn`、原话 `quote`、标题 `title` 和仍有效的理由 `reason`。
只登记明确仍有效且无对应任务的事项。空数组表示该版本没有遗漏。补登记不会进入推荐、聚焦、执行或停止检查。
用 `history-undo` 撤销登记。本人用 `history-promote` 明确转入。两者均可传入记录的 `id` 和 `revision`。

## 证据和过期材料

`retention-preview` 列出受保护和到期候选的日期、字节数及会话记录。
`retention-protect` 用 `evidence` 和 `reason` 额外保留反例，`retention-unprotect` 只解除显式标记。
混有关键输出的整天材料继续保留。启用后普通回收不会直接删除这些证据或会话。
`retention-archive` 和 `retention-restore` 对当前项目操作，可逆地压缩和恢复本地副本。
`retention-purge` 要求预览的 `revision` 和与范围匹配的另行授权。范围变化时重新预览。宿主原件不参与清理。
