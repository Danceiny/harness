# Worker 记录——切换 Agent 工具，工作不丢

[English](worker-record.md)

**worker** 是一位在执行它的 Agent 工具变化时仍能保住工作的席位。Claude Code、Codex、其他 CLI 或云端 runner 是可互换的**执行（execution）**；worker 是拥有任务、预算、交付物和历史记录的席位。切换工具只改变 `executions` 列表，别的都不变。

记录文件是工程师主目录中的 `worker.json`（`$HARNESS_HOME/engineers/<name>/worker.json`，与 `engineer.toml` 同级），schema 为 `harness.worker/v1`。它由下面的内核命令写入；其中没有任何内容对内核已在别处保存的事实具有权威性。

## 记录保存什么——以及指向什么

| 资产 | 事实来源在哪 | `worker.json` 保存什么 |
|---|---|---|
| 负责人、组织 | `worker.json` | `id`、`org`、`owner`、`engineer`——永不因切换工具而改变 |
| 预算余额 | 轮次账本（`rounds/<id>/`、`harness economics reconcile`） | `round`——只存 id；`worker show` 从账本读取余额 |
| 交付物 | `worker.json` + 磁盘上的文件 | `deliverables`：路径、SHA-256、大小、证据、该证据所在的**证据库**与它当时带的**印章**、它所来自的**工作区**、**交付键**、修订版本 |
| 未完成项 | 任务记录（`tasks/<id>/task.json`、`asks.json`、`HANDOFF.md`） | 不存——`worker show` 从同一主目录读取 |
| 历史与证据 | `worker.json` 的 `executions` + 证据库 | 每一步：`seq`、`at`、`tool`、`version`、`model`、`task`、`session`、`evidence`、`evidence_store`、`evidence_seal`、`authority`、`what` |
| 权限 | `engineer.toml`、`policy.toml`——属于人 | 每次执行的摘要（`authority`），由 `worker check` 检查；`worker` 永不编辑它们 |

为什么是指向而不是复制：预算或完成标准的第二份副本就是第二个事实来源。授权内核从不读取 `worker.json`，所以写入记录的任何内容——无论是切换工具还是 Agent 写的——都不能扩大权限。每次执行保存 `engineer.toml` + `policy.toml` 的摘要；切换工具记录相同摘要，而之后的人工编辑会被 `harness worker check` 报告，直到下一次 `harness worker use` 重新建立基线。

## 最小字段（`harness.worker/v1`）

只有六个键是必需的；其余可选，为空时省略。

| 字段 | 含义 |
|---|---|
| `schema` | `"harness.worker/v1"` |
| `id` | Worker id（默认：工程师 id） |
| `org` | Worker 所属组织（`harness-rd`、`pinecone-desk`、……）；空的 `org` 会被 `init`/`migrate` 拒绝 |
| `owner` | 对工作负责的工程师 id（默认：工程师 id） |
| `engineer` | 本机上的工程师主目录名（`engineers/<name>`） |
| `executions` | 带版本的历史（可为空） |

可选：`round`（账本轮次）、`current`（最新的工具与版本）、`deliverables`、`migrated_from`（迁移记录来自的旧 Engineer 数据）。未知键保留。

一次执行是 `{seq, at, tool, version, model?, task?, session?, evidence?, evidence_store?, evidence_seal?, authority, what?}`。`version` 必须是真实版本：不用 `--version` 记录的步骤存为 `"unknown"`，`harness worker check` 会报告它。交付物是 `{id, at, path, root?, workspace?, sha256, bytes, task?, evidence?, evidence_store?, evidence_seal?, delivery, note?, versions[]}`；`versions` 中每一项是一个修订 `{revision, at, sha256, bytes, evidence?, evidence_store?, evidence_seal?, execution, note?}`。`evidence_store` 说明它旁边那个证据 id 是在哪个证据库里找到的、`evidence_seal` 说明那个库当时在它上面盖了什么印章——见[在另一台机器上继续](#在另一台机器上继续)；`workspace` 说明这个文件来自哪一棵树——见[交付物来自哪个工作区](#交付物来自哪个工作区)。

## 命令

```sh
harness worker init --org harness-rd --round round-1   # write worker.json for this engineer home
harness worker use claude --version 2.1.353 --model deepseek-flash --evidence E-… --task T-…
harness worker deliver retry.py --delivery run-1:cand-1 --evidence E-… --task T-…
harness worker show                                     # owner, current tool, budget balance, executions, deliverables, open items, evidence
harness worker show --json
harness worker check                                    # exit 0 when sound; 2 with the problems otherwise
harness worker migrate --org harness-rd                 # old Engineer data → a v1 record (prints; --write writes)
```

- `worker use <tool> --version <v> [--model M] [--task T] [--evidence E] [--round R] [--note TEXT]` 追加一次执行（`seq` 1、2、……），设置 `current`，并把权限摘要与上一步比较。它永不写 `engineer.toml` 或 `policy.toml`。这一步的 `session` 在设置了 `HARNESS_SESSION` 时取它（hook 与 Claude Code 的 env 文件会导出）；为空时——Agent 自己调用命令、Codex 的 shell——取该 Agent 的 session-start hook 为本命令所在的 Agent 进程记下的会话（按进程表的 pid 与启动时间匹配）。两者都没有时，这一步不记会话并明说；它绝不取认领任务的会话，因为工具切换后那是上一个工具的会话。
- `worker deliver <path> --delivery <key> [--evidence E] [--task T] [--root DIR] [--note TEXT]` 对工作区内的文件做内容寻址。一个交付物是 `(delivery, path)`：
  - 内容相同——不新增（「不重复添加」）；
  - 内容变化——同一交付物的**新修订**，交付键不变；
  - 同一键下的第二个文件——同键的第二个交付物。
  一个交付键就是轮次账本里的一行，无论消耗了多少次执行、文件和修订，都只计费一次。worker 记录了 `round` 时，同一条命令把这个键在该轮次标为**有效交付**（`rounds/<id>/effective.jsonl`，即 `harness economics reconcile` 计数的地方），只标一次：再次交付，或用 `harness economics round --id <id> --effective <key>` 再标，都不写任何东西。记录的轮次不存在时，交付在两边都写入之前被拒绝，因此不会出现记录里记了、账本里没记的交付。没有轮次的 worker 只记记录，并说明账本未标记。
- `worker check` 校验 schema、id、执行顺序与版本、权限摘要、磁盘上的交付物（SHA-256）、本主目录证据库中的证据 id，以及轮次预算（`over_budget` 算问题）。缺失的轮次或缺失的交付物算问题，绝不猜一个值。它还会说明每个交付物与每次执行的证明处在什么状态——在此已证、在别处已证、未证——见[在另一台机器上继续](#在另一台机器上继续)，以及每个交付物的工作区处在什么状态——就在本机、在别处、或者同名路径下是另一棵树——见[交付物来自哪个工作区](#交付物来自哪个工作区)。只有在工作区确实在本机时才去磁盘上读那个文件：绝不会因为它所属的工作区在别处，就把文件说成「缺失」。

## 在另一台机器上继续

一个 worker 可以换个地方继续——另一台机器、一个容器、第二个工作台。随之移动的是工程师主目录：`worker.json`、任务记录、轮次账本。常常不随之移动的是证据库：它很大，留在当初跑这些命令的地方。因此记录里每个证据 id 旁边都写上**它是在哪个证据库里找到的**：

| 字段 | 位置 | 是什么 |
|---|---|---|
| `evidence_store` | 每次执行、每个交付物、每个修订 | `<机器>:<工程师主目录>:<摘要>`——机器自报的名字、工程师主目录名，以及该证据库路径 SHA-256 的前 8 位十六进制 |
| `evidence_seal` | 同样这三处 | 那个库当时在这条留存记录上盖的印章：对一份记录副本走到哪都会带着的两个文件（`meta.json`、`output.log`）的摘要再取 SHA-256 |

两者都只在 harness 自己查过那个库时才写：库，是在 id 确实在其中时写；印章，是在 harness 还读了那份记录、并且该库自己的印章链当时为它背书时才写。任何东西都查不到的 id 记录时不带库，`harness worker use` 与 `harness worker deliver` 会当场说明——也会说明有没有连印章一起记下。同一台机器上的两个主目录是两个库（摘要不同），而且任何主目录路径都不会写进记录。

为什么印章是这个摘要，而不是该记录在链上那一行的印章：一行的印章覆盖它前面那一行，所以它属于写下它的那个库，而一份记录被导入另一个库时会在那里以另一个印章重新封存。而覆盖「记录本身与它的输出」的摘要，在这份记录到达的每一个库里都一样，因此它才是一份被带过来的记录可以被对照的东西。产物（artifacts）不在其中，因为 `harness task export` 不带它们；它们仍由持有它们的那个库的印章链覆盖（`harness evidence show`）。

**它们不能证明什么。** 机器自报其名，而记录的副本保留的是写下它的那台机器的名字。证据库 id 说的是*去哪里找*——不说明那里一定有东西，也不说明是谁放的。印章是那个库自己的：它说的是这份记录自封存以来没有被改动，**而不是**它当初写下的内容为真——能往一个库里写的人，就能在里面封存他想封存的任何东西，`docs/architecture.md` 对印章链本身也是这么说的。`harness worker check` 会把这条限度与状态一起打印出来，免得有人把印章读得比它本身更重。在本机能核对的是：交付物自己的 `sha256`（`harness worker check` 会在工作区确实在本机时与磁盘上的文件比对），以及一份被带到这里的记录是不是当初被封存的那一份。

`harness worker check` 为每个交付物、以及每次指名了证据的执行报告三种状态之一。每一行都打印出来，所以不会有任何东西靠沉默被读成"已证"：

| 状态 | 什么时候 | 算问题吗？ |
|---|---|---|
| `proved_here` | 证据 id 在本机的证据库中可解析 | 否 |
| `proved_elsewhere` | 不在本机，而记录指名了另一个证据库——那一行会说是哪一个 | 否：本机读不到那个库，记录本身没有任何错 |
| `not_proved` | 根本没记证据；或者它是在**本机这个**库里记录的而现在不在那里了；或者记录没有指名任何库，因而无法与"从未留下过证据"区分；或者 id 在本机可解析，而它解析到的**不是当初被封存的那份记录** | 第一种否（与以前一样）；其余都是 |

退出码仍是 `worker check` 一贯的那套：记录无问题时 0，有问题时列出问题并返回 2。证明在别处不是记录的失败，所以要求证明**就在本机**的门禁应当读 `harness worker check --json` 的 `proof[].state`（其中还带有本机自己的 `store`），而不是读退出码。

磁盘上的事实胜过记录的声称。事后搬过来的证据——`harness task export` 与 `harness task import`，或者把库复制一份——无论记录指名的是哪个库，都读作"在此已证"；随之带过来的印章会与这份副本对照，因此在这里读到的证明是被核对过的，而不只是被找到；而一份不是印章所覆盖的那份记录的副本会被拒绝，不会被当真。而在第二台机器上记录的步骤会指名那台机器的库，所以一份记录可以同时持有两地的证明，并说清哪个是哪个。

```sh
# 第一台机器：当初跑出这些证据的地方
harness worker check --json              # proof[].state → "proved_here"
# 第二台机器：主目录复制过来了，证据库留在原处
harness worker check                     # "0 proved here, 2 proved elsewhere, 1 not proved"
harness worker show                      # 负责人、从一同带来的账本读出的预算、交付物、未完成项
```

## 交付物来自哪个工作区

交付物是**某个工作区里**的一个文件：记录把相对于那个工作区的路径存在 `path`，把工作区本身存在 `root`——一个绝对路径。在另一台机器上，那个路径要么不存在，要么——更糟——存在、而里面装的是别的东西。这是两件不同的事实，而且两者都不等于"交付物缺失"。

所以交付物还会记下交付当时**那个路径上是哪一棵树**：

| 字段 | 位置 | 是什么 |
|---|---|---|
| `workspace` | 每个交付物 | `<机器>:<标记>`——机器自报的名字，加上这棵树的标记：对仓库自己的首个（或多个）根提交取 `git-<摘要>`，或者在没有任何东西可资区分时为 `unmarked` |

这个标记标的是仓库，不是某次检出：同一个仓库克隆到别处、在任何分支、任何提交上，都是同一个工作区；而同一路径上的另一个项目是另一个工作区。不是检出的目录是 `unmarked`——harness 没有任何东西能把它与同名的另一棵树区分开，于是如实记下，而不是假装能区分。路径本身不在标记里（`root` 已经存了它），机器名也不参与比较：同一次检出在另一台机器的同一路径上，仍是同一个工作区。

`harness worker check` 为每个交付物报告三种状态之一，每一行都打印：

| 状态 | 什么时候 | 算问题吗？ |
|---|---|---|
| `workspace_here` | `root` 处有一个目录，且它的标记正是记录下来的那个 | 否——两边都没有标记时 `told_apart` 为 false，那一行的意思只是"路径在这里"，不是"这棵树被认出来了" |
| `workspace_elsewhere` | `root` 在本机不是一个目录 | 否：工作区在别处，正如证据可以"在别处已证"。文件不会被读，也不会被说成缺失 |
| `workspace_differs` | `root` 处有一个目录，而它是另一棵树 | 是：里面的东西不是这个交付物，无论名字、乃至内容怎么说 |

只有在工作区确实在本机时，才去磁盘上读那个文件。在此之前：第二台机器上没有那个路径时会说 `deliverable D1 (retry.py) is missing at …`（退出码 2，仿佛文件被删了）；而第二台机器上那个路径是**另一次检出**时，只要那次检出里有个同名、同字节的文件，它就什么都不说——记录就这样对着一棵它从未见过的树通过了校验。`--json` 带有 `workspace[]`，其中有 `of`、`path`、`root`、`state`、`recorded`、`found`、`told_apart`、`detail` 与 `problem`，门禁可以据此要求工作区就在本机。

```sh
harness worker deliver retry.py --delivery mainline:run-1
#   workspace /work/shop recorded as desk-1:git-6b2c0e9f1a44 — a check on another machine
#   can say whether the tree there is this one
harness worker check            # "Workspace: 1 here, 0 elsewhere, 0 another tree"
```

## 三条保证

**拒绝跨组织访问。** 同一台机器上的两个工程师主目录都有带组织的 worker 记录且组织不同时，当前 worker 不能读取对方的记录、检查它、按 id 查看其证据、在团队看板列出其任务，或向其移交任务。每项都以退出码 4 拒绝，消息为 `cross-organization access refused: this worker belongs to organization …`。`harness board --team` 按名字和组织列出另一组织的工程师并打印 `another organization — not shown`，不读取他们的任何任务。对等邮箱守同一条线：向另一组织的 worker 执行 `harness ask send <id> --channel engineer --to <name>` 被拒绝（退出码 4，不投递，ask 仍是草稿）；另一组织仍留在本邮箱里的 peer ask 或回复（旧版二进制、手工编辑；按发送方在每条事件上盖的 `org`，或按发送方的 worker 记录判断）不列出、`harness brief` 不显示——只说扣下了几条——对它执行 `harness ask reply` 被拒绝（退出码 4，不回写任何东西）。**没有** worker 记录的主目录没有组织，所以旧 Engineer 数据照常工作。

**权限不会随工具扩大。** 授权内核只读 `policy.toml` 和 `engineer.toml`。`harness worker use` 在每次执行旁记录这两个文件的摘要；切换前后摘要相同，`harness auth policy` 逐字节一致，`harness auth check` 对同一命令返回同样判定，pre-tool hook 在新工具名下拒绝同一命令。人工修改规则时 `worker check` 报告 `authority changed since execution N`——它永不回滚这些修改。

**同一交付不会重复计费。** 分两部分：
- worker 记录：一个交付键 → 一行账本；同键下的修订和额外文件不增加第二次交付；重复交付相同内容不会新增；
- 轮次账本：`harness economics reserve` 拒绝已被预留或结算的 call id，`harness economics settle` 把重复的 `event_id`（或同一 `call_id` 的重试）折叠为一次计费，`harness economics reconcile` 每个交付键列一行；
- 两者联动：`harness worker deliver` 把它的交付键在 worker 的轮次里标为有效，无论 `worker deliver` 与 `economics round --effective` 谁先，一个键只标一次，`effective_deliveries` 只计一次。

## 旧 Engineer 数据与迁移

旧 Engineer 数据——只有身份和分层的 `engineer.toml`，没有 `root`、`baselines`、`layer` 或 `parent` 的任务，没有 `worker.json`——**照旧可读**：

- `harness whoami`、`harness task list`、`harness task show`、`harness handoff` 原样读取（任务记录的新字段是可选的）；
- `harness worker show` 说明没有记录以及如何创建（退出 1）；`harness worker check` 同样说明；
- 没有组织 → 没有跨组织拒绝。

要派生 v1 记录：`harness worker migrate --org <id>` 读取 `engineer.toml`（以及 `--from <old home>` 指定的另一个主目录，只读）并打印记录；`--write` 写入当前主目录的 `worker.json`（没有 `--force` 时不覆盖已有文件）。派生记录把 `id` 和 `owner` 设为工程师 id，`engineer` 设为主目录名，`org`/`round` 来自参数，`migrated_from` 设为 `{engineer_toml, engineer_id, engineer_name, at}`。其他内容都不重写。样例在 [`experiments/worker-01/migration/old-engineer/`](../experiments/worker-01/migration/README.md)（步骤见[迁移 README](../experiments/worker-01/migration/README.md)），测试 `rust/tests/worker_record.rs` 对它的临时副本运行迁移。

## 演示（ORG-02，issue #29）

[`experiments/worker-01/`](../experiments/worker-01/README.md) 跑了一个研发任务（在 Python 仓库里把 `retry.backoff` 封顶到 8 秒）和一个非研发任务（按 ORG-01 `pinecone-desk` 草稿的 Org Pack 规则，为工单 TK-1042 写客服回复与 FAQ 草稿）。每个任务第 1 步在 Claude Code 无头模式下运行，第 2 步在 Codex CLI 无头模式下运行，共用同一任务记录、交接、证据库、轮次账本和 worker 记录。记录的运行（`results/run.json`）显示负责人、预算余额、交付物、未完成项和证据在切换后仍在，跨组织拒绝生效，策略未变，对账每个交付一行。

## 相关

- [概念](concepts.zh-CN.md#工程师)——工程师、任务、交接、证据
- [组织](org.zh-CN.md)——席位、负责人、组织对象
- [组织分层](org-layers.zh-CN.md)——P5–P10、跨工程师主目录的协作面
- [经济学](economics.zh-CN.md#轮次预算预留结算对账a3-记账)——轮次预算、预留/结算、去重、对账
- [授权](authorization.zh-CN.md)——Agent 不能做什么
- [元 harness](meta-harness.zh-CN.md)——组织 pack
