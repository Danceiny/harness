# RSI-009 · Research queue from failures, corrections and upstream changes (issue #25)

**Conclusion.** `harness evolve queue` turns the engineer's record into a ranked research queue in
which every candidate carries its **source**, a **hypothesis**, **expected impact**, an
**experiment budget** and a **falsification condition**; anything the records cannot estimate is
`unknown` with its reason, never `0`. On the historical sample (one engineer's records of
2026-12-20/21: 7 tasks, 412 journal events — 61 `stop.block` and 4 `stop.stall` — 348 inbox lines,
21 evidence runs on the harness project) it merges duplicate events into **20 candidates** (12
stall, 4 upstream, 2 hand-fix, 2 claim; 0 correction, 0 repeated failure — as recorded on
2026-12-21; the upstream share is computed against the live checkout and moves with `HEAD`, see
[Re-verification](#re-verification-2026-12-24--main-ec499cd)) and ranks the **top
three**: the untriaged-messages wall of task `T-harness-20261221-claim-and-complete-github-issue`
(score 18.519), the shared `verify` wall (14.815) and the shared `handoff` wall (10.101).
Rejection, reopening on new evidence, the exploration allowance, manual scores and
predicted-vs-actual review all work on the same sample.

## The queue on the historical sample — top three and why

Recorded with `sh experiments/rsi-009/scripts/run_queue.sh experiments/rsi-009/results` (scratch
`HARNESS_HOME`; the real `~/.harness` is never touched). Output: `results/queue.txt`,
`results/queue.json`, `results/queue-all.json`, `results/queue-adjusted.txt`. That argument is what
re-records the committed artifacts; a plain replay takes a scratch directory instead (see
[Reproduce](#reproduce)).

| Rank | Id | Check id | Source kind | What it is | repeat | impact | verify cost | score | Why it ranks here |
|---|---|---|---|---|---|---|---|---|---|
| 1 | `Q-1063a97f` | `V-1063a97f` | stall | Stop gate refused 11× against untriaged human messages `M-108`/`M-86` on `T-harness-20261221-claim-and-complete-github-issue` (06:18–06:57Z) | 5 sessions | 11 occurrences | 2.97 s | **18.519** | Highest repeat (5 sessions, 1 task) and high impact (11) at the same measured verify cost |
| 2 | `Q-efa92ec1` | `V-efa92ec1` | stall | Stop gate refused 11× against the shared `verify` item across 2 tasks (03:53–07:20Z) | 4 sessions | 11 occurrences | 2.97 s | **14.815** | Same impact, met in fewer sessions (4); shared across tasks, so it belongs to no single task |
| 3 | `Q-67fa2afc` | `V-67fa2afc` | stall | Stop gate refused 6× against the shared `handoff` item across 3 tasks (04:45–09:04Z) | 5 sessions | 6 occurrences | 2.97 s | **10.101** | Highest repeat tie (5 sessions, 3 tasks) but lower impact (6) than ranks 1–2 |

Each entry prints the `V-…` id of the `evolve list` candidate it is folded from, so the check for a
queue entry is phrased and measured with `harness evolve order <V-id>`, then `replay`/`settle`,
`keep`/`revert` as before.

Verify cost is the median wall time of the evidence runs recorded for the candidate's task on the
harness project (19 runs for the claim task, 2.97 s; measured from the evidence index); tokens are
`unknown` (evidence runs are not token-metered) and cost is `unknown` (the phrasing agent's model
is not known yet). The full 20-candidate list and each candidate's `reasons` are in
`results/queue-all.json`; the top-8 printed queue (10 slots, 2 held for exploration) is
`results/queue.txt`. The list is 20 candidates **as recorded on 2026-12-21**; a replay today sees
more upstream candidates (see [Re-verification](#re-verification-2026-12-24--main-ec499cd)).

### What merged, and what the sample shows

- **Duplicate events merged.** The 65 `stop.block`/`stop.stall` events of the sample name 104
  task-scoped walls, 26 of them met twice or more; grouped by the moments they were refused, those
  26 walls are 12 incidents (one candidate each). `D1`–`D4` of the claim task, reported together 11
  times, is one candidate with four marks; the 4 `stop.stall` events merge into the walls they
  were recorded against. `D1` of the PR-43 task appears in the stall event and in 4 refusals; it
  is one candidate (rank 4, score 3.367). `evolve list` itself now counts `stop.block` as well as
  `stop.stall` and merges the marks a refusal reported together, so the queue and the list agree
  on what a wall is.
- **Shared walls.** `verify`, `handoff` and `pushed` are generic DoD items; met in more than one
  task they are one candidate each, with no single task. A task's own `D1`–`D6` is scoped to that
  task, so `D1` of the claim task (rank 1) and `D1` of the PR-43 task (rank 4) are different walls.
- **Upstream changes.** Four tasks have bases older than the current `origin/main`; the pins that
  moved since (`rsi/manifest.json`, `rsi/gaps.json`, `rust/data/contract.md`,
  `rust/data/skill/SKILL.md`; commits `a2b4b5b`, `d9cf502`) become 4 candidates, one per base..head
  range, merged across tasks that saw the same range. Their impact, repeat and budget are
  `unknown` (an upgrade drill has not been run), so their scores are unknown and they sort after
  every scored candidate. **This count is not reproducible across time**: the check compares each
  task's `base` with the live checkout's head, so both the number of candidates and the pins each
  one names move with `HEAD` (see [Re-verification](#re-verification-2026-12-24--main-ec499cd)).
- **Hand fixes and claims.** Two hand fixes (`make verify` after a missing `cargo` on the PATH;
  `cargo test --test docs --offline` after the binary could not start) and two sent-back claims
  (one per task-day) are candidates 13–16, each score 0.337. No correction was heard twice in the
  sample (the two feedback messages have no repeated content words).
- **Unknowns are never zero.** 16 candidates have a known score; the 4 upstream candidates are
  `unknown` on every factor. On a task with no recorded evidence runs, verify time is `unknown`
  too (unit test `every_candidate_carries_source_hypothesis_impact_budget_and_falsification` and
  the no-root run before the script points roots at the repository show the score unknown).

### Adjustments, rejection and review on the same sample

| Step | Command | Result |
|---|---|---|
| Exploration allowance | `harness evolve queue --slots 5 --explore 40` | 3 ranked + 2 exploration picks (`results/queue-adjusted.txt`): `Q-7a03bf27` (M-153, 1 session) and `Q-f73704ec` (M-74, 1 session), held out of the top slots for low-repetition candidates |
| Reject | `harness evolve reject Q-efa92ec1 --reason "verify is already the project gate; a second check would duplicate it"` | Leaves the queue; listed as suppressed with its evidence `stall:verify` |
| Same evidence again | `harness evolve queue` | Still suppressed; not reopened |
| New evidence | append one `stop.block` event against `verify` at `2026-12-21T10:00:00Z` | Reopened under "Reopened on new evidence": `Q-efa92ec1`, repeat 5, impact 12, reason `newer evidence: 2026-12-21T10:00:00Z` |
| Review | `harness evolve review Q-1063a97f --round rsi-009-round` (a round with one settled sonnet call of 38 000 tokens and one effective delivery named after the task) | `partial`: predicted impact 11 vs actual 1 effective delivery (difference −10); tokens 38 000 and cost $0.1365 (136 500 micro-USD) actual, predicted tokens and cost `unknown`; verify time `unknown` (no evidence run recorded since the prediction); budget `unknown` |

The reject, reopen and review steps are in `results/reject-reopen-review.txt`; they run in a
scratch copy of the sample (the repository copy keeps the sample unchanged). The review is
deliberately a negative one — one effective delivery against a predicted 11 — and is kept as such:
the prediction was the number of refusals, the actual was the number of effective deliveries the
round settled. The same three adjustments on the sample's top three, recorded as a prediction for
the next round:

| Candidate | Predicted impact | Predicted verify | Tokens | Cost | Rejection test |
|---|---|---|---|---|---|
| `Q-1063a97f` (untriaged messages wall) | 11 | 2.97 s | unknown | unknown | the wall stops appearing once the messages are triaged at the gate; if it keeps appearing, the cause is not triage timing |
| `Q-efa92ec1` (shared `verify` wall) | 11 | 2.97 s | unknown | unknown | a check that fails where `verify` is open passes where it is closed; if the same mark keeps appearing after keep, the wall is the gate's own command, not a missing check |
| `Q-67fa2afc` (shared `handoff` wall) | 6 | 2.97 s | unknown | unknown | the handoff item passes on the trees where it was open after the handoff is updated; if not, the item's check is wrong |

### Re-verification (2026-12-24 · main `ec499cd`)

Everything above is the record of the 2026-12-21 run and is kept as it stands. Replayed today on
main `ec499cd` with harness 0.2.8 (`sh experiments/rsi-009/scripts/run_queue.sh <scratch dir>`, the
committed `results/` untouched), the scored part of the queue is unchanged and the upstream part has
moved:

| | Recorded (2026-12-21, head `4a9dc42`) | Replay (2026-12-24, head `ec499cd`) |
|---|---:|---:|
| Candidates in `queue-all.json` | **20** | **22** |
| stall / hand-fix / claim | 12 / 2 / 2 | 12 / 2 / 2 |
| upstream | **4** | **6** |
| Top three and their scores | `Q-1063a97f` 18.519, `Q-efa92ec1` 14.815, `Q-67fa2afc` 10.101 | identical, byte for byte |

Why: `queue::upstream_changes()` compares each task's recorded `base` with the **live** checkout's
head, so a replay sees whatever has been merged since. Between the two runs the repository took
~200 more commits, which (a) puts two more task bases behind the head, and (b) widens every
base..head range, so the upstream candidates are different candidates with different ids and a
longer list of moved pins (`rust/data/**`, `rust/Cargo.lock`, `.harness/project.toml` … beside the
recorded `rsi/manifest.json`, `rsi/gaps.json`, `rust/data/contract.md`, `rust/data/skill/SKILL.md`).
The records in `sample/` are frozen, so the 16 scored candidates, their order and their reasons do
not move; only the upstream (unknown-score) tail does. A replay that must match the recorded
artifacts exactly has to be run against the recorded head.

Two smaller differences in the same replay, neither of which changes a score: the verify-cost
proxy now reads `median of 20 recorded run(s)` where the record says 19 (the median is still
2.97 s), and `results/reject-reopen-review.txt` replays identically apart from its timestamps
(reject → still suppressed on the same evidence → reopened by the newer `stop.block` with impact
12 and repeat 5 → `review` `partial`, predicted impact 11 vs 1 effective delivery, $0.136500).
The replay also no longer writes into the committed `results/` by default: with no output
directory `scripts/run_queue.sh` now makes a scratch one and prints its path.

### Actual consumption (实耗)

- One worker session (2026-12-21, ~12:00–13:40 +04). Human intervention after dispatch: none.
- Token and cost: not metered (no round was started; this worker runs on the model configured by the
  coordinator). Reported as **unknown**, not zero — the same rule the queue applies.
- Wall time of the sample script: under 2 s per run (binary already built); the unit tests for the
  queue run in ~50 s, the CLI tests in ~10 s.

### Next hypothesis (下一条假设)

The top wall (`Q-1063a97f`, untriaged human messages refused 11× in 5 sessions) is a gate-timing
problem, not a missing check: an agent cannot triage a message it was never shown before the stop
refusal. Hypothesis: surfacing the untriaged message list in the session brief (or on the first
stop refusal) removes more refusals than any new `[[dod.item]]` check would — test it by replaying
one day's `stop.block` events against a brief that names untriaged messages, and compare the
refusal count against the baseline of 11. If the wall persists, the next candidate is the shared
`verify` wall (`Q-efa92ec1`), whose cause is the gate's own command rather than a missing check.

## What changed in the product

- `rust/src/evolve/queue.rs` (new; `rust/src/evolve.rs` moved to `rust/src/evolve/mod.rs` to make
  room): `Estimate` (known or unknown with a reason), `Plan`, `Entry`, `Queue`, `queue()`,
  `queue_all()`, `settings()`, `save_settings()`, `set_manual()`, `reject()`, `unreject()`,
  `review()`, `all_reviews()`, `summary()`, `upstream_changes()`. No model call, no network.
- `rust/src/commands/evolve.rs`: `cmd_evolve_queue`, `cmd_evolve_reject`, `cmd_evolve_review`.
- `rust/src/cli.rs`: grammar for `evolve queue`, `evolve reject`, `evolve review`; the overview
  line lists them. `rust/command-line.txt` regenerated with `cargo test --lib write_the_file -- --ignored`.
- Docs: `docs/rsi-adapter.md` (Research queue section), `docs/cli.md` (Evolve table and recipe),
  `docs/design-brief.md` (M11 row), `CHANGELOG.md`.
- Tests: 9 unit tests in `rust/src/evolve/queue/tests.rs`, 2 CLI tests in
  `rust/src/commands/evolve.rs`; `tests/docs.rs` holds the new command spans to the command line.

## Reproduce

The replay writes to a scratch directory, so the committed `results/` are left alone. Pass
`experiments/rsi-009/results` instead only to re-record them on purpose.

```sh
(cd rust && cargo build --locked --bin harness)
sh experiments/rsi-009/scripts/run_queue.sh /tmp/rsi-009-replay
sh /tmp/harness-verify-locked.sh cargo test --manifest-path rust/Cargo.toml --offline --lib evolve::queue
sh /tmp/harness-verify-locked.sh cargo test --manifest-path rust/Cargo.toml --offline --lib commands::evolve
sh /tmp/harness-verify-locked.sh cargo test --manifest-path rust/Cargo.toml --offline --test docs
```

## Gate (`make verify`)

Run directly (no lock) on the merged tree (`d1fedf8`, after merging `origin/main` `16f68c5`): exit 0
in 27 m 17 s wall — lib 1012 passed, 0 failed, 1 ignored; `tests/docs.rs` 18 passed;
`tests/golden.rs` 17 passed; `tests/main.rs` 5 passed; `tests/rsi_seeds.rs` 5 passed;
`tests/org_packs.rs` 5 passed; `tests/sell04.rs` 1, `tests/sell05.rs` 2, `tests/sell06.rs` 2;
`harness-bridge` 8 passed.

Earlier on `3ebd490` (through the lock): exit 0, lib 1010, docs 18, golden 15. CI on Linux had
failed three queue tests because a sub-5 ms command recorded `duration_s = 0.0`, which the queue
read as "no recorded runs": fixed in `d1fedf8` (evidence floors a recorded run at 0.01 s; the queue
accepts a legacy `0.0` record as a measured run at 0.01 s; the queue tests use a 50 ms sleep).

## Known limits

- The sample is one engineer's two days on one machine (7 tasks, 21 evidence runs on the harness project). It validates
  the mechanics; it says nothing about how often the top-ranked wall is the right thing to fix.
- `verify cost` is the median run time of the task's recorded evidence (all runs, not only the
  check that would be added): a proxy, labelled as such in every reason line. Token and cost
  estimates are `unknown` until runs are token-metered.
- Impact is the number of occurrences and repeat the number of distinct sessions/tasks: a
  heuristic, not a measured benefit. `evolve review` is where prediction meets actual; until a
  round settles, actual impact/cost stay `unknown`.
- Upstream changes are found from each task's `base` commit to `origin/main` (or `HEAD`) for nine
  pin globs; an upstream change no open task's base precedes is not seen, and the behaviour change
  of a moved pin is not inferred.
- Corrections are found by `evolve::candidates` (same content words twice, triaged feedback or
  decision); the sample has none, so the correction path is covered by unit tests only.
