# Engineering setup

[简体中文](engineering-start.zh-CN.md) · [Back to the README](../README.md)

For the engineer or agent setting up the tools. Identify the systems, workspace and owners involved in the task.
Configure only what you have authority to change. A task can span multiple repositories.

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

## Coordinate across teams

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

<details>
<summary>More commands for everyday work</summary>

- `harness board` lists tasks by priority. Hand off with `harness checkpoint -m "Waiting for the client compatibility decision."`
- `harness prove -- <command>` records additional evidence. Register temporary resources with `harness lease add` and reclaim them with `harness gc`.
- `harness delegate --role coder "<instruction>"` assigns a bounded work order. Check the returned work before relying on it.
- Review [authorization policy](authorization.md) to see how repeated approvals can become revocable standing grants, especially for publishing and payments.

</details>

## Works with

| Tool | Level | What is installed |
|---|---|---|
| Claude Code | enforced | Hooks (brief, message log, authorization gate, stop gate, compaction, transcript), skill, contract; also a plugin |
| Codex CLI | documented | The same hooks through `hooks.json`, skill, contract |
| ZCode | documented | Five of seven hook events, skill, contract. This page did not re-run a live ZCode session. Earlier removal left `hooks.enabled` true |
| Qoder · MiniMax Code · any `AGENTS.md` reader | contract | Skill and contract; `harness drive` holds the loop |
| Gemini CLI · OpenCode · GitHub Copilot · Grok Build · Antigravity CLI · CodeBuddy CLI | experimental | Named on `harness integrate --list`; see [the capability matrix](ecosystem-capability-matrix.md). None raised to enforced without a live gate |
| Other CC Switch tools (Kimi Code, Hermes, …) | contract | Named on `harness integrate --list`; see [the capability matrix](ecosystem-capability-matrix.md) |
| dsh | contract | `AGENTS.md` and the shared skills root; Claude/Codex hook bridges exist upstream and are not wired here yet; `harness drive` holds the loop |
| LoopX | bridge | A task becomes a todo whose completion is validated by the task's Definition of Done |
| OpenViking | bridge | Semantic recall in the brief and in search; facts and closed tasks are committed as sessions |
| Orca · CC Switch | coexist | Nothing to install; their hooks and files are left untouched |
| Key | channel | Approval requests and stalls reach you in your chat |

Levels are stated, not implied: *enforced* means exercised end to end, *documented* means built to the
tool's published contract, *contract* means instructions that nothing enforces. What was verified, and how,
is in [docs/integrations.md](integrations.md). `harness integrate --list` shows the same on your machine.
