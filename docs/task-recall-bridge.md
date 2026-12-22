# Task recall bridge (runtime)

[简体中文](task-recall-bridge.zh-CN.md)

Semantic “which tasks belong in this follow-up?” is **not** in the harness kernel. The kernel keeps a
small, stable **product底座**:

| Built-in (no vector DB) | Role |
|-------------------------|------|
| `task relate` | You declare multi-task story edges |
| `inquire` + `--context` | One-off extra tasks for this question |
| Fork / inquire / writeback / Inquiry archive | Lineage and answers that grow the prefix |
| `task suggest-context` | Asks the **runtime bridge** for ranked `T-…` ids |
| `inquire --suggest` | Merges bridge hits into context (never silent `relate`) |

**Runtime** (org pack, OpenClaw-style agent host, EKB worker, OpenViking, …) owns indexing and
semantic search. Harness speaks one **JSON subprocess protocol** so接入成本 ≈ **一行 `engineer.toml` +
一个可执行脚本**.

Design goal: **易用性优先** — same ergonomics as `[notify] command`: one hook, stdin JSON, best-effort,
work never blocked.

## Configure

**Default (out of the box):** Feishu semantic search through **`lark-cli`** plus a local corpus index.

```toml
[task_recall]
provider = "auto"          # auto | none | openviking | command
suggest = "harness task-recall bridge"
index = "harness task-recall bridge"
timeout_seconds = 8
```

`harness setup` writes the same. `provider = auto` runs the bridge first, then falls back to OpenViking when the bridge returns no hits.

**Prerequisites:** `lark-cli` on `PATH` and a user identity that can call `lark-cli docs +search`. Task ids in wiki titles or bodies improve mapping to local `T-…` records.

| `provider` | Behaviour |
|------------|-----------|
| `auto` | If `suggest` is set, run it first; else OpenViking when configured; else error with doc link |
| `command` | Only `suggest` (required) |
| `openviking` | Only built-in OpenViking adapter |
| `none` | `suggest-context` / `--suggest` fail closed — use explicit `relate` / `--context` |

OpenViking remains available under `[memory.openviking]`; `task_recall` is the **task-id-specific**
surface (parsed `T-…` handles local to this engineer).

## Protocol v1

One process, one JSON object on **stdin**, one JSON object on **stdout** (suggest only). Environment:
`HARNESS_RECALL_OP` = `suggest_tasks` or `index_task`.

### `suggest_tasks` (required for custom runtime)

**Request:**

```json
{
  "v": 1,
  "op": "suggest_tasks",
  "query": "为什么网关超时和支付重试一起改？",
  "limit": 8,
  "anchor_task_id": "T-payments-20260301-add-retry"
}
```

`anchor_task_id` may be empty.

**Response:**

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

Harness drops `task_id` values that are not present under `$HARNESS_HOME/tasks/`. Extra JSON fields are
ignored.

### `index_task` (optional, on `harness done`)

**Request** (no stdout required; non-zero exit is journaled only):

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

Your bridge embeds, pushes to EKB, or forwards to OpenViking — harness does not care.

## Built-in bridge (`harness task-recall bridge`)

| Piece | Role |
|-------|------|
| `corpus.jsonl` | `$HARNESS_HOME/task_recall/` — every `done` appends a line for keyword recall |
| `lark-cli docs +search` | Feishu/Wiki/sheets **semantic** search for the inquire question |
| `T-…` extraction | Parses task handles from Lark snippets and corpus text |

Template reference: `harness template task-recall-bridge`.

Set `HARNESS_TASK_RECALL_SKIP_LARK=1` to use corpus-only (CI / offline).

## Custom bridge example

Replace `suggest` / `index` with any executable that speaks protocol v1 on stdin/stdout (EKB worker, org OpenClaw pack, …).

## What we deliberately omit

- No automatic undirected graph from git root, branch, or date.
- No embedding model or API keys in the kernel.
- No requirement to use OpenViking — it is one `provider`, not the only path.

## Related

- [Task lineage](task-lineage.md) — fork, inquire, multi-task context
- [Configuration](configuration.md) — `[task_recall]` next to `[memory]`
- [Integrations — OpenViking](integrations.md#openviking--bridge) — memory + case capture

Implementation: [`task_recall.rs`](../rust/src/task_recall.rs).