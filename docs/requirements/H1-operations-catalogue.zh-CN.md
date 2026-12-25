# H1 · 组织操作的一条命令行

[English](H1-operations-catalogue.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.5 |
| 跟踪 | [#184](https://github.com/Danceiny/harness/issues/184)，分发方式见 [#28](https://github.com/Danceiny/harness/issues/28) 和 [#159](https://github.com/Danceiny/harness/issues/159) |
| 核对基准 | `0491cb0`，2026-12-24 |

**操作已经可以登记、查找、授权和留痕，范围是一个工程师或一个仓库。组织这一级还没有位置。**
审批要求只在通过 `harness x` 执行时有效，直接敲条目里的命令不受它约束。
工程师和仓库的要求会累加，仓库条目不能取消工程师声明过的要求。

## 需求与范围

日志、监控、发布、回滚都从同一个命令进入，任何 Agent 都能列出来。每个条目写明会影响什么，审批以声明为准，不靠猜命令文本。

不在范围内：取代组织自己的命令行；保管凭据（harness 只[按名字转交](../authorization.zh-CN.md#按名字使用凭据)，[#198](https://github.com/Danceiny/harness/issues/198)）；
远程执行的闸门（[#197](https://github.com/Danceiny/harness/issues/197)）。

## 设计

### 现在怎么工作

- 在工程师的 `engineer.toml` 或仓库的 `.harness/project.toml` 里写 `[tools.<name>]`，声明 `run`、`about`、`scenario`、`scope`。
  `harness tools` 列出全部条目。
- `harness x <name>` 执行条目，把输出存为证据，并返回它的退出码。声明了 `scenario`，就先提交申请等人批准；没有声明，就按普通规则检查命令文本。
- 两个文件声明了同名条目时，`run` 和 `about` 用仓库的，两边的 `scenario` 都保留。要求不同就一次全部提出，全部批准之前不会用掉任何一个批准。
- 仓库条目要求的审批，是工程师已接受契约的一部分。去掉或更改它，或者删掉条目，都要先问人；得到答复之前，已接受的审批继续有效。
- 审批要求只约束 `harness x`。pre-tool hook 不认识这份目录。
- `harness tools` 会标出哪些条目需要审批，但不显示条目来自哪个文件。
- 条目里多写的字段会被接受，但不起作用。`scenario` 写错时，执行才报错，读取时不报。

### 目标方案

```toml
[tools.deploy-api]
run = "org-cli deploy api"
about = "部署 API"
kind = "release"            # logs | monitoring | release | rollback
scenario = "shared-change"
dry_run = "org-cli deploy api --dry-run"
rollback = "rollback-api"   # 另一个条目的名称
```

1. 分三级。`run` 和 `about` 按项目、工程师、组织的顺序，靠前的优先。`scenario` 则累加，任何一级声明过的要求都保留。
   下级只能增加，不能去掉。
2. 直接敲的命令，如果与某个带 `scenario` 的条目的 `run` 一致，就当作这个条目处理。
3. `release` 条目没有写 `rollback`，或者写的名称不存在，列出时给出警告。
4. `harness tools` 显示每个条目来自哪一级，并标出遮住了别人的条目。
5. 组织条目来自组织分发并固定版本的文件，读取时不需要联网。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 把组织现有命令行登记成条目 | 为每个系统写适配器 | 活已经有外部程序在干，harness 只加审批和记录 |
| 审批要求跨级累加 | 一律以最近的文件为准 | 仓库文件由 Agent 编写，不能让它取消组织的要求 |
| 把直接敲的命令对应到条目 | 不是 `harness x` 的一律拒绝 | 人和脚本都会调用同样的命令，只有声明过风险的才需要问 |
| `dry_run` 和 `rollback` 由条目声明 | 由 harness 推断回滚方式 | 怎么撤销，只有系统的负责人知道 |

### 失效情形

- **组织文件缺失或读不了。** 其他两级照常使用，`harness doctor` 会指出。之前已知需要审批的条目，仍然需要审批。
- **两个条目的 `run` 相同**，审批要求却不同。按更严的执行。
- **直接敲的命令写法不同**，例如选项顺序变了。可能匹配不上。内置规则仍会检查，文档要写明这个限制。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 列出、合并、执行 | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_tools`、`cmd_x`、`tools_of`、`engineer_tools` |
| 条目 | [config.rs](../../rust/src/config.rs) | `pub struct Tool`、`scenario`、`scope` |
| 申请和通用闸门 | [auth.rs](../../rust/src/auth.rs) | `file_request`、`file_unspent`、`gate` |
| 已接受的审批 | [contract.rs](../../rust/src/contract.rs) | `operation_approvals`、`weakenings` |
| 方法 | [environment.md](../../rust/data/playbooks/environment.md) | `harness tools` |

### 剩余工作

1. 让 hook 认出声明过的 `run`。完成标准：直接敲命令会产生同样的申请。
2. 组织一级（要求同样累加）、新字段和警告，按 #184 的清单完成。
3. 用一个现有命令行做样例，对着替身系统查日志、预演发布、预演回滚。完成标准：换一个 Agent 工具，列出的是同一份目录。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 声明的风险有没有丢 | 带 `scenario` 的条目中询问过人的执行次数 ÷ 全部执行次数，直接敲的也算 | 100% |
| 发布都有退路 | 写了有效 `rollback` 的发布条目 ÷ 全部发布条目 | 100%，否则写明原因 |
| 查目录还是临时拼命令 | 通过目录执行的操作 ÷ 日志里的全部操作 | 逐步上升 |

### 用例

| 用例 | 预期 |
|---|---|
| 两级都声明了 `rotate`，只有一级写了 `scenario` | 询问（现在已如此） |
| 两级都声明了 `rotate`，`scenario` 不同 | 两项都要询问（现在已如此） |
| 直接敲 `./rotate.sh`，条目声明为 `data-loss` | 询问（现在直接执行） |
| 声明有效时执行 `harness x rotate` | 等待方案和批准（现在已如此） |
| 仓库去掉自己条目的 `scenario` | 仍然询问，直到人接受这处改动（现在已如此） |
| 发布条目没有 `rollback` | 列出时给出警告 |
| 反例：读日志的条目，没有 `scenario` | 立即执行并留下记录 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`，与操作有关的四个单元测试通过，其中包括 `an_irreversible_operation_waits_for_the_human`。

另外在临时目录和临时仓库里，把一个无害脚本声明为 `data-loss`，用构建好的程序运行。`harness x` 先询问，没有执行。
直接敲同一个脚本，pre-tool hook 放行了。名字能被内置规则认出的命令（`make migrate-prod`），直接敲也仍被拦住。

同一天稍后，在让审批要求累加的改动上，又有三个单元测试在 Linux 上通过：`a_repository_entry_cannot_lift_the_approval_the_engineer_asked_for`、
`a_repository_entry_can_add_an_approval`、`different_requirements_are_each_asked_and_none_is_spent_early`。
在保留已接受审批的改动上，又有两个通过：`a_repository_cannot_drop_its_own_approval_without_the_human` 和
`an_operation_that_stops_asking_is_a_weakening_and_keeps_asking`。

### 说明不了什么

还没有接入过任何组织的命令行，所以说明不了这些字段是否合适。样例也不会碰真实的生产系统。

## 待决问题

- 组织文件放在哪里，放进 org pack 还是写在 `engineer.toml`？建议放进 org pack，它本来就是一个有版本的仓库，`engineer.toml` 里只写路径。
