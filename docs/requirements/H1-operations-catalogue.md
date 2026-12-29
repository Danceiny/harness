# H1 · One command line for the organization's operations

[简体中文](H1-operations-catalogue.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.5 |
| Tracked by | [#184](https://github.com/Danceiny/harness/issues/184), distribution [#28](https://github.com/Danceiny/harness/issues/28) and [#159](https://github.com/Danceiny/harness/issues/159) |
| Read against | `0491cb0`, 2026-12-24; the pack's operations file added 2026-12-28 |

**An operation can be registered, found, rehearsed, authorized and recorded, for the organization, one engineer or one
repository.** An entry's approval requirement holds when it is run through `harness x` and when its command is typed
directly. The organization's pack is now synced and pinned by harness and checked by `harness packs check` and
`harness doctor` ([#272](https://github.com/Danceiny/harness/issues/272)), and the `tools.toml` it carries is read from
the synced copy of the pinned revision. A new revision's added approvals hold at once; one it drops is shown at
`harness packs sync` and holds until the human accepts. No real organization's command line has been connected.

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
  `.harness/project.toml`. `[org] tools` in `engineer.toml` names the organization's. The organization pack the project
  pins (`[packs]`) may carry one too, `tools.toml` at its root, listed as `organization pack`: it is read from the
  synced copy of the pinned revision, and nothing of it is known while that revision is not synced here.
- The approvals the pack's operations ask for, and the `dry_run` that rehearses one without asking, go into the
  contract under their own keys. `harness packs sync` reviews the contract: a new revision's additions are taken at
  once, and one that drops an approval or rehearses it another way is put to the human, as a change of the
  repository's own file is. Until the answer the approval accepted before holds, with the rehearsal accepted with it.
  A pinned revision not synced here changes nothing: what was accepted stands, and no task is held up.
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
- **The pinned revision is not synced, or its `tools.toml` does not parse.** Nothing is known of it, so the contract
  keeps what it accepted for the pack. `harness packs check` names the parse error.
- **Two entries share one `run` line** with different requirements. Both apply.
- **The direct command is written differently**, with another order of options. It does not match. The built-in rules still
  see it, and the documentation says so. The same holds for a `run` of several commands, which `harness tools` warns about.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| The files, merged, and their tripwires | [catalogue.rs](../../rust/src/catalogue.rs) | `entries`, `rules`, `pack_tools` |
| The pack's operations file, located and checked | [org_packs.rs](../../rust/src/org_packs.rs) | `pinned_tools`, `TOOLS_FILE`, `validate` |
| List and run | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_tools`, `cmd_x` |
| The entry | [config.rs](../../rust/src/config.rs) | `pub struct Tool`, `dry_run`, `rollback` |
| The gate | [auth.rs](../../rust/src/auth.rs) | `inspect`, `gate`, `file_unspent` |
| The accepted approvals and rehearsals | [contract.rs](../../rust/src/contract.rs) | `operation_approvals`, `rehearsals`, `pack_approvals`, `pack_rehearsals` |
| The review after a sync | [packs.rs](../../rust/src/commands/packs.rs) | `cmd_packs_sync` |
| Method | [environment.md](../../rust/data/playbooks/environment.md) | `harness tools` |

### What is left

1. Connect one real organization's command line and see which fields are missing.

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
| A new pack revision adds an approval | In force at once, nothing asked |
| A new pack revision drops an approval, or rehearses one with another command | Shown at `harness packs sync` and asked; holds until the human accepts |
| The pin names a revision not synced here | What was accepted for the pack stands; nothing asked, no task held up |
| The pack's `tools.toml` declares a table other than `[tools.<name>]`, or does not parse | `harness packs check` fails |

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

On 2026-12-28, on Linux, with the pack's operations file read: `make verify` passed with every Rust test.
`contract::tests::what_the_organization_pack_drops_is_asked_and_what_it_adds_holds_at_once` walks three synced
revisions and one unsynced: an addition holds without a question, a drop and a changed rehearsal are both named and
keep asking, a revision not synced here changes nothing, and accepting lets the drop go. With the real binary,
`the_organizations_operations_arrive_with_the_pinned_pack_and_a_dropped_approval_waits_for_the_human`
([org_packs_272.rs](../../rust/tests/org_packs_272.rs)) syncs two tagged revisions from a local git remote:
`harness tools` lists the operation as `organization pack` with its approval, the second `harness packs sync` names
the dropped approval and files the question, and `harness tools` still shows it asked. `harness packs check` passes
a pack with a well-formed `tools.toml` and fails one that does not parse or declares another table. Writing that
test found a hole the design had: the contract is recorded only by commands that review it, so an approval a
revision added and the next one dropped, with nothing reviewed in between, was never accepted and went silently.
`harness packs sync` now reviews the contract itself.

### What this cannot show

No organization's command line has been connected, so nothing here says whether the fields are the right ones. The
sample will not touch a real production system. The pack's `tools.toml` was synced from a local git remote, not from an
organization's hosted repository.

## Open questions

None. The organization's file lives in the org pack, which is already one versioned repository; `engineer.toml` holds only
its path.
