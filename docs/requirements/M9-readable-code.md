# M9 · Coding: readable first, performance as habit

[简体中文](M9-readable-code.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#190](https://github.com/Danceiny/harness/issues/190), [#185](https://github.com/Danceiny/harness/issues/185) |
| Read against | `0491cb0`, 2026-12-24 |

**A second pair of eyes is enforced where a check was loosened or a file is handed over, not where code was
written.** For a code change the author can still sign the review. Existing linters are required only if the project
wires them in, and a claim of speed needs no numbers. The plan is to reuse the project's linters, extend the
separate-reviewer rule to risky diffs, and ask for two benchmark runs behind every claim of speed.

## Requirement and scope

Code is written to be read by the next person, and the check for that is not the author's opinion. Work that claims to
be faster shows it. Three mechanisms carry this: the repository's own linters, an independent review for changes of
medium risk or more, and a benchmark before and after.

Out of scope: a style of our own, how risk is computed ([#185](https://github.com/Danceiny/harness/issues/185)), and
comments ([M15](M15-comment-sicko.md)).

## Design

### How it works today

- `detect_gate` picks one command: a `verify`, `check`, `test` or `ci` target, then the usual test command of the
  language. A Rust project without a Makefile gets `cargo test`. A linter configuration in the repository is not
  noticed.
- A project can require its linter with a `[[dod.item]]`, and an agent cannot quietly remove it.
- When a task loosened its own checks, the item `checks` stays open until a different session, or the human, has
  looked. When a file is handed to a person, a different session must sign it. Both refuse the session that did the work.
- `harness dod review` on an ordinary item records a digest of the file, but no author. The session that wrote the file
  can start the review and sign it.
- `[gates] interrogate_layers` requires an adversarial report for high layers. The author may write it, and "none found"
  is accepted without a single challenge.
- The coding playbook says "no numbers, no performance claim". The claim check at the stop looks for words such as done,
  fixed or passed. A sentence that says "3x faster" is not among them.

### Target

1. **Linters by detection.** `harness init` and `harness doctor` recognize a linter the repository already configures and
   print the item for it. A person accepts it. The item runs on changed paths only.
2. **Independent review by risk.** From medium risk on, the task gains an item `review`. It records the digest of the
   diff since the task began and the session that wrote it. Only another session, or the human, can sign. Any later edit
   to the diff opens it again. The reviewer gets the coding playbook and the flagship tier.
3. **Numbers behind speed.** A final message that claims better speed, memory or cost must cite two runs with the same
   command: one on the commit where the task began, one on the final tree. Input size and machine are part of the output.

A new check starts as a note. It refuses only when its false-alarm rate on real changes is known.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| The project's own linters | A rule set shipped by harness | The team has chosen its rules. A second set starts arguments |
| Extend the record that `dod review` keeps | A new review record | Digest, signer and reopening already work for handed-over files |
| Review by session, not by model | Require another model | A fresh context is what removes the author's view. Tiers already send reviews to the flagship |
| Two cited runs | A benchmark service | The evidence record already keeps command, output, commit and machine |

### Failure modes

- **The reviewer signs without reading.** The signature must cite something that can be checked. Findings per review are
  counted, so a reviewer who never finds anything is visible.
- **One person has one session.** The human can sign in the chat or the terminal, as for loosened checks.
- **A linter reports old problems.** Only changed paths count, or the tool's own baseline is used.
- **A benchmark is noisy.** Both runs show their spread. A difference inside it is reported as no difference.
- **The session id is wrong.** A tool that reports no session cannot sign.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Finding the gate | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`, `node_command` |
| Review with a digest and a separate signer | [tasks.rs](../../rust/src/tasks.rs) | `dod_review`, `attest_review`, `producer` |
| Review of handed-over files | [delivery.rs](../../rust/src/delivery.rs) | `require` |
| Another session looks at loosened checks | [loosened.rs](../../rust/src/loosened.rs) | `look`, `found` |
| Adversarial report by layer | [interrogate.rs](../../rust/src/interrogate.rs) | `gate_problems_for`, `none_found` |
| Claims that need evidence | [claims.rs](../../rust/src/claims.rs) | `SAYS`, `problems` |
| The method | [coding.md](../../rust/data/playbooks/coding.md) | `No numbers, no performance claim` |

### What is left

1. Recognize linters for three languages and print the item. Done when a repository without one is told nothing.
2. Record an author on a review of a diff, and refuse that session as signer. Done when the cases below pass.
3. Switch the review on by risk class, after M2 delivers the class. Until then, a project can ask for it by path.
4. Add claims of speed, memory and cost to the claim check, as a note first.
5. Publish false alarms from real changes, then decide which of the three may refuse.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Independent reviews | Changes of medium risk or more signed by another session or the human, over all such changes | 100% |
| Defects caught in review | Defects a review found, over those plus defects found after merge | Reported, no target |
| False alarms | Refusals and notes a reviewer calls wrong, over all of them, per check | 10% or less before it refuses |
| Speed claims with numbers | Claims citing two comparable runs, over all claims of speed | 100% |

### Cases

| Case | Expected |
|---|---|
| The session that wrote the diff signs the review | Refused. Today: accepted for an ordinary item |
| Another session signs, then one line of the diff changes | The review is open again |
| "The list endpoint is 3x faster", no evidence cited | A note asks for two runs |
| The same sentence with two runs of different commands | A note: the runs cannot be compared |
| A low-risk change to documentation | No review asked for |
| A repository with a linter configuration and no item for it | One line in `harness doctor` |

### What was run

On 2026-12-24, at `0491cb0` on Linux: 6 unit tests of `loosened`, 4 of `interrogate`, 13 of `bootstrap` and the 10
whose name contains "review" passed, among them `the_session_that_did_it_cannot_be_the_one_that_looks` and
`none_found_is_legal`. In a scratch repository, one session started `harness dod review` on an ordinary item and signed
it with a passing run, and `harness done` closed the task.

### What this cannot show

No review by a second session has been compared with one by the author, so the defects it would catch are unknown. A
linter measures what it has rules for. It does not measure whether a reader understands the code.

## Open questions

- Should an adversarial report also need a separate session? Proposed: yes, with the same signer rule as the review.
