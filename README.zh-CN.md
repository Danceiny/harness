# harness

[English](README.md)

**编程 Agent 说做完了。真的吗？**

检查没通过，harness 就不让 Agent 停下；不能撤销的操作先拦住，等你决定；证据都留着。在 Claude Code 和 Codex 里强制执行，[其他 Agent](#支持的工具)支持程度较低。

![Agent 说付款功能正常。harness 不让它停：连点两次扣了两笔。Agent 改好后检查通过。接着它想删掉一张生产库的表，harness 拦下命令，人在手机上拒绝，任务随后关闭。](docs/assets/demo.zh-CN.png)

*Agent 的言行是脚本。harness 的回答是真实输出，为了放得下做了删减（[制作过程](scripts/demo/record.py)）。手机 app 是预览版。*

## 核心理念

**买得到算力，买不到第 25 个小时。**

你投入一小时的注意力，能换来多少经得起验证的成果？这是 harness 的[北极星指标](docs/economics.zh-CN.md)。

永久工程师在日常协作中践行字节范，汇报时结论先行，评审时敢于质疑。每一次交付，都是它磨炼判断力、赢得信任的机会。

<table>
  <tr>
    <td width="33%" valign="top">
      <a href="docs/principles.zh-CN.md"><img src="docs/assets/core-bytestyle.svg" width="100%" alt="两位工程师比较方案 A 和 B，把暴露差异的反例加入回归检查。"><br>
      <b>01 · 可执行的字节范</b></a><br>
      让不同角色各提方案，拿一手数据做选择。把教训写进检查，也定期复盘那些一再被豁免的规则。
    </td>
    <td width="33%" valign="top">
      <a href="docs/requirements/X1-conclusion-first.zh-CN.md"><img src="docs/assets/core-pyramid.svg" width="100%" alt="同一次重复扣款，负责人看到暂缓发布的建议，工程师看到触发问题的操作。"><br>
      <b>02 · 金字塔表达</b></a><br>
      先说结论，再讲理由，证据随时可查。同一份记录，负责人先看要做的决定，工程师先看怎么复现。
    </td>
    <td width="33%" valign="top">
      <a href="docs/integrations.zh-CN.md"><img src="docs/assets/core-mean-review.svg" width="100%" alt="重试成功后，评审者追问是否只扣了一笔。核账发现两笔，修复后重放只扣一笔。"><br>
      <b>03 · 大 mean 人</b></a><br>
      敢反问，也经得起反问。每次交锋都该多弄清一个事实，多往前走一步。错了就修正、复验，站得住就讲清依据。
    </td>
  </tr>
  <tr>
    <td width="33%" valign="top">
      <a href="docs/record.zh-CN.md"><img src="docs/assets/core-engineer.svg" width="100%" alt="Ada 换了工具，P5 任务和 P6 模块经历仍在。P7 系统层面的经验还有待积累。"><br>
      <b>04 · 永久工程师</b></a><br>
      从交付一项任务到负责整个系统，换模型也能保留成长记录。对照目标职级，能看见还缺哪些经历。
    </td>
    <td width="33%" valign="top">
      <a href="docs/question-distillation/pilot.zh-CN.md"><img src="docs/assets/core-distillation.svg" width="100%" alt="本地回放后续决策，反复出现的追问被提炼成下次开工的提示。"><br>
      <b>05 · 判断力蒸馏</b></a><br>
      你反复追问的，往往是工程师容易漏掉的。用后来的决策检验早先的疑问，反复出现的主题才会成为开工提醒。
    </td>
    <td width="33%" valign="top">
      <a href="docs/authorization.zh-CN.md"><img src="docs/assets/core-trust.svg" width="100%" alt="发给 Ada 的消息连续三次获批后可自动放行。换成 Bob 或要发布时仍需请示。"><br>
      <b>06 · 渐进式信任</b></a><br>
      发给同一人的例行消息，连续获批后可以免问。换了收件人就重新确认。触及红线，每次都要你决定。
    </td>
  </tr>
</table>

在同一台机器上，Claude Code 和 Codex 共享[记忆与教训](docs/concepts.zh-CN.md#记忆与教训)。[配对自己的设备](docs/concepts.zh-CN.md#你自己的几台机器)后，可运行 `harness peer serve` 在局域网内同步。与同事协作时，通过[团队网络](docs/team-network.zh-CN.md)收发消息，也可以[跨项目协查](docs/project-relations.zh-CN.md)，请下游团队核对指定版本和环境。

## 快速开始

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

macOS 和 Linux 上都是单个静态二进制。不主动开启就没有常驻服务；没有数据库，不需要账号。[安装程序做了什么，以及其他装法](#安装)。

**先看再装。** 在本仓库根目录运行 `sh orca/handoff.sh --try`，它会在临时目录里用真实 CLI 重放一个付款 bug；没装 CLI 时会临时下载并校验演示版。无需模型或账号。

**喜欢用窗口？** [安装 Harness Desktop v0.0.1](docs/desktop.zh-CN.md#在-mac-上安装)，管理项目、任务和团队黑板。也可以在 [Orca 侧边栏](orca/README.zh-CN.md)打开同一份工作台。[Android app](docs/android.zh-CN.md) 仍为预览版。

[第一幕](#第一幕) · [我们要走到哪](#我们要走到哪) · [今天能跑什么](#今天能跑起来什么与正在建什么) · [安装](#安装) · [支持的工具](#支持的工具) · [文档](docs/README.zh-CN.md)

## 第一幕

今天，这份工作是一个编程任务。你只给出目标和你不肯交出去的边界。harness 把其余的事收成契约、绑在提交上的证据，以及下一场会话打得开的交接。

顾客点了两次 Pay。你只说一句：

> 给支付客户端加重试。3 小时内要。同一笔订单不能扣两次。

席位把「做完」写成机器能核对的标准。重试测试必须通过，幂等也必须单独评审：单元测试变绿，并不能证明「扣款成功但响应超时」之后不会再扣一次。

下面假设仓库已经接入、stop hook 已启用，并且项目里有 `make test-retry`。请换成你自己的验证命令。这段对白展示的是一次运行的形状。

```text
你      给支付客户端加重试。3 小时内要。
        同一笔订单不能扣两次。
agent   harness task new "Add retry to the payment client" --due 3h \
            --dod "The same order is not charged twice" \
            --check "Retry tests pass :: make test-retry"
        ……干活……
agent   （试图停下来）
harness Do not stop here. Task T-…-add-retry is not done — due in 2h10m [sprint].
        - D2 Retry tests pass — exit 1 — `make test-retry` … FAILED test_backoff
agent   ……修复、提交、推送……
agent   harness done --summary "Payment client retries three times; one order, one charge"
harness DONE T-…-add-retry @4c7c19e374a1 — Payment client retries three times; one order, one charge
          evidence: E-20260301-9d8892
```

你审查这份记录：

| 审查问题 | 在仓库里运行 |
|---|---|
| 还有什么未完成，或谁在等我拍板？ | `harness brief` |
| 哪些验收条件还没过？ | `harness dod check` |
| 具体跑了什么命令，对应哪个提交？ | `harness evidence show E-20260301-9d8892`（换成实际输出的编号） |

当 Agent 伸手去做一件不能撤销的事时，席位会停下来等你：

```text
agent   git push --force origin main
harness Not run: this cannot be undone — force-pushing a protected branch rewrites history other people build on.
        Request R-20260301-a1b2c3 (scenario data-loss, scope protected-branch:main) is on a red line.
agent   harness auth plan R-20260301-a1b2c3 --impact "two commits leave main" --rollback "push 4f1c2aa back"
你      approve R-20260301-a1b2c3 main
```

关掉这场会话。用同一位工程师、在同一工作目录另开一场，问还剩什么、怎样才算做完。`harness brief` 从交接里回答，无需再贴第一场聊天。

这就是 **做出来**：一个想法变成了人可以验收的已核对工作，下一场会话还能接着干。**找到客户**、**卖出去**、**持续改进**仍在[路线图](#今天能跑起来什么与正在建什么)上。要把这个席位接到你的仓库，先看[安装](#安装)，然后：

```sh
cd 你的仓库
harness init                      # 自动识别验证命令（make verify、npm test、cargo test……）
git add .harness && git commit -m "adopt harness"
```

## 我们要走到哪

- **愿景（Vision）：** 让每一个想法成长为持续进化的企业。
- **承诺（Promise）：** 给我一个想法。我帮你把它做出来，找到客户，卖出去，并持续改进。
- **机制（Mechanism）：** 投入 Token，沉淀能力，复利增长。

今天装上的（0.2）是这套体系里已经跑起来的第一块：一位有名有姓的工程师席位，和你现有的编程 Agent 配合工作。[哪些今天能跑，哪些还不能](#今天能跑起来什么与正在建什么)，我们分开写。

## 瓶颈不再是「写出来」

AI 写代码的速度已经超过了人读代码的速度。创造的边际成本正在趋近于零，但建立信任的成本一点没降。

这个领域大多数产品在回答的问题是：*AI 还能多写多少东西？*
harness 长期研究的是另一个问题：***人还能放心地把多少事交出去？***

你可以买更多 Token、更多算力，却买不到一天里的第 25 个小时。没有组织制度兜底，多开十个编程 Agent，结果往往是创始人变成这十个 Agent 的专职调度员——每件事亲自拆、停住了亲自催、每份 diff 亲自看，到了要发布的时候还得自己翻记录确认哪次测试跑在哪个提交上。

**用可扩展的 Token 和算力，节约不可扩展的人类注意力（Spend tokens to save human attention）。**

任何一项任务都在消耗四类资源：**Token**、**算力（Compute）**、**日历时间（Time）**和**人类注意力（Human Attention）**。前两样能靠花钱线性扩展，最后一样不能。在[经济学文档](docs/economics.zh-CN.md)里，我们按「谁买单」把账拆成四本：**会话税**（运行中的 Agent 买单）、**维护税**（未来每次会话买单）、**人类注意力成本**（桌前的负责人买单）、**协作成本**（等别人或外部系统买单）。多花一点便宜的 Token 把验证和交接做扎实，是很划算的交换；为了省 Token 放松检查、把错误留给客户去发现，是亏本买卖。

我们的北极星指标是 **Verified Value per Human Attention Hour**：每消耗一小时人类注意力，系统能产出多少经过验证的有效价值。

## 公司的运转闭环

承诺里的四个动词，直接对应整套架构的四个模块：

- **做出来（Build it）** → **Builder**：把产品判断变成可交付、可核验的软件。
- **找到客户（Find customers）** → **Educator & Marketer**：研究市场、验证定位，把东西送到真正有痛点的人面前。
- **卖出去（Sell it）** → **Seller**：完成价值交换，并把真实的转化信号带回下一轮研发决策。
- **持续改进（Improve it）** → **RSI（递归自我改进）**：把每次纠正、漏检和市场反馈沉淀为可复用的检查项、手册和组织规则，同时作用于 Builder 和 Seller。

```text
  创始人：目标、预算、决策边界
      │
      ▼
  组织层：岗位、分工、权限、交接（按公司现实约束组装）
      │
      ├──► Seller（同时在 Builder 的上游和下游）──── 客户问题与证据 ────┐
      │      Educator · Positioning · Customer Intelligence            │
      │      Storytelling · Distribution · Conversion                  ▼
      │                                                             Builder
      │                                                                │
      │                                           人类意图 → 验收契约（Acceptance Contract）
      │                                                                │
      │                                                   独立验证层（Independent Verification）
      │                                                                │
      │                                                     证据 → 验收通过 / 交由人决策
      │                                                                │
      │◄──────────────── 试用、付费、续约或流失 ◄──────────── 产品与交付承诺
      │
      └──► RSI ◄─── 交付教训、验证器漏检与误报、转化归因数据
             │
             └───► 经复验的检查项、手册与组织规则（人批准后生效）
```

### 验证（Verify）是独立的基础设施

不能让干活的人给自己签验收单。验证必须独立于 Builder 之外运转：

```text
Human Intent → Acceptance Contract → Builder → Independent Verification → Evidence → Accept / Human Decision
```

验证按成本分层，把人的注意力留在最后一道关口：

1. **确定性检查** —— 编译、单元测试、静态检查、契约门禁。
2. **行为验证** —— 端到端运行、真实二进制回放、环境实测。
3. **独立 Agent 交叉审查** —— 用另一套上下文专门找反例、回归和未覆盖的假设。
4. **统计与抽样** —— 面向无法穷举场景的持续抽查。
5. **人类判断** —— 不可撤销的操作、产品品味，以及验收契约本身需要修改的时刻。

**谁来验证 Verifier？** 验证器有两种坏法：**漏检**（检查过了，但人或客户发现了问题）和**误报**（没出问题，却无故打断了人）。每一次人工纠正和每一次无效打扰，都不应该止步于那一次对话，而是作为样本回流到 RSI，变成下一轮更准的自动检查（`harness lesson promote`、`harness evolve`、`harness rsi`）。

### Seller 同时在 Builder 的上游和下游

一家数字化公司归根结底只有两大基本职能：**Builder** 和 **Seller**；**RSI** 同时作用于两者，并把积累沉淀进组织与制度基础设施。

Seller 不是“研发写完代码再去发几条宣发帖”。它在 Builder 的**上游**决定「什么价值值得造」，在**下游**完成价值交换并回收真实信号——是一套覆盖 **Educator（市场教育）/ Positioning（定位）/ Customer Intelligence（客户洞察）/ Storytelling（叙事）/ Distribution（分发）/ Conversion（转化）** 的研究系统。

市场教育分三层深度：

1. **已有痛点** —— 编程 Agent 干到一半就停、嘴上说完成了其实没测过、换个会话就全忘了。
2. **重新定义需求** —— 同时开多个 Agent 以后，缺的不是更快的补全，而是岗位编制、权限边界和交接制度。
3. **创造新认知** —— 花掉一年、一百万美元的 Token 之后，公司到底沉淀下了什么组织资产？如果明天把所有模型和工具全换掉，团队还能带走什么？

用户没有转化，背后有六种完全不同的根因，对应截然不同的研发和市场动作：

- **没看见** → 分发渠道问题。
- **没读懂** → 定位与表达问题。
- **不相信** → 缺少可核查的证据和真实演示。
- **安装麻烦** → 上手路径和打包问题。
- **装了没获得价值** → 核心产品问题，交给 Builder 改。
- **需求本身不够强** → 目标客户或问题定义不对。

把这六件事混为一谈，团队就会拿写代码去解决表达问题，或者拿投流去硬推一个不好用的产品。我们把 harness 自己当作第一家试验企业：今天在 harness 身上建起来的 Seller 研究和转化闭环，明天就是交付给每一家创业公司的产品能力。对 harness 来说，Marketing 投入本身就是产品研发投资。

### 按现实约束搭组织，而不是套模板

同一个目标，在三人初创公司和拥有多个事业部的企业里，对应的组织形态完全不同。初创公司创始人可能每天亲自见客户，最缺稳定的工程交付；大公司研发和销售都在，难的是界定谁能承诺交付日期、谁有权改动其他团队依赖的公共服务。

组织层要做的，是从目标和现实约束出发，定清楚缺什么岗位、预算怎么分、拿到什么证据继续或叫停、每项决定归谁拍板。整套协作遵循 **Context, not Control（给足上下文，而非微操指令）**：Leader 负责给清目标、业务背景、高标准与不可逆边界；席位在边界内务实敢为、自主推进。换人或者换模型时，接手者拿到的不是一堆零散聊天记录，而是完整的承诺、历史决策依据、未完成的工作和清晰的权限边界（见 [docs/org.zh-CN.md](docs/org.zh-CN.md)、[docs/principles.zh-CN.md](docs/principles.zh-CN.md)）。

三条协作硬边界防止授权失控：

- **人随时能改方向。** 优先级一变，看清哪些承诺受影响、谁调整了计划、哪些事不受影响继续推进。
- **同事直接协作。** 缺另一个团队掌握的事实就直接问，不让创始人当十个会话之间的传话筒。
- **超出权限趁还有选择时坦诚升级。** 坏消息早暴露，找有权拍板的人时带齐事实、选项、代价和建议（`harness task block --recommend`），同时把不阻塞的工作继续做下去。

## 今天能跑起来什么与正在建什么

工程研发是这套设计第一个真正跑起来的落地现场。我们把「0.2 今天装上就能用」和「还在研发验证的方向」严格分开。

**0.2 今天装上就能跑的内核（工程席位）：**

- **完成标准（DoD）与证据链。** 每个任务自带通用检查项（写明验收、消息归类、交接文档最新、验证通过、已提交、已推送、无遗留进程与临时资源）加上项目项和任务项。每一项只能由命令退出码、带证据编号的声明或写明理由的豁免来判定（`harness verify`、`harness prove`、`harness dod check`）。代码未改动时复用已通过的结果；证据至少保留 100 天。→ [docs/concepts.zh-CN.md](docs/concepts.zh-CN.md)
- **基于可逆性的授权闸门。** 只问一个问题：*这一步能撤销吗？* 能撤销的静默放行；不能撤销的，以及会改动他人正在使用的东西的，归入八类场景（`money`、`external-message`、`data-loss`、`exposure`、`publish`、`access`、`shared-change`、`owner-decision`）并等待人类批准。Agent 进程树无法替人批准。同一项目、同一范围的操作连续批准三次，转为可随时撤回的长期授权；付款、数据丢失、暴露、发布和权限变更每次都问。→ [docs/authorization.zh-CN.md](docs/authorization.zh-CN.md)
- **时钟与可迁移交接。** 按截止时间自动切入时间模式（`blitz`、`sprint`、`standard`、`deep`），约束并行度、验证深度和等待授权的耐心。`harness checkpoint` 把状态、决定和下一步写进 `HANDOFF.md`，换会话、换模型、换工具、换机器都不用从头交代。
- **模型分层与前台。** 配置里把角色映射到模型层级；`harness delegate` 把有边界的工单交给快模型，返回结果记为待核实的证据，而不是既成证明。没有 stop hook 的工具用 `harness drive` 从外部兜住循环。人类消息全量入档归类，Agent 不能自行暂停或取消任务。
- **多仓库、子任务与 P5–P10 责任分层。** 单个任务可跨多仓库，可派生[子任务](docs/task-lineage.md)并把结论回写父任务，支持标注 P5–P10 责任层（`--layer`，见 [docs/org-layers.zh-CN.md](docs/org-layers.zh-CN.md)）和跨负责人目录门禁（owner map）。同一台机器上的多位工程师共享只读团队看板（`harness board --team`），支持跨席位提问（`harness ask send --channel engineer`）、按 ID 查阅同事证据、以及移交任务（`harness task transfer`）。任务记录只保存在 engineer home（不提交进仓库）；`harness task export` / `harness task import` 以带 SHA-256 校验的可移植 bundle 在机器或工程师之间迁移任务、handoff 及其引用的证据。
- **经济学评分与 RSI 接缝。** `harness economics score` 按单个任务或责任层（`--layer`）计算四项指标；重复犯的错可通过 `harness lesson promote` 升级为强制检查；`harness evolve` 与 `harness rsi` 用证据、ΔScore 和独立工作树回滚验证把关候选改进（见 [docs/rsi-adapter.zh-CN.md](docs/rsi-adapter.zh-CN.md)）。
- **按需加载的方法论。** 一页纸工程手册，通过 `harness playbook` 按需读取，不塞爆常驻上下文。→ [docs/methodology.zh-CN.md](docs/methodology.zh-CN.md)
**正在推进和验证（路线图，今天还不是已上线命令）：**

- [收到要求时优先落实项目规范（ORG-X0）](docs/design-brief.zh-CN.md#org-x0-收到要求时优先落实项目规范)（[#163](https://github.com/Danceiny/harness/issues/163)，P1，[最初路线图 #164](https://github.com/Danceiny/harness/pull/164)）。写个人记忆前先判断谁要遵守。首次收到团队要求就引用或更新仓库规范或测试，无需用户再次提醒。
- 根据企业现实约束自动生成可修订的组织编排方案（[#28](https://github.com/Danceiny/harness/issues/28)）。
- 独立验证高层：跨 Agent 交叉反例审查，以及把验证器漏检与误报自动回流进 RSI 的闭环。
- Seller 体系——客户洞察、六类转化归因与市场反馈直接驱动研发排期（[#38](https://github.com/Danceiny/harness/issues/38)）——以及同时覆盖 Builder 与 Seller 的 RSI（[#14](https://github.com/Danceiny/harness/issues/14)）。
- 当工程之外的知识工作岗位具备可核验的 Done 时，复用到同一个内核上。

## 安装

**Orca 用户** · [从 Harness 侧栏安装完整 CLI](orca/README.md)。切换 Agent 后继续使用同一工程师身份、任务记录和验证证据。

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

安装脚本会下载并校验适合本机的二进制（Apple Silicon / Intel Mac，x86_64 / arm64 Linux），链接 `~/.local/bin/harness`，创建工程师目录，自动接入检测到的 Agent 工具，并运行 `harness doctor`。它还会数出各个工具里留着多少过去的会话：用 `harness session import` 收进来，之后就能查找、接着做（→ [过去的会话](docs/sessions.zh-CN.md)）。

**第一次用，试试跨会话交接。** 在项目目录运行 `harness init`，重启 Agent 应用，新开一个会话。

1. 告诉它「找一个缺少测试的边界条件。用 Harness 建任务，先给我任务编号和验收标准，暂时别改代码。」
2. 用同一工程师身份在同一工作目录另开会话，不贴聊天记录，直接问「我上次留下了什么任务？怎样才算做完？」
3. 用 `harness brief` 核对编号和验收标准。没有任务时，先查第一次会话的工具记录里有没有建任务，再运行 `harness doctor`。

Claude Code 插件依赖本机 CLI。若只安装了插件，可给上方安装脚本加 `--no-integrate`，避免重复注册 Hook。

如需只接入指定工具：

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh -s -- \
  --name "Ada" --role "后端工程师" --agents claude,codex
```

上面的命令不需要 Rust。本机已装 Rust 1.85+ 时，也可以从源码构建：

```sh
git clone https://github.com/Danceiny/harness.git && ./harness/install.sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh -s -- --source
```

发布版在你使用时会自己升级：后台进行、校验下载、用几行话告诉你改了什么，不满意可用 `harness self rollback` 退回（→ [自动升级](docs/updates.zh-CN.md)）。0.2.7 及更早的版本还不会，需要再跑一次安装脚本。

### 卸载

先用 `harness uninstall --dry-run` 预览。**默认执行 `harness uninstall` 会删除当前机器目录下所有工程师的数据**，包括任务、授权、证据和记忆。确认前请检查目录。开发重装用 `harness uninstall --keep-data`。旧入口 `~/.local/share/harness/install.sh --uninstall` 仍保留数据，要求本人操作。

两种模式都会移除安装的命令、归属明确的服务和用户级集成，保留原地构建产物。默认保留已登记的项目，添加 `--projects` 才清理项目中的托管配置。请自行检查 Git 变更。普通脚本可以用 `--yes` 跳过确认，Agent 仍不能自行卸载。

彻底卸载会先检查资源租约。如有活跃资源、不安全的路径或未提交的工作，请按提示处理后重试。遇到错误时命令返回非零状态，修复问题后可重新执行。无关文件会保留。

Claude Code 也支持通过插件安装 hook 和 skill（先用 `--no-integrate` 装好二进制，避免重复接入）：

```text
/plugin install harness --marketplace Danceiny/harness
```

**状态目录结构。** 一位工程师对应 `~/.harness` 下的一个目录（可用 `HARNESS_HOME` 覆盖）：身份、策略、长期授权、记忆、教训、证据都在里面。同一台机器用 `harness engineer add` 新增工程师，或用独立的 `HARNESS_HOME` 隔离。仓库契约写在 `.harness/project.toml` 里——仓库可以让工程师更严格，但永远不能给自己放宽授权，任何放松契约的改动都要等你点头。

更多接入与命令说明：[工程师接入指南](docs/engineering-start.zh-CN.md) ·
[配置说明](docs/configuration.zh-CN.md) · [命令手册](docs/cli.zh-CN.md)。
`docs/` 下的每一页都提供英文与简体中文两个版本，带双语链接的完整索引见
[docs/README.zh-CN.md](docs/README.zh-CN.md) · [docs/README.md](docs/README.md)。

## 支持的工具

| 工具 | 级别 | 装了什么 |
|---|---|---|
| Claude Code | enforced | hook（简报、消息入档、授权闸门、停止闸门、压缩、会话记录）、skill、约定；也支持插件安装。能读到 `disableAllHooks: true` 时，`harness doctor` 报告该键 |
| Codex CLI | enforced | 通过 `hooks.json` 安装同一套 hook、skill、约定 |
| ZCode | documented | 七个 hook 事件中的五个（简报、提示、授权闸门、进展、停止；每回合最多拒绝停止三次）、skill、约定。此处没有重跑真实 ZCode 会话。卸载会还原 `hooks.enabled` |
| Qoder · MiniMax Code · 任何读 `AGENTS.md` 的工具 | contract | skill 和约定；由 `harness drive` 从外部维持循环 |
| Gemini CLI · OpenCode · GitHub Copilot · Grok Build · Antigravity CLI · CodeBuddy CLI | experimental | 见 `harness integrate --list`。Gemini、OpenCode、Copilot 与 Antigravity 在借用适配器位于 PATH 时走该路径。Grok Build 与 CodeBuddy 按公开契约写入 hook。这六个都没有在此记录现场闸门，因此都不是 enforced |
| CC Switch 其余工具（Kimi Code、Hermes 等） | contract | 见 `harness integrate --list` 与[能力矩阵](docs/ecosystem-capability-matrix.zh-CN.md)；没有现场闸门实测的不升到 enforced |
| dsh | contract | `AGENTS.md` 与共享 skills 根；上游已有 hook 桥但本仓尚未接线；由 `harness drive` 维持循环 |
| LoopX | bridge | 任务映射为 todo，完成校验绑定该任务的完成标准 |
| OpenViking | bridge | 简报（每次会话开始一次、本地记忆之后、≤500 毫秒）和搜索中的语义召回；往返式真实检查；事实与已关闭任务写回会话。已有替身验证；尚未跑真实服务器 |
| Orca · CC Switch | coexist | 自动接入保留原有 hook 和文件。可单独安装 [Orca 侧栏插件](orca/README.md)。 |
| Key | channel | 授权请求和卡住的任务直达聊天窗口 |

集成级别如实标明：**enforced** 表示端到端实测通过，**documented** 表示按工具公开的 hook 规范实现，**contract** 表示只有文本约定、没有机械强制。详细验证记录见 [docs/integrations.zh-CN.md](docs/integrations.zh-CN.md)，或运行 `harness integrate --list`。

## 设计约束

- **文件，不是服务。** 一切可读、可 diff、可用 `git` 或 `rsync` 搬走。
- **默认放行，关键处强制。** 没跑过 `harness init` 的仓库感觉不到 harness；强制只发生在两个要紧时刻——不可撤销的调用之前，和尝试停下来的时候。
- **人的权限 Agent 够不着。** 批准、长期授权、策略编辑、放宽仓库契约，从设计上拒绝在 Agent 进程树内执行。
- **验证要适度。** 迭代时跑窄检查，完整门禁跑一次，代码未变直接复用结果。
- **常驻文本有硬预算，始终保持创业期的精简。** 每个会话默认加载的内容受字数预算和测试守卫；方法论放在按需加载的手册里，并用 `harness retro --hygiene` 定期排查形式主义门禁与维护税膨胀，防止 harness 自身异化为大公司病。
- **边界摆在明面上，用独立反例拉高 Bar。** 集成级别、豁免、跳过项都明确打印，不藏着；结论段拦截含糊打太极，高阶任务（`P7`–`P10` / `2-2`–`4-1`）可强制要求独立反例审查（`harness interrogate`）。

实现与取舍理由：[docs/architecture.zh-CN.md](docs/architecture.zh-CN.md) ·
[docs/principles.zh-CN.md](docs/principles.zh-CN.md) · [docs/design-brief.zh-CN.md](docs/design-brief.zh-CN.md) ·
[examples/](examples/README.md)。

## 状态与许可

**0.2** —— 工程内核已有 900+ 项测试：单元测试、通过真实二进制回放的录制会话语料、以及将文档里的每条命令、参数和链接与二进制实际命令行对齐的文档测试。每次推送，CI 会在 Linux 上跑完整测试和真实安装脚本（发行版下载、源码构建、卸载）；测试在 macOS 和 Linux 上均通过。不支持 Windows。

威胁模型见 [SECURITY.zh-CN.md](SECURITY.zh-CN.md)（[English](SECURITY.md)）：`harness` 约束的是过于积极的 Agent，不是防恶意 Agent 的沙箱。欢迎贡献（[CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md) · [English](CONTRIBUTING.md)），门禁是 `make verify`。

重要实测用 `harness report --pr` 生成 [Before / After](docs/fundamentals.zh-CN.md#性能结论) 区块——一行一个指标的表格——填入拉取请求正文，并在交接和发布说明中链接该拉取请求。
[更新记录](CHANGELOG.zh-CN.md)（[English](CHANGELOG.md)） · 许可证：[MIT](LICENSE)。
