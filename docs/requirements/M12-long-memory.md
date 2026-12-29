# M12 · Long memory

[简体中文](M12-long-memory.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | not scheduled |
| Tracked by | [#260](https://github.com/Danceiny/harness/issues/260) |
| Read against | `0491cb0`, 2026-12-24; the brief's own recall again at `d77bcd5`, 2026-12-28 |

**What is written down survives, the start of a session shows it without being asked, and since 2026-12-28 what it
shows is chosen by the task in hand. The semantic half still does not reach the brief.** Facts live in files and up
to four of them are shown each time; a memory whose words the task names now comes first, so a pointer is no longer
buried under four feedback notes. The recall through OpenViking that the documentation promises for the brief is
still a function nothing calls: it works only when an agent runs a search. The plan is to connect it, or to stop
promising it.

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
- The brief at session start shows at most four memories, 480 characters in all, each cut to 150. A memory whose
  words the task in hand names — its title and its goal — comes first, by how many of those words it carries; the
  rest keep the old order, by type, feedback first, then by project and date. A word of three letters or fewer, and
  a word almost every task uses (`make`, `work`, `should`, …), count for nothing. With no task in hand the order is
  exactly what it was.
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
| Match the task's words, then fall back to type and date | Rank them with a model | The brief runs in a hook: this costs one pass over the memory files and no network. The cheap step named here on 2026-12-24 was taken on 2026-12-28 |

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
| Choosing by the task in hand | [memory.rs](../../rust/src/memory.rs) | `words_worth_matching`, `about_score`, `SAYS_NOTHING` |
| Lessons | [memory.rs](../../rust/src/memory.rs) | `learn`, `promote`, `for_brief_lessons` |
| Refusing a team rule as a memory | [memory.rs](../../rust/src/commands/memory.rs) | `cmd_memory_add`, `rule_intake::candidate` |
| Evidence that a rule is in Git | [project_rules.rs](../../rust/src/project_rules.rs) | `verify` |
| Where the brief places them, and what it says the task is about | [brief.rs](../../rust/src/brief.rs) | `for_brief`, `for_brief_lessons`, `about` |
| OpenViking bridge, with the unused recall | [openviking.rs](../../rust/src/bridge/openviking.rs) | `find`, `remember`, `capture_task`, `recall_for_brief` |
| Reserved Mem0 backend | [mem0.rs](../../rust/src/mem0.rs) | `requested` |

### What is left

1. Call the recall from the session brief. Done when a stand-in server receives one search per session start and its
   hit appears in the brief.
2. Make the live probe a round trip. Done when it fails against a server that is healthy but stores nothing.
3. Measure whether the shown memories are the needed ones. Word matching is in; whether it finds the needed memory
   often enough, and what it crowds out, is still unmeasured. Done when the first two measures below have a number.

Whether a fact is worth keeping is the agent's choice either way, so none of the three takes this row to built.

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
| Five feedback notes and one pointer that names the task | The pointer is shown |
| Negative: "Team rule: always update export examples." as a memory | Refused, with the reason |

### What was run

On 2026-12-24 at `0491cb0`, on Linux: 60 unit tests (`memory`, `openviking`, `project_rules`, `rule_intake`, `mem0`), the
`project_rules` integration test and the `memory` area of the golden corpus passed.

The built binary was also run in a scratch home against a stand-in server. Adding a fact sent it over. Search asked the
server and printed its hit. Starting a session, and `harness brief`, sent no request, and the hit was not in the
brief. With the server stopped, the brief still showed the files.

On 2026-12-28 at `d77bcd5`, on Linux, 4 cores. The case above was first written as a failing test against the
session brief itself, in both brief modes: with five feedback notes in front of it, the pointer that names the task
was absent from the brief. It passes now. Taking the task back out of either of the brief's two calls — the default
mode and the trimmed one — makes it fail again, so the test holds the wiring and not only the ranking.
`make verify` was green before the change, at 1971 of 1971 unit tests across 113 parts.

### What this cannot show

No real OpenViking server was used, so the quality of its recall is unknown. How often a needed memory is missing
from the brief has never been measured, before or after the change of 2026-12-28: the tests show that a memory the
task names is shown, not that the memory an engineer needed was. What word matching crowds out is likewise
unmeasured, and the list of words that count for nothing is a judgement, not a measurement. Matching is on
containment, as `search` counts it, so a long word contains a shorter one: `page` matches `pagination`. A private
memory an agent tool keeps for itself is invisible to harness. A memory still has to be written down by the agent,
and still reaches another machine only when an engineer passes it on (`harness memory share`): there is no
background sync for it, the same decision [A6](A6-workspace-sync.md) records for task records.

## Open questions

- Should a memory say when it stops being true? Proposed: not until stale memories are seen to cause a mistake.
