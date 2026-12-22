---
name: release-review
kind: domain
scope: custom
extends: [review-gate]
load_when: when a release note is drafted, published, or the publish scripts are changed
---
# Release review

A release note in `releases/<release>.md` is published only after a second seat other than its
author has approved it.

- The approval is the file `reviews/<release>.md`: front matter `release`, `reviewer` and
  `decision: approved`, committed by the reviewer.
- The check is `sh scripts/review-check.sh` (shipped in this pack as `checks/review-check.sh`): it
  fails on a release note without a second-seat approval and passes when every release note has one.
- A site binds the check in `.harness/project.toml` as the Definition-of-Done item
  `release-second-review` (`when = ["releases/**", "reviews/**"]`) and in `scripts/publish.sh`
  before the note is copied to `dist/published/`.
- Rule owner: the publisher who corrected the miss (Helioscope Press). Scope: every Field Notes
  release note, reviewed in the same repository.
- Version: 1 (`release-second-review` v1); supersedes pack rev `2026.12.20`.
- Revoke: remove the `release-second-review` Definition-of-Done item and the publish gate, delete
  `scripts/review-check.sh`, and let the owner approve the contract loosening (`approve R-…` in
  chat, or `harness init --accept` in a terminal); the old publish behaviour returns.
