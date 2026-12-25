# M5 · 技术架构：领域、仓库、服务、集群

[English](M5-technical-architecture.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.4 |
| 跟踪 | [#186](https://github.com/Danceiny/harness/issues/186) |
| 核对基准 | `e9b8b17` 加上 #186 的改动，2026-12-24 |

**项目可以声明一条能自证的架构规则，由项目已有的工具来执行。** 规则要先在违规样例上失败、在正常样例上通过，才算数，
Agent 也没法悄悄放宽。harness 为认识的工具起草检查项，不自己写引用检查。需要审批的路径，仍然可以用 shell 绕过。

## 需求与范围

改动要遵守项目划定的边界：哪一层可以引用哪一层，哪张表由谁写，新增什么之前需要审批。有违规时，在工作结束之前就指出文件和规则。

不在范围内：目录归谁（[M4](M4-business-architecture.zh-CN.md)）；核心请求路径依赖什么（H7）；替项目选择架构。

## 设计

### 现在怎么工作

- `.harness/project.toml` 里的 `[[dod.item]]` 有一条命令和一组 `when` glob。任务开始以来改过匹配的文件就会运行，
  不通过就不能收尾。任何架构检查工具都能放进这条命令。
- 合约会记住已接受的检查项。删除或改写要问人，得到同意之前旧检查继续有效。
- 带 `path` glob 的 `[[auth.rule]]` 会在工具写入该路径（例如 `migrations/`）之前先问人。用 shell 命令改同一个文件则不会问。
- 技术架构手册讲了领域、仓库、服务、集群四层，以及新增实体的条件和一份数据只有一个写入方。有没有照做，没有检查。
- 带有 `path`、`bad`、`good` 的检查项是一条规则。`run` 里写 `{path}`，先在违规样例上运行，再在正常样例上运行，最后才检查代码。
  在前者上通过或在后者上失败，就是未经证明，该项不通过。
- `harness init` 和 `harness doctor` 能识别已配置的架构工具：import-linter、dependency-cruiser、go-arch-lint、deptrac、
  packwerk、ArchUnit。`harness bootstrap --boundaries` 打印对应的检查项。没有这类工具的仓库，前两者什么都不说。

### 目标方案

```toml
[[dod.item]]
id = "arch-domain"
text = "The domain does not import infrastructure"
run = "npx --no-install depcruise {path}"
path = "src/domain"
bad = "tests/architecture/bad"
good = "tests/architecture/good"
when = ["src/domain/**"]
```

1. **已实现：** 识别工具并起草检查项；用两个样例证明规则；指出规则和文件。
2. **路径规则在停止时也检查。** 受保护路径下的文件未经批准就变了，停止时拒绝，做法和现在的 `[core]` 一致。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 触发项目自己的工具 | 在 harness 里写引用检查 | 各语言解析引用的方式都不同，而且已有成熟工具 |
| 复用 `[[dod.item]]` | 新增 `[architecture]` 表 | 检查项的闸门、触发条件和防放宽保护都已可用 |
| 历史违规清单由工具保存 | 由 harness 保存一份基线 | 支持基线的工具做得更好，留一份清单就够了 |
| 数据规则先从 `migrations/` 审批做起 | 从代码里识别跨上下文写库 | 静态识别写表不可靠，在表结构处审批则很准确 |

### 失效情形

- **规则什么都没读到，所以通过。** 路径写错时，搜索类命令也会成功。违规样例就是用来发现这种情况的。
- **历史违规挡住新工作。** 规则先带着工具的基线上线，或只覆盖新路径。
- **规则没错，但这次确实是例外。** 由人批准一次规则变更，并留下记录。
- **本机没有安装该工具。** 命令失败并说明原因，不会悄悄跳过。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 项目检查项及触发条件 | [config.rs](../../rust/src/config.rs) | `ProjectItem`、`when` |
| 改动匹配时运行 | [tasks.rs](../../rust/src/tasks.rs) | `applies`、`evaluate` |
| 不能悄悄放宽 | [contract.rs](../../rust/src/contract.rs) | `weakenings`、`in_force` |
| 按路径审批 | [auth.rs](../../rust/src/auth.rs) | `on_path` |
| 识别工具，用两个样例证明规则 | [boundaries.rs](../../rust/src/boundaries.rs) | `tools`、`proven` |
| 方法 | [technical-architecture.md](../../rust/data/playbooks/technical-architecture.md) | `Entity gate`、`Blast radius` |

### 剩余工作

1. 停止时也检查受保护路径。完成标准：用 shell 改了表结构文件会被拒绝。
2. 用真实工具试一遍 go-arch-lint、deptrac、packwerk 和 ArchUnit 的草稿。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 已证明的规则 | 留有一次失败和一次通过记录的架构检查项 ÷ 全部架构检查项 | 100% |
| 漏网的违规 | 合并后才发现的、违反已声明规则的次数 | 0 |
| 误拦 | 评审认为拦错的次数 ÷ 全部拦截次数 | 不超过 10% |
| 增加的耗时 | 架构检查项给一次检查增加的秒数中位数 | 按项目公布 |

### 用例

| 用例 | 预期 |
|---|---|
| `domain/` 下的文件引用了基础设施层 | 检查项不通过，并显示文件和行 |
| 只改了文档 | 跳过，因为没有匹配的改动 |
| Agent 把检查命令改成 `true` | 旧命令继续有效，并产生一条请求 |
| 用写文件工具改 `migrations/` 下的文件 | 先问人 |
| 用 `sed -i` 改同一个文件 | 停止时拒绝。现在：放行 |
| 没有声明规则的仓库 | 不问，也不增加任何检查 |

### 已经跑过什么

2026-12-24 在 Linux 上单元测试通过，其中包括 `an_architecture_rule_proves_itself_and_names_the_file` 和
`a_rule_is_run_on_its_samples_first`。`rust/tests/architecture.rs` 在各自的样例上回放两个
[示例](../../examples/architecture/project.toml)（一个管分层，一个管谁能写表），以及本仓库自己的规则 `base-modules`。

在临时仓库里，构建好的程序跑了真实的 import-linter 和 dependency-cruiser。两条规则都完成了自证，在正常代码上通过，
违规时不通过，并指出引用方和被引用方的文件。两项检查一共用了 2.5 秒，每个工具各跑三次。

### 说明不了什么

临时仓库只有几个文件，所以大项目里的误拦率和增加的耗时仍然未知。示例只搜索文本，运行时拼出来的表名查不到。
规则通过，也说明不了没人声明过的边界是否守住了。

## 待决问题

- 看起来像架构规则、但没有样例的检查项，要不要标记？建议不要。新增检查应当保持低成本，只有写了样例的规则才声称自己已被证明。
