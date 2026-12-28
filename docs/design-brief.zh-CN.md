# 设计纲要

[English](design-brief.md)

harness 源自一份书面纲要：一位无人值守工作的工程师必须做对什么。本页把这份纲要放在代码旁边。**纲要的每条需求、今天由什么强制它，以及在没有东西强制的地方——将来由什么机制在哪个版本强制。** 这里不把「某页提到」算作已覆盖。

这个目标对应的组织形态——负责人保留决定、席位跑在 token 上——见 [组织](org.zh-CN.md)。

这一切背后的目标，用所有者的话说：*一个通用 harness，替我完成 100% 的开发工作*——每台机器安装一次，承载任意数量的工程师，每位都能从任何工程背景的人手里接过任意规模的工作，把它推到完成，跨越任意数量的仓库、任意模型和任意编程 Agent；而人留在前台，决定什么重要、什么不可撤销。

## harness 是什么——不是什么

Harness 是一层很薄的东西，里面只有两样：**架构**——一件工作必须满足什么、谁决定什么、记录什么——以及**演化循环**——学到的东西如何变成检查、工具或技能，并在它存在之前的记录上验证。其他一切都借用已经做好这件事的工具。Harness 从不给自己长出身体，尤其永远不是编程 Agent。

| Harness 保留 | Harness 借用 |
|---|---|
| 记录：任务、完成标准、证据、请示、交接、对它的决定 | Agent 身体——Claude Code、Codex、ZCode、dsh——通过它们自己的 hook 和权限接口驱动，从不重建 |
| 规则：完成意味着什么、什么先问、断言引用什么、什么只有人能决定、什么被学进工具 | 工作本身：harness 写工单并启动 Agent 工具自己的 CLI（`delegate`、`drive`）；返回的内容是断言。长运行交给 LoopX 和 Agent 工具自己的子 Agent |
| 应用规则的闸门——工具运行前、任务放下前 | 记忆：工程师的笔记是随工程师走的文件，召回是 OpenViking 的（试验性 Mem0）；Agent 工具保留自己的记忆 |
| 演化循环：从记录中感知、提出、在回放和一致性语料上验证、保留或回退 | RSI 搜索（Gear/Sage/RRSI/…）：只收候选 + 证据（[rsi-adapter](rsi-adapter.zh-CN.md)）。构建、测试和部署：仓库自己的工具链。Harness 写下它是什么并生成入口（M14）；它没有自己的 runner |
| 一种 hook 方言（上下文 / exit 2） | 多厂商 hook 安装：借用适配器（agent-hooks / agentseam），不为每个 CLI 造新方言（[全景](integrations-landscape.zh-CN.md)） |
| 简报与报告：告诉 Agent 和人的内容，按读者需要的形态 | 运维：组织自己的命令行。Token 与成本：Agent 报告的内容 |
| | 界面：仪表盘和其他配套工具是命令行之上的独立包 |

每个模块的规则：点名已经做这件事的外部东西。Harness 代码只做决定的部分、记录的部分，以及通往那个东西的薄桥。

**演化循环才是重点。** 项目调研过的自我改进 harness 们共同点是一个循环，而 harness 已经具备原料——证据、日志、录制语料、授权。从已完成工作的记录中**感知**：同样的失败、同样的纠正、手工做的修复。**提出**对 harness 自身产物的改动——检查、工具步骤、技能、规则。在回放上、针对提出之前录下的内容以及一致性语料**验证**它，然后再让任何东西依赖它。把它作为产物**保留**在仓库，或**回退**。同一个护栏下已经做对的决定会被复用（H6），不再询问。

**这在移植中改变了什么。** 0.1 做过的都没有丢：Rust 二进制全都做。原则排除的是移植过程中在侧面长出来的东西——自己的构建/测试/部署 runner（生成的脚本就是应用，M14）——以及它绝不能长出来的东西：模型驱动、工程师笔记旁边的记忆存储、构建系统、已有维护良好的客户端时再造一个客户端。每个模块是三样之一：一个决定、一条记录，或通往干活的工具的薄桥。

## 现状

| 板块 | 需求数 | 已建成 | 部分 | 建议 | 待建 | 目标版本 |
|---|---|---|---|---|---|---|
| 1. 工程方法 | 16 | 3 | 13 | 0 | 0 | 0.4 |
| 2. Harness 与授权 | 8 | 5 | 3 | 0 | 0 | 0.3 |
| 3. 如何表达 | 2 | 2 | 0 | 0 | 0 | 0.3 |
| 4. 模型需要的补充 | 11 | 6 | 5 | 0 | 0 | 0.3 |
| **总计** | **37** | **16** | **21** | **0** | **0** | |

<<<<<<< HEAD
**2026-12-24 以 `0491cb0` 为准，对照代码重新核对了每一行；H7 于 2026-12-25 随 #266 再次核对，H2 于 2026-12-28 随 #265 再次核对，M11 于 2026-12-28 随 #259 再次核对。**
长期记忆（M12）、核心路径依赖（H7）和交接（A5），现有检查都没有做到需求要求的程度；#266 补上缺口后，H7 重新标为「已建成」；
#259 把 golden 语料纳入独立复验后，M11 上调为「已建成」。
长期记忆（M12）、核心路径依赖（H7）和交接（A5），现有检查都没有做到需求要求的程度；#266 补上缺口后，H7 重新标为「已建成」；
#259 把 golden 语料纳入独立复验后，M11 上调为「已建成」。
长期记忆（M12）、核心路径依赖（H7）和交接（A5），现有检查都没有做到需求要求的程度；#266 补上缺口后，H7 重新标为「已建成」。
=======
**2026-12-24 以 `0491cb0` 为准，对照代码重新核对了每一行；H7 于 2026-12-25 随 #266 再次核对，H2 与 M11 于 2026-12-28 随 #265、#259 再次核对，M6 于 2026-12-28 随 #187 再次核对。** 三行下调为「部分」：
长期记忆（M12）、核心路径依赖（H7）和交接（A5），现有检查都没有做到需求要求的程度；#266 补上缺口后，H7 重新标为「已建成」；
#259 把 golden 语料纳入独立复验后，M11 上调为「已建成」。
>>>>>>> origin/main
四行从「建议」上调为「部分」：归属对照表（M4）、架构检查（M5）、评审（M9）和技术债（M10）；最后一行「建议」，不钻牛角尖（M3），
随 #257 加上路线提示后上调为「部分」。现在由测试保证计数、每行状态和对应文档三者一致。

已建成的都是过程控制：什么不可撤销、什么算完成、尽早请示别人、改动已提交并推送，以及最后一条消息的形态和证据。
差距集中在怎样把工作做*好*。工程方法这一板块，还没有一条做到从头到尾强制执行。

有四条需求是 2026-12-18 补进来的，原来的纲要里没有。[基准案例](case-hotel-benefits.zh-CN.md)暴露出 A10、A11 和 H7，
所有者对案例第 13 行的纠正带来了 M14。

**每条需求都有一份文档**，包含设计、实现和评测三部分：由哪个文件强制，还剩什么、做到什么程度算完成，怎么衡量，跑过什么、说明不了什么。
点每行的编号就能打开。

如何读一行：

- **已建成（built）**——检查或闸门强制它；Agent 无法靠嘴皮子绕过。
- **部分（partial）**——工具存在；效果取决于 Agent 是否选用或是否配置。
- **建议（advice）**——手册这样写；没有检查。
- Issue 一列跟踪剩余工作，已建成的行也可能有。最后一列是计划版本，短横线表示没有排期。

「已建成」还取决于所用的 Agent 工具。Claude Code 和 Codex 的闸门在真实客户端里验证过（`enforced`）。ZCode 按公开契约接入（`documented`），
还没有真实会话证明闸门会触发。六个工具是 `experimental`，其余的只是被告知规则，或与 harness 并存。各级数量见 A4，每个工具跑过什么见
[集成](integrations.zh-CN.md)。

## 1. 工程方法

| # | 需求 | 今天 | 如何变成机制 | Issue | 版本 |
|---|---|---|---|---|---|
| [M1](requirements/M1-priority.zh-CN.md) | 优先级：紧急 × 重要 | **部分**——任务记录为什么紧急、为什么重要，以及损害是否正在发生。看板先排正在发生的损害，再按人定的顺序，然后按严重等级；下一次提示说明什么变了。缺理由只会显示出来，不会拒绝 | 任务写明为什么紧急、为什么重要，损害是正在发生还是只是可能。正在发生的损害优先，其次是人定的顺序；下一次提示说明什么变了、为什么 | [#185](https://github.com/Danceiny/harness/issues/185) | 0.4 |
| [M2](requirements/M2-verification-depth.zh-CN.md) | 效率与质量的平衡：不过度验证 | **部分**——`[risk.low]` 和 `[risk.high]` 规定最低检查，人一句话就能调整单个任务，`harness retro` 显示检查占用的时间比例。剩余时间只限制项目标为可省的检查，等级要项目自己声明。上限里的 30% 仍是时间感手册的数：实测下来它只在短模式里起作用，在本仓库从未限制过任何一项检查，因为这里一个可省检查都没声明 | 由改动路径、严重等级和层级得出风险等级及最低检查，时间再紧也不减。剩余时间只限制额外检查；`harness retro` 显示检查占用的时间比例 | [#185](https://github.com/Danceiny/harness/issues/185)、[#195](https://github.com/Danceiny/harness/issues/195)、[#105](https://github.com/Danceiny/harness/issues/105) | 0.4 |
| [M3](requirements/M3-no-tunnel-vision.zh-CN.md) | ……并且不钻牛角尖 | **部分**——每次工具失败记录规范化命令的摘要；同一命令连续失败三次且中间没有编辑，或距上次检查点的时间超过当时剩余时间的一定比例，就加一条提示要求写一行 `harness checkpoint`。只提示，从不拦截；还没有公布真实会话的误报率 | 同一命令反复失败，或在一条分支上花掉一定比例的剩余时间，就要求写一行检查点：目标、进展、其他路线。先只提示，回放证明准确后再考虑拦截 | [#257](https://github.com/Danceiny/harness/issues/257) | 0.4 |
| [M4](requirements/M4-business-architecture.zh-CN.md) | 业务架构（康威） | **部分**——声明 `[[owners.area]]` 后，跨两个负责人的改动，交接里没有写满的对照表就不能收尾。删除区域要问人。没有声明时 `harness doctor` 会提示，`harness bootstrap --boundaries` 从 CODEOWNERS 起草 | 用真实改动得出误报率，包括本仓库和多团队项目 | [#186](https://github.com/Danceiny/harness/issues/186)、[#258](https://github.com/Danceiny/harness/issues/258) | 0.4 |
| [M5](requirements/M5-technical-architecture.zh-CN.md) | 技术架构：领域、仓库、服务、集群 | **部分**——任何命令都能设为某些路径的必过检查，且不能悄悄放宽。带样例的规则要先在坏样例上失败、在好样例上通过；已知架构工具的检查项会自动起草。路径审批管不到 shell 写入 | 停止时也检查受保护路径 | [#186](https://github.com/Danceiny/harness/issues/186) | 0.4 |
| [M6](requirements/M6-call-chains.zh-CN.md) | 调用链：端到端、强依赖与弱依赖 | **部分**——改动 `[core] path` 或 `[core] chain` 下的代码，交接里要有逐跳表格才能收尾。检查指出哪一跳缺内容、超时超限、重试叠加，或哪个调用方没人到达，以及表格没有认领的洞。强弱由"谁接住了失败"读出来，隔着一层调用的处理分支也算；`harness chain --against` 驳回 Python 代码不支持的强弱判断，读不出来时答 `unknown` 而不是猜 | 用真实服务得出误报率；用不是这里的人写的仓库得出强弱判定的比率；提高 Python 起草的识别率 | [#187](https://github.com/Danceiny/harness/issues/187) | 0.4 |
| [M7](requirements/M7-timeline-root-cause.zh-CN.md) | 时序分析：时间线、相关性、根因 | **部分**——`harness timeline` 把提交、运行、事件和导入的文件放到同一个时钟下，并标出没人记录的时段。假设要有「有它」和「没有它」两次运行才能证实，根因只能引用已证实的。已回放本仓库的一次故障，还没有人用它排查过新故障 | 衡量它能否缩短排查时间：同一故障，用与不用各查一次 | [#188](https://github.com/Danceiny/harness/issues/188) | 0.4 |
| [M8](requirements/M8-test-ladder.zh-CN.md) | 测试：单元 → 集成 → API → 端到端 | **部分**——`harness init` 起草找到的测试级别，并列出缺失的。检查项写明级别；高风险改动要等一项达到要求级别的检查通过，或由你豁免，才算完成。级别只是标签，没人核实，也还没有团队用过 | 用 20 个标注过的仓库衡量识别率；由一个团队用在自己的高风险路径上 | [#189](https://github.com/Danceiny/harness/issues/189) | 0.4 |
| [M9](requirements/M9-readable-code.zh-CN.md) | 编码：可读优先；性能是习惯 | **部分**——有风险的改动由另一个会话签字，没人运行的 linter 会被点名并起草成检查项，承诺变快的任务要有两次可比的运行。误报只在本仓库统计过 | 公布其他仓库的误报；统计每次评审发现的问题；能发现最终消息里的性能结论 | [#190](https://github.com/Danceiny/harness/issues/190)、[#185](https://github.com/Danceiny/harness/issues/185) | 0.4 |
| [M10](requirements/M10-long-term.zh-CN.md) | 长期优于短期：债务、短期支撑 | **部分**——债是一个任务：有代价、负责人、日期或触发条件，与代码里的标记对应；到期会点名，延期要写原因，有提交去掉标记才能关闭。阶梯最低一级之上的豁免必须带日期，到期后该项重新打开、收尾被拒绝，续期会计数、第二次起由人决定。还没有用它还过真实的债，也还没有在真实使用中续期过豁免 | 把本仓库的捷径放进清单用一个版本周期，看到期时还了多少，以及有多少豁免是被续期而不是被决定掉 | [#191](https://github.com/Danceiny/harness/issues/191) | 0.4 |
| [M11](requirements/M11-recursive-self-improvement.zh-CN.md) | 递归自我改进 | **已建成**——从记录中找出信号并排序，回放测量后经人批准保留，或回退。改 harness 自身另有独立复验，用基线提交的 golden 语料回放候选并拒绝未声明的差异；保留合约检查要有一个安静提交或说明没有的原因 | — | [#259](https://github.com/Danceiny/harness/issues/259)、[#14](https://github.com/Danceiny/harness/issues/14) | 0.2（循环），0.5（把 golden 语料作为测量之一） |
| [M12](requirements/M12-long-memory.zh-CN.md) | 长期记忆 | **部分**——事实存成文件，跨会话保留，会话开始时最多显示四条。项目规则先写进仓库（[ORG-X0](#org-x0-收到要求时优先落实项目规范)）。OpenViking 只在主动搜索时用到，简报召回的函数写好了但没有调用 | 把召回接进会话简报并设时限，真实服务器探测改为写入再取回，并测量需要的记忆有没有显示 | [#260](https://github.com/Danceiny/harness/issues/260) | 未排期 |
| [M16](requirements/M16-formal-checks.zh-CN.md) | 并发和状态机的形式化检查 | **已建成**——`harness formal init` 为任意合法名称写出模块名与文件名一致的模型、一个必须违反性质的改坏版本和一份配置；`harness formal check` 拒绝没有不变式或性质的配置，把解析错误算作失败，只有模型成立且改坏的版本确实违反性质时才通过。建议按整词匹配。一个真实状态机（授权申请）放在 `.harness/formal/authorization-request/`，由 CI 用 TLC 运行 | — | [#264](https://github.com/Danceiny/harness/issues/264) | 0.4 |
| [M15](requirements/M15-comment-sicko.zh-CN.md) | Comment Sicko：复述性注释变成类型或 lint | **部分**——`harness comments scan` 把整条注释和下面整条语句比较，跳过字符串和 Markdown 标题，可以看一个文件，也可以只看任务新增的；在 55 条标注样本上准确率 100%、召回率 37%。`harness comments apply` 拒绝作者的会话（退出码 4），由另一个会话或人执行并记录删掉的原文；每条结果记为删除、保留（附理由）或替换（换成一坏一好样例证明过的 lint） | 在更大的、两位读者标注的样本上把召回率提到 60% 以上；可选的 `comments.clean` 检查项 | [#190](https://github.com/Danceiny/harness/issues/190)、[#263](https://github.com/Danceiny/harness/issues/263) | 0.4 |
| [M13](requirements/M13-long-tasks.zh-CN.md) | 长任务 | **已建成**——单个任务可跨会话、跨机器继续（交接、导出、`harness drive`、LoopX 桥）。分叉有自己的验收，可按兄弟分叉的依赖排序（拒绝循环），未了结时扣住父任务（完成或写明理由取消才放行），绑定到接手它的检出并在那里检查，还能随父任务导出（`--with-forks`） | 分叉写明依赖哪几块，只推荐就绪的块。父任务等全部了结后再整体检查；每一块在自己的工作树里检查 | [#261](https://github.com/Danceiny/harness/issues/261) | 0.5 |
| [M14](requirements/M14-learned-toolchain.zh-CN.md) | 仓库如何构建、测试和部署被学习一次——之后由 harness 生成和维护工具 | **部分**——由清单生成脚本和技能。两次有记录的运行显示工具链缺少或过旧，会提出 `[[toolchain]]` 声明（不安装），像其他候选一样保留或回退；停止闸门只接受写明两次运行的交代，或文件在失败运行之后写过的工具改动记录。固定规则只覆盖它列出的那些报错 | 从两次有记录的失败里认出缺少或过旧的工具链，只建议声明，不负责安装。交代必须写明是哪两次运行。测量固定规则能认出多少真实失败 | [#262](https://github.com/Danceiny/harness/issues/262) | 0.3 |

## 2. Harness 与授权

| # | 需求 | 今天 | 如何变成机制 | Issue | 版本 |
|---|---|---|---|---|---|
| [H1](requirements/H1-operations-catalogue.zh-CN.md) | 组织操作的一条命令行（组织级运维 CLI——联邦而非内嵌） | **部分**——组织的文件和项目固定的 pack、工程师、仓库各级文件合成一份目录。审批要求只增不减，直接输入命令也受约束；pack 新版本去掉的要求等人决定；条目声明类型、预演和回滚 | 组织文件随 pack 同步并固定版本；接入一个真实组织的命令行 | [#184](https://github.com/Danceiny/harness/issues/184)、[#28](https://github.com/Danceiny/harness/issues/28)、[#159](https://github.com/Danceiny/harness/issues/159) | 0.5 |
| [H2](requirements/H2-evidence-retention.zh-CN.md) | 所有验证轨迹和产物至少保留三个月 | **已建成**——运行记录保留 100 天并有链式摘要，被改过就不再算通过，没留住的产物会列出原因。项目在 `[evidence] artifacts` 里声明产物路径，闸门或检查运行会保留其中在本次运行期间写入的文件，删掉路径按放宽契约询问。写低于下限的值（包括 90）会在原处提高到 100。`[mirror] target` 会把每条记录脱敏后复制到本机之外，运行也可以写明测的是什么（`--on`、`--on-read`） | —（已随 [#265](https://github.com/Danceiny/harness/issues/265) 关闭） | [#181](https://github.com/Danceiny/harness/issues/181)、[#236](https://github.com/Danceiny/harness/issues/236)、[#235](https://github.com/Danceiny/harness/issues/235)、[#265](https://github.com/Danceiny/harness/issues/265) | 0.5 |
| [H3](requirements/H3-reclaimed-environments.zh-CN.md) | 环境被回收 | **部分**——在 Claude Code 里，hook 登记能证明由本会话启动的进程、容器和工作树，会话结束或崩溃后归还。过期租约在下一次 hook 回收，证明不了归属的进程只列出、不动。其他工具里进程仍靠手工登记。真实 docker、真实浏览器和 node 进程在 Agent 替身下能回收，CI 里在跑；还没有跑过真实的 Agent 会话 | 每种 Agent 工具跑一次真实会话，结束后什么都不留；用真实容器引擎验证；覆盖前端工作的浏览器、监听进程和开发服务器 | [#182](https://github.com/Danceiny/harness/issues/182)、[#104](https://github.com/Danceiny/harness/issues/104) | 0.3 |
| [H4](requirements/H4-reversible-allowed.zh-CN.md) | 可撤销操作被允许 | **已建成**——没有规则认出的操作直接执行，不询问。默认也不记录，项目可以开启审计，按任务和原因查看。改动别人正在用的东西和已声明的核心路径，虽能撤销仍会询问，这是有意的 | 在真实使用中看审计：哪些程序总是 `unmatched` | [#183](https://github.com/Danceiny/harness/issues/183) | — |
| [H5](requirements/H5-irreversible-by-scenario.zh-CN.md) | 不可撤销操作：按场景、被记住、可由人调整 | **已建成**——8 个场景、33 条规则、15 个检测器，按 shell 实际执行方式读命令行。其中 5 个场景是红线，每次都问。人用 `policy.toml` 调整。没有规则认识的操作会直接执行 | 检查连接器工具收到的内容；按领域提供规则包；支持封网期；在 Codex、ZCode 真实会话中验证闸门 | [#250](https://github.com/Danceiny/harness/issues/250)、[#233](https://github.com/Danceiny/harness/issues/233)、[#238](https://github.com/Danceiny/harness/issues/238)、[#196](https://github.com/Danceiny/harness/issues/196) | — |
| [H6](requirements/H6-three-in-a-row.zh-CN.md) | 同一个请示连续批准三次后自动放行 | **已建成**——连续三次同意成为长期授权，按场景、范围和项目累计，消息和共享改动按目标算。红线永远不会自动放行。拒绝即清零，授权可列出、可撤销 | 确认语写明授权覆盖的目标；封网期暂停授权但不清除 | [#238](https://github.com/Danceiny/harness/issues/238)、[#266](https://github.com/Danceiny/harness/issues/266) | — |
| [H7](requirements/H7-core-path-dependencies.zh-CN.md) | 核心请求路径依赖什么是人的决定 | **已建成**——声明 `[core]` 后，用编辑工具增删依赖行要等人同意。shell 写入的行通过 `core-deps` 项挡住每次停止和 `harness done`，授权写明文件和行（`core-path:<文件>#<摘要>`），编辑和停止认可同样的批准、授权和已归类消息。没有 `[core]` 的仓库不会被问 | —（随 [#266](https://github.com/Danceiny/harness/issues/266) 关闭） | [#266](https://github.com/Danceiny/harness/issues/266) | 0.3 |
| [H8](requirements/H8-verifiable-environments.zh-CN.md) | OTA 与 IM 的验证环境 | **部分**——项目检查项能按十一个维度写约束，由命令或说协议第 1 版的提供方读出；不符就不运行，运行期间值变了就作废，矩阵每格跑一次，能观测窗口，未撤销的副作用挡住任务关闭。检查项能把一组资源全认领或全不占、准备和执行操作，运行后全部撤销；任务开始时先解析各检查项的要求；提供方可为组织一次性登记。k8s 泳道桥接器把任务改过的服务绑定到任务提交，对没有节点的真实 API Server 达到 L3；compose 桥接器在 docker 快照上达到 L3。还没接过有节点的集群、docker 守护进程、配置中心、设备农场或供应商沙箱 | 十一个维度；带约束、可绑定任务提交的规格；提供方是说带版本 JSON 协议的可执行文件（discover、identify、health、claim、unclaim、prepare、act、observe、compensate）；先隔离、再乐观校验，不在本机加锁；指纹封印进记录；一致性级别 L0–L4 | [#316](https://github.com/Danceiny/harness/issues/316)、[#236](https://github.com/Danceiny/harness/issues/236) | 0.5 |

## 3. 如何表达

| # | 需求 | 今天 | 如何变成机制 | Issue | 版本 |
|---|---|---|---|---|---|
| [X1](requirements/X1-conclusion-first.zh-CN.md) | 金字塔：结论先行、简短、标出要点 | **已建成**——每次停止都检查最后一条消息。长消息查开头、段落、总长和加粗（一到五处），短消息只查未说明的编号。只看形式，不看内容 | 继续用规则检查；连续退回仍无进展就交给人 | [#196](https://github.com/Danceiny/harness/issues/196) | 0.3 |
| [X2](requirements/X2-reader-views.zh-CN.md) | 多种视角：给工程师、架构师、质量、负责人；产品和业务 | **已建成**——配置里写平时的读者，任务或消息可另行指定。停止闸门按这位读者的篇幅和需要的内容判断，并写明用的是谁的标准。一条命令从同一份记录准备多个版本，检查会比对数字和未完成项。看的是用词，不是意思 | 继续用规则检查；找真实读者测一测 | [#192](https://github.com/Danceiny/harness/issues/192) | 0.3 |

## 4. 模型需要的补充

| # | 需求 | 今天 | 如何变成机制 | Issue | 版本 |
|---|---|---|---|---|---|
| [A1](requirements/A1-definition-of-done.zh-CN.md) | 完成标准：通用项加每任务项，创建时设定、可变更 | **已建成**——八个通用项，涉及时另有 `checks`、`owners`、`chain`、`escalation`，再加项目的项和任务自己的项；变更留痕。Agent 的证明必须指向通过的运行或人的消息 | 验收项可指定签收人，Agent 不能代签；独立验收先旁路试点 | [#234](https://github.com/Danceiny/harness/issues/234)、[#122](https://github.com/Danceiny/harness/issues/122) | — |
| [A2](requirements/A2-hook-driven.zh-CN.md) | 由 hook 驱动，而不是靠人推 | **已建成**——停止闸门，在 Claude Code 和 Codex 上确认能拦住。ZCode 为 `documented`：接了同一道闸门，没有真实会话验证。没有 hook 的工具用 `harness drive` | 有真实运行记录才上调级别；测出每个任务要人催几次 | [#196](https://github.com/Danceiny/harness/issues/196)、[#199](https://github.com/Danceiny/harness/issues/199) | 0.1，0.3 加强 |
| [A3](requirements/A3-token-efficiency.zh-CN.md) | Token 效率：旗舰思考，快层级执行 | **部分**——角色映射到层级，`harness delegate` 发出有边界的工单。`harness economics usage` 按任务和层级给出 Token、成本和时间，含主会话，未知就写未知。`harness retro` 会点名编辑都留在旗舰上的任务。还没有用一批真实任务出过报告 | 先拿到真实数字。离线比较之后才做自动路由，并且能关闭 | [#193](https://github.com/Danceiny/harness/issues/193) | 0.3 |
| [A4](requirements/A4-agent-agnostic.zh-CN.md) | 模型无关、Agent 无关、本地云端可互换 | **部分**——状态都是文件，任何 Agent 都能读。二十五项里两个 enforced、一个 documented、六个 experimental、十个仅有约定、三个 coexist、两个 bridge、一个 channel。本地 MCP 服务器能读任务、写检查点，但不是闸门 | 用同一个可重跑的脚本，在各工具的真实会话里查三项闸门，有记录才升级。仅有约定的工具用 `harness drive` | [#196](https://github.com/Danceiny/harness/issues/196)、[#108](https://github.com/Danceiny/harness/issues/108)、[#128](https://github.com/Danceiny/harness/issues/128)、[#273](https://github.com/Danceiny/harness/issues/273) | 0.2、0.5 |
| [A5](requirements/A5-task-handoff.zh-CN.md) | 每任务一份交接，持久且保持最新 | **部分**——每个任务一份 `HANDOFF.md`，事实部分由 harness 保持最新。检查点保存写入时内容的摘要；内容此后变过，完成、暂停、阻塞都会拒绝；没写下一步时，暂停和阻塞也会拒绝。接手时间没有测过 | 写下一步的办法，好让未完成的任务能被要求写明下一步；由第二个 Agent 在隔离的地方接手，以及接手要多久 | [#128](https://github.com/Danceiny/harness/issues/128)、[#199](https://github.com/Danceiny/harness/issues/199)、[#267](https://github.com/Danceiny/harness/issues/267) | 0.1；保持最新的检查尚未排期 |
| [A6](requirements/A6-workspace-sync.zh-CN.md) | 关键工作区文本保持同步 | **已建成**——每个改动过的仓库都有 `committed` 和 `pushed` 项。任务记录只在工程师主目录，靠 `harness task export` / `harness task import` 迁移；导出先列出将带走的内容，发现常见敏感内容时拒绝，默认不带原始日志（`--with-logs` 才带），并带上只在交接里提到的证据，带不了的会指明 | 本页没有剩余；把证据镜像到机器之外属于 H2 | [#235](https://github.com/Danceiny/harness/issues/235)、[#268](https://github.com/Danceiny/harness/issues/268) | 0.1；任务包 0.2.1 |
| [A7](requirements/A7-portable-references.zh-CN.md) | 交接引用是工作区相对的 | **已建成**——`harness handoff --check` 和 `handoff` 项拒绝主目录路径、工作区根目录、失效链接、任何绝对路径的链接目标，以及经 `../` 或符号链接解析到工作区外的链接。正文的根目录名单现在包含 `/data`、`/srv`、`/etc`、`/usr`、`/workspace` 和网络共享，而 `/api/orders` 仍通过 | 只在交接里引用的证据 id 随交接导出（A6） | [#269](https://github.com/Danceiny/harness/issues/269) | 0.1 |
| [A8](requirements/A8-front-desk.zh-CN.md) | 前台：一次对话、多个任务、每条消息建模 | **部分**——每条消息都记录并归类。前台会话能把任务派到后台通道，每条通道一个工作树，超出上限的排队，是否完成由检查决定。重新拿起任务时会列出人对它说过的话，对整个任务有效的在最前。还没有真实 Agent 跑过通道 | 前台为每个独立任务开工作树和后台会话，超出上限的排队，按检查结果汇报。拿起任务时列出人对它说过的所有话 | [#194](https://github.com/Danceiny/harness/issues/194)、[#103](https://github.com/Danceiny/harness/issues/103) | 0.3 |
| [A9](requirements/A9-time-sense.zh-CN.md) | 强烈的时间感 | **部分**——时间模式规定后台通道数、等人时长和额外检查用时，项目可以改数字。等待到时提醒一次，绝不当作同意。因时间没跑的检查会写明未做，必过的检查总要跑。还没有在真实工作里测过 | 用真实任务得出数字：等待过久的有多少，超期后人才知道的有多少 | [#195](https://github.com/Danceiny/harness/issues/195)、[#271](https://github.com/Danceiny/harness/issues/271) | 0.3 |
| [A10](requirements/A10-ask-first.zh-CN.md) | 别人的事第一时间请示，而不是等到最后 | **已建成**——请示有记录，写明做什么、找谁、何时要。阻塞要指明承载它的已发请示（`--ask <id>`）；没指明、草稿超过 30 分钟没发、请示过期（每个期限一次，要求一个动作），都会拦下。`ask send` 不写编号时发出全部草稿 | 哪些事先送到人面前、什么时候送（#155、#156）；创建任务时逐条过验收项（仍是建议） | [#155](https://github.com/Danceiny/harness/issues/155)、[#156](https://github.com/Danceiny/harness/issues/156)、[#270](https://github.com/Danceiny/harness/issues/270) | 0.3 |
| [A11](requirements/A11-claims-cite-evidence.zh-CN.md) | 完成断言引用其证据 | **已建成**——最后一条消息里的结果陈述要引用运行或提交。运行必须通过、未被改过、与当前文件一致。退回一次，之后计数；不检查引用与断言是否相关 | 若试点证明有效，把断言和观察绑定到同一对象 | [#125](https://github.com/Danceiny/harness/issues/125) | 0.3 |

## 5. 它共存的工具

Claude Code、Codex、ZCode、Qoder、MiniMax Code、dsh、LoopX（长任务）、OpenViking（记忆）、Orca、CC Switch 和 Key——各自处于实际验证过的级别，绝不是期望的级别。[集成](integrations.zh-CN.md)有表格和各层含义。

## 基准

以上一切都对照一个真实任务评判：[跨十个仓库、耗时二十五天的酒店权益功能](case-hotel-benefits.zh-CN.md)，且尚未完成。在 harness 下，同一个任务——同样四份源文档、同样的基线——要在两小时内做到*工程师力所能及的一切*：每个仓库验证并推送、调用链每一跳有测试、每个合并请求打开、每条需求行被覆盖、每个外部依赖已发出请示、一份生成的报告。案例页有数字、记录显示的十三个原因，以及每个原因由哪个机制消除。[经济学](economics.zh-CN.md)把这些数字映射到按谁付钱的四本账——会话税、维护税、人类注意力成本、协作成本——并说明今天计量了什么、**A3** 和 **A9** 在 0.3 还欠什么。

## 为什么用 Rust 写

hook 在每个会话的每个工具调用上运行，在每台机器上，只要 harness 被使用就一直运行：它们的成本每天被支付数千次，并随读取的历史累积。在一台机器上实测（一个读取输入、读一个小状态文件、应用三条规则的最小 hook；30 次中位数）：

| | Rust | Go | Bun (TypeScript) | Node (TypeScript) | Python 3.12 | Python 3.9 |
|---|---|---|---|---|---|---|
| 单次调用 | **3.9 ms** | 6.0 ms | 15.6 ms | 61.6 ms | 19.9 ms | 29.9 ms |
| 内存 | 3 MB | 6 MB | 17 MB | 84 MB | 17 MB | 11 MB |
| 二进制 | 1.5 MB | 2.7 MB | 62 MB | — | — | — |

原来的 Python 内核每个 hook 要 77–132 ms，且随消息历史增长：无历史 94 ms，五万条消息时 433 ms，因为每个 hook 都重放整份日志。移植降低了地板，并在同一步用索引取代了重放。一个没有解释器的二进制，也让「一条命令安装，多年可用」在没有 Python 3.9 的服务器上成为事实。

## 路线图

| 版本 | 落地什么 |
|---|---|
| **0.2 — Rust 内核** | 产品是 Rust 二进制（没有 Python oracle，没有切换闸门）；模型修正（一台机器承载多个工程师，一个工程师在任何仓库工作）；请示、断言、harness 生成的工具和演化循环（A10、A11、M14、M11）；ZCode 按已记录契约接入 hook；本纲要作为诚实记录。**已发布**：2026-12-19 发布 0.2.0，2026-12-23 发布 0.2.7 |
| **0.3 — 补丁成真** | `main` 上已完成：每次停止检查金字塔（X1），由目标、完成和证据生成任务（`harness intake`），小改动的决定账本（`harness decision`），证据链式摘要（H2），按读者评判报告（X2），在 Claude Code 里由 hook 回收环境（H3），各时间模式的上限（A9）。未完成：Token 与成本记账（A3），并行通道（A8），核心路径未经同意不能收尾（H7），从失败中学习（M14） |
| **0.4 — 方法变成机制** | `main` 上已完成：归属对照表闸门（M4），能自证的架构规则（M5），调用链检查（M6），时间线与经证实的根因（M7），高风险改动要做到的测试级别（M8），有风险的改动由别人读过、性能结论要有数据（M9），债务台账（M10），引用失败运行的只读质询（`harness interrogate`），教训升级前先在坏代码上失败（`harness correct`），结果有意义的形式化检查（M16：起始模型能解析，改坏的版本必须违反性质，空模型被拒绝）。此后在 `main`  `main` 上完成：深挖前的检查点（M3，只提示）。未完成：带理由的优先级（M1），按风险决定深度（M2），安全的注释清理（M15） |
| **0.5 — 组织** | [元 harness](meta-harness.zh-CN.md)：组织 pack 按固定版本同步、检查和创建（[#272](https://github.com/Danceiny/harness/issues/272)）；H1 操作目录；H2 镜像到本机之外；复验候选时回放 golden 语料（M11）；M13 带依赖的分解；逐个工具实测闸门（A4）。本地 MCP 服务器已在 `main` 上 |

### 工作在哪里跟踪

上面各表的 Issue 一列覆盖全部 37 条需求。它们以及相关工作归在这些路线图下：

| 路线图 | 内容 |
|---|---|
| [#256](https://github.com/Danceiny/harness/issues/256) | 本纲要里到 2026-12-24 为止没有 issue 的缺口 |
| [#180](https://github.com/Danceiny/harness/issues/180) | 愿景评估，覆盖上面大部分需求 |
| [#231](https://github.com/Danceiny/harness/issues/231) | 团队协作、客户交付和硬件：审批与证据要写明人和设备 |
| [#154](https://github.com/Danceiny/harness/issues/154) | 独立验收、人类注意力、验证器持续改进、跨组织迁移经验 |
| [#122](https://github.com/Danceiny/harness/issues/122) | 独立交付验收试点 |
| [#14](https://github.com/Danceiny/harness/issues/14) | 让 harness 研发自己：RSI、Seller、Organization、Ecosystem |
| [#140](https://github.com/Danceiny/harness/issues/140) | 从趋势中学习审美判断 |
| [本机资源](host-resource-issues.zh-CN.md) | 多个构建和工作树共用一台机器 |
| [#81](https://github.com/Danceiny/harness/issues/81) | MoonBit 双栈：做了一条命令并实测，不再往下做（[原因](moonbit-dual-stack.zh-CN.md)） |

### ORG-X0 收到要求时优先落实项目规范

**[#163](https://github.com/Danceiny/harness/issues/163) · P1 · [#154 组织经验迁移](https://github.com/Danceiny/harness/issues/154) · [最初路线图 #164](https://github.com/Danceiny/harness/pull/164)**

**已实现，由 [#167](https://github.com/Danceiny/harness/pull/167) 合入。** 三个阶段都有测试，用的是合成要求。识别靠词组匹配，可能漏判。
真实要求的首次落实率，以及用两个真实工具的复验，都还没有测过。议题已关闭，后一项应并入 [#160](https://github.com/Danceiny/harness/issues/160)。

“以后新增导出字段都要同步更新示例。”首次收到这条要求，就查找导出模块的规范和测试。已有规则就引用，有缺口就补齐并验证。用户无需再提醒“把它写进仓库”。

| 阶段 | 验收条件 |
|---|---|
| 1. 写入记忆前判断范围 | 从任务、变更、决定和反馈中识别对后续贡献者也生效的要求。拆分混合指令。一次性例外留在任务里，个人偏好不进 Git。项目规则有了可核实的仓库依据后，个人记忆最多只在获准时保存索引。 |
| 2. 复核漏分流 | 对照已采集的要求与分类记录。把同一条团队规则分别误标为个人偏好和未声明范围的变更，两种情况都应触发复核。真正的个人偏好与一次性要求应正常通过。无钩子时可手动补录脱敏摘要，未观测部分的覆盖情况标为未知。 |
| 3. 核实仓库依据 | 规范或检查必须已提交且能找到。仅写记忆、文件未提交、入口断链或测试名失效均不能通过。中断后仍能看到未落实的要求。区分分支已有证据与默认分支已生效。 |

**首要指标。** 独立标注已采集的要求。以全部明确项目要求为分母，以首次处理就提供有效仓库依据的条数为分子。另列仅写记忆、漏分流、个人指令误入仓库的条数。

**后续验证。** 在新克隆和空白用户目录中，只告诉另一个 Agent “新增价格字段”，观察它是否主动更新示例。撤掉示例改动时测试应失败，恢复后应通过。合并后在默认分支上用两个真实工具双向复验，未实测的方向保留未验证状态。

**与其他议题的关系。** 可执行的纠正按 [#31](https://github.com/Danceiny/harness/issues/31) 形成回归案例。
已获准复用的规则可作为 [#159](https://github.com/Danceiny/harness/issues/159) 的导出样本，
由 [#160](https://github.com/Danceiny/harness/issues/160) 验证跨组织适用性。后两项可以先用合成样本推进。

### Poteto 缺口（平实语言）

四个模块都已接入命令行。

| 想要 | 命令 | 还缺什么 |
|---|---|---|
| 只给目标、完成和证据就能派发 | `harness intake` | 暂无已知缺口 |
| 每个改动保留或丢弃，早上给一页评审 | `harness decision show` | 暂无已知缺口 |
| 删除只复述代码的注释 | `harness comments` | 大约每八条错一条，作者自己也能删除（M15） |
| 并发用 TLA+/TLC，默认关闭 | `harness formal` | 暂无已知缺口（M16） |
| 删除只复述代码的注释 | `harness comments` | 在规则作者标注的小样本上召回率 37%（M15） |
| 并发用 TLA+/TLC，默认关闭 | `harness formal` | 起始文件多数情况下无法解析（M16） |
| Cursor 支持 | — | 不做 |

## 未覆盖的内容

明说出来，免得有人以为相反：

- **评判工作本身。** harness 把 Agent 约束在完成标准上；错误或浅薄的完成标准仍然能通过。给有一定风险的任务加独立评审（M9），以及独立验收试点（[#122](https://github.com/Danceiny/harness/issues/122)），能缩小这个问题；验收项仍然是人的杠杆。
- **无法检查的品味。** 可读性和优雅是被评审的，不是被测量的。harness 让评审发生，并保留仓库自己的工具能检查的内容；它不能让代码变好。
- **隔离。** 绊线约束出于好意的 Agent；它们不是沙箱。它们看不到的东西——运行时拼出来的命令、按名字运行的脚本——列在[授权](authorization.zh-CN.md#它拦不住什么)。
- **Windows。** 目前仅 POSIX。没有单独建 issue，[#231](https://github.com/Danceiny/harness/issues/231) 要求先确认有真实的客户需求。
- **ZCode 的真实会话和真实 OpenViking 服务器。** 这些集成按公开契约实现，并用替身测试。真实运行由 [#196](https://github.com/Danceiny/harness/issues/196) 和 [#260](https://github.com/Danceiny/harness/issues/260) 跟踪。
