# Ecosystem capability matrix

[简体中文](ecosystem-capability-matrix.zh-CN.md)

Issue [#11](https://github.com/Danceiny/harness/issues/11) asks harness to support every agent
software form that [CC Switch](https://ccswitch.io/en/docs?section=getting-started) supports.
Issue [#27](https://github.com/Danceiny/harness/issues/27) asks for this matrix first: discover,
invoke, stop, evidence, uninstall — each cell marked **measured**, **documented**, or **unknown**.

Levels stay those of [Integrations](integrations.md). A tool is never called `enforced` because
CC Switch can switch its provider.

Survey date: 2026-12-20. CC Switch **4.0.58** on this machine. Source of the 19-tool list:
[CC Switch getting started](https://ccswitch.io/en/docs?section=getting-started) and
[farion1231/cc-switch](https://github.com/farion1231/cc-switch).

A re-measured matrix and a live two-version Claude Code upgrade drill (2026-12-22, CC Switch
4.0.59, Claude Code 2.1.352 → 2.1.353) are in
[ECO-01](../experiments/eco-01/capability-matrix.md): that page marks each cell measured /
documented / unknown with versions and raw results.

A shared-adapter rehearsal on two tools with native hooks — Gemini CLI 0.74.1 and OpenCode 2.6.5,
both `experimental`, through the borrowed-adapter path — is in
[ECO-02](../experiments/eco-02/README.md): one handed-over task, a stand-in adapter, a cost table
whose independent baseline is unknown, and the keep-or-exit decision. Levels stay `experimental`.

Coexist tools keep their own job:

| Tool | Owns | harness does not |
|---|---|---|
| CC Switch | which provider and model sit behind an alias | write CC Switch files |
| Orca | panes, worktrees, its own status hooks | treat Orca working/waiting/done as Definition of Done |
| Claude Desktop | the desktop chat app and its 3P profiles | reuse Claude Code hooks unless a live run proves they apply |

## How to read a cell

| Mark | Meaning |
|---|---|
| measured | this repository ran it, on a named version, and recorded the result |
| documented | the tool's own docs or files say so; harness has not exercised it end to end |
| unknown | nobody here has a source that settles it |

Columns:

- **Discover** — `harness integrate --list` / `doctor` can see the tool
- **Invoke** — a headless or print command harness can put in `[runners.*]`
- **Stop** — a hook or outer loop can refuse to end while DoD is open
- **Evidence** — a run can be kept with `harness prove` / `harness verify`
- **Uninstall** — `harness integrate --remove` can take harness's pieces back out

## Matrix

| Tool | CC Switch | Level now | Discover | Invoke | Stop | Evidence | Uninstall |
|---|---|---|---|---|---|---|---|
| Claude Code | Switch | `enforced` | measured: `claude` 2.1.353 on PATH | measured: existing stand-in client run (docs/integrations.md); this round did not spend tokens | measured: hooks exercised end to end in earlier client run; this round replayed the hook dialect offline | measured: evidence ids from `harness prove` | measured: integrate tests restore files |
| Claude Desktop | Switch | `coexist` | measured: `Claude.app` 5.11492.5 | unknown: no harness runner | unknown: desktop hooks not inspected here | unknown | coexist: nothing to uninstall |
| Codex | Switch | `enforced` | measured: `codex-cli` 0.180.0 | measured: `codex exec` with a scripted model (`scripts/codex-gates.py`) | measured: push and stop refused in the same run, once the hooks are trusted | documented: same kernel evidence path | measured: integrate tests |
| Gemini CLI | Switch | `experimental` | measured: `gemini` 0.74.1; `gemini hooks` exists | documented: print mode exists; not driven here | documented: Gemini hooks. After ECO-02, `harness integrate gemini` installs the shared skill and, when agent-hooks or agentseam is on PATH, the borrowed adapter that points at `harness hook auto`. No live Gemini turn | unknown for a live Gemini turn | measured: skill uninstall path in tests; ECO-02 removed borrowed-adapter hooks on a stand-in |
| Grok Build | Switch | `experimental` | measured: `grok` 1.0.116; app 3.35.11; `~/.grok/hooks` holds Orca JSON | measured: `grok -p` exists on `--help`; live turn not run | documented: hooks written to `~/.grok/hooks/harness.json` from the published contract; Orca's hook file is left alone. SessionStart stdout is ignored by Grok, so the brief does not arrive that way. No live gate | unknown for a live Grok turn | documented: remove takes `harness.json` back out; not re-run live here |
| Antigravity CLI | Switch | `experimental` | measured: `agy` 1.6.1; `Antigravity.app`; `~/.gemini/config/hooks.json` present | measured: `agy -p` on `--help`; live turn not run | documented: native hooks.json is not wired (JSON stdout, named groups, exit 2 fails open). Borrowed agent-hooks adapter when that binary is on PATH. No live gate | unknown | skill path; adapter uninstall is left to agent-hooks |
| OpenCode | Coexist | `experimental` | measured: `opencode` v2.6.5; plugins dir holds Orca plugins | documented: `opencode run`; not driven here | documented: in-process plugins. `harness integrate opencode` installs the shared skill and, when agent-hooks or agentseam is on PATH, the borrowed adapter that points at `harness hook auto`. No live OpenCode turn | unknown for a live turn | measured: skill uninstall path |
| OpenClaw | Coexist | `contract` | measured: OpenClaw 2026.6.10; `~/.openclaw/skills` present | documented: `openclaw agent`; not driven here | documented: HOOK.md handlers; not wired | unknown | skill path not yet exercised in a live remove |
| Hermes | Coexist | `contract` | measured: Hermes Agent v1.0.7; `hermes hooks list` ran and reported none configured | documented: `hermes -z`; not driven here | documented: `hermes hooks`; own dialect, not wired | unknown | skill path not yet exercised live |
| Pi | Coexist | `contract` | unknown here: `pi` not on PATH, no `~/.pi` | documented: Pi CLI; not installed here | documented: TypeScript extensions, not harness hooks | unknown | unknown |
| Oh My Pi | Coexist | `contract` | unknown here: not installed | documented: `.omp` layout; not installed here | documented: `hooks/pre` and `hooks/post`; not wired | unknown | unknown |
| MiniMax Code | Coexist | `contract` | measured: MiniMax Code.app present; `minimax` not on PATH | unknown here | unknown here | unknown | documented skill path in existing contract wiring |
| Kimi Code | Coexist | `contract` | measured: `kimi` 2.10.1; `--skills-dir` on `--help` | measured: `kimi -p` on `--help`; live turn not run | documented: hooks in `~/.kimi-code/config.toml`; not wired | unknown | shared skill path |
| DeepSeek Harness (dsh) | Coexist | `contract` | measured: dsh 0.3.0-rc.5 | measured: headless session with a scripted model (2026-12-26) | measured: both gates fire through the Claude bridge of the same version, mounted by hand | measured: earlier probe evidence | project `AGENTS.md` block |
| GitHub Copilot CLI | Hybrid | `experimental` | unknown here: `copilot` not on PATH | documented | documented hooks. `harness integrate copilot` installs the shared skill and, when agent-hooks or agentseam is on PATH, the borrowed adapter that points at `harness hook auto`. No live Copilot turn | unknown | skill path |
| WorkBuddy | Coexist | `contract` | measured: `WorkBuddy.app` present | unknown: desktop app, no CLI probed | unknown | unknown | unknown |
| CodeBuddy CLI | Coexist | `experimental` | measured: `~/.codebuddy` and `CodeBuddy CN.app`; CLI not on PATH. A directory with a CLI that cannot start is reported as such | unknown here | documented: hooks merged into `~/.codebuddy/settings.json` from the published contract; `/hooks` approval required; Beta upstream. No live gate | unknown | documented: remove takes harness hooks out and keeps foreign ones |
| ZCode | Coexist | `documented` | unknown here: `zcode` not on PATH this round | documented | hooks installed from the recorded contract; live ZCode session not re-run here, so not `enforced` | documented | measured: integrate tests. Uninstall restores `hooks.enabled` |
| Qoder CLI | Coexist | `contract` | measured: `qoder` 1.1.89 | documented: `-p`; not driven here | unknown: no harness stop gate | unknown | skill path |

Orca is not in the CC Switch 19. It stays `coexist`. A 2026-12-20 pane probe is in
[Integrations](integrations.md#orca-and-cc-switch--coexist).

## Upgrade drill (two pinned Claude Code versions)

No token budget was set for this round, so the drill is offline: no paid model turn.

Pinned versions already on this machine, not the npm copies (those binaries were unsigned and
were killed with exit 137):

- Claude Code `2.1.301`
- Claude Code `2.1.353`

Same task on both, in a scratch `HOME`, `HARNESS_HOME` and `CLAUDE_CONFIG_DIR`:

1. Each binary printed its version.
2. A foreign `Stop` hook was planted, then `harness integrate claude` ran.
3. The foreign hook stayed. Each file held 7 harness hooks and one harness `Stop`.
4. The same hook sequence ran: `session-start` printed the brief; `git push --force origin main`
   was refused (exit 2); `stop` with an open Definition of Done was refused (exit 2).
5. Each binary was then started with `-p` against a local stand-in that returns 401. Both wrote a
   new harness session file (`source: startup`), so SessionStart ran inside the real client. The
   model turn did not complete: no token budget was set, and the stand-in refused the request.

| Version | Foreign hook kept | Harness hooks | Force-push refused | Stop refused | Live SessionStart | Evidence |
|---|---|---|---|---|---|---|
| 2.1.301 | yes | 7 | exit 2 | exit 2 | yes, session `bf92d58e-5085-4f10-b6cb-d3cb650195c1` | `E-20261220-c0179a` (`--version`) |
| 2.1.353 | yes | 7 | exit 2 | exit 2 | yes, session `efddb4c8-c8ad-4ccb-9159-c4d381873cf9` | `E-20261220-afa7aa` (`--version`) |

Capability change between the two versions: none observed on this task. Cost: 0. Rollback: delete
the scratch homes. No second stop authority was installed.

## Adaptation order for #11

1. Keep Claude Code `enforced`. Keep ZCode `documented` until a live ZCode session is recorded here.
   Uninstall restores `hooks.enabled`. Do not add a second stop authority next to
   Orca or any peer harness.
2. Codex: the gates fired in the real client. Run `scripts/codex-gates.py` again after a Codex update.
3. Borrow adapters for Gemini CLI, OpenCode, Copilot and Antigravity — tools that already have
   hooks — when agent-hooks or agentseam is on PATH. Grok Build and CodeBuddy write hooks from
   their published contracts. Do not grow a new in-kernel dialect per vendor. Levels stay
   `experimental` until a live gate is recorded.
4. Contract + `harness drive` for Kimi Code, Hermes, OpenClaw, Pi, Oh My Pi, MiniMax, Qoder, dsh,
   WorkBuddy, until a live gate is recorded.
5. Claude Desktop stays `coexist`. CC Switch keeps provider switching.

## One function not to build

Do **not** rebuild CC Switch. Provider switching, local routing, aggregation, tray icons and usage
stats belong to CC Switch. harness routes by alias (`opus`, `haiku`, …) and never writes
`~/.cc-switch`.

Dependency: CC Switch 4.x on the machine, or the user edits the agent tool's own provider files.
Authorization: switching a provider can spend money; that stays a human decision. harness must not
call CC Switch to change providers.

A second avoid: do not vendor `agent-hooks` / `agentseam`. Borrow them when they are on PATH.
