# MoonBit and Rust: dual-stack scope and verification criteria

[简体中文](moonbit-dual-stack.zh-CN.md)

**Do not rewrite harness in MoonBit, though it would be somewhat faster.** This is the result of building it
([section 9](#9-built-what-moonbit-gives-and-does-not)): on 2026-12-26 one command was built in MoonBit and gives the same
answers as the Rust one in less than half the time. The 2 ms a hook could gain were since had in Rust. Against that stand 173k lines
to write again and a regular expression engine for the rules users write. Sections 1 to 8 are the plan of 2026-12-22 as it was accepted.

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
  public (`.github/workflows/ci.yml`), while releases target macOS arm64 and Linux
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

## 9. Built: what MoonBit gives, and does not

On 2026-12-26 the slice was built: `harness report lint` in MoonBit, held to the Rust code in 12,695 comparisons, with the same
stdout, stderr and exit code in every one (2,685 of them against the whole product, the rest against its `report.rs` alone). Code, scripts
and raw numbers are in [`experiments/81-moonbit-slice`](../experiments/81-moonbit-slice/README.md). To compare languages and not
programs, the Rust side is a binary with the product's own `report.rs` and nothing else around it.

**Would harness, built again from nothing in MoonBit and identical, beat the Rust one? In speed, by a
little where it counts.** The one command that was built takes less than half the time. A hook, which runs on every tool call, would by
estimate have lost about 2 ms of its 10, which Rust has had since. It would not be cheaper to build or to look after, and it would need a regular expression engine
of its own for the rules users write. For a harness that already exists in Rust, that is not worth a rewrite.

**Where MoonBit is ahead:**

| | MoonBit | Rust |
|---|---|---|
| `report lint` on a 928-character draft, the whole process | 2.8 ms | 6.7 ms |
| The same check again in one process | 0.04 ms | 0.11 ms |
| A 656k-character document | 29 ms | 86 ms |
| Building 23 of the default policy's patterns and trying one command | 0.02 ms, in ASCII classes and built with the program | 4.4 ms in ASCII classes, 9 ms as written |
| Peak memory on the draft | 3.4 MB | 5.1 MB |
| Binary, stripped | 1.1 MB | 2.3 MB |

The first row and the fourth are one feature: MoonBit turns a regular expression in the source into code when it compiles, and Rust
builds it at every start. The lead on a repeated check and on a large document is something else, and was not taken apart.

**What a hook could gain is about 2 ms.** A `pre-tool` hook for `ls -la` compiles five of the policy's patterns, which takes Rust
1.8–2.6 ms of about 10; the rest is mostly starting up and waiting for `git`. All five look ahead or set a flag, so MoonBit takes them only after
they are rewritten by hand. This is an estimate: no hook was built in MoonBit.

**Rust has had those 2 ms since 2026-12-28**, by not building the patterns at all: one that needs a word the command does not have is ruled
out from its text. The hook went from 7.2 ms to 5.0 ms in one run of both
([record](../experiments/81-moonbit-ceiling/skipped.txt)). Patterns that may match are still built, and there MoonBit would keep its lead.

**Where it is not:**

- **The rules users write.** They are read while running, so nothing is built ahead. The engine in MoonBit's core takes none of the
  default policy's 39 command patterns as they are written: `\s` and `\w` have to be spelled as POSIX classes, and there is no look-ahead.
  An identical harness needs an engine for this syntax. On the 23 it takes once they are respelled, the two engines cost the same, about 4 ms.
- **The other 16 built-in patterns** look ahead or set a flag, and would be rewritten by hand, in the code that decides what needs a human.
- **Unicode.** `\w`, `\s`, `\b` and `(?i)` are ASCII only, and display width is not in core. The slice carries 397 generated lines of tables for this.
- **Asking `git` for the root**, which nearly every command does: 3.5 ms, against 3.2 ms in Rust.
- **The edit loop of the slice.** After an edit a type check takes 0.8 s against 0.1 s, a debug build 1.6–2.1 s against 0.2 s, and a release
  build 12–15 s against 5–6 s.
- **Large inputs take more memory**: 11 MB against 6 MB on the 656k characters.
- **The toolchain** is a release candidate, and none is published for Intel Macs, which harness shipped for at the time of the experiment.

**The edit loop at scale is open.** Checking MoonBit's core library, 397k lines, takes 2.5 s, and 0.2–0.8 s after an edit; harness's
173k lines take 15 s after an edit, or 3 s with `CARGO_INCREMENTAL=1`. But core is many small packages and harness is one crate, so this
compares the layouts as much as the compilers. Rebuilding core's tests after an edit in a leaf package takes 34 s, of 39 s from nothing.

**What section 7 has wrong by now.** Core has regular expressions, file locks, child processes, an argument parser and SHA hashes, so a
MoonBit harness needs less C than was thought. It still has no TOML.

**The size of it.** The slice is 0.6% of the 173k lines of `rust/src`, tests included, which were 99,730 four days before. Keeping two
stacks instead would split work: of the 18 commits in those days that touched a candidate module, 17 touched other modules too.
Most commits, 199 of 217, touched no candidate at all.

**Against the conditions of section 8:**

| Condition | Finding |
|---|---|
| Byte-for-byte parity | Yes, on this command |
| Equal or better speed, size, memory | Yes, except memory on large inputs |
| A repeatable gain in development speed | Not shown: slower on the slice, unclear at scale. The follow-up rule in both stacks was not written |
| A toolchain that can be pinned and built | On Linux x86_64, by checksum. macOS arm64, which section 8 asks for, was not tried |
| A named maintainer | None |

**What to do with it.** Keep one stack, in Rust. Two costs found on the way, a flat 5 ms wait for every `git` and a DFA built for a
pattern used once, are fixed there: a `pre-tool` hook went from about 30 ms to 10 ms
([how that was found](../experiments/81-moonbit-ceiling/README.md)). The 2 ms MoonBit would have saved on a tool call are had in Rust too. A new tool that
mostly checks text against fixed rules is a case where MoonBit would be the better start.

**What this does not show.** No whole harness was built, and no hook. The MoonBit code was written second, with the Rust to read, which
favours it; how much of its lead on a repeated check is the language and how much the second try was not separated. Building
patterns ahead in Rust was not tried; not building them turned out to be enough. macOS and ARM were not run.

**Open it again when** somebody takes ownership of a MoonBit stack, or core's regular expressions take the syntax policies are written in,
or a part of harness has to run where a Rust binary cannot.
