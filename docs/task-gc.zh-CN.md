# 归档项目目录失联的任务

[English](task-gc.md)

运行 `harness gc --tasks --dry-run` 可预览当前工程师所有项目的候选任务。
预览和交互审核默认都会自动选择 Agent，可能消耗服务商额度。仅在本机处理请用 `harness gc --tasks --dry-run --runtime none`。提示超过 64 KiB 时只保留临时编号和脱敏标题，仍超限则退回规则模式。
目录失联可能是因为工作树已搬迁、磁盘未挂载或访问权限改变。准备继续的任务可以跳过。
确认前请检查仍依赖它们的工作。归档会把任务移出进展和调度队列，原记录变为只读，未验收的任务仍然未验收。

在终端运行 `harness gc --tasks` 可逐组审核。只有明确输入 y 或 yes 才会归档该组。
交互式 `harness gc` 还会照常回收其他资源。仅处理任务时请加 `--tasks`。
钩子调用的 `harness gc --auto` 不会归档任务。管道和 Agent 会话只能预览。

## 选择分组方式

- `harness gc --runtime none` 只在本机按父子关系和显式关联分组，依据目标、成果、验收条件和证据整理归档。
- `harness gc --runtime auto` 可以通过环境变量 `HARNESS_GC_PROPOSAL` 接收当前 Agent 的建议，例如 `{"groups":[{"ids":["T-a","T-b"],"summary":"共同修复的问题"}]}`。
  否则会查找 Claude Code 或 Codex，优先使用为 scribe 角色配置的工具。
  自动分析可能把临时编号和经脱敏处理的标题、目标和摘要发给所选服务，并消耗其额度。运行时只建议分组和摘要。
- `harness gc --runtime claude` 和 `harness gc --runtime codex` 只影响本次调用。
  指定工具失败时直接按规则处理，不尝试其他服务。加上 `--dry-run` 可只预览建议。

## 查阅归档

将示例中的 T-a 换成原任务 ID。运行 `harness gc --archived T-a` 查整组归档，
`harness task show T-a` 查原记录，`harness evidence list --all --task T-a` 查证据。

GC 在压缩重复历史之前检查任务版本、回读归档、长期保留关键证据，并检查每条原任务记录的关联。
相邻的相同事件只保留最后一次的时间，其他时间戳无法还原。最终引用的证据和代表性失败证据长期保留。
不同输出按不同样本保留，因此同一原因可能留有多份样本。其他日志继续遵守原有保留规则。
中断后重新运行即可继续审核未完成的分组。任务变化或目录恢复会阻止旧方案清理数据。
