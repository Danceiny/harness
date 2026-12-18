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
| `rust/PORTING.md` | this file: the rules every module follows, and where the port stands |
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
   rebuilt: the agent body itself (Claude Code, Codex, ZCode, dsh are started through their own CLIs and
   driven through their hooks, never rebuilt), long runs (LoopX and the agent tools' subagents), recall
   (OpenViking; the engineer's notes are files), argument parsing (`clap`), build, test and deploy (the
   repository's own tooling — harness generates the scripts and has no runner). Nothing that 0.1 did is
   dropped: a module of the Python's is ported unless it was a wheel, and then it is replaced by the
   thing that does it better. Before writing a module, name the external thing that does it; harness
   code is only the part that decides, the part that records, and a thin bridge. A dependency is added
   by saying here what hand-written wheel it replaces. `docs/design-brief.md`, "What harness is", has
   the table.
8. **Tests.** Port the Python tests that exercise the module as `#[cfg(test)]` tests in the same file.
   A test that sets an environment variable holds `testutil::Env` (the environment is process-wide);
   `testutil::Home` gives a scratch engineer home, `testutil::repository` a scratch git repository. Tests
   never touch the real `~/.harness`, the real agent settings, or the network. Nothing a test starts may
   outlive it.
9. **Style.** Match the Python doc comments' voice: short, plain, saying *why*. A function's Rust name is
   its Python name (`snake_case`); keep the module's public functions public and the rest private. Use
   `bail!("…")` to return an error. Comments explain a decision, never restate the code.
10. **Ownership.** When the work is split between lanes, each module belongs to one lane. A lane does not
    edit a module that is not its own; if it needs something from it that is not there yet, it says so
    in its report instead of changing it. The lead commits.

## Building and testing

It needs a stable Rust toolchain (1.85 or later); recording the golden corpus also needs Python 3.

```sh
cd rust
cargo test --lib <module>        # the narrowest filter that covers your change
cargo test                       # everything, before you report
cargo build --release            # the binary: ../target/release/harness
```

The build directory is the repository's `target/` (`rust/.cargo/config.toml`), so builds from several
checkouts of the crate queue on cargo's lock: run the narrowst test filter you can while iterating, and
do not `cargo clean`. Run `rustfmt` on the files you change.

## Where the port stands

| Wave | Modules | State |
|---|---|---|
| 0 | `util`, `paths`, `config`, `rules`, `data`, `journal` | done |
| 1 | `shell`, `tripwires`, `inbox`, `clock`, `evidence`, `leases`, `lineage`, `memory`, `report`, `retro`, the golden corpus | done |
| 2 | `tasks`, `handoff`, `auth`, `contract`, `notify` | done |
| 3 | `hooks`, `brief`, `route`, `loopx`, `openviking`, `bootstrap`, `doctor`, `toml_edit`, `integrations`, `asks`, `claims`, `tools` | done |
| 4 | `cli`, `main`, `commands/*`: every command the Python had, and the ones 0.3 adds | done |
<<<<<<< HEAD
| 5 | `toml_edit` borrowed; `crates/harness-bridge` holds LoopX version/protocol + OV HTTP/HTTPS; orchestration in `src/bridge/`. See `docs/integrations-landscape.md`. | in progress |
=======
| 5 | `crates/harness-bridge`: version matrix, LoopX CLI invoke + todo protocol, OV HTTP/HTTPS + envelope decode; engineer-state orchestration remains in `src/bridge/`. Cutover + docs. See `docs/integrations-landscape.md`. | in progress |
>>>>>>> e4764ab (Extract LoopX protocol and OV envelope into harness-bridge)

The binary serves 98 commands: the 77 the Python had, and 21 that 0.3 adds (`ask add|list|send|answer|
withdraw|board`, `engineer list|add|default|remove`, `evolve list|order|settle|replay|revert|keep`,
`tool note|learn|generate|check`, `bootstrap`). Each is in the grammar (`cli.rs`) and served by exactly
one command file. Tests in `commands/mod.rs` and `cli.rs` read those files as text and keep that true:
every path they serve is in the grammar, every command the Python had is in it and served, every leaf of
the grammar is served, and every option a command reads is one its grammar defines.
`rust/tests/golden/README.md` says how the corpus is recorded, replayed and normalized.

Two hand-written wheels were replaced in wave 5, each by the maintained crate that does it
(ground rule 7). `ureq` takes the place of the HTTP/1.1 client `openviking.rs` carried: 218 lines
of connecting, writing, reading and de-chunking are 68, built without TLS as before, so a server
URL is plain `http://`. `toml_edit` takes the place of the line editor of `toml_edit.rs`: the
scanner for strings, comments and brackets and its three regular expressions are gone, and a table
written with dotted keys, a quoted header or an inline table — which the Python's line editor
could only tell the human to edit by hand — is edited in place. What stays harness's own is where
a new line or a new table goes.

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
  repository contract for those who want one; it is no longer a precondition for anything —
  `verify`, `prove`, `evidence`, `tool` and the rest take the repository they run in as it is.
  `delegate` and `drive` are the exception: a work order is written from the contract.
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

## What waves 3 and 4 settled

Nothing an engineer needs is written into a repository. What the Python kept under `<repo>/.harness/local/`
— the session files, the stop counter, the evaluation cache — lives in the engineer's home
(`paths::home()`); `paths::project_state_dir(project_id)` is the per-repository place in the home.

**The task in hand and its root.** A hook finds the task with `tasks::focused()`; the workspace is
`task.root`; the repository the command runs in is still `paths::find_project(cwd)` (a `Project`).
Evidence is recorded against that `Project`; the Definition of Done is `tasks::evaluate(&root, &task,
false)`.

**Agent tools are wired once per machine, not per repository.** The hook command a tool's settings
name carries no engineer and no repository: `harness hook <event>` resolves the engineer on every
invocation (`machine::current()`) and the repository from the working directory the event names.

**ZCode is wired, to the enforced level.** Its contract, verified against its bundle (`glm/zcode.cjs`,
read-only; see "ZCode's hook contract" below): seven events — `SessionStart`, `UserPromptSubmit`,
`PreToolUse`, `PermissionRequest`, `PostToolUse`, `PostToolUseFailure`, `Stop`; a hook is a process whose
stdout must be one strict-JSON object (an unknown key is dropped, a line that is not JSON breaks the
hook); `PreToolUse` speaks through `hookSpecificOutput.permissionDecision` (`allow` | `ask` | `deny`);
**a `Stop` hook may refuse at most three times in one turn** — the stop gate counts and, on the third,
lets the turn end with everything still missing said plainly, never traps the agent; hooks are off until
`~/.zcode/cli/config.json` has `hooks.enabled = true`; a ZCode session sets `ZCODE_SESSION_ID`,
`ZCODE_PROJECT_DIR`, `ZCODE_ENV` in the shells it runs and never `CLAUDECODE`. The working directory
arrives as `ZCODE_PROJECT_DIR` / `CLAUDE_PROJECT_DIR` or the event's own `cwd`.

**Tests never touch the real machine.** A test that would write an agent tool's settings, the
engineer's home or the roster writes under a scratch `HOME` / `HARNESS_HOME` only (`testutil::Home`
and `Home::set_more("HOME", …)`). Git fixtures scrub `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`
and `GIT_TERMINAL_PROMPT` (see `tasks.rs`'s `scrub_git`).

## The command line

The binary does what the Python's did, byte for byte where the corpus says so: `tests/golden.rs`
runs `CARGO_BIN_EXE_harness` and compares its output after normalization. All ten areas — 517
cases — were recorded with the Python of tag `python-v0.1` as the oracle and pass as recorded.

- **`clap` parses.** No argparse emulation: help and usage errors are clap's (a usage error exits 2).
  The destination names are argparse's, because the command files read `args.opt("task")` by them.
  Python's wording stays the specification for what a command prints as its result and for its error
  messages; that help and usage are clap's is the first written-down difference of the corpus.
- **The parsed command is one shape**, so no command waits on the parser: `cli::Args` holds the
  option values by name (`flag("dry_run")`, `opt("task")`, `list("dod")`, `positionals()`), the way
  argparse's `Namespace` did.
- **One file per kind of command**, behind `commands::dispatch`. `commands/mod.rs` holds the pieces
  every command needs (`say`, `project`, `human`). `work.rs`: tasks, acceptance, the inbox, the
  handoff, `checkpoint` and `done`, the brief, the board, the clock, setup, init, doctor, integrate,
  whoami and the roster. `gates.rs`: authorization, evidence, `x` and `tools`, the report and retro,
  lessons, leases and `gc`, the hook entry point, `channel` and `self`, and the 0.3 adds `ask`,
  `tool note|learn|generate|check`, `bootstrap`. `evolve.rs`: the evolution loop's commands.
  `route.rs`, `memory.rs`, `loopx.rs` and `documents.rs`: the bridges to the agent tool, to OpenViking,
  to LoopX, and the playbooks and templates.
- **Not ported, on purpose** (ground rule 7): `tool run`. It was never 0.1's — it was a runner the port
  grew for M14, and the generated scripts are the application. Everything 0.1 did is ported, the
  thirteen commands a first cut of the surface dropped among them (`route`, `delegate`, `drive`,
  `memory add|list|show|rm|search`, `playbook`, `template`, `loopx bind|unbind|push|show`).
- **`commands::human(action)` comes first** in every command that decides something: `auth
  approve|deny|grant|revoke|withdraw|policy`, `contract` acceptance, `integrate --remove`, the roster.
  With an empty `auth::human_channel()` it refuses with `auth::ONLY_HUMAN` and exit 4, exactly as
  `commands._human` did. `HARNESS_DELEGATED=1` or `HARNESS_DRIVEN=1` refuses first of all.
- **Output discipline**: a command prints through one writer, so the corpus and a test see the same
  bytes; a `Refused` is exit 4, a usage error exit 2, a failed check its own code.
- **Tests** are the Python's, ported: `tests/test_cli.py` and the command tests of every other
  `tests/test_*.py`, one Rust test per Python test, named for it.

## Notes

Each is something a later change would otherwise rediscover the hard way.

- **The command line is where "is this the human?" is enforced.** `auth::decide`, `withdraw`,
  `add_grant`, `revoke` and `contract::accept` are library functions and do not ask who is calling.
  Python's `commands._human(action)` is called first in every one of those commands: with an empty
  `auth::human_channel()` print `auth::ONLY_HUMAN` and exit 4. The roster commands — `engineer add`,
  `engineer default`, `engineer remove` — need the same gate. (`auth::tamper_reason` already refuses
  these verbs when an *agent's* shell runs them; the gate in the command covers a relay that hands the
  line to a fresh process.)
- **`harness auth check` is a recorded contract.** It is backed by `auth::inspect` and prints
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

### What 0.3 adds

Three modules were built ahead of the hooks and the commands that read them:

- **`asks`** (`4768e8a`) — what a task needs from someone else (A10). The brief carries
  `asks::line(task_id, moment)`; the stop gate adds `asks::gate_problems(task, moment)` to its
  reasons: a blocked task that has asked nobody, an ask left unsent past its grace.
- **`claims`** (`74f2791`) — a sentence of the last message that says an outcome is reached must cite
  an evidence id or a commit, and the citation is checked (A11). The stop gate calls
  `claims::problems(last_assistant_message, task)` **once per stop sequence** — a second refusal
  teaches nothing — and journals what was unsupported on the later ones, so the report can count it.
- **The ancestry is read fail-closed** (`5859131`): `lineage::walk` says what stopped it, and
  `auth::agent_origin()` answers '' only when the walk reached the system.

The commands the sections below name — `tool …`, `evolve …`, `bootstrap` — are the Rust binary's; the
Python has none of them, and its own test holds every `` `harness …` `` written in the repository to
its command line. So they are written without the program's name.

**M14 — harness generates and maintains the tools.** The owner's correction of 2026-12-18, twice:
first "remembering is not enough, it has to be a deterministic tool", then "harness itself generates
and maintains a whole set of build and deploy scripts — first a skill, then an application, which is
more efficient than a skill". `docs/design-brief.md` has the row.

- **The manifest is the source.** `.harness/tools.toml`, `version = 1`: `[[toolchain]]` (`name`,
  `need`, `check`), `[[step]]` in a known order (`name`, `run`, `timeout`, `after`, `check`, and for
  a learned one `why` and `learned_from`, the two evidence ids that showed the need).
  `tools::Manifest` reads it strictly.
- **Harness generates the set from it** (`tools::generate`, rendered by `toolgen`), all under
  `.harness/tools/` and committed with the code:
  - one standalone `sh` script per step (`check`, `setup`, `build`, `test`, `deploy`) — the
    application level. Each finds the repository root from its own location, fails fast on a
    toolchain that is not there, runs what its step names in `after`, then its own command. Nothing
    in them calls harness and nothing in them is left to a reader: any agent, a person or CI runs
    `./.harness/tools/test`. A script that is already as it should be is not written again.
  - `skills/<step>.md` — the same knowledge as a skill: what the step is for, what it needs, the
    command it runs, what a failure looks like, and every fix learned into it with its reason. It
    is for an agent that has to go beyond the deterministic path.
  - `README.md` — what the directory is and how it changes: never by editing a generated file; by
    `tool learn`, which writes the manifest and generates again.
- **No runner of harness's own.** A `tool run <step>` command that read the manifest and ran the step
  through the evidence recorder was dropped on 2026-12-18: the scripts are the application, and a run
  someone wants recorded goes through `harness prove -- ./.harness/tools/test` like any other command.
- **Learning is how the tool evolves (M11).** `tool learn --failed <id> --passed <id> --what
  "<what was done to the machine>" --run "<the command that does it>" [--check "<true when already
  done>"] [--name <step>]` adds a step with `why` and `learned_from`, generates again, and journals
  `tool.learn` with both ids. The stop gate's question about a fix made by hand (`tools::problems`)
  is answered by it — or by `tool note` when it was the code after all.
- **Drift is named.** `tool check` compares every generated file with what the manifest
  generates now; one that differs was edited by hand. `tool generate` writes the set again.
- `bootstrap` prints what detection finds; `--write` writes the manifest and the set where
  the repository has none, and never overwrites a manifest that is there — steps learned the hard
  way live in it.

What `rust/src/tools.rs` offers and what the hooks and the commands call: `Manifest::{parse, load,
step, ordered, gate, environment_problems, to_text}`, `propose`, `write`, `hand_fixes`, `problems`,
`note`, `line`, `SCRIPTS`, `MANIFEST`.

**The evolution loop (M11) — one path, not three.** Built in `evolve.rs`, which reads the records and
measures, and `commands/evolve.rs`, its six commands (`evolve list`, `order`, `settle`, `replay`,
`revert`, `keep`). Before it the loop was three manual commands that shared nothing but a file:
`retro` looks at a finished task, `lesson promote` turns a text into a check by hand, `tool learn`
writes a fix into the tool when the stop gate asks. What the self-improving harnesses the project read
about agree on is a loop with a verification step before anything is adopted. harness keeps the loop
and borrows the rest: git for replay, the gate runner for measuring, the agent for phrasing.

- **Perceive** (`evolve::candidates()`): from the records, with no model —
  a hand fix (the same command failed and passed on one commit: `tools::hand_fixes` across tasks), a
  stall met twice (`stop.stall` in the journal with the same mark), a correction heard twice (inbox
  messages triaged `feedback` or `decision` with the same content words), a claim sent back
  (`claims.unsupported`). Each candidate names the evidence.
- **Propose**: a candidate becomes a *task for the agent*, because phrasing is the agent's work, not
  harness's. For everything but a hand fix: "write a check that fails on the tree of run A and passes
  on the tree of run B". For a hand fix: "write the fix as one tool step, with the command that does
  it and the check that says when it is done".
- **Verify** — by what the candidate is, because the two cannot be measured the same way:
  - *A hand fix is the same tree twice.* The command failed and passed on one commit; only the
    machine differed, and it is fixed now, so no tree replay can show anything. `evolve::settle`
    measures the step on this machine, each run recorded: the check passes now (the machine is in
    the good state, so a check that cannot say "done" of it is the wrong check); the fix exits 0;
    the check passes again; the fix exits 0 a second time, because `./.harness/tools/test` calls
    it every time until its check passes. What that proves is no harm, "done" and idempotence. What it cannot prove is that
    the step repairs the state of the failing run — that is proven the first time it runs on a
    machine that lacked the fix, and that run belongs beside the two ids.
  - *Everything else is a tree* (`evolve::replay(check, bad, good, quiet)`): the two evidence
    records name two commits; each is checked out into a scratch worktree of the repository
    (`git worktree`, given back afterwards, as a lease), the candidate check runs on both through
    `evidence::run_recorded`, and the result is a measurement: fail on `bad`, pass on `good`, and
    pass on the trees of the last runs of the last three finished tasks (no false alarm).
  Nothing is adopted on an opinion. A rule that is only text is not a check and is not kept here:
  it is a lesson, and the human decides when it is promoted, as before.
- **Keep or revert**: a verified check is written where it lives — `[[dod.item]]` in the contract, a
  step in the tool — as an owner decision asked once (H5), as row M11 says: `evolve keep` files the
  request under the existing scenario `owner-decision`, scope `evolve@<project id>`, saying what the
  check is and what it was measured on; three approvals in a row make it standing, like any scenario.
  What is kept is journaled `evolve.keep` with the measurement; one that fails its measurement is
  journaled `evolve.revert`, with the measurement, and is not proposed again for the same evidence.
- It stays small: reading records, two worktrees, a runner, a journal. What is external stays
  external — no model call, no simulator of harness's own.

**H7 — what a core request path depends on is the human's decision.** Not built yet. In the benchmark
case the agent added two supplier calls to the most critical path unasked, and in the other tool sat
through sixteen serial approvals of single patches: the rule has to be exact, not loud.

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
  approval covers: `harness auth request owner-decision "<file>: <the line>" --scope core-path --wait 15m` and
  the human's answer, or a note on the task that names the human's message. Neither, and the stop is
  refused — once per stretch, like claims.
- The diff is read with `git diff <base>…HEAD` plus the working tree, restricted to the core paths;
  a pattern that cannot be evaluated counts as a match (fail closed, as `auth::trips` does).

### ZCode's hook contract (verified against `zcode.cjs` on 2026-12-18)

ZCode speaks the Claude Code dialect with three differences, which `integrations` and `hooks` honour:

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
  without progress, ten against the same gaps) caps at three here and then says so in the third
  refusal. The integration level is "enforced, up to three refusals".
- **Where it is configured**: the `hooks` key of `~/.zcode/cli/config.json` (or the workspace's
  `.zcode/config.json`), shaped `{"enabled": true, "events": {"<Event>": [{"matcher"?, "hooks": […]}]}}`;
  configuration-file hooks are **off until `hooks.enabled` is true**. A hook is
  `{"type": "process", "command": "<harness>", "args": ["hook", "pre-tool", "--agent", "zcode"], "timeoutMs": …}`
  (`process` runs without a shell; `timeout` on a `command` hook is in seconds). Hooks always run inline.
- **A ZCode session is not marked `CLAUDECODE`.** Its environment carries `ZCODE_SESSION_ID`,
  `ZCODE_PROJECT_DIR`, `ZCODE_ENV`, and the Claude-compatible `CLAUDE_SESSION_ID`,
  `CLAUDE_CODE_SESSION_ID`, `CLAUDE_PROJECT_DIR`. `auth::agent_origin` recognises the `ZCODE_*`
  markers, or an agent's own shell is taken for the human's and the self-approval guard never fires.
