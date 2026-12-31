# Engineering method

[简体中文](methodology.zh-CN.md)

Process holds an agent to the job; method is how the job is done well. harness ships the method as
**playbooks**: one page each, written as instructions, loaded when the work calls for them rather than
carried in every session.

```sh
harness playbook                  # the list, with when to load each
harness playbook call-chain       # one page
```

The contract every session carries is twelve short rules (about 3,000 characters, budgeted and tested). It
ends by pointing at the playbooks, and each playbook states its own trigger — "load when…" — so an agent
reaches for the right page at the right moment instead of reading everything up front.

## The playbooks

| Playbook | Load when | The idea in one line |
|---|---|---|
| `priority` | Choosing the next task after a message, changed dependency or deadline | Use P0 for immediate intervention. Weigh impact and cost of delay, honor the human’s order and reassess as facts change. Ordinary tasks start at P2 |
| `business-architecture` | A change crosses teams, roles, partners or customers | Systems mirror the organisations that build them (Conway): find the owner before the code |
| `technical-architecture` | Placing a change; adding a table, field, endpoint, flag or file | Domains, repositories, services, clusters — and no new entity without a proven need |
| `call-chain` | Touching a request path; adding a dependency; timeouts and retries | Trace it end to end; mark each dependency strong or weak; a weak one must be able to fail |
| `incident` | Users are being harmed now, or preparing for that day | Stop the harm with a step that can be undone; restored is a number; the cause is a task of its own |
| `timeline-rca` | An incident, a regression, a flaky test, "why did this happen" | Build the timeline first; correlation is a lead, not a cause; stop at the cause you can prove |
| `upkeep` | Something nobody asked about is due; an alert keeps coming back; deciding what to stop looking after | Is it real, whose is it, and can the system remove this kind: a different question on each layer |
| `takeover` | Taking on a system nobody can explain; leaving one; bringing somebody in | Run it before you judge it; follow one real request; change something small; write down what you had to find out |
| `testing` | Planning or reviewing tests; before claiming something works | Climb the ladder: unit → integration → API → end to end, each rung proving what the one below cannot |
| `coding` | Writing or reviewing code; optimising | Readable first — faithful, expressive, elegant; performance as habit, measured not guessed |
| `review` | Reading somebody else's change or design; answering a review | The right thing first, then whether it holds, then whether it can be read; a finding says where, what happens and how bad |
| `long-term` | Tempted by a shortcut; the same correction twice; work that outlives a session | Maintain rather than support; a short-term fix is a declared exception with an expiry; learn once |
| `authorization` | Before anything that might not be undoable | Undoable: act. Not undoable: ask, by scenario |
| `context` | About to add an approval or a rule; writing work somebody else will carry out; the same question or mistake came back | Control for what cannot be undone, evidence for the result, information for the way there; it is enough when the choices you care about have an answer |
| `environment` | Running operations; verifying; creating anything that stays behind | One entry point for operations; keep the evidence; give back what you took |
| `verifiable-environment` | Deciding where a claim can be checked; setting up a test environment; the real check seems out of reach | Start from the claim: the cheapest place where it visibly fails, proof the check reached what you changed, and an early ask when that place is someone else's |
| `expression` | Writing anything a person will read | Conclusion first, candid (no hedging, bad news up front), short, key points marked — for that reader |
| `judgement` | Whether to do it at all; choosing what is hard to take back; stopping something | Find the assumption that carries the choice, write down what you expect before you know, and look again on the day |
| `leadership` | Setting goals/strategy, delegating across seats, aligning P7–P10 (`2-2`–`4-1`) work, escalating or running retros | Context not control, high bar (`interrogate`), global optimality, candid escalation (`--recommend`), Day-1 hygiene |
| `definition-of-done` | Creating a task; ending a turn; saying "done" | Done is a list decided by checks, not a feeling; passing checks is the floor, not the ceiling |
| `token-efficiency` | Planning large work; choosing a model; delegating | Flagship thinks, flash does; a handoff any model can pick up — the session-tax playbook; see [Economics](economics.md) |
| `super-agent` | Being the human's one conversation | Model every message, keep many tasks, switch without dropping one |
| `estimating` | Asked for a date; a date is at risk or has to be refused | A range from what the last ones took; a promise is something else; say a slip the day you know it |
| `time-sense` | Every turn; any deadline | One hour and one day are different jobs: parallelism, depth, waiting |

## Templates

```sh
harness template                  # the list
harness template rca              # one, to stdout
```

`task-brief`, `context-brief`, `design`, `adr`, `rca`, `test-plan`, `status` — skeletons that put the conclusion first, clarify context and autonomy boundaries, and ask for evidence where a claim would otherwise go.

## Where method becomes mechanism

A page of advice is easy to agree with and easy to skip. Wherever a rule can be checked, harness checks it
instead of repeating it:

| The rule | The mechanism |
|---|---|
| Say what done means before you start | A task with no acceptance item of its own cannot close (`acceptance`) |
| Verify before you claim | `verify` and each item's check run as commands and are kept as evidence |
| Do not over-verify | A passed check is reused while the tree is unchanged; time modes say how deep to go |
| Finish instead of announcing the next step | The stop gate; `harness drive` |
| Ask only for what cannot be undone | Tripwires, scenarios, standing grants |
| Nothing the human said gets lost | The inbox and its triage |
| Know what time it is | The clock in the brief and on every message |
| Leave a handoff | The `handoff` item, with its portability check |
| Conclusion first and candid | `harness report lint` (pyramid shape + conclusion hedge check), and the check on a long final message |
| Escalate with a recommendation | `harness task block --recommend` (and optional `[gates] require_block_recommendation`) |
| High bar on high-impact work | `harness interrogate` (auto-enforced on `[gates] interrogate_layers`) |
| Clean up | The `leases` item; `harness gc` |
| Do not make the same mistake twice — and stay lean | `harness lesson promote` turns repeats into checks; `harness retro --hygiene` audits maintenance tax and process theater |

What cannot be checked stays advice, on the page where it is needed.

## Writing your own

A playbook is a Markdown file with three lines of front matter (`name`, `title`, `load_when`) in
`rust/data/playbooks/`. The test suite holds every playbook to a size budget and requires that it
names at least one harness command that puts it into practice — a playbook that only exhorts is not one.
**Universal** craft is proposed to the harness repository itself; what one organization keeps to itself lives
in its own pack (see [data organization](data-organization.md)).

**Non-universal** craft / stack / domain: **not** in harness or product repos. Scaffold with
`harness packs new <name>` (or `harness template pack-*` filled in by hand); the pack's
`manifest.toml` names what it holds and `harness packs check` validates it. `harness packs sync`
materializes the pinned rev for a project — [data organization](data-organization.md).

**Site** method belongs in the product repo: `.harness/project.toml` for checks,
`AGENTS.md` for what cannot be checked.

Playbooks here are **craft**. Language pits are **stack** packs; business invariants are **domain**
packs; repo commands are **site**. Career layers run through **P10** (`company`). See
[Skills and levels](skills-and-levels.md).
