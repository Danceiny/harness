# M14 · Build, test and deploy, learned once

[简体中文](M14-learned-toolchain.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#262](https://github.com/Danceiny/harness/issues/262) |
| Read against | `0491cb0`, 2026-12-24 |

**A fix made by hand has to be answered before the turn can end, and harness writes the tool from it. It learns only
after somebody has fixed the machine.** A failure that nobody fixes teaches nothing, and any write to the tool's
files counts as an answer. The plan is to recognize a missing or outdated toolchain in the failing run itself, and to
accept only a step or a note that names the two runs.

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
- Three answers count: `harness tool learn` writes a step that names both runs, `harness tool note` says it was the
  code after all, or any file of the tool was written since the failing run. The third needs no content.
- Only runs recorded with `harness prove` or `harness verify` are seen.

### Target

1. **Read the failing run.** A small fixed list of patterns covers a command that is not found (exit 127) and a version the
   toolchain itself calls too old. The same finding in two recorded runs becomes a candidate in `harness evolve list`,
   with the toolchain's name, the version if the output gives one, and both run ids.
2. **Propose a declaration, not an installation.** The candidate is a `[[toolchain]]` entry. From then on the brief and
   `harness doctor` say what this machine lacks before the next session runs into it.
3. **Close the third answer.** A write to the tool counts only when the manifest names one of the two runs, or the
   difference is in a step the failing command uses.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Fixed patterns for a few clear failures | Let a model read the log | The result becomes a file every session trusts. It has to be the same each time |
| Declare the need | Install the missing tool | How to install is the machine's business, and it can be hard to undo |
| Two sightings before a proposal | Propose at once | One "not found" is often a typo |
| Reuse the candidates of [M11](M11-recursive-self-improvement.md) | A new list | Measurement, approval and revert are already there |

### Failure modes

- **The command was meant to fail**, such as a test that a missing program is reported well. A person reverts the
  candidate, and the same evidence does not bring it back.
- **The log says "not found" about a file.** The pattern must match the shell's own message for the command that was run.
- **The learned step is wrong.** Its check runs first and skips it when the machine is ready. `harness evolve settle`
  runs check and fix twice before anything is kept.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Manifest, detection, brief line | [tools.rs](../../rust/src/tools.rs) | `Manifest`, `toolchains_in`, `propose`, `environment_problems` |
| Hand fixes and their answers | [tools.rs](../../rust/src/tools.rs) | `hand_fixes`, `learn`, `note`, `tool_changed_since`, `problems` |
| Scripts, skills, README | [toolgen.rs](../../rust/src/toolgen.rs) | `step_script`, `check_script`, `skill_text`, `drift` |
| Finding the test command | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`, `make_targets` |
| The refusal | [hooks.rs](../../rust/src/hooks.rs) | `crate::tools::problems` |
| Hand fixes as signals | [mod.rs](../../rust/src/evolve/mod.rs) | `HandFix`, `settle` |

### What is left

1. The failure patterns and the new candidate. Done when the cases below pass.
2. Tighten the third answer. Done when touching the manifest no longer opens the gate.
3. Use it here. This repository has no `.harness/tools.toml` of its own. Done when CI runs one generated script.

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
| `protoc: not found` in two recorded runs, nobody fixed it | One candidate naming `protoc` and both runs |
| The same command fails, a tool is installed, it passes on the same commit | The turn cannot end until learned or noted (works today) |
| After that, only the manifest's time stamp changes | Still refused (today it is accepted) |
| A generated script is edited by hand | `harness tool check` names it and exits 2 (works today) |
| Negative: a test fails, the code is changed and committed, the test passes | Not a hand fix, no question |

### What was run

On 2026-12-24 at `0491cb0`, on Linux, 35 unit tests (`tools::`, `toolgen`, `bootstrap`) passed.

The built binary was run in a scratch repository with a Makefile and a `go.mod`. `harness bootstrap --write` wrote two
toolchains and a `test` step. A run failed, a missing file was put in place, and the run passed on the same commit: the
stop was refused with both run ids. After `touch .harness/tools.toml` the same stop was no longer refused for that
reason.

### What this cannot show

The scripts have not been used by a second person or in CI here. How many real failures the fixed patterns would catch is
unknown. A failure outside a recorded run stays invisible.

## Open questions

- Should `harness bootstrap` also propose `setup` from a lockfile, such as `npm ci`? Proposed: yes, as a commented
  suggestion, since running it changes the machine.
