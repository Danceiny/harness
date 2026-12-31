# Integration landscape

[简体中文](integrations-landscape.zh-CN.md)

What harness **borrows**, what it **bridges**, what it **coexists with**, and what it **refuses to
duplicate**. Levels in [Integrations](integrations.md) still decide what was verified; this page decides
**who owns which plane** so two systems never both think they are the completion authority.

## Planes (MECE)

| Plane | Owns | Does not own | harness role |
|---|---|---|---|
| **Kernel** | DoD, auth, evidence, stop dialect, journal, lessons→checks | Agent bodies, long-goal schedulers, vector DBs, RSI search | Keep |
| **Agent runtime** | Tool calls, transcripts, native permission UX | Task completion truth | Wire hooks / contract |
| **Long-run control** | Goals, todos, leases, quota across sessions | Single-turn honesty | Bridge (LoopX) |
| **Memory / context** | Durable recall, resources, skills index | Gates, leases, DoD | Bridge (OpenViking; Mem0 experimental) |
| **Hook adapter** | Normalize vendor hook dialects | Policy semantics | Borrow (do not rebuild) |
| **RSI outer loop** | Propose harness/playbook/tool candidates against a suite | Auto-adopt into production | Adapter: evidence only |
| **Peer engineer harness** | Competing DoD/evidence/stop products | — | Coexist / contrast; never dual-gate |

A recalled memory never renews a lease. A LoopX todo never skips `harness dod check`. An RSI
candidate never becomes a check without owner-decision (or the existing `correct`/`evolve` keep path).

## Borrow, do not rebuild

Wave 5 thins the **kernel**. That means delete *wrappers that re-implement a mature tool's job*, not
the relationship to that tool.

| Want | Borrow | Do not grow in-kernel |
|---|---|---|
| Multi-agent hook install | [agent-hooks](https://github.com/builtby-win/agent-hooks), [agentseam](https://github.com/open-coder-ai/agentseam), [agenthooks](https://github.com/speakeasy-api/agenthooks), [hitch](https://github.com/sagebynature/hitch) | Per-vendor event tables for every new CLI |
| Long goals | [LoopX](https://github.com/loopx-project/loopx) CLI + validation-command | Second kanban / lease protocol |
| Context DB | [OpenViking](https://github.com/volcengine/OpenViking); optional [Mem0](https://github.com/mem0ai/mem0) | Hand-rolled HTTPS stack; second source of truth |
| Harness evolution search | [Gear](https://github.com/rsi-gear/gear), [Sage](https://github.com/ZHangZHengEric/Sage), [RRSI](https://github.com/google-research/rrsi), [RSIComposer](https://github.com/FreedomIntelligence/RSIComposer) | GEPA/OPRO/… inside `src/` |

Preferred hook path: harness keeps one dialect (`context` on stdout / refuse exit 2); an external
adapter translates Gemini CLI, OpenCode, Copilot and Antigravity into that dialect when agent-hooks
or agentseam is on PATH. Those tools stay `experimental`: no live gate has been recorded here.
Grok Build and CodeBuddy write hooks from their published contracts and stay `experimental`.
Tools that only have a skill and a contract stay `contract`.

**Adapter pick (working decision):** prefer [agent-hooks](https://github.com/builtby-win/agent-hooks)
when on PATH (covers Gemini CLI, OpenCode, Copilot with one `hooks.json` and exit-2 dialect match);
fall back to [agentseam](https://github.com/open-coder-ai/agentseam). `harness integrate gemini|opencode|copilot`
calls `adapter_wire::wire`: writes the local hook entry pointing at `harness hook auto`, then runs the
adapter's own installer. Do not vendor either into the kernel.

## Agent runtimes (selected)

| Tool | Target level | Notes |
|---|---|---|
| Claude Code | `enforced` | Reference implementation |
| ZCode | `documented` | Hooks installed from the recorded contract; stop refused ≤3× per turn. No live ZCode session re-run here. Uninstall restores `hooks.enabled` |
| Codex CLI | `enforced` | No native ask |
| Gemini CLI | `experimental` | Expand via borrowed adapter |
| OpenCode | `experimental` | In-process plugins; not settings merge |
| GitHub Copilot (CLI/IDE hooks) | `experimental` | Expand via borrowed adapter |
| Cursor | ignored here | Product choice; not in this landscape's install set |
| Qoder / MiniMax / AGENTS.md | `contract` | Pair with an outer runner when enforcement is required |
| dsh | `contract` | Runtime: `AGENTS.md`, skills roots, headless JSON, official Claude/Codex hook bridges. Live gates not proven here — see [integrations](integrations.md#dsh--contract) |
| Grok Build / CodeBuddy | `experimental` | Hooks written from the published contract; no live gate. See [integrations](integrations.md) |
| Antigravity CLI | `experimental` | Native hooks.json not wired; borrowed agent-hooks adapter when on PATH. See [integrations](integrations.md) |
| Kimi Code / Hermes / OpenClaw / Pi / Oh My Pi / WorkBuddy | `contract` | Named on `integrate --list`; skill and `AGENTS.md` until a live gate is recorded |
| Claude Desktop | `coexist` | Distinct from Claude Code; CC Switch manages its provider |

## Bridges

### LoopX

- **Stay:** bind / push / DoD as `--validation-command`; fail-open; one-way lease ownership.
- **Upgrade:** version matrix (see `loopx::SUPPORTED`); optional read-only status pull.
- **Externalize:** workspace crate `harness-bridge` owns version matrix, CLI invoke, and the
  todo add/list argv + response parsers (`loopx_protocol`). Binding files, task links and journals
  stay in `src/bridge/loopx.rs` (engineer state). The **contract** (todo ↔ task id, validation
  command, binding file) remains documented and tested.
- **Not:** a second writable board, or deleting LoopX from the ecosystem table.

### OpenViking

- Files remain the memory source of truth; the server is best-effort recall/capture.
- HTTPS is first-class (via `curl` on PATH); plain `http://` keeps the std client for tests.
- HTTP transport + envelope decode live in `harness-bridge`; recall/capture orchestration stays in
  `src/bridge/openviking.rs`.
- Level rises to “bridge verified” only after a live server or vendor mock is exercised.
- Optional live probe (not part of default `make verify`):

  ```sh
  docker run -d --name openviking -p 1933:1933 \
    -v "$HOME/.openviking:/app/.openviking" \
    ghcr.io/volcengine/openviking:latest
  export OPENVIKING_URL=http://127.0.0.1:1933
  export OPENVIKING_API_KEY=…   # root_api_key from ov.conf
  sh rust/tests/openviking_live.sh
  ```

- [LoopX ↔ OpenViking ownership](https://loopx-project.github.io/loopx/docs/architecture/rfcs/agent-im-openviking-collaboration-v0/)
  applies: recall is advisory.

### LayerFS (workspace identity)

[LayerFS](https://github.com/Ephemeral-AI-Lab/layerfs) owns the files, Branches and Workspaces. harness reads
which Branch and Commit a Workspace holds and runs the project's gate there. Parallel lanes can also fork and mount a pinned baseline locally. LayerFS commits and publication remain manual. See [integrations](integrations.md#layerfs--workspace-identity).

### Mem0 (experimental second backend)

- Same fail-open rule; never required for DoD.
- Config key `[memory] backend = "mem0"` is reserved; no production claim until a contract test exists.
- Prefer OpenViking when both are present under `auto` (documented order).

## RSI adapter

See [RSI adapter](rsi-adapter.md). External optimizers may submit **candidates + bad/good evidence**
only. Adoption stays with harness keep/revert and human owner-decision.

## Same-layer peers (coexist / contrast)

These products also sell DoD, evidence, or stop gates. They are **not** bridge customers.

| Peer | Overlap | harness stance |
|---|---|---|
| [agent-evidence](https://github.com/RobinALG87/agent-evidence) | Claim grounding, attestations | Optional evidence consumer; do not install two stop authorities |
| [Citadel](https://github.com/SethGammon/Citadel) | Evidence, handoff, resume | One kernel per machine |
| [Fusengine/harness](https://github.com/fusengine/harness) | PreToolUse / APEX gates | Contrast; pick one gate chain |
| [ericmacdougall/agent-harness](https://github.com/ericmacdougall/agent-harness) | WAL, review receipts | Contrast |
| [fluxpoint](https://github.com/Flux-Point-Studios/fluxpoint-plugins) | Stop-hook DoD | Contrast |

**Anti-pattern:** wiring harness stop hooks *and* a peer's deny-on-stop in the same agent settings
without a documented primary. `harness doctor` should eventually warn; until then, this page is the rule.

## Adding to this landscape

1. Name the plane.
2. Say borrow / bridge / coexist / ignore.
3. State the integration level you can prove today.
4. Link verification (test, stand-in, or live version).
