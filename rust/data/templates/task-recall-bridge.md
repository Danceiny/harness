# Task recall bridge (default)

`harness setup` seeds:

```toml
[task_recall]
provider = "auto"
suggest = "harness task-recall bridge"
index = "harness task-recall bridge"
```

## What the built-in bridge does

| `op` | Behaviour |
|------|-----------|
| `index_task` | Appends one line to `$HARNESS_HOME/task_recall/corpus.jsonl` (title, summary, handoff excerpt, `T-…` id) |
| `suggest_tasks` | Scores the corpus **and** runs `lark-cli docs +search --query …` (Feishu/Wiki semantic search) |

Task ids are taken from:

1. Local corpus keyword match  
2. `T-…` handles embedded in Lark hit titles/summaries (put task ids in wiki titles or bodies for best recall)

Disable Lark in tests or air-gapped shells:

```sh
export HARNESS_TASK_RECALL_SKIP_LARK=1
```

## Replace with your own script

Keep the same JSON contract (`docs/task-recall-bridge.md`) and point `suggest` / `index` at your executable.

Prerequisites for the default: `lark-cli` on `PATH`, user login (`lark-cli docs +search` works).

## Manual smoke test

```sh
printf '%s\n' '{"v":1,"op":"suggest_tasks","query":"支付重试","limit":5}' | harness task-recall bridge
```