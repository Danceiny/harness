---
name: rsi-round
kind: binding
load_when: a round descriptor or candidate manifest for an RSI experiment is written or reviewed
---
# RSI rounds (Danceiny/harness)

Bound nouns for the shared review-gate and data-boundaries domains.

| Noun | Where it lives | Rule |
|---|---|---|
| Round descriptor (`harness.rsi.round/v1`) | `examples/rsi-round.json`; the round directory | Names the grader, permission and budget paths a candidate may not change |
| Candidate manifest (`harness.rsi.candidate/v1`) | the candidate directory | Binds `base_sha`, `candidate_sha`, `diff_sha256`, `allowed_paths`, rollback and the round |
| Candidate worktree | an independent git worktree at the base commit | The candidate never writes the base branch |
| `harness rsi check` / `harness rsi adopt` | CLI | Refuse missing evidence, out-of-scope files, drift and any `auto_adopt`/`auto_merge` |
| `harness rsi pr` | CLI | Writes a reviewable PR draft; never pushes or merges |
| `harness rsi rollback` | CLI | Demonstrates the rollback in a detached scratch worktree |
| Experiment report | `experiments/<round>/README.md` | Question, command, inputs, captured output, revision, cost, next hypothesis |

## Rules

- An experiment directory is added in its own PR; it does not change product code.
- Every claim in the report names the command or evidence id that produced it.
