# M8 · 测试：单元 → 集成 → API → 端到端

[English](M8-test-ladder.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.4 |
| 跟踪 | [#189](https://github.com/Danceiny/harness/issues/189) |
| 核对基准 | `0491cb0`，2026-12-24 |

**项目可以要求某一级测试，但 harness 不认识这四级，也看不出有没有跳级。** `harness init` 只找一条命令当作闸门，
其他级别要有人手写检查项才算数。方案是给现有检查项加上级别名称，由 `init` 起草，再按风险等级规定最低要做到哪一级。

## 需求与范围

改动要在「真出错时会失败」的那一级上得到证明。单元测试证明不了查询，集成测试证明不了登录页。可以跳级，但要公开说明。

风险等级的定义见 [M2](M2-verification-depth.zh-CN.md#目标方案)。不在范围内：判断测试写得好不好；运行测试。
测试由仓库自己的工具来跑（[M14](../design-brief.zh-CN.md)）。

## 设计

### 现在怎么工作

- `detect_gate` 按固定顺序取第一个匹配：Makefile 目标（`verify`、`check`、`test`、`ci`），package 脚本（`verify`、`check`、`test`），
  再到 Cargo、Go、pytest、Maven 或 Gradle 的默认命令。
- 在一个临时仓库里放了 `test`、`test:integration`、`test:api`、`test:e2e` 四个脚本和 Playwright 配置，`harness init` 写入的是
  `npm run test`，`harness bootstrap` 只列出 `test` 一步，另外三个都没有提到。
- `harness bootstrap --environments` 不运行任何东西，只列出仓库里写明的验证环境：闸门、名字声明了级别的 Makefile 目标和
  package 脚本、浏览器测试配置、清单里的 Testcontainers、CI 流水线、compose 服务和 fixture 目录，最后列出哪几级没有任何东西提到。
  在上面那个仓库里四级都能找到。它不写文件，`init` 仍然只起草一条闸门。
- `verifiable-environment` 手册是配套的做法：从断言倒推它会在哪一级出错，先找再搭，证明检查打到了目标，那一级在别人手里时尽早请示。
- 带 `when` 的 `[[dod.item]]` 能让某项检查对指定路径成为必做。新生成的项目文件里有一个这样的 API 测试示例，是注释。
- 任务自己的检查项，Agent 写明理由就能豁免。项目级检查项不能为单个任务豁免。
- 测试手册讲了四级测试，但没有任何东西拿改动去对照。

### 目标方案

**标明级别。** `[[dod.item]]` 增加可选字段 `level`：`unit`、`integration`、`api` 或 `e2e`。不写就和现在一样。
`init` 把找到的写成注释草稿，没找到的级别列为缺失：

```toml
# 找到：package.json 的 `test:integration` 脚本。去掉 # 即为必做。
# [[dod.item]]
# id = "integration"
# level = "integration"
# run = "npm run test:integration"
# when = ["db/**"]
```

**规定最低级别。** 任务必须在最终的代码树上通过一项不低于最低级别的检查：

| 风险等级 | 最低级别（建议值） | 项目没有这一级时 |
|---|---|---|
| 低 | 无 | — |
| 普通 | 闸门，加上所有 `when` 匹配的检查项 | 不变 |
| 高 | `integration`；如果有 `e2e` 项匹配这次改动，再加 `e2e` | 出现一个未完成项，指出缺哪一级 |

**跳级要公开。** 跳过一级需要写明理由的豁免，并显示在最终报告里。高风险改动只有人能豁免，与 M2 一致。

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
| 探测一条命令 | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`、`make_targets`、`node_command`、`init` |
| 列出级别、流水线、服务和 fixture | [bootstrap.rs](../../rust/src/bootstrap.rs) | `find_environments`、`level_of`、`render_environments` |
| 项目检查项和注释示例 | [config.rs](../../rust/src/config.rs) | `ProjectItem`、`project_toml` |
| 按路径生效的检查项、豁免 | [tasks.rs](../../rust/src/tasks.rs) | `applies`、`dod_waive_with`、`waiver_expired` |
| 删除检查项要问人 | [contract.rs](../../rust/src/contract.rs) | `weakenings`、`in_force` |
| 发现测试被删 | [loosened.rs](../../rust/src/loosened.rs) | `found`、`ITEM` |
| 做法 | [testing.md](../../rust/data/playbooks/testing.md) | `harness prove`、`[[gates.part]]` |
| 在哪里验证一个断言 | [verifiable-environment.md](../../rust/data/playbooks/verifiable-environment.md) | `harness bootstrap --environments` |

### 剩余工作

1. 增加 `level`，并在 `harness dod check` 中显示。完成标准：没有这个字段的项目，结果逐字节不变。
2. 把四级起草进项目文件。识别已经有了（`find_environments`），`init` 还没用上。完成标准：上面的临时仓库得到四个有名字、写成注释的检查项；
   只有一条命令的仓库，文件和现在一样，只多一份缺失清单。
3. 按风险等级规定最低级别。要等 M2 的等级（#185）。完成标准：下面的用例通过。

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

2026-12-24 在 Linux 上，基于 `0491cb0`：`bootstrap` 的 13 个测试、豁免相关的 11 个测试和
`a_project_item_applies_only_when_matching_files_changed` 通过。用编译好的二进制在临时 home 中运行，上面那个有四个脚本的仓库
只得到一条闸门和一个步骤。在那里建任务新增 `db/q.sql`，只带一项标为单元测试的检查，没有任何检查项要求集成测试。

2026-12-24 在 Linux 上，基于 `3b2cc86`：`find_environments` 的 4 个测试和
`bootstrap_environments_lists_what_the_repository_describes_and_writes_nothing` 通过。用编译好的二进制在临时 home 中运行，
`harness bootstrap --environments` 在那个四脚本仓库里列出了全部四级；在本仓库列出闸门、三个 Makefile 目标、两条 CI 流水线和四个
fixture 目录，并指出集成、API 和端到端没有任何东西提到。

### 说明不了什么

还没有标注过测试仓库，所以识别质量未知。列出靠的是名字：叫 `test:integration` 的脚本也可能 mock 了数据库。某一级通过只说明命令是绿的，不说明测试覆盖了这次改动，这仍要靠评审。

## 待决问题

- 高风险改动不涉及存储和网络时，最低要求 `integration` 合适吗？建议先这样定，用豁免作出口，再看误要求的比例。
