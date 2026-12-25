# M6 · Call chains: end to end, strong and weak dependencies

[简体中文](M6-call-chains.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#187](https://github.com/Danceiny/harness/issues/187) |
| Read against | `5fe91a0` with the change for #187, 2026-12-25 |

**A change on a declared request path cannot close without its call chain, and a program checks the arithmetic.** The
handoff holds one table; a finding names the hop with the missing cell, the time that does not fit, or the layers that
retry on top of each other. What is missing is experience: no real service has been described with it, and only
Python can be read for a first draft.

## Requirement and scope

Before a change on a request path is finished, the agent has followed the request from entry to storage. For every hop
it is written down whether the request can live without it, how long it may take, how often it is retried and what
happens when it fails.

Out of scope: approving a new dependency (H7), load testing, and a live map of all services.

## Design

### How it works today

- `[core]` in the project file names the request paths. When a task changes code under one, the item `chain` appears.
  Tests and prose under the path do not count, and a project without `[core]` sees nothing.
- The item reads `## Call chain` in the handoff, in the form shown below. Several requests are several `Entry:` lines,
  each with its table. A request that never leaves the process says `No hops: <why>`.
- `harness chain` prints the table as a graph, with what is wrong with it.
- `harness chain --from <file.py>:<function>` drafts the table from Python code. It follows functions through the
  repository and knows the usual client libraries. What it cannot place is listed as unknown.
- The call-chain playbook holds the method: ten steps, from picking a real request to injecting a failure.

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

| Finding | Rule |
|---|---|
| Missing cell | Strength, timeout, retries, failure behaviour and basis are there for every hop. `unknown: <who knows>` fills a cell; a bare `unknown` does not |
| No timeout | `none` can be written, and is a finding |
| Too slow | Timeout × (retries + 1), summed over sequential hops, with the longest of each parallel group, fits the entry's limit. The same holds one level down: what a callee calls fits in the time its caller waits |
| Retries multiply | Two or more hops on one way through the chain retry |
| Basis does not exist | The cited run is not recorded, did not pass or was altered; or the file is not there |
| Inferred | No run made during the task shows the hop. This is a label, not a failure |

The table states a caller and a callee for each hop, so it is the graph; drawing it adds nothing to keep up to date.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Reuse the `[core]` paths | A second list of request paths | One list to declare, and to protect under the contract |
| A table the agent writes and a program checks | Build the graph from code first | Extraction across frameworks and languages is long work. The arithmetic is useful on the first day |
| Label inferred hops, let them pass | Demand a trace for every hop | Many repositories have no tracing. A visible label is honest, and a demand would be met with filler |
| One item per change | A chain document for the whole service | It would be out of date after the next change |

### Failure modes

- **The table is copied from the last task.** Hops in it that no longer exist in the code are caught only when their
  file is gone.
- **A weak dependency is marked strong to skip the failure cell.** Every row needs the cell, so nothing is saved.
- **A long chain across services.** Hops beyond the repositories of the task are listed as `unknown` with the owner's
  name, not left out.
- **Core paths are declared too widely.** The item then fires on harmless edits. The false-alarm measure decides
  whether it stays a refusal. `[dod] disable = ["chain"]` switches it off, and asks a person first.
- **A cited run did something else.** A run that passes whatever the work is, such as `true`, shows no hop. Otherwise
  the run is taken at its word: a reviewer reads what it did.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| The code a task changed on a core path | [core.rs](../../rust/src/core.rs) | `touched`, `is_core` |
| The declaration | [config.rs](../../rust/src/config.rs) | `CoreConfig` |
| The table, its rules and the graph | [chain.rs](../../rust/src/chain.rs) | `parse`, `check`, `judge`, `render` |
| The draft from Python code | [chain_python.rs](../../rust/src/chain_python.rs) | `follow` |
| Whether a cited run shows anything | [claims.rs](../../rust/src/claims.rs) | `observed` |
| The method | [call-chain.md](../../rust/data/playbooks/call-chain.md) | `Classify each dependency`, `Do the timeout arithmetic` |
| A line in the design note | [design.md](../../rust/data/templates/design.md) | `Call chain` |

### What is left

1. Describe the request paths of a real service, and count the measures below. Done when they have numbers.
2. Raise what the Python draft finds: a client that a function returns or a parameter brings is unknown today. Done
   when it finds 80% of the hops a person lists by hand in three projects.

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
| A caller waits 1 s for a service whose own call can take 1.8 s | Fails and names both hops |
| Client, gateway and service each retry 3 times | Fails and names the 3 layers |
| Every hop cites code, none a run | Passes, and all hops are marked inferred |
| Change outside the core paths | No item |

### What was run

On 2026-12-25 on Linux, each case above passed as a unit test of `chain` or of the gate, among them
`retries_in_layers_multiply_and_beside_each_other_do_not` and `a_change_on_a_request_path_needs_its_call_chain`.

The built binary was then used on a small order service in a scratch repository. A change without a table was refused.
A table with an empty cell and 5 s of calls in a 3 s request was refused at the right hop. The corrected one passed,
with the hop behind a real HTTP request marked as seen and the other as inferred.

The Python draft was tried on two released tools, in under 0.1 s each:

| Project | Hops that a search of the code finds on the way | Found as a hop | Listed as unknown |
|---|---|---|---|
| twine 5.1.1, `upload` | 2 HTTP requests | 2 | 0 |
| pip-audit 2.7.3, `audit` | 2 HTTP requests | 0 | 2 |

### What this cannot show

Two projects are no measure of extraction, and the search that counted their hops was for HTTP requests only. A table
can be complete and wrong. A stated timeout is what the code asks for, not what the network does. Only a run
that injects the failure shows the behaviour, and the playbook asks for that at the riskiest hop alone.

## Open questions

- Should paths outside `[core]` be able to ask for a call chain without also asking a person about dependencies?
  Proposed: not at first. Add a separate switch when a project asks for it.
