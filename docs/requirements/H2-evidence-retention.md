# H2 · Evidence and artifacts kept for at least three months

[简体中文](H2-evidence-retention.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.5 |
| Tracked by | [#181](https://github.com/Danceiny/harness/issues/181), [#236](https://github.com/Danceiny/harness/issues/236), [#235](https://github.com/Danceiny/harness/issues/235), [#265](https://github.com/Danceiny/harness/issues/265) |
| Read against | `0491cb0`, 2026-12-24 |

**The trail of a recorded run is kept and a later change to it is noticed. Artifacts still depend on somebody
naming them, and nothing leaves the machine.** Since #248 every record has digests in a chain, and an artifact
that was not kept is listed with the reason. Left are a copy off the machine, artifacts declared by the
project, a floor that covers three calendar months, and the subject a run was made on.

## Requirement and scope

Every verification leaves its command, output, exit code, commit and artifacts, for at least three months, so a
dispute can be settled from the record. The [benchmark case](../case-hotel-benefits.md) adds one demand (row 8):
the record also says which environment was tested.

Out of scope: who may sign an acceptance item (A1), whether a final message cites its run (A11), and proof
against somebody who controls the user account.

## Design

### How it works today

- `harness prove` and the checks of the Definition of Done write one directory per run: `meta.json`,
  `output.log` and `artifacts/`. Only `harness prove --artifact` names artifacts; a run of the gate keeps none.
- Each run adds a line to `seals.jsonl`: the SHA-256 of every file, and a seal over those and the line before.
- A changed record is not a pass. `harness evidence show` names the file and exits 2, the gate runs again, and an
  attestation, a final message or a task bundle that rests on it is refused. Older records without a digest show
  as unverified and still count.
- An artifact that is missing, fails to copy or has the name of another one is listed under `artifacts_not_kept`.
  Named artifacts have no size limit. The 64 MB limit is for a session transcript that cannot be hard-linked, and
  its reason goes to the journal.
- The floor is 90 days, and a smaller setting is raised to it. Only `harness gc` deletes.

### Target

| Part | Proposal |
|---|---|
| Declared artifacts | A list of paths in `project.toml`. After a recorded gate or check, files there written since the run began are kept with it |
| Limits | Proposed: 64 MB per file, 256 MB per run. What is over goes to `artifacts_not_kept`, never away in silence |
| Floor | 100 days. Three calendar months last up to 92 days, so 90 falls short |
| Mirror | Off by default, set by the human in `engineer.toml`. A command the human chose receives each finished record; a queue on disk holds what failed |
| Subject | Key-value pairs on a run (environment, device, firmware, interface version), which an item can require (#236) |

A mirror redacts before it sends, so a redacted log no longer matches the digest in the chain. The copy therefore
carries the original chain lines and its own digest of what was sent, and says which files were redacted.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| A hash chain beside the records | A signing key | The key would lie next to the store, readable by the same user |
| The project declares artifact paths | Keep everything a run wrote | Build output would fill the disk and may hold secrets |
| The human's own copy command | A storage client in the binary | Copy tools exist. Harness keeps the queue and the check |
| Mirror failure never blocks | Refuse until mirrored | The local record is the evidence. A lost network must not stop work |

### Failure modes

- **The chain is rebuilt to its end** by somebody who can write the store. Only a seal quoted elsewhere, or the
  mirror, shows it.
- **One damaged line** makes every record before it stop counting, since nothing tells which was rewritten.
  Running the checks again is the way out.
- **The disk is lost.** Today the records go with it.
- **Session transcripts are not sealed.** They link to files the agent tool still writes.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Record, artifacts, retention | [evidence.rs](../../rust/src/evidence.rs) | `Evidence`, `keep_artifact`, `artifacts_not_kept`, `KEEP_COPY_LIMIT`, `expired`, `purge` |
| Refusing a changed record | [evidence.rs](../../rust/src/evidence.rs) | `load_intact` |
| Digest chain | [seal.rs](../../rust/src/seal.rs) | `add`, `forget`, `standing`, `altered` |
| Floor | [config.rs](../../rust/src/config.rs) | `EVIDENCE_FLOOR_DAYS` |
| Attestations and claims that cite a run | [claims.rs](../../rust/src/claims.rs) | `altered`, `problems` |
| Sensitive content before a bundle leaves | [sensitive.rs](../../rust/src/sensitive.rs) | `Finding`, `scan_text`, `scan_value` |
| A bundle record without its raw log | [evidence.rs](../../rust/src/evidence.rs) | `LogOmitted`, `write_in` |
| Standing of a record without its log | [seal.rs](../../rust/src/seal.rs) | `standing`, `omitted` |

### What is left

1. The mirror, the one open acceptance item of #181. Done when an export with a planted secret arrives redacted, a
   failed copy is sent later, and a restored record is checked line by line. The sensitive check of #235
   (`sensitive::scan_text`) is what the mirror reuses.
2. Declared artifacts and the 100-day floor ([#265](https://github.com/Danceiny/harness/issues/265)). Done when the cases below pass, and taking a path off the
   list is asked about like any other weakening of the contract.
3. The tested subject on the record (#236). Done when a pass on hardware A cannot close an item for hardware B.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Silent loss | Declared or named artifacts neither kept nor listed, over all of them | 0 |
| Undetected change | Edited files not named by `harness evidence show`, over all edits in the test set, without a rebuilt chain | 0 |
| Early deletion | Records younger than the floor removed by `harness gc` | 0 |
| Restore | Mirrored records that verify after a restore, over all mirrored records | 100% |

### Cases

| Case | Expected |
|---|---|
| One line is appended to `output.log` after a pass | Exit 2, the file is named, the attestation falls. Holds today |
| `--artifact nope.txt` | The run is recorded, the artifact is listed as not kept with the reason. Holds today |
| The log and its digest are rewritten together | The next line of the chain gives it away. Holds today |
| A record from before digests | Shown as unverified, neither altered nor verified. Holds today |
| A record imported from a bundle exported without logs | Shown as omitted, not verified; `load_intact` refuses it. Holds since #235 |
| The gate writes a report into a declared directory | Kept without `--artifact` |
| A report older than the run lies in that directory | Not taken for this run's artifact |
| The mirror is unreachable | The run still passes; the record waits in the queue |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 7 tests of `seal::tests`, the 24 of `evidence::tests` and
`golden_evidence_v1` passed. With the built binary in a throwaway home, appending a line to a log made
`harness evidence show` print `ALTERED` and exit 2, and `harness dod check --no-run` failed the item that cited the
run; restoring the file made it verified again. A 70 MB artifact was kept and a missing one was listed.

On 2026-12-25, at this branch on macOS: the sensitive check of #235 passed its 5 tests and the bundle tests that use
it; a bundle exported without logs imported as omitted and `load_intact` refused it. The mirror is still not built.

### What this cannot show

No mirror exists, so nothing is known about its cost or its redaction. No store has reached three months under the
chain, and the time digests add for large artifacts has not been measured.

## Open questions

- Should a mirrored record count as evidence when the local one is gone? Proposed: readable, but the item is run
  again.
