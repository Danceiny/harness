# RSI candidate cand_rsi005_r3_brief_budget_fold_b: raise the default session brief budget from 1500 to 2000; confirm the fix on the rotated fold after the overfit rejecti…

> Draft produced by `harness rsi pr` for human review. harness does not push, merge or adopt.

## Binding

- Host: rsi-005-experiment
- Round: default (sha256 `1670b92eaaa5e0317587ec68d310d130a9593bc28c1876c38209af50fb0e6b48`)
- Base: `cb505175c0f8cdbafaeee90572414bfe340c5d3c` (`main`, tip at check `cb505175c0f8cdbafaeee90572414bfe340c5d3c`)
- Candidate: `3c709f0c060ca8d0a53078db81f4b2ad1b6132ca`
- Diff sha256: `d51042d4ec788d1a9f38b556058caa241e70777eff9bb8fad32dc3a50acfa0e7`
- Worktree: `<scratch>/work/trees/rsi-005-r3`

## Hypothesis

raise the default session brief budget from 1500 to 2000; confirm the fix on the rotated fold after the overfit rejection

## Evidence

- bad_evidence: external:rsi-005/bad
- good_evidence: external:rsi-005/good

## Allowed scope

- `rust/src/brief.rs`
- `rust/src/config.rs`
- `docs/configuration.md`

## Changed files

- `docs/configuration.md`
- `rust/src/brief.rs`
- `rust/src/config.rs`

```text
docs/configuration.md | 2 +-
 rust/src/brief.rs     | 2 +-
 rust/src/config.rs    | 2 +-
 3 files changed, 3 insertions(+), 3 deletions(-)
```

Commits under review:

```text
3c709f0 candidate (cand_rsi005_r3_brief_budget_fold_b): raise the default session brief budget from 1500 to 2000; confirm the fix on the rotated fold after the overfit rejection
```

## Rollback

git revert --no-edit <candidate_sha>

The rollback instruction is declared by the candidate. Demonstrate it in a detached scratch
worktree (never on the base branch) with:

```sh
harness rsi rollback <scratch>/work/candidates/rsi-005-r3
```

## Reproduce

```sh
harness rsi check <scratch>/work/candidates/rsi-005-r3
harness rsi adopt <scratch>/work/candidates/rsi-005-r3 --baseline before.json
```

## Adopt gate

- [ ] A human reviewed the diff, evidence and rollback demonstration.
- [ ] The candidate did not change the round's grader, permissions or budget.
- [ ] A human merges the candidate branch; harness never writes the base branch or auto-merges.
