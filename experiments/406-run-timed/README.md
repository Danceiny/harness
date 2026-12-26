# 406 · Where `util::run_timed`'s deadline overshoot actually goes

**Conclusion first.** Issue [#406](https://github.com/Danceiny/harness/issues/406) reports that `util::run_timed`
overshoots its own deadline and names three possible causes, stating explicitly that its 19.7%-of-7749 figure is an
**undecomposed total**. Decomposed here, the three are not of comparable size, and the ordering is the reverse of the
order the issue lists them in:

| What is outside the budget | Headline arm: hung child, 0 ms budget, n=1600 | Across arms, n≥194 | Worst single call, n=10 000 |
|---|---|---|---|
| **Joining the two drain threads** on the way out of a timeout, whose output is then discarded | **256.3 ms (66%)** | 27–66% | **1085 ms**, and *unbounded* (see below) |
| Starting the child — `spawn`, taking the pipes, starting the drain threads — all before the deadline is taken | 121.3 ms (31%) | 28–53% | 972 ms |
| Reaping the killed child (`kill` + `wait`) | 9.2 ms (2%) | 2–20% | 546 ms |
| **The 5 ms poll sleep**, the cause the issue describes at most length | **0.0 ms (0%)** — at this budget the loop never sleeps once | 0–13% | **19.6 ms** |

One arm is left out of the third column because it is too thin to carry a share: `git` on a 300 ms budget was cut off
only 6 times in 1600, and there reaping was 56% of a 294 ms overshoot. The 5 ms sleep's share rises to 13% only where
the overshoot is smallest (23 ms, a 300 ms budget); in absolute terms it never exceeded 19.6 ms in 10 000 killed
children, against overshoots of up to 1447 ms.

The decision taken from this is in `CHANGELOG.md` under #406: the two costs that buy nothing were removed, the spawn
was deliberately left where it is, and the doc comment was restated rather than made true in full.

## The finding the measurement was not needed for

The doc comment credits the drain threads with the guarantee:

> `stdout` and `stderr` have no timeout of their own: the streams are drained on helper threads while the parent waits,
> so a hung child costs no more than the timeout.

and the timeout path then **joins those very threads**. The mechanism the comment names as the reason for the cap is
the mechanism that breaks it. That is visible by reading the comment against the code, before running anything.

It is also not merely slow but **unbounded**. The threads hold the read ends of the pipes; `read_to_end` returns only
at EOF, and EOF arrives only when every holder of the write end has closed it. A grandchild that outlives the killed
child is such a holder:

`grandchild.rs` isolates it — `sh -c 'sleep 5 & exec sleep 30'` on a 200 ms budget, with and without the join:

```
$ rustc -O --edition 2021 grandchild.rs -o grandchild
$ ./grandchild join
join=true  reaped at 205.199423ms, returned at 5.00262654s
$ ./grandchild nojoin
join=false reaped at 205.867910ms, returned at 205.868109ms
```

A grandchild that never ends never returns. This is pinned by
`util::tests::a_hung_child_does_not_cost_what_a_grandchild_costs`.

## How it was measured

`probe.rs` carries `run_timed` copied statement for statement from `main` at `61ef2ef`, with `Instant::now()` readings
at the phase boundaries and nothing else changed, beside two candidates:

- **`kept`** — the poll never sleeps past the deadline, and the timeout path does not join the drain threads. The
  deadline is still taken after the spawn, so no call that would have succeeded becomes a timeout. **This is what
  shipped.**
- **`fixed`** — `kept`, and the deadline is taken before the spawn as well, so the spawn is charged to the budget.

The readings partition the wall clock strictly: `spawn + drain-threads + wait + kill + reap + join == total`, in every
variant, so the three can be compared on one footing. Lateness past the deadline is reported as a **derived
diagnostic** and is deliberately not a member of the partition — in `fixed` the deadline is taken before the spawn, so
lateness overlaps the spawn and adding the two would count it twice.

```sh
sh run.sh results                      # ~17 minutes, offline, no harness home, no model call
python3 summarise.py results/rows.csv
python3 check.py                       # holds every figure quoted here to results/by-arm.csv
```

Load: the issue's own profile — 40 concurrent callers beside 32 busy loops on 4 cores. 17 320 calls per variant,
51 960 in all. `results/summary.txt` holds the tables and `results/by-arm.csv` the per-arm aggregates — mean, median,
p90, p99 and worst case for every phase — which is where every figure quoted here and in the changelog comes from.
The 52 000 raw rows (3.8 MB) are not committed; `sh run.sh results` writes them again, and
`python3 summarise.py --csv results/rows.csv results/by-arm.csv` rebuilds the aggregates from them.

Two corrections were made to this experiment's own method before any of its numbers were believed, and both changed
the answer:

1. **Budgets that are a multiple of 5 ms hide the polling granularity**, because the sleeps land on the deadline. The
   first arms used 0/10/50/300/3000 ms only and understated it. A caller's remaining budget is never aligned, so 1, 47
   and 303 ms were added.
2. **Running the variants one after the other confounds the variant with the machine.** At this parallelism the spread
   within one arm (p99 977 ms) is far wider than the difference between variants (tens of ms), and the first sequential
   run made the candidate look *worse*. The variants are now interleaved inside each worker, so neither meets a
   quieter machine than the other.

## What the candidates cost and buy

Overshoot of a hung child, loaded, both versions interleaved (ms):

| variant | n | median | p99 | worst |
|---|---|---|---|---|
| as-is | 9800 | 109.0 | 977.5 | 1447.2 |
| **kept** (shipped) | 9800 | **14.2** | **565.2** | **915.2** |
| fixed (spawn charged) | 9800 | 11.9 | 602.2 | 1052.2 |

Charging the spawn to the budget is **not** worth it, and this is the measurement that says so. It does not make the
call cheaper — process creation is the cost, and moving the deadline only relabels a slow spawn as a timeout:

| children cut off, of 1600 | as-is | kept | fixed |
|---|---|---|---|
| `git ls-files`, 47 ms budget, loaded | 194 | 177 | **565** |
| `git ls-files`, 300 ms budget, loaded | 6 | 2 | **17** |
| `true`, 300 ms budget, loaded | 0 | 0 | **1** (its spawn alone took 344 ms) |
| `git ls-files`, 3000 ms budget, loaded | 0 | 0 | 0 |

`upkeep::lockfiles` reads a cut-off as the one silence it may not take for an answer, so tripling cut-offs to recover
nothing over `kept` is the wrong trade.

## Still latent at the budgets harness uses

The last row above is the issue's own point and it holds: on a 3 s budget nothing was cut off in any variant. The
overshoot bites only once a machine can push a call near its cap.

## Limits of this evidence

- **Linux only**, on one 4-core cloud container. `try_wait`, `kill` and pipe EOF are POSIX here; nothing was run on
  macOS or on a machine with a different core count.
- The probe drives `run_timed` directly with 40 **threads in one process**. The issue drove it through the real
  `upkeep` part at parallelism 40, which is 40 processes. The per-call phase split should not care, but the absolute
  numbers here are harsher than the issue's (worst overshoot 1447 ms against its 362 ms) and are not a re-measurement
  of its figure.
- `sleep`, `true` and `git ls-files` stand in for what callers actually run. A child that writes a great deal to
  stdout would make the success path's joins heavier than measured here; that path is unchanged either way.
