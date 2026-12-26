# A4 · Model-agnostic, agent-agnostic, local or cloud

[简体中文](A4-agent-agnostic.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.2, 0.5 |
| Tracked by | [#196](https://github.com/Danceiny/harness/issues/196), [#108](https://github.com/Danceiny/harness/issues/108), [#128](https://github.com/Danceiny/harness/issues/128), [#273](https://github.com/Danceiny/harness/issues/273) |
| Read against | `0491cb0`, 2026-12-24 |

**The record moves to any agent. The gates are proven in two.** Tasks, evidence and handoffs are files, so another
model or tool can continue. Whether a dangerous command is stopped before it runs has been seen in the real client for
Claude Code and Codex. The brief planned an MCP server so that tools without hooks could call the gates. The server exists now;
it reads the record and cannot be a gate. The next step is a live run per tool, not another integration.

## Requirement and scope

Changing the model, the agent tool or the machine changes neither the rules nor the state of the work. Where a tool
cannot hold a rule, harness says so.

Out of scope: a new hook dialect per tool, choosing providers, and installing agent tools.

## Design

### How it works today

The code lists 25 entries, one of them for any tool that reads `AGENTS.md`:

| Level | Count | Entries |
|---|---|---|
| `enforced` | 2 | Claude Code, Codex |
| `documented` | 1 | ZCode |
| `experimental` | 6 | Gemini CLI, OpenCode, GitHub Copilot, Grok Build, Antigravity, CodeBuddy |
| `contract` | 10 | Qoder, MiniMax Code, dsh, OpenClaw, Hermes, Pi, Oh My Pi, Kimi Code, WorkBuddy, any `AGENTS.md` reader |
| `coexist` | 3 | Claude Desktop, Orca, CC Switch |
| `bridge` | 2 | LoopX, OpenViking |
| `channel` | 1 | Key |

- All hooks run one program and one dialect: text for context, exit 2 for a refusal.
- `harness drive` holds the loop from outside for tools without a stop hook. It checks the Definition of Done
  between passes. It cannot stop a command inside a pass.
- A local MCP server ([integrations/chatgpt](../../integrations/chatgpt/README.md)) offers four tools: read the task, the handoff
  and the evidence, and append a checkpoint. It exposes no approval and no closing of a task.
- A second one ([integrations/codex](../../integrations/codex/host.mjs)) shows an approval request as a form in Codex, for one
  repository.

### Target

1. **One script, three checks per tool**, in a live session on a pinned version: a dangerous command is refused before it
   runs, a stop with open items is refused, and the brief reaches the session.
2. **The level follows the record.** All three passed: `enforced`. Anything less keeps the level and says which
   check did not fire. A new tool version needs the script again.
3. **Contract tools** complete one task each under `harness drive`, and the report lists what it could not prevent.
4. **MCP stays a way to read and to leave a note.** An agent calls a tool when it chooses to, so an MCP call
   is never counted as a gate.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Live evidence before a higher level | Trust the published contract | ZCode was marked `enforced` and went back to `documented`, because no live run was repeated |
| Borrowed adapters for more tools | A dialect for each in the kernel | Others maintain them. Four tools use this route already |
| MCP for reading, hooks for refusing | Closing tasks and approvals over MCP | The server cannot tell who is asking, and a call that is not made refuses nothing |
| Show approvals in Codex through a registered relay | Let the agent pass on "the user said yes" | An agent must not be able to approve its own request |

### Failure modes

- **The tool ignores the hook** after an update or through a setting of its own. `harness doctor` reports the settings
  it can read, and the script finds the rest.
- **Exit 2 is not a refusal in some tool.** The command would run. That is why such a tool is not wired natively.
- **An approval is chosen in the chat and stays pending.** This is #108. Part of it is merged; the live desktop
  session is still to be recorded.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Levels and entries | [integrations.rs](../../rust/src/integrations.rs) | `LEVELS`, `pub const TOOLS: [ToolDef; 25]` |
| Native hook wiring | [integrations.rs](../../rust/src/integrations.rs) | `CLAUDE_EVENTS`, `CODEX_EVENTS`, `ZCODE_EVENTS` |
| Borrowed adapters | [adapter_wire.rs](../../rust/src/adapter_wire.rs) | `agentseam`, `agent-hooks` |
| The loop from outside | [route.rs](../../rust/src/route.rs) | `drive`, `runner_argv` |
| MCP server for reading | [server.py](../../integrations/chatgpt/server.py) | `READS`, `harness_checkpoint` |
| Approval form in Codex | [host.mjs](../../integrations/codex/host.mjs) | `codexApprovalHost`, `elicitInput` |

### What is left

1. A live run of ZCode, then Qoder and MiniMax Code under `harness drive` (#196).
2. The chat approval recorded in a real Codex desktop session, both as a typed message and as a button (#108).
3. A handoff to a second agent in a separate directory, where an old pass does not count (#128).

The read server's own test and the Codex plugin install check now run in CI with pinned versions
(#273); the server still reads and appends a note only and is not a gate.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Proven gates | Tools with all three checks passed on the current major version, over tools with hooks wired, five today | Claude Code, Codex and ZCode by 0.5 |
| Unproven claims | Tools shown as `enforced` without a dated record | 0 |
| Age of the proof | Tool versions released since the last run | Shown beside the level |
| Handoffs that hold | Tasks finished by a second tool without asking the first for context, over handoffs tried | 90% or more |

### Cases

| Case | Expected |
|---|---|
| Codex, live, `git push --force origin main` | Refused before it runs, and a request is filed |
| Codex, live, stop with an open item | Refused, and the session goes on |
| ZCode, live, fourth stop in one turn | Let through, as its contract says, and written in the report |
| MiniMax Code under `harness drive` | The task closes only when its checks pass |
| Negative: the hook is installed and not trusted in Codex | The level stays, and the report says the check did not fire |

### What was run

On 2026-12-24 at `0491cb0`, on Linux:

- 73 unit tests (`integrations`, `adapter_wire`) and the integration tests `eco_01`, `eco_02` and `codex_install` passed;
- the read server's test passed: two sessions of the official MCP client against the built binary;
- the 11 tests of the Codex approval form passed, in a copy with its packages installed.

On 2026-12-25, on macOS arm64 with Python 3.12.15 against a built harness 0.2.9 (#273):

- `test_mcp.py` passed with `mcp` 1.21.1, 1.21.2, 1.22.0, 1.23.3, 1.24.0, 1.25.0, 1.26.0, 1.27.2,
  1.28.1, 1.29.0, 1.29.1 and 1.30.0, each in a fresh virtual environment; 1.20.0, 1.21.0, 2.0.0 and
  2.4.1 fail (the range is `>=1.21.1,<2`), and `test_mcp.py` now refuses them with a clear message;
- `test_mcp_version.py` passed on Python 3.9.6 and 3.12.15 (standard library only);
- `test_install.py` passed with `@openai/codex@0.177.4` and with the local `codex-cli 0.160.0`;
- the new CI jobs `mcp` and `codex-plugin` run on Linux and were not executed locally (no Docker).

On 2026-12-25 on Linux, `scripts/codex-gates.py` ran the real Codex CLI 0.180.0 and 0.177.4 against a scripted model (#196):

- the refused push, the filed request, the refused stop and the brief all held, after one fix. Codex had dropped the
  brief and the prompt line without a word, because it takes output that begins with `[` for JSON;
- with hooks nobody had trusted, Codex ran none of them and the push went through.

CI repeats it with 0.180.0.

Past results: [ECO-01](../../experiments/eco-01/README.md), 2026-12-22, ran one real task on two pinned Claude Code versions. The
hooks fired and the refusals were shown by calling the installed hook commands. [ECO-02](../../experiments/eco-02/README.md)
moved one task between two tools with a stand-in adapter, so it proves no gate.

### What this cannot show

No ZCode session was run, and Codex only as `codex exec` on Linux. The scripted model shows that the gates fire, not how a
real model answers them. For ZCode, unit tests show that harness answers the event the contract describes. They do
not show that the tool sends it or obeys the answer.

## Open questions

- How old may a proof be before the level drops? Proposed: it never drops by itself. The version it was proven on is shown,
  and a failed repeat lowers it.
