# Porting the kernel to Rust

`harness` is being ported from Python (v0.1, tag `python-v0.1`, `src/harness/*.py`) to one Rust binary
(`rust/src/*.rs`). The port is **behaviour-identical on the wire**: the same command-line text, the same
exit codes, the same hook protocol, the same files in the same formats. New features wait until parity is
shown; the Python implementation stays beside the Rust one as the **oracle** for differential tests until
the cutover.

Why Rust: the hooks run on every tool call of every agent session, for years. Measured on one machine,
the same minimal hook takes 3.9 ms in Rust, 6.0 ms in Go, 15.6 ms on Bun and 77–132 ms in the Python
kernel as it was; the binary is 1.5 MB and needs no interpreter.

## Layout while the port is in progress

| Where | What |
|---|---|
| `rust/Cargo.toml`, `rust/src/` | the Rust crate (`harness` library + binary) |
| `rust/PORTING.md` | this file: the rules every module follows |
| `rust/tests/` | integration tests, including the golden corpus recorded from Python |
| `src/harness/` (Python) | the oracle. Do not change its behaviour. |
| `tests/` (Python) | the specification: each test is a sentence about what harness does |
| `data` | embedded into the binary through `rust/src/data.rs` |

At the cutover the crate moves to the repository root and the Python code is retired.

## Ground rules

1. **The Python source is the specification.** Read the whole module before writing. Where the Python is
   unclear, the tests say what was meant. Where a message is shown to a person or an agent, keep the
   wording byte for byte: the golden corpus compares it.
2. **Typed values, not maps.** A record with known fields (a task, a lease, an evidence record, an
   authorization decision) is a struct with `#[serde(default)]` on every field the Python treats as
   optional, and `#[serde(flatten)] rest: serde_json::Map` when a newer harness might add fields. Keep
   timestamps as the ISO strings the files carry and parse them (`util::parse_iso`) where a computation
   needs them; never reformat a value that is only passed through.
3. **Files.** Read JSON with `util::read_json`, write with `util::write_json` (pretty, keys in the order
   given). Append logs with `util::append_jsonl`. Mutate a shared file under `util::update_json` or
   `util::locked`. Atomic replace only: a reader never sees half a file.
4. **Errors.** `util::HarnessError` (exit 1) for what a person must fix; `HarnessError::refused` (exit
   4) for "only the human may do this"; `EXIT_ASK` (3) where authorization needs a yes. Messages say
   what happened and what to do next, as the Python ones do. No `unwrap()` on I/O, environment or user
   input in library code; `expect` is for compiled-in invariants only (a static regex, an integer parse
   of a value just validated).
5. **Time.** Always `util::now()`; it honours `HARNESS_NOW`, which the tests pin. Durations and deadlines
   through `util::parse_duration`, `util::parse_when`, `util::human_delta`.
6. **Regular expressions.** Rule patterns come from people and use PCRE habits (`(?=…)`, `(?!…)`, `(?i)`):
   compile them with `fancy_regex`. Patterns that are harness's own use `regex`.
7. **Harness stays thin.** What harness keeps is the architecture — what must be true and who decides —
   and the evolution loop. Everything a maintained tool already does is borrowed and called, never
   rebuilt: the agent body itself (Claude Code, Codex, ZCode, dsh are driven, never rebuilt), long tasks
   (LoopX and the agent tools' subagents), memory (OpenViking), argument parsing (`clap`), build, test
   and deploy (the repository's own tooling). Before writing a module, name the external thing that
   does it; harness code is only the part that decides and records. A dependency is added by saying
   here what hand-written wheel it replaces. `docs/design-brief.md`, "What harness is", has the table.
8. **Tests.** Port the Python tests that exercise the module as `#[cfg(test)]` tests in the same file.
   A test that sets an environment variable holds `testutil::Env` (the environment is process-wide);
   `testutil::Home` gives a scratch engineer home, `testutil::repository` a scratch git repository. Tests
   never touch the real `~/.harness`, the real agent settings, or the network. Nothing a test starts may
   outlive it.
9. **Style.** Match the Python doc comments' voice: short, plain, saying *why*. A function's Rust name is
   its Python name (`snake_case`); keep the module's public functions public and the rest private. Use
   `bail!("…")` to return an error. Comments explain a decision, never restate the code.
10. **Ownership.** Each module belongs to one porting lane. Do not edit a module that is not yours; if
    you need something from it that is not there yet, say so in your report instead of changing it. Do
    not commit; the lead commits.

## Building and testing

```sh
export PATH=/Users/bytedance/work/hotel-be/.worktrees/harness/bin:$PATH   # cargo wrapper: toolchain + cargo home
cd rust
cargo test --lib <module>        # the narrowest filter that covers your change
cargo test                       # everything, before you report
cargo build --release            # the binary: ../target/release/harness
```

The build directory is shared by every lane: builds queue on cargo's lock, so run the narrowest test
filter you can and avoid `cargo clean`. `rustfmt` is on the same PATH: run it on the files you own.

## Waves and ownership

| Wave | Lane | Modules | State |
|---|---|---|---|
| 0 | lead | `util`, `paths`, `config`, `rules`, `data`, `journal` | done |
| 1 | shell | `shell`, `tripwires` |done |
| 1 | state | `inbox`, `clock` |done |
| 1 | environment | `evidence`, `leases`, `lineage` |done |
| 1 | memory | `memory`, `report`, `retro` |done |
| 1 | golden | `tests/golden/**`, `tests/golden.rs` |done |
| 2 | tasks | `tasks`, `handoff` | done |
| 2 | auth | `auth`, `contract`, `notify` | done — reviewed by the lead line by line |
| 3 | hooks | `hooks`, `brief` (+ `inbox` per engineer) | done — the lead finished it and wired 0.3 into it |
| 3 | orchestration | `route`, `loopx`, `openviking` | done — the lead closed a process-environment defect |
| 3 | setup | `bootstrap`, `doctor`, `toml_edit` (+ `config::set_value`) | done |
| 3 | wiring | `integrations` | done |
| 3 | lead | `asks` (A10), `claims` (A11), `tools` (M14); ancestry read fail-closed | done |
| 4 | cli | `cli`, `main`, golden areas un-ignored | |
| 4 | commands · work | `commands/mod`, `commands/work` | |
| 4 | commands · gates | `commands/gates` | |
| 5 | lead | golden run; thin out the kernel — delete `route`'s delegate and drive, `loopx`, the memory that is not lessons, the hand-written HTTP client, the adapters of tools nobody uses; cutover; docs | |

The four wave-3 lanes stopped at 15:22 on 2026-12-18 on the account's usage limit, each in its
last full run. Their files compiled and their tests passed; the lead read the diffs of the shared
files and of the paths that decide, found three things (a promoted lesson written as one inline
table instead of a check, a runner's marks set on the harness process, two tests that waited for a
writer that had landed), closed them, and committed the wave lane by lane.

## The model (corrected 2026-12-18): machine, engineer, repository

The Python version was built around *adopting a repository*: nothing ran in a repository until it held
`.harness/project.toml`, and tasks, handoffs, the inbox and evidence all belonged to that repository. The
owner rejected that model. harness is installed **per machine**; one machine may host **several
engineers**; an engineer works across **every repository** on that machine; a repository needs nothing
installed and nothing committed. From wave 2 on, port to this model, not to the Python one:

| Level | What it is | Where its state lives |
|---|---|---|
| Machine | one installation and one roster of engineers | `~/.harness/machine.toml`, `~/.harness/engineers/<name>/` |
| Engineer | one engineer: identity, policy, authorization, memory, **tasks and handoffs**, **inbox**, evidence | its own home directory |
| Repository | a place the engineer works; any number of them | nothing by default |

- **`HARNESS_HOME` is the machine home** (`~/.harness` when it is not set): it holds `machine.toml` and
  `engineers/<name>/`, nothing else. It never names an engineer directly.
- **Which engineer is this invocation for** — resolved by `machine::resolve`, in order: an explicit
  `--engineer <name>`; the `HARNESS_ENGINEER=<name>` environment variable (what the hooks a session
  starts inherit); the roster's route with the longest path prefix of the working directory; the
  roster's `default`; the only engineer there is — and on a machine that has none yet, `default`, so
  the first session needs no ceremony and naming the engineer later gives that same directory its
  identity. A name that matches nobody is an error (exit 64), never a fall-through to somebody else's
  authority; several engineers and no default is the human's choice to make. `paths::home()` is the
  home of the engineer so settled (`engineers/_none` when none can be — nothing is written there on
  purpose; a command settles `machine::current()` first).
- **Tests**: `testutil::Home` is a scratch machine whose engineer is `default`; `Home::machine()`,
  `Home::engineer()`, `testutil::engineer_dir(machine, name)` are the paths to assert on. A test never
  takes the environment lock twice (`Env::none()` then `Env::set(..)` in one thread waits forever): use
  `Home::set_more` to change a variable.
- **A repository is worked in, not adopted.** Hooks are active for the engineer's sessions in every
  directory. `Project` in the code keeps its name and means *the repository, or working directory, a
  command runs in* — always constructible, never "not initialised".
- **What "verified" means in a repository** is found in this order, first hit wins: what the engineer set
  for that repository (kept in the home, `repos/<key>.toml`); what the repository volunteers in
  `.harness/project.toml` (optional — for a team that wants to share a contract through git; it can
  tighten, never loosen); an automatic detection, cached in the home. `harness init` still writes a
  repository contract for those who want one; it is no longer a precondition for anything.
- **Tasks belong to the engineer.** A task names a *workspace root*: the repository it was started in,
  or a directory above when the work spans repositories. At creation every git repository under that
  root gets a baseline (its HEAD and its tree id); at the Definition of Done, each repository that left
  its baseline must be committed, pushed and pass its own verification. Handoff references are
  workspace-relative. Task records and handoffs live in the home and are never written into a repository
  unless the engineer asks for that repository (`handoff.in_repo`).
- **The inbox and the board belong to the engineer**, not to a repository: the human talks to one
  engineer in one front desk while the work sits in many repositories. Messages are tagged with the
  session and the directory they were said in.
- **Evidence belongs to the engineer** and records the repository it ran in.
- **Authorization keeps its scope.** Grants and streaks stay per scenario × scope × repository
  (`id@place`), computed for whatever repository the action lands in; outside any repository the key is
  `-`, as before.

What stays as the Python has it: every file format inside the engineer's home; the hook protocol; the
policy and its rules; the Definition-of-Done items and their wording.

## The wave-3 brief (shared by its lanes)

Wave 3 ports what *drives* the engineer and what installs it. Read this whole file first; the ground
rules and "The model" are binding. What every wave-3 lane needs beyond them:

**What waves 1 and 2 left for you** (all committed, all green — call them, do not re-port them):
`machine` (roster, `current()`, `create`), `tasks` (`focused()`, `evaluate(root, task, false)`,
`gaps`, `summarize`, `create`, `block`, `set_state`), `handoff` (`refresh`, `checkpoint`, `check`),
`auth` (`gate`, `inspect`, `failsafe`, `pending`, `note_agent`, `agent_origin`, `human_channel`,
`chat_decisions`, `ONLY_HUMAN`), `contract` (`review`, `accept`, `describe`), `notify::send`,
`inbox`, `clock`, `memory` (`for_brief`, `for_brief_lessons`), `evidence::run_recorded`, `leases`,
`lineage`, `journal`, `report`, `retro`, `rules`, `data`, `shell`, `tripwires`.

**Where session state lives now.** Nothing an engineer needs is written into a repository. What the
Python kept under `<repo>/.harness/local/` — the session files, the stop counter, the evaluation
cache — belongs in the engineer's home (`paths::home()`): propose a layout under `sessions/` and say
so in your report. `paths::project_state_dir(project_id)` is the per-repository place in the home.

**The task in hand and its root.** A hook finds the task with `tasks::focused()`; the workspace is
`task.root`; the repository the command runs in is still `paths::find_project(cwd)` (a `Project`).
Evidence is recorded against that `Project`; the Definition of Done is `tasks::evaluate(&root, &task,
false)`.

**Agent tools are wired once per machine, not per repository.** The hook command a tool's settings
name carries no engineer and no repository: `harness hook <event>` resolves the engineer on every
invocation (`machine::current()`) and the repository from the working directory the event names.

**ZCode is wired in this wave, to the enforced level.** Its contract, verified against its bundle
(`glm/zcode.cjs`, read-only; see "ZCode's hook contract" below): seven events — `SessionStart`,
`UserPromptSubmit`, `PreToolUse`, `PermissionRequest`, `PostToolUse`, `PostToolUseFailure`, `Stop`;
a hook is a process whose stdout must be one strict-JSON object (an unknown key is dropped, a line
that is not JSON breaks the hook); `PreToolUse` speaks through `hookSpecificOutput.permissionDecision`
(`allow` | `ask` | `deny`); **a `Stop` hook may refuse at most three times in one turn** — the stop
gate must count and, on the third, let the turn end with everything still missing said plainly,
never trap the agent; hooks are off until `~/.zcode/cli/config.json` has `hooks.enabled = true`; a
ZCode session sets `ZCODE_SESSION_ID`, `ZCODE_PROJECT_DIR`, `ZCODE_ENV` in the shells it runs and
never `CLAUDECODE`. The working directory arrives as `ZCODE_PROJECT_DIR` / `CLAUDE_PROJECT_DIR` or
the event's own `cwd`.

**Tests never touch the real machine.** A test that would write an agent tool's settings, the
engineer's home or the roster writes under a scratch `HOME` / `HARNESS_HOME` only (`testutil::Home`
and `Home::set_more("HOME", …)`). Git fixtures scrub `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`
and `GIT_TERMINAL_PROMPT` (see `tasks.rs`'s `scrub_git`).

**Not in this wave** — port only, add no feature: external asks (A10), claims citing evidence (A11),
the core-path authorization scenario (H7), token accounting (A3), automatic leases (H3), parallel
lanes (A8). The lead adds those after the port, with their own tests.

## The wave-4 brief: the command line (shared by its lanes)

The binary has to do what the Python's did, byte for byte where the corpus says so: `tests/golden.rs`
runs `CARGO_BIN_EXE_harness` and compares its output after normalization. Six areas of the corpus do
not depend on the model (`auth-check` 276, `auth` 35, `memory` 23, `report` 17, `leases` 16, `setup`
21) and must pass as recorded. The `-v1` areas were recorded against the old model and are recorded
again once the commands exist (`python3 rust/tests/golden/record.py`, with the Python of tag
`python-v0.1` as the oracle).

- **`clap` parses.** No argparse emulation: help and usage errors are clap's (a usage error exits 2).
  The destination names are argparse's, because the command lanes read `args.opt("task")` by them.
  Python's wording stays the specification for what a command prints as its result and for its error
  messages; a recorded case that holds argparse's own usage or help text is recorded again after the
  cutover.
- **The parsed command is one shape**, so no command waits on the parser: `cli::Args` holds the
  option values by name (`flag("dry_run")`, `opt("task")`, `list("dod")`, `positionals()`), the way
  argparse's `Namespace` did.
- **Three files, three owners.** `src/commands/mod.rs` and `src/commands/work.rs` are the `work`
  lane's: the common helpers (`project()`, `task()`, `say`) and the commands for tasks, acceptance,
  the inbox, the handoff, the brief, the board, the clock, setup, init, doctor, integrate, whoami.
  `src/commands/gates.rs` is the `gates` lane's: authorization, evidence (`verify`, `prove`,
  `evidence`), `tools` and `x`, the report and retro, lessons, leases and `gc`, `hook`, `channel`,
  `self`, and the 0.3 adds (`ask add|list|send|answer|withdraw`, `tool note|learn|generate|check`,
  `bootstrap`). `src/cli.rs` and `src/main.rs` are the `cli` lane's, and it is the one that turns the
  golden areas on.
- **Not ported, on purpose** (ground rule 7): `route`, `delegate`, `drive`, `memory *`, `playbook`,
  `template`, `loopx *`, and `tool run`. They are what the borrowed tools are for.
- **`commands::human(action)` comes first** in every command of the gates lane that decides
  something: `auth approve|deny|grant|revoke|withdraw|policy`, `contract` acceptance, `integrate
  --remove`, the roster. With an empty `auth::human_channel()` it refuses with `auth::ONLY_HUMAN`
  and exit 4, exactly as `commands._human` did. `HARNESS_DELEGATED=1` or `HARNESS_DRIVEN=1` refuses
  first of all.
- **Output discipline**: a command prints through one writer, so the corpus and a test see the same
  bytes; a `Refused` is exit 4, a usage error exit 2, a failed check its own code.
- **Tests** are the Python's, ported: `tests/test_cli.py` and the command tests of every other
  `tests/test_*.py`, one Rust test per Python test, named for it.

What exists already, so a lane starts from it and not from a blank file:

- `src/cli.rs` has `Args` (`path`, `values`, `positionals`) with `flag`, `opt`, `given`, `number`,
  `list`, `first`, `set`, and `usage(program, text)`, whose exit code is argparse's 2. `parse` is a
  stub that refuses: the grammar is the `cli` lane's to write.
- `src/commands/mod.rs` has the shared pieces: `say` (and `capture`, which a test holds while it
  reads what a command printed), `project`, `maybe_project`, `task_arg`, `is_agent`, `human`,
  `not_an_agent` — ported from `commands.py`'s top and held by their tests. Do not copy them into
  a command file; call them.
- `src/commands/work.rs` and `src/commands/gates.rs` exist as doc comments and nothing else.
- `tools::write(root)` is what `bootstrap --write` calls (M14); `tools::note(task, failed, passed,
  because)` is what `tool note` calls; `asks::add|send|answer|withdraw|open|board|render` are what
  `ask …` calls.
- A lane that has to stop writes where it stopped in a file of its own, `rust/PORTING-<lane>.md`:
  what is ported, what is not, what the last test run said. The lead reads that first.

## Notes for later waves

Written by the lead after reviewing waves 1 and 2; each is something a later lane would otherwise
rediscover the hard way.

- **The command line is where "is this the human?" is enforced.** `auth::decide`, `withdraw`,
  `add_grant`, `revoke` and `contract::accept` are library functions and do not ask who is calling.
  Port Python's `commands._human(action)` and call it first in every one of those commands: with an
  empty `auth::human_channel()` print `auth::ONLY_HUMAN` and exit 4. The roster commands — `engineer
  add`, `engineer default`, `engineer remove` — need the same gate. (`auth::tamper_reason` already
  refuses these verbs when an *agent's* shell runs them; the gate in the command covers a relay that
  hands the line to a fresh process.)
- **`harness auth check` is a recorded contract.** Back it with `auth::inspect` and print
  `Decision::decision_json()`; the 276 recordings in `rust/tests/golden/expected/auth-check.json` are
  the bytes to match. `auth::python_json` is the Python `json.dumps` dialect whenever a command prints
  JSON the oracle printed.
- **Project-level Definition-of-Done items are evaluated for the root project only.** In a workspace
  whose root is not a repository, `[[dod.item]]` of the repositories below it are not run (each
  repository's `gates.verify` is). When project checks become the mechanism for architecture rules
  (0.4), run each repository's own items under its `@<path>` id.
- **A repository that appears under the root after the task began** is judged as having left a
  baseline it never had (`tasks::Evaluation::new`); its `committed` verdict says so on pass.
- **Long single commands are expensive, not dangerous.** Seven built-in wires need the backtracking
  engine and scan every position of a segment: about 45 ms each at 200 KB. The engine's budget is
  a billion steps and `auth::trips` refuses when it runs out; a 200 KB segment takes about two
  seconds to weigh. If hooks ever see such lines often, cut what a wire scans to its first tens of KB
  unless the pattern names the tail.
- **Git fixtures in tests must scrub the developer's git configuration** —
  `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`, `GIT_TERMINAL_PROMPT` — as `tasks.rs`'s `scrub_git`
  does; a credential helper in the global configuration makes every fixture commit slow.
- `tasks::detect_gate` is `bootstrap.detect_gate` waiting for its module; move it there in wave 3
  and keep `tasks::gate_for` calling it.

### What 0.3 adds — the lead's modules, built and waiting for the hooks wave

Three modules are committed ahead of the hooks wave and read by nobody yet:

- **`asks`** (`4768e8a`) — what a task needs from someone else (A10). The brief carries
  `asks::line(task_id, moment)`; the stop gate adds `asks::gate_problems(task, moment)` to its
  reasons: a blocked task that has asked nobody, an ask left unsent past its grace.
- **`claims`** (`74f2791`) — a sentence of the last message that says an outcome is reached must cite
  an evidence id or a commit, and the citation is checked (A11). The stop gate calls
  `claims::problems(last_assistant_message, task)` **once per stop sequence** — a second refusal
  teaches nothing — and journals what was unsupported on the later ones, so the report can count it.
- **The ancestry is read fail-closed** (`5859131`): `lineage::walk` says what stopped it, and
  `auth::agent_origin()` answers '' only when the walk reached the system.

**M14 — harness generates and maintains the tools.** The owner's correction of 2026-12-18, twice:
first "remembering is not enough, it has to be a deterministic tool", then "harness itself generates
and maintains a whole set of build and deploy scripts — first a skill, then an application, which is
more efficient than a skill". `docs/design-brief.md` has the row.

- **The manifest is the source.** `.harness/tools.toml`, `version = 1`: `[[toolchain]]` (`name`,
  `need`, `check`), `[[step]]` in a known order (`name`, `run`, `timeout`, `after`, `check`, and for
  a learned one `why` and `learned_from`, the two evidence ids that showed the need).
  `tools::Manifest` reads it strictly.
- **Harness generates the set from it**, all under `.harness/tools/` and committed with the code:
  - `check`, `setup`, `build`, `test`, `deploy` — a script of three lines each, ending in
    `exec harness tool run <step> "$@"`. They are what any agent, a person or CI runs; nothing in
    them is left to a reader.
  - `skills/<step>.md` — the same knowledge as a skill: what the step is for, what it needs, the
    command it runs, what a failure looks like, and every fix learned into it with its reason. It
    is for an agent that has to go beyond the deterministic path.
  - `README.md` — what the directory is and how it changes: never by editing a generated file; by
    `harness tool learn`, which writes the manifest and generates again.
- **The application is `harness tool run <step>`**: it reads the manifest, refuses one that does not
  parse or that names a step waiting for itself, runs the toolchains' checks first and fails fast
  (`Manifest::environment_problems`), then the step and whatever it names in `after`, in order — a
  step whose `check` passes is skipped — each through `evidence::run_recorded_env` under the
  manifest's time limit, and prints the receipt. No model is in this path: it costs one process
  start plus the command itself, and it is the same every time. A skill is read by a model on every
  use.
- **Learning is how the tool evolves (M11).** `harness tool learn --failed <id> --passed <id> --what
  "<what was done to the machine>" --run "<the command that does it>" [--check "<true when already
  done>"] [--name <step>]` adds a step with `why` and `learned_from`, generates again, and journals
  `tool.learn` with both ids. The stop gate's question about a fix made by hand (`tools::problems`)
  is answered by it — or by `harness tool note` when it was the code after all.
- **Drift is named.** `harness tool check` compares every generated file with what the manifest
  generates now; one that differs was edited by hand. `harness tool generate` writes the set again.
- `harness bootstrap` prints what detection finds; `--write` writes the manifest and the set where
  the repository has none, and never overwrites a manifest that is there — steps learned the hard
  way live in it.

What exists in `rust/src/tools.rs` already and must keep its signature, because the hooks and the
`gates` lane call it: `Manifest::{parse, load, step, ordered, gate, environment_problems, to_text}`,
`propose`, `write`, `hand_fixes`, `problems`, `note`, `line`, `SCRIPTS`, `MANIFEST`.

**The evolution loop (M11) — one path, not three.** Not built; the lane that builds it reads this.
Today the loop is three manual commands that share nothing but a file: `retro` looks at a finished
task, `lesson promote` turns a text into a check by hand, `tool learn` writes a fix into the tool when
the stop gate asks. What the self-improving harnesses the project read about agree on is a loop with a
verification step before anything is adopted; harness has every ingredient and no loop. It keeps the
loop and borrows the rest: git for replay, the gate runner for measuring, the agent for phrasing.

- **Perceive** (`evolve::candidates(engineer)`): from the records, with no model —
  a hand fix (the same command failed and passed on one commit: `tools::hand_fixes` across tasks), a
  stall met twice (`stop.stall` in the journal with the same mark), a correction heard twice (inbox
  messages triaged `feedback` or `decision` that share a line), a claim sent back
  (`claims.unsupported`). Each candidate names the evidence.
- **Propose**: a candidate becomes a *task for the agent* — "write a check that fails on the tree of
  run A and passes on the tree of run B" — because phrasing a check is the agent's work, not
  harness's. The agent returns a command (and, for a hand fix, the fix as a tool step).
- **Verify on replay** (`evolve::replay(check, bad, good)`): the two evidence records name two
  commits; each is checked out into a scratch worktree of the repository (`git worktree`, given back
  afterwards, as a lease), the candidate check runs on both through `evidence::run_recorded`, and the
  result is a measurement: fail on `bad`, pass on `good`, and pass on the last tree of the last three
  finished tasks (no false alarm). Nothing is adopted on an opinion.
- **Keep or revert**: a verified check is written where it lives — `[[dod.item]]` in the contract, a
  step in the tool — as an owner decision asked once (H5), and journaled `evolve.keep` with the
  measurement; one that fails replay is journaled `evolve.revert`, with the measurement, and is not
  proposed again for the same evidence.
- It stays small: reading records, two worktrees, a runner, a journal. What is external stays
  external — no model call, no simulator of harness's own.

**H7 — what a core request path depends on is the human's decision.** Not built yet; the lane that
builds it reads this. In the benchmark case the agent added two supplier calls to the most critical
path unasked, and in the other tool sat through sixteen serial approvals of single patches: the rule
has to be exact, not loud.

- **The repository declares its core paths and what a dependency line looks like**, in
  `project.toml`: a `[core]` table with `path` (globs) and `dependency` (regular expressions; a line
  of a core-path file that matches one is a dependency of the path — an import of a client package,
  a call that leaves the process, a queue it publishes to). `ProjectConfig` gains the table with
  `#[serde(default)]`; a repository that declares nothing is not asked anything.
- **An edit is judged by what it changes.** In `hooks::pre_tool`, for Write, Edit and MultiEdit on a
  file under a core path: the lines the edit adds or removes that match a `dependency` pattern. Only
  when there are such lines is the edit put through `auth::inspect` as the existing scenario
  `owner-decision`, scope `core-path@<project>` — asked once, remembered like any other scenario
  (three approvals make it standing). No new scenario: the recorded corpus names the ones there are.
- **What a shell did is judged at the stop.** A task that changed a core-path file (against its
  baseline) is asked, in the stop gate, for every dependency line its diff adds or removes that no
  approval covers: `harness auth request --scenario owner-decision --scope core-path@<project>` and
  the human's answer, or a note on the task that names the human's message. Neither, and the stop is
  refused — once per stretch, like claims.
- The diff is read with `git diff <base>…HEAD` plus the working tree, restricted to the core paths;
  a pattern that cannot be evaluated counts as a match (fail closed, as `auth::trips` does).

### ZCode's hook contract (verified against `zcode.cjs` on 2026-12-18)

ZCode speaks the Claude Code dialect with three differences the `integrations` and `hooks` lanes must honour:

- **Seven events, no more**: `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PermissionRequest`,
  `PostToolUse`, `PostToolUseFailure`, `Stop`. There is no `PreCompact`, `SubagentStop`, `SessionEnd` or
  `Notification`; a hook file naming one is dropped.
- **Output is JSON with a strict schema** — an unknown key fails validation and the hook's effect is
  discarded. Plain text on stdout (the text dialect the other tools take) does not work. Accepted:
  - top level: `additionalContext`, `continue`, `decision` (`approve` | `block`), `reason`,
    `systemMessage`, `hookSpecificOutput`;
  - `hookSpecificOutput` by `hookEventName`: `PreToolUse` takes `permissionDecision`
    (`allow` | `ask` | `deny`), `permissionDecisionReason`, `updatedInput`, `additionalContext`; the
    other events take `additionalContext`.
  So: context is `{"additionalContext": "…"}`, a refusal before a tool is
  `{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "…"}}`,
  and a refused stop is `{"decision": "block", "reason": "…"}`.
- **A stop can be refused at most three times per turn.** The stop gate's stall rule (three refusals
  without progress, ten against the same gaps) must cap at three here and then say so in the third
  refusal. The integration level is "enforced, up to three refusals".
- **Where it is configured**: the `hooks` key of `~/.zcode/cli/config.json` (or the workspace's
  `.zcode/config.json`), shaped `{"enabled": true, "events": {"<Event>": [{"matcher"?, "hooks": […]}]}}`;
  configuration-file hooks are **off until `hooks.enabled` is true**. A hook is
  `{"type": "process", "command": "<harness>", "args": ["hook", "pre-tool", "--agent", "zcode"], "timeoutMs": …}`
  (`process` runs without a shell; `timeout` on a `command` hook is in seconds). Hooks always run inline.
- **A ZCode session is not marked `CLAUDECODE`.** Its environment carries `ZCODE_SESSION_ID`,
  `ZCODE_PROJECT_DIR`, `ZCODE_ENV`, and the Claude-compatible `CLAUDE_SESSION_ID`,
  `CLAUDE_CODE_SESSION_ID`, `CLAUDE_PROJECT_DIR`. `auth::agent_origin` must recognise the `ZCODE_*`
  markers, or an agent's own shell is taken for the human's and the self-approval guard never fires.
