# Design brief

[简体中文](design-brief.zh-CN.md)

harness was built from a written brief: what an engineer who works unattended has to get right. This
page keeps that brief next to the code. **Each requirement of the brief, what enforces it today, and —
where nothing does — the mechanism that will, and when.** Nothing here is counted as covered because a
page mentions it.

The org shape of that goal — leaders stay, seats run on tokens — is [Org](org.md).

The goal behind all of it, in the owner's words: *a general harness that replaces me for 100% of the
development work* — installed once per machine, hosting any number of engineers, each able to take work
of any size from a person of any engineering background and carry it to done, in any number of
repositories, on any model and any coding agent; the person stays at the front desk, deciding what
matters and what may not be undone.

## What harness is — and what it is not

Harness is a thin layer with two things in it: **the architecture** — what must be true of a piece of
work, who decides what, and what is recorded — and **the evolution loop** — how what is learned becomes
a check, a tool or a skill, verified on what was recorded before it existed. Everything else is
borrowed from a tool that already does it. Harness never grows a body of its own, and above all it is
never a coding agent.

| Harness keeps | Harness borrows |
|---|---|
| The record: a task, its Definition of Done, its evidence, its asks, its handoff, the decisions taken on it | The agent body — Claude Code, Codex, ZCode, dsh — driven through their own hook and permission interfaces, never rebuilt |
| The rules: what done means, what is asked first, what a claim cites, what only the human decides, what is learned into a tool | The work itself: harness writes the work order and starts the agent tool's own CLI (`delegate`, `drive`); what comes back is a claim. Long runs are LoopX's and the agent tools' own subagents |
| The gates that apply the rules — before a tool runs, before a task is put down | Memory: the engineer's notes are files that travel with the engineer, and recall is OpenViking's (experimental Mem0); the agent tools keep their own |
| The evolution loop: perceive from the record, propose, verify on replay and against the parity corpus, keep or revert | RSI search (Gear/Sage/RRSI/…): candidates + evidence only ([rsi-adapter](rsi-adapter.md)). Build, test and deploy: the repository's own tooling. Harness writes down what it is and generates the entry points (M14); it has no runner of its own |
| One hook dialect (context / exit 2) | Multi-vendor hook install: borrowed adapters (agent-hooks / agentseam), not a new dialect per CLI ([landscape](integrations-landscape.md)) |
| The brief and the report: what the agent and the human are told, in the shape the reader needs | Operations: the organization's own command line. Tokens and cost: what the agents report |
| | The interface: a dashboard and other companions are separate packages over the command line |

The rule for every module: name the external thing that already does it. Harness code is only the part
that decides, the part that records, and a thin bridge to that thing.

**The evolution loop is the point.** What the self-improving harnesses the project read about have in
common is one loop, and harness has its ingredients already — the evidence, the journal, the recorded
corpus, the grants. *Perceive* from the records of finished work: the same failure, the same correction,
a fix made by hand. *Propose* a change to harness's own artifacts — a check, a tool step, a skill, a
rule. *Verify* it on replay, against what was recorded before the proposal existed and against the
parity corpus, before anything depends on it. *Keep* it as an artifact in the repository, or *revert*
it. A decision that was right under the same guard is reused (H6), never asked again.

**What this changes in the port.** Nothing that 0.1 did is dropped: the Rust binary does all of it. What
the principle rules out is what the port was growing on the side — a runner of its own for build, test
and deploy (the generated scripts are the application, M14) — and what it must never grow: a driver of
models, a memory store beside the engineer's notes, a build system, a client where a maintained one
exists. Each module is one of three things: a decision, a record, or a thin bridge to a tool that does
the work.

## Where it stands

| Block | Requirements | Built | Partial | Advice | To build | Fixed in |
|---|---|---|---|---|---|---|
| 1. Engineering method | 16 | 2 | 7 | 7 | 0 | 0.4 |
| 2. Harness and authorization | 7 | 4 | 3 | 0 | 0 | 0.3 |
| 3. How to express | 2 | 1 | 1 | 0 | 0 | 0.3 |
| 4. What a model needs added | 11 | 7 | 4 | 0 | 0 | 0.3 |
| **All** | **36** | **14** | **15** | **7** | **0** | |

The counts are the rows below: M11, built in part, is counted under Partial. The table said 34 requirements
and 11 built until 2026-12-20; it had not been recounted since H7 and X1 were built.

Three requirements were added on 2026-12-18 from [the benchmark case](case-hotel-benefits.md), a real
task that took twenty-five days: A10, A11 and H7. They had no row before because nothing had shown the
need. A fourth, M14, came the same day from the owner's correction of row 13 of that case: what is
learned about a repository's toolchain has to become a deterministic tool, and self-improvement has to
include the tools themselves. (The first block had been counted with one advice row too many; there are
seven.)

Thirteen are built. Twelve are *process control*: Definition of Done, the three authorization rules,
the handoff, synchronization, workspace-relative references, memory, and — from 0.3 — the asks a task
makes of other people and the evidence a claim of done has to cite. The thirteenth is the shape of what
the agent says last (X1). What the brief says about doing the work *well* — method, the reader's view,
the cost of a model's attention — is mostly a page the agent may read. That is the gap the roadmap
closes.

How to read a row:

- **built** — a check or a gate enforces it; an agent cannot talk its way past.
- **partial** — the tool exists; the effect depends on the agent choosing it or on configuration.
- **advice** — a playbook says it; nothing checks.
- The last column names the release that closes the row, and the row says how.

"Built" also says where it is enforced. Until 0.2 that is Claude Code only: the hooks that carry the
gates are wired there and nowhere else. From 0.2 ZCode is wired too, with the limits its hook contract
imposes ([Integrations](integrations.md)).

**Current state (2026-12-23):** the sentences above are the 0.2 record. Current code and docs call
ZCode `documented`. Current code and docs call Grok Build, Antigravity, and CodeBuddy
`experimental`. Current code wires Grok Build and CodeBuddy as `experimental` from their published
contracts. Antigravity's native `hooks.json` is unwired; the borrowed adapter is used when
agent-hooks is on PATH, and Antigravity stays `experimental`. OpenCode and GitHub Copilot are
`experimental`. Their Stop is not simply wired. Current code installs the shared skill, and uses
the borrowed adapter only when agent-hooks or agentseam is on PATH. These tools are not equally
supported. No tool was raised to `enforced`. Counts are in A4.

**当前级别（2026-12-23）**：上面的句子是 0.2 的记录。当前代码与文档把 ZCode 称为 `documented`。
当前代码与文档把 Grok Build、Antigravity 和 CodeBuddy 称为 `experimental`。当前代码按公开契约把
Grok Build 与 CodeBuddy 接成 `experimental`。Antigravity 的原生 `hooks.json` 未接线；当 agent-hooks
在 PATH 上时使用借用适配器，级别仍是 `experimental`。OpenCode 与 GitHub Copilot 为 `experimental`。
它们的 Stop 并不是简单接上。当前代码安装共享 skill，并且只在 agent-hooks 或 agentseam 位于 PATH
上时使用借用适配器。这些工具的支持并不相同。没有把任何工具升到 `enforced`。计数见 A4。

## 1. Engineering method

| # | Requirement | Today | How it becomes a mechanism | Release |
|---|---|---|---|---|
| M1 | Priority: urgent × important | **built** — a task records why it is urgent and important and whether harm is under way; the board names what has no reason, and orders by harm under way, the human's stated order (`harness task order`), then severity and priority. A message, a deadline or stated harm re-ranks it, and the next prompt says what moved and why. A clock-mode change re-ranks only through the deadline behind it | A task states why it is urgent and why it matters, and whether the harm is already happening or only possible. A new message, a deadline or a mode change re-ranks the board — happening harm first, then the human's stated order — and the next prompt says what moved and why | 0.4 |
| M2 | Efficiency against quality: no over-verification | **partial** — `[risk.low]` and `[risk.high]` set the least a change is checked by, from the paths it touches and what is at stake; the human moves one task off that baseline in a sentence (`harness task depth`); `harness retro` shows the share of time that went to checks. Time left does not yet select checks or cap the minutes, and a project has to declare its levels | Every task carries a risk class (from the paths it touches); risk × time left selects the checks and caps the minutes spent verifying; `harness retro` shows the share of time that went to verification | 0.4 |
| M3 | … and no tunnel vision | **advice** — the stall rule stops an agent that hits the same wall ten times; "widen before you dig" is a page | A hook counts tool calls and time on one branch; past a share of what is left, or after the same command fails three times, it requires a one-line checkpoint: goal, where this branch stands, the other routes | 0.4 |
| M4 | Business architecture (Conway) | **advice** | The project declares which team owns which directory; a change that crosses two owners needs an owner map in its design note, and the stop gate refuses without it | 0.4 |
| M5 | Technical architecture: domains, repositories, services, clusters | **advice** | Architecture rules become project checks that fire on the paths they protect ("the domain does not import infrastructure", "no table or column without an approval") — the gates hotel-be runs by hand, declared once | 0.4 |
| M6 | Call chains: end to end, strong and weak dependencies | **advice** | A call-chain document is a required artifact of a task that touches a request path, with a lint: every dependency marked strong or weak, every weak one with its failure behaviour, every hop with an evidence id | 0.4 |
| M7 | Time-series analysis: timeline, correlation, root cause | **advice** — evidence and the journal are timestamped, which is raw material | a `timeline` command merges evidence, journal, git and deploy times into one timeline; hypotheses are recorded and marked proven or disproven; an RCA may cite only what was proven | 0.4 |
| M8 | Testing: unit → integration → API → end to end | **partial** — a `[[dod.item]]` with `when` makes a layer a required check, once somebody configures it | `harness init` detects the repository's test tools and writes the four layers; the risk class sets the lowest rung a task must reach, and skipping one needs a waiver on the record | 0.4 |
| M9 | Coding: readable first; performance as habit | **advice** | The repository's own linters and complexity gates become Definition-of-Done items by detection; a task of medium risk or more requires one independent review on the flagship tier, briefed with the coding playbook; a performance task requires a benchmark before and after | 0.4 |
| M10 | Long term over quick wins: debt, short-term support | **advice** | A debt ledger: principal, interest, repayment trigger, owner. A short-term arrangement carries an expiry in its code label and a task to remove it; an expired one is on the board until it is paid | 0.4 |
| M11 | Recursive self-improvement | **built in part** (the Rust binary) — the loop is one path: `harness evolve list` reads the signals from the record (a hand fix, a stall met twice, a correction heard twice, a claim sent back, each naming its evidence); `evolve queue` turns them and upstream pin changes into a ranked research queue (source, hypothesis, expected impact, budget, falsification condition; unknown estimates marked unknown; duplicates merged; rejected hypotheses back only on new evidence; an exploration allowance and manual scores; `evolve review` compares prediction with actual); `evolve replay` measures a check on the tree of the failing and the passing run, `evolve settle` measures a hand fix on this machine; `evolve keep` writes a verified check where it lives, as an owner decision, and `evolve revert` journals one that failed, so it is not proposed again. `harness lesson promote` stays for a rule that is only text. Not yet: the parity corpus as one of the measurements | What is learned becomes a tool or a check, never only a note in memory (M14). A fix met during a task becomes a change to the tool within that task, with the failing and the passing run as its evidence. The same stall, the same failure or the same correction twice is proposed from harness's own record as a change to a tool — perceived from the evidence, verified by the tool's own check and the gate and by replay against what was recorded before it existed, kept or reverted — and the human approves it as an owner decision | 0.2 (the loop); 0.5 (the parity corpus as a measurement) |
| M12 | Long memory | **built** — facts, feedback and references survive sessions and are recalled in the brief; semantic recall through OpenViking | Memory points to tools; what can run lives in a tool (M14). Check for shared rules before writing memory ([ORG-X0](#org-x0-put-project-rules-first-at-intake)) | — |
| M13 | Long tasks | **partial** — the handoff, `harness drive`, the LoopX bridge | A large task decomposes into subtasks with dependencies, each with its own Definition of Done; checkpoints carry it across sessions and machines | 0.5 |
| M14 | How a repository builds, tests and deploys is learned once — and then harness generates and maintains the tools | **partial** — built from 0.3: detection writes a manifest in the repository (`.harness/tools.toml` — the toolchains and their versions, the steps and their order, each with a time limit and a check that skips it when the machine is ready), and harness generates the whole set from it and keeps it: standalone `sh` scripts, skills, a README under `.harness/tools/`; a fix met in a task is learned into it with the two runs that showed the need (`harness tool learn`), and `harness tool check` names a file edited by hand. Not yet: a toolchain learned from a session's own failures, before anyone fixes it by hand | **Harness generates the whole set from the manifest and maintains it**: `setup`, `check`, `build`, `test` and `deploy` as scripts an agent, a person or CI runs with nothing but a shell, and the same knowledge as skills, for an agent that has to go beyond the deterministic path. What is learned the hard way is learned into the tool (`harness tool learn`): a step with its command, its check, and the two runs that showed the need — generated into scripts and skills again. First a skill, then an application: a skill is read by a model every time it is used; the application starts in milliseconds and never reads anything | 0.3 |
| M15 | Comment Sicko: restating comments become types or lint | **partial** — `comments::scan` flags restatements and keeps decision comments; nothing deletes yet | A reviewer-tier (or human) apply step removes the comment and, when possible, adds the type/lint that replaces it; optional DoD item `comments.clean` | 0.4 |
| M16 | Formal checks for concurrency and state machines | **partial** — `formal::init` writes a TLA+ skeleton; `formal::check` runs `tlc` when present; off unless the task language suggests it | Opt-in DoD / path globs; prove the check fails on a broken variant before trusting it; toolchain via `.harness/tools.toml` | 0.4 |

## 2. Harness and authorization

| # | Requirement | Today | How it becomes a mechanism | Release |
|---|---|---|---|---|
| H1 | One command line for the organization's operations (org-wide operations CLI — federated, not embedded) | **partial** — `harness` is one command; "operations" are a table in each project's `project.toml` | An operations catalogue in three scopes — engineer, organization, project — each entry declaring the scenario it belongs to, so authorization goes by declaration instead of by guessing from a command line; an existing organization CLI plugs in as a source | 0.5 |
| H2 | Every verification trail and artifact kept, at least three months | **partial** — the trail (command, output, exit code, commit) is kept with a 90-day floor; artifacts are kept only when named, a failed copy and a file over 64 MB are dropped in silence, and everything stays on that machine | Artifact directories are declared per project and snapshotted automatically; anything dropped is marked dropped, never skipped; evidence can be mirrored off the machine; the floor is 100 days | 0.5 |
| H3 | Environments are reclaimed | **partial** — leases exist and `harness gc` gives back what they hold, but an agent registers them by hand and `gc` is a command somebody runs | Hooks register what a session starts (a background process, a container, a worktree) as leases by themselves; the end of a session reclaims them and hunts for what was never registered, by process ancestry; an expired lease is reclaimed at the next hook | 0.3 |
| H4 | Reversible actions are allowed | **built** — nothing that can be undone is asked about or recorded | — | — |
| H5 | Irreversible actions: per scenario, remembered, tunable by the human | **built** — eight scenarios, tripwires that read a command line the way a shell runs it, standing grants, `policy.toml` for the human | — | — |
| H6 | The same ask approved three times in a row becomes automatic | **built** — a streak per scenario × scope × project; a denial resets it; grants are listed and revocable | — | — |
| H7 | What a core request path depends on is the human's decision | **built** (the Rust binary) — the contract's `[core]` table names the core paths and what a dependency line looks like; an edit that adds or removes such a line is asked about through the authorization there is, and what a shell wrote is held at the stop until an approval or the human's own triaged words cover it; a repository that declares nothing is asked nothing | A rule in the repository's contract names its core paths; a change that adds or removes a call there is an authorization scenario like any other — asked once, remembered | 0.3 |

## 3. How to express

| # | Requirement | Today | How it becomes a mechanism | Release |
|---|---|---|---|---|
| X1 | Pyramid: conclusion first, short, key points marked | **built** (0.3) — `harness report lint` checks a short lead, paragraphs short enough to be layers, a budget and a few bold points, and the stop gate checks the final message at **every** stop: one that fails again is the same wall, and the stall rule is the way out. The text every session loads states the rules in plain words: the outcome in one sentence, one layer at a time, no internal name without a line of explanation | Every stop is checked; the stall rule, not a free pass, is the way out. The budget is the reader's | 0.3 |
| X2 | Many views: for the engineer, the architect, quality, the lead; product and business | **partial** — eight audience skeletons exist, but harness does not know who it is talking to and nothing picks one | The engineer's file says who the human is and who else reads; a message is tagged with its reader and the stop gate judges it against that reader's budget; one command writes the whole set of views from one task record | 0.3 |

## 4. What a model needs added

| # | Requirement | Today | How it becomes a mechanism | Release |
|---|---|---|---|---|
| A1 | A Definition of Done: generic, plus per task, set at creation and changeable | **built** — eight generic items and `checks` when a change loosened its own verification, the project's, the task's own; changes are on the record | — | — |
| A2 | Driven by hooks, not by a person pushing | **built** (Claude Code; ZCode from 0.2) — the stop gate; a task is put down only on the human's word; `harness drive` where there is no hook | — | — |
| A3 | Token efficiency: the flagship thinks, a fast tier does | **partial** — roles map to tiers, `harness delegate` sends a bounded work order; nothing is measured | Tokens, cost and time are accounted per task and per tier from what the agents report; a budget by time mode sits next to the clock ("42% of the time, 61% of the tokens"); in standard and deep mode mechanical work must be delegated or the waiver must say why not | 0.3 |
| A4 | Model-agnostic, agent-agnostic, local and cloud interchangeable | **partial** — tiers are any CLI and model, state is files, one hook dialect; of twenty-five tools one is enforced, two documented, six experimental, ten carry a contract only, three coexist, two bridge, and one channel | The same dialect wired into ZCode (0.2); an MCP server form, so a tool without hooks still calls the gates | 0.2, 0.5 |
| A5 | A handoff per task, persisted and kept current | **built** — `HANDOFF.md` beside the task record; `harness checkpoint`; the `handoff` item | — | — |
| A6 | Key workspace text is synchronized | **built** — the `committed` and `pushed` items, `.harness/local/` ignored; task records live only in the engineer home and move as portable bundles (`harness task export` / `harness task import`) | — | — |
| A7 | Handoff references are workspace-relative | **built** — `harness handoff --check` refuses absolute, home and dead references | — | — |
| A8 | A front desk: one conversation, many tasks, every message modelled | **partial** — the inbox logs and triages every message; one task is in hand at a time | Parallel lanes: each task gets its own worktree and session, the front-desk conversation dispatches and summarizes; triage gains decisions and constraints as records; switching back to a task replays everything the human said about it | 0.3 |
| A9 | A strong sense of time | **partial** — every prompt carries the time, what is left and a mode; parallelism, waiting and verification depth for that mode are guidance | The mode sets hard numbers: how many lanes may run, how long an approval is waited for before the reversible route is taken and the human told, how deep verification goes; the wait budget follows whether the human is at the desk | 0.3 |
| A10 | What others must do is asked for first, not waited for last | **built** (0.3) — an ask is a record beside its task — what, who, by when — sent in the turn it is found; the brief carries the count waiting on others; the stop gate refuses a blocked task that has asked nobody and an ask left unsent past its grace; a report's waiting time is counted apart from work | — | — |
| A11 | A claim of done cites its evidence | **built** (0.3) — a sentence of the last message that says an outcome is reached must cite an evidence id or a commit; the citation is checked — the run exists, passed, and was made on the tree as it stands; the stop gate sends it back once and counts the later ones | — | — |

## 5. The tools it lives with

Claude Code, Codex, ZCode, Qoder, MiniMax Code, dsh, LoopX (long tasks), OpenViking (memory), Orca,
CC Switch and Key — each at the level that was actually verified, never the level that was hoped for.
[Integrations](integrations.md) has the table and what each level means.

## The benchmark

Everything above is judged against one real task: [a hotel-benefits feature across ten repositories that
took twenty-five days](case-hotel-benefits.md) and is not finished. Under harness the same task — the
same four source documents, the same baselines — is to reach *everything within the engineer's reach* in
two hours: every repository verified and pushed, every hop of the call chain tested, every merge request
open, every requirement row covered, every outside dependency already asked for, one generated report.
The case page has the numbers, the thirteen causes the records show, and which mechanism removes each.
[Economics](economics.md) maps those numbers onto four cost ledgers by who pays — session tax,
maintenance tax, human attention cost, coordination cost — and says what is measured today versus
what **A3** and **A9** still owe in 0.3.

## Why it is written in Rust

The hooks run on every tool call of every session, on every machine, for as long as harness is used:
their cost is paid thousands of times a day and it accumulates with the history they read. Measured on
one machine (a minimal hook that reads its input, a small state file and three rules; median of 30):

| | Rust | Go | Bun (TypeScript) | Node (TypeScript) | Python 3.12 | Python 3.9 |
|---|---|---|---|---|---|---|
| One invocation | **3.9 ms** | 6.0 ms | 15.6 ms | 61.6 ms | 19.9 ms | 29.9 ms |
| Memory | 3 MB | 6 MB | 17 MB | 84 MB | 17 MB | 11 MB |
| Binary | 1.5 MB | 2.7 MB | 62 MB | — | — | — |

The Python kernel as it was took 77–132 ms per hook, and grew with the message history: 94 ms with no
history, 433 ms with fifty thousand messages, because every hook replayed the whole log. The port moves
the floor and, in the same move, replaces the replay with an index. One binary with no interpreter is
also what makes "one command to install, works for years" true on a server that has no Python 3.9.

## Roadmap

| Release | What lands |
|---|---|
| **0.2 — The kernel in Rust** | The product is the Rust binary (no Python oracle, no cutover gate — there is no release yet); the model corrected (a machine hosts engineers, an engineer works in any repository); asks, claims, the tools harness generates and the evolution loop (A10, A11, M14, M11); ZCode hooks wired from the recorded contract, now `documented` because no live ZCode session was re-run here; uninstall restores `hooks.enabled`; this brief as the honest record |
| **0.3 — The patches made real** | Time sense with hard numbers (A9); token and cost accounting (A3); environments reclaimed by the hooks themselves (H3); the pyramid checked at every stop and for the reader (X1, X2); parallel lanes and the front desk (A8); what a core path may depend on (H7); what the generated tools still owe (M14); **intake** (goal + done + evidence → task draft); **decisions ledger** (each micro-change keep/discard with evidence, dawn `show-work`) |
| **0.4 — Method as mechanism** | Priority with reasons and re-ranking (M1); verification depth by risk × time (M2); the widen-before-you-dig hook (M3); owner maps, architecture rules, call-chain artifacts, the timeline tool, the test ladder, the independent review, the debt ledger (M4–M10); **Comment Sicko** (M15: restating comments → lint/types); **formal/TLA+** (M16: optional TLC for retry/state-machine tasks); **interrogate** (read-only review where every claim cites a failing run); **correct --prove** (lesson promotion must hang red on a bad tree first) |
| **0.5 — The organization** | **Meta harness** ([meta-harness](meta-harness.md)): universal core manages org-level self-iteration — pack sync/manifest, `evolve keep` → org git, rev roll-out, EKB → keep, RSI; H1 operations catalogue; H2 evidence mirror; M11 at org scope; M13 decomposition; MCP (A4); org packs via templates + **pack create** ([data-organization](data-organization.md)); archive to enterprise KB; companions over the CLI |

### ORG-X0 Put project rules first at intake

**[#163](https://github.com/Danceiny/harness/issues/163) · P1 · [Organization track #154](https://github.com/Danceiny/harness/issues/154) · [Original roadmap #164](https://github.com/Danceiny/harness/pull/164)**

“Whenever we add an export field, update the example.” On that first request, find the export
guidance and test. Cite the existing rule or fill the gap and verify it. The user should never
have to add “please put that in the repository.”

| Stage | Acceptance criteria |
|---|---|
| 1. Before writing memory | Check tasks, changes, decisions and feedback for requirements that apply to future contributors. Split mixed instructions. Keep one-off exceptions in the task and personal preferences out of Git. For shared rules, store at most an authorized pointer after verifying the repository source. |
| 2. Check for misses | Compare captured instructions with their recorded scope. Replay the same rule as a personal preference and as an unscoped change. Both should trigger review. Genuine personal and one-off controls should pass. Where hooks are missing, allow sanitized manual intake and report unobserved coverage as unknown. |
| 3. Verify the source | Require a committed, reachable rule or check. A memory entry, an uncommitted file, a broken link or a missing test name cannot satisfy it. Keep unresolved requirements visible after interruption. Distinguish branch evidence from adoption on the default branch. |

**Primary measure.** Independently label the captured requirements. Report how many clear project
requirements had valid repository evidence on the first pass, divided by all such requirements.
Count memory-only outcomes, missed classifications and private instructions committed in error separately.

**Follow-up test.** In a fresh clone with an empty home, ask another agent only to add a price
field. Check that it updates the example unprompted. Remove the update and verify the test fails,
then restore it and verify it passes. Repeat in both directions with two real tools on the default
branch after merge. Leave each untested direction unverified.

**Related work.** Turn executable corrections into regression cases under
[#31](https://github.com/Danceiny/harness/issues/31). Approved rules can supply export examples
for [#159](https://github.com/Danceiny/harness/issues/159) and cross-organization trials for
[#160](https://github.com/Danceiny/harness/issues/160). Both can start with synthetic examples.

### Poteto gaps (plain language)

Worked on branch `rust/poteto-gaps` in parallel with the 0.2 port. Library modules land first; CLI wiring waits for the command surface on 0.2.

| Want | Module | When |
|---|---|---|
| Dispatch with only goal, done, and evidence | `intake` | 0.3 |
| Overnight each change is keep or discard; morning one-page review | `decisions` | 0.3 |
| Delete comments that only restate code | `comments` | 0.4 |
| TLA+/TLC for concurrency, off by default | `formal` | 0.4 |
| Cursor support | — | not doing |

## What is not covered

Stated so nobody assumes otherwise:

- **Judging the work itself.** harness holds an agent to a Definition of Done; a wrong or shallow
  definition still passes. From 0.4 a task of some risk gets an independent review, which narrows this;
  the acceptance items remain the human's lever.
- **Taste that cannot be checked.** Readability and elegance are reviewed, not measured. harness makes
  the review happen and keeps what the repository's own tools can check; it cannot make the code good.
- **Isolation.** Tripwires restrain an agent acting in good faith; they are not a sandbox. What they do
  not see — commands built at run time, scripts run by name — is listed in
  [Authorization](authorization.md#what-it-does-not-catch).
- **Windows.** POSIX only for now.
- **A live Codex session and a live OpenViking server** were not available when those integrations were
  built; both follow the published contracts and are tested against stand-ins.
