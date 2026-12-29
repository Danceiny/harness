# 工程方法

[English](methodology.md)

流程把 Agent 约束在任务上；方法决定任务怎么做好。harness 把方法做成**手册（playbook）**：每本一页，写成操作指引，工作用到时才加载，而不是每个会话都背着。

```sh
harness playbook                  # the list, with when to load each
harness playbook call-chain       # one page
```

每个会话都会携带的约定是十二条短规则（约 3,000 字符，有预算并有测试守卫）。它以指向手册结尾，每本手册都写明自己的触发条件——「什么时候加载」——这样 Agent 在合适的时刻去取合适的那一页，而不是一开始就通读全部。

## 手册

| 手册 | 何时加载 | 一句话核心 |
|---|---|---|
| `priority` | 选择下一步做什么；收到新消息或新截止时间 | 正在发生的损害排在仅是可能的暴露之前；紧急 × 重要随后决定看板顺序；人的重新排序会被执行并明说 |
| `business-architecture` | 改动跨越团队、角色、合作伙伴或客户 | 系统映射构建它的组织（康威定律）：先找负责人，再写代码 |
| `technical-architecture` | 放置改动；新增表、字段、接口、开关或文件 | 领域、仓库、服务、集群——没有经过证明的需求不新增实体 |
| `call-chain` | 涉及请求路径；新增依赖；超时与重试 | 端到端追踪；把每个依赖标为强依赖或弱依赖；弱依赖必须能失败 |
| `incident` | 用户正在受影响，或平时为那一天做准备 | 先用能撤销的步骤止血；恢复要用数字证明；根因另开任务 |
| `timeline-rca` | 事故、回归、不稳定测试、「为什么会这样」 | 先建时间线；相关只是线索不是原因；停在你能证明的原因上 |
| `upkeep` | 没人提的事到期了；同一种告警反复出现；要决定停止维护什么 | 是真的吗、归谁管、系统能不能消除这一类：每个层级问的不一样 |
| `takeover` | 接手没人说得清的系统；离开一个系统；带新人 | 先跑起来再下判断；跟踪一个真实请求；改一处小的；写下你不得不去弄清楚的内容 |
| `testing` | 规划或评审测试；在声称某事可用之前 | 爬阶梯：单元 → 集成 → API → 端到端，每一级证明下一级证明不了的事 |
| `coding` | 编写或评审代码；优化 | 可读优先——忠于意图、表达清晰、优雅；性能是习惯，靠测量不靠猜 |
| `review` | 读别人的改动或设计；回应评审 | 先看该不该做，再看站不站得住，最后看读不读得懂；一条意见写清在哪、会怎样、多严重 |
| `long-term` | 想走捷径时；同一个纠正出现两次；比会话更长寿的工作 | 维护而不是支撑；短期方案是带到期日的声明式例外；教训只学一次 |
| `authorization` | 做任何可能不可撤销的事情之前 | 可撤销：直接做。不可撤销：按场景请示 |
| `environment` | 运行运维操作；验证；创建会留存的东西 | 运维只有一个入口；保留证据；拿走什么就归还什么 |
| `verifiable-environment` | 决定在哪里验证一个断言；搭建测试环境；真正的检查看起来做不到 | 从断言出发：找到它出错时最便宜的可见之处，证明检查打到了你改的东西；那个地方在别人手里时，尽早请示 |
| `expression` | 写任何要给人读的东西 | 结论先行、坦诚（不含糊、坏消息放前面）、简短、标出要点——为那个读者而写 |
| `judgement` | 该不该做；选难以撤回的方案；停掉一件事 | 找出支撑这个选择的假设，在知道结果前写下预期，到那天再回来看 |
| `leadership` | 制定目标/战略、跨席位授权、对齐 P7–P10（`2-2`–`4-1`）的工作、升级或做复盘 | 给上下文而非控制、高标尺（`interrogate`）、全局最优、坦诚升级（`--recommend`）、Day-1 卫生 |
| `definition-of-done` | 创建任务；结束回合；说「做完了」 | Done 是由检查决定的清单，不是感觉；通过检查是地板，不是天花板 |
| `token-efficiency` | 规划大任务；选择模型；委派 | 旗舰模型思考，快模型执行；任何模型都能接手的交接——会话税那一页；见[经济学](economics.zh-CN.md) |
| `super-agent` | 作为与人对话的唯一入口 | 给每条消息建模、保持多个任务、不丢任务地切换 |
| `estimating` | 有人要一个日期；日期有风险或必须拒绝 | 按上几次的实际用时给范围；承诺是另一回事；知道要延期的当天就说 |
| `time-sense` | 每个回合；任何截止时间 | 一小时和一天是不同的工作：并行度、深度、等待 |

## 模板

```sh
harness template                  # the list
harness template rca              # one, to stdout
```

`task-brief`、`context-brief`、`design`、`adr`、`rca`、`test-plan`、`status`——把结论放在最前面、厘清上下文与自主边界的骨架，并在本该写断言的地方要求提供证据。

## 方法在哪里变成机制

一页建议容易认同，也容易被跳过。凡是规则可以被检查的，harness 就用检查代替重复宣讲：

| 规则 | 机制 |
|---|---|
| 开始前说清楚什么算完成 | 没有自己的验收项的任务无法关闭（`acceptance`） |
| 声称前先验证 | `verify` 和每一项的检查都作为命令运行并留存为证据 |
| 不要过度验证 | 代码未变时复用已通过的检查；时间模式决定验证深度 |
| 做完事，而不是宣布下一步 | 停止闸门；`harness drive` |
| 只对不可撤销的事请示 | 绊线、场景、长期授权 |
| 人说过的话不能丢 | 收件箱及其归类 |
| 知道现在几点 | 简报里的时钟与每条消息上的时间 |
| 留下交接 | `handoff` 检查项及其可移植性检查 |
| 结论先行且坦诚 | `harness report lint`（金字塔形态 + 结论含糊检查），以及对过长最终消息的检查 |
| 带着建议升级 | `harness task block --recommend`（以及可选的 `[gates] require_block_recommendation`） |
| 高影响工作用高标尺 | `harness interrogate`（在 `[gates] interrogate_layers` 上自动强制） |
| 收拾干净 | `leases` 检查项；`harness gc` |
| 同一个错不犯第二次——并保持精简 | `harness lesson promote` 把重复变成检查；`harness retro --hygiene` 审计维护税与流程表演 |

无法检查的东西仍然是建议，放在需要它的那一页上。

## 编写自己的手册

手册是 `rust/data/playbooks/` 下的 Markdown 文件，带三行 front matter（`name`、`title`、`load_when`）。测试套件约束每本手册的大小预算，并要求它至少点名一条能把它付诸实践的 harness 命令——只会喊口号的手册不算数。
**通用** craft 内容提交到 harness 仓库本身；某个组织自己保留的内容放在它自己的 pack 里（见[数据组织](data-organization.zh-CN.md)）。

**非通用**的 craft / stack / domain：**不要**放进 harness 或产品仓库。用 `harness packs new <name>`（或 `harness template pack-*` 生成脚手架后手工填写）；pack 的 `manifest.toml` 列出它包含什么，`harness packs check` 校验它。`harness packs sync` 为项目取用固定版本——见[数据组织](data-organization.zh-CN.md)。

**Site** 方法属于产品仓库：检查写在 `.harness/project.toml`，无法检查的写在 `AGENTS.md`。

这里的手册属于 **craft**。语言坑是 **stack** pack；业务不变式是 **domain** pack；仓库命令是 **site**。职业层级一直到 **P10**（`company`）。见[技能与分层](skills-and-levels.zh-CN.md)。
