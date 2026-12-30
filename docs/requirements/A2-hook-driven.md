# A2 · Driven by hooks, not by a person pushing

[简体中文](A2-hook-driven.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.1, hardened in 0.3 |
| Tracked by | [#196](https://github.com/Danceiny/harness/issues/196), [#199](https://github.com/Danceiny/harness/issues/199) |
| Read against | `0491cb0`, 2026-12-24 |

**An agent that tries to stop with open work is told to go on, and by what.** This is enforced on Claude Code and Codex.
ZCode is wired from its published contract and has not been run end to end here. Tools without hooks
need `harness drive`, which starts them again from outside. The push has a limit on purpose: an agent that makes no
progress ends as stalled, in front of the human.

## Requirement and scope

Work goes on until it is done, blocked on a person, or put down by the human's word. Nobody has to type "continue".
In the [benchmark case](../case-hotel-benefits.md) (row 1) no agent was running for 76% of the wall clock, and the
human sent 23 bare nudges and 49 status questions.

Out of scope: how many tasks run side by side (A8), and noticing work on the wrong branch (M3).

## Design

### How it works today

- `stop` refuses while the task has open items, a human message is untriaged, a claim has no run behind it, a block
  has asked nobody, or the final message has the wrong shape (X1). The refusal names the next step.
- With nothing in hand, `advance_queue` can refuse one stop to name the next eligible task. A prompt
  must ask directly to continue the queue in this turn. Ordinary questions and single-task requests end
  without a queue interruption. Hosts sending neither a prompt nor an answer retain the one-time offer.
- A stop passes when the task is done, is blocked with the need sent to somebody, or the human said stop.
- The way out of a loop: 3 refusals with no progress, 10 against the same items, or 12 in one turn. The next stop then
  passes, the task becomes stalled and the human is notified. ZCode is refused at most 3 times in a turn.
- A session that waits for a background agent, or for a check harness runs, may stop once: that work wakes it.
- `harness drive` starts a tool's headless command, evaluates the Definition of Done and starts it again: 6 passes or
  2 hours by default. A task still open at the end is stalled and the human is told.

Levels, from [Integrations](../integrations.md):

| Level | Tools | What holds the agent |
|---|---|---|
| `enforced` | Claude Code, Codex | The stop gate, exercised in a real client |
| `documented` | ZCode | The same gate, tested with recorded event shapes, not in a live session |
| `experimental` | Gemini CLI, OpenCode, GitHub Copilot and others | Published contracts or a borrowed adapter; nobody has verified it |
| `contract` | Qoder, MiniMax Code, dsh | Text only; pair with `harness drive` |

### Target

What must stay true:

1. Nothing slow runs at a stop. Command items pass only from a run recorded on the same tree.
2. A gate that cannot read its records says so and holds. It still ends in front of the human, never in a loop.
3. A level goes up only after a recorded live run, with the tool's version.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Use the tool's own stop hook | A daemon that watches and restarts agents | The tool already knows when a turn ends. A daemon is a body harness should not grow |
| Limits, then stalled | Refuse for ever | An agent that cannot close its task has to reach the human |
| `harness drive` for the rest | A driver per tool | One command line per tool is configuration. Harness never becomes the agent |

### Failure modes

- **No session, no hook.** If the tool is closed or out of quota, nothing starts it again. The board shows open work,
  but a person or a scheduler has to begin.
- **`disableAllHooks` in the tool's settings.** Nothing is enforced; `harness doctor` warns when it can read the key.
- **Drive replaces the stop gate, not the authorization gate.** A tool without hooks can still run an irreversible
  command inside a pass.
- **Motion without direction.** A small edit before each stop counts as progress. The limit of 10 on the same items
  ends that.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Stop gate, its limits and the stall | [hooks.rs](../../rust/src/hooks.rs) | `stop`, `refuse_stop`, `progress_of`, `stall` |
| Next task, background work | [hooks.rs](../../rust/src/hooks.rs) | `next_in_queue`, `background_waits` |
| Settings | [config.rs](../../rust/src/config.rs) | `StopConfig`, `max_blocks_without_progress`, `max_blocks_same_gaps`, `max_blocks_per_turn` |
| Outer loop | [route.rs](../../rust/src/route.rs) | `drive`, `continue_prompt`, `runner_argv` |
| Command | [commands/route.rs](../../rust/src/commands/route.rs) | `cmd_drive` |
| Tools and their levels | [integrations.rs](../../rust/src/integrations.rs) | `enforced`, `documented`, `experimental` |

### What is left

1. A live run of ZCode, and one driven task each for Qoder and MiniMax Code. Done as
   [#196](https://github.com/Danceiny/harness/issues/196) says, with what did not fire written down.
2. The number that matters, human nudges on a real task. Done when
   [#199](https://github.com/Danceiny/harness/issues/199) reports human minutes and interventions.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Nudges | Short messages tied to a task that carry no decision, such as "continue", as `harness economics score` counts them | 0 on the benchmark; 23 in the original |
| Idle with open work | Time with an active task and no running agent, waiting for people excluded, over wall time | 10% or less |
| Wrong refusals | Refused stops a reviewer calls right to stop, over refusals reviewed | 5% or less |
| Endless loops | Turns above the ceiling of 12 refusals | 0 |

### Cases

| Case | Expected |
|---|---|
| Stop with one open item | Refused, item named |
| Three refusals, nothing changed, a fourth stop | Passes; task stalled, human notified |
| Task blocked and the need sent to somebody | Passes |
| The human wrote "stop", triaged as such | Passes; task paused |
| A headless tool that exits 0 and never closes the task, 2 passes allowed | Stopped after 2, stalled, exit code 2 |
| A repository that never ran `harness init` | Silent |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 103 tests selected by `hooks::` and the 38 selected by `route::` passed, and
so did `golden_hooks_v1`. They include `three_refusals_then_the_turn_ends` for ZCode and
`an_agent_that_never_finishes_ends_stalled_and_the_human_is_told` for drive. With the real binary in a scratch home,
the second and fifth cases gave the expected states and exit codes. No notification channel was set up, and the
headless tool was a stand-in script.

A real Claude Code client was run earlier against a scripted model endpoint, as [Integrations](../integrations.md)
records. That was the harness that ran on Python. It has not been repeated with the binary.

### What this cannot show

No model drove itself to a finished task in these runs. The benchmark numbers come from work done without harness; the
comparison run does not exist yet.

## Open questions

- Should an idle engineer with open work be started by a scheduler? Proposed: leave it to the operating system or the
  agent tool, and document a recipe for `harness drive`.
