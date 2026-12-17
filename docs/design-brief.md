# Design brief

harness was built from a written brief: what an engineer who works unattended has to get right. This page
keeps that brief next to the code — each requirement, the mechanism that answers it, and whether the
mechanism **enforces** it (a check or a gate), **supports** it (a tool that makes it easy) or **advises** it
(a playbook). A requirement that is only advised is said to be so.

The goal behind all of it: *one installation is one engineer*, able to take work of any size from a person
of any engineering background and carry it to done — the person stays at the front desk, deciding what
matters and what may not be undone.

## 1. Engineering method

| Requirement | Mechanism | Kind |
|---|---|---|
| Priority by urgent × important | Task priority P0–P3 from `--urgent` / `--important`; a deadline inside 24 hours makes a task urgent; `harness board` orders by it | enforces |
| Efficiency against quality: no over-verification | A passed check is reused while the tree is unchanged; time modes set the depth of verification; the full gate runs once, at `done` | enforces / advises |
| …and no tunnel vision | The stall rule ends repeated attempts against the same wall; the `priority` playbook: step back before sinking more time into one corner | enforces / advises |
| Business architecture (Conway's law) | `business-architecture` playbook: find the owner before the code; report audiences per stakeholder | advises |
| Technical architecture (domains, repositories, services, clusters) | `technical-architecture` playbook; `design` and `adr` templates | advises |
| Call chains: end to end, strong and weak dependencies | `call-chain` playbook | advises |
| Time-series analysis: timeline, correlation, root cause | `timeline-rca` playbook and the `rca` template; evidence and journal entries are timestamped and tied to commits | supports |
| Testing: unit → integration → API → end to end | `testing` playbook; `test-plan` template; `[[dod.item]]` with `when` globs makes each layer a required check for the paths it covers | enforces (once configured) |
| Coding: readable first — faithful, expressive, elegant; performance as habit | `coding` playbook; `harness prove --label bench -- <command>` keeps measurements | advises |
| Long-term over quick wins; short-term support only as a declared exception | `long-term` playbook; waivers are on the record with a reason | advises |
| Recursive self-improvement | A lesson that recurs is promoted into a Definition-of-Done check (`harness lesson promote`); `harness retro` shows where time goes | supports |
| Long memory | `harness memory` — owned by the engineer, not a model or a tool; recalled in the brief; OpenViking for semantic recall | supports |
| Long tasks | The handoff, `harness drive`, and the LoopX bridge for goals that span days | supports |

## 2. Harness and authorization

| Requirement | Mechanism | Kind |
|---|---|---|
| One command-line entry point for the organization's operations | `harness` itself, and `[tools.<name>]`: `harness tools` lists them, `harness x <name>` runs them — authorized and recorded | supports |
| Every verification trace and artifact is persisted, for at least three months | The evidence store: command, output, exit code, commit, artifacts, session transcripts; a 90-day floor that configuration cannot lower | enforces |
| Environments are reclaimed: no leaked CPU, memory or storage | Leases for processes, paths, containers and worktrees; `harness gc`; the `leases` item keeps a task open until it has given back what it took | enforces |
| Reversible actions are allowed by default | Nothing undoable is ever asked about or recorded as a request | enforces |
| Irreversible actions are authorized per scenario | Six scenarios with tripwires that read a command line the way a shell runs it; `harness auth request` for what no tripwire can see | enforces |
| …remembered permanently | Standing grants persist in the engineer home across sessions, models and tools | enforces |
| …and the human can tune the scenario definitions | `policy.toml`: thresholds, modes, new scenarios, new tripwires, exemptions, and per rule how wide "the same kind" is (`standing`) (`harness auth policy --edit`) | supports |
| Continuous authorization: the same kind of ask approved three times in a row becomes automatic | The streak per scenario × project × what was asked — the same command, or for a message the same recipient; `auto_after = 3`; a denial resets it; `approve … always` skips the count; grants are listed and revocable | enforces |

## 3. How to express

| Requirement | Mechanism | Kind |
|---|---|---|
| Pyramid: conclusion first, short, forced distillation — a word limit, marked key points | `harness report` skeletons; `harness report lint` (the conclusion fits a short lead, the whole fits a budget, a few points in bold and no more); the stop gate sends back a long final message that buries its conclusion; `done --summary` is one line | enforces |
| Engineering views: the programmer's micro view, the architect's macro view, quality (stability, compatibility both ways), the lead's short conclusion and ask | Audiences `programmer`, `architect`, `quality`, `lead` | supports |
| Product views: business logic, product design, visual effect | Audiences `product-logic`, `product-design`, `visual` | supports |
| Business view: impact, results | Audience `business` | supports |

## 4. What a model needs added

| Requirement | Mechanism | Kind |
|---|---|---|
| A Definition of Done: generic, plus per task | Eight generic items, the project's items, the task's own | enforces |
| …defined when the task is created, and changeable | `harness task new --dod … --check …`; `harness dod add`, `harness dod rm --why` (kept on record, shown at the close); a task without acceptance of its own cannot close; a repository cannot loosen its own contract without the human | enforces |
| …driven by hooks, not by a person pushing | The stop gate; a task is put down only on the human's word; `harness drive` where there is no hook | enforces |
| Token efficiency: flagship as architect, lead and troubleshooter; a fast model as the programmer | Roles → tiers → runners; `harness delegate` with work orders; `harness route` | supports |
| Model-agnostic, agent-agnostic, local and cloud interchangeable | Tiers are any CLI and model; state is files in the repository; one hook dialect; `harness drive` for anything headless | supports |
| A handoff per task, persisted and kept current | `HANDOFF.md` next to the task record; `harness checkpoint`; the `handoff` item | enforces |
| Key workspace text is synchronised: code and documents committed and pushed; regenerable text may stay local | `committed` and `pushed` items; `harness sync`; `.harness/local/` is ignored | enforces |
| Handoff references are workspace-relative | `harness handoff --check` rejects absolute and home paths and dead links | enforces |
| A front desk: the human talks in one session; many tasks; switching; every message modelled and archived | The inbox (`M-n`, triage kinds), the board, focus and queue, `--from M-n` on tasks and memories | enforces |
| A strong sense of time: an hour and a day are different jobs — parallelism, waiting for approval, priority | Time modes with wait budgets; the time on every message; presence; `harness clock` | enforces / advises |

## 5. Tools it lives with

Claude Code, Codex, ZCode, Qoder, MiniMax Code, dsh, LoopX (long tasks), OpenViking (memory), Orca,
CC Switch and Key — each at the level that was actually verified. See [Integrations](integrations.md).

## What is not covered

Stated so nobody assumes otherwise:

- **Windows.** POSIX only for now.
- **Isolation.** Tripwires restrain an agent acting in good faith; they are not a sandbox. What they do not
  see — commands built at run time, scripts run by name — is listed in
  [Authorization](authorization.md#what-it-does-not-catch).
- **A live Codex session and a live OpenViking server** were not available when the integrations were built;
  both follow the published contracts and are tested against stand-ins.
- **Method that cannot be checked** — architecture, call-chain reasoning, coding taste — is advice. harness
  puts the page in front of the agent at the right moment; it cannot make the reasoning good.
- **Judging the work itself.** harness holds an agent to a Definition of Done; a wrong or shallow definition
  still passes. Acceptance items are the human's lever.
