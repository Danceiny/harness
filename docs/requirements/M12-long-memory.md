# M12 · Long memory

[简体中文](M12-long-memory.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | not scheduled |
| Tracked by | [#260](https://github.com/Danceiny/harness/issues/260) |
| Read against | `0491cb0`, 2026-12-24; the brief's own recall again at `d77bcd5`, 2026-12-28; the OpenViking recall and the live probe re-checked for #260, 2026-12-30 |

**What is written down survives, the start of a session shows it without being asked, and since 2026-12-28 what it
shows is chosen by the task in hand. Since 2026-12-30 the brief also asks OpenViking once, within 500 ms, and
shows its hits after the local lines — and the live check writes a marked fact and finds it again instead of only
asking whether the server is healthy.** Facts live in files and up to four of them are shown each time; a memory
whose words the task names comes first, and a server hit the local line already shows is not repeated. The semantic
recall is connected but has been exercised only against a stand-in server and a synthetic labelled sample: no real
OpenViking server was available, so whether its recall is better than word matching, and what the hits crowd out,
is still unmeasured.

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
- When OpenViking is configured, the session brief (default and trimmed modes alike) asks it once with the task's
  title, goal and project id, waits at most 500 ms, and adds up to `recall_limit` hits as one `Recall:` line after
  the local `Remember:` line. A hit whose text the local line already carries is left out; a failure, timeout or
  `recall_in_brief = false` leaves the brief as it was and sends nothing. A desktop preview does not ask.
- `harness doctor` (and `harness integrate openviking`) checks the server with a round trip: it commits one session
  with a unique `harness-probe-…` marker, searches for it, and passes only when the marker comes back. A server
  that answers `/health` but keeps nothing fails the check.
- A rule that belongs to the team is refused as a memory until the repository holds it. This part is a gate.
- Lessons are kept apart. One that comes back is marked for promotion to a check.
- Mem0 is a reserved name. Choosing it gives an error.

### Target

1. *Done 2026-12-30.* The session brief asks OpenViking with the task's title and goal, and adds up to
   `recall_limit` hits after the local lines.
2. *Done 2026-12-30.* A hit already shown as a local file is not repeated.
3. *Done 2026-12-30.* The request gets 500 ms. Late or failed means no line, and the brief is as it is today.
4. *Done 2026-12-30.* The live probe writes a fact, searches for it and finds it.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Files stay the source of truth | Store only in OpenViking | They travel with the engineer and need no server |
| Connect the existing recall | Delete it and correct the documents | It is written and tested. If the measure below shows no gain, deleting is right |
| Match the task's words, then fall back to type and date | Rank them with a model | The brief runs in a hook: this costs one pass over the memory files and no network. The cheap step named here on 2026-12-24 was taken on 2026-12-28 |

### Failure modes

- **The server is slow or down.** Checked for writing: the fact stays in its file and the answer says it was not
  sent. The brief behaves the same way: a hanging stand-in server still yields the brief within the 500 ms cap with
  its local lines and no `Recall:` line.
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
| Where the brief places them, what it says the task is about, and the `Recall:` line | [brief.rs](../../rust/src/brief.rs) | `for_brief`, `for_brief_lessons`, `about`, `recall_line` |
| OpenViking bridge: recall, capture, and the round-trip probe | [openviking.rs](../../rust/src/bridge/openviking.rs) | `find`, `remember`, `capture_task`, `recall_for_brief`, `recall_hits_for_brief`, `round_trip` |
| Round-trip probe in the integration check and `harness doctor` | [integrations.rs](../../rust/src/integrations.rs) | `facts`, `round_trip` |
| Reserved Mem0 backend | [mem0.rs](../../rust/src/mem0.rs) | `requested` |

### What is left

1. ~~Call the recall from the session brief.~~ *Done 2026-12-30.* Both brief modes ask the stand-in once per
   session start (`the_brief_asks_openviking_once_per_mode_and_shows_its_hit`); `recall_in_brief = false` and
   `recall_limit = 0` send no request; a hanging server leaves the brief and local lines in place; a hit already
   in `Remember:` is not repeated.
2. ~~Make the live probe a round trip.~~ *Done 2026-12-30.* `round_trip` commits a marked fact, searches for it and
   requires the marker back; against the stand-in that answers but stores nothing the check reports `round trip:
   no — the server is up but the fact did not come back`, while `healthy` still says yes.
3. Measure whether the shown memories are the needed ones. The stand-in measurement below shows the wiring, not a
   real server's recall quality. Word matching and server recall against labelled tasks on a real OpenViking
   server, and what they crowd out, are still unmeasured. Done when the first two measures below have a number
   from a real server.

Whether a fact is worth keeping is the agent's choice either way, so neither the remaining measurement nor this
row's other gaps takes the row to built.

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
| OpenViking answers but stores nothing | The round-trip check fails; `healthy` alone says yes |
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

On 2026-12-30 on macOS (arm64), on the branch for #260, against the in-crate stand-in OpenViking server (loopback,
no real server was available: the Docker daemon was not running here):

- `openviking` unit tests: 19 passed, including `round_trip_writes_a_marked_fact_searches_it_and_takes_it_back`,
  `round_trip_fails_when_the_server_answers_but_stores_nothing` (the stand-in says `/health` ok, accepts the session,
  and returns no marker; `round_trip` fails after 3 searches), `round_trip_gives_up_within_its_budget_against_a_hanging_server`,
  and the existing `healthy`/down/off tests.
- `brief` unit tests: 51 passed, including the recall cases: one `/api/v1/search/find` per session start in both
  `default` and `trimmed` modes with the hit in a `Recall:` line; zero searches for `recall_in_brief = false` and
  for `recall_limit = 0`; a hanging server (configured `timeout_seconds = 30`) leaves the brief, local `Remember:`
  line and no `Recall:`; the hit already in `Remember:` is not repeated; a hit with no task still queries by project
  id; a `compact_preview` asks nothing; an `https://` recall goes through `curl` with `--max-time`.
- `integrations` unit tests: 4 passed for the OpenViking check: `round trip: ok` against a storing stand-in,
  `round trip: no — the server is up but the fact did not come back` against a healthy server that drops the fact,
  `round trip: no — the server did not answer` when stopped, and the not-configured line.
- Measurement (`experiments/m12-brief-recall/measure.py`, synthetic sample of 3 labelled tasks, stand-in server,
  scratch homes, this busy macOS box, wall clock of one `harness brief` process): the task's needed fact was in the
  brief in 3 of 3 with recall and 2 of 3 without (the one stored only on the server), in both brief modes;
  `local_facts_repeated_in_recall` 0 of 2; p95 without/with recall: default 618.2 / 523.2 ms (added −95.0 ms),
  trimmed 48.2 / 44.9 ms (added −3.3 ms) — the difference is within spawn/load noise, not evidence that recall is
  faster; a hanging server gave a brief at p95 995.1 ms (default) and 545.8 ms (trimmed) with the task line present
  and no `Recall:` line.
- **This is not a decision to keep or delete the feature.** The synthetic sample checks wiring, not usefulness. No
  real OpenViking server was run (its recall quality is unknown) and no engineer-labelled tasks were reviewed, so
  the 80% needed-memory and ≤50% useless-line targets have no real-server numbers. Recommendation: keep the feature
  while it costs ≤500 ms and no `Recall:` line appears when there is nothing to say; decide keep-or-delete after one
  measured week on a real server with reviewed labels. Deleting it now would remove a tested integration whose
  cost is bounded and whose off switch (`recall_in_brief = false`) already works.

### What this cannot show

No real OpenViking server was used, so the quality of its recall is unknown. How often a needed memory is missing
from the brief has never been measured, before or after the change of 2026-12-28: the tests show that a memory the
task names is shown, not that the memory an engineer needed was. The measurement of 2026-12-30 used three
synthetic tasks and a stand-in that returns the expected fact by title word: it shows the `Recall:` line and its
deduplication work, not that a real embedding index finds the right fact. Its timing is one busy machine's wall
clock including process spawn, so the negative p95 difference is noise. The live-probe round trip has been run
only against the stand-in, not against a real OpenViking server. What word matching crowds out is likewise
unmeasured, and the list of words that count for nothing is a judgement, not a measurement. Matching is on
containment, as `search` counts it, so a long word contains a shorter one: `page` matches `pagination`. A private
memory an agent tool keeps for itself is invisible to harness. A memory still has to be written down by the agent,
and still reaches another machine only when an engineer passes it on (`harness memory share`): there is no
background sync for it, the same decision [A6](A6-workspace-sync.md) records for task records.

## Open questions

- Should a memory say when it stops being true? Proposed: not until stale memories are seen to cause a mistake.
