# M15 · Comment Sicko: comments that restate code become types or lint

[简体中文](M15-comment-sicko.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#190](https://github.com/Danceiny/harness/issues/190), [#263](https://github.com/Danceiny/harness/issues/263) |
| Read against | `0491cb0`, 2026-12-24 |

**The scanner and the delete command exist, and the delete command is not safe to trust yet.** It decides by the first
word of a line, so a comment that explains a decision is removed when it happens to begin with "Set" or "Get". The next
steps are a better judgment on the changed lines only, a separate session that applies it, and a type or a lint where the
comment carried a fact.

## Requirement and scope

A comment that says what the next line says is noise, and it goes stale. A comment that says why stays. Where a comment
states a rule the code could state itself, the rule moves into a name, a type, an assertion or a lint, and then the
comment goes.

Out of scope: documentation comments of public interfaces, missing comments, and code that was there before the change.

## Design

### How it works today

- `harness comments scan` reads one whole file and prints each suspect with its line. It exits with an error when there
  is one, so a project can use it in a `[[dod.item]]`. None is set by default.
- A comment is suspect when it starts with one of 15 verbs, is an empty marker such as TODO, or is a short label such as
  "helper". It is kept when it starts with a word such as "why" or "safety", or contains a phrase such as "do not" or a
  link.
- `harness comments apply` deletes the suspect whole-line comments of a file. Any session can run it, the author too, and
  nothing is recorded.
- The file type is ignored. A heading in a Markdown file and a `#` line inside a string count as comments.
- Each line is judged alone. When a comment spans two lines and the first starts with a listed verb, only the first line
  is deleted and half a sentence stays.
- The playbook says that the author does not apply the deletion, and that a replacing type or lint must be proven. Nothing
  checks either.

### Target

1. **Judge whole comments on changed lines.** Neighbouring comment lines are one comment. Strings, headings and file types
   without comments are skipped.
2. **Compare with the code below.** A comment is suspect when nearly all its words are in the next statement's names. A
   reason, a number, a unit or a condition that the code does not contain keeps it. The verb list alone no longer decides.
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
- **Authors add a magic word to pass.** "Note: increment the counter" would be kept today. Overlap with the code still
  flags it.
- **A comment in another language.** The verb list knows English only. Overlap with names works for any language that uses
  the names, and the rest is kept.
- **A lint is added for a single place.** It must fail on the old code and pass on the new. A lint with one possible use is
  a finding for the reviewer.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Scanner and rules | [comments.rs](../../rust/src/comments.rs) | `scan`, `suspect_reason`, `keep_decision` |
| Deleting whole lines | [comments.rs](../../rust/src/comments.rs) | `apply_line_deletions` |
| The two commands | [poteto.rs](../../rust/src/commands/poteto.rs) | `cmd_comments_scan`, `cmd_comments_apply` |
| Signing by another session, to reuse | [loosened.rs](../../rust/src/loosened.rs) | `look` |
| Proof for a replacing lint | [correct.rs](../../rust/src/correct.rs) | `replay` |
| The method | [comments.md](../../rust/data/playbooks/comments.md) | `Do not self-acquit`, `Prove the replacement` |

### What is left

1. Stop the harmful deletions: whole comments, strings, file types. Done when the cases below pass.
2. Read a diff instead of a file, and judge by overlap. Done when the labelled set meets the target.
3. Bind the deletion to another session and record it.
4. Record what replaced a comment. Done when a lint without a failing and a passing run is refused as a replacement.
5. Offer `comments.clean` as an optional item, after the numbers are known.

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
| `# Set after 14:00 because the supplier resets at noon` | Kept. Today: deleted |
| A two-line comment that starts with "Set the offset" and gives the reason on line 2 | Kept whole. Today: line 1 is deleted |
| A `#` line inside a string that starts with "Update" | Not a comment. Today: deleted |
| `# Create a project` in a Markdown file | Skipped. Today: flagged |
| The author's session runs the deletion | Refused. Today: accepted |

### What was run

On 2026-12-24, at `0491cb0` on Linux, the 3 unit tests of `comments` passed. The built binary was tried on scratch files,
which gave the four "today" results on deletion and flagging above. It was then run over the 95 Rust files under
`rust/src`: 12 suspects. Two are the scanner's own test samples. One reader found none of the other ten to be a
restatement. The command that deletes is covered by one unit test of the function and by a smoke script that
`make verify` does not run.

### What this cannot show

Twelve suspects in one repository, read by one reader, are a warning, not a rate. This code base has long explanatory
comments, and a code base with many restatements may look better. Recall has not been measured at all.

## Open questions

- Should `harness comments apply` be held back until the first step is done? Proposed: yes, print the lines it would
  delete, and write only when asked again.
