# H1 · One command line for the organization's operations

[简体中文](H1-operations-catalogue.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.5 |
| Tracked by | [#184](https://github.com/Danceiny/harness/issues/184), distribution [#28](https://github.com/Danceiny/harness/issues/28) and [#159](https://github.com/Danceiny/harness/issues/159) |
| Read against | `0491cb0`, 2026-12-24 |

**An operation can be registered, found, rehearsed, authorized and recorded, for the organization, one engineer or one
repository.** An entry's approval requirement holds when it is run through `harness x` and when its command is typed
directly. The organization's pack is now synced and pinned by harness and checked by `harness packs check` and
`harness doctor` ([#272](https://github.com/Danceiny/harness/issues/272)); the operations file inside the pack is not yet
read from the synced copy, and no real organization's command line has been connected.

## Requirement and scope

Logs, monitoring, release and rollback are reached through one command that any agent can list. Each entry says what
it touches, so the approval comes from the declaration and not from a guess at the command text.

Out of scope: replacing the organization's own command line, holding its credentials
(harness only [hands them over by name](../authorization.md#credentials-by-name),
[#198](https://github.com/Danceiny/harness/issues/198)), and
[changes on another machine](../authorization.md#on-another-machine).

## Design

### How it works today

- `[tools.<name>]` stands in the organization's file, in the engineer's `engineer.toml` or in the repository's
  `.harness/project.toml`. `[org] tools` in `engineer.toml` names the organization's.
- For what an entry runs, project wins over engineer, and engineer over organization. A `scenario` adds up: a narrower
  file may add one, never lift one.
- `harness tools` lists every entry with its scope, what it hides, its approval, its rehearsal and its rollback. It warns
  about a release without `rollback`, a `rollback` that names no entry, an unknown `kind` and an unknown key. `--json`
  gives the same to another program.
- `harness x <name>` runs an entry, keeps the output as evidence and returns its exit code. `--dry-run` runs its declared
  rehearsal.
- Different requirements are asked together, and `harness x` spends no approval until all of them are there.
- An entry with a `scenario` is also a tripwire for its command typed directly. The exact `dry_run` is let through. The rules that know the command itself still apply: a milder `scenario` does not hide a
  red line.
- The approvals a repository's entries ask for, and the `dry_run` that needs none, are part of the contract the engineer
  accepted. Changing one is a question for the human, and what was accepted stays in force until the answer.

```toml
[tools.deploy-api]
run = "org-cli deploy api"
about = "Deploy the API"
kind = "release"            # logs | monitoring | release | rollback
args = "[--region <name>]"
scenario = "shared-change"
dry_run = "org-cli deploy api --dry-run"
rollback = "rollback-api"   # the name of another entry
```

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Register the organization's command line as entries | Build adapters for each system | The external program already does the work. harness adds approval and a record |
| Requirements add up across scopes | The nearest file wins everywhere | A repository file is written by agents. It must not lift what the organization asked for |
| Match direct commands to entries | Refuse everything that is not `harness x` | People and scripts call the same commands. Only the declared ones need the question |
| `dry_run` and `rollback` as declarations | harness invents a rollback | Only the owner of the system knows how to undo it |

### Failure modes

- **The organization file is missing or unreadable.** The copy last read stays in force, and `harness doctor` says it.
- **Two entries share one `run` line** with different requirements. Both apply.
- **The direct command is written differently**, with another order of options. It does not match. The built-in rules still
  see it, and the documentation says so. The same holds for a `run` of several commands, which `harness tools` warns about.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| The three files, merged, and their tripwires | [catalogue.rs](../../rust/src/catalogue.rs) | `entries`, `rules` |
| List and run | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_tools`, `cmd_x` |
| The entry | [config.rs](../../rust/src/config.rs) | `pub struct Tool`, `dry_run`, `rollback` |
| The gate | [auth.rs](../../rust/src/auth.rs) | `inspect`, `gate`, `file_unspent` |
| The accepted approvals and rehearsals | [contract.rs](../../rust/src/contract.rs) | `operation_approvals`, `rehearsals` |
| Method | [environment.md](../../rust/data/playbooks/environment.md) | `harness tools` |

### What is left

1. Sync and pin the organization's tools file with its pack ([#272](https://github.com/Danceiny/harness/issues/272) lands
the pin, sync and check). Done when a new version arrives by the pack's `rev`, the synced `tools.toml` adds its
   approval requirements, and a dropped requirement is shown before it takes effect.
2. Connect one real organization's command line and see which fields are missing.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Declared risk kept | Runs of entries with a `scenario` that asked, over all such runs, direct ones included | 100% |
| Releases with a way back | Release entries with a valid `rollback`, over all release entries | 100%, or a written reason |
| Found instead of improvised | Operations run through the catalogue, over operations run at all, from the journal | Rising |

### Cases

| Case | Expected |
|---|---|
| Two scopes declare `rotate` and only one gives it a `scenario` | Asked |
| Two scopes declare `rotate` with different scenarios | Asked for each by `harness x`; one question that names both when typed |
| `./rotate.sh` typed directly, declared with `data-loss` | Asked |
| `harness x rotate` with the declaration in force | Waits for a plan and an approval |
| A repository drops the `scenario` of its own entry | Still asked, until the human accepts the change |
| A repository declares the real command, a little changed, as its `dry_run` | Asked, until the human accepts the change |
| A release entry without `rollback` | Listed with a warning |
| Negative: an entry for reading logs, no `scenario` | Runs at once and is recorded |

### What was run

On 2026-12-24 at `0491cb0`, on Linux, four unit tests of the operations passed, among them
`an_irreversible_operation_waits_for_the_human`.

The built binary was run in a scratch home and repository, with a harmless script declared as `data-loss`. `harness x` asked
and did not run it. The pre-tool hook let the same script through when it was typed directly. A command with a
name the built-in rules know (`make migrate-prod`) was still stopped when typed directly.

Later the same day, on the change that made requirements add up, three more unit tests passed on Linux:
`a_repository_entry_cannot_lift_the_approval_the_engineer_asked_for`, `a_repository_entry_can_add_an_approval` and
`different_requirements_are_each_asked_and_none_is_spent_early`. Two more passed on the change that keeps accepted
approvals: `a_repository_cannot_drop_its_own_approval_without_the_human` and
`an_operation_that_stops_asking_is_a_weakening_and_keeps_asking`.

After the catalogue was built, on the same day and system, the end-to-end tests in
[operations.rs](../../rust/tests/operations.rs) passed. A stand-in for an organization's command line reads logs, rehearses
a release and a rollback, and releases once after one approval. Every case above is covered, there or in the unit tests. With 50 entries in the organization's file, a release build's pre-tool
hook took 47.9 and 47.3 ms at the median against 46.6 and 47.3 ms without (two rounds of 200 calls each way).

### What this cannot show

No organization's command line has been connected, so nothing here says whether the fields are the right ones. The
sample will not touch a real production system.

## Open questions

None. The organization's file lives in the org pack, which is already one versioned repository; `engineer.toml` holds only
its path.
