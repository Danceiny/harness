# H7 · 核心路径依赖什么由人决定

[English](H7-core-path-dependencies.md)

| | |
|---|---|
| 状态 | **已建成** |
| 版本 | 0.3 |
| 跟踪 | [#266](https://github.com/Danceiny/harness/issues/266) |
| 核对基准 | `f6c94fc`，2026-12-26 |

**仓库声明核心路径后，增删依赖行的编辑要等人同意，而且每一行都有人同意之前，任务不能关闭。** 同意细到文件和行：
累计得到的长期授权写明这一行（`core-path:<文件>#<摘要>`），三个不同行的同意不会累加，旧版本靠计数得到的项目级授权保留记录但不生效。
编辑时和停止时认可同样的批准、授权和人的已归类消息。只要还有未覆盖的行，完成标准里就有 `core-deps` 项，
每次停止和 `harness done` 都会拦住；没有声明 `[core]` 的仓库不会多出这一项。

## 需求与范围

承载业务的请求路径，增加或减少一次调用都要人同意。[基准案例](../case-hotel-benefits.zh-CN.md)第 11 行说明了原因：
Agent 没有询问，就在最关键的路径上加了两次供应商调用，被纠正了三次。

不在范围内：替仓库找出哪些是核心路径；判断某个依赖好不好。强弱依赖属于调用链（M6）。

## 设计

### 现在怎么工作

- `.harness/project.toml` 的 `[core]` 用 glob 列出路径，用正则描述依赖，逐行匹配。没有声明的仓库什么都不问。
  正则无法编译时，所有改动的行都算依赖。
- **编辑时。** 对 `Write`、`Edit` 和 `MultiEdit`，比较改动前后的依赖行。新增或删除一行，就以 `core-path:<文件>#<摘要>`
  为范围生成一条 `owner-decision` 请求。只是移动位置的不算。如果这次编辑已被覆盖——这一行的批准、长期授权，或人的已归类消息——
  就直接执行，并消耗所用的批准。
- **停止时和 `harness done`。** 用同样的方法比较任务开始以来的全部改动，不管是什么工具写的。既没有批准、也没有长期授权或人的已归类消息覆盖的行，
  会被点名。完成标准只在有未覆盖的行时增加 `core-deps` 项，所以每次停止和 `harness done` 都拦住，人只需要答复一行。
- **授权范围。** `core-path:<文件>#<摘要>` 写明文件和由行的增删方向与文本算出的摘要。三个不同行的批准生成三条单行授权，
  累计授权永远不覆盖整个项目。旧版本留下的项目级授权（`core-path@<项目>`）保留记录、不生效，`harness doctor` 会点名。
  需要宽授权时仍可由人亲手写：`harness auth grant owner-decision --scope core-path`（所有核心路径）或
  `--scope core-path:<文件>`（一个文件）。
- **封网期。** `[[freeze]]` 窗口内，某条依赖行的长期授权保留记录但不生效：这一行重新询问、任务保持扣住；
  窗口结束后同一授权自动恢复，不用重新累计（#238）。
- **说了什么。** `harness auth approve`、聊天里的确认语、通知、`harness auth list` 和 `harness auth grants` 都写明覆盖什么：
  核心路径授权写这一行，消息写收件人（`any email to …`），共享改动写目标（`every pull request merged into …`）。
- 从 `[core]` 里删掉路径或正则算放松契约，人同意之前旧规则继续生效。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 由仓库声明正则 | 解析每种语言 | 按行匹配看得懂，适用于任何语言，也能在 hook 里跑 |
| 问的是行，不是文件 | 核心文件的每次编辑都问 | 连续十六次审批正是基准案例里的另一种失败 |
| 沿用 `owner-decision` | 新增一个场景 | 一本账、一个收件箱。设计纲要也说它和其他授权场景一样 |
| 通过完成标准把关 | 停止时一直拒绝 | 停止闸门有防死循环的停滞规则，关闭任务的闸门没有，也不需要 |
| 范围细到文件和行摘要 | 整个项目一条授权 | 三个不同行的同意是三个决定，不是一条策略 |

### 失效情形

- **正则没覆盖到这种调用**，例如通过辅助函数打开客户端。这时不会询问，正则由团队维护。
- **改了一行，而不是新增。** 算删除一行、新增一行，所以会询问。
- **授权记录读不了。** 编辑会被拒绝，`core-deps` 项失败，直到人修好。
- **批准超过 30 天**，已从授权记录中清除，周期长的任务可能会再被问一次。
- **手写的授权有多宽就覆盖多宽。** `--scope core-path` 覆盖项目里所有行，这是人自己写的。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 规则、编辑和任务改动的判断 | [core.rs](../../rust/src/core.rs) | `Rule`、`Change`、`scope`、`edit_decision`、`unapproved`、`covered`、`problems`、`detail` |
| 完成标准项 | [core.rs](../../rust/src/core.rs)、[tasks.rs](../../rust/src/tasks.rs) | `ITEM`、`TEXT`、`unapproved` |
| 声明 | [config.rs](../../rust/src/config.rs) | `CoreConfig` |
| 放松要询问 | [contract.rs](../../rust/src/contract.rs) | `weakenings`、`in_force`、`strictest` |
| 编辑 hook 和停止 | [hooks.rs](../../rust/src/hooks.rs) | `core_path_edit`、`weighed` |
| 授权范围、覆盖与措辞 | [auth.rs](../../rust/src/auth.rs) | `names_core_line`、`legacy_core_grant`、`reach`、`scope_reach`、`spend_request` |
| 确认语与列表 | [commands/gates.rs](../../rust/src/commands/gates.rs) | `announce`、`cmd_auth_approve`、`cmd_auth_grants`、`cmd_auth_list` |
| 按条件出现的验收项的先例 | [loosened.rs](../../rust/src/loosened.rs) | `ITEM`、`found` |

### 剩余工作

[#266](https://github.com/Danceiny/harness/issues/266) 的六条验收项都已落地。不属于验收项的待决问题见下。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 未批准就关闭 | 含有无人批准的核心依赖行却已关闭的任务 ÷ 全部改过核心依赖并已关闭的任务 | 0 |
| 多余询问 | 没有改动依赖行却被询问的编辑 ÷ 核心文件的全部编辑 | 0 |
| 每个任务的询问数 | 新增一个依赖的任务，取中位数 | 1 |

### 用例

| 用例 | 预期 |
|---|---|
| 用编辑工具往核心文件里加 `client.New(ctx)` | 询问并指出该行，范围是 `core-path:src/order.go#…`。现已成立 |
| 在同一文件里把 `return 1` 改成 `return 2` | 执行。现已成立 |
| 用 `sed -i` 加上这次调用，然后停止 | 拒绝停止，指出文件和行。现已成立 |
| 接着提交并执行 `harness done` | 被 `core-deps` 项拒绝。现已成立 |
| 批准过三个不同的行，再加第四个 | 第四个仍询问。现已成立 |
| #266 之前的项目级授权 | 保留记录但不生效，该行仍询问。现已成立 |
| `harness auth grant owner-decision --scope core-path` | 覆盖所有行，确认语写明这一点。现已成立 |
| 从项目文件里删掉 `[core]` | 旧规则继续生效，并生成一条请求。现已成立 |
| 没有 `[core]` 的仓库 | 不询问，也不增加 `core-deps` 项。现已成立 |
| `[[freeze]]` 窗口内的核心路径授权 | 该行重新询问并写明是哪个窗口；任务保持扣住；窗口结束后同一授权恢复生效。现已成立 |

### 已经跑过什么

2026-12-26 在 macOS 上，以 rebase 到 `main` 的 `f6c94fc` 之后的 #266 分支为准：机器锁下的整道闸门 `make verify` 通过——单测（1723 个，其中
`core::tests` 16 个、`auth::tests` 116 个、`hooks::tests` 103 个、`commands::gates::command_tests` 50 个、
`commands::work::tests` 78 个、`tasks::tests` 135 个）、golden 语料（`golden_auth`、`golden_hooks_v1`），
以及按二进制命令行核对的文档。新测试覆盖：shell 写入的行让 `harness dod check` 和 `harness done` 都不通过；
三个已批准的行不累加成项目级授权；旧的 `core-path@<项目>` 授权保留但不生效；手写宽授权覆盖所有行；编辑与停止认可同样的批准、
授权和已归类消息；没有 `[core]` 的仓库不增加该项；封网期挂起核心路径授权直到窗口结束；确认语和列表写明目标。

### 说明不了什么

目前不知道有哪个在用的仓库声明了 `[core]`，所以没有真实工作中的询问数和漏判数。

## 待决问题

- 服务仓库没有声明 `[core]` 时，`harness doctor` 要不要提醒？建议提醒一行，但不自动写入。
