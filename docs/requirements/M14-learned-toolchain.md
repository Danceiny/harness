# M14 · Build, test and deploy, learned once

[简体中文](M14-learned-toolchain.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#262](https://github.com/Danceiny/harness/issues/262) |
| Read against | `0491cb0`, 2026-12-24 |

**The same toolchain failure seen in two recorded runs becomes a `[[toolchain]]` declaration without
anybody fixing the machine first, and the stop gate accepts only an answer that names the two runs.**
A command that is not found or a version the toolchain calls too old is read from the output of the
recorded runs with fixed patterns. Two sightings propose a candidate in `harness evolve list`, kept
as a declaration and never installed. A hand fix is still learned from the failed-then-passed pair;
touching the manifest alone no longer opens the gate.

## Requirement and scope

How a repository is built, tested and deployed is found out once and kept as something that runs. The next session, a
colleague or CI uses it with nothing but a shell.

Out of scope: running the build. harness generates scripts and calls the repository's own tools. It is not a build
system, and it installs nothing by itself.

## Design

### How it works today

- `harness bootstrap --write` reads files such as `go.mod`, `Cargo.toml`, `package.json` and the Makefile. It writes
  `.harness/tools.toml` with the toolchains, their versions and one step, `test`. It proposes no `setup`,
  `build` or `deploy` step. Those are added by hand.
- From that manifest it generates a plain `sh` script per step, a `check` script for the toolchains, a skill per step and a
  README. `harness tool check` names a generated file that was edited.
- When a recorded command fails and later passes on the same commit, the machine changed, not the code. The stop gate
  refuses to end the turn until that fix is answered.
- Answers that count: `harness tool learn` writes a step that names both runs, `harness tool note` says it was the
  code after all, or `harness tool change` records a change to the tool that names both runs. Touching a file of the
  tool without naming the runs is not an answer.
- A failed run's output is read for a missing toolchain: the shell's own `command not found` (exit 127) or the
  toolchain's own message that its version is too low (go, rustc, node, pip, and a generic "requires X N or newer").
  A test that reports a missing file does not match.
- The same finding in two recorded runs becomes a candidate in `harness evolve list` and the research queue, naming
  the toolchain, the constraint the output gives, and both run ids. Keeping it (`harness evolve keep`, with the
  human's yes) writes a `[[toolchain]]` entry with `learned_from`; `harness evolve revert` puts it down and the same
  evidence is not proposed again. Once declared, the brief and `harness doctor` say what this machine lacks.
- Only runs recorded with `harness prove` or `harness verify` are seen.

### Target

1. **Read the failing run.** A small fixed list of patterns covers a command that is not found (exit 127) and a version the
   toolchain itself calls too old. The same finding in two recorded runs becomes a candidate in `harness evolve list`,
   with the toolchain's name, the version if the output gives one, and both run ids. **Built.**
2. **Propose a declaration, not an installation.** The candidate is a `[[toolchain]]` entry. From then on the brief and
   `harness doctor` say what this machine lacks before the next session runs into it. **Built.**
3. **Close the third answer.** A write to the tool counts only when it names one of the two runs. **Built.**

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Fixed patterns for a few clear failures | Let a model read the log | The result becomes a file every session trusts. It has to be the same each time |
| Declare the need | Install the missing tool | How to install is the machine's business, and it can be hard to undo |
| Two sightings before a proposal | Propose at once | One "not found" is often a typo |
| Reuse the candidates of [M11](M11-recursive-self-improvement.md) | A new list | Measurement, approval and revert are already there |
| A tool change is recorded with the two runs | Any write to the tool's files counts | A time stamp moving says nothing about what changed or why |

### Failure modes

- **The command was meant to fail**, such as a test that a missing program is reported well. A person reverts the
  candidate, and the same evidence does not bring it back.
- **The log says "not found" about a file.** The pattern matches the shell's own message for the command that was run,
  or harness's own "cannot start" line naming the program.
- **The learned step is wrong.** Its check runs first and skips it when the machine is ready. `harness evolve settle`
  runs check and fix twice before anything is kept.
- **The manifest was only touched.** `harness tool change` records the files it answers for; a file whose write time
  did not move after the failing run is not an answer.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Manifest, detection, brief line | [tools.rs](../../rust/src/tools.rs) | `Manifest`, `toolchains_in`, `propose`, `environment_problems`, `line` |
| Hand fixes and their answers | [tools.rs](../../rust/src/tools.rs) | `hand_fixes`, `learn`, `note`, `change`, `tool_change_answers`, `problems` |
| Toolchain failures read from runs | [tools.rs](../../rust/src/tools.rs) | `Finding`, `finding_in`, `toolchain_failures`, `ToolchainCandidate`, `toolchain_candidates`, `declare` |
| Scripts, skills, README | [toolgen.rs](../../rust/src/toolgen.rs) | `step_script`, `check_script`, `skill_text`, `drift` |
| Finding the test command | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`, `make_targets` |
| The refusal | [hooks.rs](../../rust/src/hooks.rs) | `crate::tools::problems` |
| Hand fixes and toolchains as signals | [mod.rs](../../rust/src/evolve/mod.rs) | `Kind`, `Candidate`, `candidates`, `keep`, `revert` |
| The tool commands | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_tool_declare`, `cmd_tool_change` |
| Keep and revert of a toolchain candidate | [evolve.rs](../../rust/src/commands/evolve.rs) | `cmd_evolve_keep`, `cmd_evolve_revert` |

### What is left

1. The failure patterns cover the messages listed in `finding_in`; how many real failures they catch is not measured yet.
2. A toolchain failure that no recorded run carries stays invisible, as before.
3. This repository declares its toolchains in `.harness/tools.toml` and CI runs the generated `check` script; whether
   the gate runs the generated `test` script instead of `make verify` is still open.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Learned the second time | Toolchain failures seen twice that have an entry or a revert, over all seen twice | 90% or more |
| Wrong proposals | Candidates reverted as not a toolchain problem, over all proposed | 20% or less |
| Paid again | Sessions that hit a failure already in the manifest, over sessions in that repository | Falling month over month |

### Cases

| Case | Expected |
|---|---|
| `protoc: not found` in two recorded runs, nobody fixed it | One candidate naming `protoc` and both runs; keeping it declares a `[[toolchain]]`, never installs |
| A version too low in two recorded runs (`go: go.mod requires go >= 1.27 (running go 1.20.14)`) | One candidate with `need = ">=1.27"` and the version in use |
| A reverted toolchain candidate | Not proposed again for the same evidence |
| The same command fails, a tool is installed, it passes on the same commit | The turn cannot end until learned, changed or noted |
| After that, only the manifest's time stamp changes | Still refused |
| `harness tool change --failed … --passed …` naming a file written after the failing run | Accepted; the gate is answered |
| A generated script is edited by hand | `harness tool check` names it and exits 2 |
| Negative: a test fails, the code is changed and committed, the test passes | Not a hand fix, no question |
| Negative: a test's output says `fixture.json: not found` | Not a toolchain failure |

### What was run

On 2026-12-24 at `0491cb0`, on Linux, 35 unit tests (`tools::`, `toolgen`, `bootstrap`) passed.

On 2026-12-28 on macOS (arm64), with the Rust toolchain 1.96.0: the `tools::tests`, `evolve::tests` and
`commands::evolve::tests` unit suites passed, including the new cases above; the generated `.harness/tools/check`
script ran green against this repository (rustc 1.96.0, node 26.9.0, python 3.12.14) and `harness tool check`
reported no drift.

### What this cannot show

The fixed patterns have only been exercised against the outputs the tests write and the real messages of the tools
here. How many real failures they catch elsewhere is unknown. A failure outside a recorded run stays invisible.
The generated scripts have not yet been used by a second person.

## Open questions

- Should `harness bootstrap` also propose `setup` from a lockfile, such as `npm ci`? Proposed: yes, as a commented
  suggestion, since running it changes the machine.
