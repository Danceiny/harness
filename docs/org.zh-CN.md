# 组织——工程团队即系统

[English](org.md)

[从工程团队到公司](company-loop.zh-CN.md) 介绍了公司如何运转：做出来、找到客户、卖出去、持续改进——用 token 换取人类注意力。本页是这个闭环下的组织模型。负责人保留决定；执行席位跑在 token 上。责任、权限、证据和未完成的工作，存在于文件与闸门之中，而不是某个人的脑子里。

工程研发是第一个已经跑起来的 Builder 席位。CLI、主目录和仓库都使用 `harness` 这个名字。

## 已经存在什么

内核已经建模了一个席位。[概念](concepts.zh-CN.md)把工程师定义为一个目录。
[架构](architecture.zh-CN.md)把「谁在工作」和「正在做什么」分开。
[工程方法](methodology.zh-CN.md)把 craft 做成手册，并把可检查的规则变成机制。
[元 harness](meta-harness.zh-CN.md)把每个公司的非通用制度当作组织 pack。
[组织分层](org-layers.zh-CN.md)说明谁可以改哪一层。[企业研发栈](enterprise-stack.zh-CN.md)联邦公司自己的工具。

本页增加的是这些页面所隐含的**组织对象**：负责人、席位、制度、site 和工作，有一个适合创始人的起点，以及日后从工程席位扩展到其他知识工作角色的路线。

## 对象（MECE）

| 对象 | 是什么 | 今天住在哪 | 谁写 |
|---|---|---|---|
| **负责人（Leader）** | 决定什么重要、什么不可撤销的人 | 桌前的人；已注册渠道上的批准 | 人 |
| **席位（Seat）** | 有身份、记忆、权限和证据的具名工作者；其 worker 记录（`harness.worker/v1`）标明所属组织与负责人，并跨 Agent 工具切换保留执行历史（[worker 记录](worker-record.zh-CN.md)） | 工程师主目录（`HARNESS_HOME`） | 席位，在闸门之下 |
| **制度（Institution）** | 可复用的方法与公司规则 | 本仓库 `data/` 里的通用 craft；公司规则在一个组织 pack git | 维护者 / 组织所有者 |
| **Site** | 一个仓库的契约：验证、完成标准、操作 | `.harness/project.toml` | site |
| **工作（Work）** | 带完成标准的一项任务 | 任务记录 + `HANDOFF.md` | 手头席位 |
| **运行时（Runtime）** | 调用工具的模型身体 | Claude Code、Codex、dsh、…… | 借用 |
| **工作台（Workbench）** | 并行席位、工作树、接单 | Orca 及类似工具 | 借用 / 共存 |
| **桥（Bridge）** | 公司 IM、CI、知识库、组织 CLI | `[notify]`、`[archive]`、`harness x` | 声明的，不内嵌 |

一台机器可以承载多个席位（`harness engineer add`、`harness engineer list`）。一个主目录就是一个席位。两个主目录除非复制，否则不共享任何东西。这就是人员编制原语：通过创建主目录来雇佣一个席位，而不是通过提示词。

```text
  Leader(s)
      │  decisions, irreversible yes/no
      ▼
  Org  =  seats  +  institution  +  sites  +  bridges
      │
      ├── Seat (engineer home) ── runtime (dsh / Claude / Codex)
      ├── Workbench (Orca) fans seats across worktrees
      ├── Institution: playbooks + org pack @ rev
      └── Site: .harness/  +  harness x  +  verify
```

## 负责人与 token

这个分工就是产品本身——由 **Context, not Control（给足上下文，而非微操指令）** 治理（[运营原则与领导力](principles.zh-CN.md)）。

**负责人保留**需要人类判断与领导力的工作：

- **清晰的目标与战略：** 做什么、不做什么（非目标）、什么紧急，以及真正重要的标尺；
- **上下文与自主边界：** 给席位完整业务上下文与权衡规则（`harness template context-brief`），而不是一步步微操；
- **不可撤销的行为：** 钱、外部消息、数据丢失、暴露、发布、owner 决策（`harness auth policy`）；
- **品味、全局权衡与制度健康：** 化解跨团队冲突、抬高标尺、修剪死掉的闸门（`harness retro --hygiene`）。

**跑在 token 上的席位保留**可以明确、可检查、可交接的工作：

- 在可逆边界内带着完整主人翁意识把任务带到 `harness done`；
- 用 `harness prove` / `harness verify` 证明，并用 `harness interrogate` 质疑高标准的工作；
- 工作需要时加载手册（`harness playbook`，P7–P10 / `2-2`–`4-1` 席位包括 `leadership`）；
- 及早请示同级负责人（`harness ask add`、`harness ask send --channel engineer`），并带着 `--recommend` 坦诚升级阻塞；
- 留下可移植的交接（`harness handoff --check`）。

完成断言引用证据。带着未完成项停止会被拒绝。负责人不是催促循环。

[hotel-benefits 案例](case-hotel-benefits.zh-CN.md)是成本模型：代码的第一版在第一天就存在；剩下的日子花在验证、环境、等待和假「完成」上。那是人员成本。组织的存在是把这项成本放到系统上。

席位无法压缩的日历时间——供应商账号、评审队列、坏掉的集群——仍然是日历时间。席位记录请示，并继续做能做的工作。

## 创始人起步（最小组织）

一位负责人加一个席位就是一个完整的组织。下面的一切都不需要平台团队。

| 步骤 | 命令 | 完成条件 |
|---|---|---|
| 1. 席位 | `harness setup` | `harness whoami` 说出席位 |
| 2. 身体 | `harness integrate` | `harness doctor` 以如实的级别报告运行时 |
| 3. Site | `harness init` | `.harness/project.toml` 有验证命令 |
| 4. 工作 | `harness task new` | 任务有自己的验收项 |
| 5. 运行 | 已接入的 Agent，或 `harness drive` | `harness dod check` 是终点线 |
| 6. 关闭 | `harness done` | 存在证据 id；交接可移植 |

第二个席位是 `harness engineer add` 加上它自己的 `HARNESS_HOME`。第二个 site 是另一次 `harness init`。一个功能上的并行席位使用工作台；这个内核不会长出一个 IDE（[全景](integrations-landscape.zh-CN.md)）。

公司制度在第一个 site 能完成工作之后到来：

1. 用 `harness template pack-repo`（以及 domain / stack 模板）生成脚手架。
2. 把公司正文放在组织 pack git，绝不放进这个内核仓库（[数据组织](data-organization.zh-CN.md)）。
3. 在 `project.toml` 固定 `rev` 和 site 的 domain id。
4. 关闭时可选发布冷记录（`harness archive publish`）。
5. 重复出现的教训变成检查（`harness lesson promote`）或保留的产物（`harness evolve keep`）。

`harness packs sync` 把固定版本的 pack 只读地取到工程师主目录；离线或远程不可达时用已有副本并说明，同步失败不会挡住任务。`project.toml` 中的 pin 就是契约，`harness doctor` 报告它能否解析。

## 状态

所有状态都是文件。一个不能用 `cat` 读、不能用 `git` / `rsync` 搬的组织，不是这个产品。

| 分区 | 热或冷 | 事实来源 |
|---|---|---|
| 席位主目录 | 热 | 身份、策略、授权、记忆、教训、证据、收件箱、日志、租约 |
| Site `.harness/` | 热 | 验证、完成标准、工具、pack pin |
| 任务 + 交接 | 热，随 git 流动 | 正在做什么 |
| 通用 craft | 随二进制发行 | 编译进二进制的 `rust/data/` |
| 组织 pack | 温 | 固定 rev 的公司 craft / stack / domain |
| 归档 | 冷 | 公司知识库里的已关闭任务叙事 |

来自记忆桥的召回是建议性的。LoopX 的 todo 不会跳过 `harness dod check`。RSI 候选没有经过 keep 路径或 owner 决策，不会变成检查。

## 控制循环

```text
leader speaks
  → inbox logs the message
  → seat triages (task / change / question / decision / feedback / stop)
  → work gets a Definition of Done
  → runtime acts; hook or harness drive holds the gates
  → undoable: silent; irreversible: leader
  → stop: dod check; open items refuse the stop
  → done: evidence, handoff, optional archive
  → same failure twice: lesson → check, or evolve keep
```

`harness brief` 是席位的回合起点。`harness board` 是组织的未完成工作。时钟（`harness clock`）改变深度和等待，不改变完成标准。

每台机器只有一个完成权威。工作台的状态 hook 可以说面板空闲；只有这个内核说工作完成。

## 工程之外的岗位

`engineer.toml` 已经带有 `role`。内核不在意第一批席位是工程师。席位契约与角色无关：身份、收件箱、工作、完成标准、授权、证据、时钟、交接、记忆、租约。

今天工程专属的是 **craft**：手册、默认验证检测、针对 git 和部署的绊线。扩展到其他知识工作，是那个角色新的 craft pack 和 site 契约，而不是新的内核。

| 角色（以后） | 同一个内核 | 新的制度 |
|---|---|---|
| 工程师 | 席位、完成标准、授权、证据 | 现有手册、仓库验证 |
| 其他知识工作 | 席位、完成标准、授权、证据 | 那个角色的 craft + 那个 site 的检查 |

不要为第二个角色加第二个内核。加一个 `role` 不同的席位，加载那个角色的制度。一个角色只有在某个真实 site 能把 Done 表述为检查时才正式发布。

在那之前，产品面向创始人谈论工程团队，因为那是已经机械化的制度。

## 协作平面

来自[集成全景](integrations-landscape.zh-CN.md)：

- 运行时拥有工具调用。组织接 hook 或从外部驱动。
- 工作台拥有面板和工作树。组织记录工作和终点线。
- 长时运行控制和记忆保持为桥。
- 同样声称完成的对等产品是对照，绝不是第二个停止闸门。

dsh 是运行时：skills 根、`AGENTS.md`、插件闸门、无头运行。集成级别保持实际跑过的程度（[集成](integrations.zh-CN.md)）。Orca 是工作台：共存，合并 hook，不替换它的状态 hook。

## 不变式

1. 席位是一个主目录，不是一个会话。
2. 完成是命令结果，不是一句话。
3. 负责人答复不可撤销的请示；席位不能批准。
4. 可检查的制度是检查；其余保持为按需加载的手册。
5. 公司正文留在组织 pack；本仓库保持通用。
6. 借用运行时、工作台、记忆和公司 CLI；不要重建它们。
7. 说出实际验证过的集成级别。
8. 没有经过证明的需求，不新增实体（[参与贡献](../CONTRIBUTING.zh-CN.md)）。

## 缺口（如实）

这些是今天的核心与创始人运营的组织之间的工程缺口。列出来是为了不让任何人把一页文档算成机制。

| 缺口 | 今天 | 要加的机制 | 验收 |
|---|---|---|---|
| 创始人叙事 | [从工程团队到公司](company-loop.zh-CN.md) 勾勒公司闭环（Builder、Seller、独立验证、RSI）、注意力原则，以及今天随附的 0.2 工程席位；CLI 保持 `harness` | 让六步创始人闭环在一个席位和一个 site 上成立 | 创始人不用读内核内部就能走完六步表 |
| Pack 物化 | `harness packs sync` 把固定 rev 只读地检出到席位主目录；离线时用已有副本 | 每次同步检查 manifest，让缓存保持最新 | pin 无法解析或 manifest 无效时 `doctor` 失败 |
| Pack 创建 | `harness packs new <name>` 从随附模板写出 kind、scope 和 path 并跑同一套检查 | 出现新类型时补充模板 | 新 pack 有合法 manifest |
| 组织操作目录 | 样例联邦了三个 hotel-be make 目标；每个 `harness x` 都等待批准且未部署。hotel-be 自己的 `project.toml` 仍未联邦 | 让联邦留在 site 契约上 | 三个真实操作通过 `harness x` 运行并留下证据 |
| 多席位前台 | 收件箱和一个手头任务 | 无需第二个完成权威的并行通道派发 | 两个席位、两个工作树、一次负责人对话 |
| 角色 pack | `role` 是身份文本 | 第二个知识角色的 craft + site 检查 | 一个非工程 site 用检查关闭工作 |
| 运行时覆盖 | Claude enforced；dsh 仍为 `contract`：2026-12-26 在 dsh `0.3.0-rc.5` 上，用脚本模型和手工挂载的 hook 触发了两道闸门 | 让 `harness integrate` 接好 hook 桥；保持级别如实 | 用真实模型的 dsh 会话触发授权和停止闸门 |

这些缺口都不是加入常驻服务、数据库或组织 UI 的理由。配套工具留在命令行之上。

## 建设顺序

1. 让创始人闭环在一个席位和一个 site 上成立（已经是产品）。
2. 把这个对象模型写进创始人和实现者共享的文档（本页）。
3. 让 pack pin 可观察（`doctor`），然后物化 pin。
4. 联邦公司操作；归档已关闭工作。
5. 通过工作台实现并行席位，仍然只有一个完成权威。
6. 当组织对象成为人们安装的东西时，改名产品。
7. 只有在第二个角色拥有可检查的 Done 之后，才扩展角色。

每一步都带着下一个席位能读到的命令或文件落地。无法检查的建议留在手册里。

## 相关

- [运营原则与领导力](principles.zh-CN.md)——六条运营原则、五条领导力原则、Context not Control
- [概念](concepts.zh-CN.md)——席位、工作、完成标准、证据、时钟、交接
- [架构](architecture.zh-CN.md)——文件、两个状态根、默认放行
- [元 harness](meta-harness.zh-CN.md)——管理和创造公司的制度
- [组织分层](org-layers.zh-CN.md)——kind、scope、P5–P10
- [企业研发栈](enterprise-stack.zh-CN.md)——连接公司自己的工具的桥
- [设计纲要](design-brief.zh-CN.md)——负责人留在前台
- [经济学](economics.zh-CN.md)——会话税、维护税、注意力、协作
