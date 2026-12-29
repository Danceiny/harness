# M4 · 业务架构（康威定律）

[English](M4-business-architecture.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.4 |
| 跟踪 | [#186](https://github.com/Danceiny/harness/issues/186)、[#258](https://github.com/Danceiny/harness/issues/258) |
| 核对基准 | `e9b8b17` 加上 #186 与 #258 的改动，2026-12-27 |

**项目声明归属后就有闸门；harness 会帮着写声明，声明也不能悄悄拿掉。**
改动跨了两个已声明的负责人时，交接里要有写满每一格的对照表才能收尾。还缺的是使用经验：没有真实团队用过，不知道它会白问多少次。

## 需求与范围

系统的结构会照着组织的结构长。改动跨过负责人边界时，Agent 要在交付之前发现，并写明每项行为归谁、谁在用、谁拍板。

不在范围内：判断团队划分是否合理；向对方负责人提请求（由 A10 负责）；代码分层的规则，见 [M5](M5-technical-architecture.zh-CN.md)。

## 设计

### 现在怎么工作

- `.harness/project.toml` 可以用 `[[owners.area]]` 声明区域：一个负责人，加一条或多条路径 glob。`path` 可以写单个 glob 或列表。没有声明就什么都不问。
- 没有声明时 `harness doctor` 会说明。`harness bootstrap --boundaries` 从 CODEOWNERS 起草区域，不写任何文件，由人核对后写入。
  它会略去把所有文件都归给一个团队的那一行，并列出互相重叠的区域。
- `evaluate` 拿任务开始以来改过的文件和这些区域比对。涉及两个以上负责人时，`owners` 项不通过，
  直到交接的 `## Owner map` 下有一张表，并为每个负责人写了一行。
- 每行五格都要填。空格、只写 `unknown`、或写了 `unknown:` 后面没有内容，都算没填；`unknown: ask finance`、`未知：问财务` 算填了。判定结果会指出每个没填的格：在第几行（表头下方从 1 数起）、哪一列，负责人一格为空的行也一样点名。
- 只有表格才算对照表：`## Owner map` 下的列表或普通文字不会被读取，因为对照表要的是每一格。代码注释也这样写明。
- 区域是合约条款。删除或修改要问人，得到同意之前已接受的区域继续有效；新增立即生效。同一个负责人由两个区域命名（已接受的区域和待批准的修改）只算一次，改动仍然只跨一次。
- 没有区域覆盖的改动文件会列在判定结果里。只提示，不拦截。

### 目标方案

```toml
[[owners.area]]
owner = "payments"
path = ["payments/**"]
```

已按上面的描述实现。剩下的问题是值不值得：用下面的指标，从真实改动里得出答案。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 从 CODEOWNERS 生成草稿，由人确认 | 直接把 CODEOWNERS 当规则 | 它写的是谁评审文件，往往不等于谁负责这项行为 |
| 对照表放在交接里 | 单独写设计说明 | 每次停止都会检查交接，下一个 Agent 也会读 |
| 按路径判断负责人 | 让模型判断改动归谁 | 路径匹配快、可重复、说得清原因 |
| 区域的任何改写都要问人 | 只在范围变窄时问 | 仅凭两条 glob 无法可靠判断变宽还是变窄，现有检查项也是这样处理的 |

### 失效情形

- **为了过闸门随便填表。** 检查只能看到格子里有内容，看不出内容是否属实。证据一格让评审有东西可查。
- **区域重叠。** 一个文件落在两个区域，就同时算两个负责人的。共享代码本该如此，glob 写得随意时就会很吵。
- **团队调整了，区域没跟着改。** 闸门会问错负责人。由人修改文件，并批准一次请求。
- **git 说不清改了哪些文件。** 跳过这一项，并说明原因。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 项目文件里的区域声明 | [config.rs](../../rust/src/config.rs) | `OwnersConfig`、`OwnerArea` |
| 闸门 | [tasks.rs](../../rust/src/tasks.rs) | `owners_result`、`owners_of`、`OWNERS_ITEM` |
| 读取对照表 | [handoff.rs](../../rust/src/handoff.rs) | `OWNER_MAP`、`owner_map_names`、`owner_map_gaps` |
| 草稿，以及没有负责人的文件 | [boundaries.rs](../../rust/src/boundaries.rs) | `render`、`uncovered` |
| 人已接受的条款 | [contract.rs](../../rust/src/contract.rs) | `extract`、`weakenings`、`owners` |
| 方法 | [business-architecture.md](../../rust/data/playbooks/business-architecture.md) | `Map ownership with evidence` |

### 剩余工作

1. 在本仓库接下来的改动里统计多余的对照表和漏掉的跨界。完成标准：下面的指标有数字。
2. 用一个多团队项目的 CODEOWNERS 试一次草稿。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 漏掉的跨界改动 | 评审认为跨了负责人、但该项通过或没有出现的已合并改动 ÷ 全部此类改动 | 不超过 5% |
| 多余的对照表 | 评审认为没必要写的对照表 ÷ 全部被要求写的对照表 | 不超过 20% |
| 覆盖率 | 在已声明区域的仓库中，被区域覆盖的改动文件 ÷ 全部改动文件 | 只公布，不设目标 |

### 用例

| 用例 | 预期 |
|---|---|
| 同时改了 `payments/` 和 `infra/`，没有对照表 | `owners` 不通过，并指出两个负责人 |
| 同样的改动，每个负责人都有完整的一行 | `owners` 通过 |
| 同样的改动，每行只填了负责人 | 不通过，并指出哪些格是空的，每一格写明第几行哪一列 |
| 同样的改动，同时从项目文件里删掉 `infra/` 区域 | 旧区域继续有效，并产生一条请求 |
| 某一格只写 `unknown` | 不通过并指出该格；`unknown: <怎么查清>` 通过 |
| 新增一个区域 | 立即生效，不产生请求 |
| 只改了 `payments/` | 通过，不要求对照表 |
| 没有声明任何区域 | 不出现 `owners` 项 |

### 已经跑过什么

2026-12-24 在 Linux 上，闸门、合约和草稿的单元测试通过，其中包括
`an_owner_map_with_open_cells_is_no_map_and_uncovered_files_are_named`、
`owner_areas_and_the_samples_of_a_rule_are_part_of_the_contract` 和
`areas_are_drafted_from_codeowners_and_read_back_as_areas`。

2026-12-27 在 macOS 上，`rust/tests/owners.rs` 在独立的临时主目录里运行构建好的程序，覆盖 #258 的四条验收：
删除区域、改负责人或改 glob 时旧区域继续有效并产生一条合约请求；新增区域立即生效、不产生请求；
空格、只写 `unknown`、或负责人一格为空时不通过并指出第几行哪一列，`unknown: ask finance` 算填了；
标题下写列表不算对照表；没有声明区域的项目不出现 `owners` 项。单元测试
`every_open_owner_map_cell_is_named_with_its_row_and_a_bare_unknown_is_open`、
`every_change_to_an_area_or_its_removal_keeps_the_old_one_and_asks_once` 和
`a_project_without_areas_keeps_no_owners_term_and_is_asked_nothing` 在进程内覆盖同样的规则。

本仓库现在声明了两个区域：`core` 和 `desktop`。在临时克隆里重放 [PR #295](https://github.com/Danceiny/harness/pull/295)
的改动，它同时涉及两者，构建好的程序拒绝收尾并指出了双方。最近 60 次合并中有 2 次跨越这两个区域。
如果再给实验目录设一个区域，会变成 12 次，其中大多是误报，所以没有设。

### 说明不了什么

这里两个区域由同一个人负责，所以只能说明闸门会触发，说明不了它对两个团队有帮助。对照表写得对，也不代表双方已经谈妥。

## 待决问题

- 跨负责人时，是否还要求已经向对方发出请求？建议不要。对照表已写明决定人，A10 也已经要求请求必须发出。
