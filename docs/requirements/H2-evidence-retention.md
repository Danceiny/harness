# H2 · Evidence and artifacts kept for at least three months

[简体中文](H2-evidence-retention.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.5 |
| Tracked by | [#181](https://github.com/Danceiny/harness/issues/181), [#236](https://github.com/Danceiny/harness/issues/236), [#235](https://github.com/Danceiny/harness/issues/235), [#265](https://github.com/Danceiny/harness/issues/265) |
| Read against | `528a38f`, 2026-12-28 |

**The trail of a recorded run is kept and a later change to it is noticed; it can also be copied off the machine,
redacted.** Since #248 every record has digests in a chain, and an artifact that was not kept is listed with the
reason. An unreadable `meta.json` or a missing sealed directory is altered, not unknown. Named and declared artifacts have a
64 MB file and 256 MB run limit, recorded in `artifacts_not_kept`. A project can declare artifact paths in
`[evidence] artifacts`: after a gate or check run, files there written during the run are kept with it, without
`--artifact`. `[mirror] target` copies each finished record redacted, queues a failed send, and verifies a
restored local copy against its manifest. A run can name what it was made on, and a task or project item can
require it. The retention floor is 100 days, and a value written below it — 90 included — is raised to 100
in place with a note.

## Requirement and scope

Every verification leaves its command, output, exit code, commit and artifacts, for at least three months, so a
dispute can be settled from the record. The [benchmark case](../case-hotel-benefits.md) adds one demand (row 8):
the record also says which environment was tested.

Out of scope: who may sign an acceptance item (A1), whether a final message cites its run (A11), and proof
against somebody who controls the user account.

## Design

### How it works today

- `harness prove` and the checks of the Definition of Done write one directory per run: `meta.json`,
  `output.log` and `artifacts/`. `harness prove --artifact` names artifacts, and `[evidence] artifacts` in
  `project.toml` declares paths whose files a gate or check run keeps without being named (#265).
- Each run adds a line to `seals.jsonl`: the SHA-256 of every file, and a seal over those and the line before.
- A changed record is not a pass. `harness evidence show` names the file and exits 2, the gate runs again, and an
  attestation, a final message or a task bundle that rests on it is refused. Older records without a digest show
  as unverified and still count.
- An artifact that is missing, fails to copy, has the name of another one or is over the limit is listed under
  `artifacts_not_kept`: 64 MB per file or tree, 256 MB for one run. A session transcript that cannot be hard-linked
  above 64 MB has its reason in the journal.
- Declared artifacts: `[evidence] artifacts` lists globs from the repository's root (`**` spans directories, `*`
  stays inside one, `!` in front leaves files out again). After a recorded gate or check run, every file
  matching one that was written during the run — its modification time is at or after the run began — is copied
  into the record's `artifacts/`; a file already there before the run is not this run's artifact and is not
  listed. A declared file over 64 MB, or declared files of one run over 256 MB in total, are listed in
  `artifacts_not_kept` with the reason. Adding a path only keeps more and takes effect at once; taking a path off
  the list is a weakening of the accepted contract: the human is asked, and the accepted paths stay in force
  until the human agrees.
- A record whose `meta.json` cannot be read, or whose sealed directory is gone while `seals.jsonl` still holds its
  digests, is altered: `evidence show` exits 2, and `dod check`/`done` refuse it.
- With `[mirror] target` in `engineer.toml`, each finished record is redacted (private keys, common API tokens,
  mainland China phone and resident-ID numbers) and sent to a local directory (`dir:/path`) or the human's command.
  A `MIRROR.json` binds the sent files to their SHA-256 and carries the original seal and the redacted names. A
  failed send never fails the local record; it waits in `mirror-queue/pending.jsonl` for `harness evidence mirror
  --flush`. `harness evidence mirror --verify` checks a restored local copy.
- The floor is 100 days, and a smaller setting — 90 included — is raised to it. A file that states a value below
  the floor is rewritten in place to 100 (every other line kept as written), the raise is journaled as
  `retention.raised` and said on stderr; `harness doctor` notes what it was raised from. Only `harness gc` deletes.
- A run names what it was made on beyond the commit. `harness prove --on-read hw='cat /sys/…/revision'` runs the
  command just before and keeps the first line it prints, with the command: `read`. `--on env=staging` keeps what
  the person or agent stated: `declared`, checked by nobody. A value that cannot be read (the command fails, prints
  nothing or takes over a minute) stops the run. The receipt ends `on hw=B`, and `harness evidence show` prints each
  value with its source. A run that names nothing has no `under_test` key, so older records read as before.
- `harness dod add "…" --on hw=B` makes a task item that only a passing run about `hw=B` attests. `harness dod
  attest` refuses any other run and says what it ran on; `harness dod check` checks again. Such an item takes no
  `--check`: a check that harness runs itself would only restate what it was told.
- A project `[[dod.item]]` can carry `on = { hw = "B" }` with `read = { hw = "<command>" }`. Before its `run`,
  harness reads each value; on anything else the check is not started and the item fails, naming what it found. A key
  of `on` without a `read` fails the item: in the contract a value is read, never stated. The run records the values,
  and a pass is remembered for the tree and the values wanted together, so swapping the board later does not undo
  it and a changed tree runs again. Changing `on` or `read` is asked about like any other change to an accepted check.

### Target

| Part | Proposal |
|---|---|
| Declared artifacts | Built: a list of paths in `project.toml` (`[evidence] artifacts`). After a recorded gate or check, files there written since the run began are kept with it |
| Limits | Built: 64 MB per file or tree, 256 MB per run. What is over goes to `artifacts_not_kept`, never away in silence |
| Floor | Built: 100 days. Three calendar months last up to 92 days, so 90 falls short; a written value below 100 is raised |
| Mirror | Built: off by default, set by the human in `engineer.toml` (`[mirror] target`). A local directory or a command the human chose receives each finished record redacted; a queue on disk holds what failed |
| Subject | Built: key-value pairs on a run (environment, device, firmware, interface version), which an item can require (#236) |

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
- **The disk is lost.** Without a mirror the records go with it; with one, the restored copy verifies against its
  `MIRROR.json` but a redacted file no longer matches the original chain.
- **An evidence id is cited where the record cannot be read.** An id written into a pull request, an issue or a
  handoff another machine opens is only as good as the record's reach: with no `[mirror] target` the record is on
  this machine and nowhere else, and on a machine that is given back when the session ends it is soon nowhere at
  all. The reader is left a serial number. Quote the line from the run — the command, the counts, the exit code —
  instead of naming the id, or as well as naming it.
- **The mirror redacts shapes, not meaning.** Private keys, common API tokens and mainland China phone and ID
  numbers are replaced; names, addresses, other secrets and arbitrary personal data are not.
- **Session transcripts are not sealed.** They link to files the agent tool still writes.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Record, artifacts, retention | [evidence.rs](../../rust/src/evidence.rs) | `Evidence`, `keep_artifact`, `artifacts_not_kept`, `KEEP_COPY_LIMIT`, `expired`, `purge` |
| Refusing a changed record | [evidence.rs](../../rust/src/evidence.rs) | `load_intact` |
| Digest chain | [seal.rs](../../rust/src/seal.rs) | `add`, `forget`, `standing`, `standing_at`, `altered`, `sealed_record` |
| Unreadable or missing records | [evidence.rs](../../rust/src/evidence.rs) | `altered_here`, `locate_anywhere` |
| Artifact limits | [evidence.rs](../../rust/src/evidence.rs) | `ARTIFACT_FILE_LIMIT`, `ARTIFACT_RUN_LIMIT` |
| Declared artifacts kept after a gate or check run | [evidence.rs](../../rust/src/evidence.rs), [contract.rs](../../rust/src/contract.rs) | `run_recorded_declared`, `keep_declared`, `declared_matches`, `declared_artifacts` |
| Declaring them, and removing a path | [config.rs](../../rust/src/config.rs), [contract.rs](../../rust/src/contract.rs) | `EvidenceConfig`, `weakenings` |
| Mirror off the machine | [mirror.rs](../../rust/src/mirror.rs) | `send`, `redact`, `mirror_record`, `flush`, `verify_root` |
| Mirror command | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_evidence_mirror` |
| Floor and raising a written value | [config.rs](../../rust/src/config.rs) | `EVIDENCE_FLOOR_DAYS`, `migrate_retention` |
| Attestations and claims that cite a run | [claims.rs](../../rust/src/claims.rs) | `altered`, `problems` |
| What a run was made on | [evidence.rs](../../rust/src/evidence.rs) | `UnderTest`, `under_test`, `missing_under_test` |
| Items that require it | [tasks.rs](../../rust/src/tasks.rs), [claims.rs](../../rust/src/claims.rs) | `dod_add_on`, `wanted_text`, `not_about`, `command_env` |
| Changing it is asked about | [contract.rs](../../rust/src/contract.rs) | `weakenings` |
| Sensitive content before a bundle leaves | [sensitive.rs](../../rust/src/sensitive.rs) | `Finding`, `scan_text`, `scan_value` |
| A bundle record without its raw log | [evidence.rs](../../rust/src/evidence.rs) | `LogOmitted`, `write_in` |
| Standing of a record without its log | [seal.rs](../../rust/src/seal.rs) | `standing`, `omitted` |

### What is left

1. Declared artifacts and the 100-day floor ([#265](https://github.com/Danceiny/harness/issues/265)): built. Done when the cases below pass, and taking a path off the
   list is asked about like any other weakening of the contract.
2. The tested subject on the record (#236): built. Done when a pass on hardware A cannot close an item for hardware B.

Nothing on this page's own target is left to build. What to do next depends on real use: a store reaching three
months under the chain, and how long digests take on large artifacts.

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
| A pass read as `hw=A` is cited for an item that wants `hw=B` | Refused, naming `hw=A` and the command that read it. Holds today |
| `--on-read` with a command that fails | No run is recorded. Holds today |
| A project item `on = { hw = "B" }` while the board reads `A` | Fails, not run, naming `hw=A`. Holds today |
| The same item passed on `B`, then the board is swapped to `A` | Still passes for that tree; a changed tree runs again. Holds today |
| A record imported from a bundle exported without logs | Shown as omitted, not verified; `load_intact` refuses it. Holds since #235 |
| The gate writes a report into a declared directory | Kept without `--artifact`. Holds since #265 |
| A report older than the run lies in that directory | Not taken for this run's artifact, and not listed. Holds since #265 |
| A declared file over 64 MB, or declared files of one run over 256 MB | Listed in `artifacts_not_kept` with the reason. Holds since #265 |
| A path is taken off `[evidence] artifacts` | Asked about as a weakening; the accepted paths stay in force until the human agrees. Holds since #265 |
| `[retention] evidence_days = 90` in `engineer.toml` | Raised to 100 in place, journaled and noted; a run 95 days old is kept. Holds since #265 |
| The mirror is unreachable | The run still passes; the record waits in the queue. Holds today |
| A record with a planted secret is mirrored | The copy has the secret redacted; `MIRROR.json` names the redacted files. Holds today |
| A mirrored file is edited or removed | `evidence mirror --verify` names it and exits 2. Holds today |
| `meta.json` is unreadable, or a sealed record's directory is gone | Altered: `evidence show` exits 2 and names it; `dod check` and `done` refuse. Holds today |
| An artifact over 64 MB | Listed in `artifacts_not_kept` with the reason. Holds today |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 7 tests of `seal::tests`, the 24 of `evidence::tests` and
`golden_evidence_v1` passed. With the built binary in a throwaway home, appending a line to a log made
`harness evidence show` print `ALTERED` and exit 2, and `harness dod check --no-run` failed the item that cited the
run; restoring the file made it verified again. A 70 MB artifact was kept and a missing one was listed.

On 2026-12-26, on macOS, at `6323f9d` with the branch `rsi/181-evidence-tamper-mirror`: the 4 tests of `mirror::tests`,
the unreadable-record test of `seal::tests` and the size-limit test of `evidence::tests` passed. With the built
binary in a throwaway home: mirroring a run that printed a fake `sk-…` key and a phone number to `dir:` wrote a
copy with both redacted and `MIRROR.json` naming `meta.json` and `output.log`; `evidence mirror --verify` passed,
and after appending a line to the mirrored log it named `output.log was changed` and exited 2. Mirroring to a
failing command exited 2, left the local record verified and queued the record; `--flush` to a good directory sent
it and `--verify` passed. A corrupted `meta.json` made `evidence show` print `ALTERED` and exit 2, and `done`
refused the attested item; a deleted sealed directory did the same through `dod check`; a legacy record with no
seal line showed `not verified` and exited 0.

On 2026-12-24, on Linux, on top of `b7a532c`: `a_run_on_hardware_a_cannot_attest_an_item_that_wants_hardware_b` and
`what_a_run_is_about_is_refused_when_it_cannot_be_read_or_is_given_twice` passed. With the built binary in a
throwaway home, a run that read `hw=A` from a file was refused for an item wanting `hw=B`, and after the file said
`B` a new run attested it. The values came from a file, not from real hardware.
`a_project_item_on_hardware_b_reads_the_board_first_and_is_not_run_on_a`,
`a_project_item_on_something_it_cannot_read_fails_without_running` and
`what_a_project_check_must_run_on_is_held_like_its_command` passed as well; the board was a file there too.

On 2026-12-25, at this branch on macOS: the sensitive check of #235 passed its 5 tests and the bundle tests that use
it; a bundle exported without logs imported as omitted and `load_intact` refused it. The mirror is still not built.

On 2026-12-28, on macOS, at `528a38f` with the branch `rsi/265-evidence-artifacts`: `evidence::tests` (33, among
them `a_declared_artifact_written_during_a_gate_run_is_kept_without_being_named`,
`a_declared_file_older_than_the_run_is_not_taken_for_its_artifact`,
`a_declared_artifact_over_a_limit_is_listed_with_its_reason`,
`declared_artifacts_over_the_run_limit_are_listed_with_their_reason`,
`a_written_ninety_is_raised_to_one_hundred_and_keeps_a_95_day_old_run`), `config::tests` (12, among them
`loading_an_engineer_file_raises_a_written_ninety_in_place_and_journals_it`), `contract::tests` (39, among them
`removing_a_declared_artifact_path_is_a_weakening_and_adding_one_is_not`), the gc floor tests of
`commands::gates::command_tests` and `tasks::tests::a_gate_run_keeps_files_written_under_declared_artifact_paths`
passed; `golden_setup` and `golden_hooks_v1` were re-recorded for `evidence kept 100 days` and the raise note. The
new tests ran on a scratch home; no real engineer.toml was edited.

### What this cannot show

The mirror's redaction was tested on planted shapes only, not on real logs; its cost on large artifacts and a real
remote target has not been measured. No store has reached three months under the chain, and the time digests add
for large artifacts has not been measured.

## Open questions

- Should a mirrored record count as evidence when the local one is gone? Proposed: readable, but the item is run
  again.
