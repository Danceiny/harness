# harness

**Give me an idea. I'll help you build it, find customers, sell it, and improve it.**

[简体中文](README.zh-CN.md) · [Install](#install) · [Sixty seconds](#sixty-seconds) · [Works with](#works-with) · [Documentation](docs/README.md) · [Changelog](CHANGELOG.md)

Installing harness today gets you the first part of that: a named engineer that carries a coding
task to a finish line you can check.

Two coding agents worked overnight. Which tests ran on the commit you're about to ship?
If another agent takes over, how will it know what still needs your judgment?

`harness` is a CLI that works alongside your coding agent. Set **acceptance criteria** for a task,
inspect the command, result and commit behind each check, and pick up unfinished work from a
**handoff**. You can review the decisions that matter without reconstructing a chat.

One binary runs on macOS and Linux. State lives in plain files. No daemon or separate account is
required. Check the [integration levels](docs/integrations.md) to see what your tool can enforce.

Finding customers, selling, and improving the way the company works are the rest of the same job.
Engineering is the part that already runs. The longer shape is in [From a task to a company](#from-a-task-to-a-company).

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

The installer downloads and verifies the release for your machine (Apple Silicon or Intel Mac,
x86_64 or arm64 Linux), links `~/.local/bin/harness`, creates an engineer home, configures detected
agent tools and runs `harness doctor`.

To limit which tools the installer configures, name them explicitly.

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh -s -- \
  --name "Ada" --role "backend engineer" --agents claude,codex
```

With the Rust toolchain (1.85 or later) the binary can be built from source instead — from a checkout (a
clone, or a submodule of your repository), or through the same one-liner:

```sh
git clone https://github.com/Danceiny/harness.git && ./harness/install.sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh -s -- --source
```

To update, run the installer again. To take it out, run `~/.local/share/harness/install.sh --uninstall`
from your own terminal: the agent tools are restored — the files harness touched, byte for byte when nothing
else changed them — and the command and the binary go; the engineer home stays. `install.sh --help` lists
every option.

Claude Code can also take it as a plugin, which brings the hooks and the skill. The plugin ships no binary:
run the installer first, with `--no-integrate` so Claude Code is not wired twice.

```text
/plugin install harness --marketplace Danceiny/harness
```

More setup detail: [Engineering setup](docs/engineering-start.md).

## Sixty seconds

```sh
cd your-repository
harness init                      # finds your verification command (make verify, npm test, cargo test, ...)
git add .harness && git commit -m "adopt harness"
```

Start your agent in that repository. This example assumes an active stop hook and a project
with a `make test-retry` target. Substitute your own test command.

```text
you     Add a retry to the payment client. Due in 3 hours.
agent   harness task new "Add retry to the payment client" --due 3h \
            --dod "Idempotency reviewed" --check "Retry tests pass :: make test-retry"
        ...works...
agent   (tries to stop)
harness Do not stop here. Task T-…-add-retry is not done — due in 2h10m [sprint].
        - D2 Retry tests pass — exit 1 — `make test-retry` … FAILED test_backoff
agent   ...fixes it, commits, pushes...
agent   harness done --summary "Payment client retries three times, idempotently"
harness DONE T-…-add-retry @4c7c19e374a1 — Payment client retries three times, idempotently
          evidence: E-20260301-9d8892
```

**Could a retry charge someone twice?** Check whether the tests cover a payment that succeeds
but times out before the response arrives. The example tracks idempotency review separately.

| Review question | Run in the repository |
|---|---|
| What is open or waiting for me? | `harness brief` |
| Which acceptance criteria still fail? | `harness dod check` |
| What ran and on which commit? | `harness evidence show E-20260301-9d8892` (use the ID from your run) |

If the agent reaches for something that cannot be undone, it is stopped and you are asked:

```text
agent   git push --force origin main
harness Not run: this cannot be undone — force-pushing a protected branch rewrites history other people build on.
        Request R-20260301-a1b2c3 (scenario data-loss, scope protected-branch:main) is waiting for the human.
you     approve R-20260301-a1b2c3
```

## What it changes

| Without it | With harness |
|---|---|
| "Done!" is a sentence | Done is `harness done`: every acceptance item passed on this commit, with evidence ids |
| The agent stops and waits for a nudge | On tools with an active stop hook, the hook refuses to end the turn while the task has open items |
| Either constant permission prompts or none | Undoable actions run; irreversible ones ask once per scenario, and three approvals in a row make it standing |
| Context is gone after a restart or a compaction | A per-task handoff, committed with the code, with workspace-relative references |
| The flagship model does everything | The flagship thinks; a fast, cheap tier does the bounded work as work orders |
| Your message scrolls away | Every message is logged and must be triaged: a task, a change, a decision, feedback |
| An hour and a week are worked the same way | Time modes change parallelism, depth of verification and how long to wait for you |
| Test runs vanish; scratch data piles up | Every verification is kept at least 90 days; what a task starts is leased and given back |

## From a task to a company

A runtime such as Claude Code, Codex or dsh lets a model call tools. A workbench such as Orca runs
several agents at once. After the session ends, the next person still needs the identity, the
authority, the evidence and the unfinished work. That remainder is what harness keeps.

Add more agents and the founder can end up managing all of them: splitting every goal, chasing
every update, reading every diff. More tokens do not give the founder another hour. Spend them on
the checking and coordination, and leave the person with the decisions that need a person.

Two kinds of work sit on either side of that:

**Seller** finds out what is worth building. Who the customer is, what they already live with,
which sentence they understand, where they actually show up, and why they try, pay, or leave.

**Builder** turns that judgment into something a customer can use, and leaves evidence of what
works and what is still open.

Before the next piece of work starts, look at what customers actually did. If people understand
the demo and cannot get started, the product needs work. If they like the product and the person
who holds the budget cannot say what it paid back, the offer needs work.

None of Seller is a command you install today. What runs today is the engineering seat: a
Definition of Done, evidence, authorization, a clock and a handoff. Assembling a team from a
company's constraints, and letting customer response change the next build, are on the
[roadmap](https://github.com/Danceiny/harness/issues/14). After a year of token spend, the test is
simple: change the model, and see whether the responsibilities, the decisions and the corrections
are still there. The staff model is written up in [Org](docs/org.md). The cost model is in
[Economics](docs/economics.md).

## The pieces

**Definition of Done.** Every task carries generic items (acceptance stated, messages triaged, handoff
current, verification passes, committed, pushed, nothing left running) plus its own, defined when the task is
created and changed when the scope changes. An item is decided by a command, an attestation with evidence,
or a waiver with a reason — never by assertion. A passed command is not re-run on an unchanged tree, so
checking often is cheap. → [docs/concepts.md](docs/concepts.md)

**Authorization.** One question: *can this be undone?* If yes, the agent acts. If no, the action belongs to a
scenario — `money`, `external-message`, `data-loss`, `exposure`, `publish`, `owner-decision` — and needs your
yes. You answer in the chat or a terminal; the agent cannot answer for you, not even through a terminal it
makes itself. Three approvals in a row for the same thing in the same project — the same command, or for a
message the same recipient — become a standing grant you can revoke; how wide "the same" is, per rule, is
yours to say. Scenarios, thresholds and tripwires are tuned in one file.
→ [docs/authorization.md](docs/authorization.md)

**The clock.** Each task has a deadline, and the time left selects a mode — blitz (≤ 1 h), sprint (≤ 4 h),
standard (≤ 24 h), deep (longer) — that tells the agent how much to parallelise, how deeply to verify and how
long to wait for an approval before taking the undoable route. Every message you send carries the current
time, so the agent always knows how long it has been.

**Handoff.** `harness checkpoint -m "…"` writes state, decisions and next steps into the task's handoff.
It lives in `.harness/tasks/<id>/` and is committed with the code, so work moves between sessions, models,
agent tools and machines without a briefing.

**Model tiers.** Roles map to tiers and tiers to any agent CLI and model, all in configuration.
`harness delegate --role coder "<instruction>"` sends one bounded work order to the fast tier and keeps what
came back as evidence — a claim to check, not a proof. `harness drive` holds a headless agent on a task until
it is done, for tools that have no stop hook.

**Front desk.** You talk in one session; the work is many tasks. Each of your messages is logged and
triaged — new work becomes a task, a change of mind changes the task's definition, feedback becomes memory —
and `harness board` shows everything open by priority (urgent × important). A task is put down only on your
word: the agent cannot pause or cancel its way out of one.

**Evidence and environment.** `harness verify` and `harness prove -- <command>` record command, exit code,
full output and commit. `harness x <operation>` runs your organization's operations the same way, behind
authorization. `harness lease add` registers what a task starts; `harness gc` stops and removes it.

**Memory.** Facts, feedback and references survive sessions (`harness memory add`). A mistake is a lesson; the
second time it happens it becomes a check every task must pass (`harness lesson promote`).

**Method.** Fifteen one-page playbooks — priority, business and technical architecture, call chains, timeline
and root cause, testing, coding, long-term thinking, and more — loaded on demand with `harness playbook`.
→ [docs/methodology.md](docs/methodology.md)

Every command, with recipes: [docs/cli.md](docs/cli.md). Files to copy from: [examples/](examples/README.md).

## Works with

| Tool | Level | What is installed |
|---|---|---|
| Claude Code | enforced | Hooks (brief, message log, authorization gate, stop gate, compaction, transcript), skill, contract; also a plugin |
| Codex CLI | documented | The same hooks through `hooks.json`, skill, contract |
| ZCode · Qoder · MiniMax Code · any `AGENTS.md` reader | contract | Skill and contract; `harness drive` holds the loop |
| Other CC Switch tools (Grok Build, Kimi Code, Hermes, …) | contract or experimental | Named on `harness integrate --list`; see [the capability matrix](docs/ecosystem-capability-matrix.md). None raised to enforced without a live gate |
| dsh | contract | `AGENTS.md` and the shared skills root; Claude/Codex hook bridges exist upstream and are not wired here yet; `harness drive` holds the loop |
| LoopX | bridge | A task becomes a todo whose completion is validated by the task's Definition of Done |
| OpenViking | bridge | Semantic recall in the brief and in search; facts and closed tasks are committed as sessions |
| Orca · CC Switch | coexist | Nothing to install; their hooks and files are left untouched |
| Key | channel | Approval requests and stalls reach you in your chat |

Levels are stated, not implied: *enforced* means exercised end to end, *documented* means built to the
tool's published contract, *contract* means instructions that nothing enforces. What was verified, and how,
is in [docs/integrations.md](docs/integrations.md). `harness integrate --list` shows the same on your machine.

## One home, one engineer

An engineer is a directory (`~/.harness` by default): identity, policy, standing grants, memory, lessons,
evidence. Install harness on two servers and you have two engineers with their own roles and memories.

One engineer per OS user works out of the box. A second engineer under the same OS user needs its own
`HARNESS_HOME`, set in the environment its agent tools are started from: the hooks name no engineer, so they
inherit whichever `HARNESS_HOME` the agent tool has, and without one they belong to `~/.harness`.

```sh
HARNESS_HOME=~/.harness-sre harness setup --name "Grace" --role "SRE" --focus "linux,observability"
HARNESS_HOME=~/.harness-sre claude      # Grace's sessions; started without it, they are ~/.harness's
```

A repository's contract lives in `.harness/project.toml` — what "verified" means there, extra Definition-of-Done
items, operations, project tripwires. A project can make an engineer stricter; it can never grant itself
authority, and a change that loosens the contract waits for your yes. → [docs/configuration.md](docs/configuration.md)

## Design principles

1. **Files, not a service.** Everything is readable, diffable and movable. Nothing to keep running.
2. **Fail open, enforce late.** A hook never breaks the agent; a repository that has not run `harness init`
   never notices harness. Enforcement happens at the two moments that matter: the stop and the irreversible call.
3. **The human's authority is not reachable by the agent.** Approvals, grants, the policy file and the
   accepted project contract are refused to agent sessions by construction.
4. **Proportionate verification.** Narrow checks while working, the full gate once; receipts are reused on
   an unchanged tree.
5. **Say what was verified.** Integration levels, waivers and skips are shown, not hidden.
6. **Small always-on text.** What every session loads is budgeted and tested; the rest is loaded on demand.

Why it is built this way: [docs/architecture.md](docs/architecture.md). The requirements it was built from,
and where each one lives: [docs/design-brief.md](docs/design-brief.md).

## Status

0.2 — the kernel is complete and covered by more than 900 tests: the binary's unit tests, a corpus of recorded
sessions replayed through the real binary, and the documentation held to the command line the binary serves.
They pass on macOS and on Linux; CI runs them on Linux on every push, together with the installer: a release
downloaded, a build from source, and an uninstall. Integration levels are in the table above; Windows is not
supported. Read [SECURITY.md](SECURITY.md) for the threat model: harness restrains an over-eager agent, it is
not a sandbox against a hostile one.

## Contributing and license

Issues and pull requests are welcome — see [CONTRIBUTING.md](CONTRIBUTING.md). harness is developed with
harness: `make verify` is the gate. Licensed under [MIT](LICENSE).
