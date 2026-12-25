# Parallel delivery, measured on this repository (2026-12-24/25)

This answers the first-round question under **经营原则** in roadmap [#14](https://github.com/Danceiny/harness/issues/14),
which cites [#9](https://github.com/Danceiny/harness/issues/9): *when many agents work in parallel, does the
waiting and human coordination per accepted delivery go down, and are verification results kept from being
used across branches that did not earn them?*

It is a measurement of one real run — this repository's own, on 2026-12-24 and 2026-12-25 — taken from the
record it left: git history, the GitHub REST API, and the pull request bodies. **No arm of a controlled
experiment was run**, no model call was made, and nothing was estimated that the record could give.

**Conclusion first.**

1. **The waiting is not something parallelism can change.** Median wait from finished work to accepted
   delivery was **23 minutes**; the total across 13 deliveries was 2,184 minutes, and **81% of that total
   (1,763 min) falls inside a single 588-minute stretch in which nothing was accepted at all**. The queue was
   the person at the merge button, not the agents. Whether the waiting went *down* cannot be said — see 2.
2. **Human coordination per delivery was 2.6 recorded actions**, of which about a fifth is
   parallelism's own overhead. Whether that is better or worse than running the same 13 deliveries in series
   **cannot be said**: the serial arm was never run, and a session's own working time is not in the record.
   Every comparison with series below is labelled **(estimate)**.
3. **Verification results were cross-used, by construction, on 11 of 13 deliveries.** The tree that was
   merged was not the tree any gate had run on: main had moved 3–44 commits past each branch's base, and
   nobody ran anything on the tree the merge button built. Three cases are named below where a specific
   green was *offered* as covering a later tree. Only two commits on main got a CI answer in the whole
   window, and the second one is red.
4. **No defect has been traced to a cross-used result on Linux** — `make verify` passes on main after all
   13 (see [How this was verified](#how-this-was-verified)). One failure is open on macOS, and it is older
   than this run. A negative result, recorded as one.

Every number here is re-derived by [`measure.py`](measure.py) from [`snapshot.json`](snapshot.json) (the
GitHub facts, taken by [`fetch.py`](fetch.py)) and this checkout's git history. `measure.py` is offline and
makes no model call:

```sh
python3 experiments/parallel-delivery/measure.py            # every table below
python3 experiments/parallel-delivery/measure.py latency    # one table, by name
```

## What was measured

Thirteen accepted deliveries from two rounds of parallel cloud sessions, as #14 names them:

| round | pull requests |
|---|---|
| 2 | #304, #305, #306, #307, #309, #310, #311 |
| 3 | #321, #323, #325, #326, #328, #330 |

All thirteen were merged into `main` between `2026-12-24T20:18:00Z` and `2026-12-25T07:17:30Z` — **just under
11 hours** end to end. Every one was opened and merged by the account `Danceiny`; the GitHub record
cannot tell an agent's push from its owner's, so "a person" below means an action that only the owner or the
coordinating session could have taken, not an action a person is proven to have typed.

### Corrections to the starting account

The brief that commissioned this report was right on all but three counts, each checked against the API:

- **#309 merged main five times, not four** (`measure.py latency`: `1/5/4`). #306 merged it **twice, not
  three times**.
- **One commit on main did get a CI answer in the window**: `e3bfab281`, #307's merge, succeeded at
  `2026-12-24T20:20:54Z`. It was the last run on main to reach any conclusion for the next 10 h 53 m.

Confirmed exactly: **"20 of 21 runs on main today were cancelled"**, for 2026-12-25 UTC before #330 landed —
21 runs started, 20 cancelled, 1 still running. Counting the whole day there are 24, the last three queued
under #330's new rule. The three test races and the one product bug are all as described, with the commits
and tests named in §3 and §4.3.

## 1 · Waiting per accepted delivery

**What is counted as waiting.** The branch's first commit is already the finished task: these sessions
committed their work once, at the end. So the only interval the record exposes is **first commit →
`merged_at`**: the wait between work being finished and the delivery being accepted.

**What cannot be seen.** A session's own working and thinking time is not in the record at all — it happens
before the first commit, and nothing timestamps it. Neither is the duration of any `make verify` run on a
developer machine, nor tokens, nor the owner's minutes. Where this report needs one of those, it says
unknown.

```
pr   work finished (first commit)  merged               wait  commits: task/merge/re-run
304  2026-12-24 19:21:09          2026-12-24 20:19:27     58  1/0/0
305  2026-12-24 19:27:42          2026-12-24 20:19:49     52  1/1/0
306  2026-12-24 19:33:14          2026-12-25 06:19:08    646  1/2/0
307  2026-12-24 19:38:03          2026-12-24 20:20:51     43  1/0/0
309  2026-12-24 19:52:56          2026-12-25 06:59:33    667  1/5/4
310  2026-12-24 19:18:56          2026-12-25 06:08:38    650  4/2/0
311  2026-12-24 20:07:02          2026-12-24 20:18:00     11  1/0/0
321  2026-12-25 06:34:35          2026-12-25 06:49:57     15  1/0/0
323  2026-12-25 06:50:02          2026-12-25 07:13:28     23  1/1/0
325  2026-12-25 06:54:43          2026-12-25 06:56:40      2  1/0/0
326  2026-12-25 06:55:27          2026-12-25 06:56:30      1  1/0/0
328  2026-12-25 06:58:18          2026-12-25 07:13:00     15  1/1/0
330  2026-12-25 07:15:55          2026-12-25 07:17:30      2  1/0/0
```

**Median 23 min, mean 168, min 1, max 667, total 2,184** (`measure.py latency`).

### Most of the waiting is one stretch when nobody was accepting anything

The thirteen merges fall into two sittings — four between `20:18:00` and `20:20:51` on 2026-12-24, nine
between `06:08:38` and `07:17:30` on 2026-12-25. Between them is **588 minutes in which nothing was
accepted**, and **1,763 of the 2,184 minutes of total waiting (81%) lie inside it** (`measure.py sittings`).
Three deliveries crossed it: #306, #309 and #310, whose work had been finished since 19:33, 19:52 and 19:18.

This is the single largest term in the answer to the roadmap's question, and parallelism neither caused it
nor can remove it: thirteen branches finished in the evening and waited for the next morning.

### The share that was not the task

Across the thirteen branches there are **32 commits: 16 the task, 12 merges of `origin/main`, and 4 records
of re-running the gate after one** — **half of all commits were not the task**. #309 alone is 1 task commit
and 9 others.

What that cost, as far as the record states it:

- **The two changelog files.** Six branches merged `origin/main` at all, and **five of them resolved both
  `CHANGELOG.md` and `CHANGELOG.zh-CN.md`** in doing so — #305, #306, #309, #310, #323 (`measure.py latency`,
  "files both sides changed"). Four of the six also had source or documentation files changed on both sides:
  `rust/command-line.txt`, `rust/src/cli.rs`, `rust/src/commands/gates.rs` and `rust/tests/rsi_reverify.rs`
  (#305); `docs/economics.md`, `rust/src/economics/ledger.rs`, `rust/src/hooks.rs` and `rust/src/testutil.rs`
  (#306); `rust/src/rsi_reverify.rs` (#310); `rust/src/cli.rs` and `rust/src/hooks.rs` (#323). The sixth, #328,
  conflicted only in `rust/tests/docs.rs`.
- **Re-running the gate.** Only #309 records the durations, in [`rsi/README.md`](../../rsi/README.md): the
  seed catalog was re-verified after each merge at **405 s, 452 s and 467 s** on top of the first run's
  **357 s** (one run's duration is not recorded), and four `make verify` runs are implied by their unit-test
  counts rising 1,368 → 1,380 → 1,393 → 1,412. Lower bound for that one branch: **about 22 minutes of
  catalog re-verification caused only by main moving**, plus four `make verify` runs whose local durations
  are unknown. For scale, CI's `verify (Linux)` leg took **6 m 10 s** on #307 (run 51654430219), and a
  successful CI run in the window took a **median 36 minutes** of wall time across 51 runs.
- **CI thrown away.** Of 148 CI runs in the window, **71 were cancelled (48%)**. On main on 2026-12-25 UTC,
  **20 of the 21 runs that started before #330 landed were cancelled, burning 71 minutes of wall time** and
  leaving no answer. (`measure.py ci` counts 24 runs for the whole day: those 21, plus three that started
  under #330's new rule.)

**Comparison with running the same thirteen in series (estimate, not measured).** All three costs above are
zero or near-zero in series: with one branch open at a time there is nothing to merge in, the two changelogs
never conflict, and no run on main is cancelled by the next merge. The serial arm was never run, so this
says what series avoids, not what it would have cost instead — and what it would have cost is dominated by
session working time, which the record does not hold.

## 2 · Human coordination per accepted delivery

Everything a person or the coordinating session did, as the GitHub record holds it (`measure.py people`):

| action | count |
|---|---|
| merge | 13 |
| `ready_for_review` | 14 |
| `convert_to_draft` | 1 |
| `base_ref_changed` | 3 |
| comment | 2 |
| re-run of a failed job | 1 |

The first five rows are the GitHub timeline and comments (33 actions, `measure.py people`); the sixth is read
from the run's attempt number rather than the timeline. **34 actions for 13 accepted deliveries — 2.6 per
delivery.**

**The review step is not in the record.** For **10 of 13 deliveries the gap between `ready_for_review` and
the merge is 5–16 seconds** (nine of them 5–8 s; median 5 s): marking ready and merging were one motion.
Whatever reading happened, happened before, and left no trace. The three exceptions are the three that crossed
the overnight
stretch: #306 (9 h 58 m), #309 (9 h 23 m), #310 (8 h 09 m).

**Which of the 34 is parallelism's own overhead:**

- **3 retargets.** #305, #309 and #310 were opened against #300's branch and retargeted to `main` by hand
  (`base_ref_changed` at `19:28:55`, `19:54:09`, `19:59:24`) once #300 merged. Stacking exists because work
  ran in parallel.
- **1 `convert_to_draft`.** #323 was pulled back to draft at `07:02:04`, merged `origin/main` at `07:03:44`,
  and was marked ready again at `07:13:12`.
- **2 comments**, both diagnosing a CI failure on a pull request whose diff does not touch the failing code
  (#307 and #310, quoted in §3).
- **1 job re-run** (#310, attempt 2).

**7 of 34 (21%), or 0.54 per delivery.** The other 27 — a `ready_for_review` and a merge for each delivery —
are not saved by running in series.

**Compared with series (estimate, not measured).** In series those 7 actions are close to zero: nothing is
stacked, nothing needs retargeting, and a CI failure still lands on whatever branch is in flight but does not
need a second branch's author to explain it. **Against that, throughput cannot be compared at all**, because
the record does not contain how long each session worked. That is the honest answer to "does human
coordination per accepted delivery go down": **the coordination that parallelism adds is measured and small
(0.54 actions per delivery); the coordination it saves is unknown.**

**What is not in the record at all.** The brief asks about instructions corrected mid-task and a line told to
stop chasing main. Neither appears in git, in any pull request body, or in any comment or timeline event on
the thirteen. If they happened they happened in session transcripts, which this repository does not hold.
Recorded as **unknown**.

## 3 · Cross-used verification

This is the part with teeth, so each case says whether it **happened** or was only **possible**, and names
the commit.

### 3.1 Structural, and it happened on 11 of 13 — the merged tree is not the tree the gate ran on

```
pr   head       main at merge  branch base  commits  files  insertions  overlap beyond the changelogs
304  63214020e  5a37b3939     8cbf74618        5     29        1193  (none)
305  9f969a293  548806481     8cbf74618        7     36        2474  changelogs:2  rust/command-line.txt, rust/src/cli.rs, rust/src/commands/gates.rs
306  92a5205b6  24f0c4df6     24f0c4df6        0      0           0  (none)
307  d20a5ecb9  f16aa39a6     47c0d1300       33    149        7204  changelogs:2  docs/cli.md, docs/cli.zh-CN.md, experiments/worker-01/README.md, rust/src/auth.rs, rust/src/brief.rs
309  3a4bce446  019f7b6af     6fcd9986d        8     26        2745  changelogs:2  (none)
310  b62893ecc  88dcb15d0     e3bfab281       14     36        1177  changelogs:2  (none)
311  740590537  8cbf74618     8cbf74618        0      0           0  (none)
321  9465ac168  6fcd9986d     24f0c4df6       38    131       14523  changelogs:2  docs/cli.md, docs/cli.zh-CN.md
323  0f56c6163  412ce8560     99a11226f       32     76        6279  changelogs:2  rust/src/cli.rs, rust/src/hooks.rs
325  28fc65309  7b0e42b7f     24f0c4df6       44    145       16018  changelogs:2  rust/src/commands/gates.rs
326  8916cbd34  ae603f1f5     24f0c4df6       42    144       15955  changelogs:2  (none)
328  720316945  808aae1e1     5a276b0df        6     28        1956  (none)
330  a5a68ab8f  453202e2a     412ce8560        3     16         603  (none)
```

**Happened, 11 of 13.** For every row with a non-zero commit count, the tree GitHub built at the merge button
held work no gate had ever run against the branch's change — **median 8 commits across the thirteen, 14 across
the eleven**, worst **44 commits and 16,018 insertions** (#325). Only **#306 and #311** merged onto exactly the
main commit their gate had run on. **Eight of the thirteen** merged trees had both sides touching the two
changelogs, and **five of the eleven** had the same source or documentation file changed on both sides (#305,
#307, #321, #323, #325), so git's clean text merge is not evidence that the result builds. **Nobody claimed
otherwise** — the gap is a property of the merge button, not of any statement — but it is the mechanism by
which every claim below became possible.

### 3.2 Happened — #309 offers a green from five commits earlier

- Its body states: *"CI on the previous head was green on Linux (`verify (Linux)` and `installer (Linux)`
  both success)."* The previous head is `2f0dea703`, whose CI succeeded at `2026-12-24T21:35:52Z`. The head
  that merged, `3a4bce446`, is **five commits later**, and its own CI run was still `queued` when the pull
  request was merged at `06:59:33`.
- Its body accounts for **two** post-merge re-verifications (after main `8cbf746` and `e3bfab2`); the branch
  contains **five** merges of main and four records of a re-run. The body was two merges stale at the merge.
- [`rsi/README.md`](../../rsi/README.md) is one merge stale: it records runs after `8cbf746`, `e3bfab2`,
  `24f0c4d` and `f39ca9f` and says *"five trees"*. The branch has five merges and six trees. The sixth —
  `3a4bce446`, made at `06:46:05`, after the last record `a4dfec89a` at `06:42:56` — brought main `6fcd9986`:
  **110 files, 12,809 insertions, 17 of them under `rust/src/`**. **No `make verify` on that tree exists in
  the record.** Then main moved **8 further commits** before the merge.
- **What survives.** `git diff f39ca9f16 6fcd9986d -- rsi/` is empty: main changed nothing under `rsi/`, so
  the catalog's own "11 of 11" claim still holds for the merged tree. The `make verify` claim does not.

### 3.3 Happened — #325 names a main that had already moved 44 commits on

- #325's body: *"`make verify` passed on Linux at `24f0c4d` plus this change."* It merged at `06:56:40` onto
  `7b0e42b7f`, **44 commits and 145 files past `24f0c4d`**, with `rust/src/commands/gates.rs` changed on both
  sides. Its own CI run was `queued` at the merge. This is the one body that names the main commit its gate
  ran against, so it is the one case where the gap can be read straight out of the claim.
- **#321 (38 commits) and #326 (42) are the same shape but name no base**, so only §3.1's table shows it.
  #330's own body says the consequence: *"three recently merged changes are now known to have been verified on
  Linux only; the PR bodies of #309, #321 and #325 already say their CI was cut short."*

### 3.4 Happened — #307 was merged on a check that was already red

- `verify (Linux)` **failed** on `d20a5ecb9` at `19:44:52`, in
  `tests/lanes.rs::the_board_decides_who_of_the_waiting_goes_first`: the order file listed
  `lane/T-demo-20261224-wait-for-go-1` twice — the duplicate worker run that **#311** was fixing at that
  moment, on a pull request whose diff touches no lanes file.
- A comment at `19:46:39` records the diagnosis and says the failed job would be re-run *"after the rest of
  the workflow (macOS) finishes"*. **The re-run never happened**: run 51654430219 is still attempt 1,
  conclusion `failure`, finished `20:43:32`. The pull request was merged at `20:20:51`, **36 minutes after
  the red was known and 23 minutes before the run finished**.
- Its merge commit `e3bfab281` then got CI `success` at `20:20:54` — the race did not reproduce on main. So
  **the last commit on main to be measured for the next 10 h 53 m is the merge of the one pull request whose
  own check was red**, and that green covers a different tree from the red.

### 3.5 Happened — a re-run erases the evidence it replaces

#310's run `51662341452` now reads `success`. **Attempt 1 failed** on `verify and installer (macOS)`, in
`tests/lanes.rs::a_task_closed_on_a_tree_that_no_longer_passes_is_not_done`. Only the `/attempts/1`
endpoint and a comment at `21:22:27` preserve that. A green that a re-run can create is weak evidence for any
tree.

### 3.6 Possible all day, and the first answer after it closed was red

**Possible.** From `2026-12-24T20:20:54Z` (`e3bfab281`) to `2026-12-25T07:13:30Z` **no run on main reached a
conclusion** — every one was cancelled by the next merge. For 10 h 53 m any claim about main rested on a
developer machine.

**Then measured.** #330 (merged `07:17:30`) gave every commit on main a concurrency group of its own. The
immediate effect is in the record. Run `51745564508` on `453202e2a` — #323's merge, created `07:13:30` under
the old rule — ran to completion, because the three merges that followed it each landed in a group of its own
and no longer cancelled it. It **failed**: `verify and installer (macOS)`,
`tests/lanes.rs::two_tasks_are_worked_on_apart_and_each_result_is_told_once`,
`assertion failed: !world.lane(&a).exists()`.

**Not caused by the merges.** That same test failed on `2026-12-24T18:43:25Z` on `fd62d7e1c`, a branch that
touches no lanes file. It is an open macOS race, older than this run. What the cancelled window did was hide
it from main for eleven hours.

### 3.7 Happened — ten released changelog entries came back, and reading found them

`measure.py changelogs`:

```
  #309  4536a6f74 2026-12-24T19:54:54Z  20 entries listed twice  Merge origin/main into the RSI-001 round-2 seeds branch
  #309  1427a7a7e 2026-12-24T20:13:28Z  20 entries listed twice  Record the post-merge re-verification: 11 of 11 again
  #309  c3ae68279 2026-12-24T20:29:35Z  20 entries listed twice  Merge origin/main again into the RSI-001 round-2 seeds
  #309  2f0dea703 2026-12-24T20:49:16Z  20 entries listed twice  Record the second post-merge re-verification: 11 of 11
```

Ten entries, in both languages, introduced by #309's first merge of main at `19:54:54` and cleaned by its
third (`4beca0ec6`) at `2026-12-25T06:12:22Z` — **10 h 17 m**, through `ready_for_review` at `21:36:45`. Of
the thirteen branches scanned only #309 was affected: its branch was stacked on #300's, so its `[Unreleased]`
list predated release 0.2.8, and the merge brought the `[0.2.8]` section alongside it. The shape is older than this run — `717c4fc` (2026-12-21) says
*"resolve CHANGELOG keeping both Unreleased entries"* in its own subject. **#328 now catches it**
(`no_changelog_entry_is_listed_twice` in `rust/tests/docs.rs`), found by reading rather than by a gate.

## 4 · What a tool could have prevented, and whether it is worth building

Two proposals, no more.

### 4.1 Bind a gate verdict to the tree it ran on, and name an acceptance that rests on another

harness already has this shape for one gate: **#325** binds a reverification verdict to the runs the verifier
kept, and refuses a report lifted from another candidate. The same binding for `make verify` is: record the
verdict with `git rev-parse HEAD^{tree}`, and have the acceptance step **say** when the tree being accepted is
not the tree the verdict ran on, naming how far apart they are.

- **Would have caught (evidence):** §3.1, **11 of 13** — #325 (44 commits), #326 (42), #321 (38), #307 (33),
  #323 (32), #310 (14), #309 (8), #305 (7), #328 (6), #304 (5), #330 (3). It would have said nothing about
  #306 and #311, correctly. It would also have named §3.2's missing sixth tree and §3.3's stale base.
- **Would not catch:** whether the gate is any good; a flaky verdict re-run until green (§3.5); a CI verdict,
  which GitHub binds to a commit rather than a tree — a rebase that preserves the tree would read as covered,
  which is right. It makes nothing green: it only stops a different tree's green from counting.
- **Worth making?** As a check that *names* the gap, yes — it is cheap, it reuses #325's shape, and it is the
  only one of today's costs that recurred on 11 of 13 deliveries. As a gate that *refuses* the merge, not
  yet: at today's volume that moves the whole bottleneck from a 5-second click to a 36-minute run per merge,
  and nothing in this run shows a defect that it would have stopped (§4.3).

### 4.2 One changelog entry per file, so the two files everyone edits stop colliding

Each branch writes `changelog.d/<id>.md`; a release collects them into `CHANGELOG.md` and
`CHANGELOG.zh-CN.md`. The conflict disappears rather than being serialised: two branches adding entries no
longer touch the same bytes.

- **Would have caught (evidence):** the five resolutions of both files across the twelve merges of main
  (#305, #306, #309, #310, #323 — §1), the eight merged trees where both sides had touched them (§3.1), and
  #309's ten duplicated entries (§3.7), which cost 10 h 17 m and a human reading.
- **Would not catch:** the branches whose *source* files overlapped (§3.1) — `rust/src/cli.rs`,
  `rust/src/commands/gates.rs`, `rust/src/hooks.rs`, `rust/src/rsi_reverify.rs` — which need §4.1, not a layout
  change; and it does not remove the merges of main themselves, only the commonest thing they conflict in.
- **Worth making?** Weaker than it looks, because **#328 already catches the defect**. What remains is the
  conflict, not the damage. Worth doing only if the merges keep coming at this rate; it adds a release step
  and a new entity, which CONTRIBUTING rule 9 asks a proven need for — five resolutions across twelve merges is
  a thin need, and what they cost was minutes, not correctness.

### 4.3 What neither would have caught

The four test-level findings of this run — `9c9572b` (a file written while another test forked), **#311**
(`git status` taking a lane worktree's `index.lock`), **#303** (cleanup racing a process the product
started), and **#326** (a finished lane reported as `interrupted`) — are races inside a single `make verify`
run, which runs every test in as many processes as there are cores. They do not come from agents working in
parallel and no tree-binding gate would see them; they surfaced because the suite was run often. Two of
them, #311 and #326, are **product** bugs about harness's own handling of concurrent work, and finding them
is a benefit of having run this way. The open macOS race of §3.6 is still open.

## How this was verified

- **`make verify` on `main` at `f9d25dd`** — the commit that carries all thirteen deliveries — run to
  completion on Linux x86_64 in this container: exit 0, **1,453 of 1,453 unit tests across 63 parts,
  0 failed**. This is the closest thing to a direct test of whether the cross-used evidence of §3 let
  anything through on Linux, and it did not.
- **`make verify` on this branch**, on tree `62cc2ec` (commit `7f6b259`): **exit 0, 1,453 of 1,453 unit tests
  across 63 parts, 0 failed**. An earlier run of the whole gate also passed on an intermediate tree of this
  branch; that tree is not this one, so it is not what is claimed. The one difference between tree `62cc2ec`
  and the tree you are reading is this bullet, which the gate's own result cannot be written into before it
  exists — §4.1's proposal, applied to this report.
- Every table above comes from `python3 experiments/parallel-delivery/measure.py`, which reads
  `snapshot.json` (taken `2026-12-25T07:46:53Z`) and this checkout's git history. Re-running it after main
  moves will change the "CI on the merge commits" rows as queued runs settle; the snapshot keeps what was
  true when this was written.
- **`make verify` after merging the v0.2.9 release**, on tree `31dab58` (commit `872c5c6`): **exit 0, 1,455
  of 1,455 unit tests across 63 parts, 0 failed.**
- **`make install-test` on that same tree** — the installer run for real, in a home of its own, with the
  source builds: **26 of 26 ok, exit 0.** (`git push` lines in its output go to a bare repository inside the
  test's own sandbox, `$D/remote.git`.)
- **`make verify` after the second merge of main**, on tree `a214a88` (commit `b32f99b`): **exit 0, 1,459 of
  1,459 unit tests across 63 parts, 0 failed.**
- **`make verify` after the third merge of main**, on tree `5f56806` (commit `2f371b5`): **exit 0, 1,459 of
  1,459 unit tests across 63 parts, 0 failed.**
- **`make verify` after a fourth merge**, on tree `037914d` (commit `1e023ce`): **exit 0, 1,462 of 1,462 unit
  tests across 64 parts, 0 failed.** The fourth was not a chase: CI's macOS leg went red on this branch's head
  `271797e`, in a test that **arrived with main** (`b088ee4`, #340) and that main had **already fixed**
  (`2add8c5`, whose own message says the test "came with main and is red there too"), so merging main ported
  the fix rather than writing a second one. `verify (Linux)` and `installer (Linux)` were green on the same
  head, and this branch changes no Rust at all.
- **Six runs of the whole gate for one report, five of them caused by main moving** — §1's "share that was not
  the task", paid here and measured here.
- **Not verified here:** the macOS leg, which this container cannot run; the installer leg the owner reports
  running by hand on main (26 of 26), which appears nowhere in git or the API and is recorded on report only
  — the 26 of 26 above is this container's own run on this branch's merged tree, not that one; and every
  session's own working time, which no part of the record holds.
- This report's own branch has the same gap it measures. At the time of writing its base is `f9d25dd` and
  main has already moved on — `measure.py gap` would name it too.

## Postscript, 2026-12-25 — this branch met the case it measures

While this report sat open as a pull request, **main released v0.2.9** (`f1fe1e0`, merged as `44e4074`),
which moved the thirty entries that were under `[Unreleased]` into `## [0.2.9] - 2026-12-25`. That is §3.7's
shape exactly, on a fourteenth branch:

- **Both changelogs conflicted, and nothing else did.** The resolution took main's file whole and put this
  branch's one line on top of its short `[Unreleased]` list. Keeping both sides would have copied thirty
  released entries back, where #309 copied ten.
- **#328's check confirms the resolution**: `cargo test --test docs no_changelog_entry_is_listed_twice`
  passes, and both languages carry 4 entries. One data point, but it is the point §4.2 turns on — the cheap
  fix (a rule in CONTRIBUTING plus a test that names each duplicate) held on the first branch to meet a
  release after it landed, which argues against adding `changelog.d/` as well.
- **Then main moved again**, to `d720aa6` (#319, #336, #339, #340), and **the same two files conflicted a
  second time** — this time with no release between, so main's `[Unreleased]` held four entries and this
  branch's line went on top of them. Two merges of main on this branch, two identical conflicts, nothing else
  conflicting either time: the shape §1 measures across nine of thirteen branches, reproduced on this one.
- **And a third time**, to `e3789db` (#342, #343) — six entries under main's `[Unreleased]` by then. **Three
  merges of main on this branch, three identical conflicts, nothing else conflicting any of the three times.**
  One of those merges, #343, is itself *"Move the round-3 replay-seed entry out of the v0.2.9 release notes"*:
  a second branch met the same release and put its line in the wrong section. After the third, this branch
  stopped merging: main was moving every few minutes, and chasing it is the cost §1 measures, not work on the
  report. Whoever merges it takes main again then — except once more, to port a fix main already had for a
  macOS failure on this head, which is recorded with the gate runs below.
- **The gate was re-run on each merged tree**, not quoted from before it: see below.

**§3.6's open race is now closed.** `3fc6d92`, *"Let a finished lane's worktree go at once, and end two races
on macOS"*, changes exactly the assertion this report quoted — `!world.lane(&a).exists()` at
`tests/lanes.rs:170`, in `two_tasks_are_worked_on_apart_and_each_result_is_told_once`. A lane recorded that it
had ended while its process still stood in the worktree, so `gc` kept it and `lane drop` refused. The race
main's first measured run in eleven hours exposed was fixed within two hours of #330 making it visible, which
is the clearest argument in this report for #330's change: a gate nobody can read buys nothing.

A second session reports that `sh tests/installer.sh` passed **26 of 26 on `6323f9d`**, and that main moved
on while it ran. What this report can check is only the second half: `git rev-list 6323f9d..44e4074` is
**2**, so that result is stale by exactly the mechanism of §3.1. The 26 of 26 itself is **taken on report**;
the installer figure this report states as measured is its own, below.

## What would make the next round answer the question properly

The run measured here cannot answer "is parallel faster", because the thing it would be faster *than* was
never run and the clock that matters — how long a session works — is not recorded anywhere. Two cheap
changes would fix that for round 4, both inside #14's existing budget rules:

1. **Record when a session starts a task, not only when it commits.** One line per lane, written by harness
   at the first prompt, makes waiting and working separable. Today they are not.
2. **Run two deliveries in series under the same gate and the same observation window**, as #26's equal-budget
   control already does for selection strategy, so the comparison in §2 stops being an estimate.

Refs #9 #14
