# harness

[English](README.md)

**编程 Agent 说做完了。真的吗？**

检查没通过，harness 就不让 Agent 停下；不能撤销的操作先拦住，等你决定；证据都留着。在 Claude Code 和 Codex 里强制执行，[其他 Agent](#支持的工具)支持程度较低。

![Agent 说付款功能正常。harness 不让它停：连点两次扣了两笔。Agent 改好后检查通过。接着它想删掉一张生产库的表，harness 拦下命令，人在手机上拒绝，任务随后关闭。](docs/assets/demo.zh-CN.png)

*Agent 的言行是脚本。harness 的回答是真实输出，为了放得下做了删减（[制作过程](scripts/demo/record.py)）。手机 app 是预览版。*

<a name="安装"></a>

[试一次委派](#第一幕) · [Mac 桌面版](docs/desktop.zh-CN.md#在-mac-上安装) · [Orca 侧栏](orca/README.zh-CN.md) · [给 Agent 的接入指南](docs/engineering-start.zh-CN.md)

## 核心理念

**买得到算力，买不到第 25 个小时。**

你投入一小时的注意力，能换来多少[经得起验证的成果](docs/economics.zh-CN.md)？

一位永久工程师怎样践行字节范？听它怎么汇报，看它怎么反问。再看同一个问题，下一次还用不用你问。

<table>
  <tr>
    <td width="33%" valign="top">
      <a href="docs/principles.zh-CN.md"><img src="docs/assets/core-bytestyle.svg" width="100%" alt="两位工程师比较方案 A 和 B，把暴露差异的反例加入回归检查。"><br>
      <b>01 · 可执行的字节范</b></a><br>
      不同角色各提方案，拿一手数据说话。反例写进测试，反复豁免的规则也要复盘。
    </td>
    <td width="33%" valign="top">
      <a href="docs/requirements/X1-conclusion-first.zh-CN.md"><img src="docs/assets/core-pyramid.svg" width="100%" alt="同一次重复扣款，负责人看到暂缓发布的建议，工程师看到触发问题的操作。"><br>
      <b>02 · 金字塔表达</b></a><br>
      同一笔重复扣款，负责人先看该不该发版，工程师先看怎么复现。
    </td>
    <td width="33%" valign="top">
      <a href="docs/integrations.zh-CN.md"><img src="docs/assets/core-mean-review.svg" width="100%" alt="重试成功后，评审者追问是否只扣了一笔。核账发现两笔，修复后重放只扣一笔。"><br>
      <b>03 · 大 mean 人</b></a><br>
      「重试成功了。」「钱扣了几笔？」敢反问，也动手查。错了就修，修了再验。
    </td>
  </tr>
  <tr>
    <td width="33%" valign="top">
      <a href="docs/record.zh-CN.md"><img src="docs/assets/core-engineer.svg" width="100%" alt="Ada 换了工具，P5 任务和 P6 模块经历仍在。P7 系统层面的经验还有待积累。"><br>
      <b>04 · 永久工程师</b></a><br>
      从 P5 交付任务，到 P6 负责模块。换了模型，履历还在，离 P7 缺的经历也看得见。
    </td>
    <td width="33%" valign="top">
      <a href="docs/question-distillation/pilot.zh-CN.md"><img src="docs/assets/core-distillation.svg" width="100%" alt="本地回放后续决策，反复出现的追问被提炼成下次开工的提示。"><br>
      <b>05 · 判断力蒸馏</b></a><br>
      用后来的决策检验过去的追问。反复出现的问题，才值得在下次开工前提醒。
    </td>
    <td width="33%" valign="top">
      <a href="docs/authorization.zh-CN.md"><img src="docs/assets/core-trust.svg" width="100%" alt="发给 Ada 的消息连续三次获批后可自动放行。换成 Bob 或要发布时仍需请示。"><br>
      <b>06 · 渐进式信任</b></a><br>
      给同一人发例行消息，连续获批后可以免问。换人再问，发布每次都问。
    </td>
  </tr>
</table>

跨团队排查时，工程师能通过[团队网络](docs/team-network.zh-CN.md)直接[请下游核对版本和环境](docs/project-relations.zh-CN.md)。你不用在两个会话之间传话。

## 第一幕

假如你把演示里的支付问题交给 Agent，对话可能是这样的。

> **你**　三小时内给支付加上重试。同一笔订单只能扣一次。发布等我确认。
>
> **Agent**　先别发。连点两次只扣了一笔。要是扣款成功，响应却丢了呢？我再测一次。
>
> **Agent**　模拟响应丢失后，同一笔订单，两次请求，一笔扣款。这是对应的提交、重试记录和扣款明细。

换个会话，仍用同一位工程师和工作目录，直接问「哪种情况还没验过？」[跨会话交接](docs/concepts.zh-CN.md#交接) · [付款案例回放](docs/engineering-start.zh-CN.md#付款案例回放)

## 支持的工具

第一次用？在 Mac 上打开[桌面版](docs/desktop.zh-CN.md)，点「看一个示例」。也可以把[接入指南](docs/engineering-start.zh-CN.md)交给 Agent，让它先说明会改哪些配置，等你确认。

Claude Code 和 Codex 可强制执行检查。[其他工具](docs/engineering-start.zh-CN.md#支持的工具)的支持程度各有不同。harness 只能拦住它认得出的操作。[哪些决定要问你](docs/authorization.zh-CN.md) · [安全边界](SECURITY.zh-CN.md) · [Android 预览](docs/android.zh-CN.md)

<a name="我们要走到哪"></a>

## 人还能放心地把多少事交出去？

<a name="今天能跑起来什么与正在建什么"></a>

今天，harness 帮你把工程任务交给 Agent。我们希望这支团队以后还能找到客户、卖出产品，再根据反馈改进。

[现有能力](docs/company-loop.zh-CN.md#今天能跑起来什么与正在建什么) · [从工程团队到公司](docs/company-loop.zh-CN.md) · [路线图](docs/design-brief.zh-CN.md#路线图)

[如何分工](docs/context.zh-CN.md) · [全部文档](docs/README.zh-CN.md) · [参与贡献](CONTRIBUTING.zh-CN.md) · [更新记录](CHANGELOG.zh-CN.md) · [MIT](LICENSE)
