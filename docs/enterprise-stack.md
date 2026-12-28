# Enterprise R&D stack

[简体中文](enterprise-stack.zh-CN.md)

Meta harness must **plug into the whole internal R&D stack**, not only git and agents. The kernel
stays **thin**: decision, record, or **bridge** to a tool that does the work ([design brief](design-brief.md)
principle). Vendor-specific CLIs live in **declared operations** and **org packs**, not in Rust core.

This page is the MECE map of what to wire, and **how** harness wires it.

## Integration pattern (one per bridge)

| Step | Rule |
|------|------|
| 1. **Declare** | Name, scope, auth `scenario`, timeout — TOML or org pack manifest |
| 2. **Invoke** | `harness x <op>` · `[notify] command` · `[archive] command` · `harness hook` · MCP read server |
| 3. **Record** | `prove` / `verify` / journal; evidence ids on tasks |
| 4. **Authorize** | Irreversible ops match `[[auth.rule]]` or tripwires — declaration beats guessing argv |
| 5. **Evolve** | Repeatable fixes → site tool or org pack via `evolve keep` |

No bridge auto-grants authority or skips evidence.

## Stack map (MECE)

| # | Plane | Typical systems | Harness surface |
|---|--------|-------------------|-----------------|
| 1 | **Agents & IDE** | Claude Code, Codex, Cursor, ZCode, custom CLIs | `harness integrate`, hooks, `drive` / `delegate` ([integrations](integrations.md)) |
| 2 | **Human & IM** | Chat, terminal, Feishu/Lark, mail | `inbox`, `[notify]`, `auth` approve/deny, `channel` |
| 3 | **Source & review** | Git host, MR/PR, code review bots | `sync`, `done` (commit/head), DoD `pushed`; ops via `tools` (e.g. `open-mr`) |
| 4 | **CI/CD & release** | Pipelines, artifacts, deploy, feature flags | `[gates] verify`, `prove`, project `[[dod.item]]`; generated `.harness/tools` (M14) |
| 5 | **Work & planning** | Issues, epics, OKR, program boards | `task`, `board`, `loopx` bridge; future issue sync via declared ops |
| 6 | **Knowledge** | Wiki/docs, search, org packs | `[archive]` → EKB; one org pack git + `harness packs sync`; 通用 playbooks in **harness 同仓** `data/` |
| 7 | **Runtime & data** | DB, queues, k8s, secrets, prod SSH | `harness x` + **scenario** per op; domain packs **cite**, never mirror data |
| 8 | **Observe & incident** | Logs, metrics, traces, paging | `prove`/`x` for queries; RCA playbook + evidence ids; no silent prod writes |
| 9 | **Org platform CLI** | Company-wide dev/ops entrypoints | **H1 catalogue** — federate into scopes below |

Domains **7–8** stay behind authorization; meta harness does not embed credentials.

## H1 — one façade: three scopes

All stack touchpoints should be reachable as **named operations** under `harness` (directly or via
`harness x`), with scenarios for auth:

| Scope | Config home | Examples |
|-------|-------------|----------|
| **Engineer** | `engineer.toml` | Personal notify, recall backends, deploy keys policy |
| **Organization** | `tools.toml` in the org pack the project pins (`[packs]`), or a file named by `engineer.toml` `[org] tools` | Shared pipeline triggers, doc publish, internal registry |
| **Project** | `project.toml` `[tools.*]` | `make verify`, deploy to staging, API smoke |

**Federation:** an existing org-wide CLI registers as entries of that file: name, run line, scenario,
rehearsal, rollback. harness exposes `harness x <name>` — the external binary still runs;
harness adds **recording, auth, and DoD linkage**.

```toml
# project.toml — pattern today
[tools.deploy-staging]
run = "./scripts/deploy-staging.sh"
about = "Deploy this branch to staging"
scenario = "shared-change"
```

Org pack `manifest.toml` may list **recommended tool ids** per domain; projects implement or inherit.

## Meta harness across the stack

Org **self-iteration** uses the same bridges:

```text
CI fail / stall / human correction / incident RCA
        → evidence ids in engineer home
        → evolve list → replay/settle → keep → org pack or site tool
        → optional EKB + doc bridge for narrative
        → bump pack rev / MR with verify
```

RSI hosts may propose candidates; adoption still goes through `rsi adopt` + economics ([rsi-adapter](rsi-adapter.md)).

## MCP and companions (A4)

Tools without hooks call harness through **MCP** or subprocess CLI companions (dashboard, program
board). Same gates: brief, auth, DoD — not a second stop gate ([integrations](integrations.md)).

Two local MCP servers ship today, both on `main` since 0.2:

- **Read server** ([integrations/chatgpt](../integrations/chatgpt/README.md), `server.py`): offers
  four tools — `harness_resume` (focused task and acceptance criteria), `harness_handoff` (the
  handoff and checkpoints), `harness_evidence` (up to ten recent evidence records) and
  `harness_checkpoint` (append a user-requested note to the exact active task; never marks it
  done). It exposes no approval, no task creation or focus change, no closure, no shell and no
  arbitrary paths. One selected checkout per OS user (`~/.config/harness-mcp/project`). Local
  stdio only, no network or telemetry, Python 3.9+ standard library only; it calls the Harness
  CLI in its default location (`~/.local/share/harness/bin/harness`).
- **Codex approval host** ([integrations/codex/host.mjs](../integrations/codex/host.mjs)): shows
  one pending approval request as a form in Codex, pinned to one repository; it cannot approve by
  itself (see [authorization](authorization.md#inline-mcp-form)).

Neither server is a gate: an agent calls a tool only when it chooses to, so an MCP call never
counts as a refusal. The read server's test uses the MCP Python SDK, supported in the range
`>=1.21.1,<2` (CI pins `mcp==1.30.0` in `integrations/chatgpt/requirements-test.txt`; another
version is refused with a clear message). The Codex plugin install check runs in CI with
`@openai/codex@0.177.4`. Verified versions, limits and manual steps are in
[integrations/chatgpt/TESTING.md](../integrations/chatgpt/TESTING.md).

## Onboarding checklist (org)

| Step | Action |
|------|--------|
| 1 | `harness setup` + integrate agent tools |
| 2 | Pin org pack `[packs]`; `harness packs sync` |
| 3 | Register project `[gates] verify` and stack-specific `[[dod.item]]` |
| 4 | Import org operations catalogue (H1) into engineer/org config |
| 5 | Wire `[notify]` and `[archive]` to IM and EKB |
| 6 | Declare prod/data ops with scenarios; add domain bindings in org pack |
| 7 | `harness doctor` — integrations, pins, runners on PATH |

## 0.2 vs 0.5

| Area | 0.2 | 0.5 |
|------|-----|-----|
| Agents | integrate + hooks + read MCP server | live gate checks per tool |
| Ops | per-project `[tools]` | org catalogue (built); its distribution with the pack |
| Knowledge | templates, embed playbooks | `harness packs sync` (built), archive adapters |
| Planning | tasks, loopx | issue/goal sync ops (declared) |
| Meta | evolve, economics, RSI | org rev roll-out, pack targets |

## Related

- [Meta harness](meta-harness.md) — org evolution control plane
- [Data organization](data-organization.md) — partitions
- [Authorization](authorization.md) — scenarios and grants
- [Configuration](configuration.md) — engineer / project TOML