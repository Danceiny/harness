---
name: release-second-review
kind: acceptance
scope: shared
version: 1
load_when: when a repository adopts the release-second-review acceptance contract
---
# Release second review — acceptance contract

A repository adopting this contract accepts that:

- a release note in `releases/<release>.md` is published only after a second seat other than its
  author has approved it in `reviews/<release>.md`;
- the approval record carries front matter `release`, `reviewer` and `decision: approved`, and the
  reviewer is a seat other than the author of the note;
- the check `sh scripts/review-check.sh [<release> ...]` fails on a release note without that
  approval and passes when every release note has one;
- a site binds the check as a Definition-of-Done item (`release-second-review`,
  `when = ["releases/**", "reviews/**"]`) and runs it before the note is copied to the published
  directory.

The contract is generic: the check, the rule and the regression cases name no organization, seat,
product, customer or repository. The conditions under which it applies, its maintainer and its
revocation method travel in the pack manifest.

## Acceptance checklist for a receiving repository

1. Copy `checks/review-check.sh` to `scripts/review-check.sh`.
2. Add the `release-second-review` Definition-of-Done item and the publish gate to
   `.harness/project.toml` and the publish script.
3. Replay `regression/cases.json`; every case must end with its expected exit code.
4. Record the installed pack version; to withdraw it, follow the manifest's revocation method.
