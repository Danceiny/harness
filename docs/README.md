# Documentation

Start with the [README](../README.md): why human attention is the bottleneck, how Builder, Seller, independent verification and RSI fit together, and how to install and run a task in sixty seconds. Setup detail is in [Engineering setup](engineering-start.md) · [工程师接入指南](engineering-start.zh-CN.md). The staff model is [Org](org.md).

| Page | Read it when |
|---|---|
| [Concepts](concepts.md) | You want to know what an engineer, a task, the Definition of Done, evidence, the clock, the handoff, the inbox, tiers, memory and leases are — and why each exists |
| [Task ids](task-ids.md) | How `task new` builds readable ids (project + date + slug) and how to resolve them |
| [Task lineage](task-lineage.md) | Fork sub-tasks, unlimited threads, writeback into the parent handoff |
| [Task recall bridge](task-recall-bridge.md) | Runtime hook for semantic multi-task context (JSON subprocess) |
| [Authorization](authorization.md) | You want to know what is asked, what is not, how standing grants appear, and how to tune the policy |
| [Integrations](integrations.md) | You use a particular agent tool and want to know exactly what harness does there, and what was verified |
| [Ecosystem capability matrix](ecosystem-capability-matrix.md) | CC Switch's 19 tools: discover, invoke, stop, evidence, uninstall, and what was actually run |
| [Configuration](configuration.md) | You are editing `engineer.toml`, `project.toml` or the notify channel |
| [Command reference](cli.md) | You need a command, an exit code or a recipe |
| [Engineering method](methodology.md) | You want the playbooks and how method turns into checks |
| [Economics](economics.md) | You want to know why the clock, tiers, handoff and small contract exist — four cost ledgers by who pays, priced by the hotel-benefits case; outer RSI fitness is [rsi-adapter](rsi-adapter.md) |
| [Closure record](record.md) | You want to know what `harness done` writes down about the engineer's own growth, and how `harness record` compares the current period with the previous one — per model, never a composite score |
| [Data organization](data-organization.md) | 通用 = harness 同仓；组织 = 一个 pack 远程，可管理 |
| [Org](org.md) | How founders assign responsibility, budget work and preserve decisions across tools |
| [Operating Principles & Leadership](principles.md) | Six operating principles, five leadership principles, Context not Control, and the anti-bureaucracy invariant |
| [Meta harness](meta-harness.md) | 通用 core **管理 & 创造** 非通用 harness（org pack、sync、creator、evolve） |
| [Org layers](org-layers.md) | 组织分层：kind、shared/custom、pack 树、P5–P9、产品 pin 子集 |
| [Enterprise R&D stack](enterprise-stack.md) | Wire the full internal stack: H1 ops, agents, CI, IM, EKB, data — thin bridges |
| [Skills and levels](skills-and-levels.md) | Skill kind vs partition; domain shared/custom; ladder pointer |
| [EKB + lark-cli](ekb-lark-cli.md) | Close-task publish to Feishu/Lark or a custom `[archive] command` |
| [HotelByte org pack](case-hotel-be-org-pack.md) | First domain/stack bridge for the hotel monorepo family |
| [Architecture](architecture.md) | You want to change harness, or to understand a design decision |
| [Design brief](design-brief.md) | You want to see the requirements harness was built from, and where each one lives |

Also: [Security](../SECURITY.md) · [Contributing](../CONTRIBUTING.md) · [Changelog](../CHANGELOG.md) ·
[Examples](../examples/README.md) · [简体中文](../README.zh-CN.md)
