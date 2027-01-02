# HOST-104 · Reuse build caches and retire idle frontend services (issue #104)

**Conclusion first.** An input-addressed, immutable build cache is reused across checkouts while
writable output stays checkout-local: the compiler stand-in compiles cold in **0.70 s** (median,
8 files) and re-materializes a warm checkout from the read-only entry in **0.003 s** (median), with
identical output digests; a changed, added, renamed or missing input is a miss and compiles nothing.
Frontend services — ports, browser profiles, watchers and dev servers — are leased through the real
`harness` binary with their task, checkout and environment (`harness lease add … --env <name>`):
distinct environments cannot share a port or a browser profile, an active consumer keeps its lease,
and a crashed owner's lease is reclaimed at once with its recorded cleanup stopping the whole
process group, leaving **0 unclaimed listeners**. Measured idle registered processes went from
**9 → 0** across 3 tasks (15 leases → 0) after the tasks closed and `harness gc` ran. Reclaim never
touches another engineer's lease, another project's lease, an unregistered process or an
unregistered path.

All numbers above are **measured** on local fixtures; the one **simulated** number (a 400-file
project scaled from the measured per-file cost) and the **unknown** items (real Vite/Next/pnpm,
real Chromium, host-wide process counts) are labelled separately in the bench output and below.

## Reproduce

```sh
sh experiments/host-104/replay.sh
python3 experiments/host-104/tests/test_host104.py
python3 experiments/host-104/bench.py            # measured + simulated + unknown, human table
python3 experiments/host-104/bench.py --json     # the same as JSON
```

The last line of `replay.sh` is assertable:
`host104-replay-ok tests=26/26 cold_s=… warm_s=… idle_before=9 idle_after=0 unclaimed_listeners=0`.
The Rust integration test `rust/tests/host_104.rs` runs the same suite and replay under
`make verify`, passing the binary built by cargo (`CARGO_BIN_EXE_harness`). Nothing here uses the
network, npm/pnpm, a model, or the real `~/.harness`: every command runs in a scratch
`HARNESS_HOME` under a temporary directory.

## What the experiment proves (issue #104 acceptance)

| Requirement | Where | What is asserted |
| --- | --- | --- |
| Read-only compiler cache vs writable output | `cache.py` | entries are keyed by every input (each file's path and content, flags, platform, toolchain incl. Node ABI/package manager/libc, non-secret env); entries are published atomically, made read-only (0555/0444), and materialized as checkout-local copies (no symlink, `nlink == 1`, writable); mutating one checkout's `dist` touches neither the cache nor another checkout |
| Input change misses; missing input misses | `cache.py`, `test_host104.py` | changed content, added file, rename, flags, platform, toolchain and env each give a different key and a miss; a missing required input, missing source tree or empty tree is a miss that compiles nothing; a failed producer publishes nothing; a corrupt entry is a miss and is republished; concurrent builders of one key compile once (per-key lock) |
| Secrets stay out of keys and logs | `cache.py` | an env name like `API_TOKEN` is recorded by name only (`secret_env_names`); its value is absent from the key, inputs and manifest; two different secret values are the same key |
| Lease ports/browsers/watchers/servers per task, checkout, environment | `services.py` + real `harness lease add --env` | every resource is a real lease with `task`, `root` (checkout) and `env`; `lease list` shows `[dev]`/`[staging]` |
| Distinct environments cannot mix | `test_host104.py` | a port leased for `dev` is refused to `staging` (and to a sibling checkout); a listener no lease owns is refused; browser profiles are four distinct paths for task/checkout/env with isolated cookie jars and downloads; a watcher ignores `dist`, `node_modules`, `.harness` and `.git` |
| An active consumer keeps its lease | `test_host104.py` | with an open task, live processes and unexpired leases, `gc --dry-run` says nothing to reclaim and `gc` releases nothing; an expired lease is due while an unexpired one stays; a task that is closed makes its services due |
| Crashed owner reclaimed, no unclaimed listeners | `test_host104.py` | SIGKILL the owner only: the orphaned listener keeps the port; `gc` runs the recorded cleanup (kill the process group), the listener and child are gone, the port is free, and the dead owner's lease is removed; the same for a crashed browser and watcher |
| Never reclaim others' or unregistered things | `test_host104.py` | an unregistered process and an unregistered file survive `gc`; another engineer's process and path leases survive and stay in their `leases.json`; another project's expired lease is not reclaimed from this project's `gc` |
| Expired or released lease reclaimed | `test_host104.py` | `lease release` removes a path or stops a dev server now; `gc --release-all` gives every lease back; `gc --dry-run` changes nothing |

`harness gc`'s existing behaviour is unchanged: the golden corpus (`golden_leases`, 16 cases) still
passes, and no existing lease test was weakened. The only product change is the optional
`--env <name>` on `harness lease add` (stored on the lease, omitted when empty, shown by
`lease list` as `[env]`), plus the matching docs and CHANGELOG entries.

## Measured, simulated, unknown

`bench.py` prints these apart; the numbers below are one run on the machine that produced this
change (macOS arm64, Python 3.14; the exact run is recorded in the PR evidence).

| Kind | What | Value |
| --- | --- | --- |
| measured | compiler stand-in, 8 files, cold from empty cache | median **0.70 s** (3 rounds) |
| measured | same inputs, warm from the read-only entry into a second checkout | median **0.003 s**, outputs identical |
| measured | registered idle processes, 3 tasks (dev server + watcher + browser each) | **9 → 0** after task close + `gc`; leases 15 → 0 |
| measured | crashed dev server listeners | 1 before crash → 1 after SIGKILL → **0** after `gc` |
| simulated | 400-file project scaled from the measured per-file cost (NOT a real Vite/Next run) | cold ≈ 35 s, warm ≈ 0.12 s |
| unknown | real Vite optimizer / Next build output warm vs cold time | not measured (no real toolchain) |
| unknown | real Chromium memory and profile size | not measured (stand-in browser) |
| unknown | host-wide idle process count | not measured (only registered leases are counted) |
| unknown | real network-bound dev server startup latency | not measured (local 127.0.0.1 listener only) |

## Files

| File | What it is |
| --- | --- |
| `cache.py` | input-addressed immutable cache: `key()` (all inputs; missing input → no key), `lookup()` (integrity-checked), `build()` (per-key lock, atomic publish, read-only), `materialize()` (checkout-local writable copy) |
| `services.py` | lease-backed resources through the real `harness` binary: `Sandbox` (scratch home, engineer, git checkouts/worktrees, tasks), `Services` (ports, browser profiles, watchers, dev servers, registered-process observation) |
| `fixtures/compiler.py` | deterministic local compiler stand-in (PBKDF2 work per file, manifest of input/output digests, optional failure and sleep) |
| `fixtures/devserver.py` | dev-server owner stand-in: starts a local HTTP listener child in its own process group; killing only the owner orphans the listener on purpose. The owner and its listener exit when the state directory is gone |
| `fixtures/listener.py` | minimal 127.0.0.1 HTTP listener (bare `socket`, no `socket.getfqdn` reverse lookup) used by the dev server and the unleased squatter; `--until-missing` makes it exit when that directory is gone |
| `fixtures/watcher.py` | watcher stand-in: records which paths it would watch, excluding generated trees; exits when the watched root or state directory is gone |
| `fixtures/browser.py` | browser stand-in: holds a profile directory, writes `Cookies` and a `Downloads` directory; exits when the profile or state directory is gone |
| `fixtures/lifetime.py` | shared wait used by the fixtures: keep running only while the watched paths still exist |
| `fixtures/port_free.py` | exit 0 when a local port can be bound; used as the recorded cleanup of a port lease |
| `fixtures/stop_group.py` | stop a process group an owner started (SIGTERM, wait, SIGKILL; zombies count as gone); the recorded cleanup of a dev-server/watcher/browser lease |
| `tests/test_host104.py` | 26 tests covering the acceptance table, checkout isolation and fixture lifetime |
| `bench.py` | measured vs simulated vs unknown comparison (warm builds, idle processes, crashed reclaim) |
| `replay.sh` | one command: runs the tests and the bench, prints an assertable last line |
| `../../rust/tests/host_104.rs` | runs the suite and the replay under `make verify` with the cargo-built binary |

## Limits (what is a stand-in and what was not run)

- **No real frontend toolchain was run.** Vite's optimizer cache, Next's build output, `dist`,
  incremental TypeScript state and generated files are represented by one deterministic compiler
  stand-in. Its key covers the same categories the design names (source content and paths,
  lockfile-like flags, toolchain including Node ABI / package manager / libc, platform, non-secret
  env), but the real tools' cache formats and hit conditions were not tested. The simulated
  400-file row is arithmetic on the measured fixture cost, not a Vite/Next measurement.
- **No real browser was run.** The browser stand-in is a process holding a profile directory with a
  cookie jar and a downloads directory; it does not launch Chromium, load pages, or share anything
  over the network. Cookie isolation is asserted on the cookie file and its path, which is the
  mechanism a real browser profile provides, not on browser internals.
- **The watcher and dev server are stand-ins.** The dev server is a local bare-socket HTTP listener
  (`fixtures/listener.py`, deliberately not `http.server`: its `server_bind` calls
  `socket.getfqdn`, which blocks on some hosts such as GitHub's macOS runners) child in the owner's
  process group; the watcher records the path list it would watch. Real
  watchers (inotify/FSEvents) and real dev servers (Vite, Next, webpack) were not exercised.
- **Host-wide process counts are unknown.** Idle counts are over processes this engineer registered
  as leases; the experiment deliberately never scans the host for processes to kill.
- **The `harness gc` reclaim path is the real product.** `lease add/list/release`, `gc`, `task new`
  and `task cancel` all run the real binary in a scratch `HARNESS_HOME`; the lease's recorded
  cleanup command is what stops a crashed owner's process group.
- **Same-user trust.** As in the design, a malicious same-account process that edits the scratch
  home is outside the trust model.
