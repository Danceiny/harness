# Documentation

[Independent delivery verification pilot](../experiments/idv/README.md)

[简体中文](README.zh-CN.md)

Start with the [README](../README.md) for an example assignment. See [delegation](context.md) for decisions to keep and [engineering setup](engineering-start.md) for the agent or engineer connecting a project.

| Page | Read it when |
|---|---|
| [From an engineering team to a company](company-loop.md) · [中文](company-loop.zh-CN.md) | How engineering, sales and independent checks inform each other, and which parts are still proposals |
| [Concepts](concepts.md) · [中文](concepts.zh-CN.md) | You want to know what an engineer, a task, the Definition of Done, evidence, the clock, the handoff, the inbox, tiers, memory and leases are — and why each exists |
| [Memory and sync plan](memory-sync-plan.md) · [中文](memory-sync-plan.zh-CN.md) | You want to know how knowledge is meant to accumulate by itself and reach your other machines. A plan, not built |
| [Learning from user questions](question-distillation/README.md) · [中文](question-distillation/README.zh-CN.md) | You want to review the proposal for preserving the original wording of questions, tracing decisions and testing what the team can learn from them |
| [Team network](team-network.md) · [中文](team-network.zh-CN.md) | You want a small team on separate machines to work together over one network |
| [Team network plan](team-network-plan.md) · [中文](team-network-plan.zh-CN.md) | You want to know how that network was designed and how far it was tested |
| [Task ids](task-ids.md) · [中文](task-ids.zh-CN.md) | How `task new` builds readable ids (project + date + slug) and how to resolve them |
| [Task lineage](task-lineage.md) · [中文](task-lineage.zh-CN.md) | Fork sub-tasks, unlimited threads, writeback into the parent handoff |
| [Task recall bridge](task-recall-bridge.md) · [中文](task-recall-bridge.zh-CN.md) | Runtime hook for semantic multi-task context (JSON subprocess) |
| [Authorization](authorization.md) · [中文](authorization.zh-CN.md) | You want to know what is asked, what is not, how standing grants appear, and how to tune the policy |
| [When to inform, when to control](context.md) · [中文](context.zh-CN.md) | You are deciding what to keep for yourself, what to tell your agents, and whether it was enough; with what two experiments measured |
| [Scenario rule packs](auth-packs.md) · [中文](auth-packs.zh-CN.md) | Ready-made `[[auth.rule]]` packs for SaaS, China cloud, customer on-site and hardware work: samples, recommendation, red lines |
| [Integrations](integrations.md) · [中文](integrations.zh-CN.md) | You use a particular agent tool and want to know exactly what harness does there, and what was verified |
| [Past sessions](sessions.md) · [中文](sessions.zh-CN.md) | You want what you did before harness: what an import reads, where a session goes, how to go on with it or drop it |
| [Ecosystem capability matrix](ecosystem-capability-matrix.md) · [中文](ecosystem-capability-matrix.zh-CN.md) | CC Switch's 19 tools: discover, invoke, stop, evidence, uninstall, and what was actually run |
| [Updates](updates.md) · [中文](updates.zh-CN.md) | You want to know how harness keeps itself current, or to go back or stop it |
| [Desktop app](desktop.md) · [中文](desktop.zh-CN.md) | You want to see what waits for you and what is really done, in a window — a preview, built from source |
| [Android app](android.md) · [中文](android.zh-CN.md) | You want the same on your phone, straight from your computer — a preview, built from source |
| [Configuration](configuration.md) · [中文](configuration.zh-CN.md) | You are editing `engineer.toml`, `project.toml` or the notify channel |
| [Goal-driven workflows](workflow.md) · [中文](workflow.zh-CN.md) | Compose domain playbooks with the current infrastructure catalogue |
| [Testbed provider protocol](testbed-protocol.md) · [中文](testbed-protocol.zh-CN.md) | You are writing a bridge from harness to your company's lanes, config centre, devices or sandboxes |
| [Writing a bridge](bridge-guide.md) · [中文](bridge-guide.zh-CN.md) | You want to go from an empty file to a bridge the conformance kit accepts, step by step |
| [Command reference](cli.md) · [中文](cli.zh-CN.md) | You need a command, an exit code or a recipe |
| [Engineering method](methodology.md) · [中文](methodology.zh-CN.md) | You want the playbooks and how method turns into checks |
| [Economics](economics.md) · [中文](economics.zh-CN.md) | You want to know why the clock, tiers, handoff and small contract exist — four cost ledgers by who pays, priced by the hotel-benefits case; outer RSI fitness is [rsi-adapter](rsi-adapter.md) · [中文](rsi-adapter.zh-CN.md) |
| [Closure record](record.md) · [中文](record.zh-CN.md) | You want to know what `harness done` writes down about the engineer's own growth, and how `harness record` compares the current period with the previous one — per model, never a composite score — and who has done such work before |

| [Data organization](data-organization.md) · [中文](data-organization.zh-CN.md) | 通用 = harness 同仓；组织 = 一个 pack 远程，可管理 |
| [Org](org.md) · [中文](org.zh-CN.md) | How founders assign responsibility, budget work and preserve decisions across tools |
| [Engineering basics](fundamentals.md) · [中文](fundamentals.zh-CN.md) | You want to know which habits harness asks for at each layer, and how an incident runs |
| [Operating Principles & Leadership](principles.md) · [中文](principles.zh-CN.md) | Six operating principles, five leadership principles, Context not Control, and the anti-bureaucracy invariant |
| [Meta harness](meta-harness.md) · [中文](meta-harness.zh-CN.md) | 通用 core **管理 & 创造** 非通用 harness（org pack、sync、creator、evolve） |
| [Org layers](org-layers.md) · [中文](org-layers.zh-CN.md) | 组织分层：kind、shared/custom、pack 树、P5–P10、产品 pin 子集 |
| [Enterprise R&D stack](enterprise-stack.md) · [中文](enterprise-stack.zh-CN.md) | Wire the full internal stack: H1 ops, agents, CI, IM, EKB, data — thin bridges |
| [Skills and levels](skills-and-levels.md) · [中文](skills-and-levels.zh-CN.md) | Skill kind vs partition; domain shared/custom; ladder pointer |
| [EKB + lark-cli](ekb-lark-cli.md) · [中文](ekb-lark-cli.zh-CN.md) | Close-task publish to Feishu/Lark or a custom `[archive] command` |
| [HotelByte org pack](case-hotel-be-org-pack.md) · [中文](case-hotel-be-org-pack.zh-CN.md) | First domain/stack bridge for the hotel monorepo family |
| [Architecture](architecture.md) · [中文](architecture.zh-CN.md) | You want to change harness, or to understand a design decision |
| [Design brief](design-brief.md) · [中文](design-brief.zh-CN.md) | You want to see the requirements harness was built from, what enforces each one today, and the design, implementation and evaluation page of each |
| [Worker record](worker-record.md) · [中文](worker-record.zh-CN.md) | Switch the agent tool, keep the work — worker record, executions, deliverables, migration |
| [MoonBit dual stack](moonbit-dual-stack.md) · [中文](moonbit-dual-stack.zh-CN.md) | You are weighing whether to rewrite part of harness in MoonBit: the baseline, scope, observable contract, metrics and the first slice |
Also: [Security](../SECURITY.md) · [Contributing](../CONTRIBUTING.md) · [Changelog](../CHANGELOG.md) ·
[Examples](../examples/README.md) · [简体中文](../README.zh-CN.md)

**Bilingual scope.** Keep every Markdown page at the repository root and under `docs/`, `examples/`,
`integrations/` and `orca/` in English and Simplified Chinese. Add a sibling `<name>.zh-CN.md`
and link the two editions both ways. Update both in the same pull request. The documentation tests
check headings, code block counts and language links. PR checks also catch one-sided edits and
deletions. Review the meaning of both versions, especially commands, limits and examples.
Agent instructions in `SKILL.md`, compiled text in `rust/data/`, frozen experiment records and
RSI fixtures are outside this scope.
