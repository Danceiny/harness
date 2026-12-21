# 任务 ID

[English](task-ids.md)

任务 ID 是 `$HARNESS_HOME/tasks/<id>/` 下的**文件系统路径**，会出现在日志、证据、EKB 和 `harness task focus` 中。设计它们时兼顾**语义可读性**（人和 Agent 都要用 grep 查找和记忆）与**召回效率**（前缀 + 索引，而不是晦涩的 UUID）。

## 默认形态（`task new` 自动生成）

```text
T-{project}-{YYYYMMDD}-{semantic-slug}[-{n}]
```

| 片段 | 来源 | 召回作用 |
|---------|--------|-------------|
| `T` | 固定字符 | 把任务与证据 `E-…` 及其他 ID 区分开 |
| `{project}` | `.harness/project.toml` 的 `[project].id`（slug，最长 16） | 按产品/仓库限定任务范围；没有项目时为 `work` |
| `{YYYYMMDD}` | 创建日期（工程师时钟） | 可排序；与 `tasks/index.json` 对齐 |
| `{semantic-slug}` | 标题 → [`slugify`](../rust/src/util.rs)（最长 32） | 读起来像在做的事 |
| `-{n}` | 仅在冲突时出现（`2`、`3`、……） | 同项目 + 同一天 + 同标题 |

示例：

```text
T-payments-20260301-add-retry-to-the-payment-client
T-demo-20260301-add-retry-to-the-payment-client-2
```

实现：[`tasks::task_id_base`](../rust/src/tasks.rs)。

## Slug 规则

- 拉丁字母标题：转小写，非字母数字 → `-`，去掉首尾，限制长度。
- **非拉丁字母或过短的标题：** 如果 **goal** 里至少有 3 个拉丁字符就用 goal 的 slug；否则用标题的 **8 位十六进制摘要**（稳定，冲突概率低于 6 位）。
- **标题**仍然是 `task list` / 看板中供人召回的首要字段；ID 只是一个可以只输入一部分的**句柄**。

## 解析引用

`harness task … <reference>` 和 API 使用 [`tasks::resolve`](../rust/src/tasks.rs)：

1. 精确匹配 `id`  
2. 否则在 `id` **或** `title` 上做**不区分大小写的子串**匹配  
3. 唯一匹配胜出；有歧义 → 报错并列出候选  

在脚本里优先给 slug 尾部（`payment-client`）或完整 ID 加引号。

## 索引与搜索

`tasks/index.json` 保存 `id`、`title`、`state`、`root`、……——按标题召回用 **`harness task list`** / **`board`**；按 ID 前缀扫描用 `tasks/` 下的 **`rg T-payments`**。

记忆和 OpenViking 条目在正文中应同时引用 **任务 ID + 标题**，方便双向召回。

## 追问 ID（`task inquire`，父任务必须为 `done`）

```text
{parent-id}-Q-{slug}[-{n}]
```

slug 规则与分叉相同。之前的回答保存在父任务的 `## Inquiry archive` 下，并会注入下一次追问的交接记录。见[任务脉络——关闭后的追问](task-lineage.zh-CN.md#关闭后的追问你的later-someone-asked循环)。

## 分叉 ID（`task fork`）

```text
{parent-id}-F-{slug}[-{n}]
```

slug 使用与标题片段相同的规则（分叉上最长 **24** 字符）。`-F-` 标记让分叉可以按父任务前缀 grep。见[任务脉络](task-lineage.zh-CN.md)。

## 其他 ID（对比）

| 类型 | 模式 | 用途 |
|------|---------|-----|
| 证据 | `E-{YYYYMMDD}-{6 random hex}` | 日期可排序，单次运行唯一 |
| 完成标准项 | 每个任务 `D1`、`D2`、…… | 简短，任务内作用域 |
| 记忆文件 | 事实文本的 slug | 在 `memory/` 下可读 |

## 未来（可选）

- 给 `harness task new` 加一个选项，手动指定 ID 主干，用于自动 slug 不合适的情况（仍需唯一）。
- 在 `project.toml` 的 `[tasks]` 中配置组织级最大长度 / 禁用字符（0.5）。

## 相关

- [概念——任务](concepts.zh-CN.md)
- [数据组织](data-organization.zh-CN.md)——运行时分区
