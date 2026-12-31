# Multi-agent frontend workspaces and the LayerFS roadmap

[简体中文](layerfs-roadmap.zh-CN.md)

## Decision and scope

Several tasks on one host start at the same parent commit, edit the same frontend submodule independently and build it. Which approach delivers more correct results at lower host cost? Measure dependency setup, source copying, redundant computation and queuing separately. If Git with a shared package cache resolves the main bottleneck, keep that simpler path.

Git worktrees remain the default for these experiments. [Parallel lanes](concepts.md) now prefer LayerFS for four or more tasks with a matching local baseline. They keep the linked Git worktree and mount until explicit cleanup. Harness tracks ownership, selects environments, coordinates concurrency, checks results and releases resources it created. Keep the single binary, files and locks. Leave mounts, snapshots, copy-on-write and storage reclamation to LayerFS. Reuse existing package managers and avoid adding a resident scheduler.

- The [existing experiment](../experiments/layerfs-demo/README.md) exercised scripted writes. Mock dependencies cannot predict real frontend build costs. On Linux, backend exit may lose uncommitted changes. On Mac, an unresponsive mount may block even path access. Validate each platform separately.
- [Identity detection](../rust/src/layerfs.rs) already distinguishes project from checkout. Share budgets within a project and keep execution state separate across branches. Reuse this detection and never infer identity from directory names.
- The [host resource design](host-resources.md) and [prior issues](host-resource-issues.md) cover admission, reclamation and verification reuse. Distinguish shipped features from experimental prototypes. Closed issues below provide starting points and counterexamples. New behavior needs its own evidence.

## Priorities

Each row describes a testable requirement. Track each P0 in one issue and start with experiments. For later groups, check related issues and mainline first, citing existing tests wherever they suffice. Open new issues only for independently deliverable gaps with no work in progress.

| Requirement | Priority and owner | Reuse | Additional acceptance criteria |
| --- | --- | --- | --- |
| R01 | P0-A Controls | LayerFS demo | Run identical inputs on Git and LayerFS, recording actual backend and failures |
| R02 | P0-A Real frontend | #102 | Read parent gitlink, verify submodule revision, run the same build and check outputs |
| R03 | P0-A Host cost | #99, #138 | Correlate batches, tasks and host samples, separating setup, execution and cleanup |
| R04 | P0-C Lifecycle | #182, #388 | Retry creation, inspection, retention and release safely, leaving unknown resources untouched |
| R05 | P0-C Backend adapter | Existing identity detection | Create and query through LayerFS, recording version, capabilities and fallback reasons |
| R06 | P0-C Task binding | #261, #182 | Bind project, task, backend workspace and starting commit, confirming ownership after path changes |
| R07 | P0-C Recovery | #503, #388 | Simulate backend exit and lease interruption, verify restored content and list lost writes |
| R08 | P0-B On-demand setup | #102 | Initialize only required submodules and skip installs for source-only tasks |
| R09 | P0-B Prepared environments | #102, #104 | Compare shared package caches with prepared environments, isolating writes per task |
| R10 | P0-B Concurrent setup | #105 coalescing | Allow one producer per input and let waiters compete again after failure |
| R11 | P0-B Invalidation and isolation | #102 | Reject stale environments after lockfile, platform or ABI changes and prevent cross-task probe visibility |
| R12 | P1 Verification reuse | #105, #9, #18 | Require declared determinism and equivalent inputs for cross-workspace hits |
| R13 | P1 Build caches | #104 | Prefer native caches, check cold and warm output equivalence and allow independent eviction |
| R14 | P1 Incremental inputs | #105 | Include untracked files, dirty submodules, toolchain and environment, rerunning on missing inputs |
| R15 | P1 Evidence references | #223 | Trace each task to the original run and reason for reuse, executing live checks afresh |
| R16 | P1 Budget hierarchy | #100, #103, #138 | Apply both host limits and project shares, avoiding long queues for short tasks without pressure |
| R17 | P1 Cost prediction | #99, #105, #138 | Record prediction error and fall back to adaptive admission when inputs are insufficient |
| R18 | P1 Service leases | #104, #182 | Count build service and watcher owners and reclaim only after the last user exits |
| R19 | P1 Disk reclamation | #101, #388 | Show candidates, retention reasons and actual space released, protecting dirty workspaces and live leases |
| R20 | P2 Worker selection | #106 | Include transfer, queue and setup costs and dispatch only tasks explicitly eligible for remote execution |
| R21 | P2 Remote environments | #106, #102 | Recheck versions and dependencies on the target, keeping native modules platform-local |
| R22 | P2 Remote evidence | #106, #223 | Check provenance and inputs, mark disconnected runs unknown and automatically retry only idempotent work |

## P0 coordination

**P0-A pins inputs.** In an isolated directory record the parent commit, submodule path and target commit, lockfile, tool versions, build command and expected outputs. Verify sources and establish a single-task baseline on each host. If LayerFS imports only expanded source snapshots, report import time and space separately and state which Git metadata and submodule operations were covered. Snapshot builds establish file visibility. Verify commit, switch and write-back separately.

**P0-B selects the smallest environment.** L0 covers source inspection, L1 backend, L2 frontend, L3 integration and L4 browser end-to-end tests. Prepare declared requirements and account for upgrades. Reuse the package manager's content store. Key preparation by trust domain, submodule revision, manifests and lockfiles, install options, patches, runtime ABI, package manager version, OS, architecture and local compilation conditions. Disable sharing for undeclared script inputs. Isolate build output, temporary files, mutable dependency directories and browser profiles.

Under a local per-key lock, the producer installs in a temporary directory, verifies and atomically publishes a completion marker. Waiters recheck the marker and inputs after acquiring the lock. Interrupted work cannot qualify for reuse. Allowlist shared content, excluding environment files, credentials, sockets, logs and user state. When write isolation is uncertain, use independent installs with a shared download cache. Test interrupted production, changed lockfiles and ABIs, concurrent writes to identical paths and baseline readback.

**P0-C records ownership before acting.** Outside the mount, record creation intent, task, project, backend, branch, starting point, lease and last confirmed durable commit. Cross-check mount information against the backend workspace list before handing off. Stop writes and cleanup on uncertain identity. Report preflight fallback to Git as a separate group. After a failure during writes, preserve the workspace and inspect commits and pending edits before choosing recovery or reconstruction. Probe potentially blocking mounts in separate processes, isolate timed-out backends and avoid recursive scans there. Before release, recheck ownership, active users, dirty state and unexported commits. Explain any refusal.

## Two-platform experiment and decision criteria

Run locally on a Mac and Linux VPS, separately reporting machine class, available resources, filesystem, backend and tool versions. Use the pinned experiment link below and keep sanitized results in `experiments/layerfs-frontend/`. Retain the reproduction manifest locally. Share anonymous samples, workload descriptions and aggregates only, removing private addresses, paths, commit identifiers, source, raw logs and environment values.

| Group | Workspace and preparation | Main comparison |
| --- | --- | --- |
| A | Git with separate installs | Traditional baseline |
| B | Git with shared package store and separate install directories | B vs A measures download and unpacking cost |
| C | Git with on-demand setup and adaptive scheduling | Existing optimizations together |
| D | LayerFS source baseline with B's install policy | D vs B isolates source workspace effects |
| E | LayerFS prepared dependencies with D's scheduling | E vs D measures setup reuse |
| F | LayerFS prepared dependencies with C's scheduling | F vs E measures scheduling, F vs C overall benefit |

Run B and D first, adding other groups as feasible. When scheduling and dependencies both change, report only their combined effect. Distinguish skipped, fallback and failed groups. Pin offline inputs. Include first import and environment creation in cold starts. Report reuse count and amortized warm costs. Increase concurrency through 1, 4, 8, 16 and 32 tasks, recording resource limits. Alternate order across repeated trials. Give each task a unique change in an independent directory and check outputs, sibling views, baseline and leftovers. Distinguish concurrent scripts, independent build processes and model-driven tasks.

- Effective throughput counts correct, isolated results per batch wall time. Report failure rate, queue, setup, build, cleanup and short-task latency, with p50 and p95 or raw ranges for small samples.
- Report cumulative process-tree CPU time. Prefer host memory pressure and peak increase, noting sampling interval and possible shared-page double counting. Separate logical size, baseline and added physical storage. Mark shared blocks unknown when attribution is unreliable. Summing directory sizes cannot establish savings.
- Proposed rollout targets are at least 50% less added physical storage, 60% less setup time and 20% higher effective throughput. Retain at least 95% of short-task throughput and limit p95 latency growth to 15%. Unmeasured criteria remain open. Replay the lightweight counterexample from #138 with unrestricted, fixed and adaptive admission.
- Halt rollout on cross-workspace writes, incorrect reuse or silent loss. Decide separately by platform and workload. Where targets are missed, keep Git and use phase measurements to prioritize dependencies, scheduling or backend work.

## Dependencies and delivery order

Pin R01–R03 inputs and controls in week 1, validate R04–R07 in parallel in weeks 1–2 and test R08–R11 cold starts, warm starts and contamination in weeks 2–4. Choose product interfaces after the P0 experiments. In weeks 4–6, complete R14 before R12, R13 and R15. Keep current coalescing within a checkout and require independent negative controls for cross-workspace reuse. Use R03 observations for R16–R19 in weeks 5–7. Apply R11, R15 and R16 to R20–R22 in weeks 8–10. In weeks 10–12, repeat with concurrent model-driven tasks through interruption, recovery, delivery and cleanup before considering platform-specific rollout. These dates are estimates. Rollout depends on evidence from both platforms.

## First experiment and decision

The [experiment](https://github.com/Danceiny/harness/blob/9e011776bc0a73e527e47b98725d842f26a7275c/experiments/layerfs-frontend/README.md) provides standalone scripts. Workspace and scheduling defaults stay unchanged. Track six incremental groups, referencing the prior work above and leaving closed infrastructure issues closed.

| Priority | Gap | Dependencies |
| --- | --- | --- |
| P0-A [#534](https://github.com/Danceiny/harness/issues/534) | R01–03 Real submodule controls and measurement | Existing demo and budget sampling |
| P0-B [#535](https://github.com/Danceiny/harness/issues/535) | R08–11 Prepared environments and invalidation | A for controls, C for write isolation checks |
| P0-C [#536](https://github.com/Danceiny/harness/issues/536) | R04–07 Ownership and recovery | A's mounts on both platforms |
| P1 [#537](https://github.com/Danceiny/harness/issues/537) | R12–15 Cross-workspace verification and caching | B, C |
| P1 [#538](https://github.com/Danceiny/harness/issues/538) | R16–19 Budgets and service leases | A, C |
| P2 [#539](https://github.com/Danceiny/harness/issues/539) | R20–22 Remote execution and evidence | R11, R15, R16 |

### Sample and timing

The parent gitlink pinned a real React frontend submodule. An allowlist selected build files, excluding environment files, remote addresses and history. Both hosts reconstructed local Git parent and child repositories from identical inputs without recording private commit identifiers. Each host independently installed packages and ran a Vite production build for its file-by-file reference. The npm cache was warm. All timed installs ran offline with install scripts disabled. LayerFS 2.0.1 used host mounts. Each group ran once with two concurrent workers.

Setup included Git worktrees, submodule initialization and independent installs, or a recursive clone, first import, branching and mounts for LayerFS. E installed once before import. D installed separately after mounting. Throughput spans setup start through the final build completion. Hash checks and recovery drills were timed separately. In another round, two independent Codex agents each wrote a public asset with the same name and distinct contents, built concurrently in prepared workspaces and checked the markers and remaining files. This round excludes setup and conversation wait time.

| Platform and group | Setup (s) | Concurrent builds (s) | Total (s) | Successful builds/min |
| --- | ---: | ---: | ---: | ---: |
| Linux B Git | 29.57 | 19.71 | 49.27 | 2.44 |
| Linux D LayerFS source | 39.11 | 19.00 | 58.10 | 2.07 |
| Linux E LayerFS prepared dependencies | 28.51 | 16.25 | 44.76 | 2.68 |
| Mac B Git | 148.63 | 79.85 | 228.48 | 0.53 |
| Mac E LayerFS prepared dependencies | Import alone exceeded 300 | Never started | Timeout | No success counted |

On Linux, E increased throughput by 10.1% relative to B and D reduced it by 15.2%. E took 13.35 seconds less than D on the same LayerFS backend. With two independent agents, Git took 20.02 seconds and the prepared environment 20.56 seconds. Builds showed no speedup after setup. Both Linux mount groups passed writer termination, visibility of pending writes, explicit discard, restoration on remount and sibling isolation checks. After the first Git run, E and D started separately because the recovery module had yet to sync. The missing module was excluded from backend failures.

Mac E timed out importing the dependency tree. An external dependency control gave each agent a separate installed directory. Importing only source and Git metadata into LayerFS took 20.92 seconds. This excludes installation, clone and mount costs and cannot be compared with B's full setup. Other engineering tasks and this repository's compilation caused substantial Mac load variation. Node major versions were 26 on Mac and 24 on Linux. Compare within each platform only.

### Interpretation

- Keep Git as default. Linux E missed the proposed throughput gain and Mac E lacks a complete sample. Avoid extrapolating from this small project to large frontends. Next measure how consecutive tasks sharing a lockfile and dependency file counts affect first-import costs.
- Report independent processes and agent reruns separately to distinguish startup from warm builds. Measure elapsed time from earliest start to latest exit using one host's monotonic clock. Require actual overlap.
- Recovery covered writer death followed by explicit discard of pending writes and checkpoint restoration. Daemon exit, reboot and lease renewal across tasks remain untested. Scripts use disposable projects. Automatic mounting and cleanup for daily tasks remain outside this experiment.
- Child CPU excludes independent services. Peak memory and physical block increments are unavailable. This round cannot establish resource savings, percentiles or statistical significance. Next use randomized interleaved pairs, record background load and other host tasks, and separate import failures, timeouts and incorrect artifacts.

### Warm builds by two independent agents

| Platform | Git (s) | LayerFS (s) | Interpretation |
| --- | ---: | ---: | --- |
| Mac | 150.09 | 89.29 | Each mount used its own external dependency directory, reducing elapsed time by 40.5% |
| Linux | 20.02 | 20.56 | Branches included dependencies, increasing elapsed time by 2.7% |

All four groups confirmed overlapping execution, correct task markers and file-by-file matches to each platform's baseline for remaining outputs. Git always ran first, introducing possible cache and load bias. The first Mac Git build phase took only 79.85 seconds. Variation between Git runs exceeded the difference between backends, so these observations cannot establish a speedup. Mac separately repeated the recovery probe on source branches. Explicit discard and remount took 3.84 seconds and sibling workspaces stayed isolated.

Sanitized records include the [Linux batch](../experiments/layerfs-frontend/linux.json), [Linux agents](../experiments/layerfs-frontend/linux-agents.json), [Mac Git](../experiments/layerfs-frontend/mac-git.json), [Mac import failure](../experiments/layerfs-frontend/mac-import.json), [Mac agents](../experiments/layerfs-frontend/mac-agents.json) and [Mac recovery](../experiments/layerfs-frontend/mac-recovery.json).

### Interleaved paired rerun on 2026-12-30

A second round followed the paragraph above: 2 rounds x 3 pairs (Git vs LayerFS prepared dependencies, Git vs LayerFS source, LayerFS prepared dependencies vs LayerFS source), seed 5334, two concurrent workers per arm, the same sanitized export on both hosts. Order per pair alternated every round and pairs were visited in a seeded shuffle; the sanitized report proves the executed order matches the schedule and both orders ran for every pair. All 12 arm runs per host were ok: 0 import failures, 0 timeouts, 0 artifact errors. Two samples per cell are below any median threshold, so only raw ranges and per-round values are reported; no percentile or significance is claimed.

| Platform and arm | Prep (s) | Build (s) | Total (s) | Child CPU (s) | Peak tree RSS (MB) | Arm logical (MB) | Store logical (MB) | Files |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mac Git | 2.16-2.53 | 2.59-3.04 | 4.87-5.54 | 14.96-15.64 | 863-1321 | 278.5 | n/a | 26461 |
| Mac LayerFS prepared | 2.91-3.00 | 2.79-4.75 | 5.79-7.73 | 12.82-13.30 | 1211-1376 | 140.4 | 34.9 | 13408 |
| Mac LayerFS source | 5.86-7.20 | 2.61-3.57 | 8.48-10.51 | 23.47-25.48 | 953-1121 | 7.3 | 34.6-37.7 | 527 |
| Linux Git | 14.04-15.22 | 11.07-12.24 | 25.95-27.02 | 68.67-70.68 | 1051-1072 | 284.6 | n/a | 26775 |
| Linux LayerFS prepared | 13.45-14.46 | 12.61-13.08 | 26.10-27.33 | 54.28-57.76 | 1117-1137 | 143.5 | 36.1 | 13597 |
| Linux LayerFS source | 22.61-23.27 | 12.32-13.54 | 34.93-36.37 | 71.41-76.72 | 1100-1125 | 7.3 | 36.1 | 719 |

Paired differences per round, in the direction first arm minus second: Git minus LayerFS prepared total was -1.23 and -2.19 s on Mac and -0.08 and 0.23 s on Linux; Git minus LayerFS source was -5.23/-5.14 s on Mac and -10.27/-7.90 s on Linux; LayerFS prepared minus LayerFS source was -3.68/-2.68 s on Mac and -8.88/-9.39 s on Linux. Positive means the first arm was slower. With two pairs the direction is visible, not a measured effect.

Memory: host pressure was sampled every 0.5 s (macOS `vm_stat` + `memory_pressure` + `vm.swapusage`; Linux `/proc/meminfo` MemAvailable/MemTotal); the round's process tree RSS sum (the process closure plus detached processes whose arguments carry the round's scratch root, which includes the macos-host LayerFS daemon) was sampled every 1.0 s as baseline and peak increment. Host free percentage was 58-59% on Mac (co-tenant load1 16.3-17.8 with at least 19 other processes above 10% CPU) and 60-74% on Linux (load1 1.8-4.7 including this run's own two workers). The tree sum double-counts shared libraries and mapped pages, excludes page cache and kernel memory, and host counters include co-tenant processes; memory is reported as measured readings, not exclusive ownership.

Disk: per-tree logical `st_size` bytes, allocated `st_blocks` bytes, file counts and the whole-filesystem free-space change were recorded (mount points skipped; LayerFS store measured as its own tree). On Linux the whole-filesystem free-space change was 374.0-374.5 MB for Git, 227.2-228.1 MB for LayerFS prepared and 50.0-50.7 MB for LayerFS source; on Mac the shared host's free space moved by 49 MB to 406 MB across rounds because of other writers. `physical_attribution` is **unknown** on both hosts: the free-space change includes co-tenant writers and shared extents (APFS clones, LayerFS shared objects, page cache) have no single owner, so per-tree logical sizes are listed separately and are not summed into a saving claim.

Limitations: two rounds per pair (below the five-sample median threshold); the exported frontend is small (about 1.4 MB of source, 577 packages) and does not extrapolate to larger projects; the Mac host was busy with other compilations and agent sessions; per-command timeouts stayed at 300 s; Linux host mounts required the released `layerfs-daemon` under `<root>/bundle/linux-x86_64/`; daemon crash, reboot and lease renewal remain untested. Node major versions were 26 on Mac and 22 on Linux; compare within each platform only. Paired runs, raw rows and reports: [Mac paired](../experiments/layerfs-frontend/mac-paired.json), [Linux paired](../experiments/layerfs-frontend/linux-paired.json) and the `paired.py --seed 5334` command in [the experiment README](../experiments/layerfs-frontend/README.md).

### 2026-12-31 P0-C backend exit, lost contact and lease renewal

`experiments/layerfs-frontend/crash.py` closes the two R04–R07 gaps on real LayerFS 2.0.1 host mounts: ownership checks while the backend exits or stops answering, refused writes and cleanup, an explicit list of unrecoverable writes, and lease renewal across sibling tasks. Each run creates three workspace branches (T-1 to T-3), ownership records and a lease book outside the mount in one private disposable root, SIGSTOPs the backend daemon (the mount stays listed, nothing answers) and then SIGKILLs it (the process exits), then recovers each workspace from its last confirmed durable Commit and rechecks.

| Check | Mac | Linux |
| --- | --- | --- |
| Outside-mount ownership record cross-checked against mount table, backend workspace list and branch head | 3/3 confirmed | 3/3 confirmed |
| Mount probes (separate child process, 2 s timeout, killed and reaped at timeout) | 5 blocked and killed while lost; 2 blocked and killed after exit | 3 blocked and killed while lost; 2 immediate `ENOTCONN` after exit |
| Ownership verdict while lost / after exit | unknown | unknown |
| Writes and cleanup while lost / after exit | refused, workspace kept | refused, workspace kept |
| Durable commits read from the Store while lost / after exit | 3/3 readable | 3/3 readable |
| Lease renewal (extended 20 s after half-life) | sibling leases and content unchanged | sibling leases and content unchanged |
| Expired clean lease / expired dirty lease | released and unmounted / kept with reason | released and unmounted / kept with reason |
| Uncommitted tails after recovery | listed unrecoverable (one each on b1 and b2) | listed unrecoverable (one each on b1 and b2) |
| Releasing another task's lease | refused (task mismatch) | refused (task mismatch) |

Both hosts confirmed that writes and cleanup stop when ownership cannot be confirmed and the workspace is kept and reported; unrecoverable uncommitted writes are listed by relative path, never silently dropped; sibling isolation holds during renewal; expired unrenewed leases follow the protocol (clean released, dirty kept and reported); mount probes always run in a separate process with a timeout and no fault path scans a mount point recursively (the driver itself does not stat or realpath a mount point, so it cannot block on a hung FUSE/NFS mount). Platform difference: after backend process exit the Mac NFS mount makes path probes block until killed at 2 s, while Linux FUSE returns `ENOTCONN` at once, so probe timings do not compare across platforms.

Limits: one run per host with three disposable workspaces; no real frontend build and no real agent; the lease book is the experiment equivalent of `rust/src/leases.rs` (the product's `harness lease` is unchanged), so this establishes the protocol rules, not a product integration; host mounts only, without Sandboxes, reboot or a shared multi-host Store. Sanitized records: [Mac](../experiments/layerfs-frontend/mac-crash.json) and [Linux](../experiments/layerfs-frontend/linux-crash.json).
