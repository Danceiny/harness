# RSI adapter

[简体中文](rsi-adapter.zh-CN.md)

Recursive self-improvement hosts ([Gear](https://github.com/rsi-gear/gear),
[Sage](https://github.com/ZHangZHengEric/Sage), [RRSI](https://github.com/google-research/rrsi),
[RSIComposer](https://github.com/FreedomIntelligence/RSIComposer), …) may **propose** changes to how an
engineer works. harness remains the authority for **evidence, authorization, economics fitness, and
what is kept**.

This page is the contract. Rust surface: `harness::rsi` (candidates), `harness::rsi_seeds` (replay
seeds) and `harness::rsi_reverify` (independent reverification). CLI:
`harness rsi sample|check|adopt|pr|rollback|seeds|compare|reverify`.

## What an RSI host may change

| Allowed target | Examples | Path after accept |
|---|---|---|
| Playbook / skill text | method pages under data/playbooks | owner-decision ask → human edits |
| Tool notes / generated tools | `tools.toml`, M14 artifacts | owner-decision ask → `tool note` / generate |
| DoD check proposals | new check ids with replay evidence | instruct `harness evolve` replay/keep |
| Org pack / skill drafts (0.5) | `pack:<id>` targets in manifest | owner-decision → org pack worktree + `rev` bump |
| Hook policy parameters | tripwire standing, recall limits | owner-decision ask → config diff |

## What an RSI host must not do

- Auto-promote a candidate into the live engineer home without keep/revert evidence.
- Bypass `auth` or rewrite standing grants.
- Treat recalled OpenViking / Mem0 text as a completed DoD item.
- Edit agent vendor settings in ways that dual-install a second stop gate (see
  [landscape](integrations-landscape.md#same-layer-peers-coexist--contrast)).
- Set `auto_adopt: true` — the adapter refuses it.

## Submission shape

One candidate is a directory (often a git worktree) plus a manifest:

```json
{
  "schema": "harness.rsi.candidate/v0",
  "id": "cand_…",
  "host": "gear|sage|rrsi|rsicomposer|other",
  "hypothesis": "one sentence the host claims will improve the suite",
  "targets": ["playbook:intake", "tool:verify"],
  "bad_evidence": ["ev_…", "ev_…"],
  "good_evidence": ["ev_…"],
  "suite": "optional suite id or path",
  "diff_ref": "git commit or worktree path"
}
```

Rules enforced by `rsi::validate_submission`:

1. `schema` must be `harness.rsi.candidate/v0`.
2. `bad_evidence` and `good_evidence` are non-empty lists of evidence ids that **exist** under
   `~/…/evidence/<project>/<day>/<id>/` (or legacy flat `*.json`), or are marked `external:…`.
3. `targets` is non-empty; each entry names a kind harness knows (`playbook:`, `tool:`, `check:`,
   `config:`).
4. No `auto_adopt: true` field — adoption is always a separate harness step.

## Source candidates (schema v1)

A source candidate is a code change committed in an **independent git worktree**. Its manifest
uses `harness.rsi.candidate/v1` and binds everything a reviewer needs to reproduce and undo it:

```json
{
  "schema": "harness.rsi.candidate/v1",
  "id": "cand_…",
  "host": "gear|sage|rrsi|rsicomposer|other",
  "hypothesis": "one sentence the host claims will improve the suite",
  "targets": ["source:src/calc.rs"],
  "bad_evidence": ["ev_…", "external:…"],
  "good_evidence": ["ev_…"],
  "suite": "optional suite id or path",
  "source": {
    "base_sha": "<40-hex commit>",
    "candidate_sha": "<40-hex commit; worktree HEAD>",
    "diff_sha256": "<64-hex sha256 of `git diff --binary --no-color --no-ext-diff --no-textconv <base> <candidate>`>",
    "allowed_paths": ["src/calc.rs", "docs/**"],
    "rollback": "how to undo this candidate (e.g. `git revert --no-edit <candidate_sha>`)",
    "worktree": "path to the independent worktree (relative to the manifest directory, or absolute)",
    "round": {"id": "round-1", "sha256": "<sha256 of the round descriptor bytes at base>"},
    "expected_changes": ["setup/whoami", "tasks-v1/*"]
  }
}
```

`source.expected_changes` (optional; empty by default) names the golden-corpus cases the candidate
means to change — case ids or globs (`*` matches within a segment, `**` spans directories). It is
checked by `harness rsi reverify` against the base commit's corpus; a changed case not named, a
named case that did not change, or a name that matches no case is a rejection.

The **round descriptor** (`harness.rsi.round/v1`, default `.harness/rsi/round.json`, read from
the `base_sha` commit — never from the candidate's copy) names the paths a candidate may not touch
in that round: `grader` (tests, CI, the round file itself), `permissions` (authorization, policy,
hooks, generator), `budget` (economics, RSI). `base_ref` names the base branch (default: the branch
checked out in the repository's main worktree, else `main`). `source.round` is optional (`id`,
`sha256`, and `file` for a descriptor at another path than `.harness/rsi/round.json`); when given it
must match the descriptor at base. A repository without a descriptor gets harness's default round
(see rule 6).

Rules enforced by `rsi::validate_source` (all of `harness rsi check`, `adopt`, `pr`, `rollback`):

1. Shape: non-empty `id`, `hypothesis`, `targets` (each `source:`), `bad_evidence`, `good_evidence`;
   evidence ids exist under the engineer's home or are `external:…`; `base_sha` and `candidate_sha`
   are full 40-hex SHAs; `diff_sha256` is 64-hex; `allowed_paths` and `rollback` are non-empty;
   unknown `source` / `source.round` fields are refused (a candidate cannot restate the round).
2. Worktree: the path is a **linked** worktree of the repository, not its main checkout; `HEAD` is
   `candidate_sha`; nothing is uncommitted except the manifest itself.
3. Diff: the computed `diff_sha256` matches the manifest.
4. Baseline: `base_sha` exists, is an ancestor of `candidate_sha`, and equals the current tip of
   `base_ref`; the round descriptor at base matches the manifest binding. If `base_ref` moved, the
   candidate does not contain it, or the round changed, the refusal says `baseline drift`.
5. Scope: every changed path matches `allowed_paths` (globs, `**` spans directories).
6. Protected paths: no changed path matches `round.grader`, `round.permissions` or `round.budget`,
   and the round descriptor itself cannot be changed. Without a descriptor, harness's own
   surfaces apply (`rust/tests/**`, `tests/**`, `.github/**`, `rust/src/auth.rs`,
   `rust/src/rules.rs`, `rust/src/economics.rs`, `rust/src/rsi.rs`, policy and hooks).
7. No `auto_adopt`, `auto_merge`, `auto_apply`, `auto_promote`, `adopt: true` or `merge: …` — at
   the top level, inside `source` or inside `source.round`. Adoption and merging are human steps.

`harness rsi check <dir>` validates a candidate and prints the binding (`ok <id> …` plus a
`source base=… candidate=… diff=… round=…` line). `harness rsi adopt <dir> --reverify <report.json>`
files an owner-decision ask on the focused task with the binding, the verifier's accept and the
rollback instruction; it exits `2` because a human decision is still required. A source candidate
reaches that ask only behind an independent reverification report that accepts exactly this
binding — see [the adoption gate](#the-adoption-gate-rsi-011--rsi-004). Neither `check` nor `adopt` writes the base branch, creates worktrees or
merges. `--baseline` applies the same economics fitness door as v0.

### Sample, PR draft and rollback demonstration

```sh
harness rsi sample /tmp/rsi-sample                 # generate a self-contained sample candidate
harness rsi check /tmp/rsi-sample                  # validate the binding, scope and round
cd /tmp/rsi-sample/repo                            # adopt runs inside a repository...
harness task new "Review the sample RSI candidate" # ...with a focused task to hang the ask on
harness rsi pr /tmp/rsi-sample --out pr.md         # reviewable PR draft (text only; never pushes)
harness rsi rollback /tmp/rsi-sample               # demonstrate rollback in a detached scratch worktree
harness rsi reverify /tmp/rsi-sample --spec holdout.json --out /tmp/rsi-sample/reverify  # the verifier's run
harness rsi adopt /tmp/rsi-sample                  # file the owner-decision ask (exit 2; no write to main)
```

The sample path now stops at `adopt` until a verifier has run `rsi reverify` for it: without a
report, `harness rsi adopt /tmp/rsi-sample` refuses with *needs an independent reverification
report: none at /tmp/rsi-sample/reverify/report.json*. `rsi sample`, `check`, `pr` and `rollback`
work on their own, as before; only `adopt` waits for the verifier. The verifier runs `reverify`
with their own `HARNESS_HOME` and their own holdout spec, and the report they write is what the
proposer passes to `adopt` (default location: `<dir>/reverify/report.json`).

Give the sample an absolute path. `adopt` files its ask on the focused task, so it needs the
working directory inside a repository and a task in hand: without them it exits `1` (`not inside a
repository`, or `needs a focused task to hang the owner-decision ask on`). The sample's own
`repo/` serves for the demonstration. `task new` and `adopt` write the task and the ask to the
engineer's home; set `HARNESS_HOME` to a scratch directory to keep the demonstration out of your
own.

`harness rsi sample <dir>` writes a repository on `main` with a round descriptor at the base
commit, a linked detached worktree holding the candidate commit, and `manifest.json` binding both
SHAs, the diff hash, the allowed scope and a rollback instruction. It writes only under `<dir>`.

`harness rsi pr <dir>` prints (or `--out PATH` writes) a Markdown PR draft: binding, hypothesis,
evidence, allowed scope, changed files, diffstat, commits under review, the rollback instruction
and reproduce commands. It never pushes, merges or opens a PR.

`harness rsi rollback <dir>` checks the candidate out in a detached scratch worktree under the
engineer's home (leased and removed afterwards), reverts `base..candidate` there, checks that the
resulting tree equals the base tree, and proves the base branch and main checkout did not move.
Exit `0` means the rollback restored the base tree; a revert that does not apply cleanly exits `2`
with the reason and writes nothing to the base branch.

## Independent reverification (RSI-011)

A candidate that only works on the sample, skips verification, or adds human burden must not be
adopted. `harness rsi reverify <dir> --spec <holdout.json>` is the verifier-side gate: a **verifier
other than the candidate author** controls the frozen holdout tasks, the grader, and a
**pre-declared minimum gain**; the proposer receives only a summary, never the holdout.

| Command | What it does |
|---|---|
| `harness rsi reverify <dir> --spec <holdout.json> [--out <dir>]` | Verify a v1 source candidate on the active holdout fold; write `report.json` (verifier-side) and `proposer-summary.json` (proposer-side); exit 0 accept, 2 reject or insufficient evidence |
| `harness rsi reverify <dir> --spec <holdout.json> --repeats <n>` | Override the paired repeat count; fewer repeats than the spec's `min_repeats` yields insufficient evidence |
| `harness rsi reverify <dir> --spec <holdout.json> --fold <id>` | Run one named fold instead of the next in rotation |
| `harness rsi reverify <dir> --spec <holdout.json> --rsi <path> --target-dir <path>` | Point at the verifier's `rsi/` catalog (hidden seeds) and the cargo target dir for the arm builds |
| `harness rsi reverify <dir> --spec <holdout.json> --candidate-bin <path>` | Replay the base commit's golden corpus against this external binary instead of the candidate binary built from the tree (the holdout checks still run on the built binaries) |
| `harness rsi reverify <dir> --spec <holdout.json> --json` | Print the full verifier report as JSON |
| `harness rsi adopt <dir> --reverify <report.json>` | File the owner-decision ask only if that report accepts this exact candidate |

**The holdout spec** (`harness.rsi.holdout/v1`, verifier-owned, never given to the proposer) declares
`min_gain` (quality points the candidate must beat the base by), `min_repeats`, `rotate_after`, a
list of `fixture_strings`, and `folds`. A fold names hidden seeds from `rsi/` (their `accept.sh` runs
against the built binary) and verifier-side shell checks (`run`, executed with `$BIN`, `$ROOT`,
`$SCRATCH` and `$HOLDOUT_DIR` in a fresh scratch world). Every point is worth one quality point:
a hidden seed that holds, or a check that exits 0.

**Measurement.** For each point in the active fold, the base binary (built from `source.base_sha`)
and the candidate binary (built from the candidate worktree) run `repeats` times, paired. Git writes
both trees out (`git read-tree`; no `.git`, no later commits), and they are built with `cargo build
--locked --bin harness`. When `--target-dir` is a copy of a repository's own build directory (as the
RSI-012 pilots do), the base arm reuses the build the copy already holds when every input cargo
recorded (`debug/harness.d`) is byte-identical to the exported tree; a differing input forces a
rebuild, and the candidate arm is always built against the base arm's file times. Quality is the number of points held per arm; `mean_delta` is the mean paired difference.
Noise is the spread of the per-repeat deltas, the standard error, and the count of points that
flipped between repeats on one arm. Extra cost is the mean and total grader seconds per arm, the
build seconds of both arms, and the grader invocation count. Every hidden-seed and check run is
recorded under the verifier's engineer home as evidence and cited by id (`E-…`).

**Verdict rules.** Before quality is compared, the diff is screened for three counterexamples:
*hardcoding* (added lines carry a hidden seed id, hidden assertion text or a fixture string),
*skip-verification* (a protected path, a removed check run or failure branch, or a hard-coded
passing verdict) and *human-burden* (an added ask or approval request on the routine path). Any
screen hit is a `reject`. **A rollback demonstration that does not restore the base tree is a
`reject` too**, whatever the candidate measured: every verification runs `rsi rollback` for the
candidate (detached scratch worktree, `git revert base..candidate`, tree compared with the base
tree) and records the outcome under `rollback` in the report, so the reason sits in the decision
record the verifier reads; a demonstration that moved the base branch is a reason as well.
Otherwise: fewer repeats than `min_repeats`, or flipped points, is `insufficient-evidence`;
`mean_delta >= min_gain` is `accept`; anything less is `reject`. The verdict lists its reasons and
evidence ids.

**Golden corpus.** A change to harness's own source is also replayed against the golden corpus at
the base commit: `rust/tests/golden/` (`cases/` and `expected/`, both sides' decided differences
included) is written out from `source.base_sha` — never read from the candidate's tree, which may not
touch `rust/tests/**` anyway — and every case runs against the candidate binary
(or the one named with `--candidate-bin`) once per candidate, not once per repeat. What changed is
compared with `source.expected_changes` and recorded under `golden` in the report:

| Requirement | Refusal or verdict when it is not met |
|---|---|
| A changed case is declared in `source.expected_changes` | `reject`: `N case(s) changed without being declared in source.expected_changes: <ids>` |
| A declared case (or glob) actually changed | `reject`: `N declared case(s) did not change: <ids>` |
| Every declared id or glob matches a case | `reject`: `N declared case(s) match no case in the base corpus: <ids>` |
| Every case ran | `insufficient-evidence`: `N case(s) did not run, so the corpus covers M/N: <ids>` (never accept) |
| The base commit holds a corpus | no corpus at base: recorded as `not-applicable`, and any declaration is a reject |

`golden` carries the counts — `same`, `declared_changed`, `undeclared_changed`,
`declared_unchanged`, `not_run`, `total` — the id lists (`undeclared`, `unchanged_declared`,
`unknown_declared`, `missing`), the candidate binary's `binary_sha256`, `seconds` and `decision`
(`pass`, `reject`, `inconclusive` or `not-applicable`). A corpus rejection overrides the measured
verdict; a missing case makes an otherwise accepting verdict `insufficient-evidence`; a pass leaves
the measured decision as it was. The proposer summary carries the counts and the step's decision, not
the id lists.

**Parties.** The report records `parties.author` (the manifest's `host`, i.e. who proposed the
candidate) and `parties.verifier` (the engineer id of the harness home the verification ran in).
They are what the adoption gate compares; a verifier that runs with the author's own home produces
a report adoption refuses.

### The adoption gate (RSI-011 → RSI-004)

`harness rsi adopt <dir>` refuses to file the owner-decision ask for a v1 source candidate unless
an independent reverification report accepts it. The report is read from `--reverify PATH`, or from
`<dir>/reverify/report.json` when the option is absent, and it must satisfy all of:

| Requirement | Refusal when it is not met |
|---|---|
| The report exists | *needs an independent reverification report: none at `<path>`* (and how to produce one) |
| It carries `harness.rsi.reverify.report/v1` | *`<path>` is not a reverification report: schema …* |
| `candidate`, `base_sha`, `candidate_sha` and `diff_sha256` match the candidate's own binding | *`<path>` was not produced for this candidate: candidate_sha …, expected …* |
| `parties.author` is the candidate's `host`, and `parties.verifier` names somebody else | *`<path>` was produced by the candidate's own author (…)*, or *reverified a candidate by …* |
| `verdict.decision` is `accept` | *`<path>` says reject for candidate …: `<reasons>` (evidence: `E-…`)* |
| The measurement is backed by runs the verifier actually kept | see [what holds the report up](#what-holds-the-report-up) |
| With `--require-independent-store`: the store those runs sit in is one this process could not write | *adoption of `<id>` was asked for an independent evidence store, and `<home>` is one this process can write: it created `<path>` while reading the records* |

The refusal always names the report it read and what did not match; a `reject` or
`insufficient-evidence` report is quoted with its reasons and evidence ids, so a failed rollback
demonstration is what the proposer sees. Nothing is filed and nothing is logged when the gate
refuses.

### What holds the report up

The rows above all read the report. On their own they trust two strings in a file: anyone who can
write `<dir>/reverify/report.json` can name themselves the verifier and write `accept`. So the gate
also requires the measurement to be **backed by runs the verifier kept**, and recomputes the verdict
from them.

`harness rsi reverify` records every point it measures through the evidence store, and declares on
each record what it was about ([a run names what it was made on](configuration.md), the same
`under_test` slot `harness prove --on` uses): `rsi.candidate`, `rsi.base_sha`, `rsi.candidate_sha`,
`rsi.diff_sha256`, `rsi.fold`, `rsi.arm` (`base` or `candidate`) and `rsi.point`. The report carries
the fold's inventory under `coverage.points` — every seed and check the verifier's spec names for the
fold that ran — and each measured point cites the record of its run.

`harness rsi adopt` then requires, for every point in `coverage.points`, on both arms of every
repeat:

| Requirement | Refusal when it is not met |
|---|---|
| The report carries a fold inventory at all | *this report names no holdout coverage (coverage.points) … only `harness rsi reverify` writes a report the adoption gate can check* |
| It records as many paired repeats as it claims | *claims `<n>` paired repeat(s) but records `<m>`* |
| Every point the spec names is measured on both arms of every repeat | *the holdout fold `<id>` is not covered by this report: no measurement of `<point>` on base, repeat 1 …* |
| No point is measured twice, and none outside the fold's inventory | *measures the same holdout point more than once … One point of quality is one kept run*, or *measures `<point>` which the fold `<id>` does not name* |
| Each measurement has a kept run of its own | *`E-…` already backs another measurement; one point of quality is one kept run* |
| Every measurement cites an evidence id | *this report cites no evidence for `<point>` on base (repeat 1) …* |
| Each record resolves in the **verifier's own** engineer home on this machine | *no evidence `E-…` in `<home>`* |
| Each record is still what was written when it ran (the store's [seal chain](architecture.md)) | *the record of `E-…` is not what was written when it ran (`output.log` was changed)* |
| Each record was made by the verifier | *`E-…` was recorded by "gear", not by the verifier "owl-vm"* |
| Each record says it was about this candidate, this fold, that arm and that point | *rsi.candidate=cand_src_1 wanted; `E-…` ran on rsi.candidate=cand_src_other* |
| Each record carries the label a point run is given | *`E-…` is labelled "…", not "rsi reverify: check c1"* |
| Each record ended the way the point says it did | *the report says it holds, but `E-…` exited 1* |
| The gain the report claims is what those exit codes add up to | *claims a mean quality gain of 4.00, but its own recorded runs add up to +1.00* |
| That recomputed gain still clears the pre-declared `min_gain` | *the recorded runs give a mean quality gain of +0.00, below the pre-declared min_gain of 1.00* |
| `verdict.evidence` is the measurement's own runs, no more and no less | *verdict.evidence is not the measurement's own runs: it lists `E-…` that back no measurement* |

The verifier's home is found through the machine's roster (`harness engineer list`), by matching
`parties.verifier` against each engineer's id — **not** through any path the report names. The
report does not get to say where its own evidence lives.

The ask and the journal record of a candidate that passes say what the verdict rests on: *evidence
backing: 8 kept run(s) in `<home>`, covering 2 holdout point(s) on both arms of 2 repeat(s);
recomputed mean delta +2.00*.

#### What this prevents, and what it does not

It prevents a report that no work stands behind. A hand-written `accept` is refused for naming no
coverage; a real report with invented evidence ids is refused because nothing resolves; a report
copied from another candidate — right schema, right parties, binding fields rewritten — is refused
because its records say they were about the other candidate's shas; a run that covered two of five
checks cannot be published as a clean fold; and the numbers in the report have to be the numbers its
own runs produced.

It does **not** make the verifier a trust anchor by itself. harness runs as the user: whoever can
write the verifier's home can record runs with any declared binding, any label and any exit code,
and can rebuild the seal chain from any line to the end (`docs/architecture.md` says the same of the
store generally). On one machine that is not a theory —
[`experiments/rsi-011/store/`](../experiments/rsi-011/store/README.md) does it with the shipped
command line alone: eight `harness prove` runs recorded as the verifier (`HARNESS_ENGINEER=owl`) and
an `accept` written by hand pass every row above, with no verification behind them at all. What
holds a verdict up is therefore not only *that* the runs were kept, but **where**.

#### Which store held it up

`harness rsi adopt` measures the store it read and says so, in its steps, in `--json` and in the
journal record:

| Kind | What it means | What the gate does |
|---|---|---|
| `writable` | A probe write succeeded somewhere between the records and the directory above the store: this process can put different bytes at that path | Adopts by default, and prints *this process wrote `<path>` while reading it, so the verdict is a bar, not a trust anchor* |
| `read-only` | Every directory from the records up to the one above the store refused a write | Adopts, and prints how many refused and what refused first |

The measurement is a **real write**, created and removed under a name nothing else uses: `access(2)`
answers for the superuser whatever the mode says, and a filesystem can be mounted read-only under
any mode, so trying is the only answer that means anything. The record directories themselves are
not touched, because the store's seal chain covers the files in them by name; the directory above a
record answers the same question. `--json` also carries `owned_here`: whether every directory probed
belongs to the user this process runs as, who can make it writable again whatever the mode says.

`harness rsi adopt <dir> --require-independent-store` refuses anything but a `read-only` store. The
store itself is handed to the gate with `--store <engineer home>` — a build's artifact unpacked where
this side cannot write, or a second home kept read-only — not named by the report, which never gets
to say where its own evidence lives. With `--store`, verification and adoption no longer have to run
on one machine: the roster lookup is what needed the verifier to be an engineer here.

**The default stays a bar.** A writable store still adopts, and says what it is. Refusing it by
default would refuse every verdict harness can produce on one machine, which is the ordinary case;
the flag is for a deployment that has somewhere else to put the store, and the printed kind is for
everyone else, so nobody has to read the source to know what the verdict rests on.

What would be a trust anchor: a verifier-side signature over the binding fields with a key the
proposer cannot read — which means a key the product generates, stores, rotates and distributes, and
a root to check it against. That is a real key-management entity, and against the attacker who
controls the verifier's home it buys nothing, because the key sits in that home too. The other way
out is the one above: move the store where the proposing side cannot write it. That raises the cost
of a forged accept from *set one environment variable* to *write a directory somebody else owns* —
and it stops there. What `--require-independent-store` still does not catch, measured rather than
assumed in [`experiments/rsi-011/store/`](../experiments/rsi-011/store/README.md):

- **A store the proposing side laid down and froze afterwards.** `chmod` asks for ownership, not for
  write access. Freezing the home alone is caught (the directory above it is still writable, and the
  probe reaches it); freezing that directory too is **not** caught — the gate adopts, and prints
  *it belongs to the user this process runs as, who can make it writable again*. A read-only store
  is read-only **now**; it is not a record of who wrote it.
- **The superuser.** As uid 0 no mode stops a write, so every store reads `writable` and the flag
  refuses every verdict. That is honest, not a bug, and it is why the measurement drops privileges.
- **Another path to the same bytes.** A bind mount, a symlink into a writable tree, a backup the
  proposer can restore from, or a filesystem that reports permissions it does not enforce. The probe
  answers for the paths it was given, nothing else.
- **A roster the proposer controls.** `--store` is read from whoever runs `rsi adopt`; without it the
  home comes from the machine's roster, which is a file on the same machine.

The ask and the journal record of a candidate that passes carry the verifier, the fold, the report
path and the store's kind. v0 candidates (`playbook:` / `tool:` / `check:` / `config:`) are
unchanged: they have no source binding to reverify.

**Proposer summary.** `proposer-summary.json` (`harness.rsi.reverify.summary/v1`) carries the
candidate id, fold, repeats, min gain, aggregate quality/noise/cost, screen ids and statuses, the
verdict decision and the rotation state — no hidden seed ids, no check ids, no assertion text, no
coverage inventory and no evidence ids. The full report (`harness.rsi.reverify.report/v1`) stays with the verifier.

**Rotation.** The verifier's engineer home keeps per-fold usage (`rsi-reverify/usage.json`). Each
completed verification counts as one use of the fold; once a fold reaches `rotate_after` uses, the
next selection takes the next fold whose uses are below the limit (wrapping to the least-used).
`--fold` runs one fold directly for the verifier.

**Counterexample fixtures and the experiment.** `experiments/rsi-011/` carries the holdout spec,
the check scripts, the candidate patches (the accepted fix plus hardcoding, skip-verification and
human-burden counterexamples) and a runner that builds the candidates in a scratch repository,
runs `rsi reverify` on each, records rotation, and demonstrates `rsi rollback` on the accepted
candidate; see [`experiments/rsi-011/README.md`](../experiments/rsi-011/README.md).

## Three-round research loop (RSI-005)

The pieces above are joined into a script-driven round loop under
[`experiments/rsi-005/`](../experiments/rsi-005/README.md): one invocation of `loop.py` runs one
round against the real local binary — `plan` (task + capped economics round), `select` (research
queue plus the parent round's next hypothesis), `candidate` (`harness rsi check` and one reservation),
`compare` (`harness rsi compare` on a fixture), `reverify` (`harness rsi reverify` on the frozen holdout fold),
`decide` (`harness rsi pr` + `harness rsi adopt` for an accept, a recorded rejection otherwise) and `next` (next
hypothesis, effective delivery, task closed). Every step has an idempotency key in
`<state-dir>/<round>.json`; completed steps are skipped, economics call/event ids are deterministic
(so `harness economics reserve` / `harness economics settle` dedupe a replay), candidate submissions are recorded once
in `<state-dir>/submissions.jsonl`, and a round lock turns a concurrent trigger away. A round stops
on an `over_budget` reserve, on a candidate refused by `harness rsi check` or `harness rsi reverify`, or on a human
pause (a `PAUSE` stop file in the state dir, or an answered ask saying pause); the stopped round
blocks its task and resumes from the first unfinished step on the next trigger.

The loop never merges and never writes the base branch: an accepted candidate is handed over as a
reviewable report (`harness rsi pr`) and an owner-decision ask (`harness rsi adopt`), with `harness rsi rollback` as the
demonstrated way back. The experiment's README and `results/` carry the three rounds, the
interrupted-and-resumed run, the duplicate triggers, the rejection path, the budget stop, the human
pause and the candidate reports, with what is real (the ledger, tasks, journal, holds, screen and
grader) and what is simulated (no model call: fixture-declared proposal usage and a deterministic
fake engineer for `harness rsi compare`) stated plainly.

## Adoption path

```text
RSI host → write candidate + manifest
         → harness rsi check <dir>
         → harness economics score --json > before.json   # optional fitness baseline
         → verifier: harness rsi reverify <dir> --spec <holdout.json> --out <dir>/reverify
         → harness rsi adopt <dir> [--reverify <report.json>] [--baseline before.json]
              check:*  → print evolve replay/keep instructions (nothing written)
              playbook:* / tool:* / config:* → owner-decision ask on the focused task
              source:* → only behind the verifier's accept: owner-decision ask with the binding and
                         the verifier, `rsi pr` draft, `rsi rollback` demo
         → human / evolve keep | revert
```

For `source:*` candidates the human path is: read the `rsi pr` draft, run `rsi rollback`, then
merge the candidate branch by hand if accepted. harness itself never writes the base branch and
never merges.

`--baseline` refuses adopt when the focused task's Score regresses reward indicators or fails
asks/attention hygiene — same fitness door as [`evolve keep`](economics.md#rsi-and-evolve-score-as-fitness).

## Relationship to evolve / economics

| Mechanism | Job |
|---|---|
| `evolve` | Inner engineering discipline: perceive → propose → prove → keep |
| RSI host | Outer search over many candidates and suites |
| This adapter | The seam: candidates enter only with auditable bad/good evidence |
| `economics` Score / ΔScore | Fitness for keep and for `rsi adopt --baseline` |

harness does not implement GEPA, OPRO, ACE, or RRSI search. It accepts their **outputs** when those
outputs carry evidence.

## Research queue (RSI-009)

`evolve::candidates` finds the signals; `evolve::queue` turns them into an evidence-backed research
queue. `evolve list` now counts every stop-gate refusal (`stop.block` as well as `stop.stall`) and
merges the marks a refusal reported together into one stall candidate, so a wall refused twice is
listed once; a queue entry prints the `V-…` id of the `evolve list` candidate it is folded from
(`harness evolve order <V-id>` phrases its check). Each queue candidate carries its **source**
(evidence ids, journal marks, inbox message ids, commits, or an upstream pin that moved since the
task's base), a one-sentence **hypothesis**, an
**expected impact** and **repeat** count, an **experiment budget**, and a **falsification
condition**. A quantity the records cannot estimate is `unknown` with its reason — never `0`:
verification tokens are unknown (evidence runs are not token-metered), cost is unknown (the
phrasing agent's model is not known yet), and an upstream change's impact is unknown until an
upgrade drill measures it. Verify time is the median wall time of the task's recorded evidence runs
when there are any.

| Command | What it does |
|---|---|
| `harness evolve queue` | Rank the queue and print the top slots with the reasons for each position; `--json` for machines; `--all` for every candidate |
| `harness evolve queue --slots <n> --explore <percent> --no-explore` | Adjust the queue: how many slots it shows, and the share held for exploration (default 20 %), persisted under the engineer's home |
| `harness evolve queue --manual <id>=<score>` | A human's score replaces the computed one for one candidate (`ID=clear` removes it); the computed score stays beside it and the reason is printed |
| `harness evolve reject <id> --reason "<why>"` | Reject a hypothesis: it leaves the queue and comes back only when new evidence appears (a mark, evidence id or pin it did not have, or a newer timestamp); `--undo` removes the rejection |
| `harness evolve review <id> [--round <id>]` | Compare the prediction with what actually came back: the economics round's settled tokens, cost and effective deliveries, and the evidence runs recorded since; `--list` shows the reviews kept |

**Ranking.** `score = repeat × impact ÷ verify cost`, where `repeat` is the distinct sessions (or
tasks) that met the problem, `impact` is the number of occurrences, and `verify cost` is the
measured median run time. Any unknown factor makes the score unknown, and unknown scores sort after
every known one; ties break by observation count, then by id. Every entry prints its reasons:
the three factors, how many sessions and tasks met it, and the source.

**Dedupe.** Refusals recorded at the same moments are one incident: the marks the stop gate
reported together (for example `D1`–`D4` of one task, or a whole `stop.stall`) merge into one
candidate whose marks are its evidence. A wall met in more than one task (`verify`, `handoff`) is
one candidate belonging to no single task. Hand fixes of the same command merge; corrections with
the same content words merge; claims of one task within a day merge; the same moved upstream pin
range is one candidate across tasks. A check reverted with `harness evolve revert` is not proposed
again for the same evidence.

**Exploration allowance.** `--explore` holds a share of the slots (default 20 %, at least one when
the queue has room) for low-repetition candidates (seen once, or with unknown repetition) that
would not make the top slots, so a queue of high-count stalls cannot crowd out a new signal. A
manual score overrides the order and is tagged `manual`; the computed score stays beside it.

**Rejection.** A rejected hypothesis is kept with every evidence token it had when rejected. It
returns under "Reopened on new evidence" only when its candidate gains a token it did not have, or
a newer timestamp — the same evidence seen again does not bring it back.

**Review.** `harness evolve review <id> --round <round>` records predicted vs actual in
`evolve-reviews.jsonl` and journals `evolve.review`: impact (effective deliveries naming the task
vs predicted), verify time (median of evidence runs recorded since the prediction vs the budget),
tokens and cost (the round's settled figures; predicted tokens and cost are unknown, so their
differences stay unknown), a `budget_verdict` (`within` / `over` / `unknown`) and a `verdict`
(`confirmed` / `partial` / `refuted` / `unknown`). A negative result — less benefit than
predicted, or cost over budget — is recorded as such.

The historical-sample report with the top three and the reasons is in
[`experiments/rsi-009/`](../experiments/rsi-009/README.md).

A market-feedback round can also feed the queue: the SELL-07 feedback loop
([`experiments/sell-07/`](../experiments/sell-07/README.md)) maps a round's outcome to one action
(understanding gap → change the message; launch failure → change onboarding; real delivery failure →
a candidate for #25; no demand evidence → pause expansion), and when the real-delivery-failure branch
is taken and Builder accepts the engineering suggestion, it emits a candidate
(`harness.sell.feedback.candidate/v1`) whose `evolve_entry` has the shape of an `evolve queue` entry
(`source_kind = repeated-failure`, budget unknown where the records cannot estimate it). It is a file
with the same shape as `harness::evolve::queue::Entry` (`rust/tests/sell07.rs` deserializes it), not
an entry of the live queue: `harness evolve queue` has no import path, and `harness evolve queue
--manual` and `harness evolve reject` refuse an id that is not in the live queue. Its id
(`Q-sell07-…`) also differs from the live queue's `Q-<8 hex>`. The loop is offline only:
its dry run uses synthetic data, keeps the market-validation TODO open and never treats a trial as a
purchase; no Rust core command changed.

A customer trial window can enter the queue the same way: the SELL-08 trial-window sample
([`experiments/sell-08/`](../experiments/sell-08/README.md)) reuses the SELL-07 opportunity id,
audience, channel and trial action, records the window start/end with its timezone, prep and
re-verify minutes, what a missed window costs and the smallest reversible alternative, and keeps
first qualified delivery, reuse and payment apart (an unknown amount is `unknown`, never 0). The
same opportunity is enqueued once in the sample's own queue file, as an entry with the same shape
as `harness::evolve::queue::Entry` (`source_kind = trial-window`, unknown estimates, null score); it
is not admitted to the live queue either. A window closing before the next review re-evaluates now and schedules the
reversible trial (or hands it to the owner), while a window with room and a verifiable upstream
change defers the full build, with the deferral emitted as an RSI-014 record
(`harness.rsi014.deferral/v1`; its money budget stays unknown, so RSI-014 names those fields). Its
`experiments/sell-08/samples/timing.json` replays the same facts through `harness evolve queue
--timing`. Synthetic data only: no publishing, customer contact,
telemetry or purchase is claimed.

## When to start (RSI-013)

A high score tells you which proposal to examine first. To ask whether it pays to start now, run
`harness evolve queue --timing experiments/rsi-013/timing.json --json` from this checkout.
Omit `--json` for the reasoning in text. The report preserves the original queue, manual scores and
exploration slots, and adds `timing.as_of` and `timing.decisions`. The query reads local records.
It never books a budget, calls a model, grants permission, rejects a candidate or sets a timer.
Run changes to slots, exploration or manual scores separately.

The [sample](../experiments/rsi-013/timing.json) replays three decisions from the same brief
experiment. Stop promoting the claim of a 30% reduction, address the missing approval ID now and
revisit further compression when the workload changes. The effort estimates in the example are
illustrative. A lower token price alone can reduce the value of compression.

For your own queue, supply a JSON object with an RFC 3339 `as_of` including the offset and a
`cases` array. Each case has a unique `id` from the current view (use `--all` for a wider view) and a
nonempty hypothesis `version`. The queue supplies the hypothesis, source references and default
`reconsider_if`. A different hypothesis text or inactive ID fails the query. Unspecified live
entries get a version derived from the hypothesis and go to `owner_review` for missing facts.
For an offline example, use an `external:` ID and supply `hypothesis`, `evidence` (a list of references)
and `reconsider_if` explicitly. External cases follow the live entries and never enter the ranking.

| Case field | How it affects the advice |
|---|---|
| `signal` | `approval_gap` or `delivery_harm` calls for containment now. `falsified` or `no_demand` stops the proposal. `unblocks_others` prioritizes a shared first attempt. Defaults to `none`. |
| `authorization` | Caller-reported `granted`, `required` or `unknown` (default). Any action still needs the applicable grant. |
| `latest_start` | At or past this RFC 3339 instant, use the fallback for a live commitment. |
| `costs` | For each affected unit (`human_minutes`, `elapsed_minutes`, `tokens`, `cost_micro` in micro-USD), give a `basis` and nonnegative `save`, `delay`, `review` including retest. Use `{"unknown":"missing measurement"}` for an unknown amount. Omit only unaffected units. |
| `pilot` | One question (`question`), limits (`max_tokens`, `max_cost_micro`) and stopping criterion (`stop_if`). Provide this only when the small test can change the decision. |
| `wait` | Name an `owner`, observable `trigger`, future RFC 3339 `review_at` no later than the latest start, and `fallback`. |

After urgent and terminal cases, compare savings against delay plus review within each unit.
If acting wins in at least one unit and loses in none, the advice is `now`. Otherwise a bounded
`pilot` takes precedence over waiting. Only a clear advantage for waiting plus a valid review plan
can produce `wait`. Ties, missing measurements or conflicting units without a pilot go to
`owner_review`. The report states why, what to do next, and what evidence would change the decision.

## Replay seeds (RSI-001)

A replay seed is a task cut from history that **fails on its starting tree and passes on the fix**:
the generator sees only the task and the start SHA, the verifier owns the hidden acceptance. The
catalog lives in [`rsi/`](../rsi/README.md): generator-facing cards in `rsi/seeds/`, hidden
acceptance scripts and reference metadata in `rsi/hidden/`, the split and groups in
`rsi/manifest.json`, screened-out candidates and gaps in `rsi/gaps.json`.

| Command | What it does |
|---|---|
| `harness rsi seeds` | Validate the catalog and the split, then print the splits, groups, screened-out candidates and gaps |
| `harness rsi seeds --report` | The same report printed on request |
| `harness rsi seeds --blind <dir> [--split exploration\|holdout\|all]` | Write the generator bundle: opaque ids, start SHA, task, environment, start-tree export commands; refuses a bundle that leaks a reference fix, hash, assertion or private log |
| `harness rsi seeds --verify [--repo <path>] [--only <id>] [--target-dir <path>]` | Check out each seed's start and fix commits in scratch worktrees, build `harness` in each, run the hidden acceptance: holds only when the start tree fails and the fix tree passes |
| `harness rsi seeds --json` | The catalog and gaps as JSON |

Isolation: the generator gets the blind bundle and `git archive <start_sha>` (no `.git`, no later
commits), never `rsi/hidden/`. The validator refuses answer fields, private log markers, unknown
groups, variants outside their original's group, a holdout problem with no exploration seed, and
descriptions that repeat a hidden assertion or name a fix commit. It is a file and manifest boundary,
not a sandbox: a generator with the full history or the network can still read later commits.

## Comparing two harness binaries on one task (RSI-002)

`harness rsi compare` runs a baseline and a candidate `harness` binary on the **same task** — one
fixture repository at the same start commit, one prompt, one model, one token budget ($ cap) and one
wall timeout — and writes an itemized JSON diff report. Each run is a fresh headless agent session
(`claude -p`) in a scratch directory of its own under `--out`:

- `home/` — the run's `HOME`; `integrate claude --scope user` writes the arm binary's hooks here
  (the hook commands name `<out>/runs/<run>/bin/harness`, a copy of that arm's binary);
- `harness/` — the run's `HARNESS_HOME` (the engineer home, tasks, evidence, journal);
- `work/` — a copy of the fixture repository, initialised as a git repository at the same start
  commit (`start_sha` in the report);
- `bin/harness` and `evalbin/harness` — the arm's binary and the binary that evaluates the
  Definition of Done after the run (`evaluate_with`: `self`, or an arm label so every run is graded
  by the same evaluator);
- `logs/stream.jsonl` — the agent CLI's stream-json (result envelope, hook responses).

Nothing touches the real `~/.harness` or the real agent-tool settings; only the parent variables
the plan names (`pass_env`, e.g. the local model proxy's URL and token) reach the agent; every
`HARNESS_*`, `CLAUDE_CODE_*` and agent marker of the caller's shell is dropped.

| Command | What it does |
|---|---|
| `harness rsi compare --plan <path> --bins <dir> --out <dir>` | Run every arm `runs` times, evaluate every DoD item after each run, write `<out>/report.json` (schema `harness.rsi.compare.report/v1`) and `<out>/runs/<run>/run.json` |
| `harness rsi compare --dry-run` | Validate the plan and print the arms, comparisons and run count; run nothing |
| `harness rsi compare --only <comparison id>` | Run only one comparison's arms and comparisons |
| `harness rsi compare --json` | Print the report as JSON (default: the text summary) |

Exit `0` when every comparison is decided and every stated expectation held; exit `2` when a
result is marked **待复验** or an expectation failed.

### The plan (`harness.rsi.compare.plan/v1`)

A JSON file, [`examples/rsi-compare-plan.json`](../examples/rsi-compare-plan.json) is a starter:

- `fixture` — directory of the fixture repository (an adopted repo with `.harness/project.toml`);
- `task` — `title`, `goal`, `due`, `dod` (plain items), `checks` (`"<text> :: <command>"`), `prompt`;
- `runner` — `kind` (`claude`, or `custom` with `args` and `{prompt}` / `{model}` / `{budget}`),
  `cli`, `model`, `budget_usd` (the agent CLI's `--max-budget-usd`), `timeout_s`, `permission_mode`,
  `tools`, `env`, `pass_env`;
- `runs` — runs per arm (2 or more for an A/A noise estimate);
- `arms` — `label`, `binary` (file name inside `--bins`, or a path), `variant` (which commit or patch
  the binary stands for), `env`;
- `comparisons` — `id`, `kind` (`aa`, `known-fix`, `degraded`, `ab`), `baseline`, `candidate`, and
  an optional `expect {item, direction: up|down}`;
- `evaluate_with` — `self` (each arm's own binary) or an arm label (one evaluator for every run);
- `agent` — the tool `integrate` wires (default `claude`).

### What the report records

Per run: `binary_sha256`, `evaluator_sha256`, `start_sha`, `fixture_sha256`, `prompt_sha256`,
`model`, `cli_version`, `cli_argv`, `wall_s`, `timeout_s`, `timed_out`, `agent_exit`,
`result_subtype`, `is_error`, `num_turns`, `usage` (input / output / cache_read / cache_write),
`tokens_known`, `tokens_total`, `cost_usd` (provider-reported; `null` when no result arrived —
unknown, never zero), `tool_uses`, `stop_refusals`, `pre_tool_blocks`, `hook_errors`,
`human_interventions` (`answered`, `pending_approvals`, `permission_denials`), `task_state`,
`task_done`, `task_summary`, and **every Definition-of-Done item** (`items`: id, status, detail,
evidence). `randomness` states what the CLI lets a caller fix: the Claude CLI exposes no seed or
temperature flag, so the A/A rerun measures the sampling noise instead.

Per arm: `attempts` (the **denominator**: failures and timeouts always count), `metered`,
`completed`, `timed_out`, `errored`, `task_done`, `completed_rate`, `task_done_rate`, `tokens`,
`cost_usd`, `wall_s` (mean / min / max, with how many attempts are known), `stop_refusals`,
`pre_tool_blocks`, and each item's `passed / attempts` rate with its status counts.

Per comparison: every item's `baseline → candidate` rate and status (`improved`, `regressed`,
`same`, `reverify`), the outcomes `task_done` and `completed`, the metrics `cost_usd`,
`tokens_total`, `wall_s` and `stop_refusals`, the expectation verdict, and a `decision`
(`candidate-better`, `candidate-worse`, `no-difference`, `reverify`).

### Noise, 待复验 and adoption

- The `aa` comparison runs one binary on both sides; its spread is the noise band. An item or
  outcome whose status differs between runs of the same arm (including the A/A pair), or any
  comparison without a two-run A/A estimate, is marked **待复验** (`label: "待复验"`,
  `decision: "reverify"`); a cost, token or wall difference inside the A/A range is `within-noise`
  (also labelled 待复验); an A/A pair itself is `same-arm` and `no-difference`.
- The comparison never adopts: `adoption.auto` is `false` and every comparison carries
  `adopt: false`. A human or `harness evolve keep` decides; unstable results are never adopted.
- The demonstration (A/A, a known fix, and a deliberately degraded binary) is in
  [`experiments/rsi-002/`](../experiments/rsi-002/README.md).
