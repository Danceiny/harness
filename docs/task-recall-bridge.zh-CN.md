# 任务召回桥（运行时）

[English](task-recall-bridge.md)

语义层面的「哪些任务属于这次后续？」**不在** harness 内核里。内核只保留一小块稳定的**产品底座**：

| 内置（无向量数据库） | 角色 |
|-------------------------|------|
| `task relate` | 你声明多任务故事的边 |
| `inquire` + `--context` | 本次问题的一次性额外任务 |
| Fork / inquire / writeback / Inquiry archive | 让前缀不断增长的脉络与回答 |
| `task suggest-context` | 向**运行时桥**请求排序后的 `T-…` id |
| `inquire --suggest` | 把桥的命中并入上下文（绝不静默 `relate`） |

**运行时**（组织 pack、OpenClaw 式 Agent 宿主、EKB 工作进程、OpenViking、……）负责索引和语义搜索。Harness 只说一种 **JSON 子进程协议**，所以接入成本 ≈ **一行 `engineer.toml` + 一个可执行脚本**。

设计目标：**易用性优先**——与 `[notify] command` 同样的使用体验：一个 hook、stdin JSON、尽力而为、永不阻塞工作。

## 配置

**默认（开箱即用）：** 通过 **`lark-cli`** 的飞书语义搜索，加上本地语料索引。

```toml
[task_recall]
provider = "auto"          # auto | none | openviking | command
suggest = "harness task-recall bridge"
index = "harness task-recall bridge"
timeout_seconds = 8
```

`harness setup` 会写入同样的配置。`provider = auto` 先运行桥，桥没有命中时再回退到 OpenViking。

**前置条件：** `PATH` 上有 `lark-cli`，且有一个能调用 `lark-cli docs +search` 的用户身份。wiki 标题或正文里的任务 ID 能提高与本地 `T-…` 记录的映射准确率。

| `provider` | 行为 |
|------------|-----------|
| `auto` | 若设置了 `suggest`，先运行它；否则在配置了 OpenViking 时用它；否则报错并给出文档链接 |
| `command` | 只用 `suggest`（必填） |
| `openviking` | 只用内置 OpenViking 适配器 |
| `none` | `suggest-context` / `--suggest` 直接 fail closed——改用显式 `relate` / `--context` |

OpenViking 仍可在 `[memory.openviking]` 下使用；`task_recall` 是**面向任务 ID** 的接口（解析出的 `T-…` 句柄，限定在本工程师范围内）。

## 协议 v1

一个进程，**stdin** 一个 JSON 对象，**stdout** 一个 JSON 对象（仅 suggest）。环境变量：`HARNESS_RECALL_OP` = `suggest_tasks` 或 `index_task`。

### `suggest_tasks`（自定义运行时必填）

**请求：**

```json
{
  "v": 1,
  "op": "suggest_tasks",
  "query": "为什么网关超时和支付重试一起改？",
  "limit": 8,
  "anchor_task_id": "T-payments-20260301-add-retry"
}
```

`anchor_task_id` 可以为空。

**响应：**

```json
{
  "v": 1,
  "tasks": [
    {
      "task_id": "T-payments-20260301-add-retry",
      "title": "Add payment retry",
      "snippet": "one line why it matched",
      "score": 0.92
    }
  ]
}
```

Harness 会丢弃 `$HARNESS_HOME/tasks/` 下不存在的 `task_id`。额外的 JSON 字段会被忽略。

### `index_task`（可选，在 `harness done` 时触发）

**请求**（不要求 stdout；非零退出只写日志）：

```json
{
  "v": 1,
  "op": "index_task",
  "project_id": "hotel-be",
  "task": {
    "id": "T-payments-20260301-add-retry",
    "title": "...",
    "goal": "...",
    "summary": "...",
    "state": "done",
    "related": ["T-gateway-..."],
    "parent": null,
    "lineage_kind": null,
    "root": "/path/to/checkout"
  },
  "handoff_excerpt": "trimmed HANDOFF.md text",
  "at": "2026-03-01T12:00:00Z"
}
```

你的桥可以自行嵌入、推送到 EKB 或转发给 OpenViking——harness 不关心。

## 内置桥（`harness task-recall bridge`）

| 组成 | 角色 |
|-------|------|
| `corpus.jsonl` | `$HARNESS_HOME/task_recall/`——每次 `done` 追加一行，用于关键词召回 |
| `lark-cli docs +search` | 对追问问题做飞书/Wiki/表格的**语义**搜索 |
| `T-…` 提取 | 从 Lark 片段和语料文本中解析任务句柄 |

模板参考：`harness template task-recall-bridge`。

设置 `HARNESS_TASK_RECALL_SKIP_LARK=1` 可只用本地语料（CI / 离线）。

## 自定义桥示例

把 `suggest` / `index` 换成任何在 stdin/stdout 上说协议 v1 的可执行程序（EKB 工作进程、组织 OpenClaw pack、……）。

## 我们刻意省略的

- 不根据 git root、分支或日期自动构建无向图。
- 内核里不内嵌嵌入模型或 API key。
- 不要求使用 OpenViking——它只是 `provider` 之一，不是唯一路径。

## 相关

- [任务脉络](task-lineage.zh-CN.md)——分叉、追问、多任务上下文
- [配置](configuration.zh-CN.md)——`[task_recall]` 紧邻 `[memory]`
- [集成——OpenViking](integrations.zh-CN.md#openviking--bridge)——记忆 + 案例捕获

实现：[`task_recall.rs`](../rust/src/task_recall.rs)。
