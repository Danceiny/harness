# 为公司系统编写桥接器

[English](bridge-guide.md)

在共享环境上运行的检查，需要连接组成环境的每个系统：泳道、配置中心、设备农场、供应商沙箱、推送通道。Harness
提供协议和两个参考桥接器；接你们自己系统的桥接器，要你们自己写。本指南以配置中心为例，从一个空文件走到一个能被
`harness testbed conform` 判定达到 L3 的桥接器。

契约是[测试环境提供方协议](testbed-protocol.zh-CN.md)，本指南不再重复其内容；两者不一致时，以协议为准。

## 你需要什么

- 一个测试实例：一个命名空间、一个沙箱租户或一台空闲设备。一致性测试套件会改动它，然后恢复原样。
- 一个给桥接器用的身份，权限恰好够它的操作所需，不多给。它通过桥接器自己的环境拿到，比如 kubeconfig、令牌文件
  或 vault agent。Harness 从不传递凭证。
- 模板：[examples/testbed-config-centre](../examples/testbed-config-centre/config-centre.sh)。这是一个用 POSIX sh 写的
  桥接器，协议那一半已经写好。它只通过五个 `cc_` 函数访问系统；替换之前，这五个函数跑的是一个替身配置中心。

## 第 1 步：把你的系统映射到模型上

写代码之前，先填好这张表。每一行都是桥接器只需做一次的决定。

| 问题 | 配置中心（模板） | k8s 泳道（已内置） | 你的系统 |
|---|---|---|---|
| 任务能独占什么（实例）？ | 一个命名空间 | 一个打了 `harness.dev/lane` 标签的命名空间 | |
| 归属记录在系统的哪里？ | 键 `owner` | 标签 `harness.dev/task` | |
| 有哪些事实，属于哪个维度？ | `config.<key>` | `route.lane`、`code.<repo>` | |
| 从哪里读到运行中的取值，而不是标签？ | 键实际下发的值 | Pod 模板上的提交，加上发布状态 | |
| 版本号是什么？ | 键自己的版本号 | `resourceVersion` | |
| 写入怎样在系统里做成条件写入？ | 按键的版本号比较并交换 | 第一步先测 `resourceVersion` 的 JSON Patch | |
| 认领放在哪里？ | 键 `harness.claim.<resource>` | 命名空间上的一个注解 | |
| 撤销信息放在哪里？ | 键 `harness.undo.<key>@<version>` | 编码在副作用 id 里 | |

其他系统的一些提示：

- **设备农场：** 实例是一个设备池或一次预约。事实是 `client.<app>`（从设备上读出的已安装版本）和 `client.os`。
  认领就用农场自己的预约，预约 id 作令牌。
- **供应商沙箱：** 事实是 `ext.supplier`（`sandbox` 或 `real`，从实际调用的地址读出）和 `identity.account`。账号缺少
  某项设置时回答 `needs_human`，对象是供应商对接负责人。
- **推送通道：** `ext.push` 是实际配置的网关；`observe` 读取送达回执。
- **带测试数据的数据库：** `data.<premise>` 是一个查询读出的数量，在规格上配 `fresh_s`。有表级最后修改标记的话，
  就用它作版本号。

## 第 2 步：从模板开始

```bash
mkdir -p .harness/providers
cp examples/testbed-config-centre/config-centre.sh examples/testbed-config-centre/config-centre.toml .harness/providers/
harness testbed conform config-centre
```

复制过来后，它对替身配置中心运行，能达到 L3。替身把状态存在脚本旁边的 `state/` 里：把 `CONFIG_CENTRE_DIR`
设为仓库外的目录，或在 git 里忽略 `.harness/providers/state/`。未跟踪的文件会让仓库被算作有改动，而
`bound = "task"` 永远对不上未提交的改动。接下来逐个替换分隔线上方的五个函数，每换一个就重跑一次测试套件：

| 函数 | 约定 | 通常对应 |
|---|---|---|
| `cc_namespaces` | 每行一个命名空间；系统连不上时以 2 退出 | `GET /namespaces` |
| `cc_keys NS` | 命名空间里的所有键；命名空间不存在时以 1 退出 | `GET /namespaces/NS/keys` |
| `cc_get NS KEY` | 输出 `VERSION VALUE`，键不存在时什么都不输出；以 1 退出表示命名空间不存在，以 3 退出表示无权限 | `GET …/KEY`，版本号取 ETag 或修订号字段 |
| `cc_cas NS KEY EXPECTED VALUE` | 只在版本号为 `EXPECTED` 时写入（为空表示键不存在）；输出新版本号；冲突时以 1 退出并输出现在的版本号 | `PUT …/KEY` 带 `If-Match: EXPECTED`；412 就是冲突 |
| `cc_health` | 系统有响应时以 0 退出 | `GET /health` |

Shell 写的桥接器用 `sed` 读请求，所以值里不能有双引号。生产用的桥接器请用带 JSON 解析器的语言来写：协议完全一样，
模板就是它必须做到的事情的清单。

## 第 3 步：如实读取

`identify` 是桥接器的大部分工作，也是桥接器最容易出错却没人察觉的一步。

- **读运行中的东西。** 对服务来说，是它的 Pod 实际在跑的提交，不是发布记录里写的那个；对开关来说，是实例实际拿到的
  值，不是待发布变更里的值。读标签的桥接器，会让通过什么都证明不了。
- **没落定时要说出来。** 发布正在进行、配置已发布但还没推送到位时，值要写明这一点：`abc1234 (rolling out: 1 of 2 updated)`。
  给出中间状态，永远不要给目标值。
- **给出系统的版本号。** 乐观校验要靠它才精确。没有的话，harness 会按值比较，并说明"值没变的修改无法排除"。
- **"没有"的值里不要写任务 id。** `isolate = "task"` 只要值里含有任务 id 就算满足。k8s 泳道桥接器最初写的是
  `none (no lane is labelled harness.dev/task=T-…)`，结果在一条根本不存在的泳道上通过了隔离检查。应当写成
  `none (no namespace is owned by this task)`。
- **展开通配。** `keys` 里可能有 `config.*`；`keys` 为空表示全部事实。
- **不要有密钥。** 事实会封印进证据。带密码的连接串不是事实。

手动检查一下输出：

```bash
harness testbed identify config-centre --instance lane-a
harness testbed identify config-centre --instance lane-a --key config.owner
```

## 第 4 步：让测试套件告诉你哪里错了

`harness testbed conform config-centre` 依次运行 L0 到 L4，在第一个失败的级别停下。那一级的最后一条说明会写出原因：

| 说明里写的是 | 要改什么 |
|---|---|
| `an unknown operation was not refused with code unsupported` | 兜底分支回答了 `ok`。应以 `unsupported` 拒绝 |
| `a request of protocol 2 was not refused` | 先检查 `v`，再做别的 |
| `breaks protocol v1: ok is false and code is missing` | 每个拒绝都要带 `code` 和 `error`；见第 8 步的表 |
| `fact x is in no dimension` | 每个键都加上前缀：`config.`、`code.`、`route.` …… |
| `two identifies … disagree` | 每次读取版本号都在变（时间戳、请求 id）。改用系统的修订号 |
| `instances a and b read the same facts` | 忽略了 `instance`；应读取请求指定的实例 |
| `prepare … at a stale version was not refused with a conflict` | 没检查 `if_version`，或者是先读再比较；见第 5 步 |
| `a second claim … was granted too` | 认领不是条件写入；见第 6 步 |
| `after compensate, identify read … not the original` | 撤销没有恢复原值，或者是从本地状态恢复的；见第 7 步 |

`harness testbed schema response` 会输出响应的 Schema，可以拿去在你们自己的测试里做校验。

## 第 5 步：不加锁的写入

好几个工程师会在同一时刻、从不同机器对同一个配置中心运行检查。单机锁什么都保护不了，所以每次写入都是条件写入，
由系统在写入方之间裁决：

| 系统 | 条件写入 |
|---|---|
| 带 ETag 的 HTTP API | `If-Match: <version>`；`412 Precondition Failed` 就是冲突 |
| Kubernetes | JSON Patch `[{"op":"test","path":"/metadata/resourceVersion",…}, …]` |
| SQL | `UPDATE … SET value = ?, version = version + 1 WHERE key = ? AND version = ?`；影响零行就是冲突 |
| Redis | `WATCH key` …… `MULTI` …… `EXEC`；返回 nil 就是冲突 |
| etcd | 比较 `mod_revision` 的事务 |

冲突时回答 `{"ok": false, "code": "conflict", "conflict": {"<key>": "<现在的版本号>"}, "error": …}`，由 harness 重新读取后
再决定。永远不要先读、再比、然后无条件写入：中间那个窗口会让别的工程师的修改丢失。

## 第 6 步：认领和防护令牌

一次性资源，比如测试账号、设备或一批优惠券，要在所有人都读得到的系统里认领。模板用
`harness.claim.<resource>` = `<token> <holder>` 记录，空闲时记为 `<token> -`：

- **认领：** 读出认领。如果已被占用，以 `held` 拒绝，并写明占用者；否则以读到的版本号为条件，写入 `token + 1`
  和占用者（`actor/task`）。
- **退回：** 只有当前令牌能退回。写入 `<token> -`，计数保留。
- **带令牌的写入：** 令牌已经不是当前认领的，就拒绝。认领被接管后，原持有者做不了任何破坏。

令牌只增不减，所以退回时不要删掉认领键。如果你们的系统有自带单调递增 id 的预约机制，直接用它。

## 第 7 步：准备和补偿

`prepare` 改动测试实例（一个键、归属、一个提交），并返回一个 `undo` 类型的副作用。在补偿之前，这个副作用会挡住
任务关闭。

- **把恢复所需的信息放在任何进程都找得到的地方。** 模板把它写进配置中心的 `harness.undo.<key>@<version>`；k8s 泳道
  桥接器把它编码进副作用 id。只存在执行 `prepare` 那台笔记本上的文件不够：可能是别人在重启之后去补偿。
- **补偿是幂等的。** 没有撤销记录，说明已经撤销过了：回答 `ok`，不报告任何东西。
- **不要覆盖别人。** 如果键已经不在你写入时的版本号上，说明之后有人改过。以 `conflict` 拒绝，交给人处理，不要强行
  写回旧值。

## 第 8 步：用对错误码

| 系统返回的是 | 错误码 | Harness 会怎么做 |
|---|---|---|
| 401、403、没有账号、只有供应商能改的设置 | `needs_human`，附 `needs_human: {owner, what}` | 给那个负责人起草请示，不运行检查 |
| 404、命名空间或副作用不存在 | `not_found` | 报告 |
| 409、412、版本号变了 | `conflict` | 重新读取 |
| 被别人占用 | `held` | 报告是谁占用 |
| 429、5xx、超时、连接被拒 | `unavailable` | 可以稍后重试 |
| 目标是生产环境、你们的策略禁止的操作 | `refused` | 报告 |
| 缺参数 | `invalid` | 报告 |

`needs_human` 这一行，能把"环境没准备好"从两周后才发现的意外，变成第一分钟就发出的请示。写真实的负责人，一个团队
或一个人，永远不要写"某人"。

## 第 9 步：发布

清单决定谁能用这个桥接器、按什么授权：

- **`owner`** 是为这个桥接器负责的人，`harness testbed list` 会显示。
- **`scenario`** 按写操作逐个设置。对测试实例通常是 `shared-change`；凡是会触达真实供应商或真实用户的操作，用 `money`
  或 `external-message`。
- **`timeout_s`：** harness 会杀掉太慢的桥接器，所以写入在系统里必须是原子的。
- **放在哪里：** 为整个组织登记一次，放进 `engineer.toml` 里 `[org] providers` 指定的目录（默认是组织运维目录旁边的
  `providers/`）。仓库仍可以把自己的提交到 `.harness/providers/`，工程师也可以放在自己 home 的 `providers/` 里。离得最近的
  文件决定桥接器怎么运行，但组织规定的场景压过它：仓库不能把 `act = "money"` 降下来。

然后检查项就可以引用它：

```toml
[[dod.item]]
id = "timeout-config"
text = "The checkout times out at 30 ms in the task's namespace"
run = "sh e2e/checkout_timeout.sh"
provider = "config-centre"
[dod.item.env]
"config.owner" = { isolate = "task" }
"config.timeout_ms" = { equals = "30" }
```

`harness dod check` 在运行检查前读取这两个事实，运行后再读一遍。在别的命名空间上跑的检查，或者运行期间超时值变了的
检查，都不算通过。

检查项也可以直接用桥接器的写操作：`claim = ["device-1", "device-2"]` 把它们全部认领或一个都不占，
`prepare = { "config.timeout_ms" = "30" }` 在运行前设置值，`act = { … }` 在环境检查通过后执行一次真实操作。Harness 先按
每个操作的场景请示授权，运行之后无论通过与否，都把一切撤销、退回。撤销不了的留在任务的台账上，挡住任务关闭。
`harness task new` 在任务一开始就读出每个检查项的要求，对拿到的每个 `needs_human` 起草请示，所以缺账号这类事第一分钟
就会问出来。

## 第 10 步：在 CI 里验收

桥接器有改动的地方，就对测试实例运行测试套件；达不到检查所需的级别就判失败：

| 桥接器只是…… | 要求的级别 |
|---|---|
| 读取 | L1 |
| 在工程师之间共享（认领、条件写入） | L2 |
| 准备并撤销改动 | L3 |
| 驱动真实业务操作 | L4 |

级别是测试套件实际跑出来的结果，从不采信桥接器自称。把测试套件的输出和桥接器的发布版本一起保存。

## 检查清单

- [ ] 实例归任务独占，归属记录在系统里。
- [ ] 每个事实都从运行中的东西读出，有维度，带系统的版本号。
- [ ] 除非实例属于该任务，否则任何值都不写任务 id。
- [ ] 每次写入都在系统内部做条件判断。
- [ ] 认领放在系统里，令牌只增不减。
- [ ] 撤销能由任何进程、在重启之后完成，并且是幂等的。
- [ ] 每个拒绝都用对了错误码；`needs_human` 写的是真实的负责人。
- [ ] 事实、副作用、错误信息和标准错误里都没有密钥。
- [ ] 在 CI 里，`harness testbed conform` 达到了检查所需的级别。
