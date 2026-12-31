# 测试环境提供方协议，第 1 版

[English](testbed-protocol.md)

**提供方**是 harness 和某个被测系统之间的桥接器，被测系统可以是泳道、配置中心、设备农场、供应商沙箱或推送通道。
每家企业的系统都不一样，所以每家企业都要写自己的提供方。本页就是写提供方要遵守的契约：harness 是一方，
你的桥接器是另一方。`harness testbed conform <provider>` 拿这份契约检验一个桥接器。

MUST、MUST NOT、SHOULD、MAY 这几个关键词按 RFC 2119 理解，正文里分别写作"必须""不得""应当""可以"。JSON Schema
编进了二进制：`harness testbed schema request`、`harness testbed schema response`、`harness testbed schema manifest`。
Schema 表达不了的规则写在本页；能跑的规则由一致性测试套件检查。

为什么这样设计、用来做什么，见 [H8](requirements/H8-verifiable-environments.zh-CN.md)。

## 角色

| 角色 | 是什么 | 负责什么 |
|---|---|---|
| Harness | 调用方 | 哪个检查需要什么、任务、每个会改东西的操作的授权、证据 |
| 提供方 | 你写的可执行文件，在清单里声明 | 如实读取一个系统；只按要求去改它 |
| 记录系统 | 你的 Kubernetes、配置中心、设备农场、供应商 | 真相：取值、版本号、认领、副作用 |

提供方不保存任何别的工程师会用到的状态。认领、版本号和撤销所需的信息，要么放在记录系统里，要么编码在副作用
id 里。两个工程师在两台机器上运行同一个提供方，看到的必须是同一个世界。

## 传输

- 每个请求一个进程。Harness 启动清单里的 `command`（按空白拆分），把一个请求写成一行 JSON 送进标准输入，然后关闭。
- 提供方必须向标准输出写恰好一个 JSON 对象，然后以 0 退出。其他情况（没有对象、写了数组、写了两个对象、非零退出）
  都算传输失败，harness 报告时带上标准错误的最后一行。
- 标准错误用于诊断，不得带密钥：harness 会把它的最后一行展示给人看。
- 提供方必须在 `deadline_s` 秒内回答，超时后 harness 会直接杀掉它，不管它在做什么。所以写入在记录系统里必须是
  原子的：要么全部生效，要么都不生效。
- 提供方继承 harness 的工作目录和环境变量。Harness 不传任何密钥：凭证来自提供方自己的环境，比如 kubeconfig、
  令牌文件或 vault agent。
- 拒绝是一种回答，不是失败：`{"ok": false, "code": …, "error": …}`，退出码为 0。

## 清单

放在仓库的 `.harness/providers/<name>.toml`，或工程师主目录的 `providers/<name>.toml`（同名时仓库里的优先）：

```toml
name = "lane"                        # letters, digits, - and _
command = "harness testbed serve k8s-lane --baseline staging"
protocol = 1                         # the version spoken; another is refused at load
dimensions = ["code", "route"]       # what it reads, among the eleven
ops = ["discover", "identify", "health", "claim", "unclaim", "prepare", "compensate"]
owner = "platform team"              # who answers for it
timeout_s = 60                       # the deadline it is given (0: 60)
[scenario]                           # every operation that changes something names one
claim = "shared-change"
unclaim = "shared-change"
prepare = "shared-change"
compensate = "shared-change"
```

`command` 的第一个词：清单旁边有这个文件就用它，否则从 PATH 里找；写 `harness` 时就是发起调用的那个二进制。
清单没列出的操作永远不会发给提供方。每个 `scenario` 必须是 `money`、`external-message`、`data-loss`、`exposure`、
`publish`、`access`、`shared-change`、`owner-decision` 之一：harness 发出操作前，先按这个场景请求授权。

## 请求

| 字段 | 何时发送 | 含义 |
|---|---|---|
| `v` | 每个请求 | `1`。提供方必须以 `unsupported` 拒绝其他版本 |
| `id` | 每个请求 | 每次调用唯一。同一 id 的写入再次到来时，应当按第一次的结果回答；不得执行两次（条件写入此时会以 `conflict` 失败，也满足这一条） |
| `actor` | 每个请求 | 工程师 id。和 `task` 一起，作为认领和副作用的记录归属 |
| `op` | 每个请求 | 九个操作之一 |
| `provider` | 每个请求 | 清单里的名字 |
| `instance` | 指定实例时 | 泳道、沙箱或资源池。为空表示任务自己的那个，提供方要把它放在 `instances` 的第一个返回 |
| `task` | 有任务时 | harness 任务 id |
| `deadline_s` | 每个请求 | 回答时限，单位秒 |
| `keys` | identify、observe | 事实键。为空表示全部事实；`prefix.*` 表示该前缀下的所有键，由提供方展开 |
| `if_version` | prepare | `键 → 版本号`。只要有一个键变了，什么都不写，回答冲突 |
| `token` | unclaim、prepare、compensate | 认领的令牌、写入所用的防护令牌，或副作用 id |
| `params` | 按操作 | 见下文 |

提供方必须忽略不认识的字段。第 1 版只通过增加可选字段来扩展。

## 响应

| 字段 | 含义 |
|---|---|
| `ok` | 操作是否按要求完成 |
| `facts` | `键 → 事实`，用于 identify 和 observe |
| `instances` | discover：全部实例。identify：读的那个实例，放在第一个 |
| `claim` | claim：`{resource, token, expires}` |
| `effects` | prepare、act：`[{id, what, kind}]`，`kind` 为 `real` 或 `undo` |
| `needs_human` | `{owner, what}`：缺的东西只有人能给 |
| `conflict` | `键 → 现在的版本号`，条件写入发现资源变了时返回 |
| `satisfied` | observe：条件现在是否成立 |
| `error` | `ok: false` 时：原因，写给人看 |
| `code` | `ok: false` 时：下文的错误码之一 |

每个响应都必须遵守以下规则，违反任何一条，harness 都会拒收这个响应：

- `ok: false` 时，必须带 `code` 和非空的 `error`。
- `conflict` 不得和 `ok: true` 一起出现，且要配 `code: "conflict"`。
- `needs_human` 和 `ok: false` 一起出现时，要配 `code: "needs_human"`。
- 认领必须写明资源和令牌。
- 副作用必须有 id，`kind` 为 `real` 或 `undo`。
- 每个事实键必须以一个维度开头：`code`、`route`、`config`、`data`、`identity`、`client`、`ext`、`net`、`time`、
  `traffic` 或 `observe`，后跟一个点。事实给了 `at` 的话，必须是一个时间。
- observe 回答 `ok` 时必须给出 `satisfied`；claim 回答 `ok` 时必须带上认领。

Harness 忽略不认识的字段。

## 事实与版本号

事实是 `{value, version, at, provider, read}`，只有 `value` 必填。

- `value` 是字符串，必须从实际运行的东西上读出，而不是读别人写的标签。一个 Deployment 的 Pod 实际在跑的提交是事实；
  发布说明里写的提交不是。发布没完成时，值要写明这一点（`abc1234 (rolling out: 1 of 2 updated)`），而不是写目标版本。
- `version` 不透明，只做相等比较。应当用系统自己的并发令牌：`resourceVersion`、etcd revision、配置中心的 MD5、行版本号。
  系统没有的话留空，harness 会改按值比较，并说明"值没变的并发修改无法排除"。
- `at` 是读取时间，RFC 3339 格式；缺省时由 harness 填。
- 值不得是密钥：事实会封印进全团队都能看的证据。

## 操作

| 操作 | 会改东西 | `params` | 成功回答带什么 |
|---|---|---|---|
| `discover` | 否 | — | `instances` |
| `identify` | 否 | `cell`（矩阵的一格，`键 → 值`） | `facts`；`instances[0]` 为所读实例 |
| `health` | 否 | — | `ok` |
| `observe` | 否 | `until`（规格里写的条件） | `satisfied`、`facts` |
| `claim` | 是 | `resource` | `claim` |
| `unclaim` | 是 | `resource`；`token` | `ok` |
| `prepare` | 是 | `key`、`value`；或 `resource` 加 `token` | `kind` 为 `undo` 的 `effects` |
| `act` | 是 | `scenario` 及其所需 | `effects`（作用于真实系统的操作为 `real`） |
| `compensate` | 是 | `token` = 副作用 id | `ok`，不产生新副作用 |

- `observe` 只采一次样就返回。Harness 会在规格的窗口内反复调用它；它不得阻塞等待。
- 带 `if_version` 的 `prepare`，必须由记录系统本身做条件判断：比较并交换、第一步先测版本号的 JSON Patch，或条件更新。
  提供方先读、再比、再写，中间就留了一个窗口，别的写入方的修改会在这个窗口里丢失。
- `compensate` 必须幂等：同一个副作用再补偿一次，什么都不改，也不报告副作用。如果之后已经有别人改过，撤销必须
  以 `conflict` 拒绝，不得强行覆盖。
- 副作用 id 必须足以在之后、从另一个进程、在提供方重启之后完成补偿。要么把恢复所需的内容编码进 id，要么存进记录系统。

## 并发：不加锁

本协议里没有任何单机锁。多个工程师的任务同时在同一批共享系统上跑，笔记本上的锁防不住任何别人。

1. **先隔离。** 系统允许的话，给每个任务分一个自己的实例：泳道、染色标签、租户或数据前缀。把归属写进实例的事实，
   让 `isolate = "task"` 能检查。
2. **乐观校验。** Harness 在运行前读一遍所有事实，运行后再读一遍；运行期间有版本号变了，这次运行作废。
3. **条件写入。** `if_version` 由记录系统判断；不管两个写入方在哪里，总有一方拿到 `code: "conflict"` 和现在的版本号。
4. **在记录系统里认领。** 认领写在所有人都看得到的地方，也是条件写入。令牌必须对每个资源只增不减（防护令牌）；
   用已经不是当前认领的令牌写入，必须被拒绝。

## 错误

| 错误码 | 何时 | 能否重试 |
|---|---|---|
| `unsupported` | 不提供该操作、该版本或该参数值 | 否 |
| `invalid` | 缺字段或字段格式不对 | 否 |
| `not_found` | 实例、资源或副作用不存在 | 否 |
| `conflict` | 条件写入发现资源变了；`conflict` 给出现在的版本号 | 重新读取后可以 |
| `held` | 资源被别人认领了 | 稍后，或换一个资源 |
| `needs_human` | 只有人能给；`needs_human` 写明谁、要什么 | 等那个人回答后 |
| `unavailable` | 系统暂时连不上 | 可以，带退避 |
| `refused` | 提供方自己的策略拒绝，比如目标是生产环境 | 否 |
| `internal` | 提供方失败了，但说不出原因 | 否 |

第 1 版的错误码列表是封闭的：新增错误码就是新版本。提供方用 `needs_human` 表示缺口不是技术问题，而是供应商设置、
账号或授权。Harness 会给写明的负责人起草一条请示，并且不运行这个检查。

## 安全

- Harness 不传凭证。提供方用自己环境授予的权限运行，应当使用一个权限仅够清单所列操作的身份。
- 每个会改东西的操作，harness 发出前都会按清单里的 `scenario` 请求授权。提供方可以自己再拒绝更多（`refused`），
  并且应当拒绝对生产环境的写入。
- 提供方输出的任何内容（事实、`what`、`error`、标准错误）都不得带密钥：它们都可能进入证据或显示在屏幕上。

## 一致性

`harness testbed conform <provider>` 运行测试套件，输出达到的级别。级别只按实际跑出来的结果报告，从不采信提供方自称。

| 级别 | 跑什么 |
|---|---|
| L0 | 清单能加载：名字、命令、协议版本、维度，每个会改东西的操作都写了场景 |
| L1 | 协议规则：未知操作和协议 2 以 `unsupported` 拒绝，不认识的字段被忽略。然后：对同一实例的两次 identify 值和版本号都一致，另一个实例的结果不同。每个响应都遵守响应规则 |
| L2 | 用过时版本号的 prepare 以 `conflict` 拒绝；同一资源的两次认领只有一次成功；用过时令牌的写入被拒绝 |
| L3 | prepare 写入的值能被 identify 读回，补偿它的 undo 副作用后恢复原值 |
| L4 | `act`、`observe`、`compensate` 跑完不留副作用；补偿两次不会报告新副作用 |

请对测试实例运行套件：L3 和 L4 会改动实例，然后撤销。按检查的需要验收企业的桥接器：只读的到 L1，要共享的到 L2，
要准备环境的到 L3，要驱动真实业务操作的到 L4。

## 版本

第 1 版只通过增加可选字段来扩展，双方遇到不认识的字段都忽略。新增操作、新增错误码或改变含义，就是第 2 版。
清单声明 `protocol`，请求带上 `v`。提供方拒绝它不会说的版本；harness 拒绝声明了它不会说的版本的清单。

## 怎么写一个桥接器

[桥接器编写指南](bridge-guide.zh-CN.md)以配置中心为例，从一个能达到 L3 的模板出发，逐步走完这些步骤。

1. 确定实例：任务能独占什么，以及在系统里怎么记录归属。
2. 按维度列出事实。逐个找到能读到运行中取值的地方，以及它的版本号是什么。
3. 先写 `identify`，用 `harness testbed conform` 达到 L1。
4. 在记录系统里加上条件写入和认领，达到 L2。
5. 加上 `prepare` 和 `compensate`，副作用 id 自包含，达到 L3。
6. 写清单，写明负责人和每个写操作的场景。为组织登记一次（`[org] providers`），或提交到仓库。

有四个参考桥接器。[模拟提供方](../rust/tests/fixtures/testbed/fake-provider.sh)约 150 行 POSIX sh，达到 L4；
[配置中心模板](../examples/testbed-config-centre/config-centre.sh)在它的替身上达到 L3；
[k8s 泳道桥接器](../rust/crates/harness-bridge/src/k8s_lane.rs)通过 `kubectl` 对一个没有节点的真实 API Server 达到 L3；
[compose 桥接器](../rust/crates/harness-bridge/src/compose.rs)在 docker 快照上达到 L3（见[配置](configuration.zh-CN.md)）。

## 预防回包丢失后重复执行

桥接器在清单中声明 `recovery = true`，并提供 identify、act、observe 和 compensate。
旧桥接器保留原有行为，但不能承接指定恢复指纹的请求。

1. `params.operation` 是调用前确定的唯一业务引用，`params.recovery` 是预期目标指纹。
   两者均不含秘密，最长 128 字节。准入时 identify 的 token 为空。只有能凭该引用可靠查证时，
   才能在 `observe.recovery` 返回匹配的指纹。
   指定实例时，identify 必须回显该实例。声明值、其他提供器或实例的回执、尚需人工处理的响应都不能作为发起动作或确认清理的依据。
2. Harness 先记录待处理副作用，再以业务引用为请求 ID 调用 act。桥接器在写入前复核目标和限额，
   在业务系统按引用去重，返回唯一且同 ID 的 real 副作用。回包丢失不得重发 act。本地锁只覆盖
   同一工程师目录下的同一任务。
3. 会话启动时由独立进程运行简报，或手动执行 `harness brief` 时检查当前工作树的未结任务。恢复请求以原引用为 token。此时 identify
   核对原目标绑定，不受新操作是否仍能准入的影响。observe 通过 `observe.status` 报告状态。
   仅 active 可在授权后幂等补偿，只有 cleared 且 `satisfied: true` 才能销账。
   无结果、歧义或冲突均保留待处理记录，下次启动简报时复查。

恢复依赖简报入口。对有时限的操作应保留独立清理路径。协议探针不会执行此类写操作，请用隔离任务验证。

## 按开发任务选择环境

项目检查项设置 `discover = true` 后，可以同时声明 `intent = ["区域发布"]` 和
`when = ["regions/**"]`。任务标题或目标包含关键词时，建任务就会只读探测。
匹配忽略大小写，文件变更仍独立触发检查。

用 `harness testbed resolve` 查看计划，用 `harness testbed check` 单独运行命中的环境检查。
没有匹配、候选并列、条件不足或清理失败均返回非零。提供器每次读取都须回显选中的实例。
在符合条件的实例中，优先选择需准备项最少的一个。矩阵请拆成独立检查项。
准备仅限有约束的提供器字段，沿用提供器授权。检查程序通过 HARNESS_TESTBED_INSTANCE、
HARNESS_TESTBED_TASK 和 HARNESS_TESTBED_FACTS（按字段索引的 JSON 观测值）核对实际目标。
补足条件后可重复检查，最终门禁会重新读取环境。

任务简报会按最新改动重新探测。准备前必须读到字段版本，拟写入值须满足约束。
提供器在写入前核对 `if_version`，每个字段返回一个撤销令牌。撤销后 Harness
会重读原实例，与原值的摘要比对。未核实的撤销记录会阻止下次环境检查。
每次准备前，账本会记录实例、字段和原值摘要。缺少可靠撤销令牌时，后续检查会在同一实例上重读这个字段。恢复原值后再试。请求编号不能代替撤销令牌。
