# H6 · 连续批准三次后自动放行

[English](H6-three-in-a-row.md)

| | |
|---|---|
| 状态 | **已建成** |
| 版本 | — |
| 跟踪 | [#238](https://github.com/Danceiny/harness/issues/238)、[#266](https://github.com/Danceiny/harness/issues/266) |
| 核对基准 | `0491cb0`，2026-12-24 |

**同一个问题连续批准三次，就成为长期授权，以后不再问。红线除外。** 自 [#206](https://github.com/Danceiny/harness/pull/206) 起，
花钱、销毁数据、公开隐私、发布和改权限每次都问。对共享改动和对外消息，「同一个问题」指同一个目标，所以本仓库的下一个 PR 也算在内。
确认语、提示和 `harness auth grants` 写明覆盖的目标：合并写「合并到 acme/shop 的所有 PR」；核心路径编辑写那个文件的这一行
（`core-path:<文件>#<摘要>`）。

## 需求与范围

每天对同一件事点同意，人就不再细看了。连续三次同意之后，harness 记住这个答案，列出记住了什么，并能按要求忘掉。

不在范围内：哪些操作需要询问（H5）；把不同的问题攒到一起处理（#156）。

## 设计

### 现在怎么工作

| 问题 | 累计得到的长期授权覆盖什么 |
|---|---|
| `external-message` | 同一个收件人，内容不限 |
| `shared-change` | 对同一目标的同类改动：合并到本仓库、同一个镜像（不论标签）、对同一命名空间执行 `kubectl apply` |
| Agent 主动申报的 `owner-decision` | 措辞完全相同的请求 |
| 核心路径的编辑 | 只覆盖该文件的这一行依赖（`core-path:<文件>#<摘要>`）；见 [H7](H7-core-path-dependencies.zh-CN.md) |
| 人自己写的规则 | 在该目录下执行的这条命令，除非规则里设了 `standing` |
| 红线，或放松契约 | 什么都不覆盖，永远不会变成长期授权 |

- 按场景、范围和项目计数。关联的 worktree 算同一个项目。
- 拒绝一次就清零。带 `once` 的同意不计数。`always` 立即生成授权，红线除外。
- 生成授权时会通知人。`harness auth grants` 列出每条授权及使用次数，`harness auth revoke` 撤销。
- 用 `auto_after` 调整次数，可以全局设，也可以按场景设；0 表示每次都问。

### 目标方案

以下几点必须一直成立：

- 授权不能比人点头时看到的那句话更宽。确认语写明覆盖的目标（`auth.rs` 里的 `reach`、`scope_reach`）。
- 红线没有任何途径变成长期授权：累计不行，`always` 不行，手写不行，旧记录也不行。
- 封网期只暂停授权，不清除授权（#238）。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 红线每次都问（#206） | 红线也累计 | 前三次发布没出问题，说明不了第四次 |
| 共享改动按目标累计（#222） | 按完整命令累计 | PR 编号和镜像标签每次都变，按完整命令永远累计不起来 |
| 其他情况按完整命令 | 按规则累计 | 累计出来的授权，人从来没有亲手写下过 |
| 人可以豁免一个确切目标，并写明理由 | 给整类一个开关 | 一个开关会悄悄放开以后所有的目标 |

### 失效情形

- **习惯变成了许可。** 随手点三次就够了。补救靠通知、清单和撤销。
- **目标太宽。** `pull-request-merge` 只区分仓库，不区分目标分支，因为目标分支只有服务器知道。
- **授权的理由已经不在了。** 累计得到的授权不会过期。
- **红线上的旧授权。** 记录保留但不生效，由 `harness doctor` 指出。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 计数并生成授权 | [auth.rs](../../rust/src/auth.rs) | `decide_checked`、`streaks`、`auth.promote` |
| 授权覆盖什么 | [auth.rs](../../rust/src/auth.rs) | `covers`、`find_grant`、`honours` |
| 红线级别和豁免 | [auth.rs](../../rust/src/auth.rs) | `level_of`、`Reclassified`、`RED_APPROVAL_MINUTES` |
| 列出和撤销 | [auth.rs](../../rust/src/auth.rs) | `grants`、`revoke`、`add_grant` |
| 每条规则的宽度、次数 | [policy.default.toml](../../rust/data/policy.default.toml) | `standing = "target"`、`auto_after = 3` |
| 聊天里的确认语 | [hooks.rs](../../rust/src/hooks.rs) | `It is now a standing grant` |
| 封网期暂停授权 | [freeze.rs](../../rust/src/freeze.rs) | `Window`、`active` |

### 剩余工作

写明覆盖的目标（[#266](https://github.com/Danceiny/harness/issues/266)）已完成：`auth::reach` 和 `auth::scope_reach` 让确认语、提示和
`harness auth grants` 写明覆盖什么，合并 PR 时显示「合并到 acme/shop 的所有 PR」。

封网期暂停授权（#238）已完成：`[[freeze]]` 窗口内命中的长期授权保留但不生效，结束后自动恢复，不用重新累计。封网期间的紧急放行要写理由，只生效一次，不会变成长期授权。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 省下的询问 | 长期授权的使用次数 ÷（使用次数 + 同类场景的询问次数） | 只报告，不设目标 |
| 反悔的授权 | 30 天内被撤销的授权 ÷ 全部生成的授权 | 不超过 5% |
| 红线泄漏 | 凭长期授权执行的红线操作数 | 0 |
| 写明宽度 | 确认语写明覆盖范围的授权种类 ÷ 全部种类 | 100% |

### 用例

| 用例 | 预期 |
|---|---|
| 三个 PR 逐一批准合并，再合并第四个 | 第四个直接执行。现已成立 |
| 接着在另一个仓库合并 | 询问。现已成立 |
| 同意、同意、拒绝、同意 | 继续询问，计数为一。现已成立 |
| `npm publish` 批准过三次 | 第四次仍询问。现已成立 |
| 对红线回复 `always` | 被拒绝，问题仍待答复。现已成立 |
| `[[freeze]]` 窗口内已有长期授权 | 重新询问并写明原因和结束时间；到 `until` 自动恢复，不用重新批准。现已成立 |
| 连续三次同意合并 | 确认语写出仓库名。现已成立 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`：`auth::tests`（107 个）通过，其中包括
`three_approvals_in_a_row_become_a_standing_grant`、`a_denial_restarts_the_count`、
`a_shared_change_is_remembered_by_what_it_reaches`、`a_red_line_asks_every_time_however_often_it_is_approved` 和
`no_standing_grant_can_be_written_for_a_red_line`。用构建好的二进制实测：`gh pr merge` 1、2、3 号先被拦下，经聊天 hook 批准后执行；
4 号直接执行，没有询问。确认语是「exactly this no longer asks」，而 `harness auth grants` 列出的范围是 `pull-request-merge:this-repository`。

2026-12-26 在 macOS 上：`a_change_freeze_suspends_a_standing_grant_until_its_end`、
`during_a_freeze_an_emergency_approval_needs_a_reason_and_is_single_use`、`a_deny_freeze_refuses_with_reason_and_end_time_until_it_ends`、
`a_freeze_only_holds_for_the_scenarios_and_targets_it_names` 和 `a_freeze_window_is_read_from_a_cross_timezone_clock`
通过，`tests/freeze.rs`（3 个）经真实二进制通过。

2026-12-25，基于 [#266](https://github.com/Danceiny/harness/issues/266) 的分支：确认语、提示和 `harness auth grants` 写明覆盖的目标
（`auth::reach`、`auth::scope_reach`）；`commands::gates` 的测试 `the_confirmation_and_the_list_say_what_a_grant_covers` 通过，
golden 语料按新文案重新录制。

### 说明不了什么

没有统计过真实工作一周能省下多少次询问，也不知道人有多常反悔。这次实测里的「人」是脚本扮演的。

## 待决问题

- 累计得到的授权长期不用，要不要过期？建议 90 天没用就过期，并通知人。
