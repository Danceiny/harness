# Replay seeds — [RSI-001] extraction, split and verification

**Outcome:** the pipeline works end to end on **13 seeds in 12 problem groups**: every seed's hidden
acceptance fails on its starting tree and passes on the merged fix, the generator bundle carries no
reference answer, and the catalog validates. Twelve problems is still a small sample; nothing here
claims generalization.

Round 1 wrote the first four seeds (three problems). Round 3 screened the next ten candidates from
this repository's own merged history and kept nine — see
[Round 3](#round-3-2026-12-25-nine-more-seeds-and-what-an-acceptance-may-measure). Round 2's seven
seeds live in pull request #309, which is open and conflicted against `main`; they are **not** in
this catalog, and its numbers will add to these when it lands.

Reproduce from the repository root (scratch home, never the real one):

```sh
export HARNESS_HOME="$(mktemp -d)"
harness rsi seeds --report
harness rsi seeds --blind "$(mktemp -d)"    # generator side: 11 exploration tasks, no fix, no assertions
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
| `auth-home-variable-authority` | `authority-through-the-variable` (`authority-named-through-the-home-variable-is-not-guarded`) | exploration | `e9b8b176d258841540ff0aa324d42813970637df` | #298 · `fd62d7e` | `47c0d13003d79879d50a7e655ce25af06b4ed5dd` |
| `evidence-altered-after-record` | `evidence-seal` (`evidence-changed-after-it-was-recorded-still-counts`) | exploration | `829a44c487b2b92d4ced27dd7966ac9d569b09ca` | #248 · `4e10ff6` | `615cf3b447256c97fde07cd09dba2a078f91b9ed` |
| `dod-attest-needs-a-checkable-run` | `attest-evidence` (`an-agents-word-closes-an-acceptance-item`) | exploration | `48863bcebff4faa580fe45ece48c243117546aaf` | #244 · `ff614d9` | `3cc6a417d409417f86446d985e95764ee366125e` |
| `connector-asks-as-the-command-line-does` | `connector-scenarios` (`connector-tools-are-not-asked-about-what-the-command-line-is`) | exploration | `d2daa84b2b5e5477c0fec6460553d9e4317bbe8d` | #241 · `9b389fe` | `f0aad59de82ccb185653b062fce5524cf9e3881c` |
| `protected-push-needs-a-verified-commit` | `protected-push` (`a-push-to-a-protected-branch-needs-no-verified-commit`) | exploration | `11f14502fe8ab7535e497511f0afd74f88dd9f3a` | #314 · `73adc15` | `2f5b21dff965b04bb8d7741a1fd26eed41cf5c6f` |
| `git-read-leaves-the-index-alone` | `git-reads-take-no-lock` (`reading-a-checkout-rewrites-its-git-index`) | exploration | `8cbf746186cb41fe0b069da8084c061c57bccf68` | #311 · `7405905` | `385b4b2893dac4b0699d8230fdb2165e423d6486` |
| `disk-watermark-and-existing-cargo` | `disk-budget` (`a-fixed-disk-floor-and-an-unmeasured-build-tree`) | exploration | `eb83c88218b0f54ba88865cef31f616b499a11dc` | #226 · `a33878f`+7 | `e57a6a61633996e709e957c3386399c00de2ab29` |
| `engineer-approval-survives-the-project` | `operation-approvals-add-up` (`a-repository-entry-lifts-an-approval-the-engineer-asked-for`) | exploration | `dcd4b914341bc87f32c3de22680652fbc0b892c6` | #276 · `297d204` | `4d0a5a300fc97cece94caf692646596620b34778` |
| `core-change-owes-its-call-chain` | `core-call-chain` (`a-change-on-a-request-path-owes-no-call-chain`) | exploration | `1ac20a132da17d0502d5107e1f098d90d9a6fb1c` | #187 · `1d94311` | `6fcd9986d76bba25fce84c087945cb530139de71` |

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

### Round 3 (2026-12-25): nine more seeds, and what an acceptance may measure

Ten candidates were taken by walking `git log --first-parent` from `main` backwards and keeping the
first ten merges that claim a user-visible fix and are not already in the catalog. **Nine became
seeds; one was screened out**, its reason in `rsi/gaps.json`. Every acceptance was classified —
before it was run — as measuring **behaviour** (an exit code, a file's bytes, the shape or the ids of
what was written) or its **environment** (an absolute path, a byte budget, a wall clock, a sentence
this repository may reword). The round's hypothesis was that environment-measuring acceptances fail
or need rewriting at a markedly higher rate.

| # | Candidate | Source | Measures | Drafts | Outcome |
|---|---|---|---|---|---|
| 1 | `auth-home-variable-authority` | #298 · `fd62d7e` | behaviour | 1 | **seed** — hook exit codes on four spellings of the authority path, plus the guarded file's bytes |
| 2 | `evidence-altered-after-record` | #248 · `4e10ff6` | behaviour | 1 | **seed** — `evidence show` exits 0 as recorded and non-zero after a kept log is appended to, while the record stays listed |
| 3 | `dod-attest-needs-a-checkable-run` | #244 · `ff614d9` | behaviour | 1 | **seed** — `dod attest` exit codes for words, for a bare link, and for the id of a run that passed |
| 4 | `connector-asks-as-the-command-line-does` | #241 · `9b389fe` | behaviour | 1 | **seed** — the pre-tool hook's exit code on six connector calls, four stopped and two through |
| 5 | `protected-push-needs-a-verified-commit` | #314 · `73adc15` | behaviour | 1 | **seed** — the hook's exit code on five push spellings, and on the exact push once the commit has a verification run |
| 6 | `git-read-leaves-the-index-alone` | #311 · `7405905` | behaviour | 1 | **seed** — the bytes of the checkout's git index across one harness command, with the command's own work as the control |
| 7 | `disk-watermark-and-existing-cargo` | #226 · `a33878f`+7 | **environment** | 1 | **seed** — the shape of what `resource disk` wrote, plus the doctor line about disk: a sentence about the filesystem the run is on |
| 8 | `engineer-approval-survives-the-project` | #276 · `297d204` | behaviour | 1 | **seed** — `harness x` exit code and the file the operation's command would have written |
| 9 | `core-change-owes-its-call-chain` | #187 · `1d94311` | behaviour | **2** | **seed**, rewritten once — the first draft's control switched the item off in the project file, which the accepted contract governs, so it failed on its own reference fix |
| 10 | `operation-approval-in-the-contract` | #281 · `664e3c9` | — (none written) | 0 | **screened out** — the behaviour needs an accepted contract that already carries the operation, and accepting is the human's act at a terminal |

**Pass rate by what the acceptance measures.** Behaviour: 8 written, 7 held on the first draft
(88%), 1 rewritten, 8 of 8 kept. Environment: 1 written, 1 held on the first draft (100%), 1 of 1
kept. Candidate 10 is in neither class: no command separated its two trees, so no acceptance was
written. Screening rate for the round: **9 of 10**.

**The hypothesis did not hold.** On this sample an environment-measuring acceptance did not fail
more often — it failed less, having a sample of one — and the one rewrite was a behaviour-measuring
script whose *control* assertion depended on configuration the accepted contract governs, not on
wording or on a budget. To test it rather than count a sample of one, five of the kept seeds were
also given an **environment-measuring twin**: the same fix asserted through the exact words harness
printed, instead of through exit codes and file bytes.

| Twin (same fix, asserted through its wording) | Its base tree | Its fix tree | Current `main` |
|---|---|---|---|
| the refusal about the engineer's authority (#298) | not ok | ok | ok |
| the reason a connector message is stopped (#241) | not ok | ok | ok |
| the refusal about evidence nobody can check (#244) | not ok | ok | ok |
| the words an operation on a red line is stopped with (#276) | not ok | ok | ok |
| the doctor sentence about disk capacity (#226) | not ok | ok | ok |

All five twins separate their own base tree from their own fix tree, and all five still hold against
`main`. So does every one of the nine shipped acceptances, and all four of round 1's. At a horizon of
twenty to fifty merges — which is all these candidates are from `main` — wording is not measurably
more fragile than behaviour. The only measured breakage of that kind is still round 1's ZCode
assertion, which named a bracketed policy level and broke about two hundred merges later (see
[the amendment](#amended-2026-12-24-the-zcode-seeds-policy-label)), together with round 2's rewritten
brief acceptance, which used fixed character budgets where the output prints scratch paths. Both were
about a **quantity or a label belonging to the run's surroundings**, not about wording as such.

**What actually bound this round** was neither extraction nor wording: it was **whether the starting
state a fix needs can be arranged offline and without a human**. That is the whole of candidate 10's
screening reason and the cause of candidate 9's rewrite. Before writing a card, run the candidate
command against both trees; if the state the check needs is the human's to give — an accepted
contract, a terminal, a device — screen it out and say so.

#### The rule for the next contributor

1. **Assert what the command line produces and the script can arrange**: an exit code, a file's
   bytes, which ids were listed, the shape of what was written. Those are the first choice, and eight
   of this round's nine are made of them.
2. **Wording and fixed numbers are a dated claim, not a forbidden one.** Where the fact the seed is
   about can only be stated in the product's own words, assert the narrowest invariant part of it —
   and when `main` rewords it, amend the assertion to the fact, never to `main`'s new text.
3. **Classify every acceptance by its weakest assertion** and write the class into
   `reference.json` (`measures`, `measures_note`). One sentence about the machine makes the whole
   script a dated claim, as seed 7 is.
4. **Probe before you write.** One command against both trees tells you whether the difference is on
   the command line at all, and whether the starting state is yours to arrange.
5. **Never trust a base/fix verdict until the two binaries differ.** Building both trees from
   `git archive` exports into one shared cargo target directory makes cargo call the second tree
   fresh and leave the first tree's binary in place: the two binaries come out byte-identical and
   every acceptance appears to "fail on its own fix". That nearly screened out seeds 1 and 2.
   `harness rsi seeds --verify` is not affected — it exports with `git worktree`, whose files carry
   the current time — but anyone building trees by hand must `touch` the export and compare the
   digests.

### Verified 2026-12-25: the whole catalog, 13 of 13

`harness rsi seeds --verify --repo <clone> --target-dir <warm>`, the clone a `git clone` copy of
this branch, on Linux x86_64 (cargo 1.100.1, git 2.43.0), `HARNESS_HOME` a scratch directory:
**13 of 13 seed(s) verified (base fails, fix passes)**, 12m56s wall for 26 builds and 26 acceptance
runs.

| Seed | Start tree | Fix tree | Verdict |
|---|---|---|---|
| `brief-default-budget-fits-levels` | exit 1, 0.3s, `E-20261225-2fd95a` | exit 0, 0.3s, `E-20261225-02f352` | verified |
| `zcode-integrate-timeout-ms` | exit 1, 1.0s, `E-20261225-de33ba` | exit 0, 1.3s, `E-20261225-e4d047` | verified |
| `report-pyramid-defaults` | exit 1, 0.2s, `E-20261225-873b55` | exit 0, 0.2s, `E-20261225-9ec5e4` | verified |
| `auth-home-variable-authority` | exit 1, 0.4s, `E-20261225-a34590` | exit 0, 0.2s, `E-20261225-b3d506` | verified |
| `evidence-altered-after-record` | exit 1, 1.4s, `E-20261225-af66bc` | exit 0, 1.4s, `E-20261225-34be35` | verified |
| `dod-attest-needs-a-checkable-run` | exit 1, 0.3s, `E-20261225-acad5a` | exit 0, 0.4s, `E-20261225-e7af71` | verified |
| `connector-asks-as-the-command-line-does` | exit 1, 0.2s, `E-20261225-b260b3` | exit 0, 0.4s, `E-20261225-050837` | verified |
| `protected-push-needs-a-verified-commit` | exit 1, 0.7s, `E-20261225-e09474` | exit 0, 1.0s, `E-20261225-b8a893` | verified |
| `git-read-leaves-the-index-alone` | exit 1, 0.2s, `E-20261225-20ec7f` | exit 0, 0.2s, `E-20261225-e526a8` | verified |
| `disk-watermark-and-existing-cargo` | exit 1, 0.1s, `E-20261225-fdf4ea` | exit 0, 0.1s, `E-20261225-04e12b` | verified |
| `engineer-approval-survives-the-project` | exit 1, 0.3s, `E-20261225-8bcf1f` | exit 0, 0.2s, `E-20261225-1d7405` | verified |
| `core-change-owes-its-call-chain` | exit 1, 0.7s, `E-20261225-490b79` | exit 0, 0.8s, `E-20261225-833918` | verified |
| `brief-resume-budget-fits-levels` (holdout) | exit 1, 0.3s, `E-20261225-ff179d` | exit 0, 0.3s, `E-20261225-eb45be` | verified |

The durations are the recorded acceptance runs, not the builds. The evidence ids live in the scratch
home they were recorded in; re-running the command records its own. Each of the nine new seeds was
also run by hand against its two trees as it was written, and all thirteen acceptances were run
against the binary built from `main` — all thirteen still hold there.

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
- **`auth-home-variable-authority`**: `harness hook pre-tool` refuses a Bash write to `auth.json`,
  `policy.toml`, `engineer.toml` and `secret-leases.json` named through `$HARNESS_HOME`, leaves the
  authority file byte for byte, and still allows a write to a note under the same home.
- **`evidence-altered-after-record`**: `harness prove` records two runs; `harness evidence show`
  exits 0 on one as recorded, non-zero after a line is appended to its kept log, the altered run is
  still listed, and the untouched one still exits 0.
- **`dod-attest-needs-a-checkable-run`**: `harness dod attest` exits non-zero for words alone and for
  a bare link, and exits 0 for the id of a run that passed — which also shows the refusals left the
  item open.
- **`connector-asks-as-the-command-line-does`**: the pre-tool hook stops four connector calls (a
  message whose recipient sits inside a nested object, a reply, a pull-request merge, a merge-request
  merge) and lets two through (reading messages, opening a pull request).
- **`protected-push-needs-a-verified-commit`**: with a verification gate stated, the hook stops
  `git push origin main`, a bare `git push` and `git push origin HEAD:main`, lets a topic branch and
  a dry run through, and lets the exact push through once `harness verify` has passed on that commit.
- **`git-read-leaves-the-index-alone`**: with a tracked file's recorded stat stale, a `harness prove`
  run leaves `.git/index` byte for byte, still records its run, and git still reports what changed
  and still commits.
- **`disk-watermark-and-existing-cargo`**: `harness resource disk --path <a Cargo tree>` lists it as
  unmanaged and observed only and measures its `deps` and `incremental` trees apart, and the
  `harness doctor` line about disk names the capacity it judges against. The last of those is a
  sentence about the machine — see [Round 3](#round-3-2026-12-25-nine-more-seeds-and-what-an-acceptance-may-measure).
- **`engineer-approval-survives-the-project`**: an operation the engineer marked does not run when
  the repository declares one of the same name — non-zero, and nothing its command would have written
  is there — while an operation nobody marked runs and writes its file.
- **`core-change-owes-its-call-chain`**: with a `[core]` path stated, a task that changed nothing
  there owes no chain; after a change under it `harness dod check --json` lists a `chain` item,
  `harness done` does not close the task, and `harness chain` exits non-zero with nothing recorded.

## The split

- **exploration** (12): round 1's `brief-default-budget-fits-levels`, `zcode-integrate-timeout-ms`
  and `report-pyramid-defaults`, and round 3's nine (`auth-home-variable-authority`,
  `evidence-altered-after-record`, `dod-attest-needs-a-checkable-run`,
  `connector-asks-as-the-command-line-does`, `protected-push-needs-a-verified-commit`,
  `git-read-leaves-the-index-alone`, `disk-watermark-and-existing-cargo`,
  `engineer-approval-survives-the-project`, `core-change-owes-its-call-chain`) — the seeds a
  candidate patch may be developed and measured on.
- **filter** (0): a held-aside replay subset is not defined yet; screened-out candidates are
  recorded as screened records in `rsi/gaps.json`, not as replay seeds. See gaps.
- **holdout** (1): `brief-resume-budget-fits-levels` — same problem group as
  `brief-default-budget-fits-levels`, a different input path (resume). It is what a verifier scores
  after a candidate is proposed; the generator's bundle never contains it.

Groups put variants of one problem together: `brief-default-budget` holds both the plain brief seed
(exploration) and the resumed-brief variant (holdout); the other eleven groups hold one seed each.
The validator refuses a variant whose original is in another group, a problem spread over two groups,
and a holdout seed whose problem has no exploration seed. Round 3 added no holdout for that last
rule: eleven of the twelve problems are learned on and only one is held out, as a variant. An
independent held-out problem waits on the validator change in pull request #309.

### Screened out (with reasons)

| Candidate | Source | Reason |
|---|---|---|
| `notify-desktop-osascript` | #13 · `d046715` | Not reproducible non-interactively on this machine: the pre-fix `examples/notify-desktop.sh` exited 0 with real `/usr/bin/osascript` for a title ending in Chinese text, so no independent check separates base from fix; the failure needs the macOS notification daemon. |
| `org-docs-only` | #39 · `15d3815` | Documentation only (plus a dsh note string and test-marker cleanup); no user-visible fix with a failing-before / passing-after behavioural assertion. |
| `zcode-changelog-only` | #10 · `3349424` | CHANGELOG only; part of the zcode seed's PR, not a seed on its own. |
| `operation-approval-in-the-contract` | #281 · `664e3c9` | The starting state cannot be arranged without a human. The fix makes `[tools.<name>]` part of the accepted contract, so dropping an operation's `scenario` becomes a weakening you are asked about — visible only once a contract that already carries the operation has been accepted. `harness init --accept` is the human's act at a terminal and exits 4 in a non-interactive runner, and the first-sight record is written only when `harness init` creates the project file, before the operation is declared. Measured on both trees and on `main`: `harness x wipe-cache` exits 3 while the live project file states the scenario and 0 once the line is removed — the same on all three, so nothing separates base from fix. |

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

1. **Sample size** — 13 seeds, 12 problems. Round 3 kept 9 of 10 candidates; with round 1 that is
   13 seeds from 14 candidates whose acceptance was attempted, 17 counting the four screened out.
   Twelve problems is still small, and no generalization is claimed from it.
2. **Holdout** — one seed, and it is a variant of an exploration seed; no independent problem held
   out; no rotation yet. Round 3 added nine exploration seeds and no holdout, because the validator
   on this branch refuses a holdout seed whose problem has no exploration seed.
3. **Filter split** — no replay seed in a filter split; screened-out candidates are records with
   reasons, not replayable seeds.
4. **Isolation** — enforced at the file/manifest level, not by sandboxing the generator.
5. **Environment** — round 1 verified on macOS arm64, round 3 on Linux x86_64 (cargo 1.100.1, git
   2.43.0); macOS has not been re-run since round 1. `--verify` needs the Rust toolchain and a warm
   cargo cache or network; Linux CI still does not run it.
6. **PR → problem** — #12 also changes the stop gate (lint on every stop, stall rule); one seed
   extracted (report defaults), the stop-gate change is left for a later seed.
7. **Intake** — candidates were picked by reading `git log --first-parent` by hand; reasons for
   screened-out candidates are recorded after the fact.
8. **Assertion strength** — several hidden assertions match exact message text (`keep at most 5`,
   `a layer is at most 600`); a hard-coded patch could satisfy them. Independent review (#21) must
   vary inputs and add behavioural checks. Round 3 measured this rather than asserting it: eight of
   its nine acceptances assert exit codes, bytes, ids or the shape of what was written, one also
   asserts a sentence about the machine, and all of them — plus wording-only twins of five — still
   hold against `main`.
9. **Chained starts** (2026-12-24) — one exploration seed starts at another's fix, so the
   exploration bundle carries 2 of 3 tasks; replaying all three blind needs more than one bundle,
   and the next seeds should be picked so that a seed's start is not another seed's answer.
10. **Verification is not gated** (2026-12-24) — `make verify` validates the catalog and the bundle
    but never runs `--verify`, which is how the ZCode assertion stayed broken for ~200 merges. The
    per-edit and periodic step is in [Editing a hidden acceptance](#editing-a-hidden-acceptance);
    a cheap gate (for example one seed per run on a warm target) is still missing.
11. **Measurement hazard** (2026-12-25) — building a seed's base and fix trees from `git archive`
    exports into one shared cargo target directory leaves the two binaries byte-identical, and every
    acceptance then appears to fail on its own fix. `--verify` is not affected (it uses
    `git worktree`); a check that refuses a run whose two binaries have the same digest would close
    it for good.
12. **State the check can arrange** (2026-12-25) — nothing in the catalog exercises a fix that lives
    behind the human's acceptance of a contract, because a non-interactive script cannot give that
    acceptance. One candidate was screened out for it and one acceptance had to be rewritten.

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
   At round 3's measured rate (9 seeds per 10 candidates), the seventeen seeds still missing need
   about nineteen candidates; the budget that matters is acceptance scripts written, not merges read.
   Before writing a card, probe both trees with one command, and read
   [the rule for the next contributor](#the-rule-for-the-next-contributor).

## 实耗 (actual consumption)

Worker session 2026-12-20 22:49 +04 → 2026-12-21 ~04:15 +04 (the model API returned 502 once and
the turn resumed at 02:31; work continued from the uncommitted tree). Human intervention: none
after dispatch. `rsi seeds --verify` on the four shipped seeds: 64.8s wall with a warm target
(about 4–6 minutes cold). Token and cost: not instrumented in this batch — see #17.

Round 3, 2026-12-25 (Linux x86_64 container, 4 cores): one session, no human intervention after
dispatch, no paid model call. Builds, all `cargo build --locked --bin harness` on a warm shared
target directory at 22–33s each: twenty candidate trees for screening, ten of them built twice
because the first ten fell to the shared-target hazard above; one build of the working checkout; and
then the twenty-six of `--verify` over the whole catalog. Nine acceptance scripts written, ten drafts
(one rewrite). Token and cost: still not instrumented — see #17.

## 下一条假设 (next hypothesis)

Round 1's hypothesis (that growing the catalog would fail at the acceptance rather than at the
extraction, measured per ten candidates) was answered by round 2 at 7 of 10 and by round 3 at 9 of
10; extraction has never been the cost. Round 2's hypothesis — that an acceptance measuring its
environment fails where one measuring behaviour survives — did **not** hold on round 3's sample, and
its wording-only twins all survived to `main`.

So: **the constraint is whether the starting state a fix needs can be arranged by a script, and how
far from `main` the tree is.** Two claims, both measurable offline:

1. A candidate is screened out, or its acceptance has to be rewritten, when the fix only shows
   after a state only a human can give — an accepted contract, a terminal, a paired device. Test it
   by screening the next ten candidates and recording, for each, *what state the check had to
   arrange* before any assertion ran; predict that the screen-outs cluster there and not in wording.
2. A wording-based assertion is a dated claim whose life is measured in merges, not in kind. Round
   1's ZCode label broke at about two hundred merges; round 3's five wording twins are twenty to
   fifty merges old and all hold. Test it by re-running the whole catalog — and the twins — against
   a tree a few hundred merges later, and report the first merge at which each breaks. If wording
   survives there too, the rule in
   [the rule for the next contributor](#the-rule-for-the-next-contributor) is too strict and should
   be relaxed to "name the fact, whatever words state it".

Reaching 30 seeds from here (17 more) needs about 19 candidates at the measured rate, budgeted by
acceptance scripts written rather than by merges read.
