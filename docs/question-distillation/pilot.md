# Local question memory and the organization pilot

[简体中文](pilot.zh-CN.md) · [Design overview](README.md) · [Acceptance scenarios](rollout.md)

**Local question memory is on by default.** Once an agent is integrated and the project initialized, its next prompt can start a local history. Upgrades use the same default. No organization, data migration, team upload, model account or separate service is required. Existing pauses and restrictions still apply.

## Check what is running

Ask a question such as “What evidence covers the first attempt?” in the integrated tool. Run `harness distill --status` in that checkout. In local mode, look for `enabled`, a changing `questions` count and a drained `pending` count. No original is printed. The optional `harness distill --tick` retries a stalled batch. Check the active client policy and the host hook if nothing arrives.

- The engineer's `harness distill --off` pauses new capture and advice across checkouts and survives reinstall. Resume with `harness distill --on` in your own terminal. `HARNESS_DISTILL=off` suspends a process. Disabling inbox text with a negative `inbox.max_chars` also stops capture.
- New prompts, final replies and structured answers are separated by actor. Choices and assistant questions never count as original user questions. Bodies over 1 MiB become gaps. `unstable_ids` means the host provided no dependable message identity. Repeated words alone cannot prove a retry.
- The host seals a local pending file. A short-lived worker checks delivery, reads the receipt back and only then removes the pending copy. Concurrent launches coalesce. A tick processes up to 256 files. Watch `held`, `pending`, `capture_gap`, `gaps` and `conflict`. Retry after fixing storage errors. In organization mode, `pending_other_profiles` counts files this policy must never send.
- The local memory counts question spans and recurring topics over the most recent 256 sources, up to 16 MiB of sealed files. A time-ordered replay holds later decisions aside. Only a repeated topic supported by separate earlier groups and the holdout can surface a fixed suggestion at the start of a later session. It expires after 30 days of inactivity. No generated command, original text or identifier goes into that suggestion. This measures recurrence, not correctness or superiority over the team.
- Extraction and replay run in Rust, without a model call. A tip contributes a short piece of context to the normal host conversation. `harness session distill` is a separate historical, model-assisted operation.

### Files and retention

Within the engineer home, `distillation/local/<checkout digest>/` keeps encrypted pending events, records by source root and a replaceable insight summary. The project identity and canonical checkout path select the directory. The private key lives separately in `distillation/keys/`. Protect and back up both together. An account that can read the key can also read its records. A missing key for existing data stops processing instead of generating a replacement.

By default the local archive retains originals until withdrawal. A human can run `harness distill --keep-days 90` to expire local sources 90 days after their last stored revision. **This can erase existing sources immediately.** Cleanup runs on ticks. Zero disables age-based removal. Withdrawal leaves a denial marker to block redelivery. A pause does not erase data. The separate ordinary inbox and the agent's own transcripts have their own retention rules.

Use `harness distill` with one JSON object on standard input. `{"op":"decisions"}` lists IDs. In your own terminal, request `{"op":"snapshot","decision":"ID","cutoff":SECONDS}` with an integer Unix timestamp and use `{"op":"withdraw","root":"ROOT"}` for a source from that snapshot. A local question can create pending memory. Knowledge and organization skills require independent evidence.

## Organization pilot

A private `distillation/client.json` takes precedence over the personal mode, including when the file is unreadable, empty or expired. Profiles never import the personal archive. Scope, capture permissions, current roles and independent reviews still govern delivery and release. The operator provides private storage outside the checkout.

If the only receipt covers retry B, can the assistant spot that request A is still unverified? This pilot works for decisions with an expected set and a verified subset. It preserves verbatim questions and keeps unverified hypotheses in task memory. The only skill it can publish suggests checking the evidence, proceeding or asking a follow-up. It cannot run commands, block delivery or change permissions.

Tests require no live conversations. The pilot runs isolated processes under one trusted operating system account. Operator-controlled files assign roles. Anyone with direct access to those files can also access the originals. A multi-tenant deployment needs a separate service account and independent verification of identity, transport, protection at rest and retention procedures.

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
| Same client file | `capture` individually permits `prompt`, `answer`, `question`, `selection` and `free_text`. An empty list disables host capture. `auto_tick` and `auto_publish` default to true when omitted. Explicit false is respected. Automatic release requires a separate authorized publisher and an independent pass. |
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

Claude Code receives structured answers by default. Refresh consolidates the [former add-on](claude-structured.json) in the same settings file. Check for duplicates installed manually in other settings layers. A combined answer alone cannot establish authorship of free text.

- Pass a user event key in the optional `through` field of `snapshot`. Only currently authorized material visible at that event is returned. Within a second, ordering uses a sequence from the same source or local observation times. Ambiguous peers stay out of earlier evidence. An inaccessible, withdrawn or future anchor yields null.
- `knowledge` requires `memory`, `read_evidence` and access to the relevant origins. Supply a `decision` to get the current fact version, digests of observed and missing item IDs, scope and expiry. To match an ID, use the first 40 lowercase hex digits of the SHA-256 digest of its UTF-8 bytes. Short IDs may be guessable. The digests still require evidence access. A question alone, conflicting receipts or expired evidence yield null.
- For a second iteration, supply an independently verified counterexample in another decision in the same scope. Set `gap_irrelevant` in `coverage` when the missing item cannot change the decision. This proposes a rule that proceeds under that condition. Evaluation cases, shadow seals and recall also take this feature as known at decision time. It defaults to false. A fresh replay must contain independent controls for complete evidence, a material gap and an irrelevant gap. The parent keeps serving if any control is absent. A major miss triggers recovery. An expired predecessor stays disabled.
