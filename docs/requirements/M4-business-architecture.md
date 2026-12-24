# M4 · Business architecture (Conway)

[简体中文](M4-business-architecture.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#186](https://github.com/Danceiny/harness/issues/186), [#258](https://github.com/Danceiny/harness/issues/258) |
| Read against | `0491cb0`, 2026-12-24 |

**A project that says who owns what already gets a gate; no project is told to say it, and the gate can be
switched off by deleting a line.** A change across two declared owners cannot close until the handoff names
both. Three things are missing: help with declaring owners, protection of the declaration, and a look at what
the map says beyond the names.

## Requirement and scope

A system mirrors the organization that builds it. When a change crosses a boundary between owners, the agent
finds that out before it ships, and writes down who owns each behaviour, who consumes it and who decides.

Out of scope: judging whether the split between teams is right, asking the other owner (A10 does that), and
rules about code layers, which are [M5](M5-technical-architecture.md).

## Design

### How it works today

- `.harness/project.toml` may declare areas under `[[owners.area]]`: an owner and one or more path globs.
  Without areas, nothing is asked.
- `evaluate` compares the files changed since the task began with the areas. Two owners or more, and the item
  `owners` fails until the handoff has a section `## Owner map` with a row for each.
- Only the second cell of each row, the owner's name, is read. A row with every other cell empty passes. A bullet
  list of owners is refused, although the code comment says a list works.
- Switching the item off through `[dod] disable` is a loosening the human must approve. Removing an area is not:
  the areas are not among the terms the contract remembers. Deleting one in the same change turned the refusal
  into a pass, with no question filed.
- A file that no area covers belongs to nobody, and nothing says so.

### Target

```toml
[[owners.area]]
owner = "payments"
path = ["payments/**"]
```

1. **Declared with help.** `harness doctor` says when a repository has no areas. If a CODEOWNERS file exists, a
   draft of the areas is printed from it. It takes effect only when a person puts it in the file.
2. **Protected.** The areas join the contract's terms. Removing one, renaming its owner or changing its globs is
   asked about like any rewritten check. Adding one applies at once.
3. **Complete.** Every row names the behaviour, the consumers, the decider and the evidence. `unknown` is allowed
   in a cell when it says how to find out. An empty cell is not.
4. **Visible gaps.** The verdict lists changed files that no area covers. This is a note, never a refusal.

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
| Reading the map | [handoff.rs](../../rust/src/handoff.rs) | `OWNER_MAP`, `owner_map_names` |
| What the human accepted, without the areas | [contract.rs](../../rust/src/contract.rs) | `extract`, `weakenings` |
| The method | [business-architecture.md](../../rust/data/playbooks/business-architecture.md) | `Map ownership with evidence` |

### What is left

1. Put the areas under the contract. Done when deleting an area leaves the old one in force and files one request.
2. Check the whole row, and either accept a bullet list or correct the comment. Done when the cases below pass.
3. Add the doctor line and the CODEOWNERS draft. Done when a repository without areas gets the line, and nothing is
   written without a person.
4. Declare the areas of this repository and use them in one real change that crosses two owners.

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
| Same change, rows with only the owner filled in | Fails and names the empty cells. Today: passes |
| Same change, the `infra/` area deleted from the project file | The old area stays in force and one request is filed. Today: passes |
| Change inside `payments/` only | Passes, no map asked for |
| No areas declared | No `owners` item at all |

### What was run

On 2026-12-24, at `0491cb0` on Linux, the three unit tests of the gate passed:
`a_project_that_declares_no_owners_is_asked_for_no_owner_map`,
`a_change_that_crosses_two_owners_needs_an_owner_map_in_the_handoff` and
`a_project_can_switch_the_owner_map_item_off`. In a scratch repository with two areas, the built binary refused
the change without a map, passed it with empty rows, refused a bullet list, passed it after an area was deleted,
and asked the human when the item was switched off. The gate itself came with
[PR #43](https://github.com/Danceiny/harness/pull/43).

### What this cannot show

This repository declares no areas, so the gate has never met a real change here and there is no false-alarm
rate. A correct map does not show that the owners agreed.

## Open questions

- Should a crossing also need a sent ask to the other owner? Proposed: no. The map names the decider, and A10
  already holds asks to being sent.
