# From an engineering team to a company

[简体中文](company-loop.zh-CN.md) · [Back to the README](../README.md)

## Where this is going

- **Vision:** Turn ideas into self-improving businesses.
- **Promise:** Give me an idea. I'll help you build it, find customers, sell it, and improve it.
- **Mechanism:** Invest tokens. Accumulate capabilities. Compound returns.

What you install today (0.2) is the first working seat of that system: a named engineer that runs alongside your coding
agent. [What runs today and what does not](#what-runs-today-vs-what-we-are-building) is kept apart.

## The bottleneck is no longer building

Models now write code faster than a human can read it. The marginal cost of generating software is
falling toward zero; the cost of trusting what was generated has not moved.

Most tools in this space ask: *How much more can AI build?*
harness is built around the other question: ***How much more can humans confidently delegate?***

You can buy more tokens and more compute. You cannot buy a twenty-fifth hour in the day. Add ten
coding agents without an organization around them and the founder becomes the bottleneck for all ten
— splitting every goal, nudging stalled sessions, reading every diff, and guessing which test ran on
the commit about to ship.

That leads to our core product principle:

**Spend tokens to save human attention.**

Every run spends four distinct resources: **tokens**, **compute**, **calendar time**, and **human
attention**. Only the first two scale cleanly with money. In [docs/economics.md](economics.md)
we split the bill into four cost ledgers by *who pays* — **session tax** (the running agent),
**maintenance tax** (every future session), **human attention cost** (the owner at the desk), and
**coordination cost** (waiting on other people or external systems). Trading cheap tokens for lower
human attention is a good trade; hiding a bad check so a customer finds it later is not.

Our north star metric is **Verified Value per Human Attention Hour**: how much checked, usable output
a company produces for every hour a human spends directing, reviewing, or correcting it.

## The company loop

The four verbs in the promise map directly to the architecture:

- **Build it** → **Builder**: turns a product judgment into working, verifiable software.
- **Find customers** → **Educator & Marketer**: studies the market, tests positioning, and reaches
  people who have the problem.
- **Sell it** → **Seller**: closes the value exchange and brings real conversion signals back into
  product decisions.
- **Improve it** → **RSI (Recursive Self-Improvement)**: turns corrections, misses, and market
  outcomes into durable checks, playbooks, and org rules across both Builder and Seller.

```text
  Founder: goal, budget, decision boundaries
      │
      ▼
  Organization: seats, roles, authority, handoffs (shaped to company constraints)
      │
      ├──► Seller (upstream & downstream) ──── customer problem & evidence ───┐
      │      Educator · Positioning · Customer Intelligence                   │
      │      Storytelling · Distribution · Conversion                         ▼
      │                                                                   Builder
      │                                                                      │
      │                                             Human Intent → Acceptance Contract
      │                                                                      │
      │                                                           Independent Verification
      │                                                                      │
      │                                                         Evidence → Accept / Human
      │                                                                      │
      │◄──────────────── try, buy, renew, or churn ◄──────────── Product & Commitments
      │
      └──► RSI ◄─── delivery misses, verifier false positives/negatives, conversion data
             │
             └───► tested checks, playbooks, org rules (human-approved)
```

### Independent verification is infrastructure

You do not let the worker who wrote the patch sign off on its own release. Verification has to sit
outside the builder loop:

```text
Human Intent → Acceptance Contract → Builder → Independent Verification → Evidence → Accept / Human Decision
```

Checking is layered by cost so human time is spent last, not first:

1. **Deterministic checks** — compilers, tests, linters, static and contract gates.
2. **Behavioral checks** — end-to-end runs, replay corpora, real environment probes.
3. **Independent agent review** — a separate reviewer looking for counterexamples, regressions, and
   untested assumptions.
4. **Statistical sampling** — audits across runs when exhaustive checks do not exist.
5. **Human judgment** — irreversible actions, taste, and calls where the contract itself must change.

**Who verifies the verifier?** Two failure modes tell us where the verifier is broken: a **miss**
(a human or customer caught something the checks passed) and a **false alarm** (the gate interrupted
a human without cause). Every correction and every unnecessary interruption feeds back into RSI so
the next run carries a tighter check (`harness lesson promote`, `harness evolve`, `harness rsi`).

### Seller sits both upstream and downstream of Builder

A digital company reduces to two primary functions — **Builder** and **Seller** — with **RSI**
compounding both into institutional memory.

Seller is not "post a launch thread after engineering finishes." Upstream, it is the research system
that decides *what is worth building*: **Educator**, **Positioning**, **Customer Intelligence**,
**Storytelling**, **Distribution**, and **Conversion**. Downstream, it measures what happened when
real people met the product.

Market education works at three depths:

1. **Named pain** — coding agents stop halfway, claim "done" without proof, or lose state across
   sessions.
2. **Reframed demand** — running multiple agents without roles, authority limits, or handoffs turns
   the founder into a full-time dispatcher.
3. **New awareness** — after spending a year and a million dollars in tokens, what durable asset does
   the company own? If you swap every model and CLI tomorrow, what can the team still take with it?

When conversion fails, six root causes point to completely different work:

- **Never saw it** → distribution problem.
- **Did not understand it** → positioning and explanation problem.
- **Did not believe it** → missing proof, demos, or credible evidence.
- **Too hard to install** → onboarding and packaging problem.
- **Installed it, got no value** → core product gap for Builder.
- **Need is not strong enough** → wrong audience or wrong problem.

Mixing those up wastes weeks of engineering on copy problems, or weeks of marketing on a broken
product. We treat harness itself as our first test company: the Seller research and conversion loops
we build for harness are the same capabilities we intend to ship to other companies. Our marketing
spend is product R&D.

### Organization built around constraints, not templates

The same goal requires a completely different team in a three-person startup and a multi-unit
enterprise. A startup founder may already talk to customers every morning and lack reliable
engineering execution; a larger company may have both engineers and sales reps while struggling over
who can promise a ship date or modify a shared service.

The organization layer maps a goal against real constraints — who is missing, how budget is split,
what evidence earns another round or stops the work, and who holds which decision rights. It runs on
**Context, not Control**: leaders set clear goals, business context, a high quality bar, and
irreversible boundaries; seats act boldly and autonomously inside those boundaries. When a person or
a model is replaced, the successor inherits the commitments, the rationale behind prior decisions,
the unfinished work, and the exact boundary of its authority ([docs/org.md](org.md),
[docs/principles.md](principles.md)).

Three collaboration rules keep delegation from drifting:

- **Humans can redirect at any time.** Change priority and see which commitments moved, who adjusted,
  and what can keep running.
- **Peers coordinate directly.** If one seat needs a fact another seat owns, it asks directly instead
  of routing ten sessions through the founder.
- **Escalate candidly while there is still a choice.** When a call exceeds a seat's authority, surface
  bad news early with facts, options, costs, and a recommendation (`harness task block --recommend`) —
  and keep unblocked work moving.

## What runs today vs. what we are building

Engineering is the first function where this design is running on real repositories. We draw a hard
line between what 0.2 enforces today and what is still under research or construction.

**Ships in 0.2 (the engineering kernel):**

- **Definition of Done & evidence.** Generic checks (acceptance stated, messages triaged, handoff
  current, verification passes, committed, pushed, leases clean) plus project and task items. Items
  close by command exit code, evidence-backed attestation, or reasoned waiver (`harness verify`,
  `harness prove`, `harness dod check`). Passed commands are cached against an unchanged working tree;
  evidence is retained for at least 100 days. → [docs/concepts.md](concepts.md)
- **Reversibility-based authorization.** One question: *can this be undone?* Undoable actions run
  silently. Irreversible actions, and changes to what other people use, map to eight scenarios (`money`,
  `external-message`, `data-loss`, `exposure`, `publish`, `access`, `shared-change`, `owner-decision`) and wait for human approval. Agent process trees cannot
  approve their own requests. Three consecutive approvals for the same scoped action in the same
  project become a revocable standing grant; money, data loss, exposure, publishing and access ask every time. → [docs/authorization.md](authorization.md)
- **Clock & portable handoff.** Deadlines pick a time mode (`blitz`, `sprint`, `standard`, `deep`)
  that guides parallelism, check depth, and approval wait budgets. `harness checkpoint` writes state,
  decisions, and next steps into `HANDOFF.md`, so work moves across sessions, models, tools, and
  machines without re-briefing.
- **Model tiers & front desk.** Roles map to model tiers in config; `harness delegate` sends bounded
  work orders to a fast tier and keeps outputs as claims to check, not proof. `harness drive` holds
  headless agents on a task when a tool has no stop hook. Human messages are logged and triaged; an
  agent cannot pause or cancel a task on its own.
- **Multi-repo, subtasks & P5–P10 ownership.** A task can span multiple repositories, fork
  [subtasks](task-lineage.md) that write findings back to the parent, record its ownership layer
  (`--layer` P5–P10, [docs/org-layers.md](org-layers.md)), and enforce multi-owner directory gates.
  Multiple engineers on one machine share a read-only team board (`harness board --team`), send peer
  asks (`harness ask send --channel engineer`), inspect peer evidence by ID, and transfer open tasks
  (`harness task transfer`). Task records live only in the engineer home (never committed);
  `harness task export` / `harness task import` move a task, its handoff and the evidence it cites
  between machines or engineers as a SHA-256-bound portable bundle.
- **Economics & RSI foundation.** `harness economics score` evaluates four reward indicators per task
  or per ownership layer (`--layer`). Repeated mistakes promote into checks (`harness lesson promote`),
  and `harness evolve` / `harness rsi` gate candidate changes with evidence, ΔScore checks, and
  worktree rollback verification ([docs/rsi-adapter.md](rsi-adapter.md)).
- **On-demand method.** One-page engineering playbooks loaded via `harness playbook` instead of
  bloating every prompt. → [docs/methodology.md](methodology.md)

**In progress (roadmap, not commands you install today):**

- [Put project rules first at intake (ORG-X0)](design-brief.md#org-x0-put-project-rules-first-at-intake)
  ([#163](https://github.com/Danceiny/harness/issues/163), P1, [original roadmap #164](https://github.com/Danceiny/harness/pull/164)).
  Before writing personal memory, check who must follow the instruction. For a shared rule,
  cite or update the repository guidance or test on the first request, without a reminder.
- Generating revisable team structures from a company's constraints
  ([#28](https://github.com/Danceiny/harness/issues/28)).
- Higher verification layers: cross-agent counterexample review and closed-loop routing of verifier
  misses and false alarms into RSI.
- The Seller system — customer intelligence, six-cause conversion attribution, and market feedback
  driving engineering priority ([#38](https://github.com/Danceiny/harness/issues/38)) — plus RSI
  spanning both Builder and Seller ([#14](https://github.com/Danceiny/harness/issues/14)).
- Non-engineering knowledge roles on the same kernel, once a real site can state Done as checks.
