# Frontend submodule experiment

Opt-in research tools for [the roadmap](../../docs/layerfs-roadmap.zh-CN.md).
Use Python 3.9+, Git, Node/npm and LayerFS 2.0.1 with host mounts. Use a
private disposable directory on each machine, a fresh HOME, and an already
installed CLI on PATH. Only run reviewed builds. Build scripts execute code.
Never publish inputs, raw logs, lockfiles, mount state or private identifiers.

From the disposable directory, set S to this script directory. Set PARENT
and MODULE to a local trusted checkout and relative gitlink. Select only
reviewed inputs, adding project-specific configuration as needed. Check
the export for embedded secrets before transfer. Use the same export
on each machine. Install native dependencies locally on each host.

```sh
umask 077
mkdir home
export HOME="$PWD/home" HARNESS_HOME="$PWD/home/har"
python3 "$S/export.py" "$PARENT" "$MODULE" src src public index.html package.json package-lock.json vite.config.ts
(cd src && npm ci --ignore-scripts --no-audit --no-fund && npm run build) || exit 1
python3 "$S/bench.py" src first
python3 "$S/bench.py" src second --backend source
(cd "$S" && python3 -B -m unittest)
```

The reference build warms the npm cache. Each root must be new. The driver
reconstructs a local superproject with a real gitlink to the sanitized files.
The Git arm creates detached parent worktrees, initializes the submodule and
installs offline in parallel. The LayerFS arm imports one recursive clone with
a single offline install, then forks and mounts branches serially. The source
control imports without dependencies and installs per mount. All builds run
in parallel. Input changes invalidate the single-producer marker. A failed
partial import requires a new root. No global cache is registered.

For a two-agent replay use a project where public/ is copied to dist/.
Launch these separately from the same directory, one per agent, once per
prepared pair. Each writes a unique asset, synchronizes before each build,
verifies its own output and compares all remaining files to the reference.

```sh
python3 "$S/agent.py" first first 0
python3 "$S/agent.py" first first 1
```

Report batch time through the last successful build, excluding verification
and teardown. Child CPU omits detached services. Reject partial batches,
missing recovery fields or non-overlapping replay intervals. The recovery
probe kills its own writer and explicitly discards a visible tail after a
checkpoint. It does not simulate a daemon crash. Only discard these disposable
branches. After replay confirm unmounts, stop only this root's machine or
daemon and remove the scratch directory. If an operation hangs, preserve
the mount for inspection and avoid recursive deletion.

Validate overlap and export relative times with `python3 "$S/replay_report.py" first`.

For the separate Mac external-dependencies control, initialize a LayerFS
store s and project s/h from the source-only recursive clone under a fresh
root M (LAYERFS_ROOT=M/lr). Supply two separate, fully installed local
node_modules trees at M/deps0 and M/deps1, outside the mount. A symlink to
each private tree is sufficient. Run each agent with Git root first,
LayerFS root M and `--external`. This measures warm builds only and cannot
be counted as successful prepared-environment import. The CLI import timeout
stays at 300 seconds. Fresh branches, fresh roots and writable public/ are
required. On failure inspect private logs on the host. Never commit them.

## Paired, interleaved reruns with memory and disk accounting

`paired.py` runs a seeded, interleaved sequence of paired arms and measures
host pressure, process-tree peak memory, background load and disk accounting
around every arm. It calls `bench.py` once per arm in its own fresh scratch
root, so failed or timed-out arms can be classified and inspected separately.
The schedule is deterministic from `--seed`: each pair's first arm is drawn
from the seed and alternates every round; pairs are visited in a fresh seeded
shuffle each round. Use the same seed and pairs on every host.

```sh
python3 "$S/paired.py" src run --pairs git:layer,git:source,layer:source \
  --rounds 2 --seed 5334 --workers 2 --timeout 900 \
  --npm-cache "$PWD/npm-cache" --co-tenant-note "other builds on this host"
python3 "$S/paired_report.py" run/paired.json > result.json
```

`--pairs` names `a:b` combinations; `--rounds` is the number of interleaved
rounds per pair; `--seed` reproduces the order; `--no-alternate` draws every
round independently; `--npm-cache` points at the private warmed npm cache
created by the reference install; `--timeout` caps one arm; `--memory-period`
(0.5s default) is the host pressure sampling period; `--tree-period` (1.0s
default) is the process-tree sampling period; `--keep-roots` leaves scratch
trees for inspection. Timed-out or failed arms keep their scratch root and
cleanup notes; healthy roots are removed after their disk reading is taken.

`paired_report.py` copies only allowlisted fields (no scratch paths, command
lines, hostnames, process names or stderr), checks that the executed order
matches the schedule and that both orders ran for every pair, and refuses to
emit text that still looks like a home path or e-mail address. It reports raw
per-round values and ranges; a median appears only when a cell has at least
`--min-samples-for-median` (default 5) successful samples, and no percentiles
or significance are claimed below that. Each row records the category from
`failure.py`: import failure, timeout, artifact error or other failure; only
`ok` (equivalent true, finite timings, exit 0) counts as success.

Memory is recorded as host pressure (free percentage/bytes and swap on macOS;
`MemAvailable/MemTotal` and swap on Linux) every 0.5 s, plus the process
tree's RSS sum every 1.0 s as baseline and peak increment. The tree covers
the round's process closure and detached processes whose arguments carry the
round's scratch root (a macos-host LayerFS daemon detaches to init). RSS sums
double-count shared libraries and mapped pages, exclude page cache and kernel
memory, and host counters include every co-tenant process; the report marks
this risk and distinguishes `measured` from `not_measured` with a reason.

Disk is recorded as per-tree logical `st_size` bytes, allocated `st_blocks*512`
bytes, file counts (mount points are skipped; a LayerFS arm measures its store
and mount trees separately) and the whole-filesystem statvfs free-space delta
before/after each arm. `physical_attribution` stays `unknown` unless the
scratch tree sits on an explicitly isolated volume: the free-space delta
includes other host writers and shared extents (APFS clones, LayerFS shared
objects, page cache) cannot be attributed to one arm, so per-tree logical
sizes are never summed as a claimed saving.

On Linux hosts LayerFS host mounts read `layerfs-daemon` from
`<root>/bundle/linux-x86_64/layerfs-daemon`; place the released daemon there
(or follow the official bundle instructions). On macOS the daemon sits beside
the CLI. The sanitized outputs of the 2026-12-30 paired run are
`mac-paired.json` and `linux-paired.json`.

For a local presence check, `harness doctor` reports an executable LayerFS CLI
on PATH without running it. This is optional. CLI discovery does not establish
mount support, change the Git backend or imply a performance advantage.

For parent-only source tasks use `python3 "$S/bench.py" src inspect --backend inspect`.
The fixture pins a gitlink without checking it out. Each detached task checks
the uninitialized gitlink without invoking Node, npm or LayerFS. The existing
`source` arm is a **build** control with per-mount installs.

Use `python3 "$S/bench.py" src waves --waves 2` for two batches of fresh
siblings per backend. Compare git.json and layer.json with w1-git.json and
w1-layer.json. Sum preparation and build seconds across waves before dividing
total builds by elapsed minutes. Each LayerFS wave validates the export once
under the producer lock. A waiting producer can retry an unpublished import
in the same private root. Failed seed and store directories are retained
under failed-* before retry. A failed CLI run still needs a fresh root.

## Reuse across Git worktrees (#537)

This local experiment checks one reviewed frontend build against an independent
reference. It does not issue a Harness gate pass. Use two clean disposable Git
worktrees of the same parent commit with its pinned `frontend` submodule
initialized. Use only trusted, sanitized inputs as above. The script runs
package code, with no network sandbox. Declare determinism only for builds
whose inputs are covered below. Keep the workspace stable during the run.

Use a fresh private scratch directory outside both worktrees, an isolated
HOME and absolute paths A, B and S (the script directory). Use a separate
reference copy of the same reviewed module in REF. Warm the native npm
cache and compare all files, paths and modes in dist.

```sh
umask 077
mkdir state
export NODE_ENV=production
(cd "$REF" && npm ci --include=dev --cache "$OLDPWD/state/npm" --ignore-scripts --no-audit --no-fund && npm run build) || exit 1
expected=$(cd "$S" && python3 -B -c 'from pathlib import Path; from reuse import fingerprint; import sys; print(fingerprint(Path(sys.argv[1])))' "$REF/dist")
check() {
  python3 -B "$S/reuse.py" "$1" state "$2" "$3" --domain local-reviewed \
    --expected "$expected" --deterministic "${@:4}"
}
check "$A" first task-a
check "$B" second task-b
check "$B" rebuilt task-c --clear
check "$A" live task-d --online
```

Run the example in Bash. A hit copies a fresh writable output and records
its own task, input key, reason, digest, wall time and original execution ID.
Read state/ID.json for the original task. Clearing the selected result leaves
the npm download cache, previous receipts and unrelated entries intact.
Concurrent requests for the same key serialize publication. Only successful,
reference-matching results with unchanged inputs become visible.

The key includes the declared trust domain, parent and module commits,
frontend contents, installation and build commands, platform, runtime ABI,
Node and npm versions and executable digests, the controlled environment
(including NODE_ENV) and the expected digest. Development bundles may embed absolute source paths and fail the reference
comparison. Use the same file creation mask for the reference and both
worktrees. Use separate private state for
different trust domains. The build runs on a copy without Git metadata or
existing outputs. Untracked or ignored files, dirty modules, unavailable
identity inputs, missing declarations and online checks force execution.
Use --online for live checks even when a deterministic declaration is present.
Missing modules, unsafe file types, prebuilt trees or mismatched outputs fail.
External services, timestamps, undeclared tools and mutable mounted branches
are outside the reuse contract. No default workspace or verification policy
changes while the separate mount ownership work (#536) is open.

## Backend exit, lost contact and lease renewal (P0-C)

`crash.py` exercises R04–R07 against real LayerFS 2.0.1 host mounts in one
private disposable root: three workspace branches (`b1`–`b3`, tasks T-1 to
T-3),
ownership records kept outside the mount (`owner.json`), a lease book
(`leases.json`) and a durable checkpoint per workspace. It freezes the backend
daemon (SIGSTOP: the mount stays listed, nothing answers), kills it (SIGKILL:
the backend process exits), checks what survives, then recovers each workspace
from its last confirmed durable Commit.

```sh
python3 -B crash.py /private/tmp/crash-run-1 --bins /path/to/layerfs-release/bin \
  --out crash-result.json --probe-timeout 2 --lease-ttl 40 --short-lease-ttl 2
```

`--bins` is the directory holding the `layerfs` CLI; on Linux `layerfs-daemon`
must be beside it in the release layout the CLI expects
(`<release>/bundle/linux-x86_64/layerfs-daemon`), and the script also copies
it there if only the CLI's own directory has it. Output goes to `--out`
(allowlisted fields only; `sanitized()` refuses a home path, hostname-like
token, commit-like hex string or e-mail address) and stdout.

What the run checks, on every host:

- Ownership recorded outside the mount is cross-checked against the mount
  table, `layerfs workspace list` and `layerfs branch get` before anything is
  written or cleaned. The cross-check uses only those answers — it never stats,
  lists or walks a mount path — so a hung mount cannot block the driver
  process (`canonical_path` resolves only the parent; `os.path.realpath` of a
  mount point blocked in FUSE after a daemon exit during development of this
  script).
- Every probe of a mount path (`list`, `read`, `write`) runs in a child
  process with a hard timeout; the child is killed and reaped at the timeout
  and reported as blocked. No recursive scan runs under a fault path.
- While the backend is frozen or has exited, the ownership verdict is
  `unknown`, writes are refused, and cleanup (lease release / unmount) is
  refused and the workspace is kept and reported. Durable files stay readable
  from the Store (`branch get`, `file read`).
- An expired lease on a clean workspace is released and its workspace
  unmounted; an expired lease on a workspace with uncommitted changes is kept
  with the reason recorded and the workspace left mounted. Releasing `b3`
  leaves `b1` and `b2` listed and complete.
- Renewal (lease book mirroring `harness lease`: `task`, `reference`,
  `expires`, `ttl`, `renewals`, `last_renewed`) fires once `b1`'s lease is past
  half its ttl. `b1`'s expiry is extended by half its ttl; `b2`/`b3` keep
  their own task binding, expiry and renewal count; both sibling workspaces
  still list only their own files afterwards. Renewal is also recorded while
  the backend is frozen (book-only; siblings unchanged).
- Recovery remounts each private root onto a fresh directory and reports, by
  relative name: durable files verified, pending uncommitted writes that are
  unrecoverable (`/tail.txt`, `/tail2.txt` in the fixture), any stale local
  leftovers preserved beside the root as untrusted (never deleted), and
  whether sibling files are absent. A remount that cannot confirm ownership
  raises rather than continuing.
- After recovery, a release attempt naming another task's ownership record is
  refused (`lease task differs from the ownership record`); each task's own
  lease releases only after the remount was verified clean with the head
  matching the last confirmed durable Commit.

Sanitized results of the 2026-12-31 runs (one per host, private disposable
roots, no paths, hostnames or commit ids): `mac-crash.json` (Darwin arm64,
10 cores, Python 3.14.6) and `linux-crash.json` (Linux x86_64, 4 cores,
Python 3.12.3). Each host: 3/3 ownership records confirmed; all durable files
readable from the Store after both faults; write and cleanup refused under
`unknown`; lease renewal extended by 20 s with siblings unmodified; the
expired clean lease released and unmounted while the expired dirty lease was
kept; recovery verified the durable file and listed the pending uncommitted
write as unrecoverable on both dirty workspaces; probes: Mac 27 total / 5
blocked-at-timeout / 2 failed (expected `FileNotFoundError` reads after exit),
Linux 27 / 3 / 4. The Linux and Mac mounts differ after process exit: on Mac
the dead NFS mount makes path probes block until killed at 2 s; on Linux FUSE
returns `ENOTCONN` immediately. Mount-path probe timing is therefore not
comparable across platforms.

Limits: three disposable workspaces per run and one run per host; no real
frontend build and no real agent; the lease book is an experiment equivalent
of `rust/src/leases.rs` (the product's `harness lease` is unchanged), so this
establishes the protocol rules, not a product integration; only host mounts
were exercised (no Sandbox, no reboot, no multi-host store).
