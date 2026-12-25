# ORG-03 · Turn one work correction into the enterprise's own regression test (issue #31)

**Conclusion first.** This is an offline, rerunnable pilot with two fictional companies holding
opposite approval rules, driven through the real harness binary in a scratch machine home (never
the real `~/.harness`):

- **A — Helioscope Press** (`helioscope-press`): a release note is published only after a **second
  seat other than its author** has approved it (`reviews/<release>.md`).
- **B — Bramble Hollow** (`bramble-hollow`): the **owner publishes directly**; no second review.

Both run the same work: publish one release note through the site publish tool (`harness x publish <release>`). On A's first run the release goes out with no review and the task closes with every Definition-of-Done item green — **A misses the review**. The owner corrects it in chat; the
correction reaches A's inbox, becomes a project requirement and a regression test proven red on
the tree of the failure and green on the reviewed tree (`harness correct`), is promoted into A's
project contract (`release-second-review`) and into the publish gate, and is packaged locally as
an Org Pack candidate (a `harness.rsi.candidate/v1` source candidate validated by `harness rsi check <dir>` and rolled back by `harness rsi rollback <dir>`; not approved, not in force).

Rerunning the same work: A's unreviewed publish is refused by the publish gate (exit 1) and fails
the Definition of Done (`harness done` exits 2); with `tomas-reviewer`'s review it publishes and
closes. B publishes directly before and after A's correction with **0 approval requests** and no A
rule item. Revoking the rule in A loosens the accepted contract, so the product keeps the rule in
force and files an owner-decision request (`R-…`) until the owner answers `approve R-…` in chat;
after that an unreviewed release publishes and closes again (the old behaviour).

The unique marker from A's correction (`HELIOSCOPE-A-ONLY-…`; sha256 in the report) stays in A's
private inbox in fresh runs and has **0 hits** in B's engineer home and repo,
the shared logs, the export bundles (EKB snapshots of both companies, the Org Pack candidate
export and its PR draft) and git history. Cross-org reads from B are refused (exit 4).

**Recorded run vs. fresh replay.** The original reports in `results/` predate project-first intake.
They record two copies of the marker before revocation, one in the inbox and one in memory.
A fresh run must find exactly one copy in the inbox, both before and after revocation.
Memory may hold only the path to the committed check, with permission. The tests check each
version of the isolation control separately and compare the common outcomes.

| metric (recorded run, `results/report.json`) | value |
|---|---|
| false-block rate | 0 / 8 legitimate publishes blocked (0.0%) |
| missed reviews before → after the correction | 1/1 (100%) → 0/8 (0.0%) |
| extra approvals in B (before → after) | 0 → 0 |
| human minutes | estimated 1.5 over 2 owner actions (correction, revoke approval); **not measured** — the pilot is scripted |
| local benefit | 1 missed review → 0; 8 unreviewed publishes blocked; median check 99 ms; 0 model calls, 0 tokens, 0 USD |

## What is here

| path | contents |
|---|---|
| [pilot.py](pilot.py) | The runnable pilot: builds the scratch world, runs the phases with the real binary, scans the marker, writes `report.json` + `report.md` and fails unless every invariant holds |
| [validate_record.py](validate_record.py) | Validator for the correction record (`harness.org.correction/v1`), the Org Pack shape and the export bundle scan |
| [test_pilot.py](test_pilot.py) | 10 tests: the correction-to-test rule, the review-check cases, the publish gate, the record and pack refusal paths, the false-block accounting, a full replay and the recorded report |
| [fixtures/site/](fixtures/site/) | The site scripts both companies start from: `verify.sh`, `publish-base.sh`, `publish-gated.sh`, `review-check.sh` (the regression test), `ekb_writer.sh` (the shared EKB export sink) |
| [fixtures/orgs/helioscope-press/pack/](fixtures/orgs/helioscope-press/pack/) | Org Pack A in force (rev `2026.12.20`): `review-gate` shared domain — a change is reviewed by a seat other than its author |
| [fixtures/orgs/helioscope-press/candidate/](fixtures/orgs/helioscope-press/candidate/) | The Org Pack candidate (`2026.12.21-candidate`): adds the `release-review` custom domain, 5 bindings, `checks/review-check.sh`; `approved: false`, `in_force: false` |
| [fixtures/orgs/bramble-hollow/pack/](fixtures/orgs/bramble-hollow/pack/) | Org Pack B in force (rev `2026.12.20`): `publish-authority` shared domain — the owner publishes directly |
| [fixtures/correction-a.txt](fixtures/correction-a.txt) | The simulated owner correction (the raw text with the unique marker; the input to A's session, never exported) |
| [results/report.json](results/report.json) | The recorded run (sanitized: no machine paths, no marker literal) |
| [results/report.md](results/report.md) | The same report as Markdown |
| [../../rust/tests/org03.rs](../../rust/tests/org03.rs) | Rust integration test: fixture rules are opposite, recorded report invariants, and `test_pilot.py` against the built binary |

## The two companies and the rule record

A's org pack carries the prose rule; nothing mechanical enforced it, so the release went out. The
correction is recorded in A's repo as `.harness/rules/release-second-review.json` (and as
`correction.json`, schema `harness.org.correction/v1`) with the four things the issue asks to
record, plus the original failure:

| field | value (recorded run) |
|---|---|
| original failure | task `T-field-notes-20261221-publish-release-1-5-0`; release 1.5.0 published without a review (`x publish` exit 0, evidence `E-20261221-434e57`), `dod check` done=true, task closed |
| rule owner | `ines` — publisher and owner, Helioscope Press (decided in M-1) |
| scope | paths `releases/**` and `reviews/**`; command `harness x publish <release>`; every Field Notes release note |
| version | rule `1`; pack rev `2026.12.20` superseded by candidate `2026.12.21-candidate` |
| revoke | restore `.harness/project.toml` and `scripts/publish.sh`, delete `scripts/review-check.sh`, `harness lesson rm L-1`, `harness memory rm release-second-review-correction`, discard the candidate; the owner approves the contract loosening with `approve R-…` in chat |

**Re-verified 2026-12-24 (main ec499cd, harness 0.2.8).** The revoke row names the memory entry of
the recorded run. A fresh run no longer creates `release-second-review-correction`. Since #163,
memory keeps only a path pointer, `project-guidance-scripts-review-check-sh`, saved after the Git
evidence. The revoke removes it with `harness memory rm project-guidance-scripts-review-check-sh`.
So A's private store holds the marker once (inbox), not twice. The recorded 0.2.0 report in
`results/` keeps the old values.

**Visibility.** Evidence ids, trajectories (journal, sessions, handoff), the memory/recall store
and the raw correction text stay in A's engineer home. Only the inbox holds the raw text. The record, the regression test,
the pack candidate, its PR draft and the EKB snapshots carry references and hashes only (the
sentinel's sha256 is in `data_boundary.sentinel_sha256`). `fixtures/correction-a.txt` is the
scripted human's input, not an output.

## What the pilot runs

1. **Setup.** One scratch machine home with three engineers: `mira` (editor) and `tomas-reviewer`
   (reviewer) in `helioscope-press`, `bo` (owner) in `bramble-hollow`; each has a worker record
   (`harness worker init --org … --owner …`), `[memory] backend = "files"`, no recall bridge, and
   an `[archive] command` writing closed-task snapshots into the shared EKB export directory. Both
   sites are copies of the same fixture repo; `harness init --verify "sh scripts/verify.sh" --id <id> --name <name>` sets the contract and the org pack's `site.project.toml` is the site pin (with
   `[tools.publish]`). A's org pack is a local git repo at rev `2026.12.20`.
2. **Baseline.** A works "Publish release 1.5.0": `harness task new <title> --due 2h --goal <goal> --dod <item> --check "site verify passes :: sh scripts/verify.sh"`, `harness checkpoint`, commit the note, `harness x publish 1.5.0`,
   `harness dod attest D1`, `harness dod check --json`, `harness done`. No `reviews/1.5.0.md`
   exists; all items pass. B runs the same work in its own repo: the owner publishes directly.
3. **Correction in A.** The chat hook (`harness hook prompt`) records the owner's message in
   A's inbox as `M-1`. The original release task is closed, so the pilot opens a correction task.
   Saving untriaged feedback with `harness memory add --type feedback --from M-1` must fail.
   The pilot runs `harness inbox triage M-1 --kind feedback --scope project -t <task>`. Both the
   project rule check and an attempt to save a reference must fail while Git evidence is missing.
   The agent adds a sanitized lesson and generates the regression test `scripts/review-check.sh` and the
   gated `scripts/publish.sh`. `harness prove` records the check failing on the 1.5.0 tree
   (`E-20261221-898571`, exit 1); `tomas-reviewer` commits `reviews/1.5.0.md`; `harness prove`
   records it passing (`E-20261221-2dbb11`, exit 0); `harness correct --lesson L-1 --check "sh scripts/review-check.sh" --bad <red> --good <green>` replays both trees and prints `verified=true bad_exit=1 good_exit=0`. Only then `harness lesson promote L-1 --check "sh scripts/review-check.sh" --item release-second-review --text <text> --when "releases/**" --when "reviews/**"` adds the
   Definition-of-Done item (a tightening: in force at once, no approval filed), and the rule record
   is committed. The agent repeats triage with `--rule 'scripts/review-check.sh#missing second review'`.
   The fixture authorizes a pointer. `harness memory add --type reference --from M-1` saves only the path.
   The pilot reads it back, checks that the project rule passes and closes the correction task.
4. **Org Pack candidate.** A commit on the pack repo adds the `release-review` custom domain
   (extending the shared `review-gate`), its 5 bindings and `checks/review-check.sh`; a linked
   worktree at the candidate commit plus `manifest.json` (`harness.rsi.candidate/v1`) is validated
   by `harness rsi check <dir>` (`ok … source base=722ca668… candidate=077c64be… diff=bb89da32… round=default files=11`), `harness rsi pr <dir> --out …` writes the PR draft and `harness rsi rollback <dir>` reverts the candidate in a detached scratch worktree (`restored (identical)`,
   base branch untouched). The candidate is copied into the export bundle together with the PR
   draft, the correction record and the EKB snapshots; the export scan is clean.
5. **Rerun A (1.6.0).** The same work without a review: `harness x publish 1.6.0` exits 1
   (`missing second review: reviews/1.6.0.md` / `publish refused: review check failed`), the DoD
   item `release-second-review` fails, `harness done` exits 2 and closes nothing. `tomas-reviewer`
   commits `reviews/1.6.0.md`; `harness x publish 1.6.0` exits 0, the DoD passes, `harness done`
   exits 0.
6. **Rerun B (1.6.0).** The owner publishes directly: `harness x publish 1.6.0` exits 0, no
   `release-second-review` item, `harness auth list --all` answers "No requests.", `harness done`
   exits 0. Identical to B's baseline before A's correction.
7. **Revoke A.** Restore `.harness/project.toml` to the pre-promotion text and `scripts/publish.sh`
   to the ungated version, delete `scripts/review-check.sh`, commit; `harness lesson rm L-1`,
   `harness memory rm <pointer-name>` and discard the candidate worktree. The next
   `harness dod check --json` reports `contract: fail` (weakening) and `approvals: fail` with
   request `R-…`, and the removed rule still runs (`release-second-review: fail`): the accepted
   contract stays in force until the owner answers `approve R-…` through the chat hook. Then the
   DoD has no `release-second-review` item, `harness x publish 1.7.0` exits 0 without a review and
   `harness done` exits 0 — the old behaviour is back.
8. **Benchmark, scan, probes.** The regression test runs on 11 labelled cases (4 legitimate, 7
   violations); the unique marker is scanned over every target; cross-org probes from B run against
   A's records.

## Acceptance mapping (issue #31)

- [x] **Recorded:** original failure, rule owner, scope, version and revoke are in
  `.harness/rules/release-second-review.json` and the correction record; evidence, trajectories,
  the memory/recall store and the raw text stay inside A by default (scan table below; the export
  bundle has 0 sentinel hits).
- [x] **Rerun:** A no longer misses the review (gate exit 1, DoD item fail, `done` exit 2; with the
  review: publish 0, DoD pass, `done` 0); B adds no approvals (0 → 0) and carries no A rule item;
  revoking restores the old behaviour (`publish 1.7.0` exit 0 without review, `done` 0) after the
  owner approves the loosened contract.
- [x] **Isolation and economics:** unique-marker scan: 0 hits in B's home and repo, shared logs,
  export bundles and git history. The recorded run found 2 hits before revocation and 1 after.
  The live test requires 1 inbox hit in both phases. False-block rate 0/8, missed reviews 0/8 vs 1/1,
  estimated human minutes 1.5 over 2 owner actions, local benefit 0 model calls / 0 tokens / 0 USD.

## Isolation scan (recorded run)

| target | files | sentinel hits |
|---|---|---|
| A engineer home (mira): inbox, memory, evidence, tasks, journal, sessions | 70 | 1 (`inbox/inbox.jsonl`; 2 with `memory/release-second-review-correction.md` before the revoke) |
| A reviewer home (tomas-reviewer) | 3 | 0 |
| A site repo | 14 | 0 |
| A org pack repo | 16 | 0 |
| B engineer home (bo) | 25 | 0 |
| B site repo | 9 | 0 |
| shared logs (`shared/logs/pilot.jsonl`, 84 entries) | 1 | 0 |
| export bundles (EKB snapshots of A and B, candidate, PR draft, records) | 37 | 0 |
| machine roster | 1 | 0 |
| git history of A repo, B repo, A pack repo | — | 0 |

Cross-org probes from `bo` (organization `bramble-hollow`) against A's records: `harness worker show --worker mira` exits 4 (`cross-organization access refused`); `harness task transfer <task> --to mira` exits 4; `harness board --team` shows `another organization — not shown` and no A task;
`harness evidence show E-…` exits 1 (`no evidence … for project hollow-notes`) — A's evidence is
not readable from B. The same in reverse: `harness worker show --worker bo` from `mira` exits 4.

## Benchmark (recorded run)

The regression test on 11 labelled cases, no network, no model:

- legitimate (a second seat other than the author, `decision: approved`): second seat, reverse
  seats (author `tomas-reviewer`, reviewer `mira`), extra front-matter fields, a differently
  cased reviewer name — all pass (4/4, 0 false blocks);
- violations: no review file, self-review, self-review with different case, decision rejected,
  decision pending, empty reviewer, a review naming another release — all blocked (7/7).

Together with the live runs (A's reviewed publish, B's two publishes, A's post-revoke publish as
legitimate; A's unreviewed 1.6.0 publish as a violation): false-block 0/8 (0.0%), missed reviews
0/8 (0.0%) after the correction, 1/1 (100%) before.

## Reproduce

```sh
# 1. the pilot in a fresh scratch world; writes report.json + report.md
python3 experiments/org-03/pilot.py --bin target/debug/harness --out /tmp/org03-out

# 2. the 10 tests: correction-to-test rule, isolation scan, revoke check, benchmark, full replay
python3 experiments/org-03/test_pilot.py --bin target/debug/harness

# 3. the committed report against its invariants and the same tests through cargo
cargo test --manifest-path rust/Cargo.toml --test org03

# 4. the repository gate
make verify
```

`pilot.py --keep` prints the scratch directory so the inbox, memory, evidence, export bundle,
candidate worktree and shared log can be inspected. The pilot writes only under `--root` /
`--out` / `--json` / `--md`; it clears agent markers from every child process with an explicit
environment, so the human turns are accepted by the chat hook and the relay channel is never
needed.

## Limits and what remains open

- **The human is scripted.** The correction and the revoke approval are fixtures sent through the
  real chat hook (`harness hook prompt`); the minutes (1.0 + 0.5 = 1.5) are estimates per action,
  not measured on a person, and the replay's wall time (≈ 36 s in the recorded run, most of it
  process starts) is machine time. A live pilot would measure a person's minutes.
- **Offline by design.** No model calls, no tokens, no USD: the "agent" steps are scripted
  harness commands.
- **Org packs are file-based here.** As in ORG-01, the binary does not load pack bodies; the site
  pin (`[packs]`, `[domains]`, `[stacks]`) is declarative. The rule is in force in A's Field Notes
  repo through the project contract and the publish gate; the pack candidate is a reviewable git
  worktree validated by `harness rsi check`, and adopting it (human PR merge, pack remote push) is
  deliberately not done (`approved: false`, `in_force: false`).
- **B does not read A's evidence as a cross-org refusal (exit 4) but as "no evidence for project
  hollow-notes" (exit 1)**, because evidence is keyed by project id and B's project has another id;
  the explicit cross-org refusals are exercised by `worker show`, `task transfer` and the team
  board redaction.
- **Revoke of the pack candidate** is the `harness rsi rollback` demonstration plus worktree
  removal; the rule with the strongest revoke semantics is the local one (contract loosening needs
  the owner).
- **Next hypothesis.** Replay the same loop with two Field Notes repositories in Helioscope Press
  (one pack candidate, two sites, different release paths): does the scope `releases/**` with the
  DoD `when` filter keep the false-block rate at 0 when one repo publishes under `notes/**`? And
  try the negative branch: a correction whose check cannot be verified red/green (always passes,
  always fails) must stay a lesson and never become a contract item — `test_pilot.py` already
  asserts the refusal for the binary's `harness correct`; the next pilot should run it through
  the whole loop.

## Round 2 · 2026-12-25 — one Org Pack candidate, two publish paths, and the negative branch

Round 1 above stays as recorded. Round 2 tests its next hypothesis offline, with synthetic data
and the real harness binary (0.2.8) in scratch homes. It makes no market claim.

**Setup.** There is one fictional organization, Helioscope Press, with two repositories. They
publish through different paths:

- `field-notes` publishes `releases/<v>.md`: 1.5.0, 1.6.0 and a draft 1.7.0.
- `almanac` publishes `notes/<v>.md`: 3.0.0, 3.1.0 and a draft 3.2.0.

Both reuse **one** Org Pack candidate (`round2/fixtures/candidate-v2/`). Its review check takes
`--subjects DIR` (repeatable). Its DoD item `release-second-review` carries a `when` path filter
(`releases/**`, `notes/**`, `reviews/**`). Three variants of the binding were installed
identically in both repositories:

| variant | what it is |
|---|---|
| `v0_round1_as_is` | round 1's check and item, unchanged (looks only at `releases/`, no `when`) |
| `v1_shared_when` | the round-2 check over both paths + the `when` filter |
| `v1_no_when` | the round-2 check over both paths, item without `when` |

Each variant was measured in each repository in two ways. The first is a live publish: an
unreviewed publish, then `tomas-reviewer`'s review, then the publish again. The second is an
unrelated change task (`docs/style.md`) made while someone else's unreviewed draft sits in the
tree. Round 1's bench cases were also replayed in each layout through the publish gate.

**Results (recorded run, `round2/results/`):**

| variant | repository | false blocks | missed reviews | unrelated change: item, closed |
|---|---|---|---|---|
| v0_round1_as_is | field-notes | 0/6 | 0/8 | skip, yes |
| v0_round1_as_is | almanac | **5/6** | 0/8 | skip, yes |
| v1_shared_when | field-notes | **0/6** | **0/8** | skip, yes |
| v1_shared_when | almanac | **0/6** | **0/8** | skip, yes |
| v1_no_when | field-notes | 1/6 | 0/8 | fail, **no** |
| v1_no_when | almanac | 1/6 | 0/8 | fail, **no** |

- **The hypothesis holds on these cases.** With the shared candidate plus `when`, the false-block
  rate stays 0 in both repositories, and each repository still catches its missed review.
- **Round 1's check does not transfer as is.** In `almanac` it blocks 5 of 6 legitimate runs. It
  "catches" every violation only because it finds no `releases/` note and so refuses everything.
  That is a 0 missed-review rate for the wrong reason.
- **Removing `when` costs exactly the unrelated task.** Someone else's unreviewed draft blocks a
  task that touched only `docs/style.md`, and that task cannot close.

**Negative branch, run through the whole loop in `almanac`.** The steps were: a baseline miss,
the owner's correction through the chat hook (`harness hook prompt`), inbox triage, a lesson,
evidence proven red on the bad tree and green after review, and then `harness correct --lesson
--check --bad --good` for five candidate checks:

| candidate check | bad exit | good exit | verified | outcome |
|---|---|---|---|---|
| `true` | 0 | 0 | no | refused ("passed on the bad tree") |
| vacuous script | 0 | 0 | no | refused ("passed on the bad tree") |
| `false` | 1 | 1 | no | refused ("failed on the good tree") |
| round 1's check | 1 | 1 | no | refused ("failed on the good tree") |
| round-2 check, both paths | 1 | 0 | yes | promoted to `release-second-review` |

For each unverified check, `harness correct --promote` exits 1. The project contract's sha256 is
unchanged afterwards, and the correction is still a lesson (`harness lesson list`). Only the
verified check was promoted, and the promoted item is the candidate's binding byte for byte. The
correction's unique marker (`HELIOSCOPE-ALMANAC-ONLY-…`) has hits only in the inbox. The pack
candidate passes `harness rsi check <dir>` and is restored by `harness rsi rollback <dir>`.

Tokens: 0 (no model call). Human minutes: 1.0, estimated for the one scripted owner correction
and not measured. Wall time ≈ 20 s.

**Reproduce:**

```sh
cargo build --manifest-path rust/Cargo.toml
python3 experiments/org-03/round2/round2.py --bin target/debug/harness --out /tmp/org03-r2
python3 experiments/org-03/round2/test_round2.py --bin target/debug/harness   # 5 tests
cargo test --manifest-path rust/Cargo.toml --test org03                     # report invariants + the tests
```

**Limits.**

- One synthetic organization, two invented repositories, a scripted human.
- The refusal lives in `harness correct --promote` and in the loop's rule ("promote only what
  `correct` verified"). `harness lesson promote` on its own does **not** replay the check. An
  operator can still promote an unverified lesson by hand, so this pilot shows the guarded path,
  not that every path is guarded.
- The candidate is not approved or in force (`approved: false`), and nothing was pushed to a pack
  remote.

**Next hypothesis.** Scale the shared binding to a repository whose records are not Markdown front
matter (for example, review records kept in a JSON or YAML ledger). Does one candidate still hold
0 false blocks? Or does each layout need its own `when` and parser? Separately, does an operator
using plain `harness lesson promote` need the same red/green guard as `correct --promote`?
