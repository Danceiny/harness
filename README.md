# harness

**Give me an idea. I'll help you build it, find customers, sell it, and improve it.**

[简体中文](README.zh-CN.md) · [Career ladder](#when-would-you-promote-an-ai-engineer) · [Architecture](#from-one-engineer-to-a-company) · [Roadmap](https://github.com/Danceiny/harness/issues/14) · [Technical docs](docs/README.md)

We're trying an experiment. Can an AI grow from handling one small task to leading an engineering team?

At first you give a new engineer a ticket. Later you trust them with a module. Eventually you tell
them what the company needs to accomplish. They figure out which problem to solve, bring the
right people together and involve you while there's still time to change course.

**Each promotion changes how much responsibility you're willing to hand over.**

That progression is the design behind harness.

## When would you promote an AI engineer?

Models and coding agents keep getting better at working independently. Two moments still
make working together awkward.

Sometimes you want to step in and can't. You just learned something important from a customer.
Several agents are working in parallel against yesterday's plan. You said it once. Who heard
you? Whose plan changed?

Sometimes you expect a call that never comes. To hit a deadline, one team quietly changes a
contract another team depends on. By the time you see the result, the decision you most wanted
to be part of has already been made.

An experienced engineer knows when to keep going, when to bring in a peer and when to escalate.
They also know what to find out *before* they interrupt you.

We borrowed a career ladder from large engineering teams. The same problem looks different at
each level of responsibility.

| Scope | What you entrust to the engineer | The question they should ask |
| --- | --- | --- |
| P5 · Task | Resolve a specific problem | How will we know this is done? |
| P6 · Module | Maintain a capability over time | Why does this class of problem keep coming back? |
| P7 · System | Own the outcome of a whole service | Did the local fix improve anything for the user? |
| P8 · Cross-team | Coordinate a result across teams | Who relies on this contract? Who can change it? |
| P9 · Platform | Decide which capabilities the organization should share | Which recurring problem could we solve once for everyone? |

Today, these levels describe the [scope of ownership a task requires](docs/org-layers.md).
Counting repositories won't tell you who owns a decision. We're still working on how an agent
can recognize when a problem exceeds its mandate and proactively bring in the right person.

## How people step in and engineers reach out

A person should be able to change direction after delegating. An engineer should be able to ask
for a decision before the window to make it closes. Here's the standard we're aiming for.

**You reach the team.** You say, “Keep existing customers running this week. The new feature
can wait.” You should be able to see which commitments that affects, who adjusted their plan
and what can still go ahead. The decision should follow the work across sessions and models.

**An engineer reaches you.** A useful escalation gives you enough context to decide.

> Two teams still use the old API. Switching today would hit our release date and break their
> integrations. I recommend keeping both versions for two weeks. We can start the migration now.
> Are you willing to cover the extra maintenance for those two weeks?

**Engineers reach each other.** If a peer knows which versions are still in use, ask them
directly. The person responsible for the outcome shouldn't have to relay every message.

You can buy more tokens. You can't buy a twenty-fifth hour. We'd spend more compute on
investigation, comparison and coordination to give people time for the choices that matter.

## From one engineer to a company

Once an engineer can deliver work independently, what would you trust the team to do next?

Perhaps to decide **what's worth building**.

That takes two kinds of work. **Seller** learns how customers work and what they'd pay for.
**Builder** turns an idea into something a customer can try. Watching someone use it can
change both teams' minds.

```mermaid
flowchart TD
    F["Founder · Goals, budget and authority"]
    S["Seller · Understand customers and find a market"]
    B["Builder · Organize and deliver the work"]
    C["Customers · Try, buy, return or leave"]
    F --> S
    F --> B
    S -->|Problem worth solving| B
    B -->|Working product| C
    C -->|Behavior and feedback| S
    S -->|Market experiments| R["RSI · Improve how both teams work"]
    B -->|Delivery experience| R
    R -.->|Positioning and reach| S
    R -.->|Coordination and delivery| B
```

Seller also has a job as an educator. Take our own market. At first a team might just want
its coding agent to stop asking for nudges. With ten agents running, the team starts asking
who owns the result. Then the annual bill comes in, and a harder question follows.

**After a year of spending tokens, what would the company keep if it switched models and tools?**

Helping a team answer that question has value in its own right. Whether they need harness
depends on what changes in their day-to-day work.

So [we're our first customer](https://github.com/Danceiny/harness/issues/14). Even this README
is a market experiment. If readers can't explain what we do, we should change the story.
If they understand it but can't delegate their first task, we should change the product.
If they try it once and leave, we need to ask whether we chose the right problem.

## What makes the next token more useful?

From day one, our plan is to invest in recursive self-improvement (RSI) alongside human
development. It's an ongoing line of work. Whether it deserves a department of its own
depends on the company.

Suppose a lead corrects a mistake this week. Next week, give a different engineer a similar
problem they've never seen. Can they handle it independently? When an exception comes up,
do they still know whom to ask? Both answers matter if we want a correction to outlast a chat.

Seller learns the same way. Developers, founders and budget owners may respond to different
stories. Keep track of which promise got which audience to try the product, what brought them
back and which feedback [actually changed the roadmap](https://github.com/Danceiny/harness/issues/38).

These are the four investments we're making in our own team.

| Workstream | What should survive a change of tools |
| --- | --- |
| **Storyteller & Seller** | Customer knowledge, positioning experiments and reasons people bought or walked away |
| **Organization** | Responsibilities, decision rights, working relationships and handoffs |
| **Ecosystem** | The ability to adopt better tools and the evidence to retire old implementations |
| **RSI** | Methods that hold up on fresh work, including better ways to improve those methods |

Our [initial budget](https://github.com/Danceiny/harness/issues/14) puts half our tokens toward RSI.
That's a bet on our own project. If every round takes more human supervision or only helps on
familiar problems, we'll need to change where we invest.

## What you can use today

**The engineering layer is available today.** harness works alongside existing coding agents.
Each engineer has an identity, permissions and memory. One task can span several repositories
in a workspace. A [subtask](docs/task-lineage.md) can run in another session and bring its
conclusions back to the parent. Engineers on the same machine can share a team board, ask
each other questions and transfer work.

We're still exploring how to configure a team around a company's constraints, recognize
decisions that need escalation and bring customer feedback into product development.
How we run this project will be the first test of the promise at the top of the page.

[Engineering setup](docs/engineering-start.md) · [Team coordination](docs/org-layers.md) · [Org design](docs/org.md) · [Integrations](docs/integrations.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [MIT](LICENSE)

**Think of the last time you trusted a colleague with a bigger responsibility. What did they do
to earn it?** [Join the discussion](https://github.com/Danceiny/harness/discussions). Would you
apply the same standard to an AI engineer?
