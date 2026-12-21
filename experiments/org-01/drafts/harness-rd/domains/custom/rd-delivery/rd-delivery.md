---
name: rd-delivery
kind: domain
scope: custom
extends: [review-gate, release-safety]
load_when: when changing rust/, docs/, examples/, CHANGELOG.md, or preparing a merge to main in Danceiny/harness
---
# harness R&D Delivery

This is the harness R&D binding of the shared review and release gates to the Danceiny/harness repository.

- The binary lives under `rust/`; the golden corpus and tests move with it, and `make verify` is the only gate that counts.
- Seats write only under `rust/`, `docs/`, `experiments/`, `examples/`, and `CHANGELOG.md`, and push only to a feature branch, never to main directly.
- A change to main needs `make verify` green on the reviewed revision, a second-seat review from a seat other than the author, and the repository owner's approval for the merge.
- Rust 1.85 is the minimum supported toolchain and the runtime depends only on git and ps; see `bindings/license.md` for the toolchain and dependency rules.
- Every shipped text keeps the MIT license header rules; see `bindings/license.md`.
- Organization-specific knowledge stays in this org pack, never in the universal kernel repository.
- See `bindings/repo-paths.md` for the path table, `bindings/approvers.md` for who approves what, and `bindings/verify-command.md` for the gate command.
