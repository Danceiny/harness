# Host resources across worktrees

[简体中文](host-resources.zh-CN.md)

Status: P0 implementation, opt-in. See [architecture](architecture.md) and the
[prioritized backlog](host-resource-issues.md). The unit of scheduling is a foreground command.
An agent waiting on a model or reading a file need not hold a build slot. Optimize completed,
verified tasks per hour subject to interactive latency, memory pressure and free space.

## Why frontend submodules amplify contention

A superproject worktree shares Git objects with its siblings. A gitlink pins a commit.
Neither fact gives the frontend its dependency tree, generated clients, watchers or browser.
Each initialized checkout can add another graph of files and processes. Count initialized
submodules and active servers separately from parent worktrees. Count nested package roots
too. A top-level node_modules count alone misses those.

| Layer | Share | Isolate or avoid |
| --- | --- | --- |
| Git | trusted local object cache when available | initialize only required paths at the recorded gitlink, verify that HEAD matches and report local edits |
| Packages | pnpm content store on a compatible volume | keep virtual store links, lifecycle outputs, native addons and writable dependencies checkout-local |
| Build | immutable artifacts keyed by all inputs | Vite optimizer cache, Next build output, dist, incremental TS state and generated files |
| Interactive | versioned browser downloads | ports, profiles, cookies, dev servers and watchers by task, checkout and environment |
| Evidence | identical deterministic checks only | dirty or untracked inputs, changed API endpoints, secrets, live tests and side effects |

Start a backend-only task without recursive frontend bootstrap. Before frontend work, compare
the recorded gitlink with the submodule HEAD and inspect its own status. Stop on conflicting
local edits. Install with the pinned manager and frozen lockfile. A cache hit still needs
checkout-local links. Do not symlink an entire writable dependency tree between checkouts.
Key future reuse by submodule content including dirty inputs, lockfile, workspace manifests,
patches, Node ABI, package manager, OS, architecture, libc, build flags and relevant environment.
A missing input is a miss. Serialize population per key, publish complete artifacts atomically
and tolerate producer failure. Keep secrets out of keys and logs. Exclude generated trees from
watchers. Bound test workers and browser contexts independently of package-level parallelism.
Never disable host security tools. Measure unique storage before claiming bytes saved,
because hard links and copy-on-write extents can inflate per-tree totals.

## Operating P0

Use the same local HARNESS_HOME and the same slot limit for all cooperating shells under one
OS account. Different homes or users have independent limits. Do not place the lock directory
on a network share. Drain workers before changing limits. Start with a conservative two slots
and two workers per job, then measure. Both settings accept integers from 1 through 64.

```sh
export HARNESS_RESOURCE_SLOTS=2 HARNESS_RESOURCE_JOBS=2
harness resource status
harness resource run -- pnpm run build
harness resource run -- cargo test --workspace
harness resource disk --path web/node_modules --path web/dist
harness resource disk --apply
```

Wrap one **heavy foreground phase**. Leave interactive commands, tiny checks and daemons outside.
Use the wrapper inside an existing verification command when desired. Verification, delegation
and arbitrary agent shells are not automatically intercepted. Existing command flags and explicit
Cargo, Go and Rust test environment overrides win. Child defaults are CARGO_BUILD_JOBS,
GOMAXPROCS and RUST_TEST_THREADS. A Node build must map HARNESS_RESOURCE_JOBS to its own
worker setting. There is no universal Node worker switch. Neither CPU nor memory is hard-capped.

* **Admission.** Probe numbered local files with nonblocking exclusive flock and retry after
  20 ms. Keep the descriptor in the supervisor and across exec in the child. The kernel releases
  it at last close. Descendants retaining it can prolong a slot. A child closing inherited fds
  loses backup protection if its supervisor dies. Cancel the foreground process group together.
  A nested wrapper in the same home is rejected. No FIFO, preemption or starvation guarantee.
* **Observation.** JSON shows CPU parallelism, memory and filesystem snapshot, plus active
  slot, engineer, task when known, checkout, executable basename, wait time, start, supervisor
  and direct child PID. ps CPU percent and RSS in KiB cover only that child. Short-lived jobs
  may disappear during sampling. Missing data is null. Never record argv or the full environment.
  Linux procfs may describe the host rather than a VPS container quota. macOS swap usage alone
  cannot show current pressure. Treat local metadata as private.
* **Disk.** Each job gets a fresh HARNESS_RESOURCE_SCRATCH path. Only put disposable files there.
  Tools must opt into this directory. Source and ordinary outputs remain where tools put them.
  Disk inspection uses du -sk, can be slow, and reports each path separately. Additional paths
  are measurement-only. Collection takes the same slot lock, skips busy slots, checks a real
  directory and its ownership record, then removes only idle managed scratch on explicit apply.
  No TTL or undo. A preview is a snapshot, so inspect again after jobs finish. A crash before
  marking ownership leaves an unclaimed directory for manual inspection. Do not put real data
  in the private runtime tree. Same-user malicious changes are outside this trust model.
  Existing project leases remain responsible for servers and worktrees.

## Rollout and verification

Start with observation, inventory the largest trees and leaked processes, then wrap only heavy
jobs. Compare an unchanged command mix with alternating baseline and managed rounds. Check
output hashes, elapsed time including queueing, peak concurrency, memory, failures and retries.
Keep a small foreground probe for interactive latency in production trials. If throughput falls
without a compensating pressure reduction, increase slots or remove the wrapper. Removing the
wrapper restores the original command. Drain before collecting scratch.

The [offline benchmark](../scripts/resource-bench.py) creates local parent worktrees and an actual
pinned frontend submodule per scripted agent. It needs Python 3.9+, Git and Node 18+. No registry
or model calls. Each package starts a fresh worker pool compressing 16 generated JavaScript files.
The baseline uses eight workers per build. The managed arm changes both admission and worker
count, so results cannot isolate either effect. It checks SHA-256 across every agent and arm.
Wall time includes launching commands and waiting, excludes fixture setup, previous-output
removal and digest checks. Node maxRSS is per process, not total host memory. Compare on idle
and loaded machines. Do not generalize this synthetic test to dependency installation or full CI.

```sh
(cd rust && cargo build --locked)
python3 scripts/resource-bench.py target/debug/harness
python3 scripts/resource-bench.py target/debug/harness --agents 8 --packages 12
python3 scripts/resource-bench.py target/debug/harness --agents 8 --packages 24 --slots 6
python3 scripts/resource-bench.py target/debug/harness --agents 8 --packages 12 --slots 8 --workers 1 --incremental
python3 scripts/resource-bench.py target/debug/harness --agents 8 --packages 12 --slots 8 --workers 1 --incremental --baseline-workers 1
```

The Rust integration tests exercise real foreground commands in a temporary home. The repository
Linux CI runs them through make verify. Benchmark speed is an observation, never a flaky CI gate.

## First local measurements

On a 14-core, 48 GiB arm64 Mac with Node 26.9.0, eight scripted agents ran four alternating
pairs per configuration. Each cell shows direct → managed medians. CPU sums Node user and
system seconds per batch, excluding the supervisor. RSS is the median of the per-batch medians
of each Node process's peak. All pairs matched byte for byte.

| Packages per agent, slots × workers | Batch seconds | Node CPU seconds | RSS MiB |
| --- | --- | --- | --- |
| 12, overwrite outputs, 8 × 1 | 1.379 → 0.729 | 12.145 → 4.609 | 135.5 → 117.2 |
| Same input, one worker on both sides | 0.827 → 0.778 | 4.330 → 4.404 | 118.2 → 117.1 |
| 24, clear outputs, 6 × 2 | 2.264 → 3.569 | 22.864 → 16.874 | 143.2 → 90.5 |

One worker compresses on the main thread and skips pool startup. Overwriting still rebuilds
every output. At eight slots all eight builds can run. Reducing inner concurrency was the
main opportunity here. The 47.1% elapsed reduction in the first row cannot be credited to
slot admission. The single-worker control differs by just 6% and CPU increased 1.7%.
A tighter budget reduced peak RSS but delayed completion. Initial two-slot trials also
regressed on tiny commands. Other jobs were active and host time jumped during the test
session. These small samples cannot establish a universal speedup or predict VPS performance.

## Adaptive foreground admission ([#138](https://github.com/Danceiny/harness/issues/138))

Use `harness resource run --adaptive -- pnpm run build` for an opt-in trial. Unset both
HARNESS_RESOURCE_SLOTS and HARNESS_RESOURCE_JOBS to use adaptive defaults. If present,
they are ceilings. The original fixed mode keeps its 2 × 2 default. Use one policy and
one machine home across the participating worktrees. The supervisor preserves the shared
lock and owner record in either mode.

Prefer one worker per build before adding nested parallelism. Each new arrival and each
waiter after 250 ms reads available parallelism, one-minute load and memory pressure.
Use at most eight slots. At one runnable job per CPU, stop adding inner workers. At twice
that load halve CPU capacity, rounding up. On macOS use 8 slots at normal pressure, 4 at
warning and 1 at critical pressure. On Linux reserve 512 MiB, then budget 512 MiB per slot
from MemAvailable and visible root cgroup headroom. Unknown memory allows two slots.
At least one slot stays available. These are heuristics. Nested quotas, heterogeneous jobs
and stale load can skew the estimate. Lower limits restrict new slot indices. Existing
holders drain without preemption, so a decrease is not an instantaneous hard cap.

Run the counterexample with the same four detached worktrees and pinned submodules:

```sh
python3 scripts/resource-bench.py target/debug/harness --agents 4 --packages 2 --rounds 12 --compare-adaptive
```

Every six rounds rotate all six mode orders. Each batch includes launching all four processes
and waiting for completion. Compare medians within one host. Admission time ends at lock
acquisition. Launch-to-script time also includes process startup and setup, and uses wall
clocks. Node CPU and median per-process peak RSS exclude supervisors. Output hashes must
match on each host. Node and compression library versions can change the bytes across hosts.

### Four-agent counterexample replay

On 2026-12-23, direct execution used eight workers per build, fixed used two slots × two
workers, and adaptive selected a single worker per build. Median seconds for the same batch
of four builds across 12 rounds per host, with identical output within each host:

| Host | Direct | Fixed | Adaptive | Adaptive wins vs fixed |
| --- | ---: | ---: | ---: | ---: |
| Mac arm64, 14 logical CPUs, Node 26 | 0.160 | 0.262 | 0.150 | 11/12 |
| Linux x86_64 VPS, 4 CPUs, Node 24 | 3.805 | 1.827 | 1.063 | 12/12 |

The earlier fixed result of 0.213× direct throughput varied with background load. In a
six-round Mac pilot the two-slot memory-warning policy still yielded only 0.346×. With
four slots at warning pressure, Mac admission wait fell to a median of zero. Linux chose
four slots in four rounds and two in eight. A separate six-round control with one worker
everywhere and four fixed slots gave direct/fixed/adaptive medians of 0.147/0.234/0.152 s
on Mac and 1.031/0.928/0.975 s on Linux. Reducing nested workers matters. A tuned fixed
budget can win. The single-worker path also avoids constructing Node worker pools. These
synthetic results include competing work, with no claim of a universal speedup.
