# M6 · Call chains: end to end, strong and weak dependencies

[简体中文](M6-call-chains.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#187](https://github.com/Danceiny/harness/issues/187) |
| Read against | `cd33b7f` with the change for #187, 2026-12-28 |

**A change on a declared request path cannot close without its call chain, a program checks the arithmetic, and
strong or weak is a question about the code with an answer.** The handoff holds one table; a finding names the hop
with the missing cell, the time that does not fit, the layers that retry on top of each other, or the caller
nothing reaches. Where the chain stops the table says so and names who knows, because a chain drawn without its
holes is worse than none. On Python, `harness chain --against` reads the code and contradicts a strength the code
does not support. What is missing is experience: no real service has been described with it, and only Python can
be read, where it finds the calls it knows and says what it could not follow.

## Requirement and scope

Before a change on a request path is finished, the agent has followed the request from entry to storage. For every hop
it is written down whether the request can live without it, how long it may take, how often it is retried and what
happens when it fails. "Whether the request can live without it" is not a matter of taste: it is answered by naming
the line of code that answers the hop's failure, or by saying that no line does.

End to end means the chain does not stop at a module boundary without saying so. Every hop hangs off the entry, and
every place the trace could not reach is written down with somebody who knows.

Out of scope: approving a new dependency (H7), load testing, and a live map of all services.

## Design

### How it works today

- `[core]` in the project file names the request paths. `path` are the paths whose dependencies are also the human's
  decision (H7); `chain` are paths that owe a call chain and nothing else. When a task changes code under either, the
  item `chain` appears. Tests and prose under the path do not count, and a project that declares neither sees nothing.
- The item reads `## Call chain` in the handoff, in the form shown below. Several requests are several `Entry:` lines,
  each with its table. A request that never leaves the process says `No hops: <why>`.
- A hop whose caller nothing in the table reaches is a break: the request has one place it starts, so a second one is
  either a hop nobody wrote or another request, and it is named rather than summed over as if it were an entry.
- Where the chain stops, the section carries one line per hole: `Not followed: <what> — <who knows>`. A line with
  nobody named is a finding. `harness chain` draws them under the graph, and the verdict that passes names them, so
  the hole travels with the chain instead of being lost when the table is copied.
- `harness chain` prints the table as a graph, with what is wrong with it.
- `harness chain --from <file.py>:<function>` drafts the table from Python code. It follows functions through the
  repository and knows the usual client libraries. It fills the strength cell by the criterion below. What it cannot
  place it writes out as `Not followed:` lines, in the form the gate reads.
- `harness chain --against <file.py>:<function>` reads the code and names where the handoff's table and the code do not
  say the same thing: a hop the code has and no row names, a strength the code contradicts, a place it could not follow
  that the table does not carry.
- The call-chain playbook holds the method: ten steps, from picking a real request to injecting a failure.

### Strong and weak, decided

A dependency is **weak** when the code can answer the request without it, and that is a question about the text:
somewhere on the way from the entry to the call, a failure of the call is caught and the code goes on. **Strong** is
the absence of that — nothing on the way answers the failure, so it becomes the request's.

| Read from the code | The answer |
|---|---|
| A `try` whose `except` does not raise again, or `with suppress(…)`, around the call or around any call above it on the way | **weak**, with the handler's file and line |
| Nothing of the kind anywhere on the way | **strong** |
| Such a handler, naming only an error the project itself raises (`except ShopError:`) | **`unknown: <handler> at <file>:<line> catches only what it names`** — a person settles it |

What the handler names decides the third row. A handler counts as answering the hop when it names no type at all,
or `Exception`, or an error that a call out of the process raises in Python (`OSError` and its children,
`TimeoutError`, `ConnectionError`), or an error of the hop's own library (`subprocess.TimeoutExpired` for a
subprocess hop, `httpx.HTTPError` for an httpx one). A handler for the project's own class catches a failure the
code raised itself; whether the hop's own ever reaches it cannot be read from the text, and saying `weak` there
would be a guess with a file and a line attached to make it look like a reading.

The guard may be a file away from the call: strength belongs to the way through the code, not to the call on its
own, so the same line can be a weak hop on one way in and a strong one on another. A `try` inside a `try` is read
as both, and the innermost handler that can catch this failure is the one named.

What the business wants of a dependency is the other half, and the two disagreeing is the finding: a dependency
meant to be weak whose failure nothing catches takes the request down with it, and one meant to be strong whose
failure is swallowed answers the caller with a quiet lie. The playbook has both halves; `harness chain --against`
does the code half.

### Target

A change to a file under a `[core]` path needs a section `## Call chain` in the handoff:

```text
Entry: POST /orders, limit 3 s

| hop | from → to | group | strength | timeout | retries | on failure | basis |
|---|---|---|---|---|---|---|---|
| 1 | api → pricing | | strong | 800 ms | 1 | fail with a price error | E-20270110-1a2b3c |
| 2 | api → loyalty | a | weak | 200 ms | 0 | leave the points out | src/order.go |
| 3 | api → stock | a | strong | 500 ms | 0 | fail with a stock error | E-20270110-1a2b3c |

Not followed: notify.send — unknown: ask the notifications team
```

| Finding | Rule |
|---|---|
| Missing cell | Strength, timeout, retries, failure behaviour and basis are there for every hop. `unknown: <who knows>` fills a cell; a bare `unknown` does not |
| No timeout | `none` can be written, and is a finding |
| Too slow | Timeout × (retries + 1), summed over sequential hops, with the longest of each parallel group, fits the entry's limit. The same holds one level down: what a callee calls fits in the time its caller waits |
| Retries multiply | Two or more hops on one way through the chain retry |
| Basis does not exist | The cited run is not recorded, did not pass or was altered; or the file is not there |
| The chain breaks | Every hop hangs off the one place the request starts. A second one is named, with the first hop that comes off it |
| A hole with nobody named | A `Not followed:` line says who knows, or what to ask them. A bare one does not |
| Inferred | No run made during the task shows the hop. This is a label, not a failure |

The table states a caller and a callee for each hop, so it is the graph; drawing it adds nothing to keep up to date.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Reuse the `[core]` paths | A second list of request paths | One list to declare, and to protect under the contract |
| A chain-only path is `chain` inside the same `[core]` table, and dropping one is a weakening | A `[chain]` table of its own, or no such path at all | The answer to the open question below. A second table would be a list of promises outside the contract, which the human could narrow in silence; inside `[core]` the existing machinery asks about a glob taken away, exactly as it does for a core path |
| Strength is read from what catches the failure | The agent's judgement of how important the dependency is | A cell nobody can check is a cell that gets filled in with the convenient answer. A handler has a file and a line |
| A third answer, `unknown`, for a handler that may not catch it | Call it weak, or call it strong | Both would be a guess dressed as a reading. The cell says what was seen and who has to settle it |
| A hole is a line in the table's own section | The drafting tool prints it and the handoff forgets it | A chain drawn without its holes is read as whole. Carrying them in the section makes the gate able to ask for an owner |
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
- **A handler catches the failure and then fails another way.** `except OSError: return None` where `None` is not a
  valid answer reads as weak, and the request breaks a line later. The guard says the failure is answered, not that
  the answer is right.
- **The hop is placed where the client is made, not where it is used.** `probe = socket.socket(…)` outside a `try`
  whose body does the `bind` reads as strong, because the call the reader can name is the construction. Seen in this
  repository at `experiments/host-104/services.py:60`.
- **A failure is caught, renamed and raised again, and an outer handler catches the new name.** The outer handler
  names the project's class, so the answer is `unknown` where a person reading three frames says weak. Seen at
  `legacy/src/harness/openviking.py:99`, caught as `OpenVikingError` by `healthy()`.
- **A client a parameter brings in.** Nothing is read; the call is a `Not followed:` line with its file and line, which
  is the honest answer and not a hop.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| The code a task changed on a declared request path | [core.rs](../../rust/src/core.rs) | `touched`, `is_core`, `is_request_path` |
| The declaration | [config.rs](../../rust/src/config.rs) | `CoreConfig` |
| A chain path taken away is asked about | [contract.rs](../../rust/src/contract.rs) | `weakenings`, `strictest` |
| The table, its rules and the graph | [chain.rs](../../rust/src/chain.rs) | `parse`, `check`, `judge`, `render`, `whole` |
| Strong, weak, and neither | [chain.rs](../../rust/src/chain.rs), [chain_python.rs](../../rust/src/chain_python.rs) | `strength`, `catches`, `answers`, `named_in` |
| The code against the table | [chain.rs](../../rust/src/chain.rs) | `against`, `disagreements` |
| The draft from Python code | [chain_python.rs](../../rust/src/chain_python.rs) | `follow`, `parameters` |
| Whether a cited run shows anything | [claims.rs](../../rust/src/claims.rs) | `observed` |
| The method | [call-chain.md](../../rust/data/playbooks/call-chain.md) | `Classify each dependency`, `Do the timeout arithmetic` |
| A line in the design note | [design.md](../../rust/data/templates/design.md) | `Call chain` |

### What is left

1. Describe the request paths of a real service, and count the measures below. Done when they have numbers.
2. Raise what the Python draft finds: a client that a function returns or a parameter brings is a `Not followed:`
   line today, not a hop. Done when it finds 80% of the hops a person lists by hand in three projects.
3. Count the strength verdict against a person's reading on a sample from more than one repository. Twenty hops of
   this repository were read by hand (below); that is a sample, not a rate.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Faults found | Seeded faults in chain tables that are reported at the right hop, over all seeded faults | 95% or more |
| False alarms | Findings a reviewer calls wrong, over all findings on real changes | 15% or less before it refuses |
| Verified hops | Hops with a run behind them, over all hops | Reported, no target |
| Extraction | Real hops found in code, over the hops a person lists by hand | 80% or more for the first language |
| Strength | Hops whose `weak` or `strong` a person reading the code agrees with, over the hops the draft answers | 95% or more |
| Holes named | Places the reader could not follow that carry somebody who knows, over all such places | Reported, no target |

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
| A table whose second hop hangs off a caller nothing reaches | Fails and names the caller and that hop |
| `Not followed: notify.send` with nobody named | Fails and names it; with `— unknown: ask the team` it passes and is carried |
| A change under `[core] chain`, a dependency line added in the same file | The chain is owed; nothing is put to a person |
| A chain path taken out of the project file | Asked about as a weakening, and the old rule holds |
| A row says strong, a handler on the way catches the hop's own library error | `harness chain --against` names the row and the handler |
| A row says weak, nothing on the way catches it | `harness chain --against` names the row |
| A handler naming only the project's error class | Neither weak nor strong: the cell reads `unknown` and names the handler |

### What was run

On 2026-12-25 on Linux, each case above passed as a unit test of `chain` or of the gate, among them
`retries_in_layers_multiply_and_beside_each_other_do_not` and `a_change_on_a_request_path_needs_its_call_chain`.

On 2026-12-28 on Linux, for the cases added above: `strength_is_read_from_what_catches_the_failure` (weak at the
call, weak from a handler a file away, strong where the handler raises again, the innermost handler that can catch
it winning over a nearer one that cannot, `unknown` for a handler naming only the project's class, and a call
inside the handler not guarded by it), `a_table_that_hangs_off_two_callers_is_not_one_request`,
`where_the_chain_stops_is_carried_in_the_table_and_named`, `the_code_contradicts_a_strength_the_table_states`,
`a_chain_only_path_owes_its_chain_and_asks_nobody_about_dependencies`, and the chain path inside
`a_core_rule_taken_out_of_the_contract_is_a_weakening_and_stays_in_force`.

Then with the built binary on a scratch repository declaring `[core] chain = ["shop/**"]` and no `path`: a change
under it was refused for want of a table and passed with one, and no dependency question was asked for the
`httpx.post` line the same change added. `harness chain --against` on a table that had the two hops' strengths the
wrong way round named both rows with the handler and the line, and named the call it could not follow that the
table did not carry; `harness chain` drew the hole under the graph, and refused the table once a third hop was
added whose caller nothing reaches.

**On this repository's own Python.** 415 Python files, 170 of which import a client library; every top-level
function and method of those 170 was drafted from, 4099 entry points, of which 3949 were read (the rest name a
function nested inside another). 1098 reach at least one call that leaves the process: 2257 hops over 160 files,
1633 of them strong, 490 weak and 134 `unknown` because the only handler on the way names the project's own error
class. 2723 entry points carry at least one place the reader could not follow — 11945 lines, 5731 of them distinct
— which is the honest shape of this repository: most of what a Python entry point reaches here is a method on
something a parameter brought in.

Twenty of those hops were read by hand, ten weak and ten strong, each from a different file. Nineteen agreed with
the reading. The one that did not is `experiments/host-104/services.py:60`: the hop is the `socket.socket(…)` that
makes the socket, which sits outside the `try` whose body does the `bind`, so the verdict is strong where a person
says weak — the failure mode above, not a different one. That is a sample, not a rate.

The sweep was also how two defects in the reader were found, both fixed in this change. A parameter named like an
imported module was read as the module: `def classify_response(request, …)` beside `import urllib.request` turned
every `request.get(…)` into an HTTP hop, 290 of them across the repository (305 HTTP hops before, 15 after). And a
handler naming only the project's error class was read as catching anything, so `socket.gethostname()` at
`legacy/src/harness/config.py:132` came out weak under an `except util.HarnessError:` three frames up; it now comes
out `unknown` with that handler named.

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

Nothing above is a rate for strength either. Twenty hops of one repository, read by the same person who wrote the
rule, is a sample; the number to publish is a sample from repositories nobody here wrote, read by somebody else.
This repository is also the wrong shape for the question: almost every hop in it is `subprocess`, 2040 of 2257, and
a handler around a subprocess call is easier to read than one around a client a framework injected. A guard says a
failure is answered, never that the answer is right, and a weak hop whose fallback is wrong is still weak here.
Finally, `--against` only disagrees about the hops the reader finds: the 5731 places it could not follow are where
a hop the table never mentions would hide, and naming them is all it can do.

## Open questions

- **Answered.** *Should paths outside `[core]` be able to ask for a call chain without also asking a person about
  dependencies?* Yes, and the switch is `chain` inside the `[core]` table, not a table of its own. A request path is
  a promise about what the project describes, and H7 keeps that promise in one place the contract protects: a glob
  taken out of `[core]` is a weakening the human answers. A second table would have put the same promise outside the
  contract, where it could be narrowed in silence, and it would have been two lists of request paths to keep in step.
  So `chain` sits beside `path` and is weaker than it in one respect only — no dependency line of a chain path is put
  to a person — while being governed in exactly the same way: taking a glob out of `chain` is `core chain path
  <glob> removed`, and the accepted rule holds until the human agrees.
- Should a project be able to ask for the dependency question (H7) without the chain? Nothing has asked for it, and
  the two were split in the other direction only because a chain can be owed where a dependency question would be
  noise. Proposed: not until a project asks.
- Should `harness chain --against` run inside the gate on a Python project, rather than only when it is called?
  Proposed: not yet. It reads the whole import graph from a file, and a gate that reads code has to be right about
  which entry point the change is on; the third answer (`unknown`) exists so that a wrong guess there is not a
  refusal, but the entry point is the agent's to name until a measure says otherwise.
