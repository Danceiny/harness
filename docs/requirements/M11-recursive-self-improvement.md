# M11 · Recursive self-improvement

[简体中文](M11-recursive-self-improvement.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.2 (the loop), 0.5 (the golden corpus as a measurement) |
| Tracked by | [#259](https://github.com/Danceiny/harness/issues/259), roadmap [#14](https://github.com/Danceiny/harness/issues/14) |
| Read against | `0491cb0`, 2026-12-24 |

**The loop runs from signal to kept check, and nothing is kept without a measurement and an approval. A
change to harness itself is replayed against the base commit's golden corpus by the verifier, not left to
its author's test run.** The corpus holds 527 recorded cases of what the binary prints; `harness rsi reverify`
replays all of them against the candidate binary and rejects any change the candidate did not declare.

## Requirement and scope

When the same stall, failure or correction comes back, harness turns it into a proposed change to a tool or a
check. The change is measured on records made before it existed, then kept by a person or reverted.

Out of scope: writing the change (an agent or an external optimizer does that), and attributing a wrong verdict to
a rule version ([#157](https://github.com/Danceiny/harness/issues/157),
[#158](https://github.com/Danceiny/harness/issues/158)).

## Design

### How it works today

- **Perceive.** `harness evolve list` reads four signals with no model: a fix made by hand, a stop refused twice for
  the same item, a correction heard twice, and a claim sent back. `harness evolve queue` ranks them together with
  upstream version changes. An estimate the records cannot support is `unknown`.
- **Verify.** `harness evolve replay` runs a check on the commit of a failing run and of a passing run, in scratch
  worktrees. `--quiet` adds commits where the check must stay silent. `harness evolve settle` measures a hand fix
  on this machine: check, fix, check, fix.
- **Keep or revert.** `harness evolve keep` measures again, refuses an unverified check, then files a request the
  human approves. Keeping a contract check needs at least one `--quiet` commit where the check stays silent, or
  `--no-quiet "<why>"` saying why no such commit exists; the reason is journaled with the keep. `harness evolve
  revert` remembers the evidence, so the same signal is not proposed twice.
- **Changes to harness's own source** come in as candidates. `harness rsi reverify` builds the old and the new
  binary, runs hidden cases on both and answers accept, reject or insufficient evidence. It also exports the
  base commit's `rust/tests/golden/` corpus (`git archive` from `source.base_sha`, never the candidate's copy)
  and replays every case against the candidate binary (or an external binary named with `--candidate-bin`).
  The candidate declares the cases it means to change in `source.expected_changes` (ids or globs). A changed
  case not declared, or a declared case that did not change, is a reject that names the case ids; a case that
  did not run makes the verdict insufficient evidence; a match leaves the measured decision as it was. A
  candidate may not touch `rust/tests/**`, so it cannot rewrite the corpus.

### Target

```text
source candidate -> both binaries built -> hidden cases
                                        -> golden corpus of the base commit
```

1. The corpus, its recorded results and its list of decided differences come from the base commit, never from
   the candidate.
2. The candidate names the cases it means to change. A named case that did not change, or a changed case that was
   not named, is a rejection that prints the case id.
3. The report carries the counts: same, changed as declared, changed and not declared, declared but unchanged,
   not run. A case that did not run makes the verdict insufficient evidence, never accept.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Put the corpus into `harness rsi reverify` | Rely on `make verify` in the candidate's own branch | The author runs that one, and may re-record results. The re-check belongs to somebody else |
| Only for changes to harness | Replay it for every kept check | The corpus describes this binary. For another repository's check, `--quiet` commits do the same job |
| Declare expected changes by case id | Accept any difference that looks intended | An unread difference is how a regression gets recorded as correct |

### Failure modes

- **The candidate re-records the corpus.** The protected paths refuse it, and the base copy is used in any case.
- **The corpus is slow.** Its README says about eight minutes. It runs after the cheaper screens, once per
  candidate, not once per repeat.
- **A case is not deterministic.** It would block every candidate. The base binary runs it first; a case that
  fails there is reported as unusable.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Signals, replay, keep, revert | [mod.rs](../../rust/src/evolve/mod.rs) | `candidates`, `replay`, `settle`, `keep`, `revert` |
| Ranked queue | [queue.rs](../../rust/src/evolve/queue.rs) | `Estimate`, `build_queue`, `reject`, `review` |
| The approval before a check is kept | [evolve.rs](../../rust/src/commands/evolve.rs) | `KEEP_RULE`, `cmd_evolve_keep`, `gate_task_for_keep` |
| Source candidates and protected paths | [rsi.rs](../../rust/src/rsi.rs) | `validate_source`, `default_round`, `round_at_base` |
| Independent re-check | [rsi_reverify.rs](../../rust/src/rsi_reverify.rs) | `reverify`, `screen_candidate`, `proposer_summary` |
| What holds a verdict up | [rsi_reverify.rs](../../rust/src/rsi_reverify.rs) | `backing`, `Binding`, `accepted_report` |
| Which store held it up | [rsi_reverify.rs](../../rust/src/rsi_reverify.rs) | `Store`, `measure_store`, `probe_write` |
| The corpus engine (library) | [golden.rs](../../rust/src/golden.rs) | `replay_corpus`, `replay_corpus_with`, `CaseStatus`, `CorpusRun` |
| The corpus test shim | [support/mod.rs](../../rust/tests/support/mod.rs), [golden.rs](../../rust/tests/golden.rs) | `run_case`, `record_in` |
| Corpus replay in the re-check | [rsi_reverify.rs](../../rust/src/rsi_reverify.rs) | `export_base_golden`, `replay_golden`, `apply_golden`, `CorpusReport` |
| Declared expected changes | [rsi.rs](../../rust/src/rsi.rs) | `expected_changes`, `Source` |
| The quiet commit for a kept check | [evolve/mod.rs](../../rust/src/evolve/mod.rs) | `quiet_requirement`, `keep_with_quiet_note` |

### What is left

All three items are in place: the corpus runs against any binary given from outside (`--candidate-bin`, or the
candidate binary built from its tree); the base commit's corpus and `source.expected_changes` are part of
`rsi reverify`; and `evolve keep` refuses a contract check without a `--quiet` run or a `--no-quiet` reason.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Undeclared changes accepted | Accepted candidates with an undeclared changed case, over all accepted | 0 |
| Corpus coverage per candidate | Cases run, over the 524 recorded | 100%, or no accept |
| Kept checks that fire wrongly | Kept checks waived or removed within 30 days, over all kept | 10% or less |
| Extra time | Minutes the corpus adds to one re-check | 15 or less |

### Cases

| Case | Expected |
|---|---|
| A candidate changes one brief line and declares the cases that show it | The corpus step passes; the hidden cases still decide |
| The same candidate declares nothing | Reject, with the case ids |
| A candidate edits a recorded result to match its output | Refused before anything is built |
| A candidate changes only a comment | All cases the same |
| Negative: a check that fails on both the bad and the good commit | Not verified, nothing kept |

### What was run

On 2026-12-24 at `0491cb0`, on Linux: 109 unit tests selected by `evolve`, `correct::` and `rsi` passed, and so did
the `rsi_seeds`, `rsi_reverify`, `rsi_compare` and `rsi_013` integration tests (29 tests).

On 2026-12-24 at `e3bb7d7` plus the adoption gate, on Linux: `make verify` passed (1372 unit tests in 56 parts,
0 failed; golden corpus and documentation included). `harness rsi adopt` now refuses a source candidate without an
independent `rsi reverify` accept bound to the same base/candidate SHAs and diff hash, and `rsi reverify` records a
rollback demonstration whose failure is a reject reason; the end-to-end stitch (verifier report → adoption) is tested
on a toy two-commit repository, not yet replayed through `experiments/rsi-011/run.sh`.

On 2026-12-25 at `24f0c4d` plus the evidence-backed gate, on Linux: `make verify` passed (1411 unit tests in 58
parts, 0 failed; golden corpus and documentation included). The adoption gate no longer takes the report's word for
the work: `rsi reverify` declares the candidate binding on every recorded point run and publishes the fold's
inventory, and `rsi adopt` recomputes the verdict from those records in the verifier's own engineer home. Ten unit
tests and the end-to-end toy repository cover the refusals — no coverage, invented evidence ids, a half-measured
fold, a report lifted from another candidate, an altered record, a run swapped in from another point, a point
measured twice, one run reused across repeats, a point outside the fold, a padded evidence list — and the real
`rsi reverify` output still adopts end to end through the binary. Not replayed through
`experiments/rsi-011/run.sh`, and not tried against a verifier the proposer genuinely cannot write to.

On 2026-12-25 at `7a4cead` plus the store measurement, on Linux: `make verify` passed (1458 unit tests in 63 parts,
0 failed; golden corpus and documentation included). `tests/installer.sh` and the macOS leg were not run, and no CI
result is counted here. The gate above was shown to be satisfiable with no verification behind it at all — eight
`harness prove` runs recorded as the verifier (`HARNESS_ENGINEER=owl`, which is all it takes on one machine) and a
hand-written `accept` pass every row of it — so `rsi adopt` now **measures** the store it read, by trying to write
it, and says which kind it found in its steps, in `--json` and in the journal.
`--require-independent-store` refuses anything but a store this process could not write; `--store <engineer home>`
takes one handed in by whoever runs the gate (a build's artifact, a read-only second home), which the report still
never names. The default stays a bar: a writable store adopts and says it is one. Four stores were built for real
and measured with privileges dropped to an unprivileged user
([`experiments/rsi-011/store/`](../../experiments/rsi-011/store/README.md)): one writable (refused under the flag),
a read-only second engineer home and a CI-shaped artifact unpacked read-only (both adopted), and the same artifact
unpacked writable (refused). What it does not catch, also measured: a store the proposing side wrote and froze
afterwards, together with the directory above it — `chmod` asks for ownership, not write access — which the gate
adopts while printing that the store belongs to the user it runs as. As uid 0 no mode stops a write, so every store
reads writable. Still not replayed through `experiments/rsi-011/run.sh`.

On 2026-12-28 on macOS, against `528a38f5` plus this change: the new `rsi_reverify` tests pass (silent change
accepted; undeclared change rejected naming `demo/hello`; declared-but-unchanged rejected naming `demo/version`;
a case that did not run is insufficient evidence; an external binary given with `--candidate-bin` is what the
corpus runs against), as do the `evolve` unit tests and the golden test shim. The whole `make verify` gate was
not run in full on this machine.

Past results, each with its own limits:

- [RSI-011](../../experiments/rsi-011/README.md), 2026-12-21: the re-check accepted one known fix and stopped three
  built counterexamples: hard-coding, skipped verification, extra work for people.
- [RSI-007](../../experiments/rsi-007/README.md): one round of playbook optimization on three tasks gave no version
  worth adopting.
- [RSI-010](../../experiments/rsi-010/README.md): too little evidence to replace the way work is selected; the original
  stays.

### What this cannot show

The counterexamples in RSI-011 were built for the test. Real candidates may fail in other ways. The corpus shows that
output changed, not that the change is good. No experiment so far shows that a kept check improved later work. The
evidence behind a verdict is kept in the verifier's own home on the same machine, so it binds a verdict to work
somebody did; it does not bind it to a party nobody can impersonate — whoever can write that home can record
anything there. `--require-independent-store` raises that cost from *set one environment variable* to *write a
directory somebody else owns*, and no further: a write probe answers for the paths it was given, for this process,
at this moment. It cannot tell a store a build laid down from one the proposer laid down and froze, it says nothing
about a second path to the same bytes (a bind mount, a symlink, a backup to restore from, a filesystem that reports
permissions it does not enforce), and for the superuser it reports every store writable. Nothing here is a trust
anchor; it is a bar whose height is now stated on the record.

## Open questions

- Must every candidate run the whole corpus, or only the areas its files touch? Proposed: the whole corpus, until the
  time is measured to be a problem.
