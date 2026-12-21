# Migration sample: old Engineer data → a `harness.worker/v1` record

`old-engineer/` is what an Engineer home looked like **before** the worker record existed:

| File | What it is |
|---|---|
| `engineer.toml` | An engineer identity only — `id`, `name`, `role`, `focus`, `language`, `bio` and the model tiers. No `worker.json` anywhere, no organization, no owner, no executions, no deliverables. |
| `tasks/T-20261218-add-retry/task.json` | A task record in the legacy field set (the Python kernel's keys: no `root`, `baselines`, `layer`, `parent`). |
| `tasks/T-20261218-add-retry/HANDOFF.md` | Its handoff. |

Nothing here needs to be rewritten for old data to keep working. The Rust kernel's records are
`#[serde(default)]`, and the worker record is **additive**:

1. **Reads as before.** `harness task list --all`, `harness task show`, `harness handoff` read the
   old task; `harness whoami` reads `engineer.toml`; `harness worker show` says there is no record
   and how to make one; the authorization kernel never reads the worker record at all.
2. **No organization means no boundary.** A home without a worker record has no organization, so
   the cross-organization refusal (which applies when two homes both name an organization and the
   names differ) does not fire: old Engineer data keeps being read as before.
3. **Derive a v1 record.** `harness worker migrate --org <id>` reads `engineer.toml` and prints the
   record it would write (`--write` writes `worker.json` in the current home; `--from <dir>` reads
   another old home without writing there). The derived record sets `id` and `owner` to the
   engineer id from `engineer.toml`, `engineer` to the home's directory name, `org`/`round` from the
   flags, and `migrated_from` names the old file, the engineer id and name, and the time.

```sh
# from this directory, in a scratch copy of the old home:
HARNESS_HOME=<copy of old-engineer> harness worker migrate --org harness-rd            # prints, writes nothing
HARNESS_HOME=<copy of old-engineer> harness worker migrate --org harness-rd --write    # writes worker.json
HARNESS_HOME=<copy of old-engineer> harness worker check                               # OK — 0 execution(s), 0 deliverable(s)
```

The test `rust/tests/worker_record.rs` runs exactly this against a scratch copy of `old-engineer/`
and asserts the old task and handoff read identically before and after the migration.
