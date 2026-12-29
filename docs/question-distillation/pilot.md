# Single-host pilot for learning from questions

[简体中文](pilot.zh-CN.md) · [Design overview](README.md) · [Acceptance scenarios](rollout.md)

If the only receipt covers retry B, can the assistant spot that request A is still unverified? This pilot works for decisions with an expected set and a verified subset. It preserves verbatim questions and keeps unverified hypotheses in task memory. The only skill it can publish suggests checking the evidence, proceeding or asking a follow-up. It cannot run commands, block delivery or change permissions.

**Disabled by default.** Tests require no live conversations. The pilot runs isolated processes under one trusted operating system account. Operator-controlled files assign roles. Anyone with direct access to those files can also access the originals. A multi-tenant deployment needs a separate service account and independent verification of identity, transport, protection at rest and retention procedures.

## Reproduce the example

Run these commands from the repository root. The tests create temporary projects, synthetic originals, a private queue and an organization archive, then invoke the real binary.

```sh
cd rust
export HARNESS_HOME="$(mktemp -d)"
cargo test --locked -p harness --lib distillation::
cargo test --locked -p harness --test distillation
```

The [end-to-end tests](../../rust/tests/distillation.rs) cover long messages, offline delivery, lost acknowledgments, repeated questions, retries, conflicting content, restricted access, restoring an old snapshot, publication, withdrawal and independent reverification. The [archive](../../rust/src/distillation/archive.rs), [memory and skills](../../rust/src/distillation/learning/tests.rs) and [evaluation](../../rust/src/distillation/evaluation.rs) tests exercise additional counterexamples. Synthetic cases test the mechanisms. Host delivery rates, human-labeled quality, latency budgets and performance against the team require separate evidence.

## Authorization and storage

The pilot operator provisions two private directories outside the project with mode 0700 and files with mode 0600. Keep them out of repositories, sync folders, model context and test reports. Configuration and events use UTF-8 JSON. Timestamps are UTC Unix seconds. Both grants use the actual clock.

| File | Contents |
| --- | --- |
| `distillation/client.json` in the engineer's home | `org`, `project`, `checkout`, `host`, `principal`, `device`, `revision`, `expires_at` and `vault`. The project ID and checkout must match. Use canonical absolute paths for the checkout and vault. |
| Same client file | `capture` individually permits `prompt`, `answer`, `question`, `selection` and `free_text`. An empty list disables host capture. Set `auto_tick` to wake a delivery worker on enqueue. It defaults to off. |
| `access.json` in the vault | Matching `org`, `project`, `revision` and an organization `expires_at`. Each key in `grants` is the lowercase hexadecimal SHA-256 digest of the exact approved client file. Values contain `roles` and optional `roots` for access to originals. Omission covers the project. An empty array denies all sources. |
| Same organization file | `calibration` fixes `min_groups`, `min_gain` and `repeats`. Adoption requires calibration. Serialize configuration changes and withdrawals with vault writes. |
| `withdrawn.json` in the vault | The operator initializes this once with `[]`. Preserve it independently of `state.json` during recovery. A missing or invalid denial ledger prevents reads and writes. |

Use a separate vault for each organization, project and policy revision. The digest binds the profile approved by the operator. File permissions protect it. A new grant cannot upload old queued records under a new identity. The operator must handle pending copies under retention rules when a grant expires or is disabled. The worker checks sources and versions under a write lock and rechecks authorization before returning. Each change rewrites the entire vault state, limiting this pilot to small deployments.

## Runtime and roles

Host adapters read authorized content before inbox truncation and deduplication. A prompt interleaved with system reminders yields separate original fragments. Selected options and explicitly attributable free text are handled separately. A combined answer of uncertain authorship creates a gap. Deliveries without stable IDs get local identifiers and cannot support exact frequency counts.

`harness distill --tick` retries the local queue. The worker processes only the current grant and retains pending copies while offline. It stores the approved originals, receipts and derived state together. It reads back the key and content digest before removing each pending original. Conflicts leave a diagnostic without message text. `harness distill` accepts one request on standard input with an `op` field. A request cannot select the caller, role or organization. A reviewer can list visible decision IDs with the `decisions` operation. A separately provisioned publisher with `auto_publish` enabled in the approved client file can run `harness distill --tick` to apply eligible verdicts under the same checks.

| Operation | Roles and limits |
| --- | --- |
| Background delivery, `ingest`, `receipt` | Require `upload`, `import` and `receipt` respectively. Import is for trusted adapters. Supply an `event` or look up a receipt by `key`. |
| `snapshot` | `review` reads permitted originals at a given `decision` and `cutoff`. Evidence text also requires `read_evidence`. |
| `explore`, `evidence` | `group` assigns a decision and scope to exploration. Unassigned records stay isolated. `attest` admits structured coverage supported by independent evidence. |
| `memory`, `candidate` | Require `memory` and `propose` respectively. Supply a `decision`. Knowledge stays within the scope of the evidence. Disagreements yield an unknown or conflicting result. |
| `shadow`, `evaluate` | `shadow` seals inputs and a judgment without exposing the answer to the live task. `verify` submits paired cases and verifiable review records and receives aggregate findings and a verdict digest. |
| `publish`, `rollback` | `publish` checks the decision, candidate version and verdict digest. Proposer, verifier and publisher must be distinct. Restoration checks that the earlier version remains valid. |
| `recall`, `feedback` | `use` retrieves advice and its version for a scope and evidence state. Unavailable advice yields null. `feedback` records adoption, checks, corrections and outcome references. A major miss triggers rollback. |
| `withdraw` | `withdraw` blocks a `root` before removing its originals and invalidated support. Old jobs cannot restore originals. New advice requires independent evidence and a fresh evaluation. |

## Assessing an improvement

Assign an authorized decision to exploration and add a verifiable coverage observation. Send the examples as two separate requests. A verifier should trace real `root` IDs to independent sources. Renaming a paraphrase cannot make it independent.

```json
{"op":"explore","decision":"order","scope":"payment"}
```

```json
{"op":"evidence","decision":"order","root":"query","id":"observation-1","coverage":{"expected":["A","B"],"observed":["B"],"valid_until":4102444800}}
```

Read the version with `candidate`. A verifier submits that version, the decision and a frozen `round` with `evaluate`. [Evaluation inputs](../../rust/src/distillation/evaluation.rs) are grouped by source and incident. The baseline and candidate see identical features. Repeated runs test the consistency of the deterministic rules. Shadow judgments must be sealed first. The verifier supplies blind expert assessments. After a pass, the publisher submits `decision`, `version` and `digest` with `publish`. A consumer can now request advice for another decision.

```json
{"op":"recall","scope":"payment","complete":false,"can_check":true}
```

The assistant should recommend checking the missing records. With complete evidence it should proceed. It should ask only if it cannot verify a material gap itself. Question detection uses inspectable language cues. Open-domain semantic learning, automated extractor changes, live shadow sampling and organizing expert comparisons remain on the [roadmap](rollout.md).

## Check individual questions and a second improvement

Run these commands at the repository root with the debug binary built. The first invocation of the [test driver](../../tests/distillation-live.py) checks exact byte ranges against synthetic labels. It reports counts and 95% Wilson intervals by language, length, punctuation and channel. These regression fixtures cannot establish team performance. The second invocation requires Claude Code and sandbox-exec on macOS. It starts the actual client in a temporary home with scripted responses over loopback. It checks two turns for wording, order, authorship and both historical snapshots.

```sh
python3 tests/distillation-live.py --quality
python3 tests/distillation-live.py
```

An authorized Claude Code pilot can add the [supplemental hook](claude-structured.json) to the project hook settings for structured answers. Preserve other entries and avoid duplicate subscriptions. The default installation leaves this channel off. The same hook also invokes standard inbox handling. A combined answer alone cannot establish authorship of free text.

- Pass a user event key in the optional `through` field of `snapshot`. Only currently authorized material visible at that event is returned. Within a second, ordering uses a sequence from the same source or local observation times. Ambiguous peers stay out of earlier evidence. An inaccessible, withdrawn or future anchor yields null.
- `knowledge` requires `memory`, `read_evidence` and access to the relevant origins. Supply a `decision` to get the current fact version, digests of observed and missing item IDs, scope and expiry. To match an ID, use the first 40 lowercase hex digits of the SHA-256 digest of its UTF-8 bytes. Short IDs may be guessable. The digests still require evidence access. A question alone, conflicting receipts or expired evidence yield null.
- For a second iteration, supply an independently verified counterexample in another decision in the same scope. Set `gap_irrelevant` in `coverage` when the missing item cannot change the decision. This proposes a rule that proceeds under that condition. Evaluation cases, shadow seals and recall also take this feature as known at decision time. It defaults to false. A fresh replay must contain independent controls for complete evidence, a material gap and an irrelevant gap. The parent keeps serving if any control is absent. A major miss triggers recovery. An expired predecessor stays disabled.
