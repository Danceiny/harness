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
python3 scripts/resource-bench.py target/debug/harness --agents 8 --packages 12 --slots 6 --workers 1 --incremental
```

The Rust integration tests exercise real foreground commands in a temporary home. The repository
Linux CI runs them through make verify. Benchmark speed is an observation, never a flaky CI gate.
