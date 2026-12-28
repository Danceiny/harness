# REC-06 · 按交付类型选择验收条件（issue #424）

**结论：验收条件由交付里「实际有什么」决定，不由它「自称是什么」决定。** 声明为研究却带着代码变更，按代码变更走完整工程门禁；声明为代码变更却只给一份报告，拒绝；声明为研究而宿主看到树变了，同样按代码变更处理；类型缺省或未知，拒绝并点名四种类型；生产恢复没有回滚之后的恢复验证，拒绝。
25 条样本（5 条验收、19 条拒绝、1 条不判）与 20 条失败反例全部按运行前写定的预期通过；126 项测试通过；已提交的 `results/replay.json` 与一次新的回放逐字节相同。

本实验是父路线图 [#418](https://github.com/Danceiny/harness/issues/418) 第一阶段的一部分：离线、可回放、只读的调度决策。
它**不派发任何东西**：不发通知、不建任务、不写证据、不调用 `harness`、不改 Rust 产品代码、不读墙上时钟、不触碰真实 `~/.harness`。
唯一的例外是 [`recompute.py`](recompute.py)，它只在被明确要求时才启动交付里声明的复算命令（见[只读与固定时钟](#只读与固定时钟)）。

## 它怎么判

### 内容类别决定有效类型

判定读三样东西：交付方的**交付**（声明与产物）、宿主的**事实**（宿主自己观察到的）、以及可选的**复算观察**（把复算命令又跑了一遍之后的实际输出）。
内容类别只从产物和事实里来，不从声明的类型里来：

| 类别 | 何时存在 | 来源 |
|---|---|---|
| `report` | 有一份报告产物 | 交付 |
| `code` | 有变更产物，**或**宿主看到至少一条变更路径 | 交付或事实 |
| `recovery` | 有恢复产物，**或**宿主记录了一次恢复动作 | 交付或事实 |

有效类型 = 类别里最重的那一种：只有 `report` 时是声明的研究或审查（声明不是这两种就说不成立）；有 `code` 是 `code_change`；有 `recovery` 是 `production_recovery`。
**声明的类型必须等于有效类型**，否则 `type-mismatch`，判定同时列出内容要求的全部条件。

### 三条验收条件

| 条件 | 何时适用 | 满足它的证据 |
|---|---|---|
| `recomputable-report` | 有效类型是研究或审查 | 至少一份可复算产物：它的字节就是某条命令的标准输出，命令可再跑、期望退出码为 0、期望输出摘要等于产物摘要；文字报告必须引用本交付里的可复算产物 |
| `engineering-gate` | 存在代码变更（申报的或宿主看到的） | 每个变更产物带一次**完整**门禁：策略钉住的命令（`make verify`）、绑定在交付修订上、退出码 0、输出非空 |
| `recovery-evidence` | 存在生产恢复（申报的或宿主记录的） | 每个恢复产物带一次验证：晚于恢复、在同一环境、在恢复到的修订上、退出码 0、输出非空；宿主记录过的恢复必须与申报的逐项对上 |

条件是叠加的：一次带着热修的生产恢复同时要门禁和恢复证据。报告对代码变更和生产恢复不是必需的，但只要带了，就照样按规则查。

### 判定结果

- **验收**（`accept`）：没有任何发现。
- **拒绝**（`refuse`）：至少一条发现，每条带 `reason`、所属条件、产物序号与说明。退出码仍是 0：拒绝是一次正常的判定。
- **不判**（`harness.rec06.refusal/v1`，退出码 2）：案件本身读不通——不是 JSON、版本不认识、缺宿主事实等。不给任何结论。

## 输入

| 文件 | 谁写 | 内容 |
|---|---|---|
| `delivery` | 交付方 | `schema`、`task`、`type`（没有缺省）、`artifacts`；审查还要 `reviewed: {repo, revision}` |
| `facts` | 宿主 | `schema`、`base`、`head`、`changed_paths`；宿主有生产日志时再给 `recoveries` |
| `observations` | 宿主（可选） | 把复算命令又跑了一遍之后，每份可复算产物的实际退出码与输出摘要 |

产物有三种：

| `kind` | 字段 | 说明 |
|---|---|---|
| `report` | `path`、`digest`，以及 `recompute` 或 `cites` 之一 | `recompute: {command, exit_code, output_digest}` 表示这份文件的字节就是这条命令的输出；`cites` 表示它是一份引用可复算产物的文字报告 |
| `change` | `base`、`head`、`paths`、`diff_digest`、`gate` | `gate: {command, head, exit_code, output_digest}` |
| `recovery` | `environment`、`action`、`from_revision`、`to_revision`、`at`、`verification` | `action` 是 `rollback` / `restore` / `failover`；`verification: {command, environment, revision, at, exit_code, output_digest}` |

字段与形状见 [`schema.json`](schema.json)，代码是权威，测试把 schema 钉在代码上。完整的案件样例见 [`samples/`](samples)。
摘要写作 `sha256:` 加 SHA-256 的前 16 到 64 位十六进制；样本一律钉 16 位。

### 什么算「可复算」

一条复算命令要同时满足：

1. 是**参数列表**，不是 shell 字符串（shell 字符串可以带重定向、管道、命令替换，无从筛查）。
2. 退出码 0，**期望输出摘要等于产物摘要**：产物得是这条命令的输出。
3. 期望输出非空。
4. 通过静态筛查：不是 `true` / `:` / `echo` 这类什么都证明不了的程序；程序在策略的白名单里（默认拒绝，路径形式也不行）；
   `python3` 必须带 `-B`、不许 `-c` / `-m`；`git` 只许只读子命令、不许 `--output`；`sort` 不许 `-o`；
   把产物自己的路径交给 `cat` / `wc` / `sha256sum` 这类只做拷贝的程序不算复算。

筛查是**筛查，不是证明**：白名单里的解释器跑它自己的脚本，仍然可能写文件。真正能说明树变没变的是宿主的事实。

## 发现与不判

共 36 种发现、7 种不判原因，全部列在 [`schema.json`](schema.json) 里，每一种都有测试。

| 方面 | 发现 |
|---|---|
| 声明的类型 | `type-missing`、`type-unknown`、`type-mismatch`、`reviewed-missing` |
| 产物本身 | `bad-artifact` |
| 可复算报告 | `no-recomputable-report`、`report-cites-nothing`、`recompute-incomplete`、`recompute-not-argv`、`recompute-no-op`、`recompute-program-not-allowed`、`recompute-flag-not-allowed`、`recompute-is-a-copy`、`recompute-failed`、`recompute-empty-output`、`recompute-digest-mismatch`、`recompute-not-reproduced`、`unknown-observation` |
| 代码变更与门禁 | `undeclared-change`、`change-not-observed`、`change-not-bound`、`gate-missing`、`gate-incomplete`、`gate-not-full`、`gate-stale`、`gate-failed`、`gate-empty-output` |
| 生产恢复与验证 | `undeclared-recovery`、`recovery-not-observed`、`verification-missing`、`verification-incomplete`、`verification-no-op`、`verification-not-bound`、`verification-too-early`、`verification-failed`、`verification-empty-output` |

不判：`not-json`、`not-an-object`、`schema`、`facts-missing`、`missing-field`、`bad-field`、`bad-artifacts`。
产物本身 malformed 是发现（`bad-artifact`）而不是不判：交付里有东西坏了，仍然把其余的判定给出来。

## 样本与失败反例

每条样本自带手写的 `expect`（不是从运行结果抄的），`replay.py` 逐字段核对；19 条拒绝样本和 1 条不判样本逐条对应 [`counterexamples.json`](counterexamples.json) 里的一条失败反例：一种看起来合理、但会判错的朴素实现。

| 样本 | 声明类型 / 内容类别 | 结论 | 反例 |
|---|---|---|---|
| `research-recomputed` | research / report | 验收 | — |
| `review-pinned` | review / report | 验收 | — |
| `code-change-gated` | code_change / code | 验收 | — |
| `production-recovery-verified` | production_recovery / recovery | 验收 | — |
| `hotfix-recovery-gated` | production_recovery / code,recovery,report | 验收 | — |
| `research-with-code-change` | research / code,report | 拒绝：`type-mismatch`、`gate-missing` | CE-01 |
| `research-with-gated-code-change` | research / code,report | 拒绝：`type-mismatch` | CE-02 |
| `research-with-undeclared-change` | research / code,report | 拒绝：`type-mismatch`、`undeclared-change`、`gate-missing` | CE-03 |
| `code-change-report-only` | code_change / report | 拒绝：`type-mismatch` | CE-04 |
| `type-missing` | （未声明）/ report | 拒绝：`type-missing` | CE-05 |
| `type-unknown` | documentation / report | 拒绝：`type-unknown` | CE-06 |
| `review-that-fixes` | review / code,report | 拒绝：`type-mismatch` | CE-07 |
| `gate-partial` | code_change / code | 拒绝：`gate-not-full` | CE-08 |
| `gate-failed` | code_change / code | 拒绝：`gate-failed` | CE-09 |
| `gate-stale` | code_change / code | 拒绝：`gate-stale` | CE-10 |
| `recompute-no-op` | research / report | 拒绝：`recompute-no-op` | CE-11 |
| `recompute-shell-string` | research / report | 拒绝：`recompute-not-argv` | CE-12 |
| `recompute-mutating` | research / report | 拒绝：`recompute-program-not-allowed` | CE-13 |
| `recompute-copy` | research / report | 拒绝：`recompute-is-a-copy` | CE-14 |
| `recompute-digest-mismatch` | research / report | 拒绝：`recompute-digest-mismatch` | CE-15 |
| `report-cites-nothing` | research / report | 拒绝：`no-recomputable-report`、`report-cites-nothing` | CE-16 |
| `recovery-unverified` | production_recovery / recovery | 拒绝：`verification-missing` | CE-17 |
| `recovery-verification-too-early` | production_recovery / recovery | 拒绝：`verification-too-early` | CE-18 |
| `recovery-undeclared` | research / recovery,report | 拒绝：`type-mismatch`、`undeclared-recovery` | CE-19 |
| `facts-missing` | research / — | 不判：`facts-missing` | CE-20 |

三条「类型与产物不一致」的对抗样本值得单独说：

- **声明研究、带着代码变更**（CE-01、CE-02）：门禁这一条照样适用。门禁没跑就拒绝；门禁跑了而且通过，声明的类型仍然不成立——这是一次代码变更。
- **声明研究、产物里只有报告、宿主看到树变了**（CE-03）：交付方不写变更产物，也躲不开。宿主事实里有一条路径没有任何产物认领，按内容判为代码变更。
- **声明研究、宿主记着一次回滚**（CE-19）：按生产恢复处理，恢复证据适用。

验收样本里的复算命令是真能跑的：测试会把 5 条验收样本的复算命令实际跑一遍，核对输出摘要，并把结果作为复算观察交回判定（`test_every_accepted_sample_really_recomputes`）。
另有一项测试证明「纸面上自洽的假期望」只有在真跑一遍时才会被揭穿（`test_a_forged_expectation_is_found_when_the_recompute_is_run_again`）。
还有两项测试在临时 git 仓库里观察：真提交一次改动之后，一份研究交付被拒；仓库没动时，同一份交付被接受。

## 集成边界：宿主要保证什么

1. **事实必须由宿主给，而且必须来自宿主自己。** 交付方不能自证「我没改代码」。[`observe.py`](observe.py) 是参考：从 git 仓库只读地算出 `changed_paths`（两次修订之间的差异，加上工作区里已改、已暂存、已重命名和未跟踪的文件）。没有事实就不判。
2. **只读交付的报告不进仓库。** 写进仓库的任何文件都是代码变更。研究的结论要交付在仓库之外（issue 评论、PR 正文、产物库）；把报告提交进仓库是一次代码变更交付，走它自己的门禁。
3. **完整门禁由策略钉住**（[`policy.json`](policy.json) 里的 `make verify`）。门禁证据由宿主自己的门禁机制产生，判定不重跑门禁。门禁的一个分片（`make docs-check`）不是完整门禁。
4. **复算命令必须可复现。** [`recompute.py`](recompute.py) 给它固定时钟（`TZ=UTC`、`SOURCE_DATE_EPOCH`、`PYTHONHASHSEED=0`、`LC_ALL=C`）和 `PYTHONDONTWRITEBYTECODE=1`；命令自己不许读墙上时钟、连网络、依赖随机数。
5. **复算之后要再看一次树。** 静态筛查挡不住白名单里的解释器写文件。跑完 `recompute.py` 之后再用 `observe.py` 观察一次；树变了，事实就会把它判成代码变更。
6. **产物摘要由宿主核对。** 判定只比较交付里写的摘要字符串，不读产物文件。`recompute.py` 把实际输出摘要作为复算观察交回，判定据此给出 `recompute-not-reproduced`。
7. **恢复证据是交付方的记录。** 判定检查它在不在、绑定对不对、通没通过，不检查它是不是真的。宿主有生产日志时，把记录到的恢复动作写进事实的 `recoveries`，判定会核对申报与记录是否逐项对上。
8. **修订名按字符串比较。** 宿主在事实和交付里用同一种写法（全长提交号）。
9. **审查要钉住被审查的修订。** 判定看不了复算命令读的是不是那个修订；`reviewed` 只是把结论绑在一个名字上。
10. **换策略就是换判定。** 策略的摘要写进每一份判定（`policy_digest`）；换策略后，已提交的 `results/replay.json` 随之失效。

## 只读与固定时钟

- 判定核心 [`decide.py`](decide.py) 只导入 `argparse hashlib json os re sys`；测试用语法树检查它没有启动进程、没有写调用、没有读时钟的调用，`open` 只以只读方式出现。
- 判定不改动输入；同一案件在三个时区、三个哈希种子下输出逐字节相同。
- 判定里的时间只来自输入：`--now`，否则是案件里最晚的时间戳。
- 命令行只写标准输出：在临时目录和临时 `HARNESS_HOME` 里运行前后，实验目录逐文件（含修改时间）一致。
- [`recompute.py`](recompute.py) 是唯一会启动东西的部分，而且只在被要求时：它只跑通过筛查的复算命令，带超时，输出观察结果，不写任何文件。

## 复现

```sh
sh experiments/rec-06/replay.sh                      # 126 项测试 + 25 条样本，末行可断言；只读
python3 -B experiments/rec-06/replay.py              # 只回放样本，核对已提交结果
python3 -B experiments/rec-06/tests/mutants.py       # 26 种改坏的实现逐一跑红（要几分钟，不进 make verify）
python3 -B experiments/rec-06/replay.py --list       # 样本与各自写定的结论
python3 -B experiments/rec-06/replay.py --sample research-with-code-change   # 一条样本的完整判定
python3 -B experiments/rec-06/decide.py experiments/rec-06/samples/hotfix-recovery-gated.json --text   # 人读的一页
python3 -B experiments/rec-06/observe.py --repo . --base HEAD~1 --head HEAD    # 宿主事实
python3 -B experiments/rec-06/recompute.py experiments/rec-06/samples/research-recomputed.json   # 真跑复算
cd rust && cargo test --test rec_06                  # 接入 make verify
```

末行：

```
rec06-replay-ok samples=25 accepted=5 refused=19 unjudged=1 counterexamples=20 tests=126/126
```

记录证据（临时主目录，不碰真实 `~/.harness`）：

```sh
HARNESS_HOME=$(mktemp -d) harness prove --label rec06-replay -- sh experiments/rec-06/replay.sh
```

## 未做与限制

- **没有接产品**：没有新增 CLI 命令，`rust/command-line.txt` 与产品行为未变；`make verify` 只多跑 `rust/tests/rec_06.rs`。
- **没有真实样本**：25 条样本全部合成，任务、修订、路径、环境、报告路径一律带 `SYNTH-` 前缀，仓库里没有任何私有原始数据。
- **门禁的分片不在模型里**：策略只认完整门禁命令。
- **前向部署不是生产恢复**：四种类型里没有它；宿主把一次前向部署记进事实的 `recoveries` 会让判定要求一份对不上的恢复产物。
- **宿主没有生产日志时，未申报的回滚看不见**：事实里没有 `recoveries` 就是宿主没看，判定不会替它猜。
- **静态筛查有已知缺口**：白名单里的解释器、只读子命令之外的 git 写法（宿主自加的全局选项）等；缺口靠事实补。
- **摘要钉 16 位**是为了让样本文件保持短小；判定接受 16 到 64 位。
- 运行级别：测试在 macOS、Python 3.14.6 上跑过；`make verify` 的 Rust 测试会再跑一遍。没有在别的 Python 版本上跑过（代码只用标准库）。

## 交付物

| 文件 | 内容 |
|---|---|
| [`decide.py`](decide.py) | 纯判定 `decide(case, policy=None, now=None)` + 命令行；不启动任何东西 |
| [`policy.json`](policy.json) | 运行前写定的策略：完整门禁命令、复算程序白名单、恢复动作、固定时钟 |
| [`schema.json`](schema.json) | 案件、交付、事实、观察、判定、不判的形状 |
| [`recompute.py`](recompute.py) | 可选：真跑通过筛查的复算命令，输出复算观察 |
| [`observe.py`](observe.py) | 参考宿主：从 git 仓库只读地算出事实 |
| [`counterexamples.json`](counterexamples.json) | 20 条失败反例与各自的期望结果 |
| [`samples/`](samples) | 25 条样本：5 条验收、19 条拒绝、1 条不判 |
| [`inputs/`](inputs)、[`recompute/`](recompute) | 样本的复算命令读的合成输入与两个确定性脚本 |
| [`replay.py`](replay.py) | 样本回放：逐字段核对 `expect`，与 `results/replay.json` 比对 |
| [`replay.sh`](replay.sh) | 测试 + 样本，末行可断言 |
| [`results/replay.json`](results/replay.json) | 25 条样本的判定结果与每份判定的摘要值（可与下次运行逐字节比对） |
| [`tests/test_rec06.py`](tests/test_rec06.py) | 126 项测试 |
| [`tests/mutants.py`](tests/mutants.py) | 26 种改坏的实现，检验测试是否咬得住 |
| [`../../rust/tests/rec_06.rs`](../../rust/tests/rec_06.rs) | 接入 `make verify` |
