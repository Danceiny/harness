# Replay seeds — [RSI-001] extraction, split and verification

**Outcome:** the pipeline works end to end on **4 seeds in 3 problem groups**: every seed's hidden
acceptance fails on its starting tree and passes on the merged fix, the generator bundle carries no
reference answer, and the catalog validates. This first batch validates the pipeline only — three
problems do not say anything about generalization.

Reproduce from the repository root (scratch home, never the real one):

```sh
export HARNESS_HOME="$(mktemp -d)"
harness rsi seeds --report
harness rsi seeds --blind "$(mktemp -d)"    # generator side: 2 exploration tasks, no fix, no assertions
harness rsi seeds --verify --repo . --target-dir /tmp/rsi-seed-target
```

The same without an install, with the binary built from `rust/`:

```sh
(cd rust && cargo build --locked --bin harness)
HARNESS_HOME="$(mktemp -d)" ./target/debug/harness rsi seeds --verify --repo . --target-dir /tmp/rsi-seed-target
```

## The seed format

Two halves that never meet on the generator side (see [The split](#the-split)):

- `rsi/seeds/<id>.json` — generator-facing card: `start_sha` (full 40-hex), `task.title`,
  `task.description`, `environment` (os, needs, network, build, notes). No fix SHA, no changed paths,
  no assertions, no private logs.
- `rsi/hidden/<id>/reference.json` — verifier-only: `group`, `problem`, `split`, `origin`
  (`history` or `variant`), `variant_of`, `source` (repo, PR, fix commits), `fix_sha`, `merge_sha`,
  `base_tree`, `fix_tree`, `expect` (`base: fail`, `fix: pass`), `acceptance.assertions`.
- `rsi/hidden/<id>/accept.sh` — the hidden acceptance script: `sh accept.sh <path-to-harness-binary>`,
  exit 0 when every assertion holds. Each runs in its own `mktemp -d` with `env -i` for the binary,
  so it never touches the real home or real agent-tool settings.
- `rsi/manifest.json` — splits (`exploration`, `filter`, `holdout`) and groups.
- `rsi/gaps.json` — screened-out candidates with reasons, and the gaps.

`harness rsi seeds` (also `--json` for a machine): validates the catalog — card shape, full SHAs,
fix ≠ start, tree hashes differ, hidden script present and free of machine paths, every seed in
exactly one split, split agrees with the manifest, one problem per group, variants in their
original's group, a holdout problem also has an exploration seed, no unlisted card — then prints
the splits, groups, screened-out candidates and gaps. `--blind <dir>` writes the generator bundle.
`--verify` checks out each seed's start and fix commits as detached scratch worktrees (leased, so
`gc` can reclaim a crashed run), checks each commit's tree equals the recorded `base_tree` /
`fix_tree`, builds `harness` in each with `cargo build --locked --bin harness`, and runs the hidden
acceptance against each binary through the evidence runner: the seed holds only when the start tree
exits non-zero and the fix tree exits 0. Exit code 0 when all verified, 2 when one did not hold.

## The catalog

| Seed | Group (problem) | Split | Start SHA | Source | Fix SHA |
|---|---|---|---|---|---|
| `brief-default-budget-fits-levels` | `brief-default-budget` (`brief-default-budget-too-small`) | exploration | `cb505175c0f8cdbafaeee90572414bfe340c5d3c` | #7 · `2b710a9` | `162aadcca9092aad9f58f93956f3b2da182b0090` |
| `zcode-integrate-timeout-ms` | `zcode-integrate-state` (`zcode-hook-timeout-field-mismatch`) | exploration | `2c27d8375b93e30e556d891034d4d79697599a50` | #10 · `587ebfa` | `709453da52ecbc0a88ff1e1cafcee1bc4052c805` |
| `report-pyramid-defaults` | `report-pyramid-defaults` (`report-lint-defaults-too-loose`) | exploration | `709453da52ecbc0a88ff1e1cafcee1bc4052c805` | #12 · `d9cf502` | `e66e2def5b7b4e5cf551d6bc31a76932d70b0f17` |
| `brief-resume-budget-fits-levels` | `brief-default-budget` (`brief-default-budget-too-small`) | holdout | `cb505175c0f8cdbafaeee90572414bfe340c5d3c` | #7 · `2b710a9` (variant) | `162aadcca9092aad9f58f93956f3b2da182b0090` |

Base tree / fix tree pairs (40-hex, checked by `--verify`): `127186a3…` → `a2a64c2b…` (#7),
`0e5a8fac…` → `148a24e6…` (#10), `148a24e6…` → `240ee3bf…` (#12).

Common environment: any POSIX, rust 1.85+, git, no network;
`cd rust && cargo build --locked --bin harness`; scratch `HOME`, `HARNESS_HOME`, `TMPDIR`.

### Verified: start tree fails, fix tree passes

Run through the real CLI on 2026-12-20 (macOS arm64, cargo 1.96.0, git 2.54.0), `HARNESS_HOME` a
scratch directory under `/tmp`, `--target-dir` warm:

| Seed | Start tree | Fix tree | Verdict |
|---|---|---|---|
| `brief-default-budget-fits-levels` | exit 1, 4.1s, `E-20261220-981268` | exit 0, 1.1s, `E-20261220-5dd98f` | verified |
| `zcode-integrate-timeout-ms` | exit 1, 2.9s, `E-20261220-d9394f` | exit 0, 4.1s, `E-20261220-20e1b5` | verified |
| `report-pyramid-defaults` | exit 1, 0.7s, `E-20261220-79707b` | exit 0, 0.5s, `E-20261220-280d4b` | verified |
| `brief-resume-budget-fits-levels` | exit 1, 1.1s, `E-20261220-46dc20` | exit 0, 1.0s, `E-20261220-3f06c8` | verified |

`rsi seeds --verify: 4 of 4 seed(s) verified (base fails, fix passes)`; the whole command took 64.8s
wall with a warm cargo target directory (with an empty target directory every one of the eight
trees compiles its dependencies; that cold time was not measured here). Durations above are the
recorded acceptance runs, not the builds; build time is not in them. The evidence ids live in the
scratch home they were recorded in; re-running the command records its own.

### Amended 2026-12-24: the ZCode seed's policy label

`rsi/hidden/zcode-integrate-timeout-ms/accept.sh` asserted the `doctor` line
`ZCode [enforced]: wired in (user)` as it was frozen on 2026-12-20. Commit `2b7097b` ("Lower ZCode
to documented until a live session is recorded here") rewrote that line — and the matching sentence
in `reference.json`, and the bullet below — to `ZCode [documented]: wired in (user)`, to follow
main. That broke the seed against its own reference fix: the fixing tree `709453da52ec` prints
`[enforced]`, so from then on `--verify` reported **3 of 4** ("the hidden acceptance failed on the
fixing tree 709453da52ec"), which nothing noticed because no gate runs `--verify`.

Amended on 2026-12-24 (main `ec499cd`, harness 0.2.8): the assertion now matches a `doctor` line
holding both `ZCode` and `wired in (user)`, with no bracketed level. The seed is about the hook
timeout being read in the right field so a wired ZCode counts as wired — not about the policy level
main lowered later. Both texts stay visible: the original and the reason are recorded under
`amendments` in `rsi/hidden/zcode-integrate-timeout-ms/reference.json`.

Re-verified the same day against a `git clone --local` copy of `ec499cd` (Linux x86_64, warm
`--target-dir`): `--only zcode-integrate-timeout-ms` → base exit 1 (1.6s, `E-20261224-5c170d`),
fix exit 0 (1.7s, `E-20261224-a38386`), `1 of 1 seed(s) verified`; then all four seeds,
`4 of 4 seed(s) verified` (this seed: base exit 1, 1.6s, `E-20261224-524263`; fix exit 0, 1.8s,
`E-20261224-8af361`). The amended script also passes against the current binary
(`sh rsi/hidden/zcode-integrate-timeout-ms/accept.sh <binary>`, 6 assertions, exit 0), where the
line reads `[documented]`. The 2026-12-20 record above is unchanged.

A hidden acceptance describes a historical tree. When main's wording changes, amend the assertion
to check the fact the seed is about — never to follow main's new text.

### Editing a hidden acceptance

Changing any `rsi/hidden/*/accept.sh` (or its assertions in `reference.json`) means re-running that
seed's verification, because a script that follows main silently stops describing its own trees:

```sh
export HARNESS_HOME="$(mktemp -d)"
harness rsi seeds --verify --only <seed-id> --repo <local-clone> --target-dir /tmp/rsi-seed-target
```

Expect `base=exit 1 … fix=exit 0 … verified`; exit 2 and "the hidden acceptance failed on the
fixing tree" means the edit no longer matches the reference fix. `make verify` deliberately does
**not** run this (two cargo builds per seed is minutes, not a gate): it is a per-edit and periodic
step, and its result — date, exit codes, evidence ids — is recorded in this file, as above. Use a
`git clone --local` copy as `--repo`, never the working checkout, so the scratch worktrees are
nowhere near uncommitted work; keep `--target-dir` warm.

### What each hidden acceptance asserts

- **`brief-default-budget-fits-levels`**: a task in hand, default settings: `harness brief` exits
  0 and contains `Task in hand:`, the Method line, and
  ``Done is `harness done`, never a sentence.``. Start tree (budget 1500) drops both tail lines.
- **`brief-resume-budget-fits-levels`** (variant, holdout): the same problem through
  `harness brief --source resume`, where one more line sits above the task.
- **`zcode-integrate-timeout-ms`**: `harness integrate zcode --scope user` writes
  `~/.zcode/cli/config.json`; `harness doctor` then reports ZCode `wired in (user)` — whatever
  policy level stands in brackets, see the amendment above — and not `out of date (user)`; a second
  integrate exits 0, reports `config.json` up to date, and leaves the file byte for byte.
- **`report-pyramid-defaults`**: `harness report lint -` refuses six bold points (`keep at most 5`),
  a 210-character conclusion (`conclusion must fit in 200`) and a 700-character prose paragraph
  (`a layer is at most 600`), accepts a 700-character list layer, and `harness report --for engineer`
  states conclusion 200 and highlights 5.

## The split

- **exploration** (3): `brief-default-budget-fits-levels`, `zcode-integrate-timeout-ms`,
  `report-pyramid-defaults` — the seeds a candidate patch may be developed and measured on.
- **filter** (0): a held-aside replay subset is not defined yet; screened-out candidates are
  recorded as screened records in `rsi/gaps.json`, not as replay seeds. See gaps.
- **holdout** (1): `brief-resume-budget-fits-levels` — same problem group as
  `brief-default-budget-fits-levels`, a different input path (resume). It is what a verifier scores
  after a candidate is proposed; the generator's bundle never contains it.

Groups put variants of one problem together: `brief-default-budget` holds both the plain brief seed
(exploration) and the resumed-brief variant (holdout); `zcode-integrate-state` and
`report-pyramid-defaults` each hold one seed. The validator refuses a variant whose original is in
another group, a problem spread over two groups, and a holdout seed whose problem has no exploration
seed.

### Screened out (with reasons)

| Candidate | Source | Reason |
|---|---|---|
| `notify-desktop-osascript` | #13 · `d046715` | Not reproducible non-interactively on this machine: the pre-fix `examples/notify-desktop.sh` exited 0 with real `/usr/bin/osascript` for a title ending in Chinese text, so no independent check separates base from fix; the failure needs the macOS notification daemon. |
| `org-docs-only` | #39 · `15d3815` | Documentation only (plus a dsh note string and test-marker cleanup); no user-visible fix with a failing-before / passing-after behavioural assertion. |
| `zcode-changelog-only` | #10 · `3349424` | CHANGELOG only; part of the zcode seed's PR, not a seed on its own. |

## The split and how the generator is kept blind

The rule and the two directories are stated in [`hidden/README.md`](hidden/README.md). What is
enforced by code and tests:

- **Files**: a generator is given only the output of `harness rsi seeds --blind <dir>` — opaque ids
  (`rsi-<8 hex>`, a hash of seed id and fix, so not the seed's own id), start SHA, task title and
  description, environment. Nothing under `rsi/hidden/` is copied.
- **Leak check before writing**: `rsi_seeds::leak_problems` scans the exact JSON text about to be
  written against every seed's reference: any fix/merge SHA, fix commit, tree hash, an original seed
  id or the seed a variant is of, the hidden script name, any hidden assertion sentence (12+
  characters, case-insensitive), the string `hidden/`, a forbidden field name (`fix_sha`, `diff`,
  `patch`, `assertions`, `source`, …) and private log markers (`/Users/`, `/home/`,
  `.claude/projects`, `HARNESS_HOME=`) refuse the bundle. Every task file **and the bundle
  manifest** go through it: a task's own `start_sha` is allowed (the generator has to export that
  tree), and for the manifest, which covers several tasks, every start SHA the bundle carries.
- **No bundle is its own answer key**: the history is a chain, so one seed's fix commit is the next
  seed's start. Two such seeds in one bundle would hand the generator the fix as a diff between the
  two exported starting trees — no reference diff needed. `write_blind` refuses a bundle in which
  one task's start SHA is another task's fix or merge SHA, naming both seeds, and `blind_bundle`
  holds the later task back rather than write it: the seed whose answer it would have leaked stays,
  the one that starts at that answer is dropped. The bundle's `manifest.json` and `README.md` say
  how many tasks were held back, never which. This is why the exploration bundle writes 2 tasks for
  3 exploration seeds: `report-pyramid-defaults` starts at `zcode-integrate-timeout-ms`'s fix. To
  replay the held-back seed blind, write it in a bundle of its own.
- **Card validation**: `rsi/seeds/<id>.json` may not carry an answer field or a private marker, and
  its task description may not repeat a hidden assertion or name a fix commit; a hidden script may
  not name an absolute home.
- **Starting tree**: `start/<blind-id>.sh <repo> <workdir>` runs `git archive <start_sha> | tar -x`,
  giving a tree with no `.git` and no later commits. A clone of the full history would hand the
  generator the fix; the bundle README and `hidden/README.md` say so.
- **Tests**: `rsi_seeds::tests` cover every refusal above (answer field, private marker, short SHA,
  start = fix, missing hidden script, script naming a home, split disagreeing with the manifest,
  variant in another group, problem in two groups, variant group not declared, unlisted card,
  holdout problem with no exploration seed, description repeating an assertion or naming a commit),
  the blind bundle's contents (no holdout, no ids, no fix/tree hashes, no assertions, start scripts
  export the start SHA), the leak check catching each kind of answer, and the hold-back: a task
  that starts at another bundled task's answer is named by `answer_conflicts` and left out of the
  bundle (`rust/tests/rsi_seeds.rs` checks it on the shipped catalog, where the ZCode fix SHA is
  then in no file of the bundle).

**Not enforced**: sandboxing the generator. Anyone with the repository clone or network can read
later commits. True isolation needs the generator to run against the exported start tree alone,
with no network and no git history.

## Gaps

Recorded in `rsi/gaps.json`; summary:

1. **Sample size** — 4 seeds, 3 problems. No generalization claim from three problems.
2. **Holdout** — one seed, and it is a variant of an exploration seed; no independent problem held
   out; no rotation yet.
3. **Filter split** — no replay seed in a filter split; screened-out candidates are records with
   reasons, not replayable seeds.
4. **Isolation** — enforced at the file/manifest level, not by sandboxing the generator.
5. **Environment** — verified on macOS arm64 only; `--verify` needs the Rust toolchain and a warm
   cargo cache or network; Linux CI has not run it.
6. **PR → problem** — #12 also changes the stop gate (lint on every stop, stall rule); one seed
   extracted (report defaults), the stop-gate change is left for a later seed.
7. **Intake** — candidates were picked by reading `git log --first-parent` by hand; reasons for
   screened-out candidates are recorded after the fact.
8. **Assertion strength** — several hidden assertions match exact message text (`keep at most 5`,
   `a layer is at most 600`); a hard-coded patch could satisfy them. Independent review (#21) must
   vary inputs and add behavioural checks.
9. **Chained starts** (2026-12-24) — one exploration seed starts at another's fix, so the
   exploration bundle carries 2 of 3 tasks; replaying all three blind needs more than one bundle,
   and the next seeds should be picked so that a seed's start is not another seed's answer.
10. **Verification is not gated** (2026-12-24) — `make verify` validates the catalog and the bundle
    but never runs `--verify`, which is how the ZCode assertion stayed broken for ~200 merges. The
    per-edit and periodic step is in [Editing a hidden acceptance](#editing-a-hidden-acceptance);
    a cheap gate (for example one seed per run on a warm target) is still missing.

## Extending to 30

1. **Intake** — list merged PRs (`git log --first-parent`), for each fix commit take the first
   parent as `start_sha` and the merge/fix as `fix_sha`; record a reason for every candidate that is
   screened out (docs only, not reproducible, no observable assertion).
2. **Write the two halves** — the card in `rsi/seeds/<id>.json` (start SHA, task title and
   description in behaviour terms, environment), the reference in `rsi/hidden/<id>/reference.json`
   (group, problem, split, origin, fix/merge SHAs, fix commits, `git rev-parse <sha>^{tree}` for
   base and fix, assertions), and `rsi/hidden/<id>/accept.sh` that exits non-zero on the start tree
   and zero on the fix (a scratch-home shell script, or a `cargo test` filter when it runs fast).
3. **Group variants** — every variant of one problem shares `group` and `problem` and sets
   `origin: "variant"` + `variant_of`; put at least one seed of every problem in exploration; hold
   out a whole other problem once there are enough (do not hold out only sibling variants).
4. **Register** — add the id to `exploration` / `filter` / `holdout` and the group in
   `rsi/manifest.json`; add gaps to `rsi/gaps.json`.
5. **Validate and verify** — `harness rsi seeds --report`, then `harness rsi seeds --verify --repo .`
   (all 30; `--only <id>` for one); keep `--target-dir` warm so the eight builds per seed reuse
   dependencies. The build is per seed and tree; at ~1 min per seed with a warm target, 30 seeds
   is ~30 minutes and can run in parallel by split with separate target dirs.
6. **Batch size** — aim for ~20 exploration, ~4 filter, ~6 holdout across ≥10 problems; the
   validator enforces the split rules, the leak check and the grouping, so the gate is the check.

## 实耗 (actual consumption)

Worker session 2026-12-20 22:49 +04 → 2026-12-21 ~04:15 +04 (the model API returned 502 once and
the turn resumed at 02:31; work continued from the uncommitted tree). Human intervention: none
after dispatch. `rsi seeds --verify` on the four shipped seeds: 64.8s wall with a warm target
(about 4–6 minutes cold). Token and cost: not instrumented in this batch — see #17.

## 下一条假设 (next hypothesis)

A merged PR of this repository yields two or more independent seeds only when it changes two
observable behaviours (like #12); the intake step should split per observable behaviour and
screen out candidates without a non-interactive failing-before/passing-after check before writing
any card. Extending from 4 to 30 seeds will mostly fail at step 2 (finding an independent
acceptance command that does not hard-code the fix's message) rather than at extraction — measure
how many merged PRs survive screening per 10 candidates.
