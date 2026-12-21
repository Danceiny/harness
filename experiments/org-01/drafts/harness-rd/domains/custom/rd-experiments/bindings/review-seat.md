---
name: review-seat
kind: binding
load_when: a change is ready for the second-seat review, or a reviewer records a decision
---
# Review seat (Danceiny/harness)

Bound nouns for the shared review-gate domain.

| Noun | Meaning for this repository |
|---|---|
| Author seat | the `default` seat (reused as `maintainer`), which writes changes on a feature branch |
| Review seat | the new `reviewer` seat: a seat other than the author |
| Reviewed revision | the commit SHA the reviewer checked |
| Decision | approve or block, recorded with the verification result |
| Escalation | the repository owner, for merges to main, tags, releases, force-push, branch deletion, real `~/.harness` edits |

## Rules

- A reviewer may block for missing evidence, out-of-scope writes, or a direct push to main.
- The reviewer reruns the verification gate on the exact reviewed revision.
- The reviewer is not the author of the change.
