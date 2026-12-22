# EKB 发布（企业知识库）

[English](ekb-lark-cli.md)

热数据留在工程师主目录（`tasks/<id>/`、交接记录、证据）。当任务**关闭**时（`harness done` 且所有完成标准项都通过），harness 可以把一份**冷**快照发布到你的组织知识库（EKB）：目前通过 **lark-cli** 发到飞书/Lark，或者用 `[archive] command` 接入任意适配器。

## 配置（engineer.toml）

```toml
[archive]
on_close = true
backend = "lark-cli"
timeout_seconds = 120

[archive.lark]
# Pick one parent (where new docs are created):
parent_position = "wiki:YOUR_NODE_POSITION"   # recommended for wiki trees
# folder_token = "fldc..."                    # or a folder parent-token
# wiki_token = "wikc..."
doc_format = "markdown"
# as_identity = "svc-account@example.com"
# dry_run = true                              # lark-cli --dry-run (no write)
```

运行 `harness done` 或 `harness archive publish` 的机器需要满足：

1. `PATH` 上有 `lark-cli`（例如 `~/.local/bin/lark-cli`）
2. 按你们组织对 `lark-cli` 的文档配置好 Lark/飞书认证

## 发布什么

- 带 YAML front matter 的 **Markdown**：任务 ID、项目、层级、负责人、关闭时间、git head、domain/stack ID、证据 ID、摘要、目标、交接摘录。
- **配套文件** `tasks/<task-id>/ekb.json`：`published_at`、`backend`、`url`、`doc_token`、`title`。

日志事件：`ekb.publish`。

## 命令

| 命令 | 用途 |
|---------|---------|
| `harness done --summary "…"` | 关闭任务；配置了 `[archive]` 时发布 |
| `harness done --ekb-strict …` | 发布失败时让关闭失败 |
| `harness archive publish --task <id>` | 手动发布；`--force` 覆盖现有配套文件 |
| `harness archive check --task <id>` | 查看 `ekb.json` |

## 自定义适配器（`[archive] command`）

当 `command` 非空时，使用它替代 `lark-cli`。该程序会收到：

- **stdin：** 一个 JSON 对象（字段见 `rust/src/archive.rs` → `Payload`）
- **环境变量：** `HARNESS_EKB_KIND`、`HARNESS_EKB_TASK`、`HARNESS_EKB_PROJECT`、`HARNESS_EKB_LAYER`、
  `HARNESS_EKB_TITLE`、`HARNESS_EKB_MARKDOWN`、`HARNESS_EKB_JSON`

成功时退出码为 `0`。可选向 stdout 输出含 `url` 和/或 `doc_token` 的 JSON，用于配套文件。

示例桩脚本（把 Markdown 写入带日期的文件）：

```bash
# engineer.toml
[archive]
on_close = true
command = "harness-ekb-file"   # your script on PATH
```

```sh
#!/bin/sh
# harness-ekb-file — minimal file sink for tests
out="${HARNESS_EKB_ARCHIVE_DIR:-$HOME/ekb-archive}"
mkdir -p "$out"
file="$out/${HARNESS_EKB_TASK}.md"
printf '%s' "$HARNESS_EKB_MARKDOWN" >"$file"
printf '{"url":"file://%s"}\n' "$file"
```

## 组织 pack（org-general，独立 git）

EKB 发布**不**替代组织 pack。**EKB** = 已关闭任务的叙事（冷检索语料）。**组织 pack** = 组织通用的可复用知识（**craft**、**stack**、**domain** 的 shared 和 custom），固定在一个 `rev` 上。通过 `evolve keep`（按 kind）把教训从 EKB 提升到 pack，而不是把飞书文档当作 pack 的事实来源。见[数据组织](data-organization.zh-CN.md)和[技能种类](skills-and-levels.zh-CN.md#技能种类mece)。
