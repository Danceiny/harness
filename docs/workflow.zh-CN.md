# 由开发目标生成验证工作流

[English](workflow.md)

领域 Playbook 告诉 Agent 如何判断业务结果。企业基础设施插件回答这家企业现在能做什么、有哪些可用资源。同一份经验可以跨企业使用，一次任务也可以同时使用多个领域的经验。

## 开发入口

1. 在已接入基础设施的可信项目里建任务，写清目标和验收条件。建任务和简报都会提示 Agent 读取 `harness workflow prompt`。它返回任务、变更路径、领域经验、当前资源和能力、上轮观测及最近的经验摘要。
2. 当前 Agent 自行选择领域和能力，把针对目标生成的 JSON 交给 `harness workflow run` 的标准输入。临时计划请保留在工作树之外，改变工作树会使上下文失效。已有独立规划器时，也可以用 `harness workflow run --planner /absolute/path/to/planner` 显式调用受信任的本地程序，标准输入输出均为 JSON。
3. 用 `harness workflow status` 查看步骤、事实、阻塞原因和证据编号。每一步产出后立即核对对应断言。断言不成立就停止，不能自动降低目标。若需先探测，设 `explore=true`，省略 checks，只能使用只读能力。新观测进入下一轮提示，外接规划器一次最多执行四轮。缺少条件时可直接返回 context、playbooks 和说明原因与补救措施的 blocked 字段。
4. 中断后使用 `harness workflow resume`。只有上下文一致且未包含真实动作的计划才可重新取证。发现未清理的资源时先用 `harness testbed ledger` 核对。对未确认写入沿用提供器的按原引用恢复机制，禁止重放。

在项目契约的 `[dod]` 下设置 `workflow = true` 后，没有本次工作流证据也会阻塞交付。已启动的工作流会在 DoD 复查。计划通过只代表其断言有相应证据，仍需核对用户目标、证据层级及项目原有门禁。

## 插件约定

领域插件是 TOML 数据，参见[嵌入式示例](../rust/data/workflow/playbooks/embedded.toml)。内置在线旅行、即时通讯、信息流、企业应用和嵌入式五个领域。可在工程师目录的 playbooks 下安装补充经验，也可放在项目的 .harness/playbooks 下。名称与文件名一致，重名拒绝加载，不允许添加执行命令。

企业清单放在 .harness/infra 下。可以直接声明能力目录命令和运行配置，也可用 schema、installed 和 sha256 固定工程师目录 infra 下某个安装清单的版本。命令在当前工作树执行，需像其他项目代码一样审查。目录查询必须只读，时间和输出有上限，进程没有额外沙箱。凭据留在适配器内部，不传入提示、参数、观测或日志。

参见[企业清单、能力目录和计划样例](workflow.md)以及[隔离运行测试](../rust/tests/workflow.rs)。

- Agent 引用 `企业名:能力名`，只能提供声明过的字符串输入。步骤通过 needs 指定依赖。同一企业内每项必需事实都必须有唯一直接来源。
- 固定运行命令通过 HARNESS_CAPABILITY、HARNESS_INPUTS 和 HARNESS_UPSTREAM 取得能力名、输入和上游观测，同时取得[环境观测](testbed-protocol.zh-CN.md)。最后一行写 HARNESS_RESULT= 加 JSON 字符串映射，键集合要与 outputs 一致。失败时可用 HARNESS_BLOCKED= 给出不含秘密的补救提示。
- 检查通过 fact 引用 `步骤名:事实名`。equals 给出预期字符串，reason 解释业务含义，covers 列出验收条件编号，合计应覆盖本次任务所有编号。
- 真正写入由支持恢复的提供器负责。动作不接受规划器直接指定的目标。清单中的 operation 和 recovery 分别用内联表 `{ from = "已观测的字段名" }` 绑定同一企业的上游事实，授权和撤销沿用环境协议。
- 每次执行保留独立的任务记录。跨任务摘要只记能力名、领域和结果，不保存输入和业务观测。历史记录不能充当本轮证据。

## 示例

实验室可在项目清单中绑定设备提供器。

```toml
schema = 1
name = "lab"
version = "1.0.0"
description = "Lab equipment inventory"
provider = "devices"
catalog = "tools/devices catalog"

[profiles.read]
run = "tools/devices observe"
env = { "route.region" = "east" }
```

目录返回当前可用的工作站和读数能力。

```json
{"resources":{"stations":["bay4"]},"capabilities":[
  {"id":"measure","profile":"read","description":"Read the queued count",
   "inputs":{"station":"Current station id"},"outputs":["count"],"requires":[]}
]}
```

如果目标是核对设备队列是否排空，Agent 可以依据本次目录生成下面的计划。实际使用时从提示复制 context 和验收编号。

```json
{"context":"<token>","playbooks":["embedded"],
 "steps":[{"id":"read","capability":"lab:measure","inputs":{"station":"bay4"}}],
 "checks":[{"fact":"read:count","covers":["D1"],"equals":"0","reason":"No messages remain queued"}]}
```
