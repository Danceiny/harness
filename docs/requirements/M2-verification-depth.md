# M2 · Efficiency against quality: no over-verification

[简体中文](M2-verification-depth.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#185](https://github.com/Danceiny/harness/issues/185), [#195](https://github.com/Danceiny/harness/issues/195), [#105](https://github.com/Danceiny/harness/issues/105) |
| Read against | `0491cb0` with #185, 2026-12-24 |

**How deep a change is checked follows its risk, once the project declares levels.** A project that declares none is
checked as before. This page defines the **risk class**
that [M1](M1-priority.md), [M8](M8-test-ladder.md) and [A9](A9-time-sense.md) refer to. The levels are a baseline that the
human can move for one task while it runs. Time left limits only the
checks a project marks as further.

## Requirement and scope

The checks a change owes follow from what it can break. A dangerous change cannot close under-verified. A harmless
one is not held to the full suite. The [benchmark case](../case-hotel-benefits.md), row 6, has the cost of the other way:
thousands of synthetic checks while the one that mattered stayed impossible.

Out of scope: which test level proves what ([M8](M8-test-ladder.md)), and the wait for a human ([A9](A9-time-sense.md)).

## Design

### How it works today

- **Reuse.** A pass is remembered for the command and the content of the tree. `harness verify` run twice in a scratch
  repository answered `cached: unchanged since …` the second time, and ran again after one file changed.
  A failure is never remembered.
- **Parts.** `[[gates.part]]` names the files each part of the gate reads. Only parts whose files changed run again. This
  repository uses it so that a documentation change does not repeat the Rust tests.
- **Extra checks by path.** A `[[dod.item]]` with `when` is owed only by changes that touch those paths.
- **Not loosened unseen.** Weakening the gate asks the human. When the scripts or tests under it were loosened, the task stays
  open until somebody other than the agent has looked.
- **Levels.** `[risk.low]` and `[risk.high]` name paths and the least checks of each class, as described below. `harness retro`
  shows the share of working time spent on checks.
- **One task off the baseline.** `harness task depth light|full|deep|auto` follows what the human says about this task. An agent may
  ask for more on its own; less needs the human's message, and a high path keeps its checks.
- **Time left.** The project marks a check beyond the least with `further = true`. The mode caps the time of those checks, and
  what is left out is listed as `NOT RUN` ([A9](A9-time-sense.md)).

### Target

**The risk class of a change.** One of three, computed each time from the files changed since the task began. When
several rules match, the highest class wins.

| Class | When | Least it owes | Who may owe less |
|---|---|---|---|
| Low | Every changed file is under a path the project declared low, and the task's severity is the ladder's lowest | The project's light check, instead of the gate | Not needed |
| Normal | Everything else, and whenever git cannot say what changed | The gate | The human, by changing the contract |
| High | A changed file is under a path declared high, or the task's layer is `system` or above | The gate and the checks declared for high | Only the human, on the record, for the files they were shown |

A project that declares nothing has only Normal and is verified as today.

**Time left.** Time never lowers the class or its least checks. It limits what comes on top:

```text
allowed = least(class)                       always runs
        + further checks, while minutes spent on them < cap(mode)
cap     = 30% of the time left, up to the limit of the mode (see A9)
```

Checks left out by the cap are listed as not run. If the least checks alone need more than the time left, the human
hears it now, with two options: cut scope or move the deadline. `harness retro` shows the share of working time
that went to checks, overlaps counted once.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Class from paths, severity and layer | The agent estimates the risk | The one under time pressure would grade its own work |
| Three classes, the middle one undeclared | A numeric score | People can argue about three words, and existing projects keep their behaviour |
| The cap covers only what exceeds the minimum | One cap for all checks | A short deadline would become a reason to ship payments untested |
| Low replaces the gate | Low runs the gate in part | A project that wants a partial gate already has `[[gates.part]]` |

### Failure modes

- **Low is declared too wide.** Widening low or narrowing high counts as loosening the contract and asks the human.
- **A dangerous file is moved to a low path.** Both names of a move count as changed.
- **One stray file raises the class.** That is intended. The verdict names the file, so it can go into its own task.
- **A slow or hanging check eats the budget.** The timeout of the gate still ends it, and the run is recorded as failed.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Receipts, parts and conditional items | [tasks.rs](../../rust/src/tasks.rs) | `command_key`, `remember`, `applies`, `evaluate` |
| Gate parts and project items | [config.rs](../../rust/src/config.rs) | `GatePart`, `ProjectItem`, `timeout_minutes` |
| Loosening needs a yes | [contract.rs](../../rust/src/contract.rs) | `weakenings`, `gate_parts` |
| Tests and scripts watched | [loosened.rs](../../rust/src/loosened.rs) | `found`, `LEVELS` |
| Duration of every run | [evidence.rs](../../rust/src/evidence.rs) | `duration_s`, `run_recorded_env` |
| Classes, waivers and depth | [risk.rs](../../rust/src/risk.rs) | `judge`, `waive`, `set_depth` |
| Counts of runs and failures, share of time | [retro.rs](../../rust/src/retro.rs) | `summarize` |

### What is left

1. Join equal checks already in flight and learn their cost (#105). Done when two checkouts of one tree run a check once.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Under-verified | Closed high-class changes missing a least check without a waiver, over all closed high-class changes | 0 |
| Over-verified | Low-class changes that ran the full gate, over all low-class changes | 10% or less |
| Time on checks | Seconds covered by check runs, over seconds at work, overlaps once | Reported first, no target |
| Escaped defects by class | Defects found after closing, per 100 closed tasks of the class | Low no worse than normal |

### Cases

| Case | Expected |
|---|---|
| Only `docs/a.md` changed, `docs/**` is low | The light check runs, the gate does not |
| `docs/a.md` and `src/app.rs` changed | Normal: the gate runs |
| A file under a high path changed and only the gate passed | Not done, and the missing check is named |
| A high file is renamed into `docs/` | Still high |
| Negative: an agent waives the high checks with its own reason | Refused. With the human's message it is recorded |
| 20 minutes left, the least checks take 5, the further ones 40 | The least ones run, then the cap; the rest is listed as not run |
| 10 minutes left, the least checks take 25 | The human is told. Nothing closes as verified |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `the_gate_runs_only_the_parts_whose_files_changed`,
`a_project_item_applies_only_when_matching_files_changed`, `a_failure_is_never_cached` and the 9 tests of `retro` passed.
Reuse was also seen with the built binary, as described above. An earlier result gives the price of the full gate: on
2026-12-21 this repository's `make verify` took a median of 9.92 minutes over six serial runs on one 14-core machine
([RSI-006](../../experiments/rsi-006/measurement.md)). With #185 the tests of `risk.rs` passed. They replay
the first five cases, and the depth the human asks for. The last two pass with a pinned clock since #195
([time_limits.rs](../../rust/tests/time_limits.rs)).

### What this cannot show

How often work is over- or under-verified today is unknown: no project has declared levels for long, so there is no baseline. Paths are a
proxy for risk. A one-line change in a harmless directory can still break production.

## Open questions

- Is 30% the right share? It is the figure of the time-sense playbook and has not been measured.
- Should harness suggest levels on `harness init`? Proposed: draft them as comments, and let the owner decide.
