# M9 · Coding: readable first, performance as habit

[简体中文](M9-readable-code.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#190](https://github.com/Danceiny/harness/issues/190), [#185](https://github.com/Danceiny/harness/issues/185) |
| Read against | `00f1765` with the change for #190, 2026-12-25 |

**A risky change is read by another session, a task that promises speed shows two comparable runs, and a linter nobody
runs is named.** What is not known yet is how often these checks ask in vain outside this repository, and whether the
reviews find defects.

## Requirement and scope

Code is written to be read by the next person, and the check for that is not the author's opinion. Work that claims to
be faster shows it. Three mechanisms carry this: the repository's own linters, an independent review for changes of
medium risk or more, and a benchmark before and after.

Out of scope: a style of our own, how risk is computed ([#185](https://github.com/Danceiny/harness/issues/185)), and
comments ([M15](M15-comment-sicko.md)).

## Design

### How it works today

- `detect_gate` picks one command: a `verify`, `check`, `test` or `ci` target, then the usual test command of the
  language.
- **Linters.** harness knows the configuration files of 13 linters. When neither the gate nor a project check reaches
  one, as far as their scripts can be followed, `harness init` and `harness doctor` say so. `harness bootstrap --linters`
  drafts the `[[dod.item]]`, with the repository's own `lint` script where it has one, and says whether the configuration
  limits complexity. A person puts it in; from then on an agent cannot quietly remove it.
- **Comments.** `harness comments scan --changed` reads only the comments the task added ([M15](M15-comment-sicko.md)).
  The same draft has it as an item, commented out.
- **Independent review.** The item `reviewed` holds the digest of the task's own change — what the checkout holds
  that `origin/main` does not, plus commits made there since the task began that the default branch already holds,
  plus the uncommitted work — and a task with no own change on a clean tree is skipped (#407). It is owed from P7 up,
  by a change that touches data, a contract, production, money, access or `[core]`, and by one under `[risk.high]`.
  Only another session or the human signs, and an edit opens it again.
- **Numbers.** The item `measured` is owed when code changed and the title promises something faster or cheaper, or the
  handoff gives the gain as a number. It wants two passing runs named as a benchmark: one on the commit the change is
  read from, one on the tree as it stands, same command and platform. Or `## Measurements` in the handoff.
- `[gates] interrogate_layers` requires an adversarial report for high layers. The author may write it.
- `[dod] disable = ["measured"]` or `["reviewed"]` switches one off. The human is asked.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| The project's own linters | A rule set shipped by harness | The team has chosen its rules. A second set starts arguments |
| Extend the record that `dod review` keeps | A new review record | Digest, signer and reopening already work for handed-over files |
| Review by session, not by model | Require another model | A fresh context is what removes the author's view. Tiers already send reviews to the flagship |
| Speed is asked of the title and the handoff | Read every final message | Both stay on record, and a wrong guess there is easy to see |
| Two recorded runs | A benchmark service | The evidence record already keeps command, output, commit and machine |

### Failure modes

- **The reviewer signs without reading.** harness asks what was read and looked for, and cannot tell whether it was.
  Findings per review are not counted yet.
- **One person has one session.** The human can sign in the chat or the terminal, as for loosened checks.
- **A linter reports old problems.** The draft says to run it once first. The tool's own baseline is the way on.
- **A benchmark is noisy.** harness shows both times and does not compare them. The benchmark has to print its spread.
- **A title only sounds like speed.** `## Measurements` with one honest line closes the item.
- **The session id is wrong.** A tool that reports no session cannot sign.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Linters: known, unused, drafted | [linters.rs](../../rust/src/linters.rs) | `find`, `unused`, `render` |
| Review of the change, and numbers behind a gain | [fundamentals.rs](../../rust/src/fundamentals.rs) | `review`, `risky`, `gain`, `compared` |
| Finding the gate | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`, `node_command` |
| Review with a digest and a separate signer | [tasks.rs](../../rust/src/tasks.rs) | `dod_review`, `attest_review`, `producer` |
| Review of handed-over files | [delivery.rs](../../rust/src/delivery.rs) | `require` |
| Another session looks at loosened checks | [loosened.rs](../../rust/src/loosened.rs) | `look`, `found` |
| Adversarial report by layer | [interrogate.rs](../../rust/src/interrogate.rs) | `gate_problems_for`, `none_found` |
| Claims that need evidence | [claims.rs](../../rust/src/claims.rs) | `SAYS`, `problems` |
| The method | [coding.md](../../rust/data/playbooks/coding.md) | `Without a comparable baseline, give the observation and the reason, never a gain` |

### What is left

1. False alarms counted in repositories other than this one. Done when each check has a published rate.
2. Findings per review, so that a reviewer who never finds anything is visible.
3. A claim of speed made only in the final message. Today nobody notices it.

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
| The session that wrote a risky diff signs `reviewed` | Refused |
| Another session signs, then one line of the code changes | The review is open again |
| A change under `[risk.high]`, at P5 | `reviewed` is owed. A test or prose there owes nothing |
| "Speed up the order list", no benchmark on record | `measured` is open and says how to run both |
| Two runs of different commands | They cannot be compared |
| "The list endpoint is 3x faster" in the handoff | `measured` is owed |
| A repository with a linter nothing runs | One line in `harness doctor`, a draft on request |

### What was run

On 2026-12-25, on Linux:

- The cases above are tests in `fundamentals` and `linters`; `rust/tests/comments.rs` runs the comment check through the binary.
- **Real changes.** The last 182 merges of this repository were replayed. The comment check spoke once and was wrong ("9 build
  flags"). None of 383 commit titles sounds like a gain, so `measured` asked nothing.
- **Other people's code.** In 3,175 files of Go, Python, Rust and JavaScript not looked at before, the scanner flagged 102
  distinct comments. One reader, an agent, read 100 of them and would keep about 12. That is 88%, below the 90% asked for.
  So the item stays off until a project puts it in.

### What this cannot show

No review by a second session has been compared with one by the author, so the defects it would catch are unknown. A
linter measures what it has rules for. It does not measure whether a reader understands the code.

## Open questions

- Should an adversarial report also need a separate session? Proposed: yes, with the same signer rule as the review.
