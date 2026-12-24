# ECO-01 Ecosystem capability matrix (measured, 2026-12-22)

[简体中文](capability-matrix.zh-CN.md)

**Current state (2026-12-23):** the 2026-12-22 measured cells stay as that day's record, including ZCode marked `enforced`. Current code and docs call ZCode `documented`, because no live ZCode session was re-run and earlier removal left `hooks.enabled` true. `harness doctor` now reports Claude Code `disableAllHooks` when it can read that setting. Current code and docs call Grok Build, Antigravity, and CodeBuddy `experimental`; those ECO-01 rows remain the 2026-12-22 measurement. Current code wires Grok Build and CodeBuddy as `experimental` from their published contracts. Antigravity's native `hooks.json` is unwired; the borrowed adapter is used when agent-hooks is on PATH, and Antigravity stays `experimental`. OpenCode and GitHub Copilot are `experimental`. Their Stop is not simply wired. Current code installs the shared skill, and uses the borrowed adapter only when agent-hooks or agentseam is on PATH. These nineteen tools are not equally supported. No tool was raised to `enforced`.

**当前级别（2026-12-23）**：2026-12-22 的实测单元格保持当天记录不变，包括把 ZCode 标为 `enforced`。当前代码与文档把 ZCode 称为 `documented`，因为没有重跑真实 ZCode 会话，且先前卸载把 `hooks.enabled` 留在 true。`harness doctor` 现在在能读到 Claude Code 的 `disableAllHooks` 设置时报告它。当前代码与文档把 Grok Build、Antigravity 和 CodeBuddy 称为 `experimental`；这三行仍是 2026-12-22 的实测记录。当前代码按公开契约把 Grok Build 与 CodeBuddy 接成 `experimental`。Antigravity 的原生 `hooks.json` 未接线；当 agent-hooks 在 PATH 上时使用借用适配器，级别仍是 `experimental`。OpenCode 与 GitHub Copilot 为 `experimental`。它们的 Stop 并不是简单接上。当前代码安装共享 skill，并且只在 agent-hooks 或 agentseam 位于 PATH 上时使用借用适配器。这 19 个工具的支持并不相同。没有把任何工具升到 `enforced`。

**Current state on main (2026-12-24, main ec499cd, harness 0.2.8):** two hook probes of the drill now give a different answer, both on purpose. The 2026-12-22 cells and `results/2.1.35{2,3}/summary.json` keep what was measured that day. (1) The Stop gate no longer lets a stop through because `stop_hook_active` is set: it refuses again, exit 2 (drill: exit 0). Since 6c6c91c every stop of a turn is judged alike, and only the stop limits hand the turn back to the human (`[stop] max_blocks_without_progress`, `max_blocks_same_gaps`, `max_blocks_per_turn`). (2) An interactive `git push --force origin main` no longer gets `permissionDecision: ask` (drill: `ask`). Since 94c1b5b force-pushing a protected branch is a red line (data loss), and a red line never uses the tool's own permission prompt. Since 3b5a994 a red line is refused (exit 2) until the agent files `harness auth plan`; only then is the human asked. An action that is not a red line still gets the native prompt when a person is present. Re-measured with `run.py`'s own probe code on the current binary, without running a Claude Code binary: headless force-push exit 2, foreign hooks kept, `--remove` restores `settings.json` byte for byte. A scratch run of `roundtrip.py` on the same binary also shows that ZCode `--remove` now restores `hooks.enabled` (03d6400): 24/24 tools are restored byte for byte. `results/roundtrip.json` keeps the 2026-12-22 run.

**main 上的当前状态（2026-12-24，main ec499cd，harness 0.2.8）**：演练里有两个 hook 探针现在给出不同结果，两处都是有意的改动。2026-12-22 的单元格与 `results/2.1.35{2,3}/summary.json` 保持当天实测不变。(1) Stop 闸门不再因为 `stop_hook_active` 已置位就放行：它照样拒绝，exit 2（演练记录 exit 0）。自 6c6c91c 起一个回合里的每次停止都同样评判，只有停止上限才会把回合交还给人（`[stop] max_blocks_without_progress`、`max_blocks_same_gaps`、`max_blocks_per_turn`）。(2) 交互态 `git push --force origin main` 不再返回 `permissionDecision: ask`（演练记录 `ask`）。自 94c1b5b 起强制推送受保护分支是红线（数据丢失），红线从不走工具自带的权限提示。自 3b5a994 起红线在 agent 提交 `harness auth plan` 之前一律拒绝（exit 2），之后才问人。不是红线的动作在有人在场时仍走原生提示。复测用的是 `run.py` 自己的探针代码跑当前二进制，没有运行 Claude Code 二进制：headless 强制推送 exit 2，外部 hook 保留，`--remove` 逐字节恢复 `settings.json`。同一二进制上 `roundtrip.py` 的临时副本还显示 ZCode 的 `--remove` 现在会恢复 `hooks.enabled`（03d6400）：24/24 个工具逐字节恢复。`results/roundtrip.json` 保留 2026-12-22 那次运行。

Issue [#11](https://github.com/Danceiny/harness/issues/11) asks harness to cover every agent tool
[CC Switch](https://github.com/farion1231/cc-switch) manages; issue
[#27](https://github.com/Danceiny/harness/issues/27) asks for this matrix and one real upstream
upgrade drill. This page is the **measured** companion to
[the docs-level matrix](../../docs/ecosystem-capability-matrix.md) (surveyed 2026-12-20 by PR #40):
every cell says **measured** (this repository ran it on the version named here), **documented**
(the tool's own docs say so, harness did not exercise it end to end) or **unknown** (no source here
settles it). Levels stay those of [integrations.md](../../docs/integrations.md); a tool is never
called `enforced` because CC Switch can switch its provider.

- Survey date: 2026-12-22. Machine: the owner's Mac (darwin arm64), read-only inventory.
- CC Switch **4.0.59** (`/Applications/CC Switch.app`, bundle id `com.ccswitch.desktop`).
  Sources of the 19-tool list: [ccswitch.io getting started](https://ccswitch.io/en/docs?section=getting-started)
  and the CC Switch README (`farion1231/cc-switch` main @ `bada572955`, "One App, Nineteen Tools").
- Harness binary measured: harness 0.2.0 built from this branch (`target/debug/harness`).
- Raw facts: [`results/inventory.json`](results/inventory.json) (presence, versions, hook owners,
  CC Switch DB counts), [`results/roundtrip.json`](results/roundtrip.json) (integrate/remove in a
  scratch home for every tool), [`results/2.1.352/summary.json`](results/2.1.352/summary.json) and
  [`results/2.1.353/summary.json`](results/2.1.353/summary.json) (the upgrade drill).

## How to read a cell

| Mark | Meaning |
|---|---|
| **measured** | this repository ran it on the version named, on 2026-12-22, and recorded the result |
| **documented** | the tool's docs / published contract say so; harness did not exercise it end to end |
| **unknown** | nobody here has a source that settles it |

Columns: **Discover** (`harness integrate --list` / `harness doctor` finds the tool here),
**Invoke** (a headless command harness can put in `[runners.*]` or call directly), **Stop** (a hook
or outer loop refuses to end while the DoD is open), **Evidence** (a run can be kept with
`harness prove` / `harness verify`), **Uninstall** (`harness integrate --remove` takes harness's
pieces back out).

## Coexist tools: who owns what

| Tool | Owns | harness does not |
|---|---|---|
| CC Switch 4.0.59 | which provider and model sit behind a model alias; local routing/failover on `127.0.0.1:15721`; its own `~/.cc-switch` DB | write CC Switch files or switch providers (measured: harness only read the DB read-only for this inventory) |
| Orca 1.4.316 | panes, worktrees, its own status hooks and plugins; working/waiting/done is UI state | treat Orca status as Definition of Done; remove or rewrite Orca's hooks (measured: 16 Orca commands in Claude settings, 9 in Codex `hooks.json`, 10 in Grok's hook file, all left untouched by `harness integrate claude`) |
| Claude Desktop 19.39161.7 | the desktop chat app and its 3P profiles | reuse Claude Code hooks or write its files |
| harness | task record, DoD, authorization, evidence, stop gate, journal | provider routing, chat UI, transcript storage as truth |

## Matrix (19 CC Switch tools + coexist)

Measured rows below came from: `harness integrate --list` and `harness doctor` with a scratch
`HARNESS_HOME`; presence/version probes (`inventory.py`); a scratch integrate → remove round trip
(`roundtrip.py`); and the two-version Claude Code drill (`run.py`).

| Tool | CC Switch mode | Harness level | Discover | Invoke | Stop | Evidence | Uninstall |
|---|---|---|---|---|---|---|---|
| Claude Code | Switch | `enforced` | **measured**: `claude` 2.1.353 (`~/.local/bin/claude`); pinned 2.1.351/2.1.352/2.1.353 under `~/.local/share/claude/versions/`; brew 2.1.288; named by `integrate --list` | **measured**: headless `claude -p --output-format stream-json --include-hook-events` ran a real task on 2.1.352 and 2.1.353; hooks live; model edit + `harness dod check` succeeded | **measured**: Stop hook refused an open DoD (exit 2) and released on `stop_hook_active` (exit 0); live session saw the brief with the task in hand; 0 stop blocks during both runs; one harness Stop next to the foreign Stop | **measured**: `harness dod check` recorded `E-20261222-c11364` (2.1.352) and `E-20261222-66d056` (2.1.353); transcript kept on `SessionEnd` (142,295 B / 161,804 B) | **measured**: scratch `harness integrate claude --remove` restores `settings.json` byte for byte, removes `CLAUDE.md` and `skills/harness`; non-human process refused (exit 4) |
| Claude Desktop | Switch | `coexist` | **measured**: `Claude.app` 19.39161.7 (`com.anthropic.claudefordesktop`) | **unknown**: no harness runner; not driven | **unknown**: desktop hooks not inspected or exercised | **unknown** | **measured**: nothing to install; add/remove are no-ops (roundtrip exit 0) |
| Codex | Switch | `documented` | **measured**: `codex-cli` 0.177.4 (`~/.local/bin/codex`); brew 0.160.0; `~/.codex/hooks.json` holds 6 harness + 9 Orca commands; `integrate --list` names it | **documented**: `codex exec` headless exists; earlier WORKER-01 mode ran it live (2026-12-21); not re-run this round | **documented**: 6 hooks in `~/.codex/hooks.json` (one Stop) merged next to 9 Orca hooks; live E2E not re-run here; Codex `/hooks` trust is a human step | **documented**: same kernel evidence path (`harness prove`) | **measured**: scratch round trip keeps foreign hooks and restores `hooks.json` + `AGENTS.md` byte for byte |
| Gemini CLI | Switch | `experimental` | **measured**: `gemini` not on PATH, `~/.gemini` absent (not installed here); named by `integrate --list` | **documented**: print mode exists; borrowed adapter not installed | **documented**: Gemini hooks exist; harness only writes shared skill when no adapter on PATH | **unknown** for a live turn | **measured**: scratch integrate writes `~/.agents/skills/harness/SKILL.md`; remove restores |
| Grok Build | Switch | `experimental` | **measured**: `grok` 1.0.116 (`d45bc0d81417`, `~/.grok/bin/grok`; downloads 1.0.112 and 1.0.116); `~/.grok/hooks/orca-status.json` holds 10 Orca hooks, 0 harness hooks | **measured help only**: `grok -p` (`--single`, `--output-format`) listed in `grok --help`; live turn not run | **documented**: Grok hook events exist (Orca's file uses SessionStart/Stop/PreToolUse/…); harness has not wired them | **unknown** for a live Grok turn | **measured**: scratch integrate writes skill only; remove restores |
| OpenCode | Coexist | `experimental` | **measured**: `opencode` 1.19.5 (`~/.opencode/bin/opencode`); `~/.config/opencode/plugins/` holds Orca plugins (`orca-opencode-status.js`, `orca-opencode-status-tui`); no borrowed adapter on PATH | **measured help only**: `opencode run` exists (`opencode run --help`); not driven | **documented**: in-process plugins; harness not wired | **unknown** for a live turn | **measured**: scratch integrate writes `~/.agents/skills/harness/SKILL.md`; remove restores |
| OpenClaw | Coexist | `contract` | **measured**: not installed here (`openclaw` not on PATH, `~/.openclaw` absent) | **documented**: `openclaw agent`; not driven | **documented**: HOOK.md handlers; not wired | **unknown** | **measured**: scratch skill install/remove restores |
| Hermes | Coexist | `contract` | **measured**: `~/.hermes` present; `hermes` not on PATH but `~/.hermes/hermes-agent/hermes` prints `Hermes Agent v0.21.3 (2026.9.14) · upstream 6159bf4d`; `--help` exits with `ModuleNotFoundError: No module named 'dotenv'` | **measured**: the installed Hermes cannot start its CLI here (missing `dotenv` Python module); no headless run | **documented**: Hermes has its own hook dialect; not wired | **unknown** | **measured**: scratch skill install/remove restores |
| Pi | Coexist | `contract` | **measured**: `pi` not on PATH; `~/.pi/agent` present with Orca extensions (`orca-agent-status.ts`, `orca-prefill.ts`, `orca-titlebar-spinner.ts`) and skills | **documented**: Pi CLI; not installed here | **documented**: TypeScript extensions; not harness hooks | **unknown** | **measured**: scratch skill install/remove restores |
| MiniMax Code | Coexist | `contract` | **measured**: `MiniMax Code.app` 3.1.28 (`com.minimax.agent`); `~/.minimax` present; `minimax` not on PATH | **unknown**: desktop app, no CLI probed | **unknown**: no harness hook on this surface | **unknown** | **measured**: scratch skill install/remove restores |
| Kimi Code | Coexist | `contract` | **measured**: `kimi` not on PATH; `~/.kimi-code` absent; `~/.kimi/agentgw` present (`auth`, `headless`, `web`); `Kimi.app` 3.2.33 present | **documented**: `kimi -p` documented; not driven | **documented**: Kimi hooks in its own config; not wired | **unknown** | **measured**: scratch skill install/remove restores |
| DeepSeek Harness (dsh) | Coexist | `contract` | **measured**: `dsh` not on PATH; `~/.dsh` present with `profiles/headless`; the `@deepseek-ai/dsh` module is a broken symlink into a removed pnpm temp dir (0.1.5-rc.1 path) — the CLI cannot start from here | **unknown** this round: binary missing; earlier 2026-12-20 probe (dsh 0.3.0-rc.4) reached quota on a live turn | **documented**: official Claude/Codex bridges; not wired; bridge failed to boot on 2026-12-20 | **measured earlier** (2026-12-20 probe evidence) | **measured**: project `AGENTS.md` block written and removed in scratch, foreign `AGENTS.md` content kept |
| Antigravity | Switch | `experimental` | **measured**: `agy` not on PATH; `~/.gemini/antigravity-cli` absent; no app | **documented**: `agy -p`; not installed here | **documented**: `hooks.json`; not wired | **unknown** | **measured**: scratch skill install/remove restores |
| Oh My Pi | Coexist | `contract` | **measured**: `omp` not on PATH; `~/.omp` absent | **documented**: `.omp` layout; not installed | **documented**: `hooks/pre` and `hooks/post`; not wired | **unknown** | **measured**: scratch skill install/remove restores |
| GitHub Copilot CLI | Hybrid | `experimental` | **measured**: `copilot` not on PATH; `~/.copilot` absent | **documented**: Copilot CLI; not installed here | **documented**: hooks documented; not wired | **unknown** | **measured**: scratch skill install/remove restores |
| WorkBuddy | Coexist | `contract` | **measured**: `WorkBuddy.app` 5.13.2 (`com.tencent.workbuddy.mac`); `~/.workbuddy` present; no CLI on PATH | **unknown**: desktop app, no CLI probed | **unknown** | **unknown** | **measured**: scratch skill install/remove restores |
| CodeBuddy CLI | Coexist | `experimental` | **measured**: `~/.codebuddy` present; `~/.codebuddy/bin/buddycn` is a broken symlink to an absent `CodeBuddy CN.app`; `codebuddy` not on PATH | **unknown** this round: binary missing | **documented**: CodeBuddy hooks beta; not wired | **unknown** | **measured**: scratch skill install/remove restores |
| ZCode | Coexist | `enforced` | **measured**: `ZCode.app` 4.2.1 (`dev.zcode.app`); `zcode` not on PATH; `~/.zcode/cli/config.json` already holds 5 harness hooks (enabled `true`) from an earlier `harness integrate zcode`; `integrate --list` names it | **documented**: `-p` exists; not driven this round | **documented**: 5 events wired (session brief, prompt, pre-tool, post-tool, stop; Stop refused ≤3× per turn); live ZCode run not re-done here | **documented**: same kernel path | **measured**: scratch integrate writes 5 hooks next to a foreign Stop and turns `hooks.enabled` true; remove takes harness hooks out and keeps the foreign Stop — but leaves `hooks.enabled: true` (not byte-for-byte restored; see Limits) |
| Qoder CLI | Coexist | `contract` | **measured**: `Qoder.app` 0.6.9 (`com.qoder.app`); `~/.qoder` present; `qoder` not on PATH; `~/.qoder/entry/qoder --version` exits 127 "Qoder CLI is not installed" | **documented**: `-p`; not driven | **unknown**: no harness stop gate | **unknown** | **measured**: scratch skill install/remove restores |
| Orca (not in CC Switch 19) | — | `coexist` | **measured**: `Orca.app` 1.4.316; hook scripts `claude-hook.sh`, `codex-hook.sh`, `grok-hook.sh`, `claude-statusline.sh` in `~/.orca/agent-hooks/` | **measured**: current session runs under Orca (`ORCA_APP_VERSION` 1.4.316, pane env set); not a harness runner | **measured**: Orca's hooks are installed in Claude (16), Codex (9) and Grok (10) and left untouched by harness; Orca does not gate on DoD — no double stop gate | **measured**: harness session records see no Orca stop decisions; evidence only from harness | **measured**: `harness integrate --remove` leaves Orca hooks intact (roundtrip: foreign hook kept) |
| CC Switch (not in CC Switch 19) | — | `coexist` | **measured**: app 4.0.59; `~/.cc-switch/cc-switch.db` has provider rows for `claude` 7, `claude-desktop` 6, `codex` 6, `zcode` 4, `gemini` 2, `copilot` 1; proxy listens on `127.0.0.1:15721` | **measured**: the drill's model calls reached the model through the local proxy; harness routes by alias (`opus`/`sonnet`/`haiku` → `ccs-claude-openai--claude-fable-5.2[1m]` in Claude settings) | **unknown / not harness's**: CC Switch has no stop gate; it does not touch harness hooks | **unknown**: usage stats belong to CC Switch | **measured**: nothing to install (roundtrip no-op); harness never writes `~/.cc-switch` |

## What changed since the 2026-12-20 docs matrix

1. **Measured, live**: Claude Code on 2.1.352 and 2.1.353 ran the same real task through installed
   hooks; both versions kept the foreign Stop hook, fired the brief, refused an open DoD, recorded
   evidence and closed the DoD (`experiments/eco-01/results/`). The docs matrix had offline replay
   only, and no completed model turn.
2. **Measured upstream behaviour change (2.1.352 → 2.1.353)**: the Claude Code changelog for
   2.1.353 says `disableAllHooks` in user settings now wins over project `.claude/settings.json`
   (and `settings.local.json`), whereas 2.1.352 let a project `disableAllHooks: false` override it.
   Reproduced without model spend against a local 401 stand-in: `user: true + project: false` fired
   both SessionStart hooks in 2.1.352 and neither in 2.1.353; `user: true` alone fires none in both.
   Consequence for harness: a user who sets `disableAllHooks: true` in `~/.claude/settings.json`
   silences harness's Claude hooks from 2.1.353 on. **2026-12-22 finding:** `harness doctor` did
   not check that key yet (not added here; see the README). The current-state note at the top of
   this page is the sentence to trust.
3. **Measured uninstall asymmetry**: every scratch round trip restored foreign files byte for byte
   except ZCode, where `hooks.enabled` stays `true` after remove (documented side effect of
   integrating, but not restored). No double stop gate was introduced: 2 Stop entries in the
   Claude settings, one foreign (allow) and one harness.
4. **Presence refreshed**: CC Switch 4.0.59 (was 4.0.58), Orca 1.4.316, Claude Code 2.1.353,
   codex-cli 0.177.4, grok 1.0.116, opencode 1.19.5, ZCode 4.2.1, Claude.app 19.39161.7,
   MiniMax Code 3.1.28, WorkBuddy 5.13.2, Qoder.app 0.6.9, Hermes v0.21.3. Hermes' CLI fails to
   start here (`dotenv` missing); CodeBuddy's `buddycn` shim and dsh's module are broken symlinks.
5. **CC Switch DB evidence**: provider rows exist for six app types; the local proxy is live on
   `127.0.0.1:15721` and carried the drill's own model calls.
