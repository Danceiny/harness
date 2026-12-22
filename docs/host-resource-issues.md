# Host resource backlog

[简体中文](host-resource-issues.zh-CN.md)

See the [design and reproduction steps](host-resources.md). Each section is independently actionable.

## [#99](https://github.com/Danceiny/harness/issues/99) P0-1 · Observe foreground resource use across checkouts

Provide a machine-local JSON snapshot for CPU, memory, disk and active foreground jobs. Include
checkout, task, engineer, PID, wait, direct-child CPU and RSS. Avoid argv and environment disclosure.
Accept when two checkouts see the same owner, finished jobs disappear and missing measurements
do not prevent inspection on macOS or Linux.

## [#100](https://github.com/Danceiny/harness/issues/100) P0-2 · Bound concurrent heavy foreground commands

Coordinate independent processes sharing one machine home. Preserve command arguments, streams
and exit status. Expose an inner worker budget. Reject invalid limits and avoid nested deadlock.
Accept when simultaneous agents stay within the configured cap, failed launches release capacity
and an alternating frontend benchmark reports identical output and measured costs on both systems.

## [#101](https://github.com/Danceiny/harness/issues/101) P0-3 · Measure checkout storage and reclaim only owned scratch

Give each foreground command a disposable directory. Report sizes of explicit frontend paths
without granting deletion rights. Require explicit apply and the admission lock for cleanup.
Accept when busy, unmarked, symlinked and external paths survive, previews change nothing and
a second cleanup is safe. Never delete worktrees or dependency stores.

## [#102](https://github.com/Danceiny/harness/issues/102) P1-1 · Avoid redundant frontend submodule bootstrap

Add path-selective initialization, gitlink checks and pinned frozen installs. Share compatible
pnpm content while isolating mutable trees. Test two revisions, dirty submodules, native addons,
interrupted installs and backend-only work. Report cold/warm elapsed time and unique disk use.

## [#103](https://github.com/Danceiny/harness/issues/103) P1-2 · Schedule by pressure, priority and parent budget

Build on P0-1 and P0-2. Use macOS pressure and swap deltas or Linux PSI and cgroup limits.
Reserve interactive capacity, age waiting jobs and charge descendants to a common parent.
Replay contention traces and prove bounded waiting, no oscillation and better interactive p95.

## [#104](https://github.com/Danceiny/harness/issues/104) P1-3 · Reuse build caches and retire idle frontend services

Separate immutable compiler caches from writable output. Lease ports, browsers, watchers and
servers per checkout. Verify distinct environments cannot mix, an active consumer keeps its lease
and crashed owners leave no unclaimed listeners. Compare warm builds and idle process counts.

## [#105](https://github.com/Danceiny/harness/issues/105) P2-1 · Coalesce deterministic verification and learn command costs

Extend existing tree evidence with toolchain, dependency, environment and dirty submodule inputs.
Join equivalent checks in flight, bypass live tests and recover failed producers. Learn p95 cost
from completed samples. Validate changed inputs force misses and quantify avoided executions.

## [#106](https://github.com/Danceiny/harness/issues/106) P3-1 · Route eligible heavy work to remote Linux workers

Require explicit data boundaries, platform compatibility, trusted input transfer and cost limits.
Keep secrets local unless separately authorized. Prove local fallback, result provenance and
equivalent outputs before enabling routing. Compare end-to-end time including transfer and queueing.
