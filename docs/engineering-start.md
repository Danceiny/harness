# Engineering setup

[简体中文](engineering-start.zh-CN.md) · [Back to the README](../README.md)

For the engineer or agent setting up the tools. Identify the systems, workspace and owners involved in the task.
Configure only what you have authority to change. A task can span multiple repositories.

## Quickstart

On macOS and Linux, harness ships as a single static binary. No account or database is required. Background services are opt-in. The [Orca sidebar](../orca/README.md) can also install it and keep the same engineer, tasks and evidence across agents.

Before installation, tell the owner which tools and settings would change. The installer configures the agent tools it detects. To choose specific tools, see the options below.

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

<details>
<summary>Installer options, source builds and the Claude Code plugin</summary>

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

Claude Code can also take it as a plugin, which brings the hooks and the skill. The plugin ships no binary:
run the installer first, with `--no-integrate` so Claude Code is not wired twice.

```text
/plugin install harness --marketplace Danceiny/harness
```

</details>

The installer counts sessions stored by each tool. With the owner’s consent, the agent can use `harness session import` to [find and resume those sessions](sessions.md).

## Connect a project and check the handoff

To replay the payment example in a temporary directory, run `sh orca/handoff.sh --try` from the harness repository root. If the CLI is missing, the demo downloads and verifies a temporary release. No model or account is required.

On first setup, the agent checks for existing settings and obtains approval for the change. Review the detected verification command and `.harness/project.toml` before committing the configuration.

```sh
cd your-repository
harness init                      # detects your verify command (make verify, npm test, cargo test, ...)
git add .harness && git commit -m "adopt harness"
```

Restart the agent app and try a handoff across two sessions.

1. Ask “Find one missing test. Create a Harness task and show me its ID and acceptance criteria before editing.”
2. Open another session in the same checkout with the same engineer. Ask “What task did I leave open, and what would prove it done?” Don't paste the first chat.
3. Ask the agent to compare the ID and criteria with `harness brief`. If they are missing, check the first session's tool history for task creation and run `harness doctor`.

## Payment walkthrough

A passing retry test still leaves a question about idempotency. If the first charge succeeds but the response times out, how many charges appear after a retry? Check the ledger separately.

This illustrative transcript assumes a configured repository with the stop hook enabled. The agent substitutes the project’s actual test command for `make test-retry`.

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

How the agent checks the record

| Review question | Agent command |
|---|---|
| What is open or waiting on me? | `harness brief` |
| Which acceptance items still fail? | `harness dod check` |
| What ran, and on which commit? | `harness evidence show E-20260301-9d8892` (use your run's ID) |

A separate example shows the authorization boundary. A force push would rewrite shared history. The agent explains the impact and rollback after the command is blocked. Only the human can approve it.

```text
agent   git push --force origin main
harness Not run: this cannot be undone — force-pushing a protected branch rewrites history other people build on.
        Request R-20260301-a1b2c3 (scenario data-loss, scope protected-branch:main) is on a red line.
agent   harness auth plan R-20260301-a1b2c3 --impact "two commits leave main" --rollback "push 4f1c2aa back"
you     approve R-20260301-a1b2c3 main
```

See the [command reference](cli.md) and [authorization rules](authorization.md).

## Updates and removal

Release builds [update in the background](updates.md), verify the download and show a summary of changes. Use `harness self rollback` to restore the previous version. For versions up to 0.2.7, run the installer again.

**Only a human can uninstall.** Preview the path with `harness uninstall --dry-run`. **By default, `harness uninstall` deletes all engineers’ data in the selected machine home**, including tasks, approvals, evidence and memory. Use `harness uninstall --keep-data` for reinstallation. The legacy `~/.local/share/harness/install.sh --uninstall` still keeps data.

Both modes remove the installed command, owned services and user integrations. In-place builds stay in the checkout. Registered projects stay unchanged unless you add `--projects` to remove managed wiring. Review the resulting Git changes. Scripts may use `--yes` to skip confirmation. Agent shells still cannot uninstall.

Full removal checks resource leases first. Resolve any active resources, unsafe paths or uncommitted work reported by the preview. A failure returns a nonzero status. Fix the reported problem and rerun the command. Unrelated files are kept.

## Coordinate across teams

Claude Code and Codex share [memories and lessons](concepts.md#memory-and-lessons) on the same machine. To sync over your local network, [pair your machines](concepts.md#your-own-machines) and run `harness peer serve`. Use the [team network](team-network.md) to exchange messages or [ask a downstream team](project-relations.md) to check a specific version in a given environment.

Start in the workspace for the task. Reuse existing project settings or use `harness init` where a project needs its own checks. This example records a dependency without sending a message.

```sh
harness task new "Migrate the API while supporting existing clients" --layer cross_org --due 3d \
  --dod "Client owner confirms compatibility scope"
harness ask add --who "Client owner" "Which client versions still need support?"
harness brief
```

`harness ask add` creates a draft. Confirm the recipient and authority before sending it.
The task tracks repository baselines in the workspace. Check the source and commit for each result, especially when several repositories run the same command. Define separate acceptance criteria for behavior across systems.

## Architecture

### What runs today

| Boundary | Responsibility | Where to look |
| --- | --- | --- |
| Agent ↔ CLI | Hooks supply context and can enforce gates. For tools without a stop hook, `harness drive` can run the loop. | [Integration levels](integrations.md) |
| Project ↔ engineer | The repository defines verification. The engineer's policy controls authority. A project cannot give itself more permissions. | [Authorization](authorization.md) |
| Task ↔ evidence | A command records its exit status, output and commit. A judgment needs evidence. A waiver needs a reason. | [Definition of Done](concepts.md) |
| Current ↔ next session | `harness checkpoint` records decisions and next steps. `harness brief` surfaces open items and pending requests. | [Configuration](configuration.md) |

The repository can carry `.harness/project.toml`. By default, task records, handoffs, evidence and
authority live in the engineer's home under `~/.harness/engineers/<name>/`. The machine home
can be set with `HARNESS_HOME`. Cloning the code alone won't transfer that history.
See the [implementation architecture](architecture.md) and [state paths](../rust/src/paths.rs).

Use `harness engineer add` for another engineer on the same machine. Each engineer keeps a separate identity, policy, grants, memories and lessons. Projects can tighten rules. Relaxing a rule requires human approval. See [configuration](configuration.md).

<details>
<summary>More commands for everyday work</summary>

- `harness board` lists tasks by priority. Hand off with `harness checkpoint -m "Waiting for the client compatibility decision."`
- `harness prove -- <command>` records additional evidence. Register temporary resources with `harness lease add` and reclaim them with `harness gc`.
- `harness delegate --role coder "<instruction>"` assigns a bounded work order. Check the returned work before relying on it.
- Review [authorization policy](authorization.md) to see how repeated approvals can become revocable standing grants, and why payments and releases still require approval each time.

</details>

## Works with

| Tool | Level | What is installed |
|---|---|---|
| Claude Code | enforced | Hooks (brief, message log, auth gate, stop gate, compaction, transcript), skill, contract; also a plugin. `harness doctor` reports `disableAllHooks: true` when it can read that key |
| Codex CLI | enforced | The same hooks through `hooks.json`, skill, contract |
| ZCode | documented | Five of its seven hook events (brief, prompt, auth gate, progress, stop; a stop is refused at most three times per turn), skill, contract. No live ZCode session was re-run here. Uninstall restores `hooks.enabled` |
| Qoder · MiniMax Code · any `AGENTS.md` reader | contract | Skill and contract; `harness drive` holds the loop |
| Gemini CLI · OpenCode · GitHub Copilot · Grok Build · Antigravity CLI · CodeBuddy CLI | experimental | Named on `harness integrate --list`. Gemini, OpenCode, Copilot and Antigravity use a borrowed adapter when one is on PATH. Grok Build and CodeBuddy get hooks from their published contracts. None is enforced: no live gate has been recorded here for these six |
| Other CC Switch tools (Kimi Code, Hermes, …) | contract | Listed by `harness integrate --list`; see [capability matrix](ecosystem-capability-matrix.md). None raised to enforced without a live gate |
| dsh | contract | `AGENTS.md` and shared skills root; upstream hook bridges exist and are not wired here yet; `harness drive` holds the loop |
| LoopX | bridge | A task becomes a todo whose completion is validated by its Definition of Done |
| OpenViking | bridge | Semantic recall in the brief (once per session start, ≤500 ms after the local memories) and in search; round-trip live check; facts and closed tasks committed as sessions. Stand-in verified; no live server run yet |
| Orca · CC Switch | coexist | Automatic setup leaves their hooks and files untouched. The [Orca sidebar](../orca/README.md) is optional. |
| Key | channel | Approval requests and stalls reach you in chat |

Integration levels are stated plainly: **enforced** means exercised end to end, **documented** means
built to the tool's published hook spec, **contract** means instructions nothing enforces. Details
and test records: [docs/integrations.md](integrations.md), or run `harness integrate --list`.

## Design constraints

- **File-based storage.** Readable, diffable, movable with `git` or `rsync`.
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

Implementation rationale: [docs/architecture.md](architecture.md) ·
[docs/principles.md](principles.md) · [docs/design-brief.md](design-brief.md) ·
[examples/](../examples/README.md).

## Status and license

**0.2** — the engineering kernel is covered by 900+ tests: unit tests, a golden corpus of recorded
sessions replayed through the real binary, and doc tests that verify every CLI command, flag, and
link against the binary itself. CI runs the suite and real installer tests (release download, source
build, uninstall) on Linux on every push; supported platforms are macOS and Linux. Windows is not supported.

Threat model: [SECURITY.md](../SECURITY.md) · [简体中文](../SECURITY.zh-CN.md) — `harness` restrains an over-eager agent, not a hostile
one. Contributions welcome ([CONTRIBUTING.md](../CONTRIBUTING.md) · [简体中文](../CONTRIBUTING.zh-CN.md)); `make verify` is the gate.

For material measurements, put [Before / After](fundamentals.md#a-claim-of-speed) in the PR with `harness report --pr` — a table, one metric a row — and link it from handoffs and release notes.
[Changelog](../CHANGELOG.md) · [简体中文](../CHANGELOG.zh-CN.md) · Licensed under [MIT](../LICENSE).

[Documentation index](README.md) · [中文目录](README.zh-CN.md)
