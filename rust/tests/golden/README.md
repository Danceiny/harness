# The golden corpus

What the Python harness — the oracle at `src/harness/` — does on the wire, recorded so the Rust
port can be replayed against it. Parity is a matter of running a test, not of believing a report.

```sh
export PATH=/Users/bytedance/work/hotel-be/.worktrees/harness/bin:$PATH
cd rust-v0.2                                        # the checkout root
python3 rust/tests/golden/record.py                 # (re)record every case against the Python oracle
python3 rust/tests/golden/record.py --area auth     # one area
python3 rust/tests/golden/record.py --case auth/show-expired   # one case
cd rust && cargo test --test golden                 # replay against the Rust binary
```

Re-recording must produce no diff. While the command line is being ported the area tests are
`#[ignore]`d, so that `cargo test` stays green: `cargo test --test golden -- --ignored` replays them
and every area ends its output with `golden <area>: <n> pass, <m> fail of <total>`.
`normalizer_matches_the_recorded_samples` runs with the rest of the suite. Drop the `#[ignore]` from
an area as soon as that part of the command line is ported.

## What a case is

One JSON entry in `cases/<area>.json` (several cases per file). The recorder fills in the results
and writes `expected/<area>.json`:

```json
{
  "id": "hooks-v1/stop-open-dod",          // unique, "<area>/<name>"
  "setup": ["rm -rf .harness"],            // optional: shell lines run before the steps, uncompared
  "files": {"$HOME/policy.toml": "…"},     // optional: files to write before the steps;
                                           //   "$HOME/…" is the scratch engineer home, "$ROOT/…" the
                                           //   scratch root, anything else is relative to the project
  "steps": [
    {"argv": ["task", "new", "Add retry"],           // harness <argv> in the scratch project
     "env": {"HARNESS_DELEGATED": "1"},              // optional extra environment
     "stdin": "…",                                   // optional text on stdin (a `-` file, report lint)
     "capture": {"E": "out:E-[0-9]{8}-[0-9a-f]{6}"}, // optional: name a value a later step needs,
                                                     //   `$E`-style; "err:…" reads stderr instead
     "now": "2026-12-19T10:00:00Z"},                 // optional: advance the pinned clock
    {"hook": "pre-tool", "agent": "codex",           // harness hook <event> --agent <agent>
     "stdin": {"tool_name": "Bash",                  // the JSON event on stdin; session_id defaults
               "tool_input": {"command": "…"}}},     //   to "S1" and cwd to the scratch project
    {"sh": "git commit -q -m work"}                  // a shell step; its output is not compared
  ],
  "after": [".harness/tasks/T-20261218-add-retry/task.json"]   // files to snapshot once every step
                                                               //   has run; one `*` per path segment
}
```

Every case runs in a fresh scratch world at its **seat**, `/tmp/harness-golden/<case id>`: a git
repository on `main` with one commit, a bare `origin`, and an engineer (`harness setup --name Ada
--role "backend engineer" --id ada-test`, plus `[auth] channels = ["test"]`, which is what lets a
step speak as the human with `HARNESS_HUMAN_CHANNEL=test`). Each step's environment is built from
nothing — `PATH=/usr/bin:/bin`, `HOME=<seat>/user-home`, `LANG`, `TZ=UTC`, `TMPDIR`, `HARNESS_HOME`,
`HARNESS_NOW`, and a pinned git identity and commit date — so nothing of the machine leaks in.

The clock is pinned with `HARNESS_NOW=2026-12-18T10:00:00Z`; a step advances it with `"now"`.

## Normalization

The same rules are implemented twice — in `record.py` (`normalize`) and in
`rust/tests/support/mod.rs` (`normalize`). In order:

| Rule | Pattern | Becomes |
|---|---|---|
| scratch root | the seat path, and its resolved form | `<ROOT>` |
| this checkout | the checkout root, and its resolved form | `<REPO>` |
| request-shaped ids | `(^|[^A-Za-z0-9])([A-Z]{1,2})-[0-9]{8}-[0-9a-f]{6}(?![0-9a-f])` | `<ID:\2>` (`R-…`, `E-…`, `G-…`, `LS-…`, `L-…`) |
| where a checkout lives | `@[0-9a-f]{8}(?![0-9a-f])` | `@<PLACE>` (`demo@b90d2ad5`) |
| scope fingerprints | `#[0-9a-f]{10}(?![0-9a-f])` | `#<FP>` |
| measured seconds | `(?<![\d.])\d+\.\d+s(?![\d])`, and `"duration_s": <n>` | `<DUR>` |
| record-commit hashes | `\([0-9a-f]{10}\)` | `(<SHA>)` — harness's own commits cover randomly named evidence ids, so their hashes cannot reproduce; code-commit hashes stay verbatim |
| gigabytes free | `(?<![\d.])\d+\.\d+ GB\b` | `<GB>` (`doctor`'s Health line) |
| harness's own version | `\bharness \d+\.\d+\.\d+\b` | `harness <VER>` |
| the oracle's runtime | `\bPython \d+\.\d+\.\d+\b` | `Python <VER>` |

Everything else compares byte for byte — the point is to catch wording differences. Task ids are
**not** normalized (`T-20261218-add-retry` is a slug of the title, not random), and code-commit
hashes are not either: the git identity and commit dates are pinned, and the seats are at a fixed
path, because harness hashes paths into its records (`demo@<place>`) and those records into its
commits. Only the hash of harness's *own* record commit — its tree carries randomly named evidence
ids — is normalized to `(<SHA>)`.

`normalize_samples.json` holds one `{"raw", "normalized"}` pair per rule branch, including near
misses that must stay as they are; the Rust test asserts its normalizer reproduces every pair.

## Areas

| Area | What it covers |
|---|---|
| `auth-check` (276) | every built-in tripwire: positive, exempt/negative, wrapped, reversible work, self-approval, the authority files, the engineer's policy overlay, `--tool`, `--path`, `--json` |
| `auth` (35) | the request ledger on the command line: request/list/show/wait/withdraw, approve and deny as the agent (exit 4) and as the human, grants, revoke, policy |
| `memory` (23) | memory add/list/show/rm/search, lessons, retro |
| `report` (17) | report skeletons and lint, playbooks, templates |
| `leases` (16) | lease add/list/release, gc |
| `setup` (21) | whoami, doctor, route, setup, integrate, tools, usage errors |
| `tasks-v1` (61) | the task lifecycle, DoD, handoff, sync, inbox, board, brief, clock, delegate `--dry-run` |
| `hooks-v1` (40) | every hook event: session-start, prompt, pre-tool, post-tool, stop, pre-compact, session-end |
| `evidence-v1` (17) | verify, prove, evidence list/show, tools and `x` |
| `init-v1` (11) | `harness init` itself and the project contract in `.harness/project.toml` |

The `-v1` areas are the ones whose steps depend on the per-repository adoption model: they run
`harness init` as more than a neutral precondition, snapshot `.harness/tasks/**` or
`.harness/local/**`, or rely on a hook being silent in a repository that has not adopted harness.
When harness becomes per-machine (no `.harness/`, no init, state in the engineer home), these are
revised as groups; the general areas survive unchanged.

## Adding a case

1. Add an entry to the area's file in `cases/` (or a new area file; add a `replay` test to
   `golden.rs` for a new area).
2. Run the recorder for that area, and read what came out — the expected file is the truth the
   oracle produced, so read it before committing it.
3. Run the recorder again for the area and check `git diff` is empty; if it is not, the case is
   nondeterministic — find what varies before you commit it.

Keep one behaviour per case, and prefer recording the refusal an agent gets (exit 4) next to the
human's route (`HARNESS_HUMAN_CHANNEL=test`) rather than dropping either.

## What the corpus deliberately leaves out

- `harness` with no arguments, `--help` and `self path`: they print this checkout's docs path.
- `harness doctor` and `integrate --list` reflect what the recording machine has installed: with
  the pinned `PATH=/usr/bin:/bin` no runner or agent CLI is ever found, but an app installed in
  `/Applications` (Orca on the machine this was recorded on) still shows up as present. Record on
  the machine you replay on, or expect those two lines to differ.
- `harness setup --force` as the human: the rewritten identity would embed the login and hostname.
  The corpus records the agent's refusal (exit 4) instead.
- `report lint <missing file>`: v0.1 crashes with a Python traceback that names the interpreter's
  own files; excluded until the Rust side decides what that error should be.
- The wording `doctor` prints about the runtime itself differs between the oracle (a Python
  version line) and any Rust binary; the normalizer maps it to `Python <VER>`.
