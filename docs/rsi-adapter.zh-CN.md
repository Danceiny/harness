# RSI 适配器

[English](rsi-adapter.md)

递归自我改进宿主（[Gear](https://github.com/rsi-gear/gear)、[Sage](https://github.com/ZHangZHengEric/Sage)、[RRSI](https://github.com/google-research/rrsi)、[RSIComposer](https://github.com/FreedomIntelligence/RSIComposer)、……）可以**提出**对工程师工作方式的改动。harness 仍然是**证据、授权、经济学适应度和什么被保留**的权威。

本页就是契约。Rust 接口：`harness::rsi`（候选）、`harness::rsi_seeds`（回放种子）和 `harness::rsi_reverify`（独立复验）。CLI：`harness rsi sample|check|adopt|pr|rollback|seeds|reverify`。

## RSI 宿主可以改什么

| 允许的目标 | 示例 | 接受后的路径 |
|---|---|---|
| 手册 / 技能文本 | data/playbooks 下的方法页 | owner 决策请示 → 人工编辑 |
| 工具笔记 / 生成的工具 | `tools.toml`、M14 产物 | owner 决策请示 → `tool note` / 生成 |
| 完成标准检查提案 | 带回放证据的新检查 id | 指示 `harness evolve` replay/keep |
| 组织 pack / 技能草稿（0.5） | manifest 里的 `pack:<id>` 目标 | owner 决策 → 组织 pack 工作树 + `rev` 提升 |
| Hook 策略参数 | 绊线 standing、召回上限 | owner 决策请示 → 配置 diff |

## RSI 宿主绝不能做什么

- 没有 keep/revert 证据就把候选自动提升进活的工程师主目录。
- 绕过 `auth` 或改写长期授权。
- 把召回的 OpenViking / Mem0 文本当作已完成的完成标准项。
- 以双装第二个停止闸门的方式编辑 Agent 厂商设置（见[全景](integrations-landscape.zh-CN.md#同层同行共存--对照)）。
- 设置 `auto_adopt: true`——适配器会拒绝。

## 提交形态

一个候选是一个目录（通常是 git 工作树）加一个 manifest：

```json
{
  "schema": "harness.rsi.candidate/v0",
  "id": "cand_…",
  "host": "gear|sage|rrsi|rsicomposer|other",
  "hypothesis": "one sentence the host claims will improve the suite",
  "targets": ["playbook:intake", "tool:verify"],
  "bad_evidence": ["ev_…", "ev_…"],
  "good_evidence": ["ev_…"],
  "suite": "optional suite id or path",
  "diff_ref": "git commit or worktree path"
}
```

`rsi::validate_submission` 强制执行的规则：

1. `schema` 必须是 `harness.rsi.candidate/v0`。
2. `bad_evidence` 和 `good_evidence` 是**存在**于 `~/…/evidence/<project>/<day>/<id>/`（或旧式扁平 `*.json`）下的证据 id 的非空列表，或标记为 `external:…`。
3. `targets` 非空；每个条目点名 harness 认识的 kind（`playbook:`、`tool:`、`check:`、`config:`）。
4. 不得有 `auto_adopt: true` 字段——采用永远是单独的 harness 步骤。

## 源码候选（schema v1）

源码候选是在**独立 git 工作树**中提交的代码改动。它的 manifest 使用 `harness.rsi.candidate/v1`，绑定审阅者复现和撤销它所需的一切：

```json
{
  "schema": "harness.rsi.candidate/v1",
  "id": "cand_…",
  "host": "gear|sage|rrsi|rsicomposer|other",
  "hypothesis": "one sentence the host claims will improve the suite",
  "targets": ["source:src/calc.rs"],
  "bad_evidence": ["ev_…", "external:…"],
  "good_evidence": ["ev_…"],
  "suite": "optional suite id or path",
  "source": {
    "base_sha": "<40-hex commit>",
    "candidate_sha": "<40-hex commit; worktree HEAD>",
    "diff_sha256": "<64-hex sha256 of `git diff --binary --no-color --no-ext-diff --no-textconv <base> <candidate>`>",
    "allowed_paths": ["src/calc.rs", "docs/**"],
    "rollback": "how to undo this candidate (e.g. `git revert --no-edit <candidate_sha>`)",
    "worktree": "path to the independent worktree (relative to the manifest directory, or absolute)",
    "round": {"id": "round-1", "sha256": "<sha256 of the round descriptor bytes at base>"},
    "expected_changes": ["setup/whoami", "tasks-v1/*"]
  }
}
```

`source.expected_changes`（可选，默认为空）列出候选预期会变的 golden 语料用例——用例 id 或 glob（`*` 匹配一段路径，`**` 跨目录）。
`harness rsi reverify` 会用基线提交的语料核对：变了却没列、列了却没变、或列的名字对不上任何用例，都判为拒绝。

**轮次描述符**（`harness.rsi.round/v1`，默认 `.harness/rsi/round.json`，从 `base_sha` 提交读取——绝不从候选的副本读取）列出了该轮次中候选不得触碰的路径：`grader`（测试、CI、轮次文件自身）、`permissions`（授权、策略、hook、生成器）、`budget`（经济学、RSI）。`base_ref` 指定 base 分支（默认：仓库主工作树中签出的分支，否则 `main`）。`source.round` 可选（`id`、`sha256`，以及描述符位于 `.harness/rsi/round.json` 之外路径时的 `file`）；给出时必须与 base 上的描述符匹配。没有描述符的仓库获得 harness 的默认轮次（见规则 6）。

`rsi::validate_source` 强制执行的规则（适用于所有 `harness rsi check`、`adopt`、`pr`、`rollback`）：

1. 形态：非空的 `id`、`hypothesis`、`targets`（每个是 `source:`）、`bad_evidence`、`good_evidence`；证据 id 存在于工程师主目录下或是 `external:…`；`base_sha` 和 `candidate_sha` 是完整的 40 位十六进制 SHA；`diff_sha256` 是 64 位十六进制；`allowed_paths` 和 `rollback` 非空；未知的 `source` / `source.round` 字段被拒绝（候选不能重述轮次）。
2. 工作树：路径是仓库的**链接**工作树，而不是主检出；`HEAD` 等于 `candidate_sha`；除了 manifest 本身没有未提交的改动。
3. Diff：计算出的 `diff_sha256` 与 manifest 匹配。
4. 基线：`base_sha` 存在，是 `candidate_sha` 的祖先，且等于 `base_ref` 当前的顶端；base 上的轮次描述符与 manifest 绑定匹配。如果 `base_ref` 移动了、候选未包含它，或轮次变了，拒绝并说 `baseline drift`。
5. 范围：每个改动路径匹配 `allowed_paths`（glob，`**` 跨目录）。
6. 受保护路径：没有改动路径匹配 `round.grader`、`round.permissions` 或 `round.budget`，且轮次描述符自身不可更改。没有描述符时，适用 harness 自己的保护面（`rust/tests/**`、`tests/**`、`.github/**`、`rust/src/auth.rs`、`rust/src/rules.rs`、`rust/src/economics.rs`、`rust/src/rsi.rs`、策略和 hook）。
7. 不得有 `auto_adopt`、`auto_merge`、`auto_apply`、`auto_promote`、`adopt: true` 或 `merge: …`——在顶层、`source` 内或 `source.round` 内。采用和合并是人工步骤。

`harness rsi check <dir>` 验证候选并打印绑定（`ok <id> …` 加上 `source base=… candidate=… diff=… round=…` 行）。`harness rsi adopt <dir> --reverify <report.json>` 在聚焦任务上提交 owner 决策请示，附带绑定、验证方的 accept 和回滚指令；它以 `2` 退出，因为仍需人类决定。源码候选只有在存在一份与该绑定完全对应的独立复验 accept 报告时才能走到这道请示——见[采用闸门](#采用闸门rsi-011--rsi-004)。`check` 和 `adopt` 都不写 base 分支、不创建工作树、不合并。`--baseline` 应用与 v0 相同的经济学适应度门禁。

### 样例、PR 草稿与回滚演示

```sh
harness rsi sample /tmp/rsi-sample                 # generate a self-contained sample candidate
harness rsi check /tmp/rsi-sample                  # validate the binding, scope and round
cd /tmp/rsi-sample/repo                            # adopt runs inside a repository...
harness task new "Review the sample RSI candidate" # ...with a focused task to hang the ask on
harness rsi pr /tmp/rsi-sample --out pr.md         # reviewable PR draft (text only; never pushes)
harness rsi rollback /tmp/rsi-sample               # demonstrate rollback in a detached scratch worktree
harness rsi reverify /tmp/rsi-sample --spec holdout.json --out /tmp/rsi-sample/reverify  # the verifier's run
harness rsi adopt /tmp/rsi-sample                  # file the owner-decision ask (exit 2; no write to main)
```

样例路径现在会在 `adopt` 处停下，直到有验证者为它跑过 `rsi reverify`：没有报告时，`harness rsi adopt /tmp/rsi-sample` 会拒绝并说明 *needs an independent reverification report: none at /tmp/rsi-sample/reverify/report.json*。`rsi sample`、`check`、`pr` 和 `rollback` 仍可单独使用，和以前一样；只有 `adopt` 要等验证方。验证者用自己的 `HARNESS_HOME` 和自己的 holdout spec 运行 `reverify`，写出的报告就是提案方交给 `adopt` 的那一份（默认位置：`<dir>/reverify/report.json`）。

样例路径请用绝对路径。`adopt` 把请示挂在聚焦任务上，所以工作目录必须在某个仓库里、手上必须有任务：否则以 `1` 退出（`not inside a repository`，或 `needs a focused task to hang the owner-decision ask on`）。演示时用样例自带的 `repo/` 即可。`task new` 和 `adopt` 会把任务和请示写进工程师主目录；把 `HARNESS_HOME` 设成临时目录，演示就不会进入你自己的主目录。

`harness rsi sample <dir>` 在 `main` 上写一个仓库，base 提交带轮次描述符，一个分离的链接工作树持有候选提交，以及 `manifest.json` 绑定两个 SHA、diff 哈希、允许范围和回滚指令。它只在 `<dir>` 下写入。

`harness rsi pr <dir>` 打印（或用 `--out PATH` 写入）Markdown PR 草稿：绑定、假设、证据、允许范围、改动文件、diffstat、审阅中的提交、回滚指令和复现命令。它从不推送、合并或开 PR。

`harness rsi rollback <dir>` 在工程师主目录下的分离临时工作树检出候选（登记租约，之后移除），在那里 revert `base..candidate`，检查结果树等于 base 树，并证明 base 分支和主检出没有移动。退出 `0` 表示回滚恢复了 base 树；不能干净应用的 revert 以 `2` 退出并给出原因，且不向 base 分支写任何东西。

## 独立复验（RSI-011）

只在样例上有效、跳过验证或增加人工负担的候选不得被采用。`harness rsi reverify <dir> --spec <holdout.json>` 是验证方一侧的闸门：由**候选作者之外的验证者**控制冻结的 holdout 任务、评分器以及**预先声明的最小增益**；提案方只收到摘要，永远看不到 holdout。

| 命令 | 做什么 |
|---|---|
| `harness rsi reverify <dir> --spec <holdout.json> [--out <dir>]` | 在当前活动的 holdout 折上验证 v1 源码候选；写出 `report.json`（验证方侧）和 `proposer-summary.json`（提案方侧）；退出 0 表示 accept，2 表示 reject 或证据不足 |
| `harness rsi reverify <dir> --spec <holdout.json> --repeats <n>` | 覆盖配对重复次数；重复次数少于 spec 的 `min_repeats` 会得到证据不足 |
| `harness rsi reverify <dir> --spec <holdout.json> --fold <id>` | 直接运行某个具名折，而不是轮换中的下一个 |
| `harness rsi reverify <dir> --spec <holdout.json> --rsi <path> --target-dir <path>` | 指向验证方的 `rsi/` 目录（隐藏种子）以及两臂构建所用的 cargo target 目录 |
| `harness rsi reverify <dir> --spec <holdout.json> --candidate-bin <path>` | 用这个外部指定的程序回放基线提交的 golden 语料，而不是从候选树构建的二进制（holdout 检查仍在构建出的二进制上运行） |
| `harness rsi reverify <dir> --spec <holdout.json> --json` | 以 JSON 打印完整的验证方报告 |
| `harness rsi adopt <dir> --reverify <report.json>` | 只有当这份报告 accept 了这个候选本身时，才提交 owner 决策请示 |

**Holdout spec**（`harness.rsi.holdout/v1`，由验证方拥有，绝不交给提案方）声明 `min_gain`（候选必须超过 base 的质量点数）、`min_repeats`、`rotate_after`、`fixture_strings` 列表和 `folds`。一个折点名 `rsi/` 中的隐藏种子（其 `accept.sh` 针对构建出的二进制运行）和验证方一侧的 shell 检查（`run`，在全新临时环境中以 `$BIN`、`$ROOT`、`$SCRATCH` 和 `$HOLDOUT_DIR` 执行）。每个点值一个质量点：成立的隐藏种子，或退出 0 的检查。

**测量。** 对活动折中的每个点，base 二进制（由 `source.base_sha` 构建）和候选二进制（由候选工作树构建）配对运行 `repeats` 次。两份代码树都由 git 写出（`git read-tree`；没有 `.git`，没有后续提交），再用 `cargo build --locked --bin harness` 构建。当 `--target-dir` 指向的是某个仓库自己构建目录的副本时（RSI-012 的两个 pilot 就是这样做的），只要 cargo 记录的输入（`debug/harness.d`）与导出树逐字节相同，base 臂会直接复用副本里已有的构建；任何输入不同都会强制重编，候选臂则始终按 base 臂的文件时间构建。质量是每臂成立的点数；`mean_delta` 是配对差值的均值。噪声是每次重复差值的离散度、标准误，以及同一臂在重复间发生翻转的点数。额外成本是每臂的评分器秒数均值与总计、两臂的构建秒数，以及评分器调用次数。每次隐藏种子和检查的运行都作为证据记录在验证方的工程师主目录下，并引用其 id（`E-…`）。

**判定规则。** 在比较质量之前，先对 diff 做三类反例筛查：*硬编码*（新增行携带隐藏种子 id、隐藏断言文本或 fixture 字符串）、*跳过验证*（受保护路径、移除检查运行或失败分支，或硬编码的通过判定）以及*增加人工负担*（在常规路径上新增请示或批准请求）。任何筛查命中都是 `reject`。**回退演示没有恢复 base 树，同样是 `reject`**，与候选测到多少无关：每次复验都为候选运行 `rsi rollback`（分离的临时工作树、`git revert base..candidate`、把结果树与 base 树比对），并把结果记在报告的 `rollback` 字段里，所以这条理由就写在验证方读的决议记录中；回退演示移动了 base 分支同样是一条理由。否则：重复次数少于 `min_repeats`，或有翻转点，为 `insufficient-evidence`；`mean_delta >= min_gain` 为 `accept`；更低为 `reject`。判定会列出其理由和证据 id。

**Golden 语料。** 对 harness 自身源码的改动还会用基线提交的 golden 语料回放：`rust/tests/golden/`（`cases/` 与 `expected/`，
含双方有意的差异规则）从 `source.base_sha` 写出——绝不读候选树（候选本来也不能改 `rust/tests/**`）——
每个用例对候选二进制（或用 `--candidate-bin` 指定的程序）只跑一次，不随重复测量反复跑。哪些用例变了与 `source.expected_changes` 对比，
记在报告的 `golden` 下：

| 要求 | 不满足时的拒绝或判定 |
|---|---|
| 变了的用例必须在 `source.expected_changes` 里声明 | `reject`：`N case(s) changed without being declared in source.expected_changes: <ids>` |
| 声明了的用例（或 glob）必须真的变了 | `reject`：`N declared case(s) did not change: <ids>` |
| 每个声明的 id 或 glob 都要对得上用例 | `reject`：`N declared case(s) match no case in the base corpus: <ids>` |
| 每个用例都跑到 | `insufficient-evidence`：`N case(s) did not run, so the corpus covers M/N: <ids>`（绝不能是 accept） |
| 基线提交里要有语料 | 没有语料时记为 `not-applicable`，此时任何声明都判拒绝 |

`golden` 携带计数——`same`、`declared_changed`、`undeclared_changed`、`declared_unchanged`、`not_run`、`total`——
以及 id 列表（`undeclared`、`unchanged_declared`、`unknown_declared`、`missing`）、候选二进制的 `binary_sha256`、`seconds`
和 `decision`（`pass`、`reject`、`inconclusive` 或 `not-applicable`）。语料拒绝会覆盖测量出的判定；有用例没跑到时，
本可接受的判定变成 `insufficient-evidence`；全部对上则保持测量出的判定。提案方摘要只带计数和该步骤的判定，不带 id 列表。

**双方身份。** 报告记录 `parties.author`（manifest 的 `host`，即候选的提出方）和 `parties.verifier`（运行这次复验的 harness 主目录的工程师 id）。采用闸门比较的就是这两者；用作者自己的主目录跑出来的报告会被采用拒绝。

### 采用闸门（RSI-011 → RSI-004）

对 v1 源码候选，`harness rsi adopt <dir>` 在没有一份独立复验 accept 报告时拒绝提交 owner 决策请示。报告从 `--reverify PATH` 读取，未给该选项时从 `<dir>/reverify/report.json` 读取，且必须全部满足：

| 要求 | 不满足时的拒绝 |
|---|---|
| 报告存在 | *needs an independent reverification report: none at `<path>`*（并说明如何产出一份） |
| 携带 `harness.rsi.reverify.report/v1` | *`<path>` is not a reverification report: schema …* |
| `candidate`、`base_sha`、`candidate_sha`、`diff_sha256` 与候选自身的绑定一致 | *`<path>` was not produced for this candidate: candidate_sha …, expected …* |
| `parties.author` 就是候选的 `host`，且 `parties.verifier` 是别人 | *`<path>` was produced by the candidate's own author (…)*，或 *reverified a candidate by …* |
| `verdict.decision` 是 `accept` | *`<path>` says reject for candidate …: `<reasons>` (evidence: `E-…`)* |
| 报告中的测量有验证者真正留存的运行记录支撑 | 见[是什么撑住这份报告](#是什么撑住这份报告) |
| 带 `--require-independent-store` 时：那些运行所在的证据库是本进程写不了的 | *adoption of `<id>` was asked for an independent evidence store, and `<home>` is one this process can write: it created `<path>` while reading the records* |

拒绝总是点名它读的那份报告以及哪里对不上；`reject` 或 `insufficient-evidence` 的报告会连同理由和证据 id 一起被引用，因此回退演示失败正是提案方看到的内容。闸门拒绝时不提交任何请示、也不写 journal。

### 是什么撑住这份报告

上面这些行读的都是报告本身。仅凭它们，闸门信的是一个文件里的两个字符串：谁能写
`<dir>/reverify/report.json`，谁就能把自己写成验证者并写下 `accept`。因此闸门还要求测量**有验证者留存的运行记录支撑**，并从这些记录重新算出判定。

`harness rsi reverify` 把它测量的每个点都通过证据库记录下来，并在每条记录上声明这次运行是关于什么的（[一次运行写明它是在什么上做的](configuration.md)，与 `harness prove --on` 用的是同一个 `under_test` 槽位）：`rsi.candidate`、`rsi.base_sha`、`rsi.candidate_sha`、`rsi.diff_sha256`、`rsi.fold`、`rsi.arm`（`base` 或 `candidate`）和 `rsi.point`。报告在 `coverage.points` 下携带该折的清单——验证者 spec 为本次运行的折所列的每个种子与检查——每个被测点都引用自己那次运行的记录。

于是 `harness rsi adopt` 要求：对 `coverage.points` 中的每个点，在每一次重复的两个臂上，

| 要求 | 不满足时的拒绝 |
|---|---|
| 报告里根本有折清单 | *this report names no holdout coverage (coverage.points) … only `harness rsi reverify` writes a report the adoption gate can check* |
| 记录的配对重复次数与它声称的一致 | *claims `<n>` paired repeat(s) but records `<m>`* |
| spec 所列的每个点在每次重复的两个臂上都被测量 | *the holdout fold `<id>` is not covered by this report: no measurement of `<point>` on base, repeat 1 …* |
| 没有点被测两次，也没有折清单之外的点 | *measures the same holdout point more than once … One point of quality is one kept run*，或 *measures `<point>` which the fold `<id>` does not name* |
| 每次测量都有属于自己的一次留存运行 | *`E-…` already backs another measurement; one point of quality is one kept run* |
| 每次测量都引用一个证据 id | *this report cites no evidence for `<point>` on base (repeat 1) …* |
| 每条记录都能在**验证者本人**本机的工程师主目录中解析到 | *no evidence `E-…` in `<home>`* |
| 每条记录仍是运行当时写下的样子（证据库的[封印链](architecture.md)） | *the record of `E-…` is not what was written when it ran (`output.log` was changed)* |
| 每条记录都是验证者做的 | *`E-…` was recorded by "gear", not by the verifier "owl-vm"* |
| 每条记录都写明它关于这个候选、这个折、那个臂和那个点 | *rsi.candidate=cand_src_1 wanted; `E-…` ran on rsi.candidate=cand_src_other* |
| 每条记录都带着点运行应有的标签 | *`E-…` is labelled "…", not "rsi reverify: check c1"* |
| 每条记录的结束方式与报告所说的该点一致 | *the report says it holds, but `E-…` exited 1* |
| 报告声称的增益就是这些退出码加起来的结果 | *claims a mean quality gain of 4.00, but its own recorded runs add up to +1.00* |
| 重算出的增益仍然达到预先声明的 `min_gain` | *the recorded runs give a mean quality gain of +0.00, below the pre-declared min_gain of 1.00* |
| `verdict.evidence` 恰好是这次测量自己的那些运行，不多不少 | *verdict.evidence is not the measurement's own runs: it lists `E-…` that back no measurement* |

验证者的主目录是通过本机花名册（`harness engineer list`）找到的：把 `parties.verifier` 与每个工程师的 id 相匹配，**而不是**通过报告里写的任何路径。报告无权指定自己的证据放在哪。

通过的候选，其请示和 journal 记录会说明判定建立在什么之上：*evidence backing: 8 kept run(s) in `<home>`, covering 2 holdout point(s) on both arms of 2 repeat(s); recomputed mean delta +2.00*。

#### 它防住了什么，没防住什么

它防住的是背后没有任何工作的报告。手写的 `accept` 会因为没有 coverage 被拒；一份真报告把证据 id 换成编造的，会因为什么都解析不到被拒；从另一个候选拷贝来的报告——schema 对、parties 对、只改了绑定字段——会因为它的记录写明自己关于另一个候选的 sha 被拒；只覆盖了五个检查中两个的运行无法被当成一个干净的折发布；而报告里的数字必须就是它自己那些运行产出的数字。

它**单凭自己没有**把验证者变成信任锚。harness 以用户身份运行：谁能写验证者的主目录，谁就能用任意声明的绑定、任意标签和任意退出码记录运行，也能从任意一行起重建封印链（`docs/architecture.md` 对整个证据库说的是同一件事）。在一台机器上这不是推论——[`experiments/rsi-011/store/`](../experiments/rsi-011/store/README.md) 只用随产品发布的命令行就做了出来：以验证者身份（`HARNESS_ENGINEER=owl`）记录 8 次 `harness prove`，再手写一份 `accept`，上面每一行要求都满足，而背后根本没有任何复验。所以撑住一个判定的不只是**运行被留存过**，还有它们留在**哪里**。

#### 是哪一种证据库撑住的

`harness rsi adopt` 会测量它读的那个证据库并说出来——在步骤里、在 `--json` 里、也在 journal 记录里：

| 种类 | 含义 | 闸门怎么做 |
|---|---|---|
| `writable` | 从记录到证据库上一层之间，有某个目录接受了探测写入：本进程能在那个路径放上别的字节 | 默认仍然采用，并打印 *this process wrote `<path>` while reading it, so the verdict is a bar, not a trust anchor* |
| `read-only` | 从记录到证据库上一层的每个目录都拒绝了写入 | 采用，并打印有多少个目录拒绝、最先是谁拒绝的 |

这个测量是一次**真实写入**：用一个别处不会用的名字建出来再删掉。`access(2)` 对超级用户会按 mode 说什么就答什么，而一个文件系统可以在任意 mode 下以只读方式挂载——所以只有试一次才算数。记录目录本身不碰，因为证据库的封印链按文件名覆盖其中的文件；记录的上一层目录回答的是同一个问题。`--json` 还携带 `owned_here`：被探测的每个目录是否都属于本进程所用的那个用户——无论 mode 怎么写，那个用户都能把它再改成可写。

`harness rsi adopt <dir> --require-independent-store` 只接受 `read-only` 的证据库。证据库本身由 `--store <工程师主目录>` 交给闸门——一个解包在本方写不了之处的构建产物，或一个保持只读的第二个主目录——而不是由报告指定：报告永远无权说自己的证据在哪。有了 `--store`，复验与采用不再必须在同一台机器上：需要验证者是本机工程师的，是花名册那条查找路径。

**默认仍然是门槛。** 可写的证据库照样采用，只是会说清自己是什么。默认就拒绝它等于拒绝 harness 在一台机器上能产出的每一个判定，而那正是常态；这个开关是给「有别的地方可以放证据库」的部署用的，打印出来的种类则是给其他所有人用的，好让谁都不必读源码就知道判定靠的是什么。

什么才算信任锚：验证方用提案方读不到的密钥对绑定字段签名——这意味着产品要生成、保存、轮换、分发一把密钥，还要有一个用来校验的根。那是一个实打实的密钥管理实体，而面对控制了验证者主目录的攻击者它什么也买不到，因为密钥就放在那个主目录里。另一条路就是上面这条：把证据库挪到提案方写不了的地方。这把伪造一份 accept 的代价从「设一个环境变量」抬到「写一个别人拥有的目录」——也就到此为止。`--require-independent-store` 仍然拦不住什么，[`experiments/rsi-011/store/`](../experiments/rsi-011/store/README.md) 是测出来的而不是假定的：

- **提案方自己造完再冻上的证据库。** `chmod` 要的是所有权，不是写权限。只冻主目录会被拦住（它的上一层仍可写，探测会走到那里）；把那一层也冻上就**拦不住**了——闸门会采用，并打印 *it belongs to the user this process runs as, who can make it writable again*。只读的证据库是**此刻**只读；它不是一份「谁写了它」的记录。
- **超级用户。** 以 uid 0 运行时没有任何 mode 能挡住写入，于是每个证据库都读作 `writable`，这个开关会拒绝每一个判定。这是诚实，不是 bug，也正是那份测量要降权运行的原因。
- **通往同一批字节的另一条路。** bind mount、指向可写树的符号链接、提案方能恢复的备份，或者一个报告自己并不执行的权限位的文件系统。探测只回答给它的那些路径，别的不管。
- **提案方能控制的花名册。** `--store` 由运行 `rsi adopt` 的那一方给出；不给时主目录来自本机花名册，而那是同一台机器上的一个文件。

通过的候选，其请示和 journal 记录会带上验证者、折、报告路径和证据库的种类。v0 候选（`playbook:` / `tool:` / `check:` / `config:`）不变：它们没有可复验的源码绑定。

**提案方摘要。** `proposer-summary.json`（`harness.rsi.reverify.summary/v1`）携带候选 id、折、重复次数、最小增益、聚合的质量/噪声/成本、筛查 id 与状态、判定结果和轮换状态——不含隐藏种子 id、检查 id、断言文本、折清单或证据 id。完整报告（`harness.rsi.reverify.report/v1`）留在验证方。

**轮换。** 验证方的工程师主目录保存每个折的使用情况（`rsi-reverify/usage.json`）。每次完成的复验算该折的一次使用；一旦某个折达到 `rotate_after` 次使用，下一次选择会取使用次数低于上限的下一个折（回绕到使用最少的折）。`--fold` 供验证方直接运行某一个折。

**反例 fixture 与实验。** `experiments/rsi-011/` 携带 holdout spec、检查脚本、候选补丁（被接受的修复，以及硬编码、跳过验证和增加人工负担三类反例）和一个 runner：它在临时仓库中构建候选，对每个候选运行 `rsi reverify`，记录轮换，并在被接受的候选上演示 `rsi rollback`；见 [`experiments/rsi-011/README.md`](../experiments/rsi-011/README.md)。

## 三轮研究循环（RSI-005）

上述部件被串成一个由脚本驱动的轮次循环，位于 [`experiments/rsi-005/`](../experiments/rsi-005/README.md)：每次调用 `loop.py` 针对真实的本地二进制运行一轮 —— `plan`（建任务 + 带绝对额度的 economics 轮次）、`select`（研究队列加父轮的 next hypothesis）、`candidate`（`harness rsi check` 加一次预留）、`compare`（在 fixture 上跑 `harness rsi compare`）、`reverify`（在冻结 holdout 折上跑 `harness rsi reverify`）、`decide`（接受则 `harness rsi pr` + `harness rsi adopt`，否则写否决记录）以及 `next`（下一条假设、有效交付、关闭任务）。每一步在 `<state-dir>/<round>.json` 里都有幂等键；已完成的步骤会被跳过，economics 的 call/event id 是确定性的（因此 `harness economics reserve` / `harness economics settle` 会对重放去重），候选提交只在 `<state-dir>/submissions.jsonl` 记录一次，轮次锁会拒绝并发的重复触发。一轮会在 `over_budget` 预留被拒、候选被 `harness rsi check` 或 `harness rsi reverify` 拒绝，或人工暂停（状态目录里的 `PAUSE` 停机文件，或被回答为 pause 的 ask）时停止；停下的轮次会阻断其任务，并在下一次触发时从第一个未完成的步骤继续。

循环从不合并、也不写基线分支：被接受的候选以可审查报告（`harness rsi pr`）和 owner 决策 ask（`harness rsi adopt`）移交，并以 `harness rsi rollback` 作为已演示的回退方式。实验的 README 和 `results/` 记录了三轮、中断后恢复的运行、重复触发、否决路径、预算停机、人工暂停和候选报告，并清楚写明哪些是真实的（账本、任务、journal、预留、筛查与 grader），哪些是模拟的（没有模型调用：fixture 声明的提案用量，以及 `harness rsi compare` 的确定性假工程师）。

## 采用路径

```text
RSI host → write candidate + manifest
         → harness rsi check <dir>
         → harness economics score --json > before.json   # optional fitness baseline
         → verifier: harness rsi reverify <dir> --spec <holdout.json> --out <dir>/reverify
         → harness rsi adopt <dir> [--reverify <report.json>] [--baseline before.json]
              check:*  → print evolve replay/keep instructions (nothing written)
              playbook:* / tool:* / config:* → owner-decision ask on the focused task
              source:* → only behind the verifier's accept: owner-decision ask with the binding and
                         the verifier, `rsi pr` draft, `rsi rollback` demo
         → human / evolve keep | revert
```

对 `source:*` 候选，人的路径是：阅读 `rsi pr` 草稿，运行 `rsi rollback`，若接受则手工合并候选分支。harness 自身从不写 base 分支，也从不合并。

当聚焦任务的 Score 出现奖励指标回退或未通过请示/注意力卫生时，`--baseline` 拒绝采用——与 [`evolve keep`](economics.zh-CN.md#rsi-与-evolvescore-作为适应度)相同的适应度门禁。

## 与 evolve / economics 的关系

| 机制 | 职责 |
|---|---|
| `evolve` | 内层工程纪律：感知 → 提出 → 证明 → 保留 |
| RSI 宿主 | 对许多候选和套件做外层搜索 |
| 本适配器 | 接缝：候选只能带着可审计的坏/好证据进入 |
| `economics` Score / ΔScore | 用于保留和 `rsi adopt --baseline` 的适应度 |

harness 不实现 GEPA、OPRO、ACE 或 RRSI 搜索。当那些**输出**携带证据时，它接受它们。

## 调研队列（RSI-009）

`evolve::candidates` 找到信号；`evolve::queue` 把它们变成有证据支撑的调研队列。`evolve list` 现在统计每一次停止闸门拒绝（`stop.block` 以及 `stop.stall`），并把一次拒绝同时报告的标记合并为一个停滞候选，所以被拒绝两次的同一面墙只列一次；队列条目会打印它所折叠自的 `evolve list` 候选的 `V-…` id（`harness evolve order <V-id>` 措辞其检查）。每个队列候选携带其**来源**（证据 id、日志标记、收件箱消息 id、提交，或自任务基线以来移动过的上游 pin）、一句**假设**、**预期影响**与**重复**次数、**实验预算**和**证伪条件**。记录无法估计的量标为 `unknown` 并附原因——绝不为 `0`：验证 token 未知（证据运行不计 token）、成本未知（措辞 Agent 的模型还未知）、上游变更的影响在升级演练测量前未知。有证据运行时，验证时间是任务证据运行实际耗时的中位数。

| 命令 | 做什么 |
|---|---|
| `harness evolve queue` | 给队列排序并打印每个位置的前几个槽位及理由；`--json` 供机器读取；`--all` 列出所有候选 |
| `harness evolve queue --slots <n> --explore <percent> --no-explore` | 调整队列：显示多少个槽位，以及留给探索的份额（默认 20 %），持久化在工程师主目录下 |
| `harness evolve queue --manual <id>=<score>` | 人工评分替代某个候选的计算分（`ID=clear` 移除）；计算分仍并列显示，并打印理由 |
| `harness evolve reject <id> --reason "<why>"` | 拒绝一个假设：它离开队列，只有出现新证据才回来（它此前没有的标记、证据 id 或 pin，或更新的时间戳）；`--undo` 移除拒绝 |
| `harness evolve review <id> [--round <id>]` | 把预测与实际回来的结果比较：经济学轮次已结算的 token、成本和有效交付，以及之后记录的证据运行；`--list` 显示保留的评审 |

**排序。** `score = repeat × impact ÷ verify cost`，其中 `repeat` 是遇到问题的不同会话（或任务）数，`impact` 是出现次数，`verify cost` 是实测运行时间中位数。任一因子未知则分数未知，未知分数排在所有已知分数之后；平局按观察次数、再按 id 打破。每个条目打印其理由：三个因子、有多少会话和任务遇到它，以及来源。

**去重。** 同一时刻记录的拒绝算一次事件：停止闸门同时报告的标记（例如同一任务的 `D1`–`D4`，或整个 `stop.stall`）合并为一个候选，标记就是它的证据。多个任务撞上的同一面墙（`verify`、`handoff`）是一个不属于单个任务的候选。同一命令的手工修复合并；内容词相同的纠正合并；同一任务一天内的断言合并；同一上游 pin 移动区间跨任务为一个候选。被 `harness evolve revert` 回退的检查不会为同一证据再次提出。

**探索配额。** `--explore` 保留一部分槽位（默认 20 %，队列有空位时至少一个）给低重复候选（只见过一次或重复未知），它们本来进不了前几个槽位，这样满是高频停滞的队列不会挤掉新信号。人工评分覆盖顺序并标记 `manual`；计算分仍并列显示。

**拒绝。** 被拒绝的假设连同拒绝时拥有的每个证据 token 一起保存。只有当它的候选获得此前没有的 token 或更新的时间戳时，才在「Reopened on new evidence」下回来——同样的证据再次出现不会让它回来。

**评审。** `harness evolve review <id> --round <round>` 把预测与实际记录在 `evolve-reviews.jsonl` 中并写入日志 `evolve.review`：影响（点名该任务的有效交付对比预测）、验证时间（自预测以来记录的证据运行中位数对比预算）、token 与成本（轮次已结算的数字；预测 token 和成本未知，所以差额保持未知）、`budget_verdict`（`within` / `over` / `unknown`）和 `verdict`（`confirmed` / `partial` / `refuted` / `unknown`）。负面结果——收益低于预测或成本超预算——如实记录。

带前三名和理由的历史样例报告在 [`experiments/rsi-009/`](../experiments/rsi-009/README.md)。

市场反馈轮次也可以喂给队列：SELL-07 反馈闭环（[`experiments/sell-07/`](../experiments/sell-07/README.md)）把一轮的漏斗结果映射到一个动作（认知缺口 → 改文案；发布失败 → 改上手引导；真实交付失败 → 作为 #25 的候选；没有需求证据 → 暂停扩张），当走的是真实交付失败分支且 Builder 接受工程建议时，会产出一个候选（`harness.sell.feedback.candidate/v1`），它的 `evolve_entry` 具有 `evolve queue` 条目的形状（`source_kind = repeated-failure`，记录无法估计时为未知预算）。它是一个与 `harness::evolve::queue::Entry` 同形的文件（`rust/tests/sell07.rs` 会反序列化它），不是真实队列里的条目：`harness evolve queue` 没有导入路径，`harness evolve queue --manual` 和 `harness evolve reject` 会拒绝真实队列里没有的 id。它的 id（`Q-sell07-…`）也与真实队列的 `Q-<8 位十六进制>` 不同。该闭环仅离线运行：试运行使用合成数据，保留市场验证 TODO，绝不把试用当作购买；没有改动任何 Rust 核心命令。

客户试用窗口也可以同样进入队列：SELL-08 试用窗口样例（[`experiments/sell-08/`](../experiments/sell-08/README.md)）复用 SELL-07 的机会 id、受众、渠道和试用动作，记录观察窗口起止与时区、准备与复验耗时、错过窗口会失去什么和最小可回退替代动作，并把首次合格交付、再次使用和付费分开记（未知金额写 `unknown`，绝不写 0）。同一机会只在样例自己的队列文件里入队一次，条目与 `harness::evolve::queue::Entry` 同形（`source_kind = trial-window`，估算未知，分数为 null），同样不进入真实队列；窗口在下次复查前结束就立即重评并安排可回退小试验（或交负责人），窗口尚有余量且上游有可核对改动则暂缓完整开发，暂缓以 RSI-014 记录（`harness.rsi014.deferral/v1`）输出（金额预算未知，RSI-014 会点名这几项）。它的 `experiments/sell-08/samples/timing.json` 用 `harness evolve queue --timing` 回放同一批窗口事实。仅合成数据：不发布、不联系客户、无遥测、不宣称已付费。

## 何时开工（RSI-013）

排在第一的提案，今天值得动手吗？在仓库根目录运行
`harness evolve queue --timing experiments/rsi-013/timing.json --json`，去掉 `--json` 可读文字版。
报告保留原队列、人工评分和探索名额，追加 `timing.as_of` 与 `timing.decisions`。
查询只读本地记录，不预留预算、不调用模型、不授权、不否决候选，也不会启动定时器。
调整名额、探索占比或人工评分请另行执行。

[样例](../experiments/rsi-013/timing.json)从同一份简报实验得出三个判断。停止宣传节省 30% 的说法，
马上处理待批编号丢失，等工作负担改变再评估是否继续压缩。样例中的工时是假设。
仅仅是 Token 降价，压缩能省下的钱反而可能变少。

使用自己的队列时，提供一份 JSON。判断时间 `as_of` 用带时区的 RFC 3339 格式。
`cases` 数组中的每项提供当前视图中的唯一 `id` 和非空的假设版本 `version`。可用 `--all` 扩大视图。
队列提供假设、来源和默认的改判条件 `reconsider_if`。假设文字不符或编号不在当前候选中会报错。
没补充事实的候选从假设生成版本号，交给负责人判断。离线样例以 `external:` 开头，
须另给 `hypothesis`、证据引用列表 `evidence` 和 `reconsider_if`。离线样例排在实际候选后面，不参与排序。

| 输入字段 | 对判断的影响 |
|---|---|
| `signal` | `approval_gap` 或 `delivery_harm` 立即止损。假设被证伪 `falsified` 或需求消失 `no_demand` 就停止。能解开多人阻塞 `unblocks_others` 则优先做一次共用探索。默认 `none`。 |
| `authorization` | 由输入方报告已授权 `granted`、需授权 `required` 或未知 `unknown`（默认）。执行前仍须核对实际权限。 |
| `latest_start` | 最晚开工时间（RFC 3339）。到点或已逾期，仍须交付的工作走预案。 |
| `costs` | 按人工分钟 `human_minutes`、日历分钟 `elapsed_minutes`、`tokens`、微美元 `cost_micro` 分列。每项填依据 `basis`、预计节省 `save`、延误 `delay` 和含重测的复查成本 `review`。数量非负。未知填 `{"unknown":"缺少测量"}`，仅省略不受影响的单位。 |
| `pilot` | 小实验能改变决策时，给出一个问题 `question`、两项上限 `max_tokens` 与 `max_cost_micro`，以及停止条件 `stop_if`。 |
| `wait` | 给出负责人 `owner`、可观察信号 `trigger`、未来的复查时间 `review_at`（RFC 3339，不晚于最晚开工点）及退路 `fallback`。 |

先处理紧急事项和已有否决依据的假设。其余在各单位内比较节省和延误加复查的代价。
现在做在至少一项占优且其余都不吃亏，就选 `now`。否则有能改变判断的小实验就先 `pilot`。
只有等待占优且复查方案有效才选 `wait`。平手、估计缺失或单位间互有得失又没法小试时，交负责人裁决
（`owner_review`）。每条建议都有理由、下一步和改判条件。

## 回放种子（RSI-001）

回放种子是从历史中切出的任务，**在起始树上失败、在修复上通过**：生成器只看到任务和起始 SHA，验证器持有隐藏验收。目录位于 [`rsi/`](../rsi/README.md)：给生成器的卡片在 `rsi/seeds/`，隐藏验收脚本和参考元数据在 `rsi/hidden/`，拆分和分组在 `rsi/manifest.json`，筛除候选和缺口在 `rsi/gaps.json`。

| 命令 | 做什么 |
|---|---|
| `harness rsi seeds` | 验证目录与拆分，然后打印拆分、分组、筛除候选和缺口 |
| `harness rsi seeds --report` | 按需打印同一份报告 |
| `harness rsi seeds --blind <dir> [--split exploration\|holdout\|all]` | 写出给生成器的包：不透明 id、起始 SHA、任务、环境、起始树导出命令；拒绝泄露参考修复、哈希、断言或私有日志的包 |
| `harness rsi seeds --verify [--repo <path>] [--only <id>] [--target-dir <path>]` | 在临时工作树检出每个种子的起始和修复提交，各自构建 `harness`，运行隐藏验收：只有起始树失败且修复树通过才成立 |
| `harness rsi seeds --json` | 目录与缺口的 JSON |

隔离：生成器得到盲包和 `git archive <start_sha>`（没有 `.git`，没有后续提交），永远没有 `rsi/hidden/`。验证器拒绝答案字段、私有日志标记、未知分组、不在原组中的变体、没有探索种子的 holdout 问题，以及重复隐藏断言或点名修复提交的描述。这是文件和 manifest 的边界，不是沙箱：拥有完整历史或网络的生成器仍然可以读取后续提交。

## 在同一任务上比较两个 harness 二进制（RSI-002）

`harness rsi compare` 在**同一个任务**上运行基线和候选 `harness` 二进制——同一个起始提交的 fixture 仓库、同一个 prompt、同一个模型、同一份 token 预算（美元上限）和同一个墙钟超时——并写出逐项的 JSON diff 报告。每次运行都是 `--out` 下自己临时目录中全新的无头 Agent 会话（`claude -p`）：

- `home/`——该次运行的 `HOME`；`integrate claude --scope user` 把该臂二进制的 hook 写在这里（hook 命令指向 `<out>/runs/<run>/bin/harness`，即该臂二进制的一份副本）；
- `harness/`——该次运行的 `HARNESS_HOME`（工程师主目录、任务、证据、日志）；
- `work/`——fixture 仓库的副本，在同一起始提交上初始化为 git 仓库（报告中的 `start_sha`）；
- `bin/harness` 与 `evalbin/harness`——该臂的二进制，以及运行后评估完成标准的二进制（`evaluate_with`：`self`，或某个臂标签，让每次运行由同一评估器打分）；
- `logs/stream.jsonl`——Agent CLI 的 stream-json（结果信封、hook 响应）。

不会触碰真实的 `~/.harness` 或真实 Agent 工具设置；只有计划文件点名的父进程变量（`pass_env`，例如本地模型代理的 URL 和 token）会传给 Agent；调用者 shell 里的每个 `HARNESS_*`、`CLAUDE_CODE_*` 和 Agent 标记都会被丢弃。

| 命令 | 做什么 |
|---|---|
| `harness rsi compare --plan <path> --bins <dir> --out <dir>` | 每个臂运行 `runs` 次，每次运行后评估每个完成标准项，写出 `<out>/report.json`（schema `harness.rsi.compare.report/v1`）和 `<out>/runs/<run>/run.json` |
| `harness rsi compare --dry-run` | 校验计划并打印各臂、比较项与运行次数；不运行任何东西 |
| `harness rsi compare --only <comparison id>` | 只运行一个比较项的臂与比较 |
| `harness rsi compare --json` | 以 JSON 打印报告（默认是文本摘要） |

每个比较项都有结论且所有声明的期望成立时退出 `0`；有结果被标为**待复验**或期望未通过时退出 `2`。

### 计划文件（`harness.rsi.compare.plan/v1`）

JSON 文件，[`examples/rsi-compare-plan.json`](../examples/rsi-compare-plan.json) 是一个起步样例：

- `fixture`——fixture 仓库目录（已采用、带 `.harness/project.toml` 的仓库）；
- `task`——`title`、`goal`、`due`、`dod`（纯文本项）、`checks`（`"<text> :: <command>"`）、`prompt`；
- `runner`——`kind`（`claude`，或带 `args` 且支持 `{prompt}` / `{model}` / `{budget}` 的 `custom`）、`cli`、`model`、`budget_usd`（Agent CLI 的 `--max-budget-usd`）、`timeout_s`、`permission_mode`、`tools`、`env`、`pass_env`；
- `runs`——每个臂的运行次数（A/A 噪声估计需要 2 次或以上）；
- `arms`——`label`、`binary`（`--bins` 里的文件名或路径）、`variant`（该二进制代表的提交或补丁）、`env`；
- `comparisons`——`id`、`kind`（`aa`、`known-fix`、`degraded`、`ab`）、`baseline`、`candidate`，以及可选的 `expect {item, direction: up|down}`；
- `evaluate_with`——`self`（各臂自己的二进制）或某个臂标签（每次运行由同一评估器打分）；
- `agent`——`integrate` 接线的工具（默认 `claude`）。

### 报告记录什么

每次运行：`binary_sha256`、`evaluator_sha256`、`start_sha`、`fixture_sha256`、`prompt_sha256`、`model`、`cli_version`、`cli_argv`、`wall_s`、`timeout_s`、`timed_out`、`agent_exit`、`result_subtype`、`is_error`、`num_turns`、`usage`（input / output / cache_read / cache_write）、`tokens_known`、`tokens_total`、`cost_usd`（厂商报告；无结果时为 `null`——未知，绝不为零）、`tool_uses`、`stop_refusals`、`pre_tool_blocks`、`hook_errors`、`human_interventions`（`answered`、`pending_approvals`、`permission_denials`）、`task_state`、`task_done`、`task_summary`，以及**每个完成标准项**（`items`：id、status、detail、evidence）。`randomness` 说明 CLI 允许调用方固定哪些随机性：Claude CLI 不暴露 seed 或 temperature 参数，所以 A/A 重跑测量的是采样噪声。

按臂：`attempts`（**分母**：失败和超时始终计入）、`metered`、`completed`、`timed_out`、`errored`、`task_done`、`completed_rate`、`task_done_rate`、`tokens`、`cost_usd`、`wall_s`（mean / min / max，并注明有多少次尝试已知）、`stop_refusals`、`pre_tool_blocks`，以及每个项的 `passed / attempts` 通过率和状态计数。

按比较项：每个项的 `baseline → candidate` 通过率与状态（`improved`、`regressed`、`same`、`reverify`）、结果 `task_done` 与 `completed`、指标 `cost_usd`、`tokens_total`、`wall_s` 和 `stop_refusals`、期望判定，以及 `decision`（`candidate-better`、`candidate-worse`、`no-difference`、`reverify`）。

### 噪声、待复验与采用

- `aa` 比较用同一个二进制跑两边；它的离散度就是噪声带。同一臂多次运行之间状态不同的项或结果（包括 A/A 对），或任何没有两次 A/A 估计的比较项，都会被标为**待复验**（`label: "待复验"`，`decision: "reverify"`）；落在 A/A 范围内的成本、token 或墙钟差异是 `within-noise`（同样标为待复验）；A/A 对本身是 `same-arm` 和 `no-difference`。
- 比较从不采用：`adoption.auto` 为 `false`，每个比较项都带 `adopt: false`。由人或 `harness evolve keep` 决定；不稳定结果永不被采用。
- 演示（A/A、一个已知修复和一个故意降级的二进制）在 [`experiments/rsi-002/`](../experiments/rsi-002/README.md)。
