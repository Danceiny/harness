# M14 · 构建、测试和部署，学一次就够

[English](M14-learned-toolchain.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.3 |
| 跟踪 | [#262](https://github.com/Danceiny/harness/issues/262) |
| 核对基准 | `0491cb0`，2026-12-24 |

**同一个工具链失败在两次有记录的运行里出现，就生成一条 `[[toolchain]]` 声明，不必等谁先手工修好机器；
停止闸门只接受写明那两次运行的交代。** 用固定规则从有记录的运行输出里认出命令找不到，以及工具链自己报告
版本过低。出现两次就在 `harness evolve list` 里成为候选，保留下来是声明，从不安装。手工修复仍从「先失败、
后来通过」的两次运行里学；只碰一下清单的时间戳不再放行。

## 需求与范围

一个仓库怎么构建、测试和部署，弄清一次就固定成能运行的东西。下一个会话、同事或 CI，只要有 shell 就能用。

不在范围内：执行构建。harness 生成脚本，调用仓库自己的工具。它不是构建系统，也不会自己安装任何东西。

## 设计

### 现在怎么工作

- `harness bootstrap --write` 读取 `go.mod`、`Cargo.toml`、`package.json`、Makefile 等文件，写出 `.harness/tools.toml`，
  内容是工具链及版本，加一个 `test` 步骤。它不会提出 `setup`、`build`、`deploy` 步骤，这些要手工补。
- 根据这份清单，为每个步骤生成一个纯 `sh` 脚本和一份技能，另有检查工具链的 `check` 脚本和 README。
  生成的文件被手工改过，`harness tool check` 会指出来。
- 有记录的命令先失败、后来在同一提交上通过，说明变的是机器，不是代码。停止闸门会拒绝结束回合，直到这次修复有交代。
- 算数的交代：`harness tool learn` 写入一个步骤并注明两次运行；`harness tool note` 说明其实是代码的问题；
  `harness tool change` 记录一次工具改动并写明那两次运行。只碰工具文件而不写明两次运行，不算交代。
- 失败运行的输出会被读来查找缺少的工具链：shell 自己的 `command not found`（退出码 127），或者工具链自己报告
  版本过低（go、rustc、node、pip，以及通用的「requires X N or newer」）。测试报告某个文件找不到不算。
- 同一个问题在两次有记录的运行里出现，就在 `harness evolve list` 和调研队列里成为候选，写明工具链名称、输出里
  给出的版本约束和两次运行的 id。保留它（`harness evolve keep`，先经过人的同意）会写入带 `learned_from` 的
  `[[toolchain]]` 条目；`harness evolve revert` 放下它，同样的证据不会再提出。声明之后，简报和 `harness doctor`
  会提前说明这台机器缺什么。
- 只看得到用 `harness prove` 或 `harness verify` 记录的运行。

### 目标方案

1. **读失败的运行。** 用一小组固定规则，识别命令找不到（退出码 127），以及工具链自己报告版本过低。
   同一个问题在两次有记录的运行里出现，就在 `harness evolve list` 里成为候选，写明工具链名称、输出里给出的版本和
   两次运行的 id。**已建成。**
2. **建议声明，不负责安装。** 候选是一条 `[[toolchain]]`。之后简报和 `harness doctor` 会提前说明这台机器缺什么，
   不用等下一个会话撞上。**已建成。**
3. **收紧第三种交代。** 改动必须写明两次运行中的那一次，才算数。**已建成。**

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 用固定规则识别少数明确的失败 | 让模型读日志 | 结果会写成所有会话都信任的文件，必须每次一致 |
| 只声明需要什么 | 直接安装 | 怎么装取决于机器，而且可能不好撤销 |
| 出现两次才提出 | 立即提出 | 只出现一次的“找不到”，多半是打错字 |
| 复用 [M11](M11-recursive-self-improvement.zh-CN.md) 的候选 | 另建清单 | 测量、批准和回退都是现成的 |
| 工具改动连同两次运行一起记录 | 只要写过工具文件就算 | 时间戳动了，说明不了改了什么、为什么改 |

### 失效情形

- **命令本来就该失败**，例如测试“缺少程序时提示是否清楚”。人把候选回退后，同样的证据不会再提出它。
- **日志里的“找不到”说的是文件。** 规则只匹配 shell 对所运行命令给出的那句报错，或 harness 自己写下的、点名程序的
  “cannot start”那一行。
- **学到的步骤是错的。** 步骤先跑自己的检查，机器已就绪就跳过。保留之前，`harness evolve settle` 会把检查和修复各跑两遍。
- **只碰了一下清单。** `harness tool change` 记录它回答的文件；文件在失败运行之后没有写过，就不算交代。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 清单、检测、简报里的一行 | [tools.rs](../../rust/src/tools.rs) | `Manifest`、`toolchains_in`、`propose`、`environment_problems`、`line` |
| 手工修复及其交代 | [tools.rs](../../rust/src/tools.rs) | `hand_fixes`、`learn`、`note`、`change`、`tool_change_answers`、`problems` |
| 从运行里读出的工具链失败 | [tools.rs](../../rust/src/tools.rs) | `Finding`、`finding_in`、`toolchain_failures`、`ToolchainCandidate`、`toolchain_candidates`、`declare` |
| 脚本、技能、README | [toolgen.rs](../../rust/src/toolgen.rs) | `step_script`、`check_script`、`skill_text`、`drift` |
| 找出测试命令 | [bootstrap.rs](../../rust/src/bootstrap.rs) | `detect_gate`、`make_targets` |
| 拒绝停止 | [hooks.rs](../../rust/src/hooks.rs) | `crate::tools::problems` |
| 把手工修复和工具链当作信号 | [mod.rs](../../rust/src/evolve/mod.rs) | `Kind`、`Candidate`、`candidates`、`keep`、`revert` |
| 工具命令入口 | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_tool_declare`、`cmd_tool_change` |
| 保留与回退工具链候选 | [evolve.rs](../../rust/src/commands/evolve.rs) | `cmd_evolve_keep`、`cmd_evolve_revert` |

### 剩余工作

1. 失败规则只覆盖 `finding_in` 里列出的那些报错；能认出多少真实失败还没有测量。
2. 没有任何有记录的运行承载的工具链失败，依旧看不到，与之前一样。
3. 本仓库在 `.harness/tools.toml` 里声明了工具链，CI 运行生成的 `check` 脚本；闸门是否改用生成的 `test` 脚本而不是
   `make verify`，仍待决定。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 第二次出现时已学会 | 出现过两次、且已有声明或已回退的工具链失败 ÷ 全部出现过两次的 | 不低于 90% |
| 提错的候选 | 因不是工具链问题而回退的候选 ÷ 全部候选 | 不超过 20% |
| 重复付出代价 | 遇到清单里已写明的失败的会话 ÷ 该仓库的全部会话 | 逐月下降 |

### 用例

| 用例 | 预期 |
|---|---|
| 两次有记录的运行都报 `protoc: not found`，没人去修 | 出现一个候选，写明 `protoc` 和两次运行；保留它只声明 `[[toolchain]]`，从不安装 |
| 两次有记录的运行都报版本过低（`go: go.mod requires go >= 1.27 (running go 1.20.14)`） | 出现一个候选，带 `need = ">=1.27"` 和正在使用的版本 |
| 回退工具链候选 | 同样的证据不再提出 |
| 命令失败，装好工具后在同一提交上通过 | 学进工具、记录改动或写明原因之前，回合不能结束 |
| 在此之后，只改了清单的时间戳 | 仍然拒绝 |
| `harness tool change --failed … --passed …` 点名的文件在失败运行之后写过 | 接受；闸门得到交代 |
| 手工改了生成的脚本 | `harness tool check` 指出文件并以 2 退出 |
| 反例：测试失败，改代码并提交后测试通过 | 不算手工修复，不追问 |
| 反例：测试输出里写着 `fixture.json: not found` | 不算工具链失败 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`，35 个单元测试（`tools::`、`toolgen`、`bootstrap`）通过。

2026-12-28 在 macOS（arm64）上，用 Rust 1.96.0：`tools::tests`、`evolve::tests` 与 `commands::evolve::tests`
单元测试通过，包含上面的新用例；生成的 `.harness/tools/check` 脚本在本仓库上跑绿（rustc 1.96.0、node 26.9.0、
python 3.12.14），`harness tool check` 报告没有漂移。

### 说明不了什么

固定规则只在测试写出的输出和本机工具的真实报错上跑过，在别处能认出多少真实失败仍未知。没有记录的运行失败了，
依旧看不到。生成的脚本还没有第二个人用过。

## 待决问题

- `harness bootstrap` 要不要根据锁文件提出 `setup`，例如 `npm ci`？建议提出，但以注释形式给出，因为执行它会改动机器。
