# M8 · 测试：单元 → 集成 → API → 端到端

[English](M8-test-ladder.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.4 |
| 跟踪 | [#189](https://github.com/Danceiny/harness/issues/189) |
| 核对基准 | `77b51f8` 加上 #189 的改动，2026-12-25 |

**检查项可以写明自己是哪一级测试；高风险改动必须有一项达到要求级别的检查通过，才算完成。** `harness init` 会起草找到的级别，
并列出缺失的。级别只是声明：标着「集成」的测试是否真的连了数据库，harness 看不出来。还没有团队实际用过。

## 需求与范围

改动要在「真出错时会失败」的那一级上得到证明。单元测试证明不了查询，集成测试证明不了登录页。可以跳级，但要公开说明。

风险等级的定义见 [M2](M2-verification-depth.zh-CN.md#目标方案)。不在范围内：判断测试写得好不好；运行测试。
测试由仓库自己的工具来跑（[M14](../design-brief.zh-CN.md)）。

## 设计

### 现在怎么工作

- `detect_gate` 按固定顺序取第一个匹配：Makefile 目标（`verify`、`check`、`test`、`ci`），package 脚本（`verify`、`check`、`test`），
  再到 Cargo、Go、pytest、Maven 或 Gradle 的默认命令。
- `harness init` 把找到的级别写成注释掉的 `[[dod.item]]` 草稿，并写明哪几级没有任何脚本或配置提到。只有一条命令的仓库，
  文件和以前一样，只多这一行。
- `harness bootstrap --environments` 不运行任何东西，只列出仓库里写明的验证环境：闸门、名字声明了级别的 Makefile 目标和
  package 脚本、浏览器测试配置、清单里的 Testcontainers、CI 流水线、compose 服务和 fixture 目录。然后列出缺失的级别，并打印同样的草稿，
  供已有项目文件的仓库使用。
- `verifiable-environment` 手册是配套的做法：从断言倒推它会在哪一级出错，先找再搭，证明检查打到了目标，那一级在别人手里时尽早请示。
- `[[dod.item]]` 可以写 `level`：`unit`、`integration`、`api` 或 `e2e`，结果里会显示。带 `when` 时，它对指定路径是必做项。
- `[risk.high]` 可以写最低级别，与命令并用或代替命令。这类改动必须有一项不低于该级别的检查在当前代码树上通过。`risk` 项会说明缺什么：
  没有这样的检查、它的 `when` 不含这次改动，或者它还没通过。

| 风险等级 | 改动要做到什么 |
|---|---|
| 低 | 项目指定的轻量检查，不要求级别 |
| 普通 | 闸门，加上所有 `when` 匹配的检查项 |
| 高 | 同上，加 `[risk.high]` 的命令，以及一项不低于 `level` 的检查。匹配的 `e2e` 项本来就必做 |

- **跳级要公开。** 高风险改动的检查只有人能豁免，要写理由，并显示在最终报告里。命令和级别一起豁免。
- 调低最低级别，或给已接受的检查项换一个级别名，要先问人；调高立即生效。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 在 `[[dod.item]]` 上加字段 | 新建一张表放四条命令 | 检查项已经有命令、路径、超时、证据和契约保护 |
| 草稿写成注释 | `init` 直接启用 | 找到的脚本可能需要本机没有的数据库。第一天就变红的闸门会被人删掉 |
| 由项目写明某一级保护哪些路径 | 从 diff 里识别 SQL 或 HTTP | 每种语言各猜一套，错得多也慢。路径可以评审 |
| 要求级别，不要求测试数量 | 覆盖率阈值 | 覆盖率数的是行，看不出出问题的接缝 |

### 失效情形

- **把单元测试标成 `e2e`。** 标签只是一种声明。放松检查的审查能看到脚本变化，看不出名字是假的。
- **这一级依赖的服务挂了。** 运行失败并留下记录。出路是豁免或标为受阻，不能直接跳过。
- **没识别出某个工具。** 该级别列为缺失，由人修改草稿。
- **端到端测试不稳定。** 失败从不当作通过记住，在跑绿之前一直算未完成。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 高风险改动的最低级别 | [risk.rs](../../rust/src/risk.rs) | `hold_to_level`、`judge`、`waive` |
| 探测一条命令 | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`、`make_targets`、`node_command`、`init` |
| 列出级别、流水线、服务和 fixture | [bootstrap.rs](../../rust/src/bootstrap.rs) | `find_environments`、`level_of`、`draft_checks` |
| 项目检查项和注释示例 | [config.rs](../../rust/src/config.rs) | `ProjectItem`、`TEST_LEVELS`、`project_toml` |
| 按路径生效的检查项、豁免 | [tasks.rs](../../rust/src/tasks.rs) | `applies`、`dod_waive_with`、`waiver_expired` |
| 删除检查项要问人 | [contract.rs](../../rust/src/contract.rs) | `weakenings`、`in_force` |
| 发现测试被删 | [loosened.rs](../../rust/src/loosened.rs) | `found`、`ITEM` |
| 做法 | [testing.md](../../rust/data/playbooks/testing.md) | `harness prove`、`[[gates.part]]` |
| 在哪里验证一个断言 | [verifiable-environment.md](../../rust/data/playbooks/verifiable-environment.md) | `harness bootstrap --environments` |

### 剩余工作

1. 用 20 个人工标注的仓库衡量识别率。完成标准：公布数字。
2. 由一个团队用在自己的高风险路径上。完成标准：知道误要求的比例。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 发现跳级 | 没达到最低级别且被拦住或豁免的改动 ÷ 全部此类改动 | 100% |
| 误要求 | 评审认为不必要的检查项 ÷ 全部被要求的检查项 | 不超过 10% |
| 识别率 | 正确起草的级别 ÷ 实际存在的级别，用 20 个人工标注的仓库 | 不低于 80% |
| 发现得晚的缺陷 | 在更高一级才首次发现、本可在较低级别发现的缺陷 ÷ 全部缺陷 | 先只报告，不设目标 |

### 用例

| 用例 | 预期 |
|---|---|
| 在声明为高风险的 `db/**` 下新增查询，只通过了单元测试 | 未完成：指出缺 `integration` |
| 同上，且集成项在这棵树上通过 | 完成 |
| 集成测试通过后又改了查询 | 重新变为未完成：之前的通过属于另一棵树 |
| 高风险，本机没有数据库，人写明理由豁免 | 完成，报告中显示豁免 |
| 反例：只有 `make test`、没有分级的项目 | 和现在完全一样，不多出检查项 |
| 反例：四级齐全的项目里只改文档 | 不要求任何一级测试 |

### 已经跑过什么

2026-12-25，在 Linux 的临时 home 中：

- 上面前五个用例都有测试：`a_query_with_only_unit_tests_is_told_which_level_is_missing`、
  `a_check_at_the_level_or_above_counts_on_the_tree_it_ran_on` 和 `init_drafts_the_levels_as_comments_and_names_the_missing_ones`；
  最后一个用例由其中第一个测试一并检查。
- 用编译好的程序，在有 `test`、`test:integration`、`test:e2e` 和 Playwright 配置的仓库里运行：`harness init` 起草了集成和端到端，
  并指出缺 `api`。新增 `db/q.sql` 后任务一直未完成，直到一项 `integration` 检查通过。
- `harness init` 的既有记录只变了写明缺失级别的那一行，以及随之改变的提交 id。

### 说明不了什么

还没有标注过测试仓库，所以识别质量未知。列出靠的是名字：叫 `test:integration` 的脚本也可能 mock 了数据库。某一级通过只说明命令是绿的，不说明测试覆盖了这次改动，这仍要靠评审。

## 待决问题

- 高风险改动不涉及存储和网络时，最低要求 `integration` 合适吗？建议先这样定，用豁免作出口，再看误要求的比例。
