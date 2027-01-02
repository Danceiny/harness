# 从岗位目标生成和核验工作流

[English](workflow.md)

领域 Playbook 告诉 Agent 如何判断业务结果。企业基础设施插件回答这家企业现在能做什么、有哪些可用资源。同一份经验可以跨企业使用，一次任务也可以同时使用多个领域的经验。

## 从目标和材料开始

员工可以直接说“把这些告警按时间排好，标出无法判断的部分”。只使用获准处理的材料。即使当前目录没有 Git 仓库，Agent 也能这样开始。

```sh
harness field start "把这些告警按时间排好" --material alerts.txt --material handover.txt
harness field show WORK
harness field submit WORK --result answer.json
```

WORK 取自返回的任务编号。支持 UTF-8 文本或 JSON，最多 16 份普通文件，每份不超过 64 KiB，合计不超过 256 KiB。提示中包含材料原文和已启用的方法，仅可交给获准的宿主处理。答复文件保存在私有目录。宿主按本次目标生成步骤，给出结论、引用和缺失条件。假设首份材料只写了“时钟偏移未知。”，可提交以下答复。

```json
{"claims":[{"text":"时钟偏移未知。","evidence":[{"source":"S1","quote":"时钟偏移未知。"}]}],"missing":["请记录仪负责人提供偏移量。"],"workflow":[{"id":"read","goal":"检查时钟","needs":[],"reason":"核对原始记录","claims":[0]},{"id":"order","goal":"比较告警时间","needs":["read"],"reason":"时间基准须可比","missing":[0]}]}
```

步骤可用 method 指定适用的已启用方法。每条结论或缺口按从零开始的序号归入一个步骤。依赖项阻塞时，下游不能声称成功。CLI 重新打开原始文件，核对摘要和引用，推论单独标为待复核。原文可核验仍不足以判定合规。记录保留本机路径和引文，需保留源文件。材料核验只读。若目标包含改动外部系统，应保留未执行项，另由可信项目桥接器核验。

## 内部审核与项目绑定

本地信任边界是一个受管安装下的操作系统账号。成员来自宿主选择的本机工程师档案。共用同一文件系统的不同账号档案不能作为彼此不信任的租户身份认证，应隔离安装。成员管理、转入、提交经验、审核、绑定和分发需本人通过获准渠道操作。Agent 可以准备和预览草稿。创建组织的人是本地负责人。

```sh
harness methods init studio
harness methods member sam --org studio --role desk --transfer
harness field start "核对记录" --org studio --material alerts.txt
harness field transfer WORK --org studio --goal "核对记录" --material S1
harness methods list
harness methods show DRAFT
harness methods submit DRAFT --org studio
harness methods show ITEM --org studio
harness methods approve ITEM --org studio --role desk --digest REVIEW
harness methods bind studio
```

成员以本人身份执行对应步骤。转入只按选中的材料新建任务。查看和提交时使用新任务编号并带上 --org。给同一成员重新配置岗位时省略 --transfer 可取消转入权，--remove 可撤销成员资格。答复里提炼的通用经验会存为私人建议。也可用 `harness methods suggest lesson.json` 单独准备草稿，按提示中的格式写两个不同的合成正反例。提交前核对内容和接收团队。自动检查只能发现部分原文和敏感值，无法识别所有改写后的内部制度。可用 `harness methods discard DRAFT --digest HASH` 删除私人建议。

ITEM 和 REVIEW 取自提交后的版本。负责人可以退回，或按摘要停用已启用的方法。内容改变要重新审核。在可信项目中执行绑定，只对当前成员和工作树生效。用 `harness methods bind -` 解除绑定。已固定的 Git 组织包保留安装与版本核验，只能与同组织方法合用。同名歧义会阻塞规划。岗位、方法和以往的结果都不能授予执行权限。

## 公开与定向分发

新建独立的空分发目录。另写一份同名同版本的对外 JSON，移除内部制度、客户资料、阈值、标识和真实案例。公共目录可以是本地目录或独立镜像，无需托管服务。仅镜像这个目录。通过可信来源核对发布方签名公钥。定向分享改用 --scope direct 并以 --to 指定接收组织的 recipient 公钥，内容加密给该接收方。

```sh
harness methods publish ITEM --org studio --scope public --book outward.json --dir mirror
harness methods publish ITEM --org studio --scope public --book outward.json --dir mirror --digest PREVIEW
harness methods sync mirror --issuer PUBLICKEY
harness methods find "告警排序"
harness methods show EDITION
harness methods adopt EDITION --digest CANDIDATE --positive "偏移量已知时顺序正确" --negative "偏移量缺失时不判定"
harness methods withdraw RELEASE --org studio --dir mirror --digest PREVIEW
```

以预览返回的摘要和发布编号为准。变更目录、受众或内容需重新确认。同步仅核验发布方并保存候选。按目标在本地查找，检查内容并用新材料试跑正反例后再采纳。两项结果是人工观察记录。组织接收时在接收命令加 --org，采纳时另加 --role。拒绝候选不影响启用中的版本。若需切换同名方法，先明确停用旧版。

撤回时签名通知替代原版本，接收方再次同步后生效。即使相邻记录损坏导致同步报错，已核验的撤回仍会生效。离线副本在刷新前仍可能继续工作。发布中断会在历史中留下待写入标记，可重试同一条确认命令。目录无法证明所有接收方已停用，应及时刷新镜像，另行核对状态未知的副本。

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

## 用模拟环境复验同一目标

在 Unix 仓库根目录运行以下命令。依赖需已缓存。真实 CLI 从隔离目录读取模拟业务记录。

```sh
cargo test --manifest-path rust/Cargo.toml --locked --offline --test workflow_industries
```

| 岗位目标 | 需要核对的证据 | 反例 |
| --- | --- | --- |
| [核对超时订单是否免费取消](../rust/tests/support/org_reservation.rs) | 原租户、账号和引用，唯一匹配的订单，双方状态，已结算的费用与币种 | 缺回执不能认定免费。无法可靠查单时在读取原始意图后停止。 |
| [找出活动通知遗漏的人](../rust/tests/support/org_activity.rs) | 目标人群，去重前后曝光，发送决策及对应设备回执 | 迟到回执只改变对应成员的结果。仅有发送受理记录时，送达状态仍未知。 |
| [确认设备升级有效](../rust/tests/support/org_device.rs) | 工单、设备身份、实际运行版本、升级后的自检和在线状态 | 升级前通过的自检不能证明本次升级有效。 |

扩展到新岗位时，可在测试目录提供新的观测能力，两次运行间只改一条源记录，比较结果。[测试宿主](../rust/tests/workflow_industries.rs)代替 Agent，带上本次提示中的上下文提交计划，再从独立进程读回结果。这组用例验证计划执行和证据核对，不执行预订、发消息或刷机。现场验收仍需组织自己的授权桥接器。
