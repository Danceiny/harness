---
name: review-gate
kind: domain
scope: shared
load_when: when requesting, performing, or recording a review of a change
---
# Review Gate

- Every change to shipped code or text is reviewed by a seat other than its author before it is merged.
- The reviewer records the reviewed revision, the verification result, and the decision.
- A reviewer may block a change for missing evidence, out-of-scope writes, or a direct push to the protected branch.
- Approval to merge is an owner decision and is requested separately from the review.
- No seat merges, tags, releases, force-pushes, or deletes a branch on its own authority.
