# harness · Organization Builder

**Give me an idea. I'll help you build it, find customers, sell it, and improve it.**

[简体中文](README.zh-CN.md) · [Architecture](#how-the-organization-works) · [Available today](#starting-with-engineering) · [Roadmap](https://github.com/Danceiny/harness/issues/14) · [Technical docs](docs/README.md)

Between a founder's idea and a business that can deliver on it lies a lot of work. Find the
right people. Decide who owns what. Set budgets. Make sure the people building the product
hear from customers, and that the people closest to a decision have the authority to make it.

**harness is an Organization Builder for teams of people and AI agents.**

You set the goal, the investment you're willing to make and the decisions you want to keep.
We're building toward an organization that can assemble the team, deliver the work and decide
what to do next based on how customers respond. We're starting with engineering.

If the founder still has to break down every goal, assign every task, chase every update and
review every result, adding more agents just gives one person more direct reports.

## Build the team around the goal

The same goal can call for a very different team in a three-person startup and a company
with several business units.

A startup founder may already spend every morning with customers. What's missing is someone
who can turn those conversations into a product people can try. A larger company may have
plenty of engineers and salespeople. The hard part is deciding who can promise a delivery
date or change a product that other teams depend on.

We want a model to understand those constraints and propose an
[organization the founder can revise](https://github.com/Danceiny/harness/issues/28).

| A founder's question | What the organization needs to work out |
| --- | --- |
| Who are we missing? | Map the team's existing skills. Decide what to delegate to agents, where to add a role and what people should keep doing. |
| Where should we invest? | Budget each effort and agree on the evidence that would justify another round or a decision to stop. |
| Who can decide on my behalf? | Give each role a mandate, name the peers it needs to consult and identify who can resolve exceptions. |
| What if we switch people or models? | Pass on commitments, decisions and their rationale, unfinished work and the limits of the successor's authority. |

Each row is a design question we have to test in real work.

## How the organization works

We start with two functions. One person can perform both. In a larger business, several teams
may share one.

**Seller discovers what's worth building.** Seller studies how customers work and helps them
notice problems they've learned to live with. The team tests how to explain the product,
where to reach people and why they try it, buy it or leave.

**Builder turns a judgment into something customers can use.** Builder coordinates delivery
and makes clear what works, what remains uncertain and what Seller can stand behind.

The most important handoff comes *before* the next project starts. If customers understand the
demo but can't get started, Builder has a product problem. If users love it but whoever controls
the budget can't explain the payoff, Seller needs to revisit the audience and the promise.
Those two findings lead to very different Mondays.

```mermaid
flowchart TD
    F["Founder · Goals, budget and decision rights"] --> O["Organization · Roles, authority and coordination"]
    O --> S["Seller · Understand customers and find a market"]
    O --> B["Builder · Develop and deliver"]
    S -->|Customer problem| B
    B -->|Product and commitments| C["Customers"]
    C -->|Try, buy, renew or leave| S
    S -->|Market experiments| R["RSI · Improve how the team works"]
    B -->|Delivery experience| R
    R -.->|Tested improvements| O
```

### People can step in. Teams know when to escalate.

Delegation can go wrong in two directions. You've changed course and the team is still working
from yesterday's plan. Or you expected a call, and by the time you see the result someone
has already decided for you.

Three principles guide the collaboration we're designing.

- **People can redirect work.** When you say “keep existing customers running, the new feature can wait,” you should see which commitments changed, who adjusted their plan and what can still go ahead.
- **Peers coordinate directly.** If another team has a fact you need, ask them. The founder shouldn't have to relay messages between ten sessions.
- **Escalate while there is still a choice.** Bring the decision to someone with authority, along with the facts, options, costs and a recommendation. Keep independent work moving.

You can buy more tokens. You can't buy a twenty-fifth hour. We'd spend tokens on investigation,
comparison and coordination to save human attention for decisions that need it.

## After a year of spending tokens, what does the company own?

Our vision is to **turn ideas into self-improving businesses**. A useful test is to imagine
replacing every model and tool tomorrow. What would the team take with it?

| Investment | What should last |
| --- | --- |
| **Organization** | People can change roles without losing track of responsibilities, authority, commitments and previous decisions. |
| **Ecosystem** | The team can evaluate an upstream improvement on its own work, adopt a better tool and retire duplicate code. |
| **Storyteller & Seller** | The team remembers which promise resonated with whom, who paid and which customer insight changed the product. |
| **Recursive self-improvement (RSI)** | A correction improves future work, and the team can recognize when an old lesson no longer applies. |

We're our own first customer. Our [initial budget](https://github.com/Danceiny/harness/issues/14)
sets aside half our tokens for RSI. The plan is to have it contribute to the development of
harness from day one and study how both Builder and Seller work.

How would we know that investment paid off? Give a different team a similar problem it hasn't
seen. Can it avoid the same mistake? Does it still know when to ask for help? If we cut the
number of interruptions but left the customer to discover the error, we need to revisit the change.

## Starting with engineering

Engineering is the first place we're testing this design. As an engineer grows from owning
a task to maintaining a module, running a service, coordinating teams and shaping a shared
platform, the organization can entrust them with a wider scope of decisions. That progression
inspired our [P5–P9 ownership model](docs/org-layers.md).

**Available today.** harness works alongside existing coding agents. Engineers have persistent
identities, permissions and memory. Work can span multiple repositories in a workspace and
branch into [subtasks](docs/task-lineage.md) that bring their findings back to the parent.
Engineers on the same machine can share a board, ask each other questions and transfer work.
People can inspect progress, evidence and pending decisions.

**What we're exploring.** Assembling teams around the constraints of each business, recognizing
when a decision needs escalation, letting [customer feedback change the roadmap](https://github.com/Danceiny/harness/issues/38)
and extending these practices to other kinds of knowledge work.

[Engineering setup](docs/engineering-start.md) · [Org design](docs/org.md) · [Implementation architecture](docs/architecture.md) · [Integrations](docs/integrations.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [MIT](LICENSE)

**If you could hand this organization one part of your business tomorrow, what would it be?
Which decision would you keep?** [Join the discussion](https://github.com/Danceiny/harness/discussions).
