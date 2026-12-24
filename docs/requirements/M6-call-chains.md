# M6 · Call chains: end to end, strong and weak dependencies

[简体中文](M6-call-chains.zh-CN.md)

| | |
|---|---|
| Status | **advice** |
| Release | 0.4 |
| Tracked by | [#187](https://github.com/Danceiny/harness/issues/187) |
| Read against | `0491cb0`, 2026-12-24 |

**Nothing asks for a call chain, and nothing reads one.** The playbook describes the analysis in ten steps. The
nearest gate, H7, asks a person before a core path gains or loses a dependency, but does not ask what happens when
that dependency is slow. The plan is one table in the handoff, demanded only on declared request paths, with
arithmetic a program can check.

## Requirement and scope

Before a change on a request path is finished, the agent has followed the request from entry to storage. For every hop
it is written down whether the request can live without it, how long it may take, how often it is retried and what
happens when it fails.

Out of scope: approving a new dependency (H7), load testing, and a live map of all services.

## Design

### How it works today

- The call-chain playbook asks for a hop table, a strong or weak label for each dependency, the timeout sum and the
  retry map. The design template has a line for the same. Neither is checked.
- `[core]` in the project file names core paths and the patterns that make a line a dependency. An edit that adds or
  removes such a line is asked about, and what a shell wrote is held at the stop.
- A declared core path therefore tells harness which changes touch a request path. Nothing uses it for more than that
  question.

### Target

A change to a file under a `[core]` path needs a section `## Call chain` in the handoff:

```text
Entry: POST /orders, limit 3 s

| hop | from → to | group | strength | timeout | retries | on failure | basis |
|---|---|---|---|---|---|---|---|
| 1 | api → pricing | | strong | 800 ms | 1 | fail with a price error | E-20270110-1a2b3c |
| 2 | api → loyalty | a | weak | 200 ms | 0 | leave the points out | src/order.go |
| 3 | api → stock | a | strong | 500 ms | 0 | fail with a stock error | E-20270110-1a2b3c |
```

A new item, on only when the change matches a core path, reads the table and names the hop for each finding:

| Finding | Rule |
|---|---|
| Missing cell | Strength, timeout, retries and failure behaviour are there for every hop. `none` is a legal timeout and is itself a finding |
| Too slow | Timeout × (retries + 1), summed over sequential hops, and the longest of each parallel group, fits the entry's limit |
| Retries multiply | Two or more nested hops of one chain retry |
| Inferred | The basis is a code location, not an evidence id. This is a label, not a failure |

The same table yields a dependency graph as text. Extracting hops from code can start with one language, and
what it cannot follow is written as `unknown`.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Reuse the `[core]` paths | A second list of request paths | One list to declare, and to protect under the contract |
| A table the agent writes and a program checks | Build the graph from code first | Extraction across frameworks and languages is long work. The arithmetic is useful on the first day |
| Label inferred hops, let them pass | Demand a trace for every hop | Many repositories have no tracing. A visible label is honest, and a demand would be met with filler |
| One item per change | A chain document for the whole service | It would be out of date after the next change |

### Failure modes

- **The table is copied from the last task.** Hops in it that no longer exist in the code are caught only when their
  code location is gone. That check is cheap and part of the item.
- **A weak dependency is marked strong to skip the failure cell.** Every row needs the cell, so nothing is saved.
- **A long chain across services.** Hops beyond the repositories of the task are listed as `unknown` with the owner's
  name, not left out.
- **Core paths are declared too widely.** The item then fires on harmless edits. The false-alarm measure decides
  whether it stays a refusal.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Core paths and dependency lines | [core.rs](../../rust/src/core.rs) | `is_core`, `dependency`, `unapproved` |
| The declaration | [config.rs](../../rust/src/config.rs) | `CoreConfig` |
| A checked table in the handoff, to copy | [handoff.rs](../../rust/src/handoff.rs) | `owner_map_names`, `section_excerpt` |
| Whether a cited run exists, passed and is current | [claims.rs](../../rust/src/claims.rs) | `problems`, `stale` |
| The method | [call-chain.md](../../rust/data/playbooks/call-chain.md) | `Classify each dependency`, `Do the timeout arithmetic` |
| A line in the design note | [design.md](../../rust/data/templates/design.md) | `Call chain` |

### What is left

1. Parse the table and report missing cells. Done when each case below names its hop.
2. Add the timeout and retry rules. Done when sequential, parallel and nested chains are covered by tests.
3. Turn the item on for changes under `[core]` paths. Done when a repository without `[core]` sees no change.
4. Print the graph from the table, and check that code locations still exist.
5. Extract hops for one language. Done when unknown calls are listed as unknown.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Faults found | Seeded faults in chain tables that are reported at the right hop, over all seeded faults | 95% or more |
| False alarms | Findings a reviewer calls wrong, over all findings on real changes | 15% or less before it refuses |
| Verified hops | Hops with a run behind them, over all hops | Reported, no target |
| Extraction | Real hops found in code, over the hops a person lists by hand | 80% or more for the first language |

### Cases

| Case | Expected |
|---|---|
| Weak hop with an empty failure cell | Fails and names the hop |
| 3 sequential hops of 2 s, one of them with one retry, limit 5 s | Fails: 8 s does not fit in 5 s |
| 2 parallel hops of 2 s, limit 3 s | Passes: 2 s counts once |
| Client, gateway and service each retry 3 times | Fails and names the 3 layers |
| Every hop cites code, none a run | Passes, and all hops are marked inferred |
| Change outside the core paths | No item |

### What was run

On 2026-12-24, at `0491cb0` on Linux, the 10 unit tests of `core` passed, among them
`what_a_shell_wrote_is_judged_at_the_stop_until_the_human_says_yes` and
`a_repository_that_declares_nothing_is_asked_nothing`. They cover the trigger this design reuses. The table, its
rules and the graph are not built, so none of the cases above has been run.

### What this cannot show

A table can be complete and wrong. A stated timeout is what the code asks for, not what the network does. Only a run
that injects the failure shows the behaviour, and the playbook asks for that at the riskiest hop alone.

## Open questions

- Should paths outside `[core]` be able to ask for a call chain without also asking a person about dependencies?
  Proposed: not at first. Add a separate switch when a project asks for it.
