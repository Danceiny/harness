# M11 · 递归自我改进

[English](M11-recursive-self-improvement.md)

| | |
|---|---|
| 状态 | **已建成** |
| 版本 | 0.2（循环），0.5（把 golden 语料作为测量之一） |
| 跟踪 | [#259](https://github.com/Danceiny/harness/issues/259)，路线图 [#14](https://github.com/Danceiny/harness/issues/14) |
| 核对基准 | `0491cb0`，2026-12-24 |

**从发现信号到保留检查，这条循环已经跑通：没有测量、没有人批准，什么都不会留下。改 harness 自身时，
由复验方用基线提交的 golden 语料回放，而不是靠作者的测试运行。** 语料里录了 527 个用例，记录程序实际输出什么；
`harness rsi reverify` 把它们全部对候选二进制回放，候选没有声明的变化一律拒绝。

## 需求与范围

同一个停滞、失败或纠正再次出现时，harness 把它变成对工具或检查的改动建议。改动要用它出现之前的记录来测量，再由人决定保留还是回退。

不在范围内：编写改动本身（由 Agent 或外部优化器完成）；把误判归因到规则版本
（[#157](https://github.com/Danceiny/harness/issues/157)、[#158](https://github.com/Danceiny/harness/issues/158)）。

## 设计

### 现在怎么工作

- **感知。** `harness evolve list` 不调用模型，读取四类信号：手工修复、因同一项被拒两次的停止、听到两次的纠正、被退回的断言。
  `harness evolve queue` 把它们和上游版本变化一起排序。记录支撑不了的估计写 `unknown`。
- **验证。** `harness evolve replay` 在临时工作树里，分别对失败和通过那次运行的提交执行检查。`--quiet` 再加几个检查应当保持安静的提交。
  `harness evolve settle` 在本机测量手工修复，顺序是检查、修复、再检查、再修复。
- **保留或回退。** `harness evolve keep` 会重新测量，拒绝没有验证通过的检查，然后提交申请等人批准。保留合约检查时，
  必须至少有一个检查应当保持安静的 `--quiet` 提交，或用 `--no-quiet "<原因>"` 说明为什么没有；这个原因会随保留一起记入 journal。
  `harness evolve revert` 记住对应的证据，同一信号不会再提一次。
- **修改 harness 源码**要以候选的形式提交。`harness rsi reverify` 构建新旧两个程序，在隐藏用例上对跑，结论是接受、拒绝或证据不足。
  它还会从基线提交导出 `rust/tests/golden/` 语料（用 `git archive` 从 `source.base_sha` 导出，绝不读候选的副本），
  对候选二进制（或用 `--candidate-bin` 指定的外部程序）回放每个用例。候选在 `source.expected_changes`（用例 id 或 glob）里
  声明预期会变的用例：变了却没声明、声明了却没变，都判拒绝并列出用例 id；有用例没跑到，结论是证据不足；
  全部对上，判定仍由测量决定。候选不能改 `rust/tests/**`，所以改不了语料。

### 目标方案

```text
源码候选 -> 构建新旧两个程序 -> 隐藏用例
                          -> 基线提交里的 golden 语料
```

1. 语料、录制结果和“有意的差异”清单都取自基线提交，不用候选自带的版本。
2. 候选要写明打算改变哪些用例。写了却没变，或者变了却没写，都判为拒绝，并打印用例 id。
3. 报告列出这些数：未变、按声明改变、未声明却改变、声明了却没变、没跑到。只要有用例没跑到，结论就是证据不足，不能是接受。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 把语料放进 `harness rsi reverify` | 依赖候选分支自己跑 `make verify` | 那是作者自己跑的，还可能重录结果。复验应当由别人负责 |
| 只用于对 harness 自身的改动 | 每保留一项检查都回放语料 | 语料描述的是本程序。其他仓库的检查用 `--quiet` 提交就能达到同样目的 |
| 按用例 id 声明预期变化 | 看起来合理的差异就放行 | 没人细看的差异，正是回归被录成正确结果的途径 |

### 失效情形

- **候选重录语料。** 受保护路径会拒绝。即便绕过去，用的也是基线版本。
- **语料太慢。** 它的 README 写的是约八分钟。放在便宜的筛查之后，每个候选只跑一次，不随重复测量反复跑。
- **用例本身不稳定。** 会挡住所有候选。先用基线程序跑一遍，在基线上就失败的用例标为不可用。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 信号、回放、保留、回退 | [mod.rs](../../rust/src/evolve/mod.rs) | `candidates`、`replay`、`settle`、`keep`、`revert` |
| 排序队列 | [queue.rs](../../rust/src/evolve/queue.rs) | `Estimate`、`build_queue`、`reject`、`review` |
| 保留检查前的批准 | [evolve.rs](../../rust/src/commands/evolve.rs) | `KEEP_RULE`、`cmd_evolve_keep`、`gate_task_for_keep` |
| 源码候选与受保护路径 | [rsi.rs](../../rust/src/rsi.rs) | `validate_source`、`default_round`、`round_at_base` |
| 独立复验 | [rsi_reverify.rs](../../rust/src/rsi_reverify.rs) | `reverify`、`screen_candidate`、`proposer_summary` |
| 是什么撑住判定 | [rsi_reverify.rs](../../rust/src/rsi_reverify.rs) | `backing`、`Binding`、`accepted_report` |
| 是哪一种证据库撑住的 | [rsi_reverify.rs](../../rust/src/rsi_reverify.rs) | `Store`、`measure_store`、`probe_write` |
| 语料引擎（库） | [golden.rs](../../rust/src/golden.rs) | `replay_corpus`、`replay_corpus_with`、`CaseStatus`、`CorpusRun` |
| 语料测试垫片 | [support/mod.rs](../../rust/tests/support/mod.rs)、[golden.rs](../../rust/tests/golden.rs) | `run_case`、`record_in` |
| 复验里的语料回放 | [rsi_reverify.rs](../../rust/src/rsi_reverify.rs) | `export_base_golden`、`replay_golden`、`apply_golden`、`CorpusReport` |
| 声明预期变化 | [rsi.rs](../../rust/src/rsi.rs) | `expected_changes`、`Source` |
| 保留检查的安静提交 | [evolve/mod.rs](../../rust/src/evolve/mod.rs) | `quiet_requirement`、`keep_with_quiet_note` |

### 剩余工作

三项都已落地：语料能对外部指定的程序运行（`--candidate-bin`，或从候选树构建的候选二进制）；基线提交的语料和
`source.expected_changes` 已纳入 `rsi reverify`；`evolve keep` 在没有 `--quiet` 提交时要求 `--no-quiet` 说明原因。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 放过未声明的变化 | 被接受的候选中含未声明变化的个数 ÷ 全部被接受的候选 | 0 |
| 每个候选的语料覆盖率 | 实际跑到的用例 ÷ 已录制的 524 个 | 100%，否则不能接受 |
| 保留后误报的检查 | 30 天内被豁免或删除的检查 ÷ 全部保留的检查 | 不超过 10% |
| 增加的耗时 | 语料给一次复验增加的分钟数 | 不超过 15 |

### 用例

| 用例 | 预期 |
|---|---|
| 候选改了简报的一行，并声明了受影响的用例 | 语料步骤通过，最终仍由隐藏用例决定 |
| 同一个候选什么都没声明 | 拒绝，并列出用例 id |
| 候选改录制结果来迎合自己的输出 | 构建之前就拒绝 |
| 候选只改了一行注释 | 所有用例都不变 |
| 反例：检查在坏提交和好提交上都失败 | 验证不通过，什么都不保留 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`：按 `evolve`、`correct::`、`rsi` 筛出的 109 个单元测试通过，
`rsi_seeds`、`rsi_reverify`、`rsi_compare`、`rsi_013` 集成测试（共 29 个）也通过。

2026-12-24 在 Linux 上，基于 `e3bb7d7` 加上采用闸门：`make verify` 通过（56 个部分、1372 个单元测试，0 失败；含黄金语料与文档）。
`harness rsi adopt` 现在拒绝没有独立 `rsi reverify` accept（且绑定同一 base/candidate SHA 与 diff 哈希）的源码候选，
`rsi reverify` 会记录一次回退演示，演示失败即为一条 reject 理由；端到端串联（验证方报告 → 采用）在一个两次提交的玩具仓库上有测试，
尚未通过 `experiments/rsi-011/run.sh` 重跑。

2026-12-25 在 Linux 上，基于 `24f0c4d` 加上证据支撑的闸门：`make verify` 通过（58 个部分、1411 个单元测试，0 失败；含黄金语料与文档）。
采用闸门不再按报告自己的说法认定工作做过：`rsi reverify` 在每条记录下来的点运行上声明候选绑定，并公布该折的清单；
`rsi adopt` 对着验证者本人工程师主目录里的这些记录把判定重算一遍。十个单元测试与端到端玩具仓库覆盖了这些拒绝——
没有 coverage、证据 id 是编造的、折只测了一半、报告从另一个候选拷来、记录被改动过、换成另一个点的运行、
同一个点被测两次、一次运行跨重复复用、点不在折清单内、证据清单被塞多——
而真实的 `rsi reverify` 输出仍能端到端地通过二进制完成采用。尚未通过 `experiments/rsi-011/run.sh` 重跑，
也没有在一个提案方确实写不了的验证者上试过。

2026-12-25 在 Linux 上，基于 `7a4cead` 加上证据库测量：`make verify` 通过（63 个部分、1458 个单元测试，0 失败；
含黄金语料与文档）。`tests/installer.sh` 与 macOS 那一条腿没有跑，也没有把任何 CI 结果算进来。上面那道闸门被证明
可以在背后根本没有复验的情况下满足——以验证者身份（`HARNESS_ENGINEER=owl`，在一台机器上这就够了）记录 8 次
`harness prove`，再手写一份 `accept`，它的每一行要求都通过——所以 `rsi adopt` 现在会**测量**它读的那个证据库：
真的试着写一次，并在步骤、`--json` 和 journal 记录里说出读到的是哪一种。`--require-independent-store` 只接受本进程
写不了的证据库；`--store <工程师主目录>` 接受由运行闸门的一方交进来的证据库（构建产物，或保持只读的第二个主目录），
而报告依然无权指定它在哪。缺省仍然是门槛：可写的证据库照样采用，只是会说清自己是什么。四种证据库都真的建了出来，
并在降权到无特权用户后测量（[`experiments/rsi-011/store/`](../../experiments/rsi-011/store/README.md)）：一个可写
（开关下被拒）、一个只读的第二个工程师主目录、一个以只读方式解包的 CI 式构建产物（两者都采用），以及同一个产物解包到
可写目录（被拒）。拦不住什么同样是测出来的：提案方自己写完、事后连同上一层目录一起冻上的证据库会被采用——`chmod`
要的是所有权，不是写权限——闸门会同时打印该证据库属于它自己运行所用的那个用户。以 uid 0 运行时没有任何 mode 能挡住
写入，于是每个证据库都读作可写。仍未通过 `experiments/rsi-011/run.sh` 重跑。

2026-12-28 在 macOS 上，基于 `528a38f5` 加上本次改动：新增的 `rsi_reverify` 测试通过（沉默变化被接受；未声明的变化被拒并点名
`demo/hello`；声明了却没变被拒并点名 `demo/version`；用例没跑到判证据不足；`--candidate-bin` 指定的外部程序就是语料回放的对象），
`evolve` 单元测试和 golden 测试垫片也通过。本机没有跑完整的 `make verify`。

以往结果，各有局限：

- [RSI-011](../../experiments/rsi-011/README.md)，2026-12-21：复验接受了一个已知修复，拦下了三个人造反例，分别是硬编码、跳过验证、增加人的负担。
- [RSI-007](../../experiments/rsi-007/README.md)：在三个任务上做了一轮手册优化，没有得到值得采用的版本。
- [RSI-010](../../experiments/rsi-010/README.md)：证据不足以替换现有的选题方式，维持原样。

### 说明不了什么

RSI-011 的反例是为测试专门构造的，真实候选可能以别的方式出错。语料只能说明输出变了，说明不了变得好不好。
到目前为止，还没有实验证明保留下来的检查改善了之后的工作。
撑住判定的证据留在验证者本人、同一台机器上的主目录里，所以它把判定绑到了某人确实做过的工作上；
它没有把判定绑到一个谁也无法冒充的当事方上——谁能写那个主目录，谁就能在那里记录任何东西。
`--require-independent-store` 把这件事的代价从「设一个环境变量」抬到「写一个别人拥有的目录」，也就到此为止：一次写入
探测只回答给它的那些路径、只回答本进程、只回答此刻。它分不出构建落下的库和提案方落下后再冻上的库，对通往同一批字节的
另一条路（bind mount、符号链接、可恢复的备份、谎报权限的文件系统）什么也说不了，而对超级用户它把每个证据库都报作可写。
这里没有任何东西是信任锚；它是一道门槛，只是门槛的高度现在写在了记录里。

## 待决问题

- 每个候选都要跑完整语料，还是只跑改动涉及的部分？建议先跑完整语料，等实测耗时确实成问题再说。
