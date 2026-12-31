# harness

[简体中文](README.zh-CN.md)

**Your coding agent says it is done. Is it?**

harness does not let the agent stop until the check passes, holds what cannot be undone until you decide, and keeps the proof. Enforced in Claude Code and Codex; [other agents](#works-with) get less.

![The agent says paying works. harness refuses to let it stop: two taps charge twice. The agent fixes it and the check passes. Then it wants to drop a production table; harness holds the command, the human denies it on a phone, and the task closes.](docs/assets/demo.png)

*The agent is scripted. harness's answers are real, shortened to fit ([how it was made](scripts/demo/record.py)). The phone app is a preview.*

## Core ideas

**You can buy more compute. You can’t buy a 25th hour.**

How much verified value do you get for each hour of your attention? That’s the [north star for harness](docs/economics.md).

A persistent engineer puts ByteStyle into practice by leading with the conclusion and challenging assumptions in review. Each assignment is a chance to sharpen judgment and earn trust.

<table>
  <tr>
    <td width="33%" valign="top">
      <a href="docs/principles.md"><img src="docs/assets/core-bytestyle.svg" width="100%" alt="Two engineers compare A and B and keep the case that exposed the difference as a regression test."><br>
      <b>01 · Executable ByteStyle</b></a><br>
      Invite competing approaches. Test them against real outcomes. Turn lessons into checks, and revisit rules the team keeps waiving.
    </td>
    <td width="33%" valign="top">
      <a href="docs/requirements/X1-conclusion-first.md"><img src="docs/assets/core-pyramid.svg" width="100%" alt="A double charge prompts a release hold for the lead and reproduction steps for the engineer."><br>
      <b>02 · Pyramid Principle</b></a><br>
      Lead with the conclusion, then the reasons and evidence. From one record, a lead sees the decision and an engineer sees how to reproduce the issue.
    </td>
    <td width="33%" valign="top">
      <a href="docs/integrations.md"><img src="docs/assets/core-mean-review.svg" width="100%" alt="A reviewer questions a successful retry. The ledger reveals two charges. After a fix, replay shows one."><br>
      <b>03 · Mean Review</b></a><br>
      Challenge assumptions on both sides. Each exchange should uncover a fact and move the work forward. Fix and retest a mistake, or show why the original judgment holds.
    </td>
  </tr>
  <tr>
    <td width="33%" valign="top">
      <a href="docs/record.md"><img src="docs/assets/core-engineer.svg" width="100%" alt="Ada keeps her P5 task and P6 module experience across tools. P7 system experience remains open."><br>
      <b>04 · Persistent Engineer</b></a><br>
      Switch models without losing the engineer’s track record. Compare past work with the scope of the next level, from a single task to a whole system.
    </td>
    <td width="33%" valign="top">
      <a href="docs/question-distillation/pilot.md"><img src="docs/assets/core-distillation.svg" width="100%" alt="A local replay checks whether a question recurs in later decisions before surfacing a hint."><br>
      <b>05 · Judgment Distillation</b></a><br>
      Your recurring questions can reveal blind spots. Harness checks earlier patterns against later decisions before suggesting what to look for next time.
    </td>
    <td width="33%" valign="top">
      <a href="docs/authorization.md"><img src="docs/assets/core-trust.svg" width="100%" alt="After three approvals, routine mail to Ada can pass. Mail to Bob and a release still need approval."><br>
      <b>06 · Progressive Trust</b></a><br>
      Repeated approvals can clear routine messages to one recipient. A new recipient needs a new decision. Red lines always require approval.
    </td>
  </tr>
</table>

Claude Code and Codex share [memories and lessons](docs/concepts.md#memory-and-lessons) on the same machine. To sync over your local network, [pair your machines](docs/concepts.md#your-own-machines) and have your agent [start the sync](docs/engineering-start.md#coordinate-across-teams). Use the [team network](docs/team-network.md) to exchange messages or [ask a downstream team](docs/project-relations.md) to check a specific version in a given environment.

<a name="install"></a>

## The first act

Choose “See an example” in the [Mac app](docs/desktop.md#install-on-macos) or open the [Orca sidebar](orca/README.md). To connect your own project, give your agent the [setup guide](docs/engineering-start.md) and ask it to explain any configuration changes before you approve them.

Try a [session handoff](docs/concepts.md#handoff). Open a fresh chat with the same engineer in the same checkout. Without pasting the old conversation, ask “Which acceptance check is still open from last time? Show me the evidence.”

## Where this is going

- **Vision:** Turn ideas into self-improving businesses.
- **Promise:** Give me an idea. I'll help you build it, find customers, sell it, and improve it.
- **Mechanism:** Invest tokens. Accumulate capabilities. Compound returns.

<a name="what-runs-today-vs-what-we-are-building"></a>

What you install today (0.2) is the first working seat of that system: a named engineer that runs alongside your coding
agent. [What runs today and what does not](docs/company-loop.md#what-runs-today-vs-what-we-are-building) is kept apart.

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
attention**. Only the first two scale cleanly with money. In [docs/economics.md](docs/economics.md)
we split the bill into four cost ledgers by *who pays* — **session tax** (the running agent),
**maintenance tax** (every future session), **human attention cost** (the owner at the desk), and
**coordination cost** (waiting on other people or external systems). Trading cheap tokens for lower
human attention is a good trade; hiding a bad check so a customer finds it later is not.

Our north star metric is **Verified Value per Human Attention Hour**: how much checked, usable output
a company produces for every hour a human spends directing, reviewing, or correcting it.

[From an engineering team to a company](docs/company-loop.md) · [Delegation](docs/context.md) · [Roadmap](docs/design-brief.md#roadmap)

## Works with

Claude Code and Codex enforce checks. Harness can only intercept operations it recognizes. [Tool support and limits](docs/engineering-start.md#works-with) · [Payment walkthrough](docs/engineering-start.md#payment-walkthrough) · [Android preview](docs/android.md) · [Security limits](SECURITY.md)

[Documentation](docs/README.md) · [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [MIT](LICENSE)
