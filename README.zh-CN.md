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

在同一台机器上，Claude Code 和 Codex 共享[记忆与教训](docs/concepts.zh-CN.md#记忆与教训)。[配对自己的设备](docs/concepts.zh-CN.md#你自己的几台机器)后，可由 Agent [在局域网内同步](docs/engineering-start.zh-CN.md#跨团队协作)。与同事协作时，通过[团队网络](docs/team-network.zh-CN.md)收发消息，也可以[跨项目协查](docs/project-relations.zh-CN.md)，请下游团队核对指定版本和环境。

<a name="安装"></a>

## 第一幕

在 [Mac 桌面版](docs/desktop.zh-CN.md#在-mac-上安装)点「看一个示例」，或打开 [Orca 侧栏](orca/README.zh-CN.md)。接入自己的项目时，把[接入指南](docs/engineering-start.zh-CN.md)交给 Agent，让它先说明会改哪些配置，等你确认。

试试[跨会话交接](docs/concepts.zh-CN.md#交接)。用同一位工程师在同一工作目录开个新会话，不贴聊天记录，直接问「上次的任务还差哪一项验收？依据在哪？」

## 我们要走到哪

- **愿景（Vision）：** 让每一个想法成长为持续进化的企业。
- **承诺（Promise）：** 给我一个想法。我帮你把它做出来，找到客户，卖出去，并持续改进。
- **机制（Mechanism）：** 投入 Token，沉淀能力，复利增长。

<a name="今天能跑起来什么与正在建什么"></a>

今天装上的（0.2）是这套体系里已经跑起来的第一块：一位有名有姓的工程师席位，和你现有的编程 Agent 配合工作。[哪些今天能跑，哪些还不能](docs/company-loop.zh-CN.md#今天能跑起来什么与正在建什么)，我们分开写。

## 瓶颈不再是「写出来」

AI 写代码的速度已经超过了人读代码的速度。创造的边际成本正在趋近于零，但建立信任的成本一点没降。

这个领域大多数产品在回答的问题是：*AI 还能多写多少东西？*
harness 长期研究的是另一个问题：***人还能放心地把多少事交出去？***

你可以买更多 Token、更多算力，却买不到一天里的第 25 个小时。没有组织制度兜底，多开十个编程 Agent，结果往往是创始人变成这十个 Agent 的专职调度员——每件事亲自拆、停住了亲自催、每份 diff 亲自看，到了要发布的时候还得自己翻记录确认哪次测试跑在哪个提交上。

**用可扩展的 Token 和算力，节约不可扩展的人类注意力（Spend tokens to save human attention）。**

任何一项任务都在消耗四类资源：**Token**、**算力（Compute）**、**日历时间（Time）**和**人类注意力（Human Attention）**。前两样能靠花钱线性扩展，最后一样不能。在[经济学文档](docs/economics.zh-CN.md)里，我们按「谁买单」把账拆成四本：**会话税**（运行中的 Agent 买单）、**维护税**（未来每次会话买单）、**人类注意力成本**（桌前的负责人买单）、**协作成本**（等别人或外部系统买单）。多花一点便宜的 Token 把验证和交接做扎实，是很划算的交换；为了省 Token 放松检查、把错误留给客户去发现，是亏本买卖。

我们的北极星指标是 **Verified Value per Human Attention Hour**：每消耗一小时人类注意力，系统能产出多少经过验证的有效价值。

[从工程团队到公司](docs/company-loop.zh-CN.md) · [如何分工](docs/context.zh-CN.md) · [路线图](docs/design-brief.zh-CN.md#路线图)

## 支持的工具

Claude Code 和 Codex 可强制执行检查。harness 只能拦住它认得出的操作。[各工具实测范围](docs/engineering-start.zh-CN.md#支持的工具) · [付款案例回放](docs/engineering-start.zh-CN.md#付款案例回放) · [Android 预览](docs/android.zh-CN.md) · [安全边界](SECURITY.zh-CN.md)

[全部文档](docs/README.zh-CN.md) · [参与贡献](CONTRIBUTING.zh-CN.md) · [更新记录](CHANGELOG.zh-CN.md) · [MIT](LICENSE)
