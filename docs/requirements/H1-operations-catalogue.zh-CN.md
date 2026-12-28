# H1 · 组织操作的一条命令行

[English](H1-operations-catalogue.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.5 |
| 跟踪 | [#184](https://github.com/Danceiny/harness/issues/184)，分发方式见 [#28](https://github.com/Danceiny/harness/issues/28) 和 [#159](https://github.com/Danceiny/harness/issues/159) |
| 核对基准 | `0491cb0`，2026-12-24 |

**操作可以登记、查找、预演、授权和留痕，范围是组织、一个工程师或一个仓库。**
审批要求在通过 `harness x` 执行时有效，直接输入条目里的命令也有效。
组织 pack 现在由 harness 同步并固定版本，由 `harness packs check` 与 `harness doctor` 检查（[#272](https://github.com/Danceiny/harness/issues/272)）；
pack 里的操作文件还没有从同步副本读取，也还没有接入过真实组织的命令行。

## 需求与范围

日志、监控、发布、回滚都从同一个命令进入，任何 Agent 都能列出来。每个条目写明会影响什么，审批以声明为准，不靠猜命令文本。

不在范围内：取代组织自己的命令行；保管凭据（harness 只[按名字转交](../authorization.zh-CN.md#按名字使用凭据)，[#198](https://github.com/Danceiny/harness/issues/198)）；
[另一台机器上的改动](../authorization.zh-CN.md#在另一台机器上)。

## 设计

### 现在怎么工作

- `[tools.<name>]` 可以写在组织的文件、工程师的 `engineer.toml` 或仓库的 `.harness/project.toml` 里。组织文件由 `engineer.toml` 的 `[org] tools` 指明。
- 执行什么，按项目、工程师、组织的顺序，靠前的优先。`scenario` 累加：下级只能增加，不能去掉。
- `harness tools` 列出全部条目，标明来自哪一级、遮住了谁、需要什么批准、怎么预演和回滚。发布条目没有 `rollback`、`rollback` 指向不存在的条目、
  `kind` 或字段名写错，都会给出警告。`--json` 供其他程序读取。
- `harness x <name>` 执行条目，把输出存为证据，并返回它的退出码。`--dry-run` 执行它声明的预演。
- 要求不同就一次全部提出，`harness x` 在全部批准之前不会用掉任何一个批准。
- 带 `scenario` 的条目同时是一条绊线，直接输入它的命令也会询问，与 `dry_run` 完全一致的命令放行。认识命令本身的规则照常生效：
  声明一个较轻的 `scenario` 盖不住红线。
- 仓库条目要求的审批，以及不用审批的 `dry_run`，都是工程师已接受契约的一部分。更改要先问人，得到答复之前沿用已接受的内容。

```toml
[tools.deploy-api]
run = "org-cli deploy api"
about = "部署 API"
kind = "release"            # logs | monitoring | release | rollback
args = "[--region <name>]"
scenario = "shared-change"
dry_run = "org-cli deploy api --dry-run"
rollback = "rollback-api"   # 另一个条目的名称
```

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 把组织现有命令行登记成条目 | 为每个系统写适配器 | 活已经有外部程序在干，harness 只加审批和记录 |
| 审批要求跨级累加 | 一律以最近的文件为准 | 仓库文件由 Agent 编写，不能让它取消组织的要求 |
| 把直接敲的命令对应到条目 | 不是 `harness x` 的一律拒绝 | 人和脚本都会调用同样的命令，只有声明过风险的才需要问 |
| `dry_run` 和 `rollback` 由条目声明 | 由 harness 推断回滚方式 | 怎么撤销，只有系统的负责人知道 |

### 失效情形

- **组织文件缺失或读不了。** 沿用上次读到的内容，`harness doctor` 会指出。
- **两个条目的 `run` 相同**，审批要求却不同。两项都生效。
- **直接敲的命令写法不同**，例如选项顺序变了。匹配不上。内置规则仍会检查，文档写明了这个限制。一个 `run` 里有几条命令时也一样，`harness tools` 会警告。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 合并三级文件，生成绊线 | [catalogue.rs](../../rust/src/catalogue.rs) | `entries`、`rules` |
| 列出、执行 | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_tools`、`cmd_x` |
| 条目 | [config.rs](../../rust/src/config.rs) | `pub struct Tool`、`dry_run`、`rollback` |
| 闸门 | [auth.rs](../../rust/src/auth.rs) | `inspect`、`gate`、`file_unspent` |
| 已接受的审批和预演 | [contract.rs](../../rust/src/contract.rs) | `operation_approvals`、`rehearsals` |
| 方法 | [environment.md](../../rust/data/playbooks/environment.md) | `harness tools` |

### 剩余工作

1. 组织的工具文件随 pack 同步并固定版本（[#272](https://github.com/Danceiny/harness/issues/272) 已落地固定、同步与检查）。完成标准：新版本随 pack 的 `rev` 到来，同步下来的 `tools.toml` 带上它的审批要求，去掉的审批要求在生效前先显示出来。
2. 接入一个真实组织的命令行，看还缺哪些字段。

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
| 两级都声明了 `rotate`，只有一级写了 `scenario` | 询问 |
| 两级都声明了 `rotate`，`scenario` 不同 | 用 `harness x` 时两项都问；直接输入时合成一次询问 |
| 直接敲 `./rotate.sh`，条目声明为 `data-loss` | 询问 |
| 声明有效时执行 `harness x rotate` | 等待方案和批准 |
| 仓库去掉自己条目的 `scenario` | 仍然询问，直到人接受这处改动 |
| 仓库把稍改过的真实命令声明为 `dry_run` | 询问，直到人接受这处改动 |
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

目录建成后，同一天在同一系统上，[operations.rs](../../rust/tests/operations.rs) 的端到端测试通过。用一个组织命令行的替身查日志、预演发布、
预演回滚，并在一次批准后发布一次。上面的用例都有覆盖，在这里或在单元测试里。组织文件有 50 个条目时，release 构建的
pre-tool hook 中位耗时是 47.9 和 47.3 毫秒，没有条目时是 46.6 和 47.3 毫秒（两轮，每种各 200 次）。

### 说明不了什么

还没有接入过任何组织的命令行，所以说明不了这些字段是否合适。样例也不会碰真实的生产系统。

## 待决问题

没有。组织文件放在 org pack 里，它本来就是一个有版本的仓库，`engineer.toml` 只写路径。
