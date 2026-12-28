# M15 · Comment Sicko: comments that restate code become types or lint

[简体中文](M15-comment-sicko.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#190](https://github.com/Danceiny/harness/issues/190), [#263](https://github.com/Danceiny/harness/issues/263) |
| Read against | `528a38f5` with the change for #263, 2026-12-28 |

**The scanner judges a whole comment against the whole statement below it, skips strings, block scalars and
Markdown headings, and is measured on a labelled sample.** On 55 labelled comments it is right about every
finding it makes (precision 100%) and finds 7 of 19 restatements (recall 37%). `harness comments apply`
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

### Failure modes

- **A comment with a reason is deleted.** This is the worst case. Keeping when unsure, judging the whole comment and the
  record of removed lines limit the damage.
- **Authors add a magic word to pass.** "Note: increment the counter" is kept, because `note:` is a reason clause.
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
| Scanner and rules | [comments.rs](../../rust/src/comments.rs) | `scan`, `scan_added`, `inside_text`, `suspect_reason`, `statement_below`, `gives_reason` |
| Deleting whole lines | [comments.rs](../../rust/src/comments.rs) | `apply_line_deletions` |
| Reviewer gate and record | [comments.rs](../../rust/src/comments.rs) | `reviewer`, `apply_and_record`, `record_deleted`, `keep`, `replace`, `records` |
| Proof for a replacing lint | [comments.rs](../../rust/src/comments.rs) | `prove_check` |
| Precision and recall | [comments.rs](../../rust/src/comments.rs) | `score`, `load_labelled` |
| The commands | [poteto.rs](../../rust/src/commands/poteto.rs) | `cmd_comments_scan`, `cmd_comments_apply`, `cmd_comments_keep`, `cmd_comments_replace`, `cmd_comments_report`, `cmd_comments_score` |
| Labelled sample | [labelled.json](../../rust/tests/fixtures/comments/labelled.json) | 55 comments: 19 restatements, 36 keeps |
| The method | [comments.md](../../rust/data/playbooks/comments.md) | `Do not self-acquit`, `Prove the replacement` |

### What is left

1. Recall above 60% on a larger sample labelled by two readers who did not write the rules.
2. An optional `comments.clean` item for a project, still off by default.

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

### What was run

On 2026-12-28, on macOS (darwin 27.4), against `528a38f5` with the change for #263.

- The cases above are tests in `comments`; `rust/tests/comments.rs` runs the check through the binary and
  `rust/tests/poteto_smoke.rs` runs `rust/tests/poteto_smoke.sh` in `make verify`.
- **The labelled sample.** `harness comments score rust/tests/fixtures/comments/labelled.json`:
  precision 1.000 (7 flagged, all restatements), recall 0.368 (7 of 19), tp 7, fp 0, fn 12, tn 36, 55 comments.
  The 12 missed restatements are mostly conditions and labels the English verb list does not open with ("If not a
  unicode escape sequence…", "Maximum width for this line", "Nope, this line is full"), plus one comment in Chinese.
- **Earlier measurement (unchanged history).** On 2026-12-25, on Linux, 3,175 unseen files gave 102 findings; one reader
  (an agent) would keep about 12, i.e. precision about 88% before the fixes here. That reading is not the labelled sample.

### What this cannot show

The labelled sample is one reader's labels, and the reader wrote the rules: it is not two readers. Thirty-three of the
55 comments come from one library's files; the 22 hand-written cases repeat this document's own cases. Recall has
now been measured once, on that small sample, and is below target. Published libraries are not what an agent writes
on a Tuesday.

## Open questions

- Should the scanner learn more verbs for conditions ("if …", "maximum …") at the cost of precision? Proposed: yes, after
  a second reader labels a larger sample.
