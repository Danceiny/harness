# M5 · Technical architecture: domains, repositories, services, clusters

[简体中文](M5-technical-architecture.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#186](https://github.com/Danceiny/harness/issues/186) |
| Read against | `0491cb0`, 2026-12-24 |

**The gate for an architecture rule exists; the rules do not.** A project can already make any command a required
check on the paths it protects, and an agent cannot quietly weaken it. Nothing offers such rules, nothing shows
that a new rule catches a violation, and domain-driven design is still a playbook. The plan is to run the
architecture tool a project already has, not to write one.

## Requirement and scope

A change respects the boundaries the project has drawn: which layer may import which, who writes a table, what
needs approval before it is added. A violation names the file and the rule while the work is still open.

Out of scope: who owns a directory ([M4](M4-business-architecture.md)), what a core request path depends on (H7),
and choosing the architecture itself.

## Design

### How it works today

- A `[[dod.item]]` in `.harness/project.toml` has a command and `when` globs. It runs when a matching file changed
  since the task began, and the task cannot close while it fails. Any architecture tool fits in the command.
- The contract remembers accepted items. Removing or rewriting one is asked about, and the old check stays in force
  until the human says yes.
- An `[[auth.rule]]` with `path` globs asks before a tool writes a file there, for example under `migrations/`.
  A shell command that edits the same file is not asked about.
- The technical architecture playbook covers domain, repository, service and cluster, the entity gate, and one
  writer per datum. Nothing checks that it was followed.
- `harness init` leaves a commented sample of a project check in the file. It does not look for an architecture tool.
- `harness correct` and `harness evolve keep` prove a check on a failing and a passing run. An item typed into the
  project file by hand needs no such proof.

### Target

```toml
[[dod.item]]
id = "arch-domain"
text = "The domain does not import infrastructure"
run = "make arch-check"
when = ["domain/**"]
```

1. **Find, then propose.** `harness init` and `harness doctor` recognize the configuration of an architecture tool the
   repository already uses, such as import-linter, dependency-cruiser or ArchUnit, and print an item like the one
   above. A person accepts it.
2. **Prove before trust.** The proposal comes with a violating sample and a clean one. The rule counts as proven when
   it fails on the first and passes on the second, through the replay that exists.
3. **Name the place.** The verdict shows the rule id and the first lines of the tool's output, which carry the file.
4. **Hold the shell to path rules at the stop.** A file under a protected path that changed without an approval is
   refused at the stop, as `[core]` lines are today.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Trigger the project's own tool | An import checker inside harness | Every language resolves imports differently, and good tools exist |
| Reuse `[[dod.item]]` | A new `[architecture]` table | The gate, the triggers and the protection already work for items |
| Let the tool hold the list of old violations | A baseline kept by harness | Tools that support a baseline do it better, and one list is enough |
| Data rules start as approval on `migrations/` | Detect writes across contexts from code | Static detection of table writes is unreliable. Approval at the schema is exact |

### Failure modes

- **The rule passes because it reads nothing.** A wrong path makes a search succeed. The violating sample is what
  catches this.
- **Old violations block new work.** The rule starts with the tool's baseline or covers only new paths.
- **The rule is right and the change is a real exception.** The human approves the changed rule once, on the record.
- **The tool is missing on this machine.** The command fails and says so. It is not skipped in silence.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| A project check and its triggers | [config.rs](../../rust/src/config.rs) | `ProjectItem`, `when` |
| Running it on matching changes | [tasks.rs](../../rust/src/tasks.rs) | `applies`, `evaluate` |
| No quiet weakening | [contract.rs](../../rust/src/contract.rs) | `weakenings`, `in_force` |
| Approval by path | [auth.rs](../../rust/src/auth.rs) | `on_path` |
| Proving a check on a bad and a good run | [correct.rs](../../rust/src/correct.rs) | `replay`, `prove_then_promote` |
| The method | [technical-architecture.md](../../rust/data/playbooks/technical-architecture.md) | `Entity gate`, `Blast radius` |

### What is left

1. Recognize existing architecture tools and print the item. Done when one tool each for two languages is found, and a
   repository without one is told nothing.
2. Ship one example of a layer rule and one of a schema rule, each with its bad and good sample. Done when both are
   replayed by a test.
3. Check protected paths at the stop as well. Done when a schema file edited through the shell is refused.
4. Decide on one rule for this repository, and prove it the same way.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Proven rules | Architecture items with a failing and a passing run on record, over all architecture items | 100% |
| Escaped violations | Violations of a declared rule found after merge | 0 |
| False refusals | Refusals a reviewer calls wrong, over all refusals | 10% or less |
| Time added | Median seconds the architecture item adds to a check | Reported per project |

### Cases

| Case | Expected |
|---|---|
| A file in `domain/` imports infrastructure | The item fails and shows the file and line |
| Only documentation changed | The item is skipped: no matching change |
| The agent rewrites the item's command to `true` | The old command stays in force and a request is filed |
| A write tool edits a file under `migrations/` | Asked first |
| `sed -i` edits the same file | Refused at the stop. Today: allowed |
| A repository with no rules | Nothing asked, nothing added |

### What was run

On 2026-12-24, at `0491cb0` on Linux: 30 contract unit tests and 2 of `correct` passed, among them
`removing_or_rewriting_a_project_check_needs_a_yes` and `refuses_when_check_passes_on_bad_tree`. In a scratch
repository with a rule that searches `domain/` for an infrastructure import, the built binary skipped it for an
unrelated change, failed it for a violation, and kept the old command after a rewrite to `true`. A path rule on
`migrations/` asked for a file write and let a `sed -i` through.

### What this cannot show

The scratch rule is a one-line search. No architecture tool has been run through harness yet, so neither the false
refusals nor the time added is known. A passing rule says nothing about boundaries nobody declared.

## Open questions

- Should an unproven architecture item be refused, or only marked? Proposed: marked. Adding a check should stay
  cheap, and a mark in `harness doctor` is enough to act on.
