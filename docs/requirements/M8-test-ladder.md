# M8 · Testing: unit → integration → API → end to end

[简体中文](M8-test-ladder.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#189](https://github.com/Danceiny/harness/issues/189) |
| Read against | `0491cb0`, 2026-12-24 |

**A project can require a test level, but harness does not know the four levels and cannot see one being skipped.**
`harness init` finds one command and calls it the gate. A level counts only if somebody writes a check for it by hand.
The plan is a level name on the existing checks, drafted by `init`, and a lowest level that follows the risk class.

## Requirement and scope

A change is proven at the level that can fail for the right reason. A unit test cannot prove a query, and an
integration test cannot prove a login page. Skipping a level is possible, but in the open.

The risk class is defined in [M2](M2-verification-depth.md#target). Out of scope: judging whether a test is good, and
running tests. The repository's own tools do that ([M14](../design-brief.md)).

## Design

### How it works today

- `detect_gate` takes the first match in a fixed list: a Makefile target (`verify`, `check`, `test`, `ci`), a
  package script (`verify`, `check`, `test`), then a default for Cargo, Go, pytest, Maven or Gradle.
- In a scratch repository with the scripts `test`, `test:integration`, `test:api` and `test:e2e` and a Playwright
  configuration, `harness init` wrote `npm run test`. `harness bootstrap` listed the one step `test`. The other three
  were not mentioned.
- `harness bootstrap --environments` lists, without running anything, what the repository describes: the gate, each
  Makefile target and package script whose name claims a level, browser-test configurations, Testcontainers in a
  manifest, CI pipelines, compose services and fixture directories, then the levels nothing names. On the repository
  above it names all four. It writes nothing; `init` still drafts one gate.
- The `verifiable-environment` playbook is the method around it: from the claim to the level where it fails, find
  before building, prove the check reached its target, and ask early when the level is someone else's.
- A `[[dod.item]]` with `when` makes a check mandatory for the paths it names. The new project file holds one such item,
  for API tests, as a comment.
- An agent may waive a task's own item with a reason. A project item cannot be waived for one task.
- The testing playbook explains the four levels. Nothing compares a change with them.

### Target

**Name the level.** `[[dod.item]]` gets an optional `level`: `unit`, `integration`, `api` or `e2e`. Without it an item
behaves as today. `init` drafts what it finds as comments and lists the levels it did not find as missing:

```toml
# Found: the `test:integration` script in package.json. Remove the # to require it.
# [[dod.item]]
# id = "integration"
# level = "integration"
# run = "npm run test:integration"
# when = ["db/**"]
```

**Set the lowest level.** A task must have passed, on its final tree, an item at or above its lowest level:

| Risk class | Lowest level (proposed) | If the project has none |
|---|---|---|
| Low | None | — |
| Normal | The gate, plus every item whose `when` matches | Nothing changes |
| High | `integration`, plus `e2e` where an `e2e` item matches the change | One open item names the missing level |

**Skip in the open.** A skipped level needs a waiver with a reason, shown in the final report. For a high-class change
only the human may give it, as in M2.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| A field on `[[dod.item]]` | A new table with four commands | The item already has a command, paths, a timeout, evidence and contract protection |
| Drafts are comments | `init` switches them on | A detected script may need a database nobody has here. A gate that is red on day one gets removed |
| The project names the paths a level protects | Parse the diff for SQL or HTTP | A guess per language is wrong often and slow. A path is reviewable |
| Ask for the level, not for a number of tests | A coverage threshold | Coverage counts lines, not the seam that breaks |

### Failure modes

- **A unit test is labelled `e2e`.** The label is a claim. The review of loosened checks sees a changed script, not a false name.
- **The level needs a service that is down.** The run fails and stays on record. The way on is a waiver or a block, not a skip.
- **Detection misses a tool.** The level is listed as missing, and a person corrects the draft.
- **Flaky end-to-end tests.** A failure is never remembered as a pass. The item stays open until a run is green.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Detection of one command | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`, `make_targets`, `node_command`, `init` |
| Levels, pipelines, services and fixtures, listed | [bootstrap.rs](../../rust/src/bootstrap.rs) | `find_environments`, `level_of`, `render_environments` |
| Project items and the drafted comment | [config.rs](../../rust/src/config.rs) | `ProjectItem`, `project_toml` |
| Items by path, waivers | [tasks.rs](../../rust/src/tasks.rs) | `applies`, `dod_waive_with`, `waiver_expired` |
| Removing an item asks the human | [contract.rs](../../rust/src/contract.rs) | `weakenings`, `in_force` |
| Removed tests are noticed | [loosened.rs](../../rust/src/loosened.rs) | `found`, `ITEM` |
| The method | [testing.md](../../rust/data/playbooks/testing.md) | `harness prove`, `[[gates.part]]` |
| Where to check a claim | [verifiable-environment.md](../../rust/data/playbooks/verifiable-environment.md) | `harness bootstrap --environments` |

### What is left

1. Add `level` and show it in `harness dod check`. Done when a project file without it gives byte-identical results.
2. Draft the four levels into the project file. Detection exists (`find_environments`); `init` does not use it yet.
   Done when the scratch repository above yields four named, commented items, and one with a single command yields the
   same file as today plus a list of missing levels.
3. The lowest level by risk class. Waits for the classes of M2 (#185). Done when the cases below pass.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Skips seen | Changes that miss their lowest level and are held open or waived, over all such changes | 100% |
| False demands | Items asked for that a reviewer calls unnecessary, over all items asked for | 10% or less |
| Levels found | Levels correctly drafted, over levels present, on 20 repositories labelled by hand | 80% or more |
| Defects found late | Defects first caught above the level that could have caught them, over all defects | Reported first, no target |

### Cases

| Case | Expected |
|---|---|
| A new query under `db/**`, declared high, with only unit tests passed | Open: names `integration` as missing |
| The same, and the integration item passed on this tree | Done |
| The integration run passed, then the query changed | Open again: the pass belongs to another tree |
| High class, no database here, human waives with a reason | Done, and the report shows the waiver |
| Negative: a project with only `make test` and no classes | Exactly as today, no new item |
| Negative: a documentation change in a project with all four levels | No test level is asked for |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 13 tests of `bootstrap`, the 11 on waivers and
`a_project_item_applies_only_when_matching_files_changed` passed. With the built binary in a throwaway home, the four-script
repository above gave one gate and one step. A task there added `db/q.sql` with a single check labelled as a unit test;
no item asked for integration.

On 2026-12-24, on Linux, on top of `3b2cc86`: the four `find_environments` tests and
`bootstrap_environments_lists_what_the_repository_describes_and_writes_nothing` passed. With the built binary in a
throwaway home, `harness bootstrap --environments` named all four levels in the four-script repository, and on this
repository the gate, three Makefile targets, two CI pipelines and four fixture directories, with integration, API and
end to end named by nothing.

### What this cannot show

No test repository set has been labelled, so detection quality is unknown. Listing reads names: a script called
`test:integration` may still mock its database. A passed level says the command was green. It
does not say the test covers the change; that stays with the reviewer.

## Open questions

- Is `integration` the right floor for a high-class change that has no storage or network? Proposed: yes, with a waiver
  as the way out, until the false-demand rate says otherwise.
