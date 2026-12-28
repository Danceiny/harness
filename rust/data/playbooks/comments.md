---
name: comments
title: Comment Sicko
load_when: reviewing a diff that added comments, or a DoD item asks for comments.clean
---
# Comment Sicko

Comments that only restate the code below are debt. Comments that record a non-obvious decision stay.

## Method
1. **Scan the diff**, not the whole tree: `harness comments scan --changed` reads only what this task added.
2. **Read each finding with the code under it**: the scanner compares a whole comment with the whole statement below it, and skips strings, here-documents and Markdown headings. **Keep** a comment that gives a reason, a condition, a link or issue id, or sums up more than the code.
3. **Delete** restatements ("increment the counter", "get the user") and replace them with a clearer name, a type, an assert, or a lint when that is enough.
4. **Do not self-acquit.** `harness comments apply` refuses the session that wrote the comments (exit 4): another agent session or the human runs it. It records every deleted comment's text in the project's comments ledger.
5. **Prove the replacement.** `harness comments replace <file> <line> --check "<command with {path}>" --bad <bad sample> --good <good sample>` runs the replacement check on both samples first and records it only when it fails on the bad one and passes on the good one. `harness comments keep <file> <line> --because "<why>"` records a kept comment with its reason; `harness comments report` lists every outcome.
6. **Measure the scanner.** `harness comments score <samples.json>` prints precision and recall on a labelled sample (`restatement: true|false` per comment).

## Checks
- Would a reader lose information if this comment vanished?
- Can a name, type, test or lint carry the same fact?
- Did a different session apply the deletion?
- Did the replacement check fail on the bad sample and pass on the good one?

## Anti-patterns
- Deleting a "why" comment to satisfy the scanner.
- Leaving `// TODO` with no task id — file a task or delete it.
- The coding agent reviewing its own comments.
- Calling a lint a replacement without the bad and good runs.
