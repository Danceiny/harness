# A3 · Token efficiency

[简体中文](A3-token-efficiency.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.3 |
| Tracked by | [#193](https://github.com/Danceiny/harness/issues/193) |
| Read against | `8a81b3e` with the first half of #193, 2026-12-25 |

**Who did the work can now be read: tokens, cost and time by task and tier, main sessions included.** What a tool does
not report is unknown, and with less than 90% known no share is given. No real work of several tasks has been reported
yet, so how far today is from the goal is still open. Automatic routing waits for those numbers.

## Requirement and scope

The strong model designs, reviews and debugs. A lighter one does most of the execution; the goal is 70% to 80%. The
split is known per task, with its cost and its rework.

Out of scope: choosing the provider behind a model alias (another tool does that), and trimming the brief
([#24](https://github.com/Danceiny/harness/issues/24)).

## Design

### How it works today

- `engineer.toml` maps eight roles to two tiers, `flagship` and `flash`, and each tier to an agent tool and a model.
  `harness route` prints the mapping. `harness delegate` starts a tier's own command line with a bounded work order;
  `harness drive` does so in a loop until the task closes.
- **`harness economics usage`** reports the last 30 days by task and tier: the four kinds of tokens, cost, time, and
  how many delegated runs were redone. Nothing is computed until somebody asks; the hooks only keep what is needed.
- **A delegated run** is read from the tool's structured output when it prints one, with its cost; otherwise from the
  transcript of the session it opened, which carries the run's name (`HARNESS_RUN`). It is one source, not two.
- **A main session** is read from its transcript (Claude Code, its subagents' files included) or from the figures
  its `PostModelRequest` hook reported (Codex). Each call goes to the task the session had in hand at that moment,
  and to the tier whose model name it carries; a model no tier names is `other`.
- **The share** is flash output over all known output. It is given only when tokens are known for 90% of the runs and
  sessions.
- **Redone** is a delegated run that failed, whose change was discarded, or whose same order was given again.
- **Cost** is what the tool said. `--pricing <file>` adds an estimate, on its own, where it said nothing.
- `harness retro` has the share in one line. It names a task whose edits and commands stayed on the flagship: 20,000
  output tokens of it or more, at least half of what the flagship wrote, nothing delegated, and a layer no higher than
  `module`. It is a note; nothing is held.

### Target

What is left is the second phase: **automatic routing**, by kind of task and by quota. It starts from an offline
comparison on recorded tasks, can be switched off with one setting, and never edits another tool's configuration.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Read what the tools report | Count tokens in harness | A second count would differ from the bill, and harness makes no model calls |
| Output tokens for the share | All tokens | Cached input dominates the total and says little about who did the work |
| Reuse the ledger's usage format | A new one | It already separates known, estimated and unknown cost |
| A note first | Require delegation or a waiver, as the brief says | Without a baseline the refusal would be wrong too often. The brief's rule is the option for later |

### Failure modes

- **Counted twice.** A delegated session leaves a transcript too, and a resumed one repeats its history. Runs are joined
  by name or session id, and a call counts once by its own id.
- **A provider switched behind the alias.** The transcript names the model that answered. If no tier's name for a model
  is in it, the work is `other`, not flash.
- **An edit that needed thought.** The note looks at which tools were called, not at how hard it was to decide.
- **The tool changes its output.** The run still counts, with `unknown` usage, and coverage drops visibly.
- **A good share with bad work.** Cheap runs that are redone look efficient. The report puts rework beside the share.
- **Reading a large transcript slows the end of a session.** The hook keeps the files, and the reading happens when
  the report is asked for.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Tiers, roles, delegate, drive | [route.rs](../../rust/src/route.rs) | `resolve`, `ROLE_BRIEFS`, `delegate`, `drive` |
| Defaults for roles and runners | [config.rs](../../rust/src/config.rs) | `tiers`, `runners` |
| Tokens, cost and time by task and tier | [usage.rs](../../rust/src/usage.rs) | `report`, `in_hand`, `notes` |
| Calls read from a transcript or a hook | [meter.rs](../../rust/src/economics/meter.rs) | `read_claude_lines`, `read_codex_post_model` |
| Count of runs per tier, and the note | [retro.rs](../../rust/src/retro.rs) | `flash share`, `share_line` |
| Ledger for experiment rounds | [ledger.rs](../../rust/src/economics/ledger.rs) | `Usage`, `COST_UNKNOWN`, `reconcile` |
| Reader of one tool's structured output | [rsi_compare.rs](../../rust/src/rsi_compare.rs) | `parse_stream`, `tokens_known` |
| Kept transcripts | [hooks.rs](../../rust/src/hooks.rs) | `session_end`, `keep_usage` |
| The advice | [token-efficiency.md](../../rust/data/playbooks/token-efficiency.md) | `harness route <role>` |

### What is left

1. Real numbers: the share, coverage and rework of a batch of real tasks. Done when they are on this page with the
   window they cover.
2. The offline comparison, then the decision on routing. This is the second phase of #193.
3. Usage of the other agent tools. They stay unknown until they report it to a hook or a file.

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

On 2026-12-25 on Linux, through the real binary in scratch homes ([usage.rs](../../rust/tests/usage.rs)): a main session
with a subagent and a delegated run on one task, before and after the tools' own files were gone; a delegated tool that
prints plain text; one that prints a structured answer and fails; a Codex session by its hook; edits that stayed on the
flagship, and a hard task that did. The agent tool was a stand-in, and the transcripts were written for the test.

One real Claude Code transcript, with its subagents' files, was read as well. The output tokens equalled a count made
apart from harness.

### What this cannot show

No batch of real tasks has been reported. It is not known how far today's work is from the goal, or whether a higher
share would lower the cost of a finished task. No live Codex session was read.

## Open questions

- Should the price list have a place in the settings? Proposed: no, until an estimate has been compared with a bill.
