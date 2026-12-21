# harness

**Give me an idea. I'll help you build it, find customers, sell it, and improve it.**

[简体中文](README.zh-CN.md) · [Quickstart](#quickstart) · [Architecture](#architecture) · [Integrations](#works-with) · [Docs](docs/README.md) · [Roadmap](https://github.com/Danceiny/harness/issues/14)

**How much work can you confidently delegate?** You can buy more tokens and run more agents.
You still get one morning to review what they did overnight.

Today, `harness` is a CLI for coding agents. Give a task acceptance criteria, see which checks
ran on which commit, and leave the next agent a record of what still needs a decision.
One binary runs on macOS and Linux. The records are plain files you control.

Our longer-term goal is to **turn ideas into self-improving businesses**. We're starting with
engineering because a failed test, a missed requirement and a correction give us something
concrete to learn from.

## Whose six o’clock?

Imagine you run a hotel booking company. Your agent has fixed refunds, all tests pass, and
support has a new playbook. Then you ask one question.

> “Free cancellation until 6 pm.” Whose 6 pm?

The code and tests agree on server time. The guest's confirmation says hotel time.
A second agent reading the same code could easily agree with the first.

For a hotel in Tokyo, try two cancellations on the same day. At 17:59 local time it's 08:59 UTC.
At 18:01 it's 09:01 UTC. A server checking against 18:00 UTC would still allow both. One test
based on the guest's actual terms catches the mistake.

What about **18:00 exactly**? If the terms leave that open, the policy owner has a decision to
make. The team can bring them the original wording, the affected bookings and the consequences
of either choice. Nobody needs to read the entire overnight transcript.

**Spend tokens to save human attention.** A good handoff tells you what passed, what evidence
supports it, and which question is still yours.

## Quickstart

The installer configures the agent tools it detects. To choose specific tools, see the options below.

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

<details>
<summary>Installer options, source builds, updates, uninstall and Claude Code plugin</summary>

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

</details>

Run these commands in a trusted Git repository. Skip `harness init` if already configured.
Review the verification command in `.harness/project.toml` before running it.

```sh
harness init
harness task new "Show the cancellation deadline in hotel time" --due 3h \
  --dod "Policy owner confirms the exact cutoff"
harness brief
```

Have your coding agent implement the change and add the two boundary tests to the project suite.
Then inspect the result.

```sh
harness verify
harness dod check --no-run
```

**A passing project check can leave the task open.** Look for a verification result with an
evidence ID and a separate `D1` for the policy decision. While an item is open, the second
command exits with code 2. Other items, such as the handoff, may also need work.

Use `harness evidence show <id>` with the ID from your run. Record the decision and its source
once you have it. `harness done` checks the entire Definition of Done before closing the task.
See the [CLI reference](docs/cli.md) for attestations, checkpoints and waivers.

## Architecture

### What runs today

| Boundary | Responsibility | Where to look |
| --- | --- | --- |
| Agent ↔ CLI | Hooks supply context and can enforce gates. For tools without a stop hook, `harness drive` can run the loop. | [Integration levels](docs/integrations.md) |
| Project ↔ engineer | The repository defines verification. The engineer's policy controls authority. A project cannot give itself more permissions. | [Authorization](docs/authorization.md) |
| Task ↔ evidence | A command records its exit status, output and commit. A judgment needs evidence. A waiver needs a reason. | [Definition of Done](docs/concepts.md) |
| Current ↔ next session | `harness checkpoint` records decisions and next steps. `harness brief` surfaces open items and pending requests. | [Configuration](docs/configuration.md) |

The repository can carry `.harness/project.toml`. By default, task records, handoffs, evidence and
authority live in the engineer's home under `~/.harness/engineers/<name>/`. The machine home
can be set with `HARNESS_HOME`. Cloning the code alone won't transfer that history.
See the [implementation architecture](docs/architecture.md) and [state paths](rust/src/paths.rs).

<details>
<summary>More commands for everyday work</summary>

- `harness board` lists tasks by priority. Hand off with `harness checkpoint -m "Boundary tests added. Waiting for policy decision on 18:00."`
- `harness prove -- <command>` records additional evidence. Register temporary resources with `harness lease add` and reclaim them with `harness gc`.
- `harness delegate --role coder "<instruction>"` assigns a bounded work order. Check the returned work before relying on it.
- Review [authorization policy](docs/authorization.md) to see how repeated approvals can become revocable standing grants, especially for publishing and payments.

</details>

### Where we want to take it

The founder sets the goal, budget and limits. **Seller** discovers what is worth building and
brings back evidence of adoption. **Builder** turns that evidence into a testable change.
**Recursive self-improvement (RSI)** studies how both did their work.

```mermaid
flowchart TD
    F["Founder · Goals and budget"] --> S["Seller · Find customers and sell"]
    F --> B["Builder · Build and verify"]
    S -->|Customer problem| B
    B -->|Working demo| S
    S -->|Use and payment| R["RSI · Test better methods"]
    B -->|Failures and corrections| R
    R -.->|Test a new promise| S
    R -.->|Replay a new check| B
```

[Organization](docs/org.md) defines who owns the work, who can authorize it and what the next
person inherits. [Ecosystem](docs/integrations-landscape.md) lets us change the tools doing the
work. When an upstream upgrade solves a problem, we want to test it on our tasks and retire the
duplicate code. **org** is the working name for this broader design. The CLI remains `harness`.

## The feature a customer might save us from building

Suppose we go to sell automated refunds. A receptionist opens three dashboards, spends ten
minutes finding the guest's original terms, then makes the decision in ten seconds.

Our first release might be a link to the original confirmation next to the refund button.

That's why Seller belongs in the room **before** we open an engineering issue. Here's how we'd
test that idea, from the first conversation to a sale.

| Seller's work | Evidence that changes the next decision |
| --- | --- |
| Customer research | Watch a receptionist handle a dispute. Ask the manager who pays for the time lost. |
| Education | Give hotels a way to measure lookup time separately from decision time, even if they never install our product. |
| Positioning | Compare “find the original terms faster” with “reduce disputes.” The first needs a stopwatch. The second needs follow-up. |
| Storytelling | Show the same booking before and after the change. Link the release note to a reproducible demo. |
| Distribution | Try the demo with one audience through two channels. Record the message, version and source. |
| Conversion | Distinguish a first real case from a repeat visit, a paid pilot and a renewal. |

We're our own first test. A GitHub visitor who understands the demo but cannot install the CLI
gives us an onboarding issue. A team that installs it, finishes a task and never comes back
gives us a reason to revisit the problem. Changing the headline won't tell us which happened.

Our [proposed first-use measure](https://github.com/Danceiny/harness/issues/37) asks how many
people who start a trial complete a real task within seven days. The [next experiment](https://github.com/Danceiny/harness/issues/38)
asks whether that evidence changes a development decision. These are research questions, not
usage statistics collected by the CLI.

## Who checks the verifier?

A year of token bills should leave the company with something it can use after changing models.
For the hotel, that could be the two boundary cases, the decision about 18:00 and a record of
which policy version applies. Another hotel may have different terms.

1. **Capture a miss or a false alarm.** Keep the failed case and a legitimate case that must still pass.
2. **Propose one change.** Use `harness evolve replay` to exercise a candidate check against recorded evidence.
   The [RSI adapter](docs/rsi-adapter.md) also accepts proposals from external search tools.
3. **Challenge it independently.** Keep fresh cases away from the proposer. Check that the new
   rule catches the mistake without forcing needless reviews. [Independent evaluation](https://github.com/Danceiny/harness/issues/21) is on the roadmap.
4. **Keep, revise or retire it.** A policy change can invalidate a good check. Preserve the reason
   for the decision and a way back.

We want to apply the same discipline to Seller. Keep a history of which promise worked for
which audience, then try it with a fresh group. A message that earns clicks but brings fewer
people to a successful first task deserves another look.

**How many verified outcomes can a team deliver per hour of human attention?** Compare similar tasks. Count reading, corrections and later rework. Track missed defects,
false alarms, required approvals and total cost alongside it. Fewer interruptions alone could
mean the verifier stopped looking.

Our [first research budget](https://github.com/Danceiny/harness/issues/14) allocates half the
tokens to improving our own methods. We'll judge that bet by whether the next team can repeat
a good result with less supervision. See [economics](docs/economics.md) and [the first replay](https://github.com/Danceiny/harness/issues/15).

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

## Join the experiment

**The last time an agent said “done” and you checked anyway, what did you go looking for?**
[Share a redacted example](https://github.com/Danceiny/harness/discussions) or
[open an issue](https://github.com/Danceiny/harness/issues).

[Examples](examples/README.md) · [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Security](SECURITY.md) · [MIT license](LICENSE)

Run `make verify` before submitting changes. The CLI helps constrain an overeager agent.
It does not sandbox hostile code.
