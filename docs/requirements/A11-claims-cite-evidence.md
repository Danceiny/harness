# A11 · A claim of done cites its evidence

[简体中文](A11-claims-cite-evidence.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.3 |
| Tracked by | [#125](https://github.com/Danceiny/harness/issues/125) |
| Read against | `0491cb0`, 2026-12-24 |

**A final message that says "done" without a run behind it is sent back once.** The cited run must exist, have passed, be
unchanged since, and fit the tree as it stands. After that one refusal the message goes through and is counted, because
closing a task is held by the Definition of Done, not by wording. The check reads whether a citation is valid, not whether
it is about the claim.

## Requirement and scope

A reader can open the run behind every outcome an agent announces. The [benchmark case](../case-hotel-benefits.md) is
where this comes from (row 4): twenty corrections followed a message that said something was done and was wrong.

Out of scope: deciding the acceptance items (A1), keeping the runs (H2), and the style of a report (X1).

## Design

### How it works today

- At the stop, the last message is read sentence by sentence. 11 patterns recognise an outcome in English and Chinese
  ("fixed", "tests pass", "已合入"). Two guards let out negations, conditions and plans.
- A claim needs an evidence id or a commit on its own line. A line without one is named in the refusal.

| Citation | Checked |
|---|---|
| `E-…` | Recorded for a repository of this task, passed, did not time out, unchanged since it was recorded, made at the present commit with no uncommitted file written later |
| A commit | Exists in a repository of the task |

- The first unsupported message is refused, with the reason for each claim. A later one in the same stretch only journals
  `claims.unsupported`. A new message of the human starts a new stretch.
- A list of what is still left ("TODO", "Remaining", "遗留") is sent back until the items are done or each one cites a
  record that shows somebody else has to move (#494). Unlike a claim, it holds within the usual stop limits.
- With no task in hand, an outcome is refused once and pointed at `harness task new`. After `harness done` in the same
  session the report passes, since the record behind it was just checked.

### Target

What must stay true: a citation is checked against the store and never only matched as text, and the check stays a
reader's aid. It must not block forever on a sentence it may have misread.

One step is open. A claim states what it is about, such as a deployment or an interface, and the observation it cites is
bound to the same target (#125). The pilot does this in its own files. It would come here only if the pilot shows that it
catches wrong claims.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Refuse once, then count | Refuse until it cites | Patterns misread sentences. The Definition of Done already holds the task |
| Patterns | A model reads the message | The stop hook must be fast, work offline and give the same answer twice |
| Only outcomes need a citation | Every statement of a change | "Fixed the gateway dropping two fields" describes a commit, which is its own evidence |
| A run goes stale with the tree | Any passing run | An edit after the test is exactly how a wrong "tests pass" happens |

### Failure modes

- **An outcome in other words.** "The bug no longer occurs." is not recognised. The open items of the task still hold.
- **A valid run about something else.** "Deployed to production" with the id of a unit-test run passes.
- **An old commit** counts for any claim, since only its existence is checked.
- **The same message is sent again.** It passes and is counted.
- **An agent tool without a stop hook**, or one that does not hand over the last message, is not checked.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Reading claims | [claims.rs](../../rust/src/claims.rs) | `SAYS`, `GUARDS`, `claims`, `sentences` |
| Checking citations | [claims.rs](../../rust/src/claims.rs) | `problems`, `stale`, `altered`, `has_commit` |
| Leftovers, and no task in hand | [claims.rs](../../rust/src/claims.rs) | `leftovers`, `problems_in_project` |
| Open items sent back to be done | [todos.rs](../../rust/src/hooks/todos.rs) | `challenge`, `unsettled` |
| The refusal and the counts | [hooks.rs](../../rust/src/hooks.rs) | `claims_blocks`, `claims.unsupported`, `claims.leftovers`, `claims.no_task` |
| Whether a run is still what was recorded | [seal.rs](../../rust/src/seal.rs) | `standing` |

### What is left

1. The relation between a claim and what it cites (#125). Done here only when the pilot reports how many wrong claims it
   caught that this check let through.

Nothing else is planned. What would reopen it: a false-claim rate from real sessions above the target below, or a tool
whose messages the patterns do not fit.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Missed claims | Labelled outcome sentences not recognised, over all labelled ones, per language | 10% or less |
| False claims | Sentences recognised that a reader calls no outcome, over all recognised | 5% or less |
| Unsupported endings | Turns that ended with `claims.unsupported`, over turns that ended with a claim | Reported per tool |
| Corrections after a claim | Human corrections that follow a claim of done, over claims | Falling; the case had 20 corrections |

### Cases

| Case | Expected |
|---|---|
| "All tests pass." or "测试全部通过。" | Sent back once. Holds today |
| The same with the id of a passing run | Passes. Holds today |
| With the id of a failed run, or one that does not exist | Sent back, with the reason. Holds today |
| A tracked file is edited after the run | Sent back, naming the file. Holds today |
| "The tests do not pass yet." | Not a claim. Holds today |
| "The bug no longer occurs." | Should be a claim. Missed today |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `claims::tests` (10) and the hook tests on claims passed, among them
`a_claim_with_no_run_behind_it_is_sent_back_once` and
`a_task_closed_this_turn_is_a_record_and_passes_but_its_leftovers_still_hold`; `golden_hooks_v1` passed. The six cases above
were also given to the stop hook of the built binary, each in a new stretch, with the results in the table. "Deployed to
production" citing a run of `make verify` passed.

### What this cannot show

The sentences were chosen by hand. There is no labelled set from real sessions, so neither rate has a baseline, and nothing
shows yet that corrections became fewer.

## Open questions

- Should a cited commit be one made since the task began? Proposed: yes, for claims about the task's own work.
