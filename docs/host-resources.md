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
| Evidence | identical deterministic checks only; mark network, secrets, API-endpoint or side-effecting checks `live = true` | dirty or untracked inputs, changed API endpoints, secrets, live tests and side effects |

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
`harness verify` and `harness queue run` take a machine-wide heavy slot when the gate actually
runs, then the place slot. A cached pass takes neither. Nested calls that already hold a slot do
not take a second one. Delegation and arbitrary agent shells are not automatically intercepted,
and an unwrapped `cargo test` still runs outside this queue. A repository that does not use
harness is not admitted here. Existing command flags and explicit
Cargo, Go and Rust test environment overrides win. Child defaults are CARGO_BUILD_JOBS,
GOMAXPROCS and RUST_TEST_THREADS. A Node build must map HARNESS_RESOURCE_JOBS to its own
worker setting. There is no universal Node worker switch. Neither CPU nor memory is hard-capped.

* **Admission.** Whoever has the exclusive flock on a numbered local file has the slot. A job in line
  looks every 20 ms and takes the queue's lock only to write
  ([why](architecture.md#a-job-in-line-for-a-host-slot-looks-without-a-lock)). Keep the
  descriptor in the supervisor and across exec in the child. The kernel releases
  it at last close. Descendants retaining it can prolong a slot. A child closing inherited fds
  loses backup protection if its supervisor dies. Cancel the foreground process group together.
  A nested wrapper in the same home is rejected. Heavy waiters are queued by priority and wait age
  under P1-2 below.
* **Observation.** JSON shows CPU parallelism, memory and filesystem snapshot, plus active
  slot, engineer, task when known, checkout, executable basename, wait time, start, supervisor
  and direct child PID. ps CPU percent and RSS in KiB cover only that child. Short-lived jobs
  may disappear during sampling. Missing data is null. Never record argv or the full environment.
  Linux procfs may describe the host rather than a VPS container quota. macOS swap usage alone
  cannot show current pressure; exhausted swap can. Treat local metadata as private. `pressure`, `waiters`,
  `interactive_slots`, `parent_slots`, `aging_per_sec` and `heavy_limit` are the P1-2 fields added
  below; all existing keys keep their names and shapes.
* **Disk.** Each job gets a fresh HARNESS_RESOURCE_SCRATCH path. Only put disposable files there.
  Tools must opt into this directory. Source and ordinary outputs remain where tools put them.
  Disk inspection uses du -sk, can be slow, and reports each path separately. Additional paths
  are measurement-only. Collection takes the same slot lock, skips busy slots, checks a real
  directory and its ownership record, then removes only idle managed scratch on explicit apply.
  No TTL or undo. A preview is a snapshot, so inspect again after jobs finish. A crash before
  marking ownership leaves an unclaimed directory for manual inspection. Do not put real data
  in the private runtime tree. Same-user malicious changes are outside this trust model.
  Existing project leases remain responsible for servers and worktrees.

## Operating P1-2: pressure, priority and parent budget

Builds on P0: the same slots, the same `harness resource run` wrapper, the same default behaviour
(`harness resource run -- <cmd>` is a `normal` heavy job). The policy is opt-in only through the
flags and environment variables below; a run with none of them behaves as before except that it is
now queued fairly. The simulator and contention traces live in
[`experiments/host-103/`](../experiments/host-103/README.md); `sh experiments/host-103/replay.sh`
replays them.

### Pressure

A pressure snapshot is one of `ok`, `elevated`, `critical`, or unavailable (`null` signals and
`available: false`). Missing data reads as `ok` and never blocks admission.

* **Linux.** PSI from `/proc/pressure/{cpu,memory,io}` (`some`/`full` avg10, avg60, avg300 and a
  `delta_total` against the previous sample) plus the process's own cgroup v2
  (`/sys/fs/cgroup` joined with `/proc/self/cgroup`: `memory.max`, `memory.current`,
  `cpu.max`, `cpu.stat`, `memory.events`, `memory.pressure`, and a `memory_ratio`). Thresholds:
  memory `avg10` ≥ 20 elevated, ≥ 60 critical; CPU ≥ 60 / ≥ 85; I/O ≥ 50 / ≥ 80; cgroup
  memory ratio ≥ 0.85 elevated, ≥ 0.95 critical; a fresh `memory.events` `max` is elevated and a
  fresh `oom`/`oom_kill` is critical. In a VPS `/proc/pressure` may describe the host while the
  cgroup describes the container; both are reported separately.
* **macOS.** `memory_pressure`'s "System-wide memory free percentage" (≤ 20 % elevated, ≤ 10 %
  critical), `sysctl -n vm.swapusage` used bytes and the delta between samples (≥ 128 MiB
  elevated, ≥ 1 GiB critical over the elapsed interval), `vm_stat` compressor pages and swapout
  deltas (pages × page size, same thresholds). **Swap in use alone cannot show current pressure**:
  a machine can sit at high swap with a healthy free percentage, so the free percentage leads and
  the deltas only raise the level. Swap that is nearly gone is current pressure: less than 1 GiB
  free, or at least 95% used, is critical even when the free percentage still looks healthy.
* **Override (tests and operations).** `HARNESS_RESOURCE_PRESSURE_FILE` points at a JSON snapshot
  such as `{"level":"elevated"}` (optional raw numbers are passed through as `signals`). A
  missing or unreadable file is reported as unavailable and reads as `ok`. This is the only way
  tests make pressure deterministic; the real host sensors are never consulted then.

**Hysteresis.** The reported level only changes after `HARNESS_RESOURCE_PRESSURE_SAMPLES`
(default 2) consecutive samples of the new raw level, and at most once per
`HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS` (default 2000 ms; 0 disables the cooldown). Samples are
stored in `$HARNESS_HOME/resources-v1/pressure.json` with `changed_at`, `changed_ms`, `changes`
and the current `pending` target, so a replay can assert that a single spike did not flip the
level. `HARNESS_RESOURCE_PRESSURE_INTERVAL_MS` (default 250 ms) throttles re-sampling: admission
probes and `harness resource status` reuse a fresh sample. Status samples once per call when the
state file is missing. One process samples at a time. On a busy machine that can take seconds, and
the jobs in line go by the last recorded level meanwhile. Pressure **only reduces heavy admission**; it never kills or pauses a
running job.

### Interactive reserve, priority and aging

`harness resource run --priority interactive -- <cmd>` (short form `--interactive`) marks a
foreground command as interactive. Interactive jobs:

* skip the heavy ceiling and may use the reserved capacity, so they do not wait behind heavy jobs
  even when the heavy slots are full or pressure is elevated;
* are ordered before every heavy waiter, however long a heavy job has waited.

The reserve is **extra capacity**: `HARNESS_RESOURCE_SLOTS` stays the number of heavy slots (as
in P0), and `HARNESS_RESOURCE_INTERACTIVE_SLOTS` (default 1 when `HARNESS_RESOURCE_SLOTS` ≥ 2, 0
for a single slot) adds that many interactive-only slots numbered after the heavy ones (total
capped at 64). Heavy admission uses a ceiling over the heavy slots: `ok` → `slots`; `elevated`
→ `slots - 1` (minimum 0); `critical` → 0. With a single slot there is nothing to reserve, so
pressure never reduces it below one. Interactive jobs may use any free slot (heavy or extra) and
are never counted against the heavy ceiling. A heavy waiter that pressure holds is admitted
anyway once it has waited `HARNESS_RESOURCE_PRESSURE_HOLD_MS` (default 5000 ms) and a heavy slot
is free, so waiting is bounded.

Heavy jobs have priority `normal` (default) or `low` (and `interactive`). Their admission score is
`base + waited_seconds × HARNESS_RESOURCE_AGING_PER_SEC` (default 10; bases 300 interactive, 200
normal, 100 low; 0 disables aging). The highest score that is eligible is admitted first; an
ineligible waiter (pressure, parent budget) is skipped, not allowed to block others. `harness
resource status` lists `waiters` in admission order with `priority`, `base_priority`,
`effective_priority`, `waited_ms` and `waited_s`. A waiter whose process is gone is dropped from the
queue on the next probe or status call and never blocks it. A zombie is gone, and so is a process whose
pid another one has now: a waiter is known by its pid and by when it started.

### Parent budget

Every slot holder is charged to a parent: `--parent <id>` if given, else `HARNESS_RESOURCE_GROUP`
(inherited by descendants), else the job's task id (explicit `--task` or the task in focus), else
a group derived from the job's own id. A child started inside a wrapped command inherits the
group through `HARNESS_RESOURCE_GROUP`. A parent may hold at most `HARNESS_RESOURCE_PARENT_SLOTS`
(default 2, 1..64) heavy slots at once; extra children of that parent wait while the parent is
over budget, and other parents' jobs are considered first — children never deadlock each other.
`harness resource status` shows `parent` and `priority` on each holder entry and each waiter.

### Environment variables (P1-2)

| Variable | Default | Meaning |
| --- | --- | --- |
| `HARNESS_RESOURCE_INTERACTIVE_SLOTS` | 1 (0 with one slot) | extra interactive-only slots (total capped at 64) |
| `HARNESS_RESOURCE_PARENT_SLOTS` | 2 | heavy slots one parent may hold (1..64) |
| `HARNESS_RESOURCE_AGING_PER_SEC` | 10 | priority points added per second waited |
| `HARNESS_RESOURCE_PRESSURE_HOLD_MS` | 5000 | longest pressure holds a heavy waiter |
| `HARNESS_RESOURCE_PRESSURE_SAMPLES` | 2 | consecutive samples before a level change |
| `HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS` | 2000 | minimum time between level changes |
| `HARNESS_RESOURCE_PRESSURE_INTERVAL_MS` | 250 | minimum time between pressure samples |
| `HARNESS_RESOURCE_PRESSURE_FILE` | — | JSON snapshot override (tests/ops; `{"level":"ok\|elevated\|critical"}`) |

Status JSON keeps `slots`, `cpus`, `memory_kib`, `filesystem` and `entries` unchanged and adds
`pressure` (level, source, `available`, `changed_at`, `changed_ms`, `changes`, raw `signals`,
hysteresis settings), `interactive_slots`, `parent_slots`, `aging_per_sec`, `heavy_limit` and
`waiters`. Never recorded: argv, the full environment, or any pressure file contents beyond the
snapshot numbers above.

### Limits and what the replay proves

Local metadata is private and advisory: two jobs can still race between the probe and the
exec (the flock is the truth), and a hostile same-user process is outside the trust model.
Pressure is an observation of the host, not a kernel quota. macOS swap in use alone cannot show
current pressure; exhausted swap can. Linux `/proc/pressure` inside a container may describe the host.

`experiments/host-103/sim.py` mirrors the rules above and replays five contention traces against
the same traces under a FIFO/no-policy baseline. On the burst trace (2 heavy slots + 1 reserved
interactive slot, 10 heavy jobs + 6 interactive probes) interactive p95 is **10 ms** under the
policy vs **950 ms** in the baseline; every job is admitted (16/16). The pressure-spike trace changes level exactly **2** times
(`ok → critical → ok`) and ignores the single spike. The starvation trace admits the
low-priority job in **2600 ms** with aging vs **4000 ms** without. The fan-out trace caps the
parent at 2 heavy holders while the other parent's job waits only **10 ms**. The dead-waiter
trace drops the dead waiter and admits the job behind it. The Rust tests in
`rust/tests/resources.rs` exercise the same behaviour through the real binary with a fixture
pressure file.

## Operating P2-1: coalesce deterministic verification and learn command costs

Builds on the evidence cache described in [architecture](architecture.md#verification-results-are-cached-against-the-tree): a passed check is remembered against the tree identity. P2-1 (#105) extends what that identity covers, lets equivalent checks that run at the same time share one execution, lets a project mark checks that must never be cached, and learns what each check costs. Everything is optional or additive: a project that declares none of the new keys keeps its exact cache keys, receipts and output lines. The offline experiment and replay live in [`experiments/host-105/`](../experiments/host-105/README.md).

### Extended cache inputs

A project declares inputs beyond the tracked and untracked files of its working tree in `.harness/project.toml`:

```toml
[[gates.input]]
kind = "toolchain"          # or "command": both run `value` in the repository root
value = "rustc --version"

[[gates.input]]
kind = "file"
value = "Cargo.lock"

[[gates.input]]
kind = "env"
value = "RUSTFLAGS"
```

* `command` and `toolchain` run `value` through `/bin/sh -c` in the repository root with a short timeout (15 s) and hash its exit code and stdout. `toolchain` is a synonym that names the intent. A command that fails or times out is **unknown**.
* `file` hashes the content of the file at `value` (relative to the repository root); a missing file is the explicit state `absent`, not an empty hash.
* `env` hashes the value of the environment variable `value`; unset is the explicit state `unset`. Only a digest enters the key — the raw value is never stored in any state file. A name that looks like a secret (`TOKEN`, `SECRET`, `PASSWORD`, `CREDENTIAL`, `API_KEY`, `ACCESS_KEY`, `PRIVATE_KEY`) is **ignored**: it is never hashed and never decides cache reuse. Prefer non-secret build flags such as `RUSTFLAGS` or `CARGO_BUILD_JOBS`.
* **Dirty submodules** need no configuration: for every git submodule reported by `git submodule status --recursive`, the submodule's path, HEAD and a digest of its working-tree status and content id are folded into the key. An uncommitted edit inside a submodule changes the superproject's key and forces a miss; reverting it returns to the clean key and hits. An **uninitialised** submodule (status `-`, its directory holds no repository of its own) has no working tree to scan: only its path, pinned commit and an `uninitialised` token are folded in, and no git process is started in its directory — the superproject's content id already covers the gitlink. Initialising it at the pinned commit turns the token into its own working-tree digest; a baseline path that is no longer a repository of its own (an uninitialised submodule recorded by an older task) is reported untouched and never asked of git. The git commands harness reads a repository with pass `-c submodule.recurse=false`, so a `submodule.recurse=true` in your git configuration neither changes the result nor multiplies the work, and your configuration is never modified.

All declared inputs and submodule states are computed once per evaluation pass and are included in `command_key`, in every `part_keys` entry, and in the reader's tree identity (`content_unwritten`). A changed input — a new toolchain output, a changed file, another env value, a dirty submodule — changes the key and forces a miss. An **unknown** input (a failing command, an unreadable file, a malformed declaration) disables the cache for that pass: the key is empty, so every check runs and nothing is remembered — never a false hit. With no declarations and no submodules, the key is byte-identical to what it was before #105.

### Joining equivalent checks in flight and recovering failed producers

Two processes in the same checkout (two sessions, `harness verify`, `harness dod check`, `harness done`) that compute the same cache key at the same time do not both run the command:

* The first **producer** writes an in-flight claim at `<engineer home>/projects/<project>/checkouts/<checkout>/inflight/<sealed key>.json` (pid and when that process started, the claim's own start, timeout, label, and the pids waiting on it). It runs the command — taking the place gate slot for `verify`, as before — and, on a pass, publishes the receipt to `dod-cache.json` before releasing the claim.
* A second process **joins in flight**: it waits on the claim and reuses the producer's evidence id when the receipt lands, with the detail `joined in flight: E-…`. A joiner takes no second place slot; if it already holds one for an earlier part of the same gate, it releases it while waiting.
* A claim whose process is gone, or whose start is older than the command's timeout plus a short grace, is **stale** and is taken over. A producer that fails, exits non-zero, times out, or dies publishes no receipt, so its waiter takes the claim over and runs the command for itself; a failed run never becomes a pass for a waiter.
* A waiter waits at most the command's timeout plus grace, so it never hangs forever. Joining applies to `harness verify` (whole and per part), `harness dod check`, `harness done` and the gate's parts.

`--whole` still forces the whole gate to run; it does not wait on a claim someone else holds.

### Live tests are never cached

A check that talks to the network, needs secrets or changed API endpoints, or has side effects can be marked live so it always runs:

```toml
[[dod.item]]
id = "smoke"
text = "Staging smoke test passes"
run = "make smoke"
live = true

[[gates.part]]
id = "e2e"
run = "make test-e2e"
reads = ["e2e/**"]
live = true
```

A live item is never served from a receipt, never writes a receipt, never joins in flight and always runs when a check is allowed to run. Under `harness dod check --no-run` (and the stop hook, which runs nothing) it is reported `skip` with `live check: always runs, never cached — run the check`, not left failing forever and not a cached pass. A live gate part always runs too; non-live parts still cache per part. A gate with any live part writes no whole-gate receipt (so the whole gate cannot be skipped on a later pass), and `harness prove` does not seed receipts for it. Turning an accepted item from `live = true` to false asks the human, because it lets the check be cached again.

### Learned p95 cost and avoided executions

Each completed execution records its evidence duration (`duration_s`) for its cache key in `<checkout>/dod-costs.json`: the last 50 valid samples per key, the number of avoided executions, and the avoided seconds. With no completed sample, the detail line is exactly what it was before; after the first sample it carries the learned cost:

* **p95** is nearest rank over the last 50 samples: rank = ceil(0.95 × n), 1-based. Twenty samples 1..20 give 19.0 s; fifty samples 1..50 give 48.0 s. Fewer than 20 samples is `unknown` (`n<20`), never zero, following the [disk-budget](disk-budget.md) convention.
* Every cache hit and every joined-in-flight reuse counts as one **avoided execution**. While the key's p95 is unknown only the run count grows and `avoided_s` stays null; once known, each hit adds the current p95 to `avoided_s`.
* A cached hit's line reads `cached: unchanged since <at> (p95 12.3s, n=24; avoided 3 runs ≈ 36.9s)`, or `(p95 unknown: n=4<20; avoided 1 runs)` below 20 samples.
* `harness resource costs` lists each key read-only: part id or key, command, sample count, p95 (or unknown), hits, avoided runs, joined count and avoided seconds; `--json` gives `schema: harness.resource.costs/v1` with one row per key.

```sh
harness resource costs
harness resource costs --json
```

State is local to the checkout under `<engineer home>/projects/<project>/checkouts/<checkout>/`, like the verdict cache: sibling worktrees never share receipts, in-flight claims or learned costs.

### Limits

* A joiner learns of a producer's failure only when the claim is released without a receipt (or its process or timeout goes stale); it then runs the command itself. The client cannot see the producer's output log until then.
* A live check always runs: it is never cached, never joined, and holds the verify slot each time.
* Input commands run once per evaluation pass with a 15-second timeout; they are hashed by exit code and stdout, so nondeterministic output (a timestamp in a version banner, say) makes every pass a miss — mark such an input as a `file` or `env` instead.
* p95 is learned per exact cache key. Editing a check command or any input gives a new key that starts with no samples, so the first hits on a new key report `p95 unknown` until 20 executions of that exact key have completed.
* All of this is local state on one machine; nothing is shared with other engineers or other machines.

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

## Remote Linux workers ([#106](https://github.com/Danceiny/harness/issues/106))

P3-1 is a **design and an offline simulator, not routing to real hosts yet**. The model is
[`experiments/host-106/`](../experiments/host-106/README.md) (synthetic local and Linux worker
stand-ins, no network); the pure policy functions it mirrors are `rust/src/remote_route.rs`,
with no command or I/O wired to them.

Routing is enabled only after a proof passes. The job's inputs are classified as `public`,
`private` or `secret`. `private` data never leaves. A `secret` never leaves unless that exact
path and content SHA-256 are separately authorized; any change is refused again. `public`
paths must match an explicit allow-list. The transfer manifest carries paths, sizes and
SHA-256 only, never values. The receiver recomputes the manifest digest from the bytes it got
and refuses a mismatch before executing; the sender verifies the returned output digest and
that it equals the local run's digest. A compatible worker must satisfy the job's OS,
architecture and toolchain, and a platform-sensitive job only runs where the platform equals
the local one. Bytes, seconds and requests have session limits; a pre-flight estimate over a
limit stays local without sending anything, and the actual runtime is checked again after an
attempt. Whenever routing is refused, fails, is tampered with, is not equivalent or is not
estimated faster than local, the job runs on the local worker, and provenance records the
worker, input digest, output digest, refusal and phase times; the local fallback still pays
for any remote phase already spent.

In the synthetic 23-case workload, 6 eligible jobs take 15.9 s routed end-to-end including
pre-flight, transfer out, queueing, remote compute, transfer back and verification, against
51.7 s local-only (3.252×). All 23 outputs equal the local-only digest. The other 17 cases
stay local with named refusals (`secret-local`, `data-boundary`, `platform-incompatible`,
`cost-limit-bytes`, `cost-limit-time`, `cost-limit-requests`, `benefit-below-local`,
`local-only`, `routing-not-proven`, `digest-mismatch-input`, `digest-mismatch-output`,
`remote-failure`, `runtime-time-limit`, `non-equivalent-output`). Five injected adversarial
fallbacks waste 68.4 s, so the all-cases routed total (869.9 s) exceeds local-only (837.2 s);
that cost is reported, not hidden. Nothing here was run against a real remote host or a real
network.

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

See the [disk budget RFC](disk-budget.md) for the proposed protocol and rollout gates.

## Existing disk usage

Pass an existing Cargo target directory to `harness resource disk --path target`. A regular
.rustc_info.json marker enables separate measurements for deps, incremental and build under
debug and release. Components overlap the parent. Custom profiles and cross-target trees
remain in the parent total. Each measurement runs du separately, so hard links and concurrent
changes make these figures unsuitable for forecasting released space.

External entries remain observe_only even with --apply. Managed scratch reports idle, busy
or removed. Removal describes a directory operation, with no guarantee about free blocks.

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

`--adaptive` combines with [P1-2](#operating-p1-2-pressure-priority-and-parent-budget). An adaptive job waits
in the same queue, with the same priorities, pressure levels and parent budget. Its load and memory estimate can
only lower the number of heavy slots and workers further. Holders already running count against that lower number.
Jobs that share a parent, such as one task, are still limited to `HARNESS_RESOURCE_PARENT_SLOTS` (default 2).
Re-measured on 2026-12-24 after the merge, in
[`experiments/host-138/`](../experiments/host-138/README.md): an explicit slot or worker ceiling caps even
the adaptive plan, and elevated pressure holds a heavy adaptive job behind a holder on a two-slot ceiling
until pressure recovers.

### Four-agent counterexample replay

The 2026-12-23 table below was taken before adaptive was combined with P1-2; it is kept as history.
On 2026-12-24 the same command (`--rounds 12 --compare-adaptive`, four agents, two packages) was
re-run on the current main build (`f10fc83`, v0.2.8 plus P1-2; Mac debug built with rustc 1.96.0,
Linux debug built on a VPS with rustc 1.101.0). Direct used eight workers per build, fixed used
two slots × two workers, and adaptive stayed within its default ceilings (4 slots × 1 worker on Mac
in every round, 4 slots in 6 and 2 slots in 6 rounds on Linux `s4`, 4 in 4 and 2 in 8 on `s5`).
Medians of the batch of four builds; output matched byte for byte within each host:

| Host | Direct | Fixed | Adaptive | Adaptive wins vs fixed |
| --- | ---: | ---: | ---: | ---: |
| Mac arm64, 14 logical CPUs, Node 26.10.0 (load 13–21, memory warning) | 0.233 | 0.471 | 0.394 | 9/12 |
| Linux x86_64 VPS `s4`, 4 CPUs, Node 22.22.2 (quiet) | 2.799 | 1.155 | 0.707 | 12/12 |
| Linux x86_64 VPS `s5`, 4 CPUs, Node 22.22.2 (quiet, repeat) | 3.771 | 1.669 | 0.922 | 12/12 |

Launch-to-script / admission / Node CPU / peak RSS medians on the same runs:

| Host, mode | Launch ms | Admission ms | Node CPU s | Peak RSS MiB |
| --- | ---: | ---: | ---: | ---: |
| Mac, direct / fixed / adaptive | 98.0 / 243.5 / 219.0 | 0 / 126.0 / 87.5 | 1.442 / 0.904 / 0.735 | 111.2 / 67.2 / 57.6 |
| Linux `s4`, direct / fixed / adaptive | 71.5 / 597.5 / 136.0 | 0 / 512.5 / 52.0 | 10.589 / 3.637 / 1.529 | 137.9 / 76.5 / 59.0 |
| Linux `s5`, direct / fixed / adaptive | 81.0 / 683.5 / 165.0 | 0 / 595.0 / 5.5 | 13.133 / 4.408 / 1.695 | 127.8 / 74.9 / 57.7 |

Adaptive was 1.20× faster than fixed on Mac (0.59× direct: the shared Mac was busy, so direct with
eight workers per build still won) and 1.63× / 1.81× faster than fixed on the two VPS hosts (3.96× / 4.09×
direct), with lower Node CPU and peak RSS. A six-round control with one worker everywhere and four
fixed slots gave direct/fixed/adaptive medians of 0.347/0.717/0.852 s on Mac, 0.456/0.562/0.545 s on
`s4` and 0.600/0.618/0.724 s on `s5`: much of the gain comes from fewer inner workers, and a tuned
fixed budget can match or beat adaptive. The synthetic workload, background load, different Node
versions across hosts and the limited rounds remain limits of these numbers; the full tables and
raw rows are in [`experiments/host-138/`](../experiments/host-138/README.md).

The 2026-12-23 table, measured before the P1-2 merge: direct execution used eight workers per build,
fixed used two slots × two workers, and adaptive selected a single worker per build. Median seconds
for the same batch of four builds across 12 rounds per host, with identical output within each host:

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

## Recover existing space

Run these previews from the checkout whose data you own. Each apply scans again.
Keep other writers stopped during maintenance, including older installations, retention
jobs and external build tools. Use a trusted local filesystem with working advisory locks.
A directory listing is not a promise about free blocks.

```sh
harness resource archive
harness resource reclaim --path target
```

**Session evidence.** Review the preview before running `harness resource archive --apply`.
It visits this project's dated sessions directories before today. It skips linked, oversized
(over 64 MiB) and non-shrinking JSONL snapshots. Logs, indexes and retention dates stay in place.
Each private gzip file is synced, reopened and compared byte for byte. The session pointer
changes before the plain file is removed. If interrupted, rerun the same operation. A different
destination stops the batch without replacing it. Earlier completed files stay committed.
Use `harness resource archive --restore` to preview reversal, including today, and
`harness resource archive --restore --apply` to restore before downgrading or using a
plain-file reader. Allow enough free space for both forms during each conversion.

New session snapshots use gzip by default when compression saves space and the restored
bytes match the original. Set HARNESS_ARCHIVE_TRANSCRIPTS=0 to keep new snapshots plain.
Automatic migration of older snapshots requires HARNESS_MIGRATE_TRANSCRIPTS=1.
With that setting, each session-end hook can migrate at most one older snapshot.
It considers up to 8 MiB of candidate content, minimum 1 KiB per file.
Use the explicit batch for larger records.
The snapshot must be independent. A hard link to a tool's live file is skipped during
migration while another name exists. External consumers must follow the kept path or
read gzip directly. These options do not enable build cleanup.

**Cargo.** Stop builds before `harness resource reclaim --path target --apply`.
Select target or rust/target relative to the repository root. Only completed rustc
incremental sessions under debug or release are eligible. Tracked outputs, busy locks,
unrecognized files and linked directories prevent collection of the affected tree.
Only known cache files are unlinked. The next edit may compile more slowly. Cargo locks,
dependencies, binaries, Go modules, package stores and arbitrary paths are never collected
by this operation. No automatic adoption of old build directories.

## Automatic cold cache reclamation

**Pressure recovery is on by default.** Session start, prompt, stop, session end,
`harness brief` and the end of a foreground `harness resource run` sample free bytes on
the volume containing ~/work. At or below 3% free a low-priority worker discovers all six
cache kinds and eligible cold Cargo builds across checkouts. It checks again before each
batch and stops at 4% free. Both thresholds scale with volume capacity. No resident daemon.
If pressure persists, the next event retries after 30 seconds for an incomplete pass or
15 minutes for a completed one. A single machine lock prevents concurrent recovery passes.
Use `harness resource status` to see cache_recovery, its watermarks and last receipt.

Discovery skips links, other volumes, evidence directories and directories owned by others
or writable by group or world. A managed build holds a slot through its child. The worker
yields to occupied slots during discovery and rechecks admission before deletion.
It also requires lsof, checks for independent Go compilers and respects Cargo and Gradle
locks. Open-file and process checks are snapshots. Use a shared machine home and the
resource wrapper to exclude new builds during deletion.

Set cache_workspace in the engineer's [resources] table for another trusted absolute
directory. A nonstandard HARNESS_HOME requires this explicit root. Set auto_reclaim to
false or HARNESS_HOUSEKEEPING=off to disable background recovery. HARNESS_RESOURCE_AUTOCLEAN
also applies to pressure recovery, including tool lists and off.

**Inventory a workspace.** Run from outside the trusted directory. The first command previews,
the second rechecks before applying. Each row reports a cache root, item count, logical and
allocated bytes and the outcome. Allocated bytes count filesystem blocks. Snapshots, shared
blocks and concurrent writers affect the change in volume free space.

```sh
harness resource prune --under ~/work --cold-builds
harness resource prune --under ~/work --cold-builds --apply
```

With --under all six tools are selected unless narrowed by flags such as --go. Stay on
one filesystem, skip symlinks, Git internals, .harness and package stores. Go and Gradle
caches use markers. Other tools require a Git checkout. Global caches outside the directory
are never used as a fallback. Go traverses shards once, checking open handles, markers and
admission at each commit. --cold-builds also tries all three Cargo cold modes below for
Harness projects, respecting their age, lock and checkout requirements. Checking independent
users requires lsof. If incomplete is true, inspect scan_errors and the individual rows.
Non-Go previews reaching a batch limit report partial. Apply continues in batches.
Stop independent writers before applying. Foreground jobs never wait for workspace traversal.

By default, `harness resource run` collects existing caches for the directly invoked tool.
It recognizes go, tsc/npm/pnpm/yarn/bun/npx, cargo/rustc, gradle/gradlew,
php/phpunit/composer and python/python3/pytest/py.test. Shells and make do not imply
any tool. Set HARNESS_RESOURCE_AUTOCLEAN=off to disable or auto to restore the default.
A comma-separated selection of go, ts, rust, java, php and python overrides detection.
Select one or more tools to preview manually. Adding --apply rescans and removes eligible entries.

```sh
harness resource prune --go --ts --rust --java --php --python
harness resource prune --rust --java --apply
HARNESS_RESOURCE_AUTOCLEAN=off harness resource run -- cargo test
HARNESS_RESOURCE_AUTOCLEAN=go,ts harness resource run -- make test
```

Only successful jobs trigger the separate per-tool scan. Allow one completed sweep per selection
and resolved roots per 24 hours. A batch stops after 512 entries or once the selected
logical size reaches 256 MiB. A full batch can continue on the next success.
Automatic errors do not change the build exit code. The admission lock excludes new
cooperating jobs during removal. Any busy slot, including an inherited slot, defers it.
All writers must share the same local HARNESS_HOME and use the wrapper. Leave automation
off for caches used by independent writers. Stop such writers before manual apply.

* Go uses GOCACHE or the local Go tool's cache setting. Require a Go cache marker and
  matching two-digit shard. Check action keys and data SHA-256. Skip custom cache
  programs, executable directories, data files above 256 MiB, modules and fuzz inputs.
* TypeScript considers ignored, untracked .tsbuildinfo files in the current Git checkout.
  Check compiler metadata and skip files above 16 MiB, node_modules, vendor, dist and
  release directories. No package manager prune, dependency uninstall or output cleanup.
* Rust checks completed incremental sessions in ignored, untracked target or rust/target
  directories. Require Cargo and session locks and only known cold files in each session.
  Keep binaries, dependencies and lock files. An object also linked in the same
  profile's deps as a .rcgu.o keeps that copy. Other hard links block removal.
* Java checks Gradle task cache keys under GRADLE_USER_HOME (default ~/.gradle) in
  caches/build-cache-1 and takes a file lock before removal. Keep project outputs,
  Gradle dependencies and Maven repositories.
* PHP checks ignored, untracked PHPUnit result JSON in .phpunit.result.cache or
  .phpunit.cache/test-results. Test ordering by failure or duration may change.
  Keep vendor and application caches.
* Python checks ignored, untracked CPython bytecode in __pycache__ with corresponding
  sources. Skip .venv, venv, site-packages and external caches.
* All use a seven-day modification age. Go refreshes timestamps on use, while TypeScript
  metadata may be read without being rewritten. The next build may rebuild metadata.
  Skip other links and recheck file identity and timestamps before unlinking individual files.
  Report logical bytes, which may differ from free-space changes. Rerun after interruption.

Run tests/go-ts-stock.sh from the repository root after building the debug binary.
It needs Go, Node and tsc (or an absolute TSC path). It ages only disposable fixtures,
then proves offline reconstruction and compares application outputs.

### Idle Cargo registry dependencies

From outside an idle checkout, run the executable with that checkout as its working directory.
Preview with `harness resource reclaim --path target --cold-deps`, then add `--apply` to rescan
and remove eligible files. This separate mode requires an ignored debug/deps directory and all
its files to be at least 24 hours old. It matches only single-link registry rlib and rmeta files
against rustc dep-info and file headers. Binaries, project libraries and release outputs stay.
The next build can recompile dependencies. The current user's open files and working directories
are checked with lsof (including shells), then three existing Cargo locks must be acquired
without waiting. Missing evidence skips the checkout. These checks do not detect a dormant
agent with no open handles or coordinate tools bypassing Cargo. Use only on idle checkouts.
Reported bytes are logical file sizes, not physical space saved.

### Old Cargo test executables

Use `harness resource reclaim --path target --cold-tests` for a separate preview.
Invoke the executable with its working directory set to an idle linked checkout from outside it.
Apply only after confirming the checkout has been retired. Adding `--apply` rescans it.
Do not combine this mode with `--cold-deps`.

The checkout must be clean and unlocked with HEAD included in the local origin/main reference.
A command referencing the checkout, an open handle, a working directory inside it, or
missing process information prevents cleanup. All files in debug/deps must be at least
24 hours old. The directory timestamp alone can change during library cleanup.
Only single-link executables matching a test fingerprint, rustc output rule and native
binary header qualify. Cargo locks are taken without waiting. Normal programs, release
files and build scripts stay. Cargo rebuilds the tests when needed.
Process checks are snapshots. An idle agent with no visible reference or a future direct
invocation cannot be detected. Never schedule this for shared or active checkouts.

### Older project libraries

Preview with `harness resource reclaim --path target --cold-project` from outside a retired
linked worktree, using that checkout as the child process working directory. Use one mode
per invocation. Adding `--apply` repeats the checks. The same Git, process, age and Cargo
lock guards as for test programs apply. A local src/lib.rs output rule and a matching
library fingerprint must identify both the rlib and rmeta. Keep the newest complete
generation of each crate, ties, hard links, and pairs matching a top-level library size.
Keep fingerprints and sources. Rebuilding a previous configuration may recompile the library.

## MCP stdio instances across processes

Every session that opens a stdio MCP server spawns one child per connection. A client that crashes
or reconnects without stopping the old server leaves the old server behind; under one Codex parent,
twenty-one `kimi-cu` instances were once found (#637). `harness resource mcp` lists each live
stdio instance across processes with its RSS and CPU, its parent, its stdio holders, its ownership
and the evidence for the judgement, and hides sensitive arguments. The scan is explicit: no hook
runs it (`ps` and `lsof` take far longer than a hook has). On macOS it waits for `lsof` as long as
it waits for `ps`: five seconds on a quiet machine, and `HARNESS_PATIENCE` when the machine is busy.

```sh
harness resource mcp
harness resource mcp --service kimi-cu
harness resource mcp --service kimi-cu --json
harness mcp relay -- kimi-cu mcp -s user
harness resource mcp --service kimi-cu --apply --grace 10m
```

**Ownership is evidence, never a name.** A process is `harness`-managed only when a launch receipt (written by `harness mcp relay -- <server>`,
a transparent `exec` that leaves stdio untouched) or a matching process lease (`harness lease add process <pid>`, including those the hooks register)
names its pid **with the same start token** the leases use (`tick N` on Linux, `ps lstart` on
macOS). A record whose start token differs is stale (the pid was reused): it is never matched, and
`--apply` prunes it without signalling anything. Everything else is `external`, diagnose-only.

**Judgement and what is never killed.**

| State | Meaning | Reclaimed? |
|---|---|---|
| `active` | parent alive, or stdio peers still held by a live consumer | no |
| `idle` | parent alive, stdio peers closed (client dropped the connection) | no, while the parent lives |
| `shared` | stdio peers held by more than one live process, or a process-group leader with live members after its parent is gone | no |
| `orphan` | parent gone and no live stdio holder | only `harness`-managed, after the grace period |
| `unknown` | stdio or a lease could not be checked | no |

A server's own descendants that inherited its descriptors are its family, not consumers. When
several instances of one service share a parent, the report marks the group redundant and says
where they came from (the parent's pid and start) and what to do about it: close the extra sessions
or restart the client, or stop the extra pids; harness never stops active or external instances.

**Reclamation is graced and idempotent.** `--apply` records the first observation of each managed
orphan under `$HARNESS_HOME/engineers/<name>/mcp-orphans.json`, keyed by `pid:start`; the
observation time never moves while it stays orphaned. Only after `--grace` (default 10m) does a
later `--apply` stop it, through the same guarded stop a lease release uses (start token checked
again just before signalling, never the harness itself or its ancestors). A due process lease is
released through `harness lease release` instead. The receipt is removed once the process is gone;
reclaiming again is a no-op. `--apply` reports the state after the action. Raw argv is never printed
or stored: option values whose name marks a secret (`--api-key`, `--token`, `password=`, ...),
credential shapes and high-entropy spans from the existing redaction rules are masked. Tests cover
abnormal exit, live consumers, a shared stdout and PID reuse using harmless stand-in processes and a
scratch home; nothing touches a real `kimi-cu` or a real agent's MCP processes.
