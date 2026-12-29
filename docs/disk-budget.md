# Disk budgets and independently recoverable evidence

[简体中文](disk-budget.zh-CN.md)

**RFC · proposed v1.** Read with [host resources](host-resources.md). This branch ships compiler profile changes, capacity-based doctor warnings and reference tests. The rules below require separate implementation and rollout.

## 1. What is expensive

On one 460 GiB development volume with 6.3 GiB available, 17 related worktrees had 14.8 GiB of Rust incremental state across 15 build directories. Go build cache measured 584 MiB, Go modules 16 GiB, pnpm store 7.2 GiB and the entire engineer home 590 MiB. These are separate directory measurements. Shared extents and concurrent writes prevent adding them into a reclaim forecast.

Optimize successful verified builds per hour under a free-space floor. First eliminate unused private copies, then reuse immutable results, then reduce evidence duplication. Measure each independently. A cold rebuild or lost offline dependency can cost more than the bytes saved.

## 2. Authority and accounting

At df7e330, rust/src/place_slots.rs limits a repository family. rust/src/commands/resource.rs coordinates cooperating foreground jobs sharing a local home and can remove owned idle scratch. rust/src/leases.rs tracks explicit ownership. Keep all three boundaries. Disk discovery confers zero deletion authority. The current disk apply path must never expand to arbitrary measured paths.

Coordinate one UID and one private local coordinator root across projects. Show the root identity and participation on every decision. Other users, independent homes, unwrapped builds and remote workers are external writers. No hard quota is promised. Remote or unstable lock semantics force observation only.

Resolve build, temp, package, evidence and export roots independently. Use available blocks for the calling user times fragment size with checked arithmetic, limited by known quota headroom. Probe the nearest existing parent and verify again after creation. Group volumes by backing capacity pool, including APFS siblings. Apply both pool and per-volume limits. If sharing is uncertain, serialize overlapping unknown pools or withhold managed admission. Do not sum free space across mounts.

Report logical length, allocated blocks, outside links, estimated reclaim and observed free-space change separately. Deduplicate by device and inode within one scan. Count a multiply linked inode toward potential release only when all links are candidates. Clones, snapshots and open descriptors may yield zero. Bound scan time and entries, expose incomplete scans and never follow links or mount boundaries.

## 3. Admission contract

Recompute per pool at admission, quota or mount change, overrun and after eviction. Never persist host results as project settings. C is current volume capacity limited by any known quota ceiling. Measure F separately so filling the disk cannot lower the floor. Trial ratios are 3% and 1%, rounded up to bytes. L = max(3% × C, W) and H = L + max(1% × C, J). W is p95 unreserved growth during the reaction window from pressure detection to stopping new writes. J is p95 available-space decline over one sampling interval. Use nearest rank over the last 50 valid windows in that pool with at least 20 samples. Include final log flush, evidence staging and export in the job budget.

Under one short coordinator lock, read fresh free bytes F, active reservations R and requested growth B per pool. Admit iff F ≥ L + R + B everywhere. Persist all reservations together before spawn. Hold full reservations until release even if writes are reflected in F. This deliberate double charge avoids inferring ownership from unrelated frees. A rejected request queues without holding a compute slot. Resume after pressure only when F ≥ R + max(H, L + B). Recheck after every eviction batch.

Today doctor probes the engineer home volume on each run for a capacity-only warning, without history or admission control. The proposed scheduler recomputes under lock and keeps the pressure latch until the new resume condition holds. Scope samples by pool and mount generation. Recalibrate after remounts, gaps or stale samples. When attribution is unavailable, use total decline conservatively for W. Without valid history allow only observation or a single explicitly bounded calibration. Unknown capacity, overflow, H ≥ C or B + L > C block automatic admission with a reason. Explain C, F, W, J, L, H, sample age and decision basis.

Estimate by toolchain, phase, target, profile and cold/warm state. Sample private growth and pool lows every second plus phase boundaries. For ≥20 valid samples use 1.25 × nearest-rank p95 of the last 50, rounded up to MiB, bounded below by any recent overrun. Exclude interrupted samples from successes and retain their peaks as lower bounds. Unknown jobs require an operator bound or a single isolated calibration with a specified limit. Never interpret missing metrics as zero.

Use FIFO with at most two bypasses of a blocked head, then drain for it. Timeout returns pool, requested, reserved, floor, available and next action. On overruns freeze new admissions, notify the holder and resample. Do not kill unrelated builds. On ENOSPC mark evidence incomplete and verification failed. A missing completion record can never count as success.

## 4. Coordination and crash recovery

Store version, generation, policy digest, pressure latch and reservations in a single private local ledger. Each row binds a random job ID to owner UID, boot ID, PID plus start identity, process group, pool requests, phase, workspace ID and heartbeat. Update via same-directory temp, sync, rename and directory sync under a stable separate lock. A corrupt or newer ledger blocks mutation. Retain the last valid generation for diagnosis and reconcile live holders before rebuilding.

Acquire existing place and resource slots only via nonblocking attempts in fixed order, then transact disk admission. Release all tentative slots on failure before waiting. Never call a blocking queue under the ledger lock. A nested invocation adopts a verified live parent grant only within its pool and byte envelope. An expansion must succeed immediately or return for a top-level retry. Move pre-queue bootstrap compilation in Makefile behind an installed supervisor when available, otherwise report it uncovered.

State transitions are queued → reserved → running → finalizing → released. Hold a per-job descriptor through child execution. Release after outputs are durable and writers exit. On restart, a busy descriptor or living group protects a row even after supervisor death. PID reuse alone proves nothing. Reap only with a free descriptor and confirmed absence of all writers. Unknown descendants, detached jobs and ambiguous identity require reconciliation. Heartbeat expiry only triggers inspection.

## 5. Adapter contracts

**Rust.** Discover actual target and build directories from the invocation and Cargo metadata. Include explicit overrides, target triples and historical paths only as separate observations. Keep writeable outputs local. Disable incremental state in short-lived builds, allow long-lived opt-in. Share immutable registry inputs. A future compiler cache must validate toolchain, features, flags, target, build-script inputs and native ABI. Untracked build script inputs force a miss. Never point competing branches at one mutable output tree.

**Go.** Resolve GOCACHE, GOMODCACHE, GOWORK and temporary roots in the exact build environment. Preserve native action caching. Distinguish downloaded modules and toolchains from build results. No directory-level deletion in shared Go caches, no global clean on pressure. Only a managed private disposable cache with all writers fenced is eligible. Include GOOS, GOARCH, tags, CGO, compiler and external headers in any extra reuse key.

**TypeScript.** Resolve package manager and store per workspace. Separate package blobs, installed trees, compiler metadata, bundler caches and release outputs. Share through the pinned manager with frozen inputs. Never recursively remove node_modules, dist or a package store by name. Only reclaim registered disposable tool caches with a tested cold reconstruction. Treat build metadata and corresponding output generation consistently. Include runtime ABI, lockfile, patches, workspace sources, relevant environment and lifecycle scripts. Missing declarations disable cross-tree reuse.

For every adapter, scope reuse by trust domain and schema. Encode sorted, length-prefixed fields, hash file bytes, modes and symlink targets, include dirty submodules and generated inputs. Never log credentials or promote untrusted pull-request results into trusted builds. Verify payload digest on read. Any mismatch invalidates that entry and triggers a local rebuild.

## 6. Reclamation transaction

Default eligibility is empty. Opt in by adapter and root at creation time with an ownership record outside the disposable tree. Order abandoned owned scratch first, then inactive private incremental state, then regenerable private tool caches. Within each class choose oldest successful use, then larger estimated unique bytes, then stable ID. Exclude active or pinned generations, unknown owners, shared package sources, evidence, exports and anything whose source cannot be reconstructed.

Preview emits plan ID, policy generation, adapter, root identity, relative path, device, inode, owner, generation, reason, expiry and estimated range. Apply requires explicit scope, a matching unexpired plan and fresh checks. Lock the adapter against all writers, walk from a trusted directory descriptor without following links, reject nested mounts or changed identities. A Cargo lock alone cannot protect external tools. If fencing is incomplete, remain read-only.

Journal intent and sync, rename within the same filesystem into private quarantine, verify identity again and sync parents, then record detached. Release writer locks before bounded deletion by descriptor. A renamed tree frees no space. Reprobe after each item. Stop at recovery, exhausted candidates or two consecutive zero-gain batches. On restart reconcile source and quarantine against the journal. Resume only matching detached entries. If both exist with conflicting identities, neither is touched. Never overwrite a regenerated source.

## 7. Evidence without fragile delta chains

Keep rust/src/evidence.rs IDs, exit status, duration, Git state, full log bytes and artifact semantics. Existing readers expect ordinary files. Phase one may use copy-on-write clones where supported and tested, otherwise copy. Do not hard-link mutable artifacts. Enable the object format only after every reader, exporter and retention job supports it. Keep legacy records readable in place.

Use a private per-trust-domain content store. Each immutable manifest lists format, evidence ID, normalized relative paths, type, mode, byte length, whole-file SHA-256 and ordered chunk digests with lengths. Stream 1 MiB fixed chunks initially. Identical bytes have one object. A 100 MiB file with a single aligned 1 MiB overwrite needs at most 101 MiB of content for both versions before metadata. Insertion can shift every boundary. Benchmark that case before considering content-defined chunking.

Each manifest directly names its full closure. Restore never walks previous evidence. A Git base plus binary diff is allowed for source inputs only with a retained, verified base and included dirty, untracked and submodule inputs. Otherwise capture required bytes. A branch name, remote availability or a local checkout is insufficient. Preserve original logs exactly even when repeated lines differ only by timestamps.

Publish under a shared store transaction lock. Write private temporary objects, verify and sync, install without replacement, validate existing collisions, sync directories, then atomically publish and sync the manifest as commit point. Append a rebuildable index last. An interrupted writer leaves unreachable objects or a committed record missing from the index. Neither creates a false success. Never retry a side-effecting command just to repair its index.

Readers and exports hold shared locks. Collection takes an exclusive lock, enumerates committed manifests, pending migrations, pins, holds and active exports, and marks all referenced objects. Respect the configured retention interval, default 100 days. Expiry requires a separate authorized retention transaction. Disk pressure cannot expire evidence. Abort sweeping on any unreadable root. Only sweep unmarked objects after a grace period and a second complete mark. Bound exclusive time and skip a cycle on contention.

Restore to a new private tree with no absolute paths, parent traversal, duplicate normalized names, device nodes or writes through symlinks. Preserve unsafe link targets as metadata only. Verify chunk, size and file digest before promotion. Missing data marks the evidence unverifiable. Self-contained export includes all objects and bases. Test restoration on an empty offline machine after deleting the originating checkout and expiring the earlier record.

## 8. Release gates and rollback

1. **Inventory.** Add read-only pool and root observation beside resource disk. Replay three stacks with 1, 4 and 16 worktrees, cold, warm and one-file edits. Pair runs on the same revision and inputs, randomize order, repeat 30 times per cell. Record p50/p95 latency including queueing, successful builds/hour, low free bytes, allocated bytes, peak growth, cache hit rate and bytes read/written. Compare incremental on and off. Report failed runs separately.

2. **Shadow admission.** Log decisions for seven days before enforcement. Track would-block, prediction overruns, uncovered launches, wait age and stale reservations. Reject rollout if more than 5% of measured peaks exceed reservations, if p95 warm latency grows over 15% or if verified throughput falls over 10% against paired baseline. These are proposed gates, not measured gains.

3. **Pilot.** One disposable local root per adapter, preview only, then explicit apply. Inject simultaneous final-byte requests, quota shrink, full volume, stale PID, changed mount, symlink swap, outside hard link, held-open file, scanner timeout and process death at every journal transition. Assert zero protected mutations, deadlocks and false successes. Compare cold and warm output semantics and test results. Any safety failure disables apply immediately.

4. **Evidence canary.** Dual-write a bounded sample only with space reserved for both copies. Compare 100% of restored bytes, modes and exit records. Inject missing chunks, corrupt manifests, overlapping GC, older-record expiry and interrupted index append. Back out by stopping new object writes, retaining dual readers and materializing object-only records under a separate budget before downgrading. Never discard the sole verified copy.

Use separate switches for observation, admission, eviction and evidence writes. On rollback stop new mutations, drain existing writers, reconcile quarantine and retain diagnostics. Record policy version, decision, reason, anonymous pool ID, bytes and latency. Keep paths, command lines and evidence contents out of metrics. Review the top denied workloads and unexplained disk growth weekly.

## 9. Reproduce the reference tests

Run from the repository root in a private temporary directory for the executable. The model enumerates 41 free-space values × 16 × 16 request pairs × two orders. It also checks multi-pool rejection, overflow, pressure recovery, compact overwrites, misaligned insertions and incomplete or corrupt object sets. It uses tiny chunks and exact bytes as abstract keys. It cannot establish filesystem locking, crash durability, throughput or real savings.

```sh
d=$(mktemp -d) || exit 1
rustc --test --edition 2021 experiments/disk-budget/model.rs -o "$d/model" && "$d/model"
```
