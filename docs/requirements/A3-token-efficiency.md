# A3 · Token efficiency

[简体中文](A3-token-efficiency.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#193](https://github.com/Danceiny/harness/issues/193) |
| Read against | `0491cb0`, 2026-12-24 |

**Work can be handed to a cheaper model, but nobody can say how much was.** The only number is a count of delegated
runs. It leaves out the main session, where most of the work may happen, and it knows no tokens and no cost.
The plan is to measure first, from what the agent tools already report, and to decide about automatic routing only
with those numbers.

## Requirement and scope

The strong model designs, reviews and debugs. A lighter one does most of the execution; the goal is 70% to 80%. The
split is known per task, with its cost and its rework.

Out of scope: choosing the provider behind a model alias (another tool does that), and trimming the brief
([#24](https://github.com/Danceiny/harness/issues/24)).

## Design

### How it works today

- `engineer.toml` maps eight roles to two tiers, `flagship` and `flash`, and each tier to an agent tool and a model.
  `harness route` prints the mapping.
- `harness delegate` starts the tier's own command line with a bounded work order and keeps the output as evidence.
  `harness drive` does the same in a loop until the task closes.
- `harness retro` counts these runs per tier. With five or more, and fewer than 60% on `flash`, it adds a suggestion. Its
  total time leaves out the passes of `harness drive`, because they are logged without a duration.
- `harness economics score` prints "Session tax: not metered (A3)".
- Two pieces of accounting exist for experiments only: a ledger with budgets per round, and a reader for one agent
  tool's structured output. Neither is connected to ordinary tasks.
- The session-end hook keeps the main session's transcript. Its token counts are read only for a Claude Code session
  bound to an experiment round (`HARNESS_ROUND`, [economics](../economics.md#metering-an-agent-session-into-a-round));
  a bound Codex session is read the same way, from its `PostModelRequest` hook, a subagent's calls with it.

### Target

1. **One usage record per run**: task, tier, tool, model, the four token kinds, cost, duration, source. A value the tool
   did not report is `unknown`, never 0.
2. **Delegated runs** read it from the tool's structured output. **Main sessions** read it from the kept transcript
   when the session ends. Usage is divided among tasks by the task in hand at that time; the rest is
   `unassigned`.
3. **The report** gives, per task and per tier, tokens, cost, time and known coverage. The share is flash output
   tokens over all known output tokens, main session included. The number of runs stays as a second line.
4. **A note, not a gate.** When mechanical work stays on the flagship tier, `harness retro` says so.
5. **Automatic routing is a second phase.** It starts from an offline comparison on recorded tasks, can be switched
   off, and never edits another tool's configuration.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Read what the tools report | Count tokens in harness | A second count would differ from the bill, and harness makes no model calls |
| Output tokens for the share | All tokens | Cached input dominates the total and says little about who did the work |
| Reuse the ledger's usage format | A new one | It already separates known, estimated and unknown cost |
| A note first | Require delegation or a waiver, as the brief says | Without a baseline the refusal would be wrong too often. The brief's rule is the option for later |

### Failure modes

- **Counted twice.** A delegated session also ends and keeps a transcript. Records are joined by the tool's session id.
- **The tool changes its output.** The run still counts, with `unknown` usage, and coverage drops visibly.
- **A good share with bad work.** Cheap runs that are redone look efficient. The report puts rework beside the share.
- **Reading a large transcript slows the end of a session.** The hook keeps the file, and the reading happens when
  the report is asked for.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Tiers, roles, delegate, drive | [route.rs](../../rust/src/route.rs) | `resolve`, `ROLE_BRIEFS`, `delegate`, `drive` |
| Defaults for roles and runners | [config.rs](../../rust/src/config.rs) | `tiers`, `runners` |
| Count of runs per tier | [retro.rs](../../rust/src/retro.rs) | `flash share`, `duration_s` |
| The admitted gap | [economics.rs](../../rust/src/economics.rs) | `not metered (A3)` |
| Ledger for experiment rounds | [ledger.rs](../../rust/src/economics/ledger.rs) | `Usage`, `COST_UNKNOWN`, `reconcile` |
| Reader of one tool's structured output | [rsi_compare.rs](../../rust/src/rsi_compare.rs) | `parse_stream`, `tokens_known` |
| Kept transcripts | [hooks.rs](../../rust/src/hooks.rs) | `session_end`, `keep_file` |
| The advice | [token-efficiency.md](../../rust/data/playbooks/token-efficiency.md) | `harness route <role>` |

### What is left

1. Log the duration of drive passes. Done when the total time in `harness retro` includes them.
2. The usage record for delegated runs and main sessions. Done when a task with both shows them apart, and a tool
   without a report shows `unknown`.
3. The report and the note. Done when real tasks have been reported with share, coverage and rework.
4. The offline comparison, then the decision on routing. This is the second phase of #193.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed unless marked) |
|---|---|---|
| Flash share | Flash output tokens over all known output tokens, per task | 70% to 80% (from #193) |
| Coverage | Runs with known usage, over all runs and sessions | 90%, or the share is not quoted |
| Rework | Delegated runs redone or reverted, over all delegated runs | Not higher than on flagship |
| Cost per closed task | Known cost over tasks closed with evidence | Reported before any target |

### Cases

| Case | Expected |
|---|---|
| One main session on flagship, one delegated flash run, both report | Two rows, and a share that uses both |
| The delegated tool prints plain text | `unknown` for that run; coverage 50% |
| A delegated session also leaves a transcript | One record, not two |
| Ten delegated flash runs beside a long flagship session | A low share, where today's count says 100% |
| Negative: one hard design task, all on flagship | No note |

### What was run

On 2026-12-24 at `0491cb0`, on Linux: 76 unit tests (`route::`, `retro`, `economics`) passed.

The built binary was run in a scratch repository with a stand-in for the agent tool. Four orders went to roles on `flash`
and two to a role on `flagship`. `harness retro` said "flash share 67%". The stand-in printed a token count. It stayed in the
raw output, and no report used it.

### What this cannot show

The 67% is a count from a stand-in, not a result. No real split has been measured, so it is not known how far today's work is
from the goal, or whether a higher share would lower the cost of a finished task.

## Open questions

- Where a tool reports no cost, should a price list fill it in? Proposed: yes, marked as an estimate and kept
  out of the known total.
