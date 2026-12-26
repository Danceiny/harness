# MoonBit and Rust: dual-stack scope and verification criteria

[简体中文](moonbit-dual-stack.zh-CN.md)

**Do not start a rewrite, and do not build the slice either.** Measured on 2026-12-26, before writing any
MoonBit ([section 9](#9-what-the-slice-could-have-gained)): what makes harness slow is not the language, and
a small change in Rust takes back more of it than moving the candidate modules could. Sections 1 to 8 are the
plan of 2026-12-22 as it was accepted. They still say how to compare the two stacks if one of the conditions
at the end of section 9 comes true.

## 1. Baseline

Measured on 2026-12-22 against `origin/main` at `571a0a4` (clean worktree), unless a row names
another source. MoonBit was not installed on this machine (`which moon`, `moonc` and `moonrun` all
fail), so no MoonBit number below was measured locally.

| Item | Value | Source |
|---|---|---|
| Rust source | 76 `.rs` files under `rust/src/`, 99,733 lines: 62,204 production lines and 37,529 lines of tests (split at each file's `mod tests` boundary; the three test-only files `testutil.rs`, `evolve/queue/tests.rs` and `economics/ledger/tests.rs` count as tests) | Line count over `rust/src/**/*.rs` |
| Rust test code | `rust/tests/`: 16 files, 6,594 lines (`support/mod.rs` is 1,514 of them); `rust/crates/harness-bridge`: 5 files, 791 lines | Line count |
| Test functions | 1,212 defined across 18 compiled test targets — 17 carry tests (lib 1,118, bridge 8, and 86 across the integration test files in `rust/tests/`, largest docs 20, rsi_compare 19, golden 17) and `src/main.rs` has none; 1,211 run, 1 ignored (`cli::tests::command_line::write_the_file`) | `--list` on every binary from `cargo test --workspace --all-targets --no-run` |
| Gate | `make verify` = `cd rust && cargo test --workspace --all-targets --no-fail-fast` | `Makefile` |
| Gate duration | Quiet machine, controlled: serial 9.68–10.30 min (mean 9.97, median 9.92, 3 repeats × 2 lanes); concurrent 10.66–11.63 min. Phases: lib tests 375–408 s, golden 202–248 s, docs 1.6–4.6 s; cold compile 17.0–35.3 s, warm 0.03–0.12 s. On a loaded shared machine two runs measured 1,407–1,448 s (23–24 min) | `experiments/rsi-006/results/full-gate-metrics.json`; loaded-machine runs in `experiments/sell-03/evidence-log.md` |
| CLI surface | `rust/command-line.txt`: 171 lines — 1 root line, 54 top-level commands, 116 subcommand paths (including `task-recall bridge`) | Generated from the grammar in `rust/src/cli.rs` by `command_line_text()` |
| Golden corpus | `rust/tests/golden/cases/*.json`: 10 files, 518 cases — auth-check 276, tasks-v1 62, hooks-v1 40, auth 35, memory 23, setup 21, evidence-v1 17, report 17, leases 16, init-v1 11; `expected/*.json` mirrors all 518; directory is 680 KB | Case files and expected files |
| Module sizes (total / production) | `auth.rs` 7,244 / 4,032; `tasks.rs` 6,246 / 3,362; `integrations.rs` 5,423 / 3,361; `hooks.rs` 5,258 / 2,506; `commands/work.rs` 4,605 / 2,170; `commands/gates.rs` 4,561 / 2,822; `cli.rs` 3,399 / 2,894. Pure-logic candidates: `shell.rs` 2,007 / 1,445; `evidence.rs` 1,713 / 1,083; `report.rs` 1,024 / 544; `claims.rs` 861 / 577; `levels.rs` 501 / 394; `rules.rs` 225 / 178 | `wc -l` and the `mod tests` split |
| Direct dependencies | `rust/Cargo.toml`: `serde`, `serde_json` (preserve_order), `toml` 0.9, `toml_edit` 0.25, `regex` 1, `fancy-regex` 0.14, `chrono` 0.4 (clock, std), `libc` 0.2, `sha1`, `sha2`, `unicode-width` 0.2, `clap` 4 (derive), plus the path crate `harness-bridge`; `Cargo.lock` resolves 92 packages | `rust/Cargo.toml`, `rust/Cargo.lock` |
| Release binary | 6,571,248 bytes (6.3 MB), built with `cargo build --release --locked` on this machine (rustc 1.96.0); debug binary 27,851,008 bytes. `rust/PORTING.md` says 1.5 MB — a historical figure from an earlier build | `stat` on `target/release/harness` and `target/debug/harness` |
| Startup latency | Under shared load (load average 12–21): spawn baseline `/usr/bin/true` minimum 3.6–6.0 ms; `harness version` minimum 7.5 ms; `harness report` minimum 6.3 ms; `harness report lint -` minimum 6.6 ms; `harness --help` minimum 7.0 ms. Medians were 12–15 ms at lower load and 60–180 ms while other sessions ran `cargo test`, so only the minima are usable as a baseline; re-measure on a quiet machine (load under 2) before comparing | Python subprocess loop, n = 30–60 per command, temporary `HARNESS_HOME` and `HOME` |
| Peak RSS | `/usr/bin/time -l` maximum resident set size: `version` 6.57 MB, `--help` 4.29 MB, `report lint -` 6.64 MB, `whoami` 22.8 MB | macOS `time -l`, temporary home |
| Machine | Apple M4 Pro, 14 cores, 48 GiB RAM, macOS 27.4, rustc 1.96.0, cargo 1.96.0 | `sysctl`, `sw_vers`, `rustc --version` |

## 2. What both stacks must match

The golden corpus is the behavioural contract. A second stack does not get to "be close": for every
command it claims to implement, everything below must be identical after the corpus normalizer
(`rust/tests/support/mod.rs`, `normalize`) has replaced scratch paths, generated ids, measured
durations and the version string.

- **stdout and stderr**, byte for byte, including line endings, trailing newline, Unicode width-based
  budgets and error wording. A differing message fails the case.
- **Exit codes**: 0 ok, 1 user-fixable error, 2 a stop-gate / verification refusal (and clap's usage
  error), 3 authorization needs a human yes, 4 only the human may do this, 64 the legacy usage code
  (the corpus accepts clap's 2 for a recorded argparse usage error).
- **JSON and JSONL records**: pretty JSON is two-space indented with keys in insertion order and a
  trailing newline (`util::json_text` relies on `serde_json` `preserve_order`); JSON Lines append one
  compact object per line; task, evidence, auth and lease records keep every field and its order.
- **Journal lines and `after` snapshots**: the golden cases snapshot files under the scratch home and
  repository (`after`), so persisted bytes count as much as printed ones.
- **Hook wire behaviour**: hook events are JSON on stdin, with stdout/stderr/exit checked by
  `hooks-v1` (40 cases) and `auth-check` (276 cases).

Two places where the Rust binary prints its crates' own text are part of the recording today: a
clap usage error in `tasks-v1/cancel-asks-word` and a `toml` crate parse error in
`setup/doctor-broken-policy` ("TOML parse error at line 1, column 6 ..."). A MoonBit reimplementation
of those commands would have to reproduce those strings or the corpus needs an explicit `decided`
rule — which is why those paths stay Rust in the first slice.

## 3. Scope: what moves, what stays Rust

The split is by dependency, not by size. A module is a candidate only when its decision logic is
pure or nearly pure: text in, a verdict or formatted string out, no `flock`, no `Command::new`, no
`libc`, no git.

| Module | Size (prod lines) | Dependencies in production code | Verdict |
|---|---|---|---|
| `report.rs` (`width`, `strip_fences`, `lead_of`, `lint`, `audience`, `skeleton`) | 1,024 (544) | 5 `regex::Regex` patterns plus 1 `fancy_regex` fence pattern using a backreference, lookahead and `(?s)`; `unicode-width` for CJK budgets; `config::load_engineer()` when cfg/budget are not passed; no filesystem of its own | **First slice.** `lint` with an explicit config and default values is pure; return the config loading to the caller |
| `claims.rs` (`claims`, `leftovers`) | 861 (577) | 7 regex construction sites — 15 claim patterns (English and Chinese, with `(?i)`, `\b`, Unicode alternatives) and 4 leftover patterns with named groups; `util::truncate`; the `problems` half reads evidence metadata and a repo through `std::fs` and git | **Candidate** for `claims()` only; `problems()` stays Rust |
| `shell.rs` (`parse`, `expand`, `quote`) | 2,007 (1,445) | 3 regexes; pure reader for command lines, except `resolve()` calls `std::fs::symlink_metadata` and `read_link` and `expand` reads a few environment variables | **Candidate** for `parse`/`expand`/`quote`; `resolve` needs a filesystem shim or stays Rust |
| `levels.rs` | 501 (394) | No regex, no filesystem; serde enums and validation (`SkillKind`, `DomainScope`, `Layer`, `Ladder`, promotion gates) | **Candidate**; trivial data logic |
| `rules.rs` | 225 (178) | Only serde shapes for authorization rules, including `serde(flatten)` rest capture and a one-or-many deserializer; no logic of its own | **Blocked** until a MoonBit TOML parser and typed decoding reproduce the shapes; low value alone |
| `brief.rs` | 1,439 (881) | `acceptance_line`/`dod_line`/`identity_text` are string shaping, but `session_brief` reads auth, clock, config, handoff, inbox, leases, tasks | **Not yet**; only the line formatters are pure, and they are small |
| `evidence.rs` | 1,713 (1,083) | 31 filesystem calls, 2 `Command::new`, 28 `libc` uses (`pipe`, `poll`, `killpg`), one `util::locked`; `receipt` is the only pure formatter | **Stay Rust**; process supervision and locks are exactly the hard part |
| `record.rs`, `bundle.rs`, `memory.rs` | 1,542 / 1,686 / 1,452 | Filesystem, SHA-256/base64 envelopes, TOML edits and `util::locked` | **Stay Rust** |
| `auth.rs` | 7,244 (4,032) | Policy in TOML, 4 `fancy_regex` construction sites (28 references), look-around and `{options}` rule patterns in `rust/data/policy.default.toml`, locks through `update_json`, `libc::getppid` ancestry | **Stay Rust**; the most rule-engine-bound module |
| `tasks.rs`, `hooks.rs`, `integrations.rs`, `commands/*`, `cli.rs` | 6,246 / 5,258 / 5,423 / 14,123 / 3,399 | Filesystem writes, `flock` (`util::locked`), subprocesses (29 `Command::new` call sites across 14 modules in production code), git, signals, agent settings, clap grammar and help text | **Stay Rust**; these are the gate, the hooks and the single CLI entry point |

This yields the first-slice boundary clearly: MoonBit takes text-in/text-out judgment; Rust keeps
files, locks, processes, git, the grammar and the shipped binary.

## 4. Dual-stack boundaries

### (a) One binary, MoonBit static library linked through FFI

MoonBit's public FFI documentation (fetched 2026-12-22) says a package declared
`pkgtype(kind: "foreign_library")` with `#export_name("...")` functions builds, on the native
backend, a static archive (`.a`, `.lib` on Windows) — not a shared library — and the host must call
`moonbit_init()` before calling exported functions. MoonBit can also call C through
`extern "C" fn ... = "symbol"`, attach C stub files with `native-stub`, and link a C library with
`cc-link-flags`. Exports cannot be generic functions, functions with optional arguments, methods or
bodyless declarations, and the docs warn that ABI compatibility is aimed at but not guaranteed. This
is **verified from the documentation, not run here** (no toolchain).

- **Pros**: one `harness` binary stays; `install.sh`, release archives, `make verify` and the doc
  command-line test keep one entry point; no second CLI parser to match.
- **Cons**: `cargo build` must build or fetch the MoonBit archive per target, so the gate and the
  four-target release matrix (`macos-latest` arm64/x86_64, `ubuntu-latest` x86_64/aarch64 musl in
  `.github/workflows/release.yml`) acquire a second toolchain; reference-count rules and C-ABI string
  conversion cross the boundary; debug and release native backends can differ (the docs say debug on
  macOS Apple Silicon uses the new native backend while release uses the C backend in v0.10.4);
  MoonBit's runtime is linked into a binary whose hook path currently starts in single-digit
  milliseconds; and `CONTRIBUTING.md` rule 1 ("one binary, few dependencies") would need an explicit
  decision for the added build-time dependency. A prebuilt checked-in archive would solve
  contributors' toolchain but adds a binary supply-chain item and platform-specific artifacts.

### (b) Two binaries sharing only formats and the golden corpus

Both stacks build a `harness` binary; a differential runner replays the same cases against each.

- **Pros**: clean isolation; no FFI or ABI risk; performance and development-efficiency comparison is
  direct; either stack can be dropped without unwinding an FFI layer.
- **Cons**: every shared command must match clap's help/usage text and `toml`/regex error wording
  without sharing the code that emits them; two releases, two install paths, two bug surfaces; and
  the question "which binary does `install.sh` install, and which one is the product?" has no good
  answer while both own the same commands. A second full implementation of the 171-line CLI surface
  is a multi-month effort with no product benefit proportional to its maintenance cost.

### (c) A separate MoonBit tool for a subset of commands

A standalone binary (working name `harness-moon`, kept under `experiments/` and outside
`make verify`) implements one command or one module's logic; Rust stays the only shipped `harness`.

- **Pros**: zero risk to the product and its gate; the corpus differential is still exact; it is the
  cheapest way to get real numbers for the issue's performance and development-efficiency comparison;
  the outcome is a go/no-go decision on evidence, not on hope.
- **Cons**: it is not a "dual stack" of the product yet — only the experiment that decides whether
  one is worth building; a positive result still has to choose (a) or (b) for shipping.

### Choice

Start with **(c)**, for one command's pure logic. If the slice proves byte-for-byte parity, equal or
better speed/size and a credible maintenance owner, promote the module into **(a)** — linked as a
static library behind the existing Rust command, so the CLI grammar, help text and `command-line.txt`
stay single-sourced. Do not choose **(b)** for shipping commands: duplicating clap and TOML/error
surface is where the maintenance cost outweighs any benefit.

## 5. Verification criteria

### The observable contract

A MoonBit implementation passes only when, for the same inputs in the same scratch world, it
produces the same normalized stdout, stderr, exit code, persisted file snapshots (`after`) and JSON
records as the Rust binary. "Normalized" means exactly `rust/tests/support/mod.rs`'s `normalize`:
scratch root and repo path, machine-derived engineer id, request/evidence/lease/lesson ids, place and
scope fingerprints, measured seconds, record-commit hashes, free-space GB, and the `harness <VER>`
string — nothing else is masked. Any new mask must be argued in the corpus README, not added to make
a diff pass.

### A shared corpus and a differential runner

The corpus stays where it is: `rust/tests/golden/cases/*.json` and `expected/*.json`, unchanged, with
one replay implementation.

```text
golden case ─► Rust binary    ─┐
             ─► MoonBit binary ─┴─► same World seat ─► normalize ─► diff stdout/stderr/exit/after
```

- The runner builds the same seat as `Template::build` (scratch git repo, bare origin, engineer
  `ada-test`, pinned `HARNESS_NOW`, `PATH=/usr/bin:/bin`, `TZ=UTC`), runs each step against both
  binaries in separate seats, and compares normalized outcomes plus `after` snapshots.
- For the slice the corpus scope is the six `report/lint-*` cases (stdin, file, `--for` budget, buried
  conclusion, short conclusion) plus a synthetic table of at least 200 lint inputs: CJK and emoji
  width, combining marks, tabs and newlines, fenced blocks with backticks and tildes (closed and
  unclosed), `**bold**` and `__bold__`, headings, rules, tables, list lead-ins, hedging phrases in
  English and Chinese, colon-ended leads, empty input, and both under- and over-budget reports.
- The runner also exercises the refusals around the same command: unknown audience, unknown action,
  and a missing file — each compared on stdout, stderr and exit code.
- A diff fails the slice. There is no "close enough" and no per-case acceptance for the MoonBit
  side; only the Rust binary may update recordings, through `HARNESS_GOLDEN_ACCEPT`.

### One source of truth for the grammar

`rust/command-line.txt` is generated from `rust/src/cli.rs` (`command_line_text()`) and checked by
`cli::tests::command_line`; `rust/tests/docs.rs` holds every `harness …` mention in shipped docs to
it. A MoonBit slice must not invent a second grammar file:

- While the slice is (c), its binary is `harness-moon` and is never named in shipped docs as
  `harness …`; the documented command line stays Rust's.
- If a module graduates to (a), it sits inside the existing Rust command, so the grammar, help text
  and `command-line.txt` remain generated in one place and no doc test changes.
- If (b) is ever revisited, a parity test must run every line of `command-line.txt` against both
  binaries and compare `--help` output, and the file must still be generated from one side.

## 6. Metrics

### Performance

All measurements run on a quiet machine (load average under 2), with temporary `HARNESS_HOME` and
`HOME`, `TZ=UTC`, `LANG=en_US.UTF-8`, and the machine, OS, compiler and MoonBit versions recorded.

| Metric | Fixed command set | Method |
|---|---|---|
| Startup latency | `version` and `--help` | Spawn each 100 times with `hyperfine --warmup 10 --runs 100`, or a Python `time.perf_counter()` subprocess loop; report minimum and median; subtract the `/usr/bin/true` spawn baseline measured in the same loop |
| Per-command wall time | `version`, `--help`, `report`, `report lint - --for lead < draft.md`, `auth check -- git push --force origin main`, `whoami`, `board` | Same loop, n ≥ 50 per command, separate medians; the Rust binary on the same machine is the control |
| Gate duration | `make verify` | `time make verify` on a fixed commit, serial, warm and cold; or `experiments/rsi-006/verify_matrix.py summarize` when comparing with the recorded baseline; with (a), also record the MoonBit build step separately |
| Binary size | Release builds | `stat -f %z` (macOS) or `stat -c %s` (Linux) on `target/release/harness` and the MoonBit native release binary; for (a), the linked binary and the MoonBit `.a` archive |
| Peak RSS | `version`, `report lint -`, `whoami` | `/usr/bin/time -l` (macOS) or `/usr/bin/time -v` (Linux) maximum resident set size, three runs each, take the minimum |

### Development efficiency

Take one fixed, small change that touches the candidate module, for example: "add a
`max_paragraphs` limit to `report::lint` with a new message and its tests". Implement it in Rust
first, then in MoonBit, and record for each:

- **Change size**: `git diff --stat` lines added/removed and files touched; corpus `expected/`
  lines changed.
- **Time**: from reading the requirement to all tests green (wall clock, and tokens/evidence if done
  by an agent); the clean-build and incremental-test-loop times (`cargo test --lib report` versus
  `moon test` for the slice package) are recorded separately so they are not confused with thinking
  time.
- **Test-writing cost**: number of tests written and added test lines, including how much came from
  the shared corpus versus hand-written unit tests.
- **Friction**: number of toolchain or standard-library detours (missing TOML, regex look-around,
  Unicode width table, FFI shims), recorded as a count and a short list.

## 7. Risks and dependencies

- **MoonBit toolchain is not installed here.** Installing it needs a download from
  `cli.moonbitlang.com` (the official Unix script supports Darwin arm64, Linux x86_64 and Linux
  aarch64; a version can be passed as an argument, and per-version archives and `.sha256` files are
  published). The script writes into `$MOON_HOME` (default `~/.moon`) and may append a PATH line to
  a shell profile, so the slice should install into a scratch `MOON_HOME` from a pinned version
  archive with its checksum rather than run the script against the real home. The toolchain is
  pre-1.0: the docs state `moon.mod.json`/`moon.pkg.json` are no longer accepted and that publishing
  1.0.0 or later is not supported before MoonBit 1.0. Pin the toolchain version, core version and
  checksums, and record them in the experiment README.
- **Standard-library gaps, checked against public docs and the `moonbitlang/core` and
  `moonbitlang/x` repositories on 2026-12-22**:
  - JSON: `core/json` provides `Json`, `parse`, `stringify(indent~)` and `Object(Map[String, Json])`,
    and `core/builtin`'s `Map` is an insertion-ordered linked hash map — which matches
    `serde_json`'s `preserve_order`. Exact pretty-print bytes, string escaping and number formatting
    (`Json::Number(Double, repr~)` versus `serde_json` integers) are **unverified** and must be
    differential-tested.
  - Regex: there is no regex in `core`; `moonbitlang/regexp` 0.3.7 (VM-based, backreferences and
    Unicode general categories) is in the ecosystem, but inline flags `(?i)`/`(?s)`/`(?m)`,
    look-ahead and look-behind are not documented in its README. `report`'s fence pattern alone uses
    `(?s)`, `\1` and a look-ahead, and `auth` policy rules depend on look-around heavily — a parity
    risk or a gap needing FFI.
  - TOML: not in `core`; community parsers exist (`moonbit-community/toml` 0.5.2, `bobzhang/toml`
    0.4.3, `Kaida-Amethyst/toml` 0.1.1, `finos/morphir-toml-edit` 0.1.0 for format-preserving edits),
    none standard. Their error text will not match the `toml` crate's recorded string
    (`TOML parse error at line 1, column 6 ...` in `setup/doctor-broken-policy`).
  - Locking and files: `x/fs` exposes create/read/write/append/sync/kind/stat/rddir/remove and
    permissions but no rename; `core/async/fs` adds `rename(..., replace?)`, `symlink` and
    `write_text`. Neither documents `flock`, so `util::locked` (15 s timeout on an exclusive advisory
    lock) would need C FFI; atomic replace (`util::atomic_write`) can be built from `rename` plus
    `sync`.
  - Processes, signals, terminals: `core/async/process` (experimental, behind
    `allow-experimental-packages`) has `run`/`spawn`/`wait_pid` and cancellation handlers with a
    timeout; `killpg`, `getppid`, `poll` and stdin `is_terminal` are not in the fetched interfaces and
    would need C FFI.
  - Unicode width: no East Asian/display-width API was found in `core/string` or `x/unicode`;
    `report::width` and `util::display_width` depend on the `unicode-width` crate's table, so the
    slice needs a ported table or FFI and a differential test on CJK/emoji/combining inputs.
  - Hashes and time: `core/crypto` has `sha1` and `sha256` (covered); `x/time` has zoned
    date/time and durations, but matching `chrono`'s parsing and local formatting is a parity item,
    not a given. CLI parsing: `core/argparse` exists, but clap's exact help and error text is not
    reproduced by it.
- **Platform support**: CI verifies Ubuntu x86_64; the macOS job runs only when the repository is
  public (`.github/workflows/ci.yml`), while releases target macOS arm64/x86_64 and Linux
  x86_64/aarch64 musl. The MoonBit native backend's default differs by OS/arch and debug/release
  (new native backend versus C backend), so the slice must be built and diffed on both macOS arm64
  and Linux x86_64 before any claim.
- **Dual maintenance cost**: every behaviour change in a shared module has to be made and tested in
  both stacks, and every golden change has to be reviewed against both; contributor setup would
  grow from "Rust 1.85+, git and ps" to two toolchains; hook latency is a hard constraint and the
  hook path should stay Rust.
- **Ownership**: there is no second-stack maintainer today. A named owner for the MoonBit code,
  toolchain pinning and CI step is a precondition for anything beyond the slice; otherwise the slice
  is a one-off measurement.

## 8. Recommendation: the smallest vertical slice

**Slice: reimplement `report lint` in MoonBit as a standalone native binary, outside `make verify`.**

- **Command and module**: a separate binary `harness-moon` in `experiments/moonbit-slice/` that
  accepts `lint [FILE|-] [--for AUDIENCE]` and implements `report::width`, `strip_fences`,
  `lead_of`, `lint` (with the default `ReportConfig` and an explicit `--for` budget) and audience
  lookup from `rust/src/report.rs`. It reads stdin or a file and prints the same messages and exits
  0, 2 or 1 as `harness report lint`.
- **Verification**: a differential runner that replays the six `report/lint-*` golden cases plus at
  least 200 synthetic inputs against both binaries in identical seats, comparing normalized stdout,
  stderr and exit code; zero diffs required.
- **Metrics**: the startup, per-command time, binary size and peak RSS measurements from section 6
  for `harness report lint - --for lead`, plus the development-efficiency log for one follow-up
  change (one new lint rule) implemented in both stacks.
- **Effort**: one worker session (estimate: 2–4 hours), assuming the toolchain installs from a pinned
  archive into a scratch `MOON_HOME`: about 500–700 lines of MoonBit including unit tests, a small
  CLI wrapper, the differential script and the measurement script. No product code, no `Cargo.toml`,
  no `Makefile`, no docs command change.
- **Abandon criteria** (any one stops the dual-stack track):
  1. Byte-for-byte parity on the six golden cases and the synthetic corpus is not reached within two
     worker sessions.
  2. On a quiet machine, the MoonBit binary's median startup or `report lint` wall time is worse than
     the Rust binary's, or its release binary is more than twice as large.
  3. The implementation needs C FFI shims for most of the logic (for example regex or Unicode width
     reimplemented in Rust behind FFI), so MoonBit is not really carrying the module.
  4. The toolchain or build cannot be pinned reproducibly and built on Linux x86_64 as well as
     macOS arm64.
  5. The same follow-up change costs more than twice the Rust time or lines, with no compensating
     speed, size or iteration-time gain.

### Worth it, or not

A dual stack is worth it only if all of these hold: the slice reaches byte-for-byte parity without
adding golden relaxations; the MoonBit side shows equal or better startup, wall time, binary size or
peak RSS on the fixed command set; a repeatable development-efficiency gain appears (fewer lines,
faster test loop or lower change cost for the same feature); the toolchain can be pinned and built
on both CI platforms; and a named maintainer accepts ownership of the MoonBit code and its CI step.
It is **not** worth it if parity is bought with FFI shims around missing regex/TOML/Unicode
facilities, if the gate grows without a measurable product gain, if the same commands must be
maintained twice with no owner, or if the only argument is exposure to a language without a product
benefit. On today's evidence the honest answer is: measure the slice first, and treat a negative
result as a valid outcome of issue #81.

## 9. What the slice could have gained

The slice was to cost one or two sessions. This is the most it could have returned, measured with the Rust
binary alone on `4f767f3` (4-core Linux x86_64, load about 1, 100 runs per command; script, patch and raw
numbers in [`experiments/81-moonbit-ceiling`](../experiments/81-moonbit-ceiling/README.md)).

**Speed: the time is in two places, and both have a fix in Rust.** Median wall time in milliseconds, less an
empty process, over two rounds:

| Command | Today | Shorter first waits for a child | and no full DFA for `fancy-regex` |
|---|---|---|---|
| `version` | 1.8–1.9 | 1.8 | 1.7 |
| `report lint` | 20.1–20.6 | 13.4–14.1 | 12.5–12.7 |
| `auth check` | 40.3–40.6 | 30.2–31.0 | 16.8–17.1 |
| `hook pre-tool`, on every tool call | 27.2–30.2 | 20.2–23.1 | 12.3–12.5 |

- **Waiting.** `run_timed` in `rust/src/util.rs` looks at a child, then sleeps 5 ms. A `git rev-parse` ends in
  under 2 ms, and each of these commands runs two or three children.
- **Building regular expressions.** A profile puts 83% of the instructions of `report lint`, and 95% of those of
  `auth check` and `hook pre-tool`, in building patterns, not matching them. In the last two, about 60% goes to a
  full DFA for a process that matches once and exits. `fancy-regex` 0.14 always asks for it; from 0.20 it is an option.
- Starting the binary costs under 2 ms, so there is little there for another language to win.

**Development speed: the edit loop has a cheaper fix too.** After an edit to `report.rs` the debug build takes
26 s and `cargo check` 15 s. With `CARGO_INCREMENTAL=1` they take 6–7 s and 3 s. (It is off by default for the
[disk it uses](disk-budget.md).) The gate takes about six minutes; its longest part, and over half of its work, is
tests driven by Python ([#439](https://github.com/Danceiny/harness/issues/439)), which no compiler shortens.

**Cost: more than the plan assumed.**

- `rust/src` went from 99,730 lines to 173,231 between the plan's baseline and this measurement, four days.
- The four candidate modules (`report`, `claims`, `shell`, `levels`) hold 3% of the production lines.
- 18 commits changed a candidate in that time, and 17 of them changed other Rust modules as well. Nearly every
  such change would have been one change across two languages.

**Against the conditions of section 8:**

| Condition | Finding |
|---|---|
| Byte-for-byte parity | Not tested: no MoonBit was written |
| Equal or better speed, size, memory | No MoonBit number exists. The time there is to win can be won in Rust, for a few lines |
| A repeatable gain in development speed | Not shown, and against it: 17 of 18 changes would cross the two stacks |
| A toolchain that can be pinned and built | Not tested. Its download site is not on this environment's network list |
| A named maintainer | None |

**What this does not show.** Nothing here says MoonBit is slow, or that its regular expressions would be: it was not
run. The third column was built with the feature removed from a copy of `fancy-regex` 0.14, not with a newer version,
and only the four commands above were compared for equal output; the golden corpus was not replayed on it.

**Open it again when** somebody takes ownership of a MoonBit stack, or learning the language becomes a goal of its
own (then the slice is still the right size), or a part of harness has to run where a Rust binary cannot.
