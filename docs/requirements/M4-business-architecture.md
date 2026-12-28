# M4 · Business architecture (Conway)

[简体中文](M4-business-architecture.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#186](https://github.com/Danceiny/harness/issues/186), [#258](https://github.com/Danceiny/harness/issues/258) |
| Read against | `e9b8b17` with the change for #186 and #258, 2026-12-27 |

**A project that says who owns what gets a gate, help with saying it, and a declaration that cannot be dropped
quietly.** A change across two declared owners cannot close until the handoff maps both, with no cell left open.
What is missing is experience: no real team has worked with it, so nobody knows how often it asks for nothing.

## Requirement and scope

A system mirrors the organization that builds it. When a change crosses a boundary between owners, the agent
finds that out before it ships, and writes down who owns each behaviour, who consumes it and who decides.

Out of scope: judging whether the split between teams is right, asking the other owner (A10 does that), and
rules about code layers, which are [M5](M5-technical-architecture.md).

## Design

### How it works today

- `.harness/project.toml` may declare areas under `[[owners.area]]`: an owner and one or more path globs.
  `path` accepts one glob or a list. Without areas, nothing is asked.
- `harness doctor` says when there are none. `harness bootstrap --boundaries` drafts them from a CODEOWNERS file and
  writes nothing: a person checks the draft and puts it in the file. It leaves out the line that gives everything to
  one team, and names areas that overlap.
- `evaluate` compares the files changed since the task began with the areas. Two owners or more, and the item
  `owners` fails until the handoff has a table under `## Owner map` with a row for each.
- Every row needs its five cells. A blank cell, a bare `unknown` or `unknown:` with nothing after it is an open cell;
  `unknown: ask finance` and `未知：问财务` are not. The verdict names each open cell with its row (counted from 1
  below the header) and column, including a row whose owner cell is blank.
- Only a table is a map: a bullet list or prose under `## Owner map` is not read, since every cell is what the map
  is for. The code comment says so.
- The areas are terms of the contract. Removing or changing one is asked about, and the accepted one stays in force
  meanwhile. Adding one applies at once. One owner named by two areas (an accepted area and a pending edit) counts
  once, so its change is still one crossing.
- A changed file that no area covers is named in the verdict. This is a note, never a refusal.

### Target

```toml
[[owners.area]]
owner = "payments"
path = ["payments/**"]
```

Built as described above. What stays open is whether it is worth its cost: the measures below, taken from real changes.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Draft from CODEOWNERS, a person confirms | Read CODEOWNERS as the rule | It says who reviews a file, which is often not who owns the behaviour |
| The map lives in the handoff | A separate design note | The handoff is already checked at every stop and read by the next agent |
| Count owners by path | Ask a model who owns the change | A path match is quick, repeatable and explainable |
| Any rewrite of an area is a question | Ask only when it gets narrower | Narrower or wider cannot be told safely from two globs; checks are already treated this way |

### Failure modes

- **The map is filled in to please the gate.** The check sees that cells are there, not that they are true. The
  evidence cell gives a reviewer something to open.
- **Areas overlap.** A file in two areas counts for both owners. That is intended for shared code, and noisy when
  the globs are careless.
- **Teams move and the areas do not.** The gate then asks about the wrong owner. A person changes the file and
  approves the request once.
- **Git cannot say what changed.** The item is skipped and says why.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Areas in the project file | [config.rs](../../rust/src/config.rs) | `OwnersConfig`, `OwnerArea` |
| The gate | [tasks.rs](../../rust/src/tasks.rs) | `owners_result`, `owners_of`, `OWNERS_ITEM` |
| Reading the map | [handoff.rs](../../rust/src/handoff.rs) | `OWNER_MAP`, `owner_map_names`, `owner_map_gaps` |
| The draft, and files without an owner | [boundaries.rs](../../rust/src/boundaries.rs) | `render`, `uncovered` |
| What the human accepted | [contract.rs](../../rust/src/contract.rs) | `extract`, `weakenings`, `owners` |
| The method | [business-architecture.md](../../rust/data/playbooks/business-architecture.md) | `Map ownership with evidence` |

### What is left

1. Count needless maps and missed crossings over the next changes here. Done when the measures below have numbers.
2. Try the draft on the CODEOWNERS file of a project with several teams.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Missed crossings | Merged changes a reviewer says crossed owners where the item passed or was absent, over all such changes | 5% or less |
| Needless maps | Maps a reviewer calls pointless, over all maps demanded | 20% or less |
| Coverage | Changed files covered by an area, over all changed files, in repositories that declare areas | Reported, no target |

### Cases

| Case | Expected |
|---|---|
| Change under `payments/` and `infra/`, no map | `owners` fails and names both owners |
| Same change, a full row for each owner | `owners` passes |
| Same change, rows with only the owner filled in | Fails and names the empty cells, each with its row and column |
| Same change, the `infra/` area deleted from the project file | The old area stays in force and one request is filed |
| A bare `unknown` in a cell | Fails and names the cell; `unknown: <how to find out>` passes |
| A new area added | Applies at once and asks nothing |
| Change inside `payments/` only | Passes, no map asked for |
| No areas declared | No `owners` item at all |

### What was run

On 2026-12-24 on Linux the unit tests of the gate, the contract and the draft passed, among them
`an_owner_map_with_open_cells_is_no_map_and_uncovered_files_are_named`,
`owner_areas_and_the_samples_of_a_rule_are_part_of_the_contract` and
`areas_are_drafted_from_codeowners_and_read_back_as_areas`.

On 2026-12-27 on macOS, `rust/tests/owners.rs` runs the built binary in a scratch home of its own for the four
acceptance cases of #258: deleting an area, changing its owner or changing its glob keeps the accepted area in force
and files one contract request; adding an area applies at once and asks nothing; a blank cell, a bare `unknown` or a
blank owner cell fails naming its row and column, while `unknown: ask finance` passes; a list under the heading is
not a map; a project with no areas gets no `owners` item. The unit tests `every_open_owner_map_cell_is_named_with_its_row_and_a_bare_unknown_is_open`,
`every_change_to_an_area_or_its_removal_keeps_the_old_one_and_asks_once` and
`a_project_without_areas_keeps_no_owners_term_and_is_asked_nothing` cover the same rules in process.

This repository now declares two areas, `core` and `desktop`. The change of
[PR #295](https://github.com/Danceiny/harness/pull/295), applied again in a scratch clone, crosses both, and the built
binary refused it and named them. Of the last 60 merges, 2 cross the two. With an area for the experiments it would
have been 12, most of them false, so there is none.

### What this cannot show

One person answers for both areas here, so this shows that the gate fires, not that it helps two teams. A correct map
does not show that the owners agreed.

## Open questions

- Should a crossing also need a sent ask to the other owner? Proposed: no. The map names the decider, and A10
  already holds asks to being sent.
