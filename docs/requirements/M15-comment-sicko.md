# M15 · Comment Sicko: comments that restate code become types or lint

[简体中文](M15-comment-sicko.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#190](https://github.com/Danceiny/harness/issues/190), [#263](https://github.com/Danceiny/harness/issues/263) |
| Read against | `00f1765` with the change for #190, 2026-12-25 |

**The scanner reads whole comments against the code below them, and can look at one task's changes only. About one in
eight of its findings is still wrong.** The author can still run the deletion, and nothing records it. The next steps are
a separate session that applies it, and a type or a lint where the comment carried a fact.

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
- Neighbouring comment lines are one comment. It is suspect when it starts with one of 41 plain verbs and the line below has
  all its other words. A reason, a number or a condition the code does not have keeps it. So does a word in another
  language. A lone TODO, FIXME or XXX is suspect too.
- Not read: strings, here-documents, files without comments, documentation comments, tool directives such as `//export`,
  and what stands over a Go declaration.
- `harness comments apply` deletes the suspects of a file, each one whole. Any session can run it, the author too, and
  nothing is recorded.
- The playbook says that the author does not apply the deletion, and that a replacing type or lint must be proven. Nothing
  checks either.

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
| Word overlap with the next statement | A model that judges each comment | It is quick, explainable and needs no model call. The reviewer is the model |
| When unsure, keep | When unsure, delete | A lost reason costs more than a line of noise |
| Changed lines only | Clean the whole repository | Old comments are nobody's current work, and the diff would hide the change |
| The reviewer proposes the type or lint | Generate it | Which fact deserves a type is a judgment. The proof is what a program can check |

### Failure modes

- **A comment with a reason is deleted.** This is the worst case. Keeping when unsure and the record of removed lines limit
  the damage.
- **Authors add a magic word to pass.** "Note: increment the counter" is kept today, because the code has no "note".
- **A comment in another language.** The verb list knows English only. Overlap with names works for any language that uses
  the names, and the rest is kept.
- **A lint is added for a single place.** It must fail on the old code and pass on the new. A lint with one possible use is
  a finding for the reviewer.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Scanner and rules | [comments.rs](../../rust/src/comments.rs) | `scan`, `scan_added`, `inside_text`, `suspect_reason` |
| Deleting whole lines | [comments.rs](../../rust/src/comments.rs) | `apply_line_deletions` |
| The two commands | [poteto.rs](../../rust/src/commands/poteto.rs) | `cmd_comments_scan`, `cmd_comments_apply` |
| Signing by another session, to reuse | [loosened.rs](../../rust/src/loosened.rs) | `look` |
| Proof for a replacing lint | [correct.rs](../../rust/src/correct.rs) | `replay` |
| The method | [comments.md](../../rust/data/playbooks/comments.md) | `Do not self-acquit`, `Prove the replacement` |

### What is left

1. Read the block below a comment, not one line. Done when a labelled set meets the target.
2. Bind the deletion to another session and record it.
3. Record what replaced a comment. Done when a lint without a failing and a passing run is refused as a replacement.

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
| The author's session runs the deletion | Refused. Today: accepted |

### What was run

On 2026-12-25, on Linux. The first five cases are tests in `comments`.

The scanner was tuned on files from the Python and Go libraries and Rust crates installed on one machine. Reading its findings
showed section headings, Go documentation and `//export` lines, whose deletion breaks a build; they are left alone now. Then
3,175 files it had not seen gave 102 distinct findings. Of 100 that one reader, an agent, went through, about 12 told
something the next line does not. In the last 182 merges of this repository it flagged one comment, wrongly.

### What this cannot show

One reader is not two, and the reader wrote the rules. Published libraries are not what an agent writes on a Tuesday.
Recall has not been measured at all.

## Open questions

- Should `harness comments apply` be held back until the first step is done? Proposed: yes, print the lines it would
  delete, and write only when asked again.
