# RSI-012 · Cross-organization method reuse with local rules (issue #32)

**Conclusion first.** Two fictional organizations from ORG-03 (`experiments/org-03`) run the same
work (publish one release note through `harness x publish <release>`) with the real harness binary
in a scratch machine home (never the real `~/.harness`): **A — Helioscope Press** requires a second
seat's approval before publish; **B — Bramble Hollow** lets the owner publish directly.

The shared method candidate `cand_rsi012_approval_gap` — *approval-gap check by local policy* — is
one generic checker (`shared/approval-gap.py`) plus a **local policy file** per organization (A:
`requires_approval: true`; B: `requires_approval: false`). Only an owner-approved abstract
hypothesis and synthetic tests travel; nothing is exported by default.

**Decision: keep the A-local version (`keep_a_local`).** B gains nothing from the general
mechanism (B's missed reviews: 0 before, 0 after; B's false blocks: 0 before, 0 after) and copying
A's hardcoded regression test to B instead blocks 7/7 legitimate publishes. By the pre-declared
rule, the candidate is withdrawn from the shared pool and B's local configuration is reverted
through the real harness contract gate (the owner approves the loosening in chat).

| arm (synthetic cases + live publish) | A missed reviews | A false blocks | B missed reviews | B false blocks | tokens | human minutes (estimated) |
|---|---|---|---|---|---|---|
| original (no approval check) | 8/8 | 0/4 | 0/0 | 0/7 | 0 | 0 |
| a_only (A's ORG-03 regression test, A-local) | 0/8 | 0/5 | 0/0 | **7/7** | 0 | A 1.0 · B 0 |
| general (shared check + local policy) | 0/8 | 0/5 | 0/0 | 0/7 | 0 | A 0.0 · B 0.5 |

- **A** (requires approval): the original misses every unreviewed publish; the A-only test and the
  general mechanism + A's policy both catch all 8 violations with 0 false blocks. Live: unreviewed
  publish exit 1, DoD fails, `done` exit 2; with `tomas-reviewer`'s review, publish exit 0. The task
  closes in fresh runs (`done` exit 0) but did not close in the recorded run (`done` exit 2), see the
  [2026-12-24 note](#re-verification-2026-12-24).
- **B** (requires none): the original publishes directly (0 false blocks); A's hardcoded test
  blocks all 7 legitimate publishes; the general mechanism with B's own policy
  (`requires_approval: false`) is a no-op — 0 missed, 0 false blocks, so **no benefit for B**.
- **Sharing rules:** owner approval is a real `owner-decision` request (`harness auth request`,
  exit 3 pending → approved in chat → exit 0; bound to the sha256 digest of the approved items).
  Ten refusal paths are exercised and refused: no approval, organization-content leak, tampered
  file, unapproved extra file, pending request, denied request, request for other content, no
  verifier report, verifier rejects the sample-tuned candidate, verifier report mismatch.
- **Independent verifier** (`harness rsi reverify`, RSI-011 approach): a frozen verifier-side
  holdout of synthetic cases with *different* paths, field names and approved value. The shared
  candidate is **accepted** (base 0.0 → candidate 5.0, delta +5.0 ≥ min_gain 4.0, 2 paired
  repeats, 0 flips, 20 evidence ids, no screen hit). A sample-tuned candidate
  (`fixtures/tuned-approval-gap.py`) that passes the shared example's own 8/8 cases is **rejected**
  (delta +1.0 < 4.0): tuning to the sample does not pass the verifier.
- **Freeze:** B's synthetic cases and the holdout spec were frozen at `2026-12-22T06:05:30Z`
  (`freeze/FREEZE.json`), before the comparison started at `2026-12-22T08:46:59Z`.
- **Withdrawal:** `cand_rsi012_approval_gap` is withdrawn from the pool; a further export under the
  old owner request is refused (a fresh owner approval is required). B's local configuration is
  reverted: the accepted contract keeps the `approval-gap` item in force and files `R-…` until
  the owner approves the loosening in chat; then B publishes directly again (exit 0, closes).
- **Isolation:** A's unique marker stays in A's inbox and memory (2 hits); 0 hits in the shared
  candidate, the pool, the verifier report, the proposer summary, B's home and repos, shared logs
  and git history; cross-org reads from B are refused (exit 4). The recorded run predates the
  project-rule gate. Fresh replays require rejection of the untriaged correction, cite A's
  existing regression check and verify that the private memory holds a separate marked reply
  preference. The raw correction stays in A's inbox. The two marker hits remain comparable.
- **Market validation is TODO.** Two simulated organizations with invented data are not market
  validation (`configuration_cost.market_validation.todo = true`).

## What is here

| path | contents |
|---|---|
| [pilot.py](pilot.py) | The runnable pilot: freeze check, three arms × two organizations through the real binary, share gate, independent verifier, decision rule, withdrawal, isolation scan; writes `report.json` + `report.md` and fails unless every invariant holds |
| [share_gate.py](share_gate.py) | The sharing rules: owner approval (sha256-bound items + the harness `owner-decision` request), no organization content leak, independent-verifier accept, export, withdraw |
| [freeze_b_tests.py](freeze_b_tests.py) | Freezes B's tests, the holdout spec and the decision rule before the comparison (`freeze/FREEZE.json`); `--check` detects tampering or a start before the freeze |
| [freeze/FREEZE.json](freeze/FREEZE.json) | The freeze record: timestamp, sha256 of `cases/b-cases.json`, `cases/a-cases.json`, `holdout/holdout.json`, the decision rule |
| [shared/](shared/) | The shared candidate: `approval-gap.py` (generic checker), `hypothesis.json` (abstract hypothesis), `policy.example.json`, `synthetic-cases.json`, `synthetic-tests.py` (synthetic, invented names), `approval.json` (owner approval + item sha256) |
| [policies/](policies/) | The local policies: `helioscope-press.json` (requires a second-seat approval), `bramble-hollow.json` (`requires_approval: false`) |
| [arms/publish-generic.sh](arms/publish-generic.sh) | The publish tool for the general arm: runs the shared check with the local policy before copying the note |
| [cases/a-cases.json](cases/a-cases.json) · [cases/b-cases.json](cases/b-cases.json) | The synthetic cases for A (11: 4 legitimate, 7 violations) and B (6 legitimate owner publishes), frozen before the comparison |
| [holdout/](holdout/) | The verifier-side holdout: `holdout.json` (`harness.rsi.holdout/v1`, `min_gain 4.0`, 2 repeats, 2 folds, verifier-only `fixture_strings`) and `checks/*.sh` (8 synthetic checks with different paths/fields from the shared example) |
| [fixtures/tuned-approval-gap.py](fixtures/tuned-approval-gap.py) | Negative candidate: passes the shared example's 8/8 cases, fails the verifier's holdout |
| [test_pilot.py](test_pilot.py) | 10 tests: owner approval gate, no A content leak, reject flows, withdraw flow, request binding/ledger, freeze + decision rule, configuration cost + market TODO, build-directory copy under cargo's lock, full replay, recorded report |
| [results/report.json](results/report.json) · [results/report.md](results/report.md) | The recorded run (sanitized: no machine paths, no sentinel literal) |
| [../../rust/tests/rsi012.rs](../../rust/tests/rsi012.rs) | Rust integration test: the shared candidate is abstract/synthetic/owner-approved, the recorded report invariants, and `test_pilot.py` against the built binary |

## The shared candidate and the local policies

`shared/approval-gap.py` implements one abstract hypothesis: *a change that the local policy
requires to be approved is refused before it is published when the approval is missing, given by
the author, not approved, by someone the policy does not accept, or for another subject.* Every
organization-specific detail comes from the policy JSON (`harness.approval-gap.policy/v1`):
`subject_glob`, `approval_glob`, `subject_key`, `approver_key`, `decision_key`, `approved_value`,
`exempt_authors`, `approver_required`, and `requires_approval`.

- A's policy: `releases/*.md` subject, `reviews/*.md` approval, fields `release` / `reviewer` /
  `decision`, approved value `approved` — the same rule as ORG-03's regression test, expressed as
  configuration.
- B's policy: `requires_approval: false` — the organization's rule is that the owner publishes
  directly; the check is a no-op and the publish goes through.
- `shared/hypothesis.json` is the owner-approved abstract hypothesis (with an explicit
  `not_included` list); `shared/synthetic-cases.json` and `shared/synthetic-tests.py` are synthetic
  cases with invented paths (`notes/`, `acks/`) and names (`alpha`, `beta`, `gamma`). The shared
  files contain **no** organization name, seat, product, path, rule name, correction text,
  evidence id or lesson from either pilot organization (checked by `share_gate.py` and by
  `test_pilot.py`).

## Sharing rules (owner approval gate, reject, withdraw)

`share_gate.py` is the gate; the pilot runs it through the real harness:

1. **Owner approval is a real owner-decision request.** The pool owner runs `harness auth request
   owner-decision --scope rsi012-share --what … --command rsi012-share:<sha256 of the approved
   items>`: exit 3 (pending). The human approves in chat (`harness hook prompt` with `approve
   R-…`); the same call returns exit 0 (used). The command binds the approval to the exact item
   digests, so a different set of files needs a new approval.
2. **Nothing unapproved travels.** `approval.json` must say `approved: true`, name the approver
   and the request, and list every content file with its sha256. A missing approval, an unapproved
   extra file, or a file changed after approval is refused.
3. **No organization content leaks.** Every content file is scanned for A's and B's names, seats,
   products, paths, rule names, correction marker, and evidence/message/lesson ids.
4. **Independent verifier accept.** The `harness rsi reverify` report must name this candidate,
   say `accept`, have no screen hit and the same `diff_sha256` as the approved manifest.
5. **Withdraw.** `share_gate.py withdraw <pool> --candidate … --by … --reason …` marks the pool
   entry `withdrawn` (history kept). A re-export under the same owner request is refused; a fresh
   owner approval (a new request) can share it again.

Refusals recorded in the run (`results/report.json` → `share.refusals`): `no_approval`, `leak`,
`tampered_after_approval`, `unapproved_extra_file`, `pending_request`, `denied_request`,
`request_for_other_content`, `no_verifier_report`, `verifier_rejects_tuned`,
`verifier_report_diff_mismatch`.

## Freeze and independent verifier

- **Freeze first.** `freeze_b_tests.py` wrote `freeze/FREEZE.json` at `2026-12-22T06:05:30Z` with
  the sha256 of B's cases (`5fc08ce3d11e…`), A's cases, the holdout spec (`2ead42c999a3…`) and the
  decision rule. `pilot.py` refuses to run if the freeze is missing, tampered with, or later than
  the comparison's `started_at`.
- **Verifier-side holdout.** `holdout/holdout.json` is a `harness.rsi.holdout/v1` spec: `min_gain
  4.0`, `min_repeats 2`, `rotate_after 2`, two folds of synthetic checks that use a different
  policy layout (`docs/notice-*.md`, `signoffs/notice-*.md`, fields `notice` / `signer` /
  `verdict`, approved value `signed`, approver `foxtrot`) — a checker tuned to the shared
  example's layout fails them.
- **Result** (`results/report.json` → `share.verifier`): `harness rsi reverify` — **accept**, fold
  `fold-a`, 2 repeats, base 0.0 → candidate 5.0, mean delta +5.0 ≥ 4.0, noise spread 0.0, flips 0,
  screens pass, 20 evidence ids, `grader_invocations` 20. The proposer summary carries the
  decision and no hidden ids or scripts.
- **Sample-tuned negative** (`fixtures/tuned-approval-gap.py`): passes the shared example's own
  cases 8/8 and is **rejected** by the verifier (base 0.0 → candidate 1.0, delta +1.0 < 4.0).

## Three arms and the decision rule

The same work runs in a fresh scratch site for each (organization, arm):

| arm | what is installed | A live (unreviewed) | A live (reviewed) | B live |
|---|---|---|---|---|
| original | nothing (publish without a check) | publishes 1.6.0, closes (missed review) | — | publishes 2.0.1, closes |
| a_only | ORG-03's `scripts/review-check.sh`, gated `scripts/publish.sh`, DoD item `release-second-review` | refused (exit 1), DoD fail, `done` 2; with review publishes 1.7.0 | exit 0; closes in fresh runs (recorded run: `done` 2) | **refused (exit 1)** — false block |
| general | shared `scripts/approval-gap.py` + `scripts/policy.json` + `arms/publish-generic.sh` + DoD item `approval-gap` | refused (exit 1), DoD fail, `done` 2; with review publishes 1.8.0 | exit 0; closes in fresh runs (recorded run: `done` 2) | publishes 2.0.3 (`no approval required by policy`), closes |

**Decision rule (frozen before the run):** keep the A-local version unless the general mechanism +
local configuration *reduces* B's missed reviews **without increasing** B's false blocks. Applied
to the recorded numbers: B missed reviews original 0, general 0 (no decrease) → **keep A-local**:
withdraw the shared candidate from the pool and revert B's local configuration.

**Withdrawal in B:** removing the accepted `approval-gap` DoD item and publish gate loosens B's
contract; the harness keeps the item in force and files an `owner-decision` request (`R-…`). The
owner approves the loosening in chat; then B publishes directly again (exit 0) and closes.

## Re-verification 2026-12-24

Checked on main ec499cd with harness 0.2.8. The recorded report in `results/` (harness 0.2.0) is
kept unchanged.

- **A's reviewed publish did not close in the recorded run.** In `results/report.json`,
  `arms.A.a_only.live.reviewed` and `arms.A.general.live.reviewed` both have `publish_exit=0`,
  `done_exit=2` and `closed=false`. The DoD sweep checks every release note, and A's site fixture
  still held the unreviewed `releases/1.5.0.md`. ORG-03 had reviewed that note retroactively after
  the correction, but this pilot copied the fixture from before the correction. The DoD item
  (`release-second-review` / `approval-gap`) therefore failed. `make_site` in `pilot.py` now
  commits the same second-seat review (`reviews/1.5.0.md`, `tomas-reviewer`, `approved`) in A's site.
  The fresh run gives `publish_exit=0`, `done_exit=0` and `closed=true` for both arms, and
  `test_pilot.py` asserts it. Every arm number is the same as recorded. A's missed reviews and
  false blocks are 8/8 and 0/4 (original), 0/8 and 0/5 (a_only), 0/8 and 0/5 (general). B's false
  blocks are 0/7, 7/7 and 0/7.
- **The false-block count now includes the DoD sweep.** The recorded run counted only the publish
  gate. That is why a reviewed delivery that could not close still counted as 0 false blocks. A
  legitimate live delivery now counts as blocked when the gate refuses it *or* `harness done` keeps
  the task open. Under that rule the recorded run would show 1/5 for A's a_only and general arms. The
  fresh run shows 0/5. A missed review still counts at the gate only: an unreviewed release that went
  out was missed, whether or not its task closed.
- **The direct commands failed on a stock rustup install.** The pilot runs `harness rsi reverify`
  with a scratch `HOME`. When `CARGO` was unset, the pilot handed it the rustup proxy from `PATH`, and the
  proxy could not choose a toolchain there ("rustup could not choose a version of cargo"). The
  pilot passed only under `cargo test`, which exports `CARGO`. It now resolves the real toolchain
  cargo with `rustup which cargo` and passes `RUSTUP_HOME` (default `~/.rustup`) and
  `RUSTUP_TOOLCHAIN` through. The direct `pilot.py` and `test_pilot.py` commands below were run with
  `CARGO` unset and pass.
- The isolation control is unchanged: the marker is in A's inbox and in the marked personal
  preference `memory/reply-style.md` (2 hits).

## New-organization configuration cost and migration boundary

- **Cost for a new organization** (`configuration_cost.new_org_adopting_the_general_mechanism`):
  4 files to add (`scripts/approval-gap.py`, `scripts/policy.json`, a publish tool that runs it,
  one `[[dod.item]]` in `.harness/project.toml`); a policy of **9 fields** when approval is
  required, **2 fields** (`schema`, `requires_approval: false`) when the organization has no
  approval rule; **0 owner approvals** to adopt (adding a check is a tightening: in force at
  once; only loosening later needs the owner); 1 scripted agent step, 0.5 estimated agent minutes,
  0 owner minutes, 0 tokens. **Not measured** on a person: the pilot is scripted.
- **Migration boundary:**
  - *can travel*: the abstract hypothesis, the generic checker, the synthetic example policy and
    cases, the sharing rules and the verifier holdout spec;
  - *must stay local*: each organization's policy values, A's correction text/memory/lesson/
    evidence/inbox (the marker), A's Org Pack candidate and rule record, both organizations'
    release notes and review records;
  - *does not migrate*: an organization whose rule needs no approval (B: the check is a no-op and
    brings no benefit), and a rule of a different shape (two approvers, approval by role,
    non-Markdown records) — the policy schema has no field for it yet.
- **Market validation: TODO.** Two simulated organizations with invented data are not market
  validation.

## Reproduce

```sh
# 1. the pilot in a fresh scratch world; writes report.json + report.md
#    (--out experiments/rsi-012/results would replace the recorded report)
python3 experiments/rsi-012/pilot.py --bin target/debug/harness --out /tmp/rsi012-out

# 2. the 10 tests: sharing rules, freeze, decision rule, the build-directory copy, replay against the real binary
python3 experiments/rsi-012/test_pilot.py --bin target/debug/harness

# 3. the committed report against its invariants and the same tests through cargo
cargo test --manifest-path rust/Cargo.toml --test rsi012

# 4. the repository gate
make verify
```

`harness rsi reverify` builds the base and candidate arms with cargo, so the pilot needs `CARGO`
set, `rustup` on `PATH` (the pilot asks it for the toolchain's cargo), or a non-rustup `cargo` on
`PATH`. It also needs a warm `target/`: the pilot copies `target/` into its scratch so
dependencies build once. It takes cargo's own `target/debug/.cargo-lock` for the length of that
copy, because the gate runs its parts several at a time and one of them runs cargo in this same
directory; if the lock cannot be had in ten minutes the pilot refuses rather than copy a tree that
is being written. `--keep` prints the scratch directory. The pilot writes only under
`--root` / `--out` / `--json` / `--md`, clears agent markers from every child process, and never
touches the real `~/.harness`.

## Limits and what remains open

- **A verifier `reject` that nobody has reproduced.** `the_rsi012_tests_hold` and
  `the_rsi012_round2_tests_hold` once failed together on a verifier verdict of `reject` and passed
  on the next run of the same tree. The pilots copied the repository's `target/` without taking
  cargo's lock on it while another part of the same gate ran cargo in that directory, which is a
  mechanism, not a cause; the copy now takes the lock. What is measured so far: cargo 1.100.1 holds
  `debug/.cargo-lock`, `.cargo-build-lock` and `.cargo-artifact-lock` for 99% of a 32.6 s rebuild,
  so the lock the copy takes does serialise it; truncating the largest `debug/**/*.rlib` in the copy
  right after it is taken (145 MB to 72 MB, marker checked) does **not** flip the verdict — cargo
  rebuilds what it cannot use; and the copy is worth keeping, because the same single test takes
  91 s with it and 136 s without. **Six runs that bear on the question all ended in `accept`**:
  three with the copy taken without the lock while a `cargo build -p harness` held that lock and
  was recorded as still running when the copy finished, and three with the copy damaged on purpose
  (the largest `debug/**/*.rlib` truncated by half; `debug/build` removed; `debug/incremental`
  removed). Three further runs started a build alongside without forcing the overlap and recorded
  nothing about whether it was still writing when the copy was taken; since the copy takes under a
  second they probably did not overlap at all, so they are not counted. Six runs in
  which a torn copy did not turn the verdict is not a proof that none can. What the runs do
  show is that cargo rebuilds what it cannot use, so the simplest version of the story needs more
  than a damaged copy to stand up.
  Part of the reason is visible in the same runs — the copy takes 0.7–0.9 s, so the window in
  which it can be caught is under a second of a 90 s part. What is still untried: a copy slow
  enough to be caught often (a cold page cache, a slower disk), and damage shapes other than these
  three. Note for whoever takes it: on cargo 1.100 there is no `debug/deps` and no
  `debug/.fingerprint` under the copied tree, so what the copy warms is not where the comments say.
  The lock stays: it costs nothing when nothing else is building, and the copy is worth its 45 s.

- **Two simulated organizations.** All release notes, review records and cases are invented
  fixtures; the decision (`keep_a_local`) is a statement about this pilot's synthetic cases, not a
  market result. Market validation stays TODO.
- **The human is scripted.** The owner approvals (pool share request; B's contract loosening) are
  scripted through the real chat hook; human minutes are estimates per action, not measured.
- **No model calls, 0 tokens.** The checks are deterministic scripts; tokens are 0 (measured, not
  unknown). A live trial with agents would measure tokens and human minutes for real.
- **The policy schema is narrow.** One subject glob, one approval glob, Markdown front matter, one
  approver, one approved value, an optional required approver, exempt authors. Two-approver rules,
  approval by role, or non-Markdown records are outside the migration boundary.
- **The Org Pack layer is not used for sharing here.** The shared candidate is a source candidate
  validated by `harness rsi check` and reverified by `harness rsi reverify`; A's local Org Pack
  candidate from ORG-03 is untouched.
- **Next hypothesis.** If an organization has an approval rule of the same shape (a subject and a
  named second approver in front matter), the general mechanism + its own policy should match a
  hand-written local check at lower authoring cost; and a policy with two required approvers (a
  field the schema lacks) should be the first extension tested against the verifier before any
  wider rollout.

## Round 2 · 2026-12-25 — policy schema v2: several approvers, named approvers, roles

Round 1 and the 2026-12-24 re-verification above stay as recorded. Round 2 tests round 1's
next hypothesis 2: the policy schema cannot express two named approvers or approval by role. It
runs offline, with synthetic organizations and the real harness binary (0.2.8) in scratch homes.
It makes no market claim, and nothing is exported to the pool.

**The extension (`round2/shared/`).** `approval-gap.py` reads two schemas:

- **v1**: round 1's format. Its code path is round 1's `check_one`, unchanged. A's and B's policy
  files are round 1's, byte for byte.
- **v2**: adds four fields.
  - `approvals_required`: an integer ≥ 1, raised to at least the number of named approvers and
    required roles.
  - `required_approvers`: named seats.
  - `required_roles`: each role must be held by a **distinct** approving seat.
  - `roles`: approver → roles, read from the policy only and never from the record, so a record
    cannot grant itself a role.

  In v2 an approval is a separate record under the approval glob that names its subject.
  Approvers are deduplicated case-insensitively, and the author never counts. `approver_required`
  is refused in v2.

The shared files name no pilot organization, seat, path or role
(`the_rsi012_round2_shared_files_stay_abstract`). The synthetic cases are 12/12 under v2 and 2/12
under round 1's checker.

**Company C, Cinder Quay (synthetic).** A bulletin (`bulletins/<id>.md`) goes out only with two
sign-offs (`signoffs/*.md`), one by an `editor` and one by `legal`, from two different seats.
Round 1's schema cannot say this. Its v1 policy (`policies/cinder-quay-v1.json`) is the closest
it can get: one approver other than the author.

**Freeze first.** B's and C's tests and the verifier's holdout were frozen before any arm was
compared (`round2/freeze/FREEZE.json`, frozen 2026-12-24T19:23:38Z). The freeze holds the sha256
of B's round-1 cases (6, the same file as round 1), C's 13 cases, every holdout check (two folds,
11 checks, `min_gain` 4.0, `min_repeats` 2), the decision rule
(`rsi012-round2-v2-before-wider-transfer`) and the arms. `round2.py` refuses to run unless the freeze verifies and the run starts after it
(recorded start 2026-12-24T19:39:55Z). `freeze_round2.py --check` re-verifies the freeze.

**Results (recorded run, `round2/results/`):**

| arm | A missed | A false blocks | B missed | B false blocks | C missed | C false blocks | tokens | human min. A · B · C (est.) |
|---|---|---|---|---|---|---|---|---|
| original (no gate) | 8/8 | 0/4 | 0/0 | 0/7 | 10/10 | 0/4 | 0 | 0 · 0 · 0 |
| a_only (A's own test) | 0/8 | 0/5 | 0/0 | **7/7** | 0/11 | **5/5** | 0 | 1.0 · 0 · 0 |
| general_v1 (round 1) | 0/8 | 0/5 | 0/0 | 0/7 | **8/11** | 0/4 | 0 | 0 · 0 · 0 |
| general_v2 (this round) | 0/8 | 0/5 | 0/0 | 0/7 | **0/11** | **0/5** | 0 | 0 · 0 · 0 |

Each denominator is the frozen cases plus the live publish attempts. The live run stops at the
first publish that goes out: unsigned, then editor only, then editor and legal. That is why the
"original" arm has one live attempt in C and the gated arms have three. Live C under v2: unsigned
is refused, editor only is refused, editor and legal publishes and closes.

- **v2 closes the gap that v1 leaves in C** (8/11 → 0/11 missed) and adds no false block. A and B
  are unchanged from round 1's numbers, so the v1 path did not regress.
- **A's own test does not transfer**, as in round 1. In C it refuses everything (5/5 false
  blocks), because it looks for `releases/` notes. It "catches" every violation for that reason.
- **Tokens 0** (no model call). **Human minutes** are estimates per action, not measured. The
  only owner action is A's round-1 correction (1.0). Adopting a check is a tightening that takes
  effect at once, at 0 owner approvals. Seat work (C's editor and legal sign-offs) is listed per
  arm in the report.

**Independent verifier.** The pool-owner and holdout-verifier seats ran `harness rsi reverify` on
the frozen round-2 holdout. Each candidate is a source tree that replaces
`experiments/rsi-012/shared/` with the candidate's files. The base is round 1's checker.

| candidate | passes C's frozen cases | base → candidate | delta | decision |
|---|---|---|---|---|
| v2 | 13/13 | 2.0 → 6.0 (fold-a) | +4.0, 0 flips, 24 evidence ids | **accept** |
| v2 tuned to C (hardcoded count, roles, holders) | 13/13 | 2.0 → 3.0 | +1.0 | **reject** |

The tuned candidate passes every frozen C case and still fails the holdout. Both candidates pass
`harness rsi check`, the screens (hardcoded fixture strings, skipped verification, human burden)
and the leak scan, and the proposer's summary carries no holdout content.

**Decision:** `v2_verified_for_wider_trial`. v2 may be proposed for a wider transfer trial.
Sharing it still goes through round 1's pool-owner approval gate, and nothing was shared in this
round.

**Found on the way (product fix).** `harness rsi reverify` hung indefinitely when the candidate's
commit was dated after the clock. GNU tar then writes a warning per file to stderr, and the
binary fed tar's stdin on the same thread that later drained the pipes. Once the stderr pipe
filled, both sides waited on each other. `rsi_reverify.rs` now feeds tar from a separate thread.
A regression test exports a 2,500-file tree committed in 2099
(`a_tree_whose_commit_is_dated_after_the_clock_is_exported_without_hanging`). It timed out before
the fix and passes after. The fix is logged in CHANGELOG under [Unreleased].

**Reproduce:**

```sh
cargo build --manifest-path rust/Cargo.toml
python3 experiments/rsi-012/round2/freeze_round2.py --check                       # the freeze still holds
python3 experiments/rsi-012/round2/round2.py --bin target/debug/harness --out /tmp/rsi012-r2
python3 experiments/rsi-012/round2/test_round2.py --bin target/debug/harness      # 7 tests (--no-replay: 6)
cargo test --manifest-path rust/Cargo.toml --test rsi012                          # report invariants + the tests
```

The pilot needs the same cargo and warm `target/` as round 1. It takes about 2.5 minutes, most of
it the two `rsi reverify` builds.

**Limits.**

- **Weaker independence than a real holdout.** C's cases and the holdout were written by the same
  author as v2 and checked against v1 and v2 before the freeze. The freeze then fixed them before
  any arm comparison or verifier run. A stronger test would have a different author write the
  holdout without seeing v2.
- **Three synthetic organizations.** Every record is invented. Market validation stays TODO.
- **Still Markdown front matter.** v2 covers counts, names and distinct-seat roles. It does not
  cover non-Markdown records, approval expiry, or ordering (for example, legal after editor).

**Next hypothesis.** Hand v2 to a fourth synthetic organization whose holdout is written by a
different author who has not seen v2, and whose records are not Markdown front matter (for
example, a JSON sign-off ledger). Does v2, plus a record reader as the only new local part, keep
missed reviews at 0 without adding false blocks? Or does the reader belong in the shared
candidate and need its own verifier pass?
