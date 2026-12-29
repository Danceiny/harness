# M15 · Comment Sicko: comments that restate code become types or lint

[简体中文](M15-comment-sicko.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#190](https://github.com/Danceiny/harness/issues/190), [#263](https://github.com/Danceiny/harness/issues/263) |
| Read against | `a4904bed` with the change for #14, 2026-12-28 |

**The scanner judges a whole comment against the whole statement below it, skips strings, block scalars and
Markdown headings, names the rule that decided every comment, and is measured on a labelled sample and on
this repository's own code.** On 55 labelled comments it is right about every finding it makes
(precision 100%) and finds 7 of 19 restatements (recall 37%). On the 1,115 source files of this repository
it now makes 1 finding, and that finding is a restatement: before the two rules below it made 3, of which 2
were headings over a block of statements. A finding a reviewer answers with `harness comments keep` is not
reported again, so a false alarm is annotated once instead of worked around. `harness comments apply`
refuses the session that wrote the comments (exit 4); another session or the human runs it, and every
deleted comment's text is recorded. Each finding ends as `deleted`, `kept` with a reason, or `replaced` by a
check proven on a bad and a good sample. Recall is still below the 60% target, and the labelled sample is
small and written by the rule's author.

## Requirement and scope

A comment that says what the next line says is noise, and it goes stale. A comment that says why stays. Where a comment
states a rule the code could state itself, the rule moves into a name, a type, an assertion or a lint, and then the
comment goes.

Out of scope: documentation comments of public interfaces, missing comments, and code that was there before the change.

## Design

### How it works today

- `harness comments scan` reads one file and prints each suspect with its line. With `--changed` it reads the comments the
  task in hand added, in every file. It exits with an error when there is one, so a project can use it in a `[[dod.item]]`.
  None is set by default; `harness bootstrap --linters` has the draft.
- A comment is judged **as a whole**: neighbouring comment lines are one comment (a continuation line joins it whatever
  its indentation, and a blank comment line or a blank line does not split it), and it is compared with the **whole
  statement below** (following lines while a bracket is open or the line above ends in a continuation mark).
  It is suspect when it starts with one of the verbs in `VERBS` and the code below has all its other words. A reason
  anywhere in the comment — `because`, `why`, `since`, `so that`, `unless`, `until`, `must not`, `see #`, a link, a
  number, a unit — keeps every line of it. A lone TODO, FIXME or XXX is suspect too.
- **Every comment is decided by one named rule**, and the rule is reported: `gives a reason, a rule or a link`,
  `a question, not a telling`, `a gerund`, `a noun phrase`, `opens with no verb any statement can be told with`,
  `the statement below does not say "<word>"`, `names no thing of the statement below, only part of one`, or
  `restates the statement below`. `harness comments score <samples.json> --misses` prints, for each labelled
  comment the scanner got wrong, the rule that decided it — so a proposal to widen a rule is a count, not a guess.
- **What a string holds is data the statement carries, not what the statement says.** The words of string literals
  are taken out of the statement before it is compared. `# build flags` over
  `self.key(repo, base_args + ("--build-flag", "NODE_ENV=production"))` matched only inside that string: the call
  builds nothing, and the comment is a heading over the assertions that follow.
- **A comment with no determiner must name a whole thing of the statement, not a piece of one.** Where the comment
  says no `the`, `a`, `this`, `its` or the like, it points at nothing in particular, so it counts as telling the
  statement what to do only when it says every part of one of the statement's names: `counter` in `counter = 1` is
  named whole, but "refusals" is half of `approval_refusal`, so `// export refusals` over
  `let approval_refusal = &report["approval_refusal"];` labels the lines under it. Both shapes were real findings
  on this repository, and both were wrong.
- **A finding a reviewer has answered is not reported again.** `harness comments scan` leaves out the findings
  recorded as `kept` (with a reason) or `replaced` (with a proven check) for that file, keyed on a digest of the
  comment's text, so the answer follows the comment when the lines around it move. The count of answered findings
  is still printed, and `--all` shows them again: hidden, never lost. A check that reports the same false alarm
  every run is a check somebody turns off, and a recorded keep costs a reason and a name, which a magic word in
  the source does not.
- Not read: strings and here-documents, Python/Java/Swift/C# triple quotes, Rust raw strings, Go and JS backticks,
  YAML block scalars (`|`, `>`) and multi-line YAML quotes, Ruby `<<~` here-documents and `=begin` blocks, Lua long
  strings, PHP heredocs, files without comments, documentation comments, tool directives such as `//export`, and what
  stands over a Go declaration. Markdown files (and other files whose comments are not known) are skipped whole.
- `harness comments apply` deletes the suspects of a file, each one whole. It **refuses the session that wrote the
  comments** (exit 4) and needs another agent session or the human; the removed lines are recorded, text and digest, in
  the project's comments ledger (`comments.jsonl` under the engineer home), with who applied them and the task.
- `harness comments keep <file> <line> --because "<why>"` records a kept finding with its reason.
  `harness comments replace <file> <line> --check "<cmd with {path}>" --bad <bad> --good <good>` runs the replacement
  check on the bad and the good sample first and records the finding as replaced only when the check fails on the bad
  sample and passes on the good one. `harness comments report` lists every outcome.
- `harness comments score <samples.json>` prints precision and recall on a labelled sample. The sample is
  `rust/tests/fixtures/comments/labelled.json`: 33 comment blocks from Python 3.12's standard library (`textwrap`, `json`,
  `shutil`) and 22 hand-written cases from this requirement and #263, each labelled `restatement: true|false`.

### Target

1. **Judge better.** Look at the whole statement or block below, not at one line: most wrong findings sum up several lines.
2. **Measure recall**, on a labelled set.
3. **Apply is a review.** The deletion runs in another session or by the human, under the same signer rule as the
   independent review of [M9](M9-readable-code.md). The removed lines are kept in the record.
4. **Say where the fact went.** Each finding ends as `deleted`, `kept` with a reason, or `replaced` by a name, a type, an
   assertion or a lint. A lint that replaces a comment is proven on a bad and a good run before it is trusted.
5. **Optional item.** A project may add `comments.clean` for the changed lines. It is off by default.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Word overlap with the statement below | A model that judges each comment | It is quick, explainable and needs no model call. The reviewer is the model |
| When unsure, keep | When unsure, delete | A lost reason costs more than a line of noise |
| Changed lines only | Clean the whole repository | Old comments are nobody's current work, and the diff would hide the change |
| The reviewer proposes the type or lint | Generate it | Which fact deserves a type is a judgment. The proof is what a program can check |
| Refuse the author's session, exit 4 | Warn only | A warning is skipped; the same rule already guards loosened checks and sign-offs |
| A proof run on samples for a replacing lint | Trust the reviewer's word | A check that reads nothing passes everywhere; the bad sample is the only proof it looks |
| Each comment decided by one named rule, and the rule reported | One verdict, suspect or not | A rule with a name has a boundary a test can state, and a missed restatement says which rule would have to change |
| A string's words are not the statement's words | Compare the line as written | A string is data the statement carries. Two of the three findings on this repository matched only inside one |
| With no determiner, a whole name or nothing | Any shared word | A comment that matches half of `approval_refusal` has named nothing; a heading over a block reads as a telling otherwise |
| A reviewer's keep hides the finding, and `--all` shows it | Report it every run | A check that cries wolf every run is turned off. A keep costs a reason and a name in the ledger; a magic word in the source costs nothing |
| Answer the open question by counting, not by widening | Add the verbs and see | Every one of the 12 missed restatements is stopped by word overlap as well, so more verbs buy no recall and widen the surface for false alarms |

### Failure modes

- **A comment with a reason is deleted.** This is the worst case. Keeping when unsure, judging the whole comment and the
  record of removed lines limit the damage.
- **Authors add a magic word to pass.** "Note: increment the counter" is kept, because `note:` is a reason clause.
  This is why a false alarm is answered in the ledger and not in the source: `harness comments keep` wants a reason
  and records who gave it, where a word added to the comment records nothing.
- **A comment in another language.** The verb list knows English only. Overlap with names works for any language that uses
  the names, and the rest is kept.
- **A lint is added for a single place.** It must fail on the old code and pass on the new. A lint with one possible use is
  a finding for the reviewer.
- **A session id is missing.** A session that reports no id cannot be told from the author and is refused; the human can
  still apply.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Scanner and rules | [comments.rs](../../rust/src/comments.rs) | `scan`, `judgements`, `judge`, `Judgement`, `scan_added`, `inside_text`, `statement_below`, `gives_reason` |
| A string's words, and a statement's whole names | [comments.rs](../../rust/src/comments.rs) | `outside_strings`, `names`, `DETERMINERS`, `spelling` |
| A reviewer's answer hides a finding | [comments.rs](../../rust/src/comments.rs) | `unsettled` |
| Which rule decided a miss | [comments.rs](../../rust/src/comments.rs) | `misses`, `by_gate`, `overlap_misses`, `stopped_by_overlap` |
| Deleting whole lines | [comments.rs](../../rust/src/comments.rs) | `apply_line_deletions` |
| Reviewer gate and record | [comments.rs](../../rust/src/comments.rs) | `reviewer`, `apply_and_record`, `record_deleted`, `keep`, `replace`, `records` |
| Proof for a replacing lint | [comments.rs](../../rust/src/comments.rs) | `prove_check` |
| Precision and recall | [comments.rs](../../rust/src/comments.rs) | `score`, `load_labelled` |
| The commands | [poteto.rs](../../rust/src/commands/poteto.rs) | `cmd_comments_scan`, `cmd_comments_apply`, `cmd_comments_keep`, `cmd_comments_replace`, `cmd_comments_report`, `cmd_comments_score` |
| Labelled sample | [labelled.json](../../rust/tests/fixtures/comments/labelled.json) | 55 comments: 19 restatements, 36 keeps |
| The method | [comments.md](../../rust/data/playbooks/comments.md) | `Do not self-acquit`, `Prove the replacement` |

### What is left

1. Recall above 60% on a larger sample labelled by two readers who did not write the rules. Word overlap cannot
   reach it (see the open question): the comparison itself has to change.
2. An optional `comments.clean` item for a project, still off by default.
3. A reader other than the rules' author on this repository's findings, and on the two that were dropped here.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Precision | Suspects that two readers call a restatement, over all suspects | 90% or more before the item is offered |
| Lost reasons | Deleted comments a reader wants back, over all deleted | 1% or less |
| Recall | Labelled restatements that were flagged, over all labelled restatements | 60% or more |
| Facts moved | Findings that ended as a name, type, assertion or lint, over all findings that carried a fact | Reported |

### Cases

| Case | Expected |
|---|---|
| `// Increment the counter` above `counter += 1;` | Flagged |
| `# Set after 14:00 because the supplier resets at noon` | Kept |
| A two-line comment that starts with "Set the offset" and gives the reason on line 2 | Kept whole |
| A `#` line inside a string that starts with "Update" | Not a comment |
| `# Create a project` in a Markdown file | Skipped |
| The author's session runs the deletion | Refused, exit 4 |
| Another session runs the deletion | Removed, and the deleted text is recorded |
| A replacement lint passes on the bad sample | Refused as a replacement |
| A replacement lint fails on the bad sample and passes on the good one | Recorded as replaced |
| `# build flags` above a call that matches only inside `"--build-flag"` | Skipped: a string is not what the statement says |
| `// export refusals` above `let approval_refusal = 1;` | Skipped: it names half of one name |
| `// export refusals` above `let refusals = 1;` | Flagged: it names the whole of one |
| A finding recorded as kept, scanned again | Not reported; the count is said, and `--all` shows it |

### What was run

On 2026-12-28, on Linux (a four-core container), against `a4904bed` with the change for #14.

- The cases above are tests in `comments`; `rust/tests/comments.rs` runs the check through the binary and
  `rust/tests/poteto_smoke.rs` runs `rust/tests/poteto_smoke.sh` in `make verify`.
- **The labelled sample.** `harness comments score rust/tests/fixtures/comments/labelled.json`:
  precision 1.000 (7 flagged, all restatements), recall 0.368 (7 of 19), tp 7, fp 0, fn 12, tn 36, 55 comments —
  the same numbers as before the two rules added here, which take findings away and never add one.
  The 12 missed restatements are mostly conditions and labels the English verb list does not open with ("If not a
  unicode escape sequence…", "Maximum width for this line", "Nope, this line is full"), plus one comment in Chinese.
- **This repository's own code**, 1,115 files under version control that the scanner reads (every file whose comments
  it knows; the Markdown, JSON and binary files it skips are left out), one file at a time:
  **3 findings before, 1 after, and the 1 is a restatement.** The two that went were
  `# build flags` over a call whose only matching words were inside `"--build-flag"`, and `// export refusals` over
  `let approval_refusal = &report["approval_refusal"];` — both headings over a block of assertions. The one that
  stays is `// Drop the open items.` over the statement that drops them. Precision on this repository's real code
  is 1 of 1, where it was 1 of 3; recall on real code is not measured, because nobody has labelled its comments.
- **Why the verb list is not widened.** `harness comments score rust/tests/fixtures/comments/labelled.json --misses`
  names the rule that kept each missed restatement and then asks word overlap on its own, counting the comment's
  opening word as a verb the list already knows — which is exactly what widening the list would do.
  **12 of the 12 missed restatements are stopped by word overlap as well**: "Maximum width for this line" needs
  `line`, "Nope, this line is full" needs `line`, "Let the base class default method raise the TypeError" needs
  `base`. Eight of the twelve are turned back by the verb rule first, but none of the eight would get through the
  rule behind it. A wider verb list therefore buys no recall on this sample and widens the surface for false alarms.
- **Earlier measurement (unchanged history).** On 2026-12-25, on Linux, 3,175 unseen files gave 102 findings; one reader
  (an agent) would keep about 12, i.e. precision about 88% before the fixes here. That reading is not the labelled sample.

### What this cannot show

The labelled sample is one reader's labels, and the reader wrote the rules: it is not two readers. Thirty-three of the
55 comments come from one library's files; the 22 hand-written cases repeat this document's own cases. Recall has
now been measured once, on that small sample, and is below target. Published libraries are not what an agent writes
on a Tuesday.

## Open questions

- Should the scanner learn more verbs for conditions ("if …", "maximum …") at the cost of precision?
  **Answered: no.** Counted with `harness comments score … --misses`, all 12 missed restatements are stopped by word
  overlap as well, so the verbs are not what holds recall down. Recall is held down by the comparison itself: a
  restatement that shares no word with the statement ("Nope, this line is full" over `else: break`) is out of reach
  of word overlap at any verb list.
- So what would raise recall, and is it worth its false alarms? A comparison that is not word overlap — the names a
  statement defines against what the comment calls them, or a model judging each comment — is the only route left,
  and both cost more than the present rule. Proposed: measure the ceiling first, by labelling how many of a larger
  sample's restatements share any word with the statement below at all. Until then recall stays below target and the
  item stays off by default.
