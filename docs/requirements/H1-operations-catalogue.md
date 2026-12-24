# H1 · One command line for the organization's operations

[简体中文](H1-operations-catalogue.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.5 |
| Tracked by | [#184](https://github.com/Danceiny/harness/issues/184), distribution [#28](https://github.com/Danceiny/harness/issues/28) and [#159](https://github.com/Danceiny/harness/issues/159) |
| Read against | `0491cb0`, 2026-12-24 |

**An operation can be registered, found, authorized and recorded, for one engineer or one repository. The
organization has no place in it yet.** An entry's approval requirement holds when it is run through `harness x`, not
when its command is typed directly. Requirements of the engineer and the repository add up: a repository entry cannot
lift one that the engineer declared.

## Requirement and scope

Logs, monitoring, release and rollback are reached through one command that any agent can list. Each entry says what
it touches, so the approval comes from the declaration and not from a guess at the command text.

Out of scope: replacing the organization's own command line, holding its credentials
(harness only [hands them over by name](../authorization.md#credentials-by-name),
[#198](https://github.com/Danceiny/harness/issues/198)), and gates on remote execution
([#197](https://github.com/Danceiny/harness/issues/197)).

## Design

### How it works today

- `[tools.<name>]` in the engineer's `engineer.toml` or in the repository's `.harness/project.toml` declares `run`,
  `about`, `scenario` and `scope`. `harness tools` lists them.
- `harness x <name>` runs an entry, keeps the output as evidence and returns its exit code. With a `scenario` it files a
  request and waits for the human first. Without one, the command text goes through the usual rules.
- When both files declare the same name, the repository's `run` and `about` are used, and the `scenario` of both is kept.
  Different requirements are asked together, and no approval is spent until all of them are there.
- The approvals a repository's entries ask for are part of the contract the engineer accepted. Dropping or changing one,
  or removing the entry, is a question for the human. Until the answer, the accepted approval stays in force.
- An approval requirement binds only `harness x`. The pre-tool hook does not know the catalogue.
- `harness tools` shows which entries need approval. It does not show which file an entry came from.
- Any other key in an entry is accepted and ignored. A misspelled `scenario` value gives an error when it is run, not
  when it is read.

### Target

```toml
[tools.deploy-api]
run = "org-cli deploy api"
about = "Deploy the API"
kind = "release"            # logs | monitoring | release | rollback
scenario = "shared-change"
dry_run = "org-cli deploy api --dry-run"
rollback = "rollback-api"   # the name of another entry
```

1. Three scopes. For `run` and `about`, project wins over engineer, and engineer over organization. For `scenario`, the
   entry keeps every requirement any scope declared. A narrower scope may add one, never remove one.
2. A command typed directly that matches the `run` line of an entry with a `scenario` is treated as that entry.
3. A `release` entry without `rollback` is listed with a warning. So is a `rollback` that names no entry.
4. `harness tools` prints the scope of each entry, and marks one that hides another.
5. The organization's entries come from a file the organization ships and pins, readable without a network call.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Register the organization's command line as entries | Build adapters for each system | The external program already does the work. harness adds approval and a record |
| Requirements add up across scopes | The nearest file wins everywhere | A repository file is written by agents. It must not lift what the organization asked for |
| Match direct commands to entries | Refuse everything that is not `harness x` | People and scripts call the same commands. Only the declared ones need the question |
| `dry_run` and `rollback` as declarations | harness invents a rollback | Only the owner of the system knows how to undo it |

### Failure modes

- **The organization file is missing or unreadable.** The other scopes still work, `harness doctor` says it. An entry
  known to need approval before keeps needing it.
- **Two entries share one `run` line** with different requirements. The stricter one applies.
- **The direct command is written differently**, with another order of options. It may not match. The built-in rules still
  see it, and the limit is stated in the documentation.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| List, merge, run | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_tools`, `cmd_x`, `tools_of`, `engineer_tools` |
| The entry | [config.rs](../../rust/src/config.rs) | `pub struct Tool`, `scenario`, `scope` |
| The request and the general gate | [auth.rs](../../rust/src/auth.rs) | `file_request`, `file_unspent`, `gate` |
| The accepted approvals | [contract.rs](../../rust/src/contract.rs) | `operation_approvals`, `weakenings` |
| Method | [environment.md](../../rust/data/playbooks/environment.md) | `harness tools` |

### What is left

1. Let the hook recognize a declared `run` line. Done when the direct command files the same request.
2. The organization scope, which adds up the same way, the new fields and the warnings, as #184 lists them.
3. One sample with an existing command line: read logs, rehearse a release, rehearse a rollback, all against a stand-in.
   Done when a second agent tool lists the same catalogue.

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
| Two scopes declare `rotate` and only one gives it a `scenario` | Asked (works today) |
| Two scopes declare `rotate` with different scenarios | Asked for each (works today) |
| `./rotate.sh` typed directly, declared with `data-loss` | Asked (today it runs) |
| `harness x rotate` with the declaration in force | Waits for a plan and an approval (works today) |
| A repository drops the `scenario` of its own entry | Still asked, until the human accepts the change (works today) |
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

### What this cannot show

No organization's command line has been connected, so nothing here says whether the fields are the right ones. The
sample will not touch a real production system.

## Open questions

- Where does the organization file live: in the org pack, or named in `engineer.toml`? Proposed: in the org pack, since it
  is already one versioned repository, with only its path in `engineer.toml`.
