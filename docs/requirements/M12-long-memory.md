# M12 · Long memory

[简体中文](M12-long-memory.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | not scheduled |
| Tracked by | [#260](https://github.com/Danceiny/harness/issues/260) |
| Read against | `0491cb0`, 2026-12-24 |

**What is written down survives, and the start of a session shows it without being asked. The semantic half does not
reach the brief.** Facts live in files and up to four of them are shown each time. The recall through OpenViking
that the documentation promises for the brief exists as a function nothing calls. It works only when an agent runs
a search. The plan is to connect it, or to stop promising it.

## Requirement and scope

A preference, a correction, a project fact or a pointer learned in one session is there in the next one, on another
model or agent tool as well. The next session sees the ones that matter for the task in hand.

Out of scope: rules that every contributor must follow. Those go into the repository
([ORG-X0](../design-brief.md#org-x0-put-project-rules-first-at-intake)). What can be run goes into a tool
([M14](M14-learned-toolchain.md)).

## Design

### How it works today

- `harness memory add` writes one private Markdown file per fact in the engineer's home. It has a type (`user`,
  `feedback`, `project`, `reference`) and a scope, one project or everywhere.
- The brief at session start shows at most four memories, 480 characters in all, each cut to 150. The order is by type,
  feedback first, then by project and date. The task in hand plays no part, so with four feedback
  notes a pointer is never shown.
- `harness memory search` counts how often the query's words occur. With OpenViking configured it adds that server's
  hits. A new fact is also sent there, and closing a task leaves a case record.
- A rule that belongs to the team is refused as a memory until the repository holds it. This part is a gate.
- Lessons are kept apart. One that comes back is marked for promotion to a check.
- Mem0 is a reserved name. Choosing it gives an error.

### Target

1. The session brief asks OpenViking with the task's title and goal, and adds up to `recall_limit` hits after the
   local lines. The function, its settings and its silence on failure already exist.
2. A hit already shown as a local file is not repeated.
3. The request gets 500 ms (proposed). Late or failed means no line, and the brief is as it is today.
4. The live probe writes a fact, searches for it and finds it. Today it asks only whether the server is healthy.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Files stay the source of truth | Store only in OpenViking | They travel with the engineer and need no server |
| Connect the existing recall | Delete it and correct the documents | It is written and tested. If the measure below shows no gain, deleting is right |
| Rank local memories by type and date for now | Rank them with a model | The brief runs in a hook. Matching the task's words is the next cheap step if recall is poor |

### Failure modes

- **The server is slow or down.** Checked today for writing: the fact stays in its file and the answer says it was not
  sent. The brief must behave the same way.
- **An old memory is wrong.** Nothing expires. The date is in the file, and the brief does not show it.
- **Nobody writes it down.** harness cannot see what was not recorded. Whether a fact is worth keeping is the
  agent's choice.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Facts, search, the brief's lines | [memory.rs](../../rust/src/memory.rs) | `remember`, `search`, `for_brief`, `BRIEF_ORDER` |
| Lessons | [memory.rs](../../rust/src/memory.rs) | `learn`, `promote`, `for_brief_lessons` |
| Refusing a team rule as a memory | [memory.rs](../../rust/src/commands/memory.rs) | `cmd_memory_add`, `rule_intake::candidate` |
| Evidence that a rule is in Git | [project_rules.rs](../../rust/src/project_rules.rs) | `verify` |
| Where the brief places them | [brief.rs](../../rust/src/brief.rs) | `for_brief`, `for_brief_lessons` |
| OpenViking bridge, with the unused recall | [openviking.rs](../../rust/src/bridge/openviking.rs) | `find`, `remember`, `capture_task`, `recall_for_brief` |
| Reserved Mem0 backend | [mem0.rs](../../rust/src/mem0.rs) | `requested` |

### What is left

1. Call the recall from the session brief. Done when a stand-in server receives one search per session start and its
   hit appears in the brief.
2. Make the live probe a round trip. Done when it fails against a server that is healthy but stores nothing.
3. Measure whether the shown memories are the needed ones, then decide on ranking.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Needed memory shown | Tasks where the labelled memory is in the brief, over tasks that have one | 80% or more |
| Shown and useless | Shown lines a reviewer calls irrelevant to the task, over all shown | 50% or less |
| Time added to session start | p95 with the recall, minus p95 without | 500 ms or less |

### Cases

| Case | Expected |
|---|---|
| OpenViking is up and holds a fact about the task | One extra line in the brief |
| The server hangs | The brief appears after the limit, with the local lines |
| `recall_in_brief = false` | No request leaves the machine |
| Five feedback notes and one pointer that names the task | The pointer is shown (today it is not) |
| Negative: "Team rule: always update export examples." as a memory | Refused, with the reason |

### What was run

On 2026-12-24 at `0491cb0`, on Linux: 60 unit tests (`memory`, `openviking`, `project_rules`, `rule_intake`, `mem0`), the
`project_rules` integration test and the `memory` area of the golden corpus passed.

The built binary was also run in a scratch home against a stand-in server. Adding a fact sent it over. Search asked the
server and printed its hit. Starting a session, and `harness brief`, sent no request, and the hit was not in the
brief. With the server stopped, the brief still showed the files.

### What this cannot show

No real OpenViking server was used, so the quality of its recall is unknown. How often a needed memory is missing
from the brief has never been measured. A private memory an agent tool keeps for itself is invisible to harness.

## Open questions

- Should a memory say when it stops being true? Proposed: not until stale memories are seen to cause a mistake.
