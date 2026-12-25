---
name: comments
title: Comment Sicko
load_when: reviewing a diff that added comments, or a DoD item asks for comments.clean
---
# Comment Sicko

Comments that only restate the next line are debt. Comments that record a non-obvious decision stay.

## Method
1. **Scan the diff**, not the whole tree: `harness comments scan --changed` reads only what this task added.
2. **Read each finding with the code under it**: about one in eight is wrong. **Keep** a comment that gives a reason, a condition, a link or issue id, or sums up more than the next line.
3. **Delete** restatements ("increment the counter", "get the user") and replace them with a clearer name, a type, an assert, or a lint when that is enough.
4. **Do not self-acquit.** The author of the comment does not run the apply step; a reviewer tier or the human does.
5. **Prove the replacement.** If you add a type or lint, show the check that would have caught the old comment's absence of meaning.

## Checks
- Would a reader lose information if this comment vanished?
- Can a name, type, test or lint carry the same fact?
- Did a different session apply the deletion?

## Anti-patterns
- Deleting a "why" comment to satisfy the scanner.
- Leaving `// TODO` with no task id — file a task or delete it.
- The coding agent reviewing its own comments.
