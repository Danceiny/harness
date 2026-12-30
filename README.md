# harness

[简体中文](README.zh-CN.md)

**Your coding agent says it is done. Is it?**

harness does not let the agent stop until the check passes, holds what cannot be undone until you decide, and keeps the proof. Enforced in Claude Code and Codex; [other agents](#works-with) get less.

![The agent says paying works. harness refuses to let it stop: two taps charge twice. The agent fixes it and the check passes. Then it wants to drop a production table; harness holds the command, the human denies it on a phone, and the task closes.](docs/assets/demo.png)

*The agent is scripted. harness's answers are real, shortened to fit ([how it was made](scripts/demo/record.py)). The phone app is a preview.*

<a name="install"></a>

[Give your agent a task](#the-first-act) · [Mac app](docs/desktop.md#install-on-macos) · [Orca sidebar](orca/README.md) · [Setup guide for your agent](docs/engineering-start.md)

## Core ideas

**You can buy more compute. You can’t buy a 25th hour.**

How much [verified value](docs/economics.md) do you get for an hour of your attention?

What does ByteStyle look like in a persistent engineer’s daily work? Listen to how the engineer reports a problem and challenges a claim. Next time, see whether you still have to ask.

<table>
  <tr>
    <td width="33%" valign="top">
      <a href="docs/principles.md"><img src="docs/assets/core-bytestyle.svg" width="100%" alt="Two engineers compare A and B and keep the case that exposed the difference as a regression test."><br>
      <b>01 · Executable ByteStyle</b></a><br>
      Test competing ideas against real data. Turn counterexamples into tests. Revisit rules the team keeps waiving.
    </td>
    <td width="33%" valign="top">
      <a href="docs/requirements/X1-conclusion-first.md"><img src="docs/assets/core-pyramid.svg" width="100%" alt="A double charge prompts a release hold for the lead and reproduction steps for the engineer."><br>
      <b>02 · Pyramid Principle</b></a><br>
      One double charge, two readers. The lead needs a release decision. The engineer needs steps to reproduce the bug.
    </td>
    <td width="33%" valign="top">
      <a href="docs/integrations.md"><img src="docs/assets/core-mean-review.svg" width="100%" alt="A reviewer questions a successful retry. The ledger reveals two charges. After a fix, replay shows one."><br>
      <b>03 · Mean Review</b></a><br>
      “The retry worked.” “How many charges?” Check the ledger, fix the bug and replay the order. One charge.
    </td>
  </tr>
  <tr>
    <td width="33%" valign="top">
      <a href="docs/record.md"><img src="docs/assets/core-engineer.svg" width="100%" alt="Ada keeps her P5 task and P6 module experience across tools. P7 system experience remains open."><br>
      <b>04 · Persistent Engineer</b></a><br>
      Carry P5 task and P6 module experience across models. See what’s missing for P7 system ownership.
    </td>
    <td width="33%" valign="top">
      <a href="docs/question-distillation/pilot.md"><img src="docs/assets/core-distillation.svg" width="100%" alt="A local replay checks whether a question recurs in later decisions before surfacing a hint."><br>
      <b>05 · Judgment Distillation</b></a><br>
      Check past questions against later decisions. Recurring blind spots can become reminders at the start of a task.
    </td>
    <td width="33%" valign="top">
      <a href="docs/authorization.md"><img src="docs/assets/core-trust.svg" width="100%" alt="After three approvals, routine mail to Ada can pass. Mail to Bob and a release still need approval."><br>
      <b>06 · Progressive Trust</b></a><br>
      Repeated approvals can clear routine messages to Ada. Ask again for Bob. Always ask before publishing.
    </td>
  </tr>
</table>

When a bug crosses team boundaries, engineers can use the [team network](docs/team-network.md) to [ask a downstream team to check a version in a specific environment](docs/project-relations.md). You don’t have to relay messages between chats.

## The first act

Here’s how the payment bug in the demo might play out in a conversation.

> **You** — Add payment retries within three hours. One charge per order. Wait for my approval before releasing.
>
> **Agent** — Hold the release. Two taps produced one charge. What if the payment goes through but the response never arrives? I’ll test that next.
>
> **Agent** — I simulated a lost response. One order, two requests, one charge. Here are the commit, retry log and ledger entries.

Open a fresh chat with the same engineer in the same checkout. Ask “Which case haven’t we tested yet?” [Session handoff](docs/concepts.md#handoff) · [Payment walkthrough](docs/engineering-start.md#payment-walkthrough)

## Works with

New here? On a Mac, open the [desktop app](docs/desktop.md) and choose “See an example.” Or give your agent the [setup guide](docs/engineering-start.md) and ask it to explain any configuration changes before you approve them.

Claude Code and Codex enforce checks. Support varies across [other tools](docs/engineering-start.md#works-with). Harness can only intercept operations it recognizes. [Decisions you keep](docs/authorization.md) · [Security limits](SECURITY.md) · [Android preview](docs/android.md)

<a name="where-this-is-going"></a>

## How much work can you trust an agent to own?

<a name="what-runs-today-vs-what-we-are-building"></a>

Today, harness helps you delegate engineering work. Our longer-term goal is for the same team to find customers, sell the product and learn from their feedback.

[What works today](docs/company-loop.md#what-runs-today-vs-what-we-are-building) · [From an engineering team to a company](docs/company-loop.md) · [Roadmap](docs/design-brief.md#roadmap)

[Delegation](docs/context.md) · [Documentation](docs/README.md) · [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [MIT](LICENSE)
