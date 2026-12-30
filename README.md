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

Claude Code and Codex share [memories and lessons](docs/concepts.md#memory-and-lessons) on the same machine. To sync over your local network, [pair your machines](docs/concepts.md#your-own-machines) and run `harness peer serve`. Use the [team network](docs/team-network.md) to exchange messages or [ask a downstream team](docs/project-relations.md) to check a specific version in a given environment.

## Quick start

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

One static binary for macOS and Linux. Nothing runs in the background unless you start it; no database, no account. [What the installer does, and other ways](#install).

**Look before you install.** From a checkout, `sh orca/handoff.sh --try` replays a payment bug with the real CLI in a temporary folder; without an installed CLI it downloads a verified demo release. No model and no account needed.

**Prefer a window?** [Install Harness Desktop v0.0.1 on macOS](docs/desktop.md#install-on-macos) to manage projects, tasks and the team blackboard. The [Orca sidebar](orca/README.md) opens the same workbench. The [Android app](docs/android.md) is in preview.

[The first act](#the-first-act) · [Where this is going](#where-this-is-going) · [Today vs. roadmap](#what-runs-today-vs-what-we-are-building) · [Install](#install) · [Works with](#works-with) · [Docs](docs/README.md)

## The first act

Today the work is a coding task. You give the goal and the boundaries you will not give away. harness turns the rest into a
contract, evidence bound to a commit, and a handoff the next session can open.

A customer taps Pay twice. You say one sentence:

> Add a retry to the payment client. Due in 3 hours. The same order must not be charged twice.

The seat writes what "done" means in a form a machine can check. Retry tests have to pass, and
idempotency has to be reviewed: a green unit test does not prove that a payment which succeeded
before a response timeout will not charge twice.

This walkthrough assumes an adopted repository, an active stop hook, and a `make test-retry`
target. Substitute your own verify command. The transcript is the shape of the run.

```text
you     Add a retry to the payment client. Due in 3 hours.
        The same order must not be charged twice.
agent   harness task new "Add retry to the payment client" --due 3h \
            --dod "The same order is not charged twice" \
            --check "Retry tests pass :: make test-retry"
        ...works...
agent   (tries to stop)
harness Do not stop here. Task T-…-add-retry is not done — due in 2h10m [sprint].
        - D2 Retry tests pass — exit 1 — `make test-retry` … FAILED test_backoff
agent   ...fixes it, commits, pushes...
agent   harness done --summary "Payment client retries three times; one order, one charge"
harness DONE T-…-add-retry @4c7c19e374a1 — Payment client retries three times; one order, one charge
          evidence: E-20260301-9d8892
```

You review the record:

| Review question | Command |
|---|---|
| What is open or waiting on me? | `harness brief` |
| Which acceptance items still fail? | `harness dod check` |
| What ran, and on which commit? | `harness evidence show E-20260301-9d8892` (use your run's ID) |

When the agent reaches for an action that cannot be undone, the seat stops and waits for you:

```text
agent   git push --force origin main
harness Not run: this cannot be undone — force-pushing a protected branch rewrites history other people build on.
        Request R-20260301-a1b2c3 (scenario data-loss, scope protected-branch:main) is on a red line.
agent   harness auth plan R-20260301-a1b2c3 --impact "two commits leave main" --rollback "push 4f1c2aa back"
you     approve R-20260301-a1b2c3 main
```

Close the session. Open another with the same engineer in the same checkout and ask what is still
open, and what would prove it done. `harness brief` answers from the handoff, without a pasted
copy of the first chat.

That is **Build it**: one idea became checked work a human can accept, and the next session can
continue it. **Find customers**, **Sell it**, and **Improve it** stay on the
[roadmap](#what-runs-today-vs-what-we-are-building). To put this seat on your repository, start at
[Install](#install), then:

```sh
cd your-repository
harness init                      # detects your verify command (make verify, npm test, cargo test, ...)
git add .harness && git commit -m "adopt harness"
```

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
attention**. Only the first two scale cleanly with money. In [docs/economics.md](docs/economics.md)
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
the unfinished work, and the exact boundary of its authority ([docs/org.md](docs/org.md),
[docs/principles.md](docs/principles.md)).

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
  evidence is retained for at least 100 days. → [docs/concepts.md](docs/concepts.md)
- **Reversibility-based authorization.** One question: *can this be undone?* Undoable actions run
  silently. Irreversible actions, and changes to what other people use, map to eight scenarios (`money`,
  `external-message`, `data-loss`, `exposure`, `publish`, `access`, `shared-change`, `owner-decision`) and wait for human approval. Agent process trees cannot
  approve their own requests. Three consecutive approvals for the same scoped action in the same
  project become a revocable standing grant; money, data loss, exposure, publishing and access ask every time. → [docs/authorization.md](docs/authorization.md)
- **Clock & portable handoff.** Deadlines pick a time mode (`blitz`, `sprint`, `standard`, `deep`)
  that guides parallelism, check depth, and approval wait budgets. `harness checkpoint` writes state,
  decisions, and next steps into `HANDOFF.md`, so work moves across sessions, models, tools, and
  machines without re-briefing.
- **Model tiers & front desk.** Roles map to model tiers in config; `harness delegate` sends bounded
  work orders to a fast tier and keeps outputs as claims to check, not proof. `harness drive` holds
  headless agents on a task when a tool has no stop hook. Human messages are logged and triaged; an
  agent cannot pause or cancel a task on its own.
- **Multi-repo, subtasks & P5–P10 ownership.** A task can span multiple repositories, fork
  [subtasks](docs/task-lineage.md) that write findings back to the parent, record its ownership layer
  (`--layer` P5–P10, [docs/org-layers.md](docs/org-layers.md)), and enforce multi-owner directory gates.
  Multiple engineers on one machine share a read-only team board (`harness board --team`), send peer
  asks (`harness ask send --channel engineer`), inspect peer evidence by ID, and transfer open tasks
  (`harness task transfer`). Task records live only in the engineer home (never committed);
  `harness task export` / `harness task import` move a task, its handoff and the evidence it cites
  between machines or engineers as a SHA-256-bound portable bundle.
- **Economics & RSI foundation.** `harness economics score` evaluates four reward indicators per task
  or per ownership layer (`--layer`). Repeated mistakes promote into checks (`harness lesson promote`),
  and `harness evolve` / `harness rsi` gate candidate changes with evidence, ΔScore checks, and
  worktree rollback verification ([docs/rsi-adapter.md](docs/rsi-adapter.md)).
- **On-demand method.** One-page engineering playbooks loaded via `harness playbook` instead of
  bloating every prompt. → [docs/methodology.md](docs/methodology.md)

**In progress (roadmap, not commands you install today):**

- [Put project rules first at intake (ORG-X0)](docs/design-brief.md#org-x0-put-project-rules-first-at-intake)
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

## Install

**Orca** · [Install the full CLI from the Harness sidebar](orca/README.md). Use the same engineer, task history and checks across agents.

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

This downloads and checksum-verifies the binary for your platform (Apple Silicon or Intel Mac,
x86_64 or arm64 Linux), links `~/.local/bin/harness`, creates an engineer home, wires detected agent
tools, and runs `harness doctor`. It also counts the past sessions your agent tools still hold:
`harness session import` brings them in, to find and resume (→ [past sessions](docs/sessions.md)).

**Try a handoff in two sessions.** In your repository, run `harness init`, restart your agent app and open a new session.

1. Ask “Find one missing test. Create a Harness task and show me its ID and acceptance criteria before editing.”
2. Open another session in the same checkout with the same engineer. Ask “What task did I leave open, and what would prove it done?” Don't paste the first chat.
3. Compare the ID and criteria with `harness brief`. If they are missing, check the first session's tool history for task creation and run `harness doctor`.

The Claude Code plugin needs the CLI. If you installed only the plugin, use the installer above with `--no-integrate` to avoid duplicate hooks.

To wire only specific tools:

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh -s -- \
  --name "Ada" --role "backend engineer" --agents claude,codex
```

The commands above need no Rust. With Rust 1.85+ installed, you can build from source instead:

```sh
git clone https://github.com/Danceiny/harness.git && ./harness/install.sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh -s -- --source
```

A release keeps itself current while you use it: in the background, checksum-verified, with a few lines on
what changed and `harness self rollback` to go back (→ [updates](docs/updates.md)). A harness up to 0.2.7 cannot
yet: run the installer once more.

### Uninstall

Preview with `harness uninstall --dry-run`. **`harness uninstall` deletes all engineers' data in the
selected machine home**, including tasks, approvals, evidence and memory. Check the path before
confirming. Use `harness uninstall --keep-data` for development or reinstallation. The legacy
`~/.local/share/harness/install.sh --uninstall` still keeps data and requires a human channel.

Both modes remove the installed command, owned services and user integrations. In-place builds stay
in the checkout. Registered repositories stay unchanged unless you add `--projects` to remove managed
wiring. Review the resulting Git changes yourself. Use `--yes` for unattended scripts. Agent shells
cannot uninstall, even with that flag.

Full removal checks resource leases first. Resolve active resources, unsafe paths or uncommitted
work reported by the preview before retrying. A failure returns a nonzero status. After a partial
failure, fix the reported problem and rerun the same command. Unrelated files are kept.

Claude Code also supports installing the hooks and skill as a plugin (install the binary first with
`--no-integrate` so hooks are not wired twice):

```text
/plugin install harness --marketplace Danceiny/harness
```

**State layout.** An engineer is a directory under `~/.harness` (override with `HARNESS_HOME`):
identity, policy, grants, memory, lessons, evidence. Add a second engineer on the same machine with
`harness engineer add`, or isolate with a separate `HARNESS_HOME`. A repository's contract lives in
`.harness/project.toml` — a repo can make an engineer stricter, never grant itself authority, and
loosening the contract waits for human approval.

More setup detail: [docs/engineering-start.md](docs/engineering-start.md) ·
[docs/configuration.md](docs/configuration.md) · [docs/cli.md](docs/cli.md).
Every page in `docs/` is available in English and Simplified Chinese: the index with both editions is
[docs/README.md](docs/README.md) · [docs/README.zh-CN.md](docs/README.zh-CN.md).

## Works with

| Tool | Level | What is installed |
|---|---|---|
| Claude Code | enforced | Hooks (brief, message log, auth gate, stop gate, compaction, transcript), skill, contract; also a plugin. `harness doctor` reports `disableAllHooks: true` when it can read that key |
| Codex CLI | enforced | The same hooks through `hooks.json`, skill, contract |
| ZCode | documented | Five of its seven hook events (brief, prompt, auth gate, progress, stop; a stop is refused at most three times per turn), skill, contract. No live ZCode session was re-run here. Uninstall restores `hooks.enabled` |
| Qoder · MiniMax Code · any `AGENTS.md` reader | contract | Skill and contract; `harness drive` holds the loop |
| Gemini CLI · OpenCode · GitHub Copilot · Grok Build · Antigravity CLI · CodeBuddy CLI | experimental | Named on `harness integrate --list`. Gemini, OpenCode, Copilot and Antigravity use a borrowed adapter when one is on PATH. Grok Build and CodeBuddy get hooks from their published contracts. None is enforced: no live gate has been recorded here for these six |
| Other CC Switch tools (Kimi Code, Hermes, …) | contract | Listed by `harness integrate --list`; see [capability matrix](docs/ecosystem-capability-matrix.md). None raised to enforced without a live gate |
| dsh | contract | `AGENTS.md` and shared skills root; upstream hook bridges exist and are not wired here yet; `harness drive` holds the loop |
| LoopX | bridge | A task becomes a todo whose completion is validated by its Definition of Done |
| OpenViking | bridge | Semantic recall in the brief (once per session start, ≤500 ms after the local memories) and in search; round-trip live check; facts and closed tasks committed as sessions. Stand-in verified; no live server run yet |
| Orca · CC Switch | coexist | Automatic setup leaves their hooks and files untouched. The [Orca sidebar](orca/README.md) is optional. |
| Key | channel | Approval requests and stalls reach you in chat |

Integration levels are stated plainly: **enforced** means exercised end to end, **documented** means
built to the tool's published hook spec, **contract** means instructions nothing enforces. Details
and test records: [docs/integrations.md](docs/integrations.md), or run `harness integrate --list`.

## Design constraints

- **Files, not a service.** Readable, diffable, movable with `git` or `rsync`.
- **Fail open, enforce late.** Hooks never break a non-harness repository; enforcement fires at the
  two moments that matter — before an irreversible call and at stop.
- **Human authority stays unreachable to agents.** Approvals, grants, policy edits, and contract
  relaxations are refused inside agent process trees by construction.
- **Proportionate verification.** Narrow checks while iterating, full gate once, receipts cached on
  an unchanged tree.
- **Budgeted always-on text & Day-1 leanness.** What loads into every session is size-capped and
  tested; craft lives in on-demand playbooks, and `harness retro --hygiene` audits maintenance tax
  and process theater so the harness never becomes bureaucracy.
- **Honest boundaries & high bar.** Integration levels, waivers, and skips are printed, not hidden;
  conclusions are linted against hedging, and high-layer work (`P7`–`P10` / `2-2`–`4-1`) can enforce
  independent counterexample review (`harness interrogate`).

Implementation rationale: [docs/architecture.md](docs/architecture.md) ·
[docs/principles.md](docs/principles.md) · [docs/design-brief.md](docs/design-brief.md) ·
[examples/](examples/README.md).

## Status and license

**0.2** — the engineering kernel is covered by 900+ tests: unit tests, a golden corpus of recorded
sessions replayed through the real binary, and doc tests that verify every CLI command, flag, and
link against the binary itself. CI runs the suite and real installer tests (release download, source
build, uninstall) on Linux on every push; tests pass on macOS and Linux. Windows is not supported.

Threat model: [SECURITY.md](SECURITY.md) · [简体中文](SECURITY.zh-CN.md) — `harness` restrains an over-eager agent, not a hostile
one. Contributions welcome ([CONTRIBUTING.md](CONTRIBUTING.md) · [简体中文](CONTRIBUTING.zh-CN.md)); `make verify` is the gate.

For material measurements, put [Before / After](docs/fundamentals.md#a-claim-of-speed) in the PR with `harness report --pr` — a table, one metric a row — and link it from handoffs and release notes.
[Changelog](CHANGELOG.md) · [简体中文](CHANGELOG.zh-CN.md) · Licensed under [MIT](LICENSE).
