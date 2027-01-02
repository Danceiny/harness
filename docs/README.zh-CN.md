# 文档

[独立交付验收试点](../experiments/idv/README.zh-CN.md)

[English](README.md)

从[首页](../README.zh-CN.md)看一次委派。准备给 Agent 交代任务，先读[如何分工](context.zh-CN.md)。负责接入的工程师和 Agent 请看[工程师接入指南](engineering-start.zh-CN.md)。

| 页面 | 什么时候读 |
|---|---|
| [从工程团队到公司](company-loop.zh-CN.md) · [English](company-loop.md) | 工程、获客和销售怎样相互影响，独立验收和反馈怎样改进下一次交付，以及哪些仍是设想 |
| [概念](concepts.zh-CN.md) · [English](concepts.md) | 想了解工程师、任务、完成标准、证据、时钟、交接、收件箱、模型分层、记忆和租约分别是什么，以及为什么存在 |
| [记忆与同步规划](memory-sync-plan.zh-CN.md) · [English](memory-sync-plan.md) | 你想知道知识打算怎样自动积累、怎样传到另一台机器。只是规划，尚未实现 |
| [从用户提问与反问中蒸馏团队能力](question-distillation/README.zh-CN.md) · [English](question-distillation/README.md) | 评审如何保留用户原话、还原决策链，以及如何验证团队从中学到的判断方法 |
| [团队网络](team-network.zh-CN.md) · [English](team-network.md) | 你想让分散在各自机器上的小团队通过一张网络协作 |
| [团队网络规划](team-network-plan.zh-CN.md) · [English](team-network-plan.md) | 你想知道这张网络是怎样设计的、测试到了哪一步 |
| [任务 ID](task-ids.zh-CN.md) · [English](task-ids.md) | `task new` 如何生成可读 ID（项目 + 日期 + slug），以及如何解析引用 |
| [任务脉络](task-lineage.zh-CN.md) · [English](task-lineage.md) | 分叉子任务、无限线程、回写父任务交接 |
| [任务召回桥](task-recall-bridge.zh-CN.md) · [English](task-recall-bridge.md) | 面向多任务语义上下文的运行时 hook（JSON 子进程） |
| [授权](authorization.zh-CN.md) · [English](authorization.md) | 想了解什么会问、什么不问、长期授权如何呈现，以及如何调整策略 |
| [何时给信息，何时控制](context.zh-CN.md) · [English](context.md) | 想决定哪些事自己留着、该告诉 Agent 什么、怎么知道给够了；附两次实测的结果 |
| [场景规则包](auth-packs.zh-CN.md) · [English](auth-packs.md) | 现成的 `[[auth.rule]]` 规则包：SaaS、国内云、客户现场、硬件；样例、推荐与红线 |
| [集成](integrations.zh-CN.md) · [English](integrations.md) | 使用某个 Agent 工具，想确切知道 harness 在那里的行为以及验证了什么 |
| [过去的会话](sessions.zh-CN.md) · [English](sessions.md) | 想找回装 harness 之前做过的事：导入读什么、会话归到哪里、怎么接着做或删掉 |
| [生态能力矩阵](ecosystem-capability-matrix.zh-CN.md) · [English](ecosystem-capability-matrix.md) | CC Switch 的 19 个工具：发现、调用、停止、证据、卸载，以及实际跑了什么 |
| [桌面 app](desktop.zh-CN.md) · [English](desktop.md) | 想在一个窗口里看到什么在等你决定、什么真的做完了——预览版，需从源码构建 |
| [Android app](android.zh-CN.md) · [English](android.md) | 想在手机上看到同样的内容，直接连你的电脑——预览版，需从源码构建 |
| [配置](configuration.zh-CN.md) · [English](configuration.md) | 正在编辑 `engineer.toml`、`project.toml` 或通知渠道 |
| [按目标生成验证工作流](workflow.zh-CN.md) · [English](workflow.md) | 用领域经验和企业现场能力生成与核验任务计划 |
| [测试环境提供方协议](testbed-protocol.zh-CN.md) · [English](testbed-protocol.md) | 正在写从 harness 到公司泳道、配置中心、设备或沙箱的桥接器 |
| [编写桥接器](bridge-guide.zh-CN.md) · [English](bridge-guide.md) | 想一步步从空文件写到能通过一致性测试的桥接器 |
| [命令参考](cli.zh-CN.md) · [English](cli.md) | 需要一条命令、一个退出码或一个配方 |
| [工程方法](methodology.zh-CN.md) · [English](methodology.md) | 想了解手册，以及方法如何变成检查 |
| [经济学](economics.zh-CN.md) · [English](economics.md) | 想了解为什么有时钟、模型分层、交接和小约定——按谁付钱划分的四本成本账，用 hotel-benefits 案例定价；外层 RSI 适应度见 [rsi-adapter](rsi-adapter.zh-CN.md) · [English](rsi-adapter.md) |
| [关闭记录](record.zh-CN.md) · [English](record.md) | 想了解 `harness done` 为工程师自身成长写下了什么，以及 `harness record` 如何对比当前周期与上一周期——按模型分别报告，绝不给单一综合分 |
| [数据组织](data-organization.zh-CN.md) · [English](data-organization.md) | 通用 = harness 同仓；组织 = 一个 pack 远程，可管理 |
| [组织](org.zh-CN.md) · [English](org.md) | 创始人如何分配责任、给工作做预算，并跨工具保存决策 |
| [工程基本功](fundamentals.zh-CN.md) · [English](fundamentals.md) | 想了解每个层级会被要求哪些基本功，以及事故怎么处理 |
| [运营原则与领导力](principles.zh-CN.md) · [English](principles.md) | 六条运营原则、五条领导力原则、Context not Control，以及反官僚主义不变式 |
| [元 harness](meta-harness.zh-CN.md) · [English](meta-harness.md) | 通用内核**管理 & 创造**非通用 harness（组织 pack、sync、creator、evolve） |
| [组织分层](org-layers.zh-CN.md) · [English](org-layers.md) | 组织分层：kind、shared/custom、pack 树、P5–P10、产品 pin 子集 |
| [企业研发栈](enterprise-stack.zh-CN.md) · [English](enterprise-stack.md) | 打通完整内部栈：H1 运维、Agent、CI、IM、EKB、数据——轻量桥接 |
| [技能与分层](skills-and-levels.zh-CN.md) · [English](skills-and-levels.md) | skill kind 与分区；domain shared/custom；阶梯指针 |
| [EKB + lark-cli](ekb-lark-cli.zh-CN.md) · [English](ekb-lark-cli.md) | 关闭任务时发布到飞书/Lark 或自定义 `[archive] command` |
| [HotelByte 组织 pack](case-hotel-be-org-pack.zh-CN.md) · [English](case-hotel-be-org-pack.md) | 面向酒店单体仓库家族的第一个 domain/stack 桥 |
| [架构](architecture.zh-CN.md) · [English](architecture.md) | 想修改 harness，或理解某个设计决策 |
| [设计纲要](design-brief.zh-CN.md) · [English](design-brief.md) | 想看 harness 的需求来源、每条需求今天由什么强制，以及各自的设计、实现和评测文档 |
| [Worker 记录](worker-record.zh-CN.md) · [English](worker-record.md) | 切换 Agent 工具，工作不丢——worker 记录、执行历史、交付物、迁移 |
| [MoonBit 双栈](moonbit-dual-stack.zh-CN.md) · [English](moonbit-dual-stack.md) | 在权衡是否把 harness 的一部分用 MoonBit 重写：基线、范围、可观察契约、指标与第一个切片 |

另见：[安全](../SECURITY.zh-CN.md) · [参与贡献](../CONTRIBUTING.zh-CN.md) · [更新记录](../CHANGELOG.zh-CN.md) ·
[示例](../examples/README.zh-CN.md) · [English](../README.md)

**双语文档范围。** 仓库根目录以及 `docs/`、`examples/`、`integrations/` 和 `orca/` 下的 Markdown 页面均提供英文和简体中文。中文版与英文版放在同一目录，命名为 `<name>.zh-CN.md`，两版互加语言切换链接，在同一个拉取请求中更新。文档测试检查标题层级、代码块数量和语言链接，拉取请求还会检查单边修改和删除。评审时请核对两版含义，尤其是命令、限制和示例。供智能体执行的 `SKILL.md`、编译进二进制的 `rust/data/`、冻结的实验记录和 RSI 测试材料不在此范围内。
