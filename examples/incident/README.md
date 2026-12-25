# An incident, replayed

[简体中文](README.zh-CN.md)

On 2026-12-24 a test went red on this repository's main branch, right after [#277](https://github.com/Danceiny/harness/pull/277)
was merged. These are the records of that hour, without names or machines: the commits, the CI jobs and the log of the
job that failed. `rust/tests/timeline.rs` replays them and compares the result with the order checked against them line by line.

| File | What it holds |
|---|---|
| [`commits.tsv`](commits.tsv) | author time, commit time and subject; some at `+04:00`, some in UTC |
| [`ci.csv`](ci.csv) | when each CI job ended, and how |
| [`job.log`](job.log) | the failed job, one line per part |

## On one clock

```sh
harness timeline --since 2026-12-24T14:00:00Z --until 2026-12-24T14:45:00Z \
  --import ci=examples/incident/ci.csv --import logs=examples/incident/job.log \
  --match 'logs=FAILED|parts:' --skew logs=2s
```

The merge was committed at `18:18:47+04:00`, four hours after the failure if the zone is not read. On one clock it is
at 14:18:47, three minutes before the first failing line. It came first, so it looks like the cause.

## From order to cause

| Hypothesis | Predicts | What settled it |
|---|---|---|
| H1: #277 broke it | its diff touches the test, or what the test runs | **refuted**: the diff holds version numbers and the changelog |
| H2: the test rewrites a file in place while a waiting job reads it, and a half-written file reads as "no pressure" | the test fails now and then when the file is written in place, never when it is renamed into place | **confirmed**: 5 of 700 runs failed before the fix, with the assertion from the log; 0 of 700 after it |

The numbers for H2 are from 2026-12-25, on Linux: the test as it was at `f10fc83` and as it was fixed in `e8e9531`, 700 runs
each, 12 at a time. An earlier 60 runs before the fix all passed: with a failure this rare, a few passing runs prove nothing.
