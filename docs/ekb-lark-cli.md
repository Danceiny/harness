# EKB publish (enterprise knowledge base)

[简体中文](ekb-lark-cli.zh-CN.md)

Hot work stays in the engineer home (`tasks/<id>/`, handoff, evidence). When a task **closes**
(`harness done` with all DoD items passing), harness may publish a **cold** snapshot to your
organization knowledge base (EKB): Feishu/Lark docs today via **lark-cli**, or any adapter you
wire with `[archive] command`.

## Configure (engineer.toml)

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

Prerequisites on the machine that runs `harness done` or `harness archive publish`:

1. `lark-cli` on `PATH` (e.g. `~/.local/bin/lark-cli`)
2. Lark/Feishu auth configured the way your org documents for `lark-cli`

## What gets published

- **Markdown** with YAML front matter: task id, project, layer, owner, close time, git head,
  domain/stack ids, evidence ids, summary, goal, handoff excerpt.
- **Sidecar** `tasks/<task-id>/ekb.json`: `published_at`, `backend`, `url`, `doc_token`, `title`.

Journal event: `ekb.publish`.

## Commands

| Command | Purpose |
|---------|---------|
| `harness done --summary "…"` | Close task; publish when `[archive]` is configured |
| `harness done --ekb-strict …` | Fail close if EKB publish fails |
| `harness archive publish --task <id>` | Publish manually; `--force` replaces an existing sidecar |
| `harness archive check --task <id>` | Show `ekb.json` |

## Custom adapter (`[archive] command`)

When `command` is non-empty, it is used instead of `lark-cli`. The program receives:

- **stdin:** one JSON object (fields in `rust/src/archive.rs` → `Payload`)
- **env:** `HARNESS_EKB_KIND`, `HARNESS_EKB_TASK`, `HARNESS_EKB_PROJECT`, `HARNESS_EKB_LAYER`,
  `HARNESS_EKB_TITLE`, `HARNESS_EKB_MARKDOWN`, `HARNESS_EKB_JSON`

Exit `0` on success. Optional stdout JSON with `url` and/or `doc_token` for the sidecar.

Example stub (write markdown to a dated file):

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

## Org-packs (org-general, separate git)

EKB publish does **not** replace org-packs. **EKB** = closed-task narrative (cold search
corpus). **Org-packs** = org-general reusable knowledge (**craft**, **stack**, **domain**
shared and custom) at one pinned `rev`. Promote lessons from EKB into packs via `evolve keep`
(by kind), not by treating Feishu docs as the pack source of truth. See
[data organization](data-organization.md) and [skill kinds](skills-and-levels.md#skill-kinds-mece).