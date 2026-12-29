# 提问蒸馏的单机试点

[English](pilot.md) · [方案概览](README.zh-CN.md) · [验收场景](rollout.zh-CN.md)

这个试点回答一个具体问题。只有重试请求 B 的回执时，能否发现首次请求 A 仍未核实？判定方法适用于能给出预期集合与已核实集合的任务。原始提问保留原文，尚未核实的判断只能进入任务记忆。可以发布的技能只有建议查证、按当前证据继续或追问，不能执行命令、阻止交付或改变权限。

**默认关闭。** 运行测试不需要接入真实会话。当前实现面向同一可信操作系统账户下的隔离进程。角色由受控文件分配。能直接读写这些文件的系统用户也能读写原件。多租户部署需要把原件和授权放到独立服务账户后面，另行验证身份、传输、静态存储保护和留存清理。

## 从一个可重复的案例开始

在仓库根目录下执行以下命令。测试会建立临时项目、合成原件、独立的本地队列和组织库，并调用真实二进制。

```sh
cd rust
export HARNESS_HOME="$(mktemp -d)"
cargo test --locked -p harness --lib distillation::
cargo test --locked -p harness --test distillation
```

[端到端测试](../../rust/tests/distillation.rs)包含长输入、断网、回执丢失、两次相同提问、重投与冲突、受限读取、恢复旧快照，以及从首次查证到发布、撤回、独立复验的路径。[原件与快照](../../rust/src/distillation/archive.rs)、[记忆与技能](../../rust/src/distillation/learning/tests.rs)和[独立评测](../../rust/src/distillation/evaluation.rs)的测试覆盖更细的反例。合成数据只能检验机制。真实宿主送达率、人工标注质量、延迟预算与是否超越团队都需要单独取证。

## 授权与存储

试点管理员在项目以外准备两个私有目录，权限为 0700，文件为 0600。不要把它们放进仓库、同步盘、模型上下文或测试报告。配置与事件均为 UTF-8 JSON。时间为 UTC Unix 秒。客户端与组织授权都检查实际时钟。

| 文件 | 内容 |
| --- | --- |
| 工程师主目录下的 `distillation/client.json` | `org`、`project`、`checkout`、`host`、`principal`、`device`、`revision`、`expires_at`、`vault`。项目编号和检出目录须匹配。检出目录和组织库使用规范绝对路径。 |
| 同一客户端文件 | `capture` 逐项允许 `prompt`、`answer`、`question`、`selection`、`free_text`。空列表关闭宿主采集。`auto_tick` 默认关闭，开启后每次暂存会唤醒后台投递进程。 |
| 组织库中的 `access.json` | 同一 `org`、`project`、`revision` 和组织的 `expires_at`。`grants` 以获准客户端文件完整字节的 SHA-256 小写十六进制摘要为键，值包含 `roles`，可选 `roots` 限定原文来源。缺省覆盖本项目，空数组拒绝所有来源。 |
| 同一组织文件 | `calibration` 冻结 `min_groups`、`min_gain`、`repeats`。没有校准值时禁止采用。配置变更和撤回答复需与组织库写入串行处理。 |
| 组织库中的 `withdrawn.json` | 建库时由管理员创建一次，初始为 `[]`。该拒绝清单独立保存，不能随 `state.json` 回退。缺失或损坏时拒绝读写。 |

每个组织、项目和策略版本使用独立库。摘要用于绑定管理员审核的配置，文件系统权限负责保护配置。客户端重新授权后，旧队列不会以新身份上传。停用或过期后需由管理员依留存要求处理未送达副本。工作进程在写锁内核对来源与版本，在返回结果前复查授权。试点整份改写组织状态文件，适合小规模验证。

## 运行时与角色

宿主入口在收件箱截断和去重之前读取获准正文。含系统提醒的输入保留分开的原文片段。选项和有明确作者依据的自由输入分别处理。只有合并答案且无法判断作者时记录缺口。没有稳定消息号的投递分配本地编号，不能用于精确频次统计。

`harness distill --tick` 重试本机队列。后台只处理当前授权版本，断网时保留待发副本。获准原件、回执和派生状态一起写入。重新读回键和内容摘要后才能移除待发原件。冲突保留无正文的诊断记录。用 `harness distill` 从标准输入读取一条请求，操作名放在 `op` 字段。请求不能指定调用人、角色或组织。评审者用 `decisions` 获取可见的决策编号。独立发布者的客户端获准启用 `auto_publish` 后，执行 `harness distill --tick` 可按相同条件自动采用通过评测的建议。

| 操作 | 角色与边界 |
| --- | --- |
| 后台投递、`ingest`、`receipt` | 分别要求 `upload`、`import`、`receipt`。导入仅供受信适配器使用。传入 `event` 或按 `key` 查回执。 |
| `snapshot` | `review` 可按 `decision` 和 `cutoff` 查看可见原话。证据正文另需 `read_evidence`。 |
| `explore`、`evidence` | `group` 选择探索用的决策与范围，未分组记录隔离。`attest` 只接收有独立依据的结构化覆盖记录。 |
| `memory`、`candidate` | 分别要求 `memory`、`propose`。传入 `decision`。知识保留在证据支持的范围内，冲突时返回未知或冲突。 |
| `shadow`、`evaluate` | `shadow` 只封存输入和判断，前台拿不到答案。`verify` 独立提交配对样本和可核对的评审记录，得到汇总结果和判定摘要。 |
| `publish`、`rollback` | `publish` 核对决策、候选版本与判定摘要。提出者、验证者、发布者必须分离。恢复旧版前再次检查有效性。 |
| `recall`、`feedback` | `use` 按适用范围和证据状态获取建议与版本，失效时返回空。`feedback` 记录实际采用、核查、纠正和结果引用。重大漏判触发回退。 |
| `withdraw` | `withdraw` 按 `root` 先阻断再清除相关原件及失效依据。旧作业不能恢复原文。新建议须有独立证据和新评测。 |

## 怎样判断一次改进有用

把已授权决策分配到探索组，追加可核实的覆盖事实。下面是分两次送入的请求示例。真实的 `root` 应由验证方追溯到独立材料。换一个编号不能把转述变成新依据。

```json
{"op":"explore","decision":"order","scope":"payment"}
```

```json
{"op":"evidence","decision":"order","root":"query","id":"observation-1","coverage":{"expected":["A","B"],"observed":["B"],"valid_until":4102444800}}
```

用 `candidate` 读取候选版本。验证者用 `evaluate` 提交该版本、决策号和冻结的 `round`。[评测输入](../../rust/src/distillation/evaluation.rs)按来源与事故归组，按同一信息比较旧版和候选。试点规则是确定性的，重复执行用于检验一致性。影子结果必须先封存，专家盲评由验证方提供。验证通过后，发布者用 `publish` 提交 `decision`、`version`、`digest`。使用者可以在另一项决策中请求建议。

```json
{"op":"recall","scope":"payment","complete":false,"can_check":true}
```

此时应建议自行核查。证据完整时应继续判断，只有缺少关键材料且无法自行查证时才建议追问。提问识别采用可核对的语言线索。开放域语义归纳、自动改写提取器、真实影子采样和专家组织仍在[后续路线](rollout.zh-CN.md)中。

## 逐条核对提问和第二轮改进

在仓库根目录使用已构建的调试二进制。[复测脚本](../../tests/distillation-live.py)的第一条命令按语言、长短、问号和输入通道核对合成原文的字节范围，报告分子、分母和 95% Wilson 区间。样例用于回归测试，不能估计团队表现。第二条命令仅适用于装有 Claude Code 和 sandbox-exec 的 macOS，在临时主目录运行真实客户端。模型只在回环地址返回预设答复，测试核对两轮原文、顺序、作者和两份历史快照。

```sh
python3 tests/distillation-live.py --quality
python3 tests/distillation-live.py
```

需要接收结构化问答的获准 Claude Code 项目，可把[补充配置](claude-structured.json)加入该试点的钩子设置，保留原有条目，避免重复订阅。默认安装没有为全部项目开启此通道。该入口也沿用标准收件箱处理。客户端只提供合并答案时，无法认定自由输入的作者。

- 用 `snapshot` 的可选字段 `through` 指定用户发言的事件键。只返回截至该发言可见且仍获授权的内容。同秒内以同一来源的序号或本地观测时间区分先后，无法判定时不纳入先前证据。无权读取、已撤回或晚于截止时间的锚点都返回空。
- `knowledge` 需要 `memory`、`read_evidence` 和相关来源授权。按 `decision` 返回当前证据版本、已核实项和缺项的标识摘要、范围和有效期。按标识的 UTF-8 字节计算 SHA-256，取小写十六进制前 40 位比对。短标识可被猜到，摘要仍按证据授权。仅有问题、证据冲突或过期时返回空。
- 第二轮可在同一范围的另一决策中提交经独立核实的反例。在 `coverage` 里用 `gap_irrelevant` 表示缺项不影响判断。新候选会在这个条件下继续判断。评测样本、影子封存和召回同样需要这个决策时点已知的条件。默认值为假。独立评测必须分别包含完整证据、影响判断的缺项和不影响判断的缺项。缺少任何一组就维持旧版。重大漏判触发恢复，失效的旧版不能重新生效。
