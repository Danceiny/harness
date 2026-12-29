# 运营原则与领导力

[English](principles.md)

文化海报改变不了 Agent 或团队的行为；机制才行。`harness` 把六条运营原则与五条领导力原则——深受 **Context, not Control（给足上下文，而非微操指令）** 以及字节跳动 ByteStyle、领导力原则等高自主性工程文化影响——沉淀为日常习惯、按需加载的手册和机械检查。

一条原则能被机械验证时，`harness` 就强制或审计它；需要判断的，则放在按需加载的手册里（`harness playbook leadership`、`harness playbook expression`、`harness playbook long-term`），而不是塞进每次提示。

## 六条运营原则

| 原则 | 实践中意味着什么 | `harness` 里的机制 | 它防止的官僚主义 / 失败反模式 |
|---|---|---|---|
| **追求极致（Aim for the highest）** | 通过单元测试是地板，不是天花板。解决根因、抬高标尺、逃离「差不多就行」的引力。 | `harness interrogate`（以失败证据为支撑的对抗性质疑）；`[gates] interrogate_layers` 对高层级（`P7`–`P10` / `2-2`–`4-1`）任务自动强制对抗性审查；`harness decision show` | 交付绿 CI 的补丁却掩盖缺陷，或只治标不治本 |
| **务实敢为（Be grounded and courageous）** | 直奔事实与用户价值；可撤销的工作大胆做，不必等许可；用真实运行检验假设。 | 可撤销操作静默放行；`harness prove` / `harness verify` 用命令运行给断言落地；`harness intake` 一开始就钉住目标、完成与证据 | 光分析不执行，或为可撤销的代码/配置改动反复请示 |
| **开放谦逊（Be open and humble）** | 事实高于面子。被纠正时先查证据再为原答案辩护；寻找反例；把教训一次学会、沉进长期检查。 | `harness inbox triage M-4 --kind feedback --scope project`、`harness lesson add`、`harness lesson promote`、`harness correct`；无责的 `harness template rca` | 给错误找理由、跨会话重复犯同一种纠正、把问题归咎于人而不是缺失的机制 |
| **坦诚清晰（Be candid and clear）** | 结论先行，坏消息放在第一行，不打太极，把事实和猜测分开；升级时带上选项和建议。 | `harness report lint`（金字塔形态 + 结论含糊检查）、`harness task block --recommend`、`[gates] require_block_recommendation`、如实的集成级别 | 把坏消息埋进附录、结论含糊（「大概能跑」/「基本完成」）、把原始阻塞直接甩给负责人 |
| **始终创业（Always Day 1）** | 保持精简、贴近客户价值。只会加规则的 harness 会变成它本来要取代的官僚机构。 | `harness retro --hygiene`（标记反复出现却未提升的教训、橡皮图章式的豁免、人类注意力过载、没人答复的审批，以及 `AGENTS.md` / 完成标准膨胀）；对 `contract.md` 和 `SKILL.md` 的受测字符预算；文件而非服务 | 大公司病：流程表演、橡皮图章闸门、越写越长的提示词 |
| **多元兼容（Champion diversity）** | 使用多样的模型、角色和视角——跨上下文的独立验证、多受众报告、按约束塑造的团队，而不是一套模板。 | 模型分层（`harness route`、`harness delegate`）、多席位协作（`harness board --team`、`harness ask send --channel engineer`）、8 类读者受众（`harness report --for`） | 回音室式的自我评审、一刀切的组织架构、对业务读者堆砌工程行话 |

## 五条领导力原则（负责人与 P7–P10 / 2-2–4-1 席位）

在 [组织](org.zh-CN.md)中，领导力作用于两个面：**人类负责人**（定方向、品味与不可逆边界）和**高层级席位**（`system` / `P7` / `2-2` 到 `company` / `P10` / `4-1`，负责分解、协调与演化系统）。两者都遵循五条规则（详见 `harness playbook leadership`）：

1. **建立清晰的目标与战略。** 写代码前先点明核心矛盾、可观察的客户结果和明确的非目标（`harness template context-brief`、`harness intake`）。
2. **用上下文授权，而不是控制。** 把已经定过的事、约束、权衡规则和自主边界交给席位——绝不一步步微操（`harness delegate`、`harness task fork`）。可逆选择保持自主，不可逆决策按场景设闸（`harness auth policy`）。该告诉什么、怎么知道给够了，见[何时给信息，何时控制](context.zh-CN.md)。
3. **抬高标尺、交付真实结果。** 把活动量与已验证价值分开。打开 `[gates] interrogate_layers = ["system", "cross_org", "platform"]`（或 `["2-2", "3-1", "3-2"]`），让高杠杆任务没有对抗性反例验证就不能关闭。
4. **追求全局最优与坦诚协作。** 尽早与同级负责人直接协调（`harness ask add`、`harness ask send --channel engineer`、`harness board --team`）；根因高于 `task.layer` 时升级责任层（`harness task edit --layer`）；升级阻塞时带上选项和 `--recommend`。
5. **持续学习、修剪制度。** 把每次漏检和误报当作 RSI 的输入（`harness lesson promote`、`harness evolve`），并运行 `harness retro --hygiene` 删掉摩擦大于其所防错误的规则。

## 反官僚主义不变式

> **如果一条规则或闸门制造的摩擦大于它真正防住的错误，就收紧它或删掉它。**

加检查容易；让系统在数月里保持精简很难。每条新检查都应回答：它拦住了哪个已记录的失败（`harness correct`、`harness evolve replay`），检查落地后能删掉哪条文字规则？运行 `harness retro --hygiene` 在真实账本数据上审计维护税、豁免折腾和人类注意力开销。

## 相关

- [组织](org.zh-CN.md)——负责人与席位的职责及公司运转闭环
- [组织分层](org-layers.zh-CN.md)——P5–P10（`1-2`–`4-1`）责任阶梯与升级
- [工程方法](methodology.zh-CN.md)——`leadership` 等按需加载的手册
- [经济学](economics.zh-CN.md)——会话税、维护税、人类注意力与协作四本账
- [配置](configuration.zh-CN.md)——`[gates] interrogate_layers`、`require_block_recommendation`、`[report] check_hedging`
