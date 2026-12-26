# M8 · Testing: unit → integration → API → end to end

[简体中文](M8-test-ladder.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#189](https://github.com/Danceiny/harness/issues/189) |
| Read against | `77b51f8` with the change for #189, 2026-12-25 |

**A check can say which test level it is, and a high-risk change is not done until one at the asked level has passed.**
`harness init` drafts the levels it finds and names the missing ones. The level is a claim: nothing sees whether an
"integration" test really reaches a database. No team has worked with it yet.

## Requirement and scope

A change is proven at the level that can fail for the right reason. A unit test cannot prove a query, and an
integration test cannot prove a login page. Skipping a level is possible, but in the open.

The risk class is defined in [M2](M2-verification-depth.md#target). Out of scope: judging whether a test is good, and
running tests. The repository's own tools do that ([M14](../design-brief.md)).

## Design

### How it works today

- `detect_gate` takes the first match in a fixed list: a Makefile target (`verify`, `check`, `test`, `ci`), a
  package script (`verify`, `check`, `test`), then a default for Cargo, Go, pytest, Maven or Gradle.
- `harness init` drafts the levels it finds as commented `[[dod.item]]` entries, and writes which levels no script or
  configuration names. A repository with one command gets the file it always got, plus that line.
- `harness bootstrap --environments` lists, without running anything, what the repository describes: the gate, each
  Makefile target and package script whose name claims a level, browser-test configurations, Testcontainers in a
  manifest, CI pipelines, compose services and fixture directories. Then it names the missing levels and prints the
  same drafts, for a repository that has its project file already.
- The `verifiable-environment` playbook is the method around it: from the claim to the level where it fails, find
  before building, prove the check reached its target, and ask early when the level is someone else's.
- A `[[dod.item]]` takes an optional `level`: `unit`, `integration`, `api` or `e2e`. Its verdict shows the level. With
  `when` it is mandatory for the paths it names.
- `[risk.high]` takes the lowest level, beside its commands or in their place. The change then owes a passing item at
  that level or above, on the tree as it stands. The `risk` item names what is missing: no such check, one whose `when`
  leaves the change out, or one that has not passed.

| Risk class | What a change owes |
|---|---|
| Low | The project's light checks. No level |
| Normal | The gate, plus every item whose `when` matches |
| High | The same, the commands of `[risk.high]`, and an item at its `level` or above. An `e2e` item that matches is owed anyway |

- **A skip is open.** Only the human waives the checks of a high-risk change, with a reason, and it is shown in the
  final report. It covers the commands and the level together.
- Lowering the level, or giving an accepted check another label, asks the human. Raising it applies at once.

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
| The lowest level of a high-risk change | [risk.rs](../../rust/src/risk.rs) | `hold_to_level`, `judge`, `waive` |
| Detection of one command | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`, `make_targets`, `node_command`, `init` |
| Levels, pipelines, services and fixtures, listed | [bootstrap.rs](../../rust/src/bootstrap.rs) | `find_environments`, `level_of`, `draft_checks` |
| Project items and the drafted comment | [config.rs](../../rust/src/config.rs) | `ProjectItem`, `TEST_LEVELS`, `project_toml` |
| Items by path, waivers | [tasks.rs](../../rust/src/tasks.rs) | `applies`, `dod_waive_with`, `waiver_expired` |
| Removing an item asks the human | [contract.rs](../../rust/src/contract.rs) | `weakenings`, `in_force` |
| Removed tests are noticed | [loosened.rs](../../rust/src/loosened.rs) | `found`, `ITEM` |
| The method | [testing.md](../../rust/data/playbooks/testing.md) | `harness prove`, `[[gates.part]]` |
| Where to check a claim | [verifiable-environment.md](../../rust/data/playbooks/verifiable-environment.md) | `harness bootstrap --environments` |

### What is left

1. The recognition measured on 20 repositories labelled by hand. Done when the numbers are published.
2. Use by one team on its own high-risk paths. Done when the share of checks asked for in vain is known.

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

On 2026-12-25, on Linux, in scratch homes:

- The first five cases above are tests: `a_query_with_only_unit_tests_is_told_which_level_is_missing`,
  `a_check_at_the_level_or_above_counts_on_the_tree_it_ran_on` and `init_drafts_the_levels_as_comments_and_names_the_missing_ones`;
  the last one is checked in the first of them.
- The built binary, on a repository with `test`, `test:integration`, `test:e2e` and a Playwright configuration: `harness init`
  drafted integration and e2e and named `api` as missing. A new `db/q.sql` stayed open until an item at `integration` had passed.
- The recorded results of `harness init` changed by the one line that names the missing levels, and by the commit ids that follow
  from it.

### What this cannot show

No test repository set has been labelled, so detection quality is unknown. Listing reads names: a script called
`test:integration` may still mock its database. A passed level says the command was green. It
does not say the test covers the change; that stays with the reviewer.

## Open questions

- Is `integration` the right floor for a high-class change that has no storage or network? Proposed: yes, with a waiver
  as the way out, until the false-demand rate says otherwise.
