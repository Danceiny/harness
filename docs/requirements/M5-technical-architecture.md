# M5 · Technical architecture: domains, repositories, services, clusters

[简体中文](M5-technical-architecture.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#186](https://github.com/Danceiny/harness/issues/186) |
| Read against | `e9b8b17` with the change for #186, 2026-12-24 |

**A project can state an architecture rule that proves itself, run by the tool it already has.** The rule has to fail on
a violating sample and pass on a clean one before it counts, and an agent cannot quietly weaken it. harness drafts the
check for a tool it knows and writes no import checker of its own. A path that needs approval can still be changed
through the shell.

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
- An item with `path`, `bad` and `good` is a rule. `run` holds `{path}` and is run on the violating sample, on the clean
  one, and then on the code. A rule that passes on the first or fails on the second is not proven, and the item fails.
- `harness init` and `harness doctor` recognize a configured architecture tool: import-linter, dependency-cruiser,
  go-arch-lint, deptrac, packwerk, ArchUnit. `harness bootstrap --boundaries` prints a check for it. A repository
  without one is told nothing by them.

### Target

```toml
[[dod.item]]
id = "arch-domain"
text = "The domain does not import infrastructure"
run = "npx --no-install depcruise {path}"
path = "src/domain"
bad = "tests/architecture/bad"
good = "tests/architecture/good"
when = ["src/domain/**"]
```

1. **Built:** find the tool and draft the check; prove the rule on two samples; name the rule and the file.
2. **Hold the shell to path rules at the stop.** A file under a protected path that changed without an approval is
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
| Finding the tool, and the proof on two samples | [boundaries.rs](../../rust/src/boundaries.rs) | `tools`, `proven` |
| The method | [technical-architecture.md](../../rust/data/playbooks/technical-architecture.md) | `Entity gate`, `Blast radius` |

### What is left

1. Check protected paths at the stop as well. Done when a schema file edited through the shell is refused.
2. Try the drafts of go-arch-lint, deptrac, packwerk and ArchUnit against the real tools.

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

On 2026-12-24 on Linux the unit tests passed, among them `an_architecture_rule_proves_itself_and_names_the_file` and
`a_rule_is_run_on_its_samples_first`. `rust/tests/architecture.rs` replays the two
[examples](../../examples/architecture/project.toml), one for layers and one for who writes a table, and the rule of this
repository, `base-modules`, on their samples.

In a scratch repository the built binary ran the real import-linter and dependency-cruiser. Both rules were proven,
passed on clean code, and failed on a violation with the importing file and the imported one. Both checks together took
2.5 seconds, for three runs of each tool.

### What this cannot show

The scratch repository had a few files, so neither the false refusals nor the time added in a large project is known. The
examples search text: a table name built at run time escapes them. A passing rule says nothing about boundaries nobody
declared.

## Open questions

- Should a check without samples be marked when it looks like an architecture rule? Proposed: no. Adding a check should
  stay cheap, and only a rule that names its samples claims to be proven.
