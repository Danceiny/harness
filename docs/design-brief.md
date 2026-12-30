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
| 1. Engineering method | 16 | 3 | 13 | 0 | 0 | 0.4 |
| 2. Harness and authorization | 8 | 5 | 3 | 0 | 0 | 0.3 |
| 3. How to express | 2 | 2 | 0 | 0 | 0 | 0.3 |
| 4. What a model needs added | 11 | 6 | 5 | 0 | 0 | 0.3 |
| **All** | **37** | **16** | **21** | **0** | **0** | |

**Every row was read against the code again on 2026-12-24, at `0491cb0`, H7 again on 2026-12-25 for #266, H2 and M11 again on 2026-12-28 for #265 and #259, M6 again on 2026-12-28 for #187, and M15 and M12 again on 2026-12-28 for #14.**
Three rows went down: long memory (M12), core-path dependencies (H7) and the handoff (A5) are partial, because the
check stops short of what the row asks; H7 went back up to built when #266 closed its gaps, and M11 went up to built
when #259 put the golden corpus into the independent re-check. Four went up from
advice: owner maps (M4), architecture checks (M5), review (M9) and debt (M10); the last advice row, no tunnel vision
(M3), went up to partial when #257 added the route note. A test
now holds the counts, the status of each row and its page together.

What is built is process control: what may not be undone, what done means, asking others early, keeping work
committed and pushed, and the shape and evidence of the last message. Doing the work *well* is where the gaps are. No method
row is enforced from end to end.

Four rows came later than the brief, on 2026-12-18. The [benchmark case](case-hotel-benefits.md) showed the need for
A10, A11 and H7, and the owner's reading of its row 13 added M14.

**Each requirement has a page** with its design, its implementation and its evaluation: what enforces it, in which file;
what is left, with a condition for done; how it is measured; what was run, and what that cannot show. The number
in a row links to it.

How to read a row:

- **built** — a check or a gate enforces it; an agent cannot talk its way past.
- **partial** — the tool exists; the effect depends on the agent choosing it or on configuration.
- **advice** — a playbook says it; nothing checks.
- Issues cover what is left, on built rows too. The last column names the release planned for the row; a dash means
  nothing is scheduled.

"Built" also depends on the agent tool. Claude Code and Codex have their gates proven in the real client
(`enforced`). ZCode is wired from its published contract (`documented`), and no live session has shown its gates firing. Six tools
are `experimental`, and the rest are only told the rules or stay beside harness. A4 has the counts,
[Integrations](integrations.md) what was run for each tool.

## 1. Engineering method

| # | Requirement | Today | How it becomes a mechanism | Issues | Release |
|---|---|---|---|---|---|
| [M1](requirements/M1-priority.md) | Priority: urgent × important | **partial** — a task records why it is urgent and important and whether harm is under way. The board puts harm under way first, then the human's stated order between the tasks they named, then severity, and the next prompt says what moved — naming that order only when it is what holds a task back. A missing reason is shown, not refused | A task states why it is urgent, why it matters, and whether harm is under way or only possible. Harm under way comes first, then the human's order; the next prompt says what moved and why | [#185](https://github.com/Danceiny/harness/issues/185) | 0.4 |
| [M2](requirements/M2-verification-depth.md) | Efficiency against quality: no over-verification | **partial** — `[risk.low]` and `[risk.high]` set the least a change owes, the human moves one task off that baseline in a sentence, and `harness retro` shows the share of time spent on checks. Time left caps only the checks a project marks as further, and it has to declare its levels. The 30% in that cap is still the time-sense playbook's figure: measured, it binds only in the short modes and has never capped a check in this repository, which declares none | Changed paths, severity and layer give a risk class with least checks that time never lowers. Time left limits only the checks beyond them; `harness retro` shows the share of time spent on checks | [#185](https://github.com/Danceiny/harness/issues/185), [#195](https://github.com/Danceiny/harness/issues/195), [#105](https://github.com/Danceiny/harness/issues/105) | 0.4 |
| [M3](requirements/M3-no-tunnel-vision.md) | … and no tunnel vision | **partial** — each failed tool call records a digest of its normalized command; three failures of one command in a row with no edit in between, or a share of the time left since the last checkpoint, adds a note asking for a one-line `harness checkpoint`. A note only, never a refusal; no real-session false-alarm rate is published yet | A repeated failure of one command, or a share of the time left spent on one branch, asks for a one-line checkpoint: goal, where this stands, other routes. A note first, a refusal only if replay supports it | [#257](https://github.com/Danceiny/harness/issues/257) | 0.4 |
| [M4](requirements/M4-business-architecture.md) | Business architecture (Conway) | **partial** — with `[[owners.area]]` declared, a change across two owners cannot close until the handoff's owner map names both, with no cell left open. Removing an area is asked about. `harness doctor` says when none are declared, and `harness bootstrap --boundaries` drafts them from CODEOWNERS | A false-alarm rate from real changes, here and in projects with several teams | [#186](https://github.com/Danceiny/harness/issues/186), [#258](https://github.com/Danceiny/harness/issues/258) | 0.4 |
| [M5](requirements/M5-technical-architecture.md) | Technical architecture: domains, repositories, services, clusters | **partial** — any command can be a required check on the paths it protects, and cannot be weakened quietly. A rule with samples has to fail on the bad one and pass on the good one first, and the check for a known architecture tool is drafted. Path approvals miss shell writes | Check protected paths at the stop too | [#186](https://github.com/Danceiny/harness/issues/186) | 0.4 |
| [M6](requirements/M6-call-chains.md) | Call chains: end to end, strong and weak dependencies | **partial** — a change under `[core] path` or `[core] chain` cannot close without a hop table in the handoff. The check names the hop with a missing cell, a time over the limit, stacked retries, or a caller nothing reaches, and a hole the table does not own. Strong or weak is read from what catches the failure, a handler away from the call included; `harness chain --against` contradicts a strength the Python does not support, and answers `unknown` rather than guess | A false-alarm rate from a real service; a strength rate from repositories nobody here wrote; a Python draft that finds more of the hops | [#187](https://github.com/Danceiny/harness/issues/187) | 0.4 |
| [M7](requirements/M7-timeline-root-cause.md) | Time-series analysis: timeline, correlation, root cause | **partial** — `harness timeline` merges commits, runs, events and imported files on one clock and marks what nobody recorded. A hypothesis is confirmed only by a run with the cause and one without, and a root cause may cite only a confirmed one. One incident of this repository has been replayed; nobody has investigated a new one with it | Measure whether it shortens an investigation: the same incident with and without it | [#188](https://github.com/Danceiny/harness/issues/188) | 0.4 |
| [M8](requirements/M8-test-ladder.md) | Testing: unit → integration → API → end to end | **partial** — `harness init` drafts the test levels it finds and names the missing ones. A check carries its level, and a high-risk change stays open until one at the asked level passes or you waive it. The level is a label nobody verifies, and no team has used it | Recognition measured on 20 labelled repositories; one team using it on its own high-risk paths | [#189](https://github.com/Danceiny/harness/issues/189) | 0.4 |
| [M9](requirements/M9-readable-code.md) | Coding: readable first; performance as habit | **partial** — a risky change is signed by another session, a linter nobody runs is named and drafted as a check, and a task that promises speed shows two comparable runs. False alarms are counted in this repository only | False alarms published from other repositories; findings counted per review; a claim of speed in the final message is noticed | [#190](https://github.com/Danceiny/harness/issues/190), [#185](https://github.com/Danceiny/harness/issues/185) | 0.4 |
| [M10](requirements/M10-long-term.md) | Long term over quick wins: debt, short-term support | **partial** — a debt is a task with cost, owner, date or trigger, tied to a marker in the code; it is named when due, needs a reason to be put off, and closes when a commit took the marker out. A waiver above the ladder's lowest class must carry a date; when it runs out the item re-opens and the stop is refused, renewals are counted and from the second the human decides. No real debt has been worked off with it, and no waiver has been renewed in real use | The shortcuts of this repository on the list for one release, with how many were repaid when due, and how many waivers were renewed rather than decided | [#191](https://github.com/Danceiny/harness/issues/191) | 0.4 |
| [M11](requirements/M11-recursive-self-improvement.md) | Recursive self-improvement | **built** — signals from the record are listed, ranked, measured on replay, then kept with approval or reverted. Changes to harness itself get an independent re-check that replays the base commit's golden corpus against the candidate and rejects undeclared differences; a kept contract check needs a quiet commit or a reason there is none | — | [#259](https://github.com/Danceiny/harness/issues/259), [#14](https://github.com/Danceiny/harness/issues/14) | 0.2 (the loop), 0.5 (the golden corpus as a measurement) |
| [M12](requirements/M12-long-memory.md) | Long memory | **partial** — facts are files that survive sessions, and up to four are shown at session start, the ones whose words the task in hand names first. Project rules go to the repository first ([ORG-X0](#org-x0-put-project-rules-first-at-intake)). OpenViking's recall for the brief is connected (once per session start, ≤500 ms, deduplicated against local memories) and the live check is a round trip; both are stand-in verified only | Measure on a real OpenViking server whether the shown memories are the needed ones | [#260](https://github.com/Danceiny/harness/issues/260) | not scheduled |
| [M16](requirements/M16-formal-checks.md) | Formal checks for concurrency and state machines | **built** — `harness formal init` writes a model whose module name matches its file for any legal name, a broken variant that must fail its property, and a config; `harness formal check` refuses a config with no invariant or property, treats a parse error as failure, and passes only when the model holds and the broken variant violates a property. Suggestion matches whole words. A real state machine (authorization request) is in `.harness/formal/authorization-request/` and runs under TLC in CI | — | [#264](https://github.com/Danceiny/harness/issues/264) | 0.4 |
| [M15](requirements/M15-comment-sicko.md) | Comment Sicko: restating comments become types or lint | **partial** — `harness comments scan` judges a whole comment against the whole statement below it, naming the one rule that decided it, and skips strings and Markdown headings, for a file or for what a task added; on a 55-comment labelled sample precision is 100% and recall 37%, and on this repository's own 1,115 source files it makes 1 finding, a restatement, where it made 3 before two rules dropped the headings among them. A finding a reviewer keeps with a reason is not reported again, and `--all` shows it. `harness comments apply` refuses the author's session (exit 4), another session or the human runs it and the deleted text is recorded; each finding ends as deleted, kept with a reason, or replaced by a lint proven on a bad and a good sample | Recall above 60% on a larger sample labelled by two readers, which word overlap cannot reach: all 12 missed restatements are stopped by overlap as well, so the comparison itself has to change; an optional `comments.clean` item | [#190](https://github.com/Danceiny/harness/issues/190), [#263](https://github.com/Danceiny/harness/issues/263), [#14](https://github.com/Danceiny/harness/issues/14) | 0.4 |
| [M13](requirements/M13-long-tasks.md) | Long tasks | **built** — one task crosses sessions and machines (handoff, export, `harness drive`, LoopX bridge). Forks have their own acceptance, order by sibling dependencies (cycles refused), hold the parent open until done or cancelled with a reason, bind to the checkout they are taken up in, and travel with the parent export (`--with-forks`) | Forks name the parts they need, and only ready parts are offered. The parent waits for all of them and checks the whole again; each part is checked in its own worktree | [#261](https://github.com/Danceiny/harness/issues/261) | 0.5 |
| [M14](requirements/M14-learned-toolchain.md) | How a repository builds, tests and deploys is learned once — and then harness generates and maintains the tools | **partial** — a manifest generates scripts and skills. Two recorded runs showing a missing or too-old toolchain propose a `[[toolchain]]` declaration (never an install), kept or reverted like any candidate; the stop gate accepts only an answer naming both runs, or a recorded tool change whose file moved after the failing run. The fixed patterns only cover the messages they list | Recognize a missing or outdated toolchain in two recorded failures and propose a declaration, never an installation. Accept only answers that name the runs. Measure how many real failures the fixed patterns catch | [#262](https://github.com/Danceiny/harness/issues/262) | 0.3 |

## 2. Harness and authorization

| # | Requirement | Today | How it becomes a mechanism | Issues | Release |
|---|---|---|---|---|---|
| [H1](requirements/H1-operations-catalogue.md) | One command line for the organization's operations (org-wide operations CLI — federated, not embedded) | **partial** — one catalogue from the organization's file and the pack the project pins, the engineer's and the repository's. Approval requirements add up and hold for the command typed directly; one a new pack revision drops waits for the human; entries declare kind, rehearsal and rollback | The organization's file synced and pinned with its pack; a real organization's command line connected | [#184](https://github.com/Danceiny/harness/issues/184), [#28](https://github.com/Danceiny/harness/issues/28), [#159](https://github.com/Danceiny/harness/issues/159) | 0.5 |
| [H2](requirements/H2-evidence-retention.md) | Every verification trail and artifact kept, at least three months | **built** — runs are kept 100 days and digested in a chain, so a changed record is no longer a pass, and an artifact that was not kept is listed with the reason. A project declares artifact paths in `[evidence] artifacts`; a gate or check run keeps the files there written during it, and removing a path is asked about as a weakening. A written value below the floor, 90 included, is raised in place. `[mirror] target` copies each record off the machine redacted, and a run can name what it was made on (`--on`, `--on-read`) | — (closed with [#265](https://github.com/Danceiny/harness/issues/265)) | [#181](https://github.com/Danceiny/harness/issues/181), [#236](https://github.com/Danceiny/harness/issues/236), [#235](https://github.com/Danceiny/harness/issues/235), [#265](https://github.com/Danceiny/harness/issues/265) | 0.5 |
| [H3](requirements/H3-reclaimed-environments.md) | Environments are reclaimed | **partial** — in Claude Code, hooks register the processes, containers and worktrees a session provably started and give them back when it ends or crashes. Expired leases are reclaimed at the next hook; unproven processes are listed and left alone. In other tools processes are leased by hand. Real docker, a real browser and real node processes are reclaimed under a stand-in agent, in CI; no live agent session has been run | One live session per agent tool leaves nothing behind; a real container engine; the browsers, watchers and dev servers of frontend work | [#182](https://github.com/Danceiny/harness/issues/182), [#104](https://github.com/Danceiny/harness/issues/104) | 0.3 |
| [H4](requirements/H4-reversible-allowed.md) | Reversible actions are allowed | **built** — what no rule recognises runs without a question. By default it leaves no record; a project can switch on an audit, read by task and reason. On purpose, changes to what others are using and to declared core paths ask even though they can be undone | Real use of the audit: which programs show up as `unmatched` | [#183](https://github.com/Danceiny/harness/issues/183) | — |
| [H5](requirements/H5-irreversible-by-scenario.md) | Irreversible actions: per scenario, remembered, tunable by the human | **built** — eight scenarios, 33 rules and 15 detectors that read a command line the way a shell runs it. Five scenarios hold red lines, asked every time. `policy.toml` is the human's. What no rule knows runs | Judge what a connector tool is given; rule packs per field; change freezes; the gate seen firing in real Codex and ZCode sessions | [#250](https://github.com/Danceiny/harness/issues/250), [#233](https://github.com/Danceiny/harness/issues/233), [#238](https://github.com/Danceiny/harness/issues/238), [#196](https://github.com/Danceiny/harness/issues/196) | — |
| [H6](requirements/H6-three-in-a-row.md) | The same ask approved three times in a row becomes automatic | **built** — three yeses in a row make a standing grant, per scenario, scope and project; messages and shared changes count by target. Red lines never become standing. A denial resets; grants are listed and revocable | The confirmation names what a grant covers; a change freeze suspends grants without erasing them | [#238](https://github.com/Danceiny/harness/issues/238), [#266](https://github.com/Danceiny/harness/issues/266) | — |
| [H7](requirements/H7-core-path-dependencies.md) | What a core request path depends on is the human's decision | **built** — with `[core]` declared, an edit that adds or removes a dependency line waits for a yes. A line written by a shell holds every stop and `harness done` through a `core-deps` item, the grant names the file and line (`core-path:<file>#<digest>`), and edit and stop accept the same approvals, grants and triaged messages. A repository without `[core]` is asked nothing | — (closed with [#266](https://github.com/Danceiny/harness/issues/266)) | [#266](https://github.com/Danceiny/harness/issues/266) | 0.3 |
| [H8](requirements/H8-verifiable-environments.md) | Verifiable environments for OTA and IM | **partial** — a project item states constraints over eleven dimensions, read by commands or by a provider on protocol v1; it is not run on anything else, a run whose facts moved is void, a matrix runs per cell, windows are observed, and an open effect holds the task. A check claims a party all or none, prepares and acts, and undoes it all after the run; a task resolves what its checks need when it starts; providers are registered once for the organization. A k8s lane bridge binds the services the task changed to its commits and reaches L3 against a real API server with no nodes; a compose bridge reaches L3 on a docker snapshot. No cluster with nodes, docker daemon, config centre, device farm or supplier sandbox has been connected | Eleven dimensions; specs with constraints bound to the task; providers as executables speaking a versioned JSON protocol (discover, identify, health, claim, unclaim, prepare, act, observe, compensate); isolation first and optimistic validation, never a lock on one machine; the fingerprint sealed on the record; conformance levels L0–L4 | [#316](https://github.com/Danceiny/harness/issues/316), [#236](https://github.com/Danceiny/harness/issues/236) | 0.5 |

## 3. How to express

| # | Requirement | Today | How it becomes a mechanism | Issues | Release |
|---|---|---|---|---|---|
| [X1](requirements/X1-conclusion-first.md) | Pyramid: conclusion first, short, key points marked | **built** — every stop checks the last message. A long one needs a short opening, short layers, a total budget and one to five bold points; a short one is checked only for unexplained ids. The check reads shape, not meaning | Stay rule-based; repeated refusals without progress end in front of the human. | [#196](https://github.com/Danceiny/harness/issues/196) | 0.3 |
| [X2](requirements/X2-reader-views.md) | Many views: for the engineer, the architect, quality, the lead; product and business | **built** — the settings name the usual reader; a task or a message can name another. The stop gate judges by that reader's length and by what they need, and says whose measure it was. One command prepares several versions from one record, and the check compares their numbers and open items. It reads words, not sense | Stay with rules; measure with real readers | [#192](https://github.com/Danceiny/harness/issues/192) | 0.3 |

## 4. What a model needs added

| # | Requirement | Today | How it becomes a mechanism | Issues | Release |
|---|---|---|---|---|---|
| [A1](requirements/A1-definition-of-done.md) | A Definition of Done: generic, plus per task, set at creation and changeable | **built** — eight generic items, plus `checks`, `owners`, `chain` and `escalation` when they apply, the project's and the task's own; changes are on the record. An agent's attestation must name a passing run or a message of the human | Items may name a signer the agent cannot replace; an independent verifier, in shadow first | [#234](https://github.com/Danceiny/harness/issues/234), [#122](https://github.com/Danceiny/harness/issues/122) | — |
| [A2](requirements/A2-hook-driven.md) | Driven by hooks, not by a person pushing | **built** — the stop gate, enforced on Claude Code and Codex. ZCode is `documented`: same gate, no live session yet. `harness drive` holds the loop for tools without hooks | A level rises only on a recorded live run; nudges per task are measured | [#196](https://github.com/Danceiny/harness/issues/196), [#199](https://github.com/Danceiny/harness/issues/199) | 0.1, hardened in 0.3 |
| [A3](requirements/A3-token-efficiency.md) | Token efficiency: the flagship thinks, a fast tier does | **partial** — roles map to tiers and `harness delegate` sends bounded work orders. `harness economics usage` gives tokens, cost and time by task and tier, main sessions included, and what is unknown stays unknown. `harness retro` names tasks whose edits stayed on the flagship. No batch of real tasks has been reported | Real numbers first. Automatic routing only after an offline comparison, and with a switch | [#193](https://github.com/Danceiny/harness/issues/193) | 0.3 |
| [A4](requirements/A4-agent-agnostic.md) | Model-agnostic, agent-agnostic, local and cloud interchangeable | **partial** — state is files any agent can read. Of twenty-five entries two are enforced, one documented, six experimental, ten carry a contract only, three coexist, two bridge, one is a channel. A local MCP server reads the task and adds checkpoints; it is not a gate | One repeatable script runs three gate checks in live sessions per tool, and a level rises only on that record. Contract tools run under `harness drive` | [#196](https://github.com/Danceiny/harness/issues/196), [#108](https://github.com/Danceiny/harness/issues/108), [#128](https://github.com/Danceiny/harness/issues/128), [#273](https://github.com/Danceiny/harness/issues/273) | 0.2, 0.5 |
| [A5](requirements/A5-task-handoff.md) | A handoff per task, persisted and kept current | **partial** — one `HANDOFF.md` per task, whose facts harness keeps current. A checkpoint stores a digest of the content it was written on; done, pause and block refuse while the content has moved on since, and pause and block while no next step is written. Takeover time was never measured | A way to write the next step, so an open task can be made to state one; takeover by a second agent in a separate place, and how long a takeover takes | [#128](https://github.com/Danceiny/harness/issues/128), [#199](https://github.com/Danceiny/harness/issues/199), [#267](https://github.com/Danceiny/harness/issues/267) | 0.1; freshness not scheduled |
| [A6](requirements/A6-workspace-sync.md) | Key workspace text is synchronized | **built** — the `committed` and `pushed` items per changed repository. Task records stay in the engineer home and move only by `harness task export` / `harness task import`; the export lists what it carries, refuses on common sensitive content and leaves raw logs behind unless `--with-logs`, and carries the evidence cited only in the handoff or names what it could not carry | Nothing on this page; a mirror of evidence off the machine is H2 | [#235](https://github.com/Danceiny/harness/issues/235), [#268](https://github.com/Danceiny/harness/issues/268) | 0.1; task bundles in 0.2.1 |
| [A7](requirements/A7-portable-references.md) | Handoff references are workspace-relative | **built** — `harness handoff --check` and the `handoff` item refuse home paths, the workspace root, dead links, every absolute link target and every link that resolves outside the workspace, through `../` or a symlink. Plain text refuses a list of roots that now includes `/data`, `/srv`, `/etc`, `/usr`, `/workspace` and network shares, while `/api/orders` passes | Evidence ids cited only in the handoff exported with it (A6) | [#269](https://github.com/Danceiny/harness/issues/269) | 0.1 |
| [A8](requirements/A8-front-desk.md) | A front desk: one conversation, many tasks, every message modelled | **partial** — every message is logged and triaged. The front session hands tasks to background lanes, each in its own worktree; what exceeds the limit queues, and the checks decide what is reported as done. Taking a task up again prints what the human said about it, what holds for the whole task first. No live agent has run a lane yet | The front desk starts each independent task in its own worktree and background session, queues what exceeds the limit, and reports the checks' verdict. Taking up a task shows all the human said about it | [#194](https://github.com/Danceiny/harness/issues/194), [#103](https://github.com/Danceiny/harness/issues/103) | 0.3 |
| [A9](requirements/A9-time-sense.md) | A strong sense of time | **partial** — the mode sets background lanes, waiting for a human and time for further checks, and a project can change the numbers. A wait that runs out is told once and is never a yes. Checks left out for time are listed as not run; what a change owes always runs. Not measured in real work | Numbers from real tasks: waits that ran too long, and overdue tasks the human heard of too late | [#195](https://github.com/Danceiny/harness/issues/195), [#271](https://github.com/Danceiny/harness/issues/271) | 0.3 |
| [A10](requirements/A10-ask-first.md) | What others must do is asked for first, not waited for last | **built** — an ask is a record: what, who, by when. A block names its sent ask (`--ask <id>`); the gate refuses an unlinked block, a draft older than 30 minutes, and an overdue ask once per date, asking for one act. `ask send` with no id sends every draft | The order and timing of what reaches the human (#155, #156); the agent walks the acceptance items at creation (guidance) | [#155](https://github.com/Danceiny/harness/issues/155), [#156](https://github.com/Danceiny/harness/issues/156), [#270](https://github.com/Danceiny/harness/issues/270) | 0.3 |
| [A11](requirements/A11-claims-cite-evidence.md) | A claim of done cites its evidence | **built** — an outcome in the last message must cite a run or a commit. A run must have passed, be unchanged and fit the tree as it stands. Refused once, then counted; whether the run is about the claim is not checked | Bind a claim and its observation to the same target, if the pilot shows it catches wrong claims | [#125](https://github.com/Danceiny/harness/issues/125) | 0.3 |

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
| **0.2 — The kernel in Rust** | The product is the Rust binary (no Python oracle, no cutover gate); the model corrected (a machine hosts engineers, an engineer works in any repository); asks, claims, the tools harness generates and the evolution loop (A10, A11, M14, M11); ZCode hooks wired from the recorded contract; this brief as the honest record. **Released**: 0.2.0 on 2026-12-19, 0.2.7 on 2026-12-23 |
| **0.3 — The patches made real** | Done on `main`: the pyramid at every stop (X1), goal, done and evidence into a task (`harness intake`), the ledger of small decisions (`harness decision`), evidence sealed in a chain (H2), a report judged for its reader (X2), environments reclaimed by hooks in Claude Code (H3), limits per time mode (A9). Open: token and cost accounting (A3), parallel lanes (A8), core paths that hold a task open (H7), learning from failures (M14) |
| **0.4 — Method as mechanism** | Done on `main`: the owner-map gate (M4), architecture rules that prove themselves (M5), the call-chain check (M6), the timeline and the confirmed root cause (M7), the test level a high-risk change owes (M8), another reader for risky changes and numbers behind a claim of speed (M9), the debt ledger (M10), read-only challenge with a failing run (`harness interrogate`), a promoted lesson that must fail on a bad tree first (`harness correct`), a formal check that means something (M16: the starting model parses, a broken variant must violate a property, an empty model is refused). Done on `main` since: the checkpoint before digging (M3, a note only). Open: priority with reasons (M1), depth by risk (M2), safe comment clean-up (M15) |
| **0.5 — The organization** | [Meta harness](meta-harness.md): org packs synced, checked and created at a pinned version ([#272](https://github.com/Danceiny/harness/issues/272)); H1 operations catalogue; H2 mirror off the machine; the golden corpus in the re-check of candidates (M11); M13 parts with dependencies; live gate checks per tool (A4). The local MCP server is already on `main` |

### Where the work is tracked

The issue columns above cover the 37 requirements. These roadmaps hold them and the work around them:

| Roadmap | What it holds |
|---|---|
| [#256](https://github.com/Danceiny/harness/issues/256) | Gaps in this brief that had no issue until 2026-12-24 |
| [#180](https://github.com/Danceiny/harness/issues/180) | The vision review: most of the requirements above |
| [#231](https://github.com/Danceiny/harness/issues/231) | Teams, delivery to customers, hardware: approvals and evidence that name people and devices |
| [#154](https://github.com/Danceiny/harness/issues/154) | Independent verification, human attention, a verifier that improves, experience that moves between organizations |
| [#122](https://github.com/Danceiny/harness/issues/122) | The independent-verification pilot |
| [#14](https://github.com/Danceiny/harness/issues/14) | harness developing itself: RSI, Seller, Organization, Ecosystem |
| [#140](https://github.com/Danceiny/harness/issues/140) | Learning aesthetic judgment from trends |
| [Host resources](host-resource-issues.md) | Builds and worktrees sharing one machine |
| [#81](https://github.com/Danceiny/harness/issues/81) | The MoonBit second stack: one command built and measured, not taken further ([why](moonbit-dual-stack.md)) |

### ORG-X0 Put project rules first at intake

**[#163](https://github.com/Danceiny/harness/issues/163) · P1 · [Organization track #154](https://github.com/Danceiny/harness/issues/154) · [Original roadmap #164](https://github.com/Danceiny/harness/pull/164)**

**Built and merged in [#167](https://github.com/Danceiny/harness/pull/167).** Stages 1 to 3 are checked by tests with synthetic
instructions. Recognition goes by phrases, so it can miss. The first-pass rate on real instructions and the run with two real
tools have not been measured. The issue is closed; the second belongs with [#160](https://github.com/Danceiny/harness/issues/160).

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

All four modules are on the command line.

| Want | Command | What is still missing |
|---|---|---|
| Dispatch with only goal, done, and evidence | `harness intake` | Nothing known |
| Each change is keep or discard; morning one-page review | `harness decision show` | Nothing known |
| TLA+/TLC for concurrency, off by default | `harness formal` | Nothing known (M16) |
| Delete comments that only restate code | `harness comments` | Recall is 37% on a small sample labelled by the rule's author, and word overlap cannot raise it (M15) |
| TLA+/TLC for concurrency, off by default | `harness formal` | The starting file rarely parses (M16) |
| Cursor support | — | not doing |

## What is not covered

Stated so nobody assumes otherwise:

- **Judging the work itself.** harness holds an agent to a Definition of Done; a wrong or shallow
  definition still passes. An independent review for tasks of some risk (M9) and the verification pilot
  ([#122](https://github.com/Danceiny/harness/issues/122)) would narrow this; the acceptance items remain the human's lever.
- **Taste that cannot be checked.** Readability and elegance are reviewed, not measured. harness makes
  the review happen and keeps what the repository's own tools can check; it cannot make the code good.
- **Isolation.** Tripwires restrain an agent acting in good faith; they are not a sandbox. What they do
  not see — commands built at run time, scripts run by name — is listed in
  [Authorization](authorization.md#what-it-does-not-catch).
- **Windows.** POSIX only. No issue is open: [#231](https://github.com/Danceiny/harness/issues/231) first asks for a customer who needs it.
- **Live ZCode sessions and a live OpenViking server.** Their integrations follow the published
  contracts and are tested against stand-ins. [#196](https://github.com/Danceiny/harness/issues/196) and [#260](https://github.com/Danceiny/harness/issues/260) cover the live runs.
