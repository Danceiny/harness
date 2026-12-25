# Replay seeds — [RSI-001] extraction, split and verification

**Outcome:** the pipeline works end to end on **11 seeds in 10 problem groups** — the first batch of
4, and 7 more screened and added in round 2: every seed's hidden acceptance fails on its starting
tree and passes on the merged fix, the generator bundle carries no reference answer, and the
catalog validates. Two seeds are held out, and one of them is a problem of its own rather than
another input into a problem the exploration set is learned on, so a rotation can swap the hidden
seed. Ten problems still say nothing about how a candidate patch generalizes; what the two batches
measure is the pipeline and the cost of filling it.

Reproduce from the repository root (scratch home, never the real one):

```sh
export HARNESS_HOME="$(mktemp -d)"
harness rsi seeds --report
harness rsi seeds --blind "$(mktemp -d)"    # generator side: 8 exploration tasks, no fix, no assertions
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
original's group, a holdout variant's problem also has an exploration seed, no unlisted card — then prints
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
| `hooks-unadopted-directory-quiet` | `hooks-unadopted-directory` (`hooks-inject-another-checkouts-work-into-an-unadopted-directory`) | exploration | `e4fe1f15f730f1558686309ce4f7597c0b37120c` | #67 · `5fae329` | `5fae32967094dc8b1d072eb71d7ae3e8c04bcc17` |
| `triage-task-needs-its-task` | `triage-task-link` (`a-message-is-filed-as-work-with-no-work-behind-it`) | exploration | `bf3587cd1ae9978904b6ea711a56781035f78c90` | #41 · `f0d4a60` | `34dfa8cbb8fb130b3f8a860c3e41ddbaab187e67` |
| `integrate-symlink-tracked` | `integrate-symlink-write` (`integrate-rewrites-a-tracked-file-through-a-symlink`) | exploration | `31c7a6b59e6ec700827ba73ba60bafe5234b06df` | #42 · `247393c` | `a63d33c148102ec16a1a16f670524f146e43027a` |
| `zcode-process-hook-argv` | `zcode-process-hook-argv` (`process-hook-command-holds-a-whole-shell-line`) | exploration | `b68fd2b60392cbb29ec4ef647a1983e6660aa770` | #137 · `9bc6b6e` | `f4f1d05a56b3c59f2fe9498dcfb6a76388a178d6` |
| `doctor-broken-cli-not-wired` | `doctor-broken-cli` (`doctor-reports-an-unusable-cli-as-wired-in`) | exploration | `5168eb7acdfb9e533d816adb865cab4832baa6ce` | #177 · `71a63fe` | `9ee8013278ba504fdd57cc728c58c75d5c8ea060` |
| `brief-closing-line-room` | `brief-closing-line-room` (`brief-drops-its-closing-line-before-an-optional-line`) | exploration | `cfa2cc986039bb85125d009b00bd0be5d439a49c` | #15 · `2982e74` | `2982e74f145967d21e720fcb19417785d6434798` |
| `doctor-disabled-hooks-not-wired` | `doctor-disabled-hooks` (`doctor-reports-silenced-hooks-as-wired-in`) | holdout | `3ffb0f989429f8ad15c7cbe8d205b11fa305390c` | #208 · `6ef69dc` | `6039e6c1054f17001df0620955f8c9f5cfffd399` |

Base tree / fix tree pairs (40-hex, checked by `--verify`): `127186a3…` → `a2a64c2b…` (#7),
`0e5a8fac…` → `148a24e6…` (#10), `148a24e6…` → `240ee3bf…` (#12), `9673a0b7…` → `e7258d09…` (#67),
`a802e7ac…` → `1434896b…` (#41), `20618c8e…` → `1acc9366…` (#42), `1b53164a…` → `3cd027eb…` (#137),
`716c53e4…` → `b6999e05…` (#177), `20594e4a…` → `68d2a39a…` (#15), `28d6e830…` → `0adf2cfb…` (#208).

Common environment: any POSIX, rust 1.85+, git, no network;
`cd rust && cargo build --locked --bin harness`; scratch `HOME`, `HARNESS_HOME`, `TMPDIR`.

### Verified 2026-12-20: start tree fails, fix tree passes (the first 4 seeds)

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

### Round 2, 2026-12-24: ten candidates screened, seven became seeds

Candidates were taken from this repository's own merged fix PRs after the round-1 seeds
(`git log --first-parent`), newest and oldest mixed, one candidate per observable behaviour. Each
was screened the same way: read the diff and its changelog entry, write the card, the reference and
`accept.sh`, then run

```sh
harness rsi seeds --verify --only <id> --repo <a local clone> --target-dir <a warm target>
```

and require base non-zero, fix zero, no interaction and no dependence on wording that later
changes. Every candidate, with its outcome:

| # | Candidate | Source | Outcome | What decided it |
|---|---|---|---|---|
| 1 | `integrate-symlink-tracked` | #42 · `a63d33c` | **seed** | Exit code plus file bytes: the write is refused and the tracked file behind the symlink is untouched. |
| 2 | `doctor-disabled-hooks-not-wired` | #208 · `6039e6c` | **seed** | The absence of a claim (`wired in`, the healthy marker) with the hooks switched off, and its return when they are switched back on. |
| 3 | `doctor-broken-cli-not-wired` | #177 · `9ee8013` | **seed** | The same absence for a tool whose program is gone, before and after its hooks are written. |
| 4 | `brief-closing-line-room` | #15 · `2982e74` | **seed** (rewritten once) | First draft used fixed character budgets and failed on its own reference fix: the brief names scratch paths, which are longer under the verifier. Rewritten to measure budgets from the brief's own mandatory size. |
| 5 | `zcode-process-hook-argv` | #137 · `f4f1d05` | **seed** | The shape of the written configuration: no program field carrying an argument, the arguments their own strings, a stale shell line repaired, a correct file left byte for byte. |
| 6 | `hooks-unadopted-directory-quiet` | #67 · `5fae329` | **seed** | A task's own title and acceptance text, which the hook must print in the adopted checkout and must not print in the other. |
| 7 | `triage-task-needs-its-task` | #41 · `34dfa8c` | **seed** (rewritten once) | First draft used `harness inbox add`, which the 2026-12-22 trees do not have; the inbox is fed through the prompt hook instead. Then: exit code plus the message still listed as new. |
| 8 | `task-write-merge` | #110 · `1ce55f5` | screened out | The lost write is only observable when a second process writes between one writer's load and its save; the command line gives no handle on that window and a race is not a failing-before/passing-after check. |
| 9 | `doctor-disk-golden` | #227 · `a8f5c53` | screened out | Test-only (a golden expectation and the test support that pins free disk space). The shipped binary behaves the same on both trees. |
| 10 | `rsi-016-partial-json` | #136 · `b68fd2b` | screened out | Outside the shipped binary: an experiment's Python policy script and its Rust test. Its merge commit is also seed 5's starting tree, so a seed here would have made one seed's start another's answer. |

**Screening rate: 7 of 10 candidates became seeds (70%).** Reading the diff and the changelog entry
predicted the outcome for all ten before any build, and the three screened out were screened out on
the diff alone: no candidate failed because `--verify` found base and fix behaving alike. What the
builds caught was two *acceptance scripts* that did not describe their own trees (candidates 4 and
7) — both rewritten and re-verified. So the hypothesis round 1 wrote down holds in the half that
matters: extraction is cheap, and the work is in the acceptance.

What that implies for a 30-seed budget: at 70%, reaching 30 seeds from here (19 more) needs about
**27 candidates screened**. The cost is not the screening decision — that is minutes of reading —
but writing and proving each acceptance: roughly an hour per seed, two tree builds (45s–2min each
on a warm `--target-dir`, minutes each cold), and the real risk that the script passes by accident
or fails on its own reference fix. Budget the next batch by acceptance scripts written, not by
PRs read, and run `--verify --only <id>` as each one is written rather than once at the end: both
rewrites above were found that way within a minute of being introduced.

#### Verified 2026-12-24: the whole catalog, 11 of 11

`harness rsi seeds --verify --repo <clone> --target-dir <warm>`, the clone a `git clone --local` copy of this branch,
on Linux x86_64 (cargo 1.97.0, git 2.43.0), `HARNESS_HOME` a scratch directory, **5m57s wall** for
all 22 builds and 22 acceptance runs:

| Seed | Split | Start tree | Fix tree | Verdict |
|---|---|---|---|---|
| `brief-default-budget-fits-levels` | exploration | exit 1, 0.2s, `E-20261224-09572b` | exit 0, 0.2s, `E-20261224-31c92f` | verified |
| `zcode-integrate-timeout-ms` | exploration | exit 1, 0.8s, `E-20261224-8f4cb5` | exit 0, 0.8s, `E-20261224-6f2e25` | verified |
| `report-pyramid-defaults` | exploration | exit 1, 0.1s, `E-20261224-c3d5b3` | exit 0, 0.1s, `E-20261224-21aaec` | verified |
| `integrate-symlink-tracked` | exploration | exit 1, 0.2s, `E-20261224-076486` | exit 0, 0.3s, `E-20261224-6f74dc` | verified |
| `doctor-broken-cli-not-wired` | exploration | exit 1, 1.9s, `E-20261224-ad12d1` | exit 0, 1.3s, `E-20261224-1923fe` | verified |
| `brief-closing-line-room` | exploration | exit 1, 2.1s, `E-20261224-14a3c6` | exit 0, 2.0s, `E-20261224-11d485` | verified |
| `zcode-process-hook-argv` | exploration | exit 1, 0.1s, `E-20261224-34454f` | exit 0, 0.1s, `E-20261224-3655b4` | verified |
| `hooks-unadopted-directory-quiet` | exploration | exit 1, 1.5s, `E-20261224-a04ffe` | exit 0, 0.8s, `E-20261224-b918cd` | verified |
| `triage-task-needs-its-task` | exploration | exit 1, 0.8s, `E-20261224-a8db96` | exit 0, 0.8s, `E-20261224-65a847` | verified |
| `brief-resume-budget-fits-levels` | holdout (variant) | exit 1, 0.2s, `E-20261224-e7022a` | exit 0, 0.2s, `E-20261224-81399d` | verified |
| `doctor-disabled-hooks-not-wired` | holdout (independent) | exit 1, 0.1s, `E-20261224-332461` | exit 0, 0.1s, `E-20261224-1c8853` | verified |

`rsi seeds --verify: 11 of 11 seed(s) verified (base fails, fix passes)`. The durations are the
recorded acceptance runs, not the builds. The evidence ids live in the scratch home they were
recorded in; re-running the command records its own. Each seed had also been verified on its own
(`--only <id>`) as it was written.

Re-verified after each merge of `origin/main` into this branch. Only the two changelogs conflicted
any of the four times, and every main state had changed nothing under `rsi/`, so no hidden
acceptance moved. Evidence ids below are start tree → fix tree, prefixed `E-20261224-` for the
first two runs and `E-20261225-` for the last two; every run was **11 of 11**.

- After main `8cbf746` (6m45s wall): `f50e0c`→`6f6eb8` (brief default), `254e0a`→`fa9d06` (zcode
  timeout), `7f2cb0`→`9be025` (report), `ff4951`→`d23521` (symlink), `9e1872`→`d6b295` (broken CLI),
  `4be151`→`568846` (closing line), `3e1ed9`→`8a1260` (process argv), `d6bdd4`→`7ebbf3` (unadopted
  directory), `ad87bd`→`df5f86` (triage link), `7ceefd`→`09e27c` (resumed brief, holdout),
  `37513f`→`77e0ec` (hooks switched off, holdout).
- After main `e3bfab2` (#304, #305, #307, #311): `0edd66`→`2a770b`, `abd9c0`→`34d3cb`,
  `3dc55c`→`6decd5`, `e90ca2`→`207418`, `c8a152`→`69df72`, `192533`→`b784f7`, `957557`→`5a5767`,
  `dcaef1`→`5b4945`, `7504e1`→`0671f4`, `6c1075`→`93889d`, `27a98e`→`bb5e64`, in the same order.
- After main `24f0c4d` (#293, #299, #310; 452s wall): `395e09`→`9c6e00`, `13aa64`→`1b2735`,
  `87dacf`→`46977c`, `ed9461`→`b214a0`, `b5deff`→`00d4ae`, `d0bda4`→`5b50b9`, `73b2ad`→`468bff`,
  `a6a0ac`→`2d58a5`, `31ca39`→`fbf85c`, `8a53ea`→`9dd6f2`, `6a3186`→`8f9bec`, in the same order.
- After main `f39ca9f` (#306, #314, #315; 467s wall): `519beb`→`95f2e6`, `1cb8ab`→`9154ea`,
  `94b998`→`911b14`, `07c182`→`534b18`, `bc5d49`→`6ebe36`, `a957bf`→`4104fd`, `5db1cb`→`cbd399`,
  `77fe52`→`41835b`, `6f9c2b`→`76049a`, `aeb5d5`→`610744`, `15ca33`→`5a61d8`, in the same order.

Eleven seeds verified identically across five trees a few merges apart is the first weak evidence
for the next hypothesis below: no assertion in this batch has yet broken on a moving main. It stays
weak evidence: all five trees are within two days of each other.

### Editing a hidden acceptance

Changing any `rsi/hidden/*/accept.sh` (or its assertions in `reference.json`) means re-running that
seed's verification, because a script that follows main silently stops describing its own trees:

```sh
export HARNESS_HOME="$(mktemp -d)"
harness rsi seeds --verify --only <seed-id> --repo <local-clone> --target-dir /tmp/rsi-seed-target
```

Expect `base=exit 1 … fix=exit 0 … verified`; exit 2 and "the hidden acceptance failed on the
fixing tree" means the edit no longer matches the reference fix.

**Write the script against the behaviour, not against the environment it runs in.** Both round-2
rewrites were this mistake: one named an absolute home (the validator refuses `/home/` and
`/Users/` in a hidden script — build paths from the script's own `mktemp -d` root), and one
asserted fixed character budgets for output that prints scratch paths, so it passed by hand and
failed under the verifier, whose temporary directories are longer. Measure a limit from the
command's own output, assert exit codes, file bytes and the shape of what was written, and assert
the absence of a claim rather than the presence of a sentence. `make verify` deliberately does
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
- **`integrate-symlink-tracked`**: in a scratch repository whose `AGENTS.md` is a symlink to a
  committed `docs/ENTRY.md`, `harness integrate claude --scope project` exits non-zero, that file
  keeps its bytes and gains no contract marker, the symlink is still a symlink, and no tracked file
  is modified; the dry run over the same repository names the file behind the symlink; a symlink to
  an untracked file and a regular tracked file both still receive the contract.
- **`doctor-broken-cli-not-wired`**: a tool found only as a directory whose program is a dangling
  symlink is reported as unable to start, and no line about it says `wired in` or carries the
  healthy marker — before and after `harness integrate codebuddy`, which still writes the hooks.
- **`brief-closing-line-room`**: with a task in hand, `harness brief` closes with the closing line
  under the shipped settings, and at every budget measured from the brief's own mandatory size
  (`+0` to `+420` characters above mandatory plus closing) the closing line is still the last line
  while something optional has been left out. Budgets are relative, so the assertion does not move
  with the length of the scratch paths the brief prints.
- **`zcode-process-hook-argv`**: after `harness integrate zcode --scope user`, no `command` in
  `~/.zcode/cli/config.json` carries an argument, that value is an executable file, `--agent` and
  the agent name are their own strings in `args`, a configuration holding the old shell line is
  repaired to the written form, and a second run leaves a correct file byte for byte.
- **`hooks-unadopted-directory-quiet`**: `harness hook session-start --agent claude` names the task
  and its acceptance text in the adopted checkout, and in a checkout that adopted nothing prints at
  most one line and never that task or its acceptance text; `harness hook stop --agent claude`
  lets such a session end.
- **`triage-task-needs-its-task`** (the second observable behaviour of #41; the stop gate's refusal
  of a completion claim with a leftover list is left for a later seed): `harness inbox triage <id>
  --kind task` with no `--task` exits non-zero and the message is still listed as new, while the
  same command with the task named succeeds and shows the message against it.
- **`doctor-disabled-hooks-not-wired`** (holdout, an independent problem): with the hooks in place
  `harness doctor` reports the tool healthy and wired in; with every hook switched off in the
  tool's own settings no line about it says `wired in` or carries the healthy marker and the report
  names the setting; switching them back on restores the wired-in line.

## The split

- **exploration** (9): `brief-default-budget-fits-levels`, `zcode-integrate-timeout-ms`,
  `report-pyramid-defaults`, `integrate-symlink-tracked`, `doctor-broken-cli-not-wired`,
  `brief-closing-line-room`, `zcode-process-hook-argv`, `hooks-unadopted-directory-quiet`,
  `triage-task-needs-its-task` — the seeds a candidate patch may be developed and measured on.
- **filter** (0): a held-aside replay subset is still not defined; screened-out candidates are
  recorded as screened records in `rsi/gaps.json`, not as replay seeds. See gaps.
- **holdout** (2), of two kinds:
  - `brief-resume-budget-fits-levels` — a **variant**: the same problem and the same fix as
    `brief-default-budget-fits-levels` through a different input path (resume).
  - `doctor-disabled-hooks-not-wired` — an **independent problem**: its own group, its own fix,
    and no exploration seed shares its problem. This is the one a rotation can swap to, because
    swapping to it changes the hidden acceptance and not only the inputs around a problem the
    exploration set is learned on (RSI-011, #21).

  Both are what a verifier scores after a candidate is proposed; the generator's exploration bundle
  contains neither.

Groups put variants of one problem together: `brief-default-budget` holds both the plain brief seed
(exploration) and the resumed-brief variant (holdout); the other nine groups hold one seed each.
The validator refuses a variant whose original is in another group, a problem spread over two
groups, and a holdout **variant** whose problem has no exploration seed — a variant of a problem
nobody is learning on measures nothing. An independent holdout (`origin: "history"`, no
`variant_of`) is allowed with no exploration sibling: that is the point of it. `--report` prints
the sample size in problems and says how many held-out problems are independent of exploration, so
the catalog cannot quietly claim a holdout it does not have.

### Screened out (with reasons)

| Candidate | Source | Reason |
|---|---|---|
| `notify-desktop-osascript` | #13 · `d046715` | Not reproducible non-interactively on this machine: the pre-fix `examples/notify-desktop.sh` exited 0 with real `/usr/bin/osascript` for a title ending in Chinese text, so no independent check separates base from fix; the failure needs the macOS notification daemon. |
| `org-docs-only` | #39 · `15d3815` | Documentation only (plus a dsh note string and test-marker cleanup); no user-visible fix with a failing-before / passing-after behavioural assertion. |
| `zcode-changelog-only` | #10 · `3349424` | CHANGELOG only; part of the zcode seed's PR, not a seed on its own. |
| `task-write-merge` | #110 · `1ce55f5` | Not reproducible non-interactively through the command line: the fix is a three-way merge inside the save of `task.json`, so a lost write is only observable when a second process writes between one writer's load and its save. The PR's own evidence is an in-process concurrency test. |
| `doctor-disk-golden` | #227 · `a8f5c53` | Test-only: a golden expectation and the test support that pins free disk space in the recorded world. The shipped binary behaves the same on both trees. |
| `rsi-016-partial-json` | #136 · `b68fd2b` | Outside the shipped binary: an experiment's Python policy script and its Rust test. Its merge commit is also the starting tree of `zcode-process-hook-argv`, so a seed here would have made one seed's start another's answer. |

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
  how many tasks were held back, never which. This is why the exploration bundle writes 8 tasks for
  9 exploration seeds: `report-pyramid-defaults` starts at `zcode-integrate-timeout-ms`'s fix. To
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
  holdout variant whose problem has no exploration seed, description repeating an assertion or
naming a commit), that an independent holdout problem needs no exploration seed,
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

1. **Sample size** — 11 seeds, 10 problems. Round 2 measured the pipeline (7 of 10 candidates
   became seeds); ten problems still support no generalization claim.
2. **Holdout** — two seeds in two problems: one variant of an exploration seed and one independent
   problem of its own. A rotation can now swap the hidden seed, but one independent problem is a
   sample of one, and the rotation in #21 still runs off its own holdout spec rather than off
   `rsi/manifest.json`.
3. **Filter split** — no replay seed in a filter split; screened-out candidates are records with
   reasons, not replayable seeds.
4. **Isolation** — enforced at the file/manifest level, not by sandboxing the generator.
5. **Environment** — `--verify` has now run on Linux x86_64 as well as macOS arm64 (see the
   records above); it needs the Rust toolchain and a warm cargo cache or network, and no CI job
   runs it.
6. **PR → problem** — #12 also changes the stop gate (lint on every stop, stall rule) and #41 also
   refuses a completion claim that comes with a leftover list; one seed was taken from each
   (report defaults, the triage link) and both stop-gate halves are left for a later seed, because
   asserting them needs a task whose Definition of Done is already satisfied.
7. **Intake** — candidates are still picked by reading `git log --first-parent` by hand. Round 2
   recorded the outcome of all ten candidates, but by hand, after the fact.
8. **Assertion strength** — several round-1 assertions match exact message text (`keep at most 5`,
   `a layer is at most 600`); a hard-coded patch could satisfy them. The round-2 seeds assert exit
   codes, file bytes, JSON shape and the absence of a claim instead, and the brief seed measures
   its budgets from the brief's own size. The round-1 report seed has not been revisited.
9. **Chained starts** (2026-12-24) — one exploration seed starts at another's fix, so the
   exploration bundle carries 8 of 9 tasks; replaying the ninth blind needs a bundle of its own.
   No round-2 seed starts at another seed's answer, but one screened-out candidate's merge commit
   (`rsi-016-partial-json`, #136) is a round-2 seed's starting tree — had it become a seed, the
   chain would have grown.
10. **Near-duplicate problems** (2026-12-24) — two groups come from issue #15
    (`brief-default-budget` and `brief-closing-line-room`): different mechanisms and different
    fixes, but a patch might satisfy both, and nothing warns that two groups share an issue.
11. **Screening cost** (2026-12-24) — two tree builds plus an acceptance script per candidate, and
    the only thing that catches a script which does not describe its own trees is a manual
    `--verify` run. Two of the seven passing seeds failed their first run and were rewritten.
12. **Verification is not gated** (2026-12-24) — `make verify` validates the catalog and the bundle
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
   At the measured rate (7 of 10 candidates in round 2), the 19 seeds still missing need about 27
   candidates screened. Budget by acceptance scripts written, not by PRs read: the screening
   decision is minutes of reading the diff, and all three round-2 rejections were decided on the
   diff alone, while both round-2 rewrites were acceptance scripts that did not describe their own
   trees. Hold at least one new problem back as an independent holdout per batch, so the holdout
   set a rotation draws from grows with the exploration set.

## 实耗 (actual consumption)

### Round 2 (2026-12-24, Linux x86_64)

Ten candidates screened, 7 seeds added, one product change (the validator's holdout rule) and one
report line. `--verify --only <id>` was run once per candidate as it was written (and twice for the
two that were rewritten), then once over the whole catalog. Durations are in the records above.
Model tokens and cost: no paid model call was made in this round (#14's rule for it), so the only
cost is wall time and CPU. Human intervention: none after dispatch.

### Round 1

Worker session 2026-12-20 22:49 +04 → 2026-12-21 ~04:15 +04 (the model API returned 502 once and
the turn resumed at 02:31; work continued from the uncommitted tree). Human intervention: none
after dispatch. `rsi seeds --verify` on the four shipped seeds: 64.8s wall with a warm target
(about 4–6 minutes cold). Token and cost: not instrumented in this batch — see #17.

## 下一条假设 (next hypothesis)

Round 1 predicted that growing the catalog would fail at acceptance rather than extraction. Round 2
measured it: 7 of 10 candidates became seeds, every rejection was decided by reading the diff, and
the two failures that cost anything were acceptance scripts that did not describe their own trees —
one that named an absolute home, one that assumed fixed character budgets where the output prints
scratch paths. So the binding constraint is not "is this PR a seed" but "does this script measure
the behaviour and not the environment it runs in".

The next hypothesis follows from that: **an acceptance script that asserts an exit code, a file's
bytes or the shape of what was written survives a tree change, and one that asserts a sentence or a
fixed length does not.** Test it by re-verifying the whole catalog against a tree a few hundred
merges later and counting which seeds break and why; the round-1 ZCode amendment and the round-2
brief rewrite are both already evidence for it. Second, now that one independent problem is held
out, measure whether rotating to it changes a verifier's verdict at all — a rotation between two
hidden seeds that always agree is a cost with no information in it (#21).
