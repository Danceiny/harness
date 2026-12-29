# M2 · Efficiency against quality: no over-verification

[简体中文](M2-verification-depth.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#185](https://github.com/Danceiny/harness/issues/185), [#195](https://github.com/Danceiny/harness/issues/195), [#105](https://github.com/Danceiny/harness/issues/105) |
| Read against | `cd33b7f8`, 2026-12-28 |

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

Of the two terms, the mode's own limit is the one that binds over most of the range of time left. The share is the
operative term chiefly in the short modes, and without a deadline it never applies at all; the measurement below
gives the crossover for each mode.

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
| The cap on further checks, and the share of the time left it is | [clock.rs](../../rust/src/clock.rs) | `CHECKS_SHARE`, `checks_cap`, `Limits` |
| Leaving a further check out for want of time | [tasks.rs](../../rust/src/tasks.rs) | `further_item`, `further_spent`, `NOT_RUN` |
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

On 2026-12-28, at `cd33b7f8` on Linux with 4 cores, the 30% share was taken apart and measured against what this
repository can say about it ([m2-checks-share](../../experiments/m2-checks-share/README.md)):

- **What the share governs.** `CHECKS_SHARE` is read only by `checks_cap` and changes behaviour in one place,
  `further_item`: the wall clock a `further = true` item may take, `min(the mode's limit, 30% of the time left plus
  what is already spent)`. It is not a share of tests, of code, or of the parts of the gate.
- **It has never capped a check here.** No `further = true` item is declared in this repository, no `[risk.*]` path, no
  `[time.*]` number, and no task record with a deadline is committed. The constant has never bound a run of this
  gate, so this history can neither confirm 30% nor measure a figure to put in its place. It stays as it is: a
  number with no basis is no better for being new.
- **Where the share is the term that binds.** On 83% of blitz's range of time left, 50% of sprint's, 30% of
  standard's and about none of deep's; never without a deadline. The corners are already pinned by
  `a_replayed_clock_gives_the_same_modes_limits_and_announcements`: 25 h left in deep is told as `7h30m`, which is
  the share, while 24 h in standard, 4 h in sprint and 1 h in blitz are told as the limit.
- **What the gate costs.** At `cd33b7f8`, `make verify` took 396 s of wall clock (6.60 min) over 109 parts and
  1123 CPU-seconds, and its longest single part took 261 s (4.35 min). The documentation part alone takes 1.6 s.
  For the cap to admit one further check the size of that gate, 22 minutes must be left, which 37% of blitz's
  range does not have.
- **The longest part was not a floor.** Most of those 261 s were one command replaying a golden corpus that could
  not change, and [#544](https://github.com/Danceiny/harness/pull/544) stopped it replaying there; what a part
  costs is a thing to measure and reduce, not a bound the cores are up against. At `5d07640a` the same gate costs
  322 s of wall clock (5.37 min) over 110 parts and 1057 CPU-seconds, measured the same way with the build
  included, and its longest part 143 s (2.38 min) -- 13.5% of the CPU-seconds where `rsi012` was 23.2%. With a
  warm target the same gate is 273 s. The bound left is the sum of the parts over the cores, not any one part
  (`results/gate-cost-5d07640a.json`).
- **What the parts save.** Replayed through the globs the product itself matches with, 95.9% of the 294 merged pull
  requests make every part stale and run the whole gate, and so do 89.8% of the 498 commits since `03637275`. The
  parts spare between 3.3% and 10.2% of changes, worth about 4% of gate time per pull request. Some of that is
  waste: 4 of the 294 pull requests and 52 of the 769 commits ran the whole gate for Markdown alone that
  `!docs/**` and `!*.md` do not claim, such as `experiments/**/README.md` and `rust/PORTING.md`. Four more of
  each are `rust/data/**` playbooks, which `include_str!` makes real inputs of, so the gate is right to run there.

### What this cannot show

How often work is over- or under-verified today is unknown: no project has declared levels for long, so there is no baseline. Paths are a
proxy for risk. A one-line change in a harmless directory can still break production. Two of the measures above
cannot be computed here at all: with no `[risk.low]` path declared, the count of low-class changes is zero, so
over-verified is 0 of 0, and the part shares measured in this repository are about parts, not risk classes.

## Open questions

- Is 30% the right share? Open, and now known to be unanswerable from this repository: the share caps only
  `further = true` checks, of which none is declared here, and no task record carries a deadline to measure
  against. What an answer needs is named in [m2-checks-share](../../experiments/m2-checks-share/README.md): real
  further checks, real deadlines, what those checks really cost, and the defects a 30% cut-off lets through. Until
  a project has run with levels declared, the figure stays the time-sense playbook's.
- Should a further check that cannot fit be left out before it starts? `further_item` runs one whenever any time is
  left and reports `not-run` when it times out, so the budget goes to a check that was never going to finish.
- Should harness suggest levels on `harness init`? Proposed: draft them as comments, and let the owner decide.
