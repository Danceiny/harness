# H1 · 组织操作的一条命令行

[English](H1-operations-catalogue.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.5 |
| 跟踪 | [#184](https://github.com/Danceiny/harness/issues/184)，分发方式见 [#28](https://github.com/Danceiny/harness/issues/28) 和 [#159](https://github.com/Danceiny/harness/issues/159) |
| 核对基准 | `0491cb0`，2026-12-24；pack 里的操作文件于 2026-12-28 加入 |

**操作可以登记、查找、预演、授权和留痕，范围是组织、一个工程师或一个仓库。**
审批要求在通过 `harness x` 执行时有效，直接输入条目里的命令也有效。
组织 pack 现在由 harness 同步并固定版本，由 `harness packs check` 与 `harness doctor` 检查（[#272](https://github.com/Danceiny/harness/issues/272)）；
pack 里带的 `tools.toml` 从固定版本的同步副本读取。新版本加的审批要求立刻生效；去掉的要求在 `harness packs sync` 时显示出来，
人接受之前仍然有效。还没有接入过真实组织的命令行。

## 需求与范围

日志、监控、发布、回滚都从同一个命令进入，任何 Agent 都能列出来。每个条目写明会影响什么，审批以声明为准，不靠猜命令文本。

不在范围内：取代组织自己的命令行；保管凭据（harness 只[按名字转交](../authorization.zh-CN.md#按名字使用凭据)，[#198](https://github.com/Danceiny/harness/issues/198)）；
[另一台机器上的改动](../authorization.zh-CN.md#在另一台机器上)。

## 设计

### 现在怎么工作

- `[tools.<name>]` 可以写在组织的文件、工程师的 `engineer.toml` 或仓库的 `.harness/project.toml` 里。组织文件由 `engineer.toml` 的 `[org] tools` 指明。
  项目固定的组织 pack（`[packs]`）也可以带一份，放在根目录的 `tools.toml`，列出时标为 `organization pack`：它从固定版本的同步副本读取，
  这个版本没在本机同步时，对它一无所知。
- pack 里的操作要求的审批，以及不用审批的 `dry_run`，以各自的键写进契约。`harness packs sync` 会复核契约：新版本加的立刻记下；
  去掉一项审批、或换了预演方式的，交给人决定，和仓库改自己的文件一样。答复之前沿用已接受的审批和随它接受的预演。
  固定的版本没在本机同步时什么都不变：已接受的照旧有效，也不挡任何任务。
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
- **固定的版本没同步，或它的 `tools.toml` 解析不了。** 对它一无所知，契约沿用为 pack 接受过的内容。`harness packs check` 会指出解析错误。
- **两个条目的 `run` 相同**，审批要求却不同。两项都生效。
- **直接敲的命令写法不同**，例如选项顺序变了。匹配不上。内置规则仍会检查，文档写明了这个限制。一个 `run` 里有几条命令时也一样，`harness tools` 会警告。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 合并各级文件，生成绊线 | [catalogue.rs](../../rust/src/catalogue.rs) | `entries`、`rules`、`pack_tools` |
| 找到并检查 pack 里的操作文件 | [org_packs.rs](../../rust/src/org_packs.rs) | `pinned_tools`、`TOOLS_FILE`、`validate` |
| 列出、执行 | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_tools`、`cmd_x` |
| 条目 | [config.rs](../../rust/src/config.rs) | `pub struct Tool`、`dry_run`、`rollback` |
| 闸门 | [auth.rs](../../rust/src/auth.rs) | `inspect`、`gate`、`file_unspent` |
| 已接受的审批和预演 | [contract.rs](../../rust/src/contract.rs) | `operation_approvals`、`rehearsals`、`pack_approvals`、`pack_rehearsals` |
| 同步之后的复核 | [packs.rs](../../rust/src/commands/packs.rs) | `cmd_packs_sync` |
| 方法 | [environment.md](../../rust/data/playbooks/environment.md) | `harness tools` |

### 剩余工作

1. 接入一个真实组织的命令行，看还缺哪些字段。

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
| pack 新版本加了一项审批 | 立刻生效，不询问 |
| pack 新版本去掉一项审批，或换了预演命令 | `harness packs sync` 时显示并询问；人接受之前仍然有效 |
| 固定的版本没在本机同步 | 为 pack 接受过的照旧有效；不询问，不挡任务 |
| pack 的 `tools.toml` 声明了 `[tools.<name>]` 以外的表，或解析不了 | `harness packs check` 不通过 |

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

2026-12-28 在 Linux 上，带着读取 pack 操作文件的改动：`make verify` 全部 Rust 测试通过。
`contract::tests::what_the_organization_pack_drops_is_asked_and_what_it_adds_holds_at_once` 走过三个已同步的版本和一个未同步的：
新增的要求不问就生效；去掉的审批和换掉的预演都被点名并继续询问；未在本机同步的版本什么都不改变；人接受之后去掉的那项才放下。
用真实二进制跑的 `the_organizations_operations_arrive_with_the_pinned_pack_and_a_dropped_approval_waits_for_the_human`
（[org_packs_272.rs](../../rust/tests/org_packs_272.rs)）从本地 git 远程同步两个打了标签的版本：`harness tools` 把这个操作列为
`organization pack` 并带着它的审批；第二次 `harness packs sync` 点名去掉的那项审批并提交了问题；`harness tools` 仍显示它要询问。
`harness packs check` 让带着合规 `tools.toml` 的 pack 通过，解析不了或声明了别的表的不通过。写这个测试时发现了设计里的一个漏洞：
契约只由会复核它的命令记下，所以一个版本加上、下一个版本又去掉的审批，如果中间什么都没复核，就从没被接受过，会悄悄丢掉。
现在 `harness packs sync` 自己会复核契约。

### 说明不了什么

还没有接入过任何组织的命令行，所以说明不了这些字段是否合适。样例也不会碰真实的生产系统。pack 的 `tools.toml` 是从本地 git 远程同步的，不是组织托管的仓库。

## 待决问题

没有。组织文件放在 org pack 里，它本来就是一个有版本的仓库，`engineer.toml` 只写路径。
