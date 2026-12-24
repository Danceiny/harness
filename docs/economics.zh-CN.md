# Harness 经济学

[English](economics.md)

harness 不是省 token 的口号。它维护四本成本账，按**谁付钱**划分，使可机械化的成本进入检查、时钟和交接，而人保留注意力用于不可撤销的决定。

## 四本账（按谁付钱做 MECE）

一个问题能把所有成本归类：*消耗了谁的稀缺资源？* 混在一起就看不见你在为什么失败买单。四个答案互斥，且覆盖全部账单。

| 账本 | 谁付钱 | 边界（一句话） | 信号 | 什么能还清它 |
|---|---|---|---|---|
| **会话税** | 正在运行的 Agent 会话 | 模型处理任务期间的 token、上下文形态和 Agent 墙钟时间 | 输入/输出 token、平均响应大小、压缩次数、flagship 与 flash 占比 | 小的常驻[约定](methodology.zh-CN.md)；[分层与工单](configuration.zh-CN.md)；交接；`token-efficiency` 手册；0.3 的 **A3** 记账 |
| **维护税** | 未来的会话 | 每个后续任务都必须携带的常驻或可发现的 harness/仓库资产的增长 | 约定字符预算（有测试）；手册大小预算（有测试）；项目规则与技能的增长 | 按需加载方法；拒绝只会喊口号的手册；仓库级 harness 体量棘轮属于需要它的仓库——大型单体仓库的 harness 预算门禁是先例，而不是今天 harness 核心的功能 |
| **人类注意力成本** | 桌前的任务负责人 | 那一个人**为这个任务**花掉的东西——发消息、阅读、批准、纠正——包括没有别人参与时 | 人的消息数与字符数；裸「continue」催促；假「完成」后的纠正；盯着闲置 Agent 的时间；重读报告 | 停止闸门；引用证据的断言（**A11**）；金字塔报告（**X1**）；时间模式（**A9**）；决定消息预算，而非状态询问 |
| **协作成本** | 其他人或外部系统 | 被**不是**任务负责人的人（或负责人无法单独运行的外部系统）阻塞的日历时间与上下文转运 | 请示发得早还是发现得晚；请示的开放时长；看板上*等待他人*的列；串行外部阻塞（供应商、评审、权限、基础设施） | 请示先行（**A10**）；把等待与工作分开的看板；无需重新交代即可派发的前台（**A8**） |

### 人类注意力成本与协作成本

| | 人类注意力成本 | 协作成本 |
|---|---|---|
| 付款方 | 任务负责人 | 另一个人、团队或外部系统 |
| 典型失败 | 催促循环、假「完成」、长得读不完的报告 | 请示太晚、评审队列、供应商账号、权限审批 |
| 能单独发生吗？ | 能——一个人加一个 Agent | 不能——需要第二方（或外部系统） |
| 案例迹象 | 23 条裸「continue」；20 次成功声称后的纠正 | 第三周才发现的请示；第 18 天才评审 |

负责人一天都在点「continue」且没有未决请示，是**人类注意力成本**，协作成本为零。被已经问过的供应商账号阻塞一周，是**协作成本**；负责人那一周空着的日历不会重新记成注意力成本，除非他们仍在发消息和重读。两者在同一时段都发生时，把信号拆开：负责人的消息 → 注意力；请示开放时间 → 协作。同一小时绝不要在两本账里重复计算。

**组织回报**不是第五本账。它是这四项成本下降时的结果：更薄的协作，判断留给不可撤销的决定。衡量回报看四项成本相对 [hotel-benefits 基准](case-hotel-benefits.zh-CN.md)的下降，而不是另立一本账复用同样的数字。

## 奖励、评估、解法

账本是*成本轴*。优化问题还需要三个不同的名称：

| 名称 | 问题 | 在 harness 中 |
|---|---|---|
| **奖励（Reward）** | 一次好的运行应该*增加*什么？ | 在时间模式和人类决策预算内，**工程师力所能及范围内**的一切经过验证地关闭，外部需求已作为请示发出——不是「模型看起来很忙」，也不是「协作等待降到零」 |
| **评估（Evaluation）** | 事后（以及停止时）如何给一次运行*打分*？ | 机器检查的完成标准 + 证据 id，然后是四本账的计量对照[案例目标](case-hotel-benefits.zh-CN.md#两小时能意味着什么) |
| **解法（Solution）** | 什么*产物*能把糟糕的策略变成更好的？ | harness 本身：停止闸门、完成标准、授权场景、时钟、交接、分层/委派、请示先行、报告 lint、租约——在不替换模型的前提下重塑 Agent 策略的闸门 |

### 奖励函数

奖励**不是**「最小化全部四项成本」。真实的协作成本（供应商账号、评审队列）必须保持可见；把它压进两小时时钟只会训练 Agent 假装。

写成一个带约束的目标：

1. **首要（必须）。** 工程师够得着的每个完成标准项，都由当前代码树上的检查或带证据 id 的证明来判定——`harness done` 会成功。没有证据的断言得零分。
2. **受预算约束（不得突破）。** 工程师可达工作的墙钟时间在时间模式之内（案例目标：学会工具链后两小时）；人类注意力在决策预算之内（案例目标：≤ 五条决策消息；等待人的时间单独计算，≤ 十五分钟）；会话税不无界（每个通道用新上下文，机械工作用 flash；**A3** 将计量它）。
3. **协作卫生（必须塑造，而非抹去）。** 每个外部依赖都是**已发出的请示**，带谁 / 什么 / 何时；请示开放时间与工作时间并列报告，而不是藏在「还在做」里。请示发现得太晚就是奖励失败，即使负责人一个字都没打。

非正式地：

```text
R = 1[DoD_reachable passed with evidence]
    × 1[wall_clock_reachable ≤ deadline budget]
    × 1[human_decision_msgs ≤ budget]
    × 1[every_external_need has a sent ask]
  − λ_s · normalised(session tax)
  − λ_a · normalised(human attention beyond decisions)
  − λ_m · Δ(maintenance tax this task introduced)
```

λ 项是 0.3+ 计量用的产品旋钮；今天闸门更多是靠指标而非加权惩罚来执行。维护税通常是跨任务收取（棘轮），不在单次奖励尖峰内——但在一个任务扩大了常驻面却没有缩小别的东西时，仍然归因到它。

### 评估函数

评估是你怎么知道 R 真的赚到了。它**不是** Agent 的摘要，也**不是**单一 token 计数。

| 层 | 检查什么 | 来源 |
|---|---|---|
| 闸门（在线） | 停止 / `done` / 断言引用 | 完成标准项、证据库、请示记录 |
| 账本（在线） | 这个任务上谁付了多少 | `harness economics`——见[已落地的评估](#已落地的评估) |
| 账本（轮次） | 一个轮次里谁在 token 和成本上付了多少，以及每次有效交付花了多少 | `harness economics round` / `reserve` / `settle` / `reconcile`——[轮次预算](#轮次预算预留结算对账a3-记账)；维护棘轮仍未计量 |
| 基准（离线） | 相同输入 → 可比较的分数 | [Hotel-benefits 案例](case-hotel-benefits.zh-CN.md)：固定文档 + 基线；学会工具后第二次运行 |

消耗更少 token 但未通过完成标准的运行不能通过评估。在已发出的请示上等一周的运行仍然可以通过工程师可达范围的评估；那一周是看板上的协作成本，按定义排除在两小时时钟之外。

### 已落地的评估

```sh
harness economics score              # focused task
harness economics score --task T-…   # one task
harness economics score --layer P7   # every task at one ownership layer, across the engineers here
harness economics score --json       # machine-readable Score (save as a baseline)
harness economics diff --before before.json --after after.json
```

四个**奖励指标**（全部通过才退出 0；否则退出 2，与 `harness dod check` 同一档）：

| 指标 | 何时通过 |
|---|---|
| `dod_ok` | `evaluate(..., run=false)` 没有失败项；已关闭任务沿用关闭时记录的结论 |
| `clock_ok` | 可达墙钟时间 ≤ 截止预算（`deadline − created`）；没有截止时间则无上限 |
| `attention_ok` | 该任务上 `kind=decision` 的收件箱消息 ≤ **5** |
| `asks_hygiene_ok` | `asks::gate_problems` 为空（没有过期草稿；被阻塞的任务有已发出的请示） |

**层级记分板（`--layer`）。** 任务是行；责任层（P5–P10，`task.layer`）是上面奖励一节称为 `R_layer` 的评估单位。`harness economics score --layer system` 读取本机所有工程师在该层的每个任务——只读，不运行任何命令——并以整层为单位持有同样的四个指标：每个任务都 `done` 且没有失败的关闭项时 `dod_ok` 通过；每个任务的可达墙钟时间都在其截止预算内时 `clock_ok` 通过；每个任务都在其决策预算内时 `attention_ok` 通过；没有任务有陈旧草稿或无人被问及的阻塞时 `asks_hygiene_ok` 通过。还没有任务的层不通过。会话税与维护税在这里也未计量。

#### 计时口径：预算看截止时间，不看剩余时间（#271）

```text
budget          = deadline − created        (no deadline: uncapped)
judged_at       = closed | result.at | updated | created, for a closed task; else now
wall_total      = judged_at − created
ask_open_sum    = union of sent-ask open spans, clipped at judged_at (`asks::waiting`)
wall_reachable  = max(0, wall_total − ask_open_sum)
clock_ok        = budget is uncapped or wall_reachable ≤ budget
```

**选了哪种口径，为什么。** 两种做法都行：按创建时的模式选预算，或直接与截止时间比较。评分直接与截止时间比较：预算是 `deadline − created`，任务创建时就固定。旧口径按**剩余时间**选模式，再拿**创建以来的时长**和该模式的小时数（blitz 1h、sprint 4h、standard 24h）比；三天的任务进入最后半小时会落到 blitz，却拿 71 小时的已用时长去比，于是明明按时也得到 `clock=FAIL`。按创建时的模式选预算能修掉这个例子，但 `deep`（超过一天）会没有上限（长任务永远抓不到超时），没有截止时间的任务也没有上限。截止时间才是任务被实际给予的时间，是否按时到达是任务开着时不会改变的事实。

**已关闭任务冻结在关闭时刻。** 已关闭任务（状态 `done` 或 `cancelled`，或记录带 `closed`）按 `closed` 评判——旧记录没有 `closed` 时依次退回 `result.at`、`updated`，最后退回 `created`。评分的每一部分都读这个时刻：墙钟区间到此为止，已发送请示的开放区间在此裁剪（之后才答复或撤回的请示不会拉长它），收件箱回放到该时刻（决定和催促只算当时已说且已归类的；之后再归类不会改变它），`dod_ok` 读关闭时记录的结论。以后再给已关闭任务打分，返回同一个分数。

**怎么读一份 Score。** `Wall` 带 `clock_rule`（现在是 `deadline`；旧分数是 `remaining-mode`）、`budget_seconds`（`deadline − created`，无上限时为 null）、`judged_at` 和 `closed`。`mode` 仍会打印作参考（评判时刻的时间模式），但不再决定预算。

**可比性与 `economics diff`。** 这次改动之前写的分数用的是 `remaining-mode`，没有 `clock_rule` 字段，读入时按 `remaining-mode` 处理。旧分数只和同为旧口径的分数可比，新分数只和新分数可比。`diff` 拒绝混用两种口径：`before` 与 `after` 口径不同时，`comparable` 为 false、`allow_keep` 为 false，理由里写明两种口径——用当前二进制把两边重新打分再 diff。`evolve keep --baseline` / `rsi adopt --baseline` 走同一道闸门，同样拒绝。对旧基线，delta 一行仍打印旧的 `remaining-mode` 标签，不会悄悄升级。

今天的账本行：人类注意力（消息 / 决定 / 催促）、协作（草稿/已问/已回答 + 等待秒数）。**会话税**按轮次由[轮次预算账本](#轮次预算预留结算对账a3-记账)计量，而不是由 `economics score` 计量；评分的会话税一行仍打印 `not metered (A3)`，维护税打印 `not metered (ratchet)`——不要编造数字。会话简报为聚焦任务带一行经济学信息。

### RSI 与 evolve：Score 作为适应度

经济学不做搜索。内层循环（`harness evolve`）和外层 RSI 宿主（候选 + 证据）提出改动；Score / ΔScore 决定一个提案能否被**保留**。

```text
baseline:  harness economics score --json > before.json
…change / replay…
after:     harness economics score --json > after.json
delta:     harness economics diff --before before.json --after after.json
keep:      harness evolve keep <id> … [--baseline before.json]
```

| 闸门 | 何时 | 规则 |
|---|---|---|
| 任务卫生 | 每次带任务的 `evolve keep` / `rsi adopt` | 如果该任务的 `asks_hygiene_ok` 或 `attention_ok` 失败则拒绝——请示陈旧或人超出决策预算时，不要增长手册/检查 |
| ΔScore | `evolve keep --baseline` / `rsi adopt --baseline` | 任一奖励指标从 true→false 则拒绝（`reward_regressed`）；两份分数口径不同（`comparable: false`）同样拒绝 |
| 测量 | evolve 已有 | 保留前必须 replay/settle 验证（不变） |
| Owner 决策 | evolve keep + RSI playbook/tool/config | 仍由人批准；RSI 从不自动写这些目标 |

`dod_ok` 在 keep 时可以为 false：增加检查正是改进完成标准的方式。会话/维护计量仍留待以后；外层 RSI 以 [`rsi check|adopt`](rsi-adapter.zh-CN.md) 落地，带有同样的适应度 Diff。

简报中的提示仍把 `harness economics` 指向该主题；可运行的命令是 `economics score` 和 `economics diff`。

### 轮次预算：预留、结算、对账（A3 记账）

会话税被命名却未被计量。一个**轮次（round）**来计量它：带绝对 token 上限和成本上限的实验轮，按路线图三个池 50/10/40 切分，以普通文件存放在 `<engineer home>/rounds/<round id>/`（无常驻服务、无网络）。`harness economics round --id <id> --tokens <n> --cost <usd>` 启动一轮；用 `--uncapped` 启动的轮次仅用于回放，永远不能派发。

```sh
harness economics round --id round-1 --tokens 200000 --cost 2.00
harness economics reserve --round round-1 --call c1 --run rsi-run-1 --candidate cand-1 --model sonnet --session rsi --tokens 40000
# ... dispatch the model call ...
harness economics settle --round round-1 --call c1 --input 40000 --output 4000 --cache-read 5000 --attempt 1 --event-id e1
harness economics round --id round-1 --effective rsi-run-1:cand-1
harness economics reconcile --round round-1
```

**每次模型调用只记录一次**：run、candidate、mainline、model、输入/输出 token、缓存读/写 token，以及计价时使用的定价版本。`calls.jsonl` 只追加；一次调用的状态由它折叠得出。`call_id` 是去重键——重试共享一个 `call_id`，重复的 `event_id` 是重复事件，当重试或第二个事件到达已结算的调用时，取较大值并把差额记为发现。一次调用只计费一次。

**先预留，后结算。** `economics reserve` 针对上限和会话份额写入 token 与成本上界；并发调用在任一方结算前就能看到彼此的预留。当上限或会话份额无法容纳这次预留（`over_budget`）、模型在轮次定价中没有价格（`unknown_price`）、调用已被预留或结算（`already_reserved` / `already_settled`）、调用用量或成本未知（`unknown_usage`），或轮次仅用于回放时，拒绝派发（退出 2，不写任何东西）。预留保存在账本中，所以重启后——新进程折叠同一个轮次——能看到死去的进程留下的所有预留，无法越过上限派发；这些预留仍可结算或释放。`economics release` 未使用地归还预留；`economics settle --usage-unknown` 记录一次运行了但用量未知的调用；`economics void` 在未知调用被核销后移除其预留。

**未知自成一类。** 没有用量、`"usage": null` 或模型没有价格的调用列在 `Unknown` 下，其预留上界继续占用上限，阻止进一步派发，直到迟到的用量事件补全它或被作废，并且绝不在 token 或成本上按零计。

**实际与估算分开。** 当厂商报告了成本（`--actual-cost` / `actual_cost_micro`）时结算为 `actual`；按轮次 `pricing.json` 对用量计价时为 `estimate`（每百万 token 的微美元，按模型，包括缓存读/写）。轮次会指明定价版本；内置列表只是占位符。

**50/10/40 结算。** 每个会话的上限是轮次上限的份额：`rsi` 50%、`seller` 10%（Storyteller & Seller）、`org` 40%（Organization & Ecosystem）。每次已结算调用只向它点名的会话计费一次。对账按会话和按交付（`run:candidate`，主线改动为 `mainline:run`）列出 token、实际成本、估算成本以及**每次有效交付的成本**——只有标记为有效的交付（`round --id <id> --effective <delivery>`）才计入——并点名**零交付**情况：有开销但没有有效交付的交付及其花费。没有有效交付时，每次交付成本为 `n/a`，绝不除零。一个交付只标记一次有效：再标不写任何东西。`harness worker deliver` 会自己把它的交付键标在 worker 的轮次里（[worker 记录](worker-record.zh-CN.md#命令)），所以调度器在 worker 记录里记下交付时，这里也已记下；同时再跑 `round --effective` 也只计一次。

**离线回放。** `economics reconcile --round <id> --offline --events <file|json|->` 在轮次的上限和定价上回放原始用量事件（JSON 数组、对象或 JSON Lines）：去重重试和重复事件，单独保留未知项，不写任何东西，也不派发任何东西。它也能在未封顶轮次上工作，这是未封顶轮次唯一能对账的方式。

带重试、重复事件和未知用量的样例在 `rust/src/economics/ledger/tests.rs`（`offline_replay_dedupes_retries_and_duplicates_lists_unknown_apart_and_writes_nothing`），预留/结算/重启的顺序在该模块的其他测试中，50/10/40 示例结算（含实际与估算、每次有效交付成本与零交付）在 `the_50_10_40_example_settlement_separates_actual_from_estimated_and_lists_zero_delivery`。

### 把 Agent 会话计入轮次

Claude Code 和 Codex 会话都不再需要有人手敲 `settle`。在会话启动的环境里把它绑定到一个轮次，harness 已经安装的 hook 就会在每轮之前预留、并从工具自己的记录里逐次结算模型调用：

```sh
harness economics round --id round-2 --tokens 2000000 --cost 20 --pricing pricing.json
export HARNESS_ROUND=round-2 HARNESS_ROUND_POOL=rsi   # HARNESS_ROUND_RUN 命名 run（默认 claude-<session id>）
claude                                                # 每轮：提交提示时预留，Stop 时结算
codex                                                 # 或者：提交提示时预留，每次模型请求结束时结算
harness economics reconcile --round round-2
```

没有指明轮次的会话不计量，也不写任何东西。harness 读不到用量的工具，其会话会在提示时被拒绝，而不是不计量地花费。

**来源：Claude Code。** 每个 hook 事件都带着会话转录的路径（`transcript_path`）。每条 assistant 记录都带着 API 响应的 `message.id`、`model` 和 `usage`（`input_tokens`、`output_tokens`、`cache_read_input_tokens`、`cache_creation_input_tokens`），由 Claude Code 按 API 的回复写入。这是最便宜又可靠的记录：不用包装、没有估算，且会话恢复后 message id 不变。每条消息是一次调用 `claude:<message id>`，以 run 的名字计入 `HARNESS_ROUND_POOL`。时间戳早于轮次创建时间的记录不计入该轮；Claude Code 自己的错误提示（`<synthetic>`）不是模型调用。

**每轮之前**（提示 hook）：先结算转录里已有的调用，再按轮次定价里最贵的单价预留 `HARNESS_ROUND_TURN_TOKENS` 个 token（默认 200 000）作为本轮预留。轮次容纳不下——超过上限或池份额、有用量未知的调用未处理、仅回放的轮次、没有指明池——提示就会带着原因被拒绝，不发生任何模型调用。Claude Code 没有每次 API 调用之前的 hook，所以“轮”是能拒绝花费的最细粒度；超出预留的一轮照样被记录。

**每轮之后**（Stop、SessionEnd）：每条新消息按其模型和 token 结算，用轮次定价计价，然后释放本轮预留（stop 门禁让本轮继续时保留预留）。读不到用量的消息结算为未知，占用本轮上界——绝不为零——并阻止下一轮，直到被作废（`harness economics void`）。让轮次越过上限的调用照样记录；下一次提示会被拒绝。

**去重。** 写成多行的一条消息是一次调用。结算的 event id 带着数值，所以同一用量再次出现——hook 触发两次、恢复的会话在新转录里重复历史、读取游标丢失——不写任何东西；同一消息出现更大的数值时折叠进来，只计费一次。每个转录一个游标（轮次里的 `sources.json`），避免重复读取。

**定价。** Claude Code 写的是完整模型 id（`claude-sonnet-4-5-20250929`）；内置定价只列 `opus`、`sonnet`、`haiku`，且不猜名字。启动轮次时请给出列有这些 id 的定价，否则每次调用都会以未知成本结算并阻止下一轮。

**来源：Codex。** Codex 不写在文件里，而是用 hook 上报用量，而且更细：它的 `PostModelRequest` hook 每次模型请求触发一次，带着服务商自己的数字——`token_usage`（`input_tokens`，其中已经含 `cached_input_tokens`，另有 `cache_write_input_tokens` 和 `output_tokens`）、`response_id`、`model`、`request_id` 和 `attempt_number`。`harness integrate codex` 把它作为第七个 hook 接线；会话没有指明轮次时它立刻返回。每次请求是一次调用 `codex:<response id>`（服务商没给 response 时是 `codex:<request id>#<attempt>`），所以重试与模型回退是各自独立的调用，而压缩（同样花钱）会带着 `kind` 记在调用上。结算发生在每次请求结束时，所以一轮停下来时已经没有什么可读：Stop 只负责把本轮预留还回去。被取消或失败的 Codex 请求不带 `token_usage`；它结算为未知，绝不为零，于是阻止下一轮，直到被作废。这就是不编造数字的代价。

采样类 hook 拒绝不了任何事情——Codex 把模型请求 hook 的输出当作诊断信息——所以拒绝一轮的位置仍然是提示，和 Claude Code 一样。

**子 Agent。** 任务 Agent 的调用花的是同一份预算，harness 把它们计入派生它的那个会话的轮次，作为各自独立的调用，并在账本里标明是哪个 Agent 发起的（`made by subagent <agent> of this session`）。没有子轮次：两个工具都没有给子 Agent 自己的预算、上限或 session id，所以给它造一个轮次只会是发明。Claude Code 把子 Agent 的消息写进同一份转录，标记 `isSidechain: true`，各带自己的 `message.id`；Codex 则把 Agent 标在请求本身上（`agent_id`、`agent_type`）。两边都按服务商给的 id 去重，所以子 Agent 的用量只算一次，且绝不会和父会话的重复计算。

**集成层级。** 用按每个工具真实记录形状写的合成样例测试——一份 Claude Code 转录、一个 Codex `PostModelRequest` 事件（`rust/src/economics/meter/fixtures/`，测试在 `rust/src/economics/meter/tests.rs`：重复事件、恢复的会话、未知用量、子 Agent 的调用只算一次、没有轮次的会话、超额拒绝，经过真实的 hook 入口）。**未验证：** 两个工具的真实会话。Codex 的形状取自 Codex 公开的 hook 约定（`codex-rs/hooks/src/events/model_request.rs`、`codex-rs/protocol/src/protocol.rs`），不是来自一次 Codex 运行；Claude Code 的形状取自作者机器上的 2.1.42 转录。在你自己机器上看到它结算之前，请把 Codex 计量当作「按约定构建」——并且记得集成后在 `/hooks` 里信任 Codex 的 hook，否则它根本不会运行。

### 解法

**解法**是 harness 的运营层——让高 R 策略成为顺路、让低 R 策略默认失败的机制集合：

| 案例暴露的失败 | 解法机制 |
|---|---|
| Agent 停下等到有人说「继续」 | 停止闸门；任务只有人发话才能放下 |
| 没有证据就说「完成」 | 完成标准 + 引用证据的断言（**A11**） |
| 一个巨型会话 | 交接、通道、flash 工单、小约定 |
| 外部需求发现太晚 | 请示先行（**A10**）；看板区分等待与工作 |
| 人被状态淹没 | 收件箱归类；金字塔报告；决策消息预算 |
| 工具链反复重学 | 一次学会写进工具（**M14**）；降低维护税 |

harness 不是奖励的给出者，也不是业务品味的评估者。它是**解法的脚手架**：最大化你所接入的模型被评估打分并朝奖励塑形的机会。换模型；保留 R、E 和闸门。

## hotel-benefits 案例如何给每本账定价

路线图对照[一个耗时二十五天的真实功能](case-hotel-benefits.zh-CN.md)来评判。那里的数字就是价目表；本页只把它们映射到账本。

| 账本 | 案例付了什么 | 在 harness 下两小时对这本账意味着什么 |
|---|---|---|
| 会话税 | ~79 亿输入 token 对比 ~2300 万输出（≈340∶1）；平均响应 ~29 万 token；236+ 次压缩；一个 593 小时的会话 | 每个通道用新上下文；flagship 思考、flash 执行；按任务和层级记账 token 与成本（**A3**，尚未计量） |
| 维护税 | 32 个检出；每次重学工具链；十九次接管粘贴 | 一个工作区根；学会的 setup 一次变成工具（**M14**）；常驻文本保持小 |
| 人类注意力成本 | 159 条人类消息（61% 不足 40 字符）；23 条裸「continue」催促；20 次成功声称后的纠正 | 最多五条决策消息；停止闸门结束催促循环；断言引用证据；报告一次通过金字塔 |
| 协作成本 | 外部请示第三周才发现；供应商和权限阻塞逐个浮现；第一次真正评审在第 18 天 | 前几分钟就发出请示；等待时间从一开始就在看板上；剩余工作与等待他人分开计数 |

产能从未缺失：十个通道以温和的速率跑两小时，输出 token 足够写代码和测试。会话形态烧掉了会话税；催促循环烧掉了人类注意力。模型质量不是稀缺资源。

闲置墙钟时间（76%，没人在跑）是一个**拆分信号**：花在等待未决请示或外部方的那部分 → 协作成本；花在负责人仍持有一个未阻塞线程并点 continue 的那部分 → 人类注意力成本。案例混合了两者；harness 必须在看板上把它们分开。

## 今天强制的、今天建议的、计划在 0.3 的

| 关注点 | 今天 | 类型 | 下一个机制 |
|---|---|---|---|
| 常驻加载的约定 | 受测试字符预算的十几条规则；手册按需加载 | 强制（大小）/ 建议（内容） | 守住预算；不缩小别的东西就不扩大常驻面——见[架构](architecture.zh-CN.md#常驻加载的文本要小) |
| Flagship 与 flash | 角色 → 分层 → 运行器；带工单的 `harness delegate`；带预留/结算的轮次预算上限（A3） | 支持 / 强制（轮次） | **A3**：按任务和层级从 Agent 报告里计量 token、成本和时间；时钟旁按时间模式给出预算；在 standard 和 deep 模式下，机械工作要么委派，要么带理由豁免——[设计纲要](design-brief.zh-CN.md) |
| 时间模式 | 简报携带模式；深度和等待是建议 | 建议 | **A9**：通道、批准等待、验证深度的硬数字 |
| 人工盯守 | 停止闸门；收件箱归类 | 强制 / 支持 | 看板上时钟旁可见的人类消息预算；按在场状态设硬等待预算 |
| 完成断言 | 停止闸门；断言上的证据 id（**A11**） | 强制 | — |
| 等待他人 | 作为记录的请示；看板列（**A10**） | 强制 | — |
| 手册膨胀 | 测试套件中的大小预算和「点名一条 harness 命令」 | 强制 | — |
| 仓库 harness 体量 | 在 harness 之外；项目 `AGENTS.md` 和本地门禁 | — | 可选的项目棘轮；不属于 0.3 核心 |

不要把 **A3** 上的「部分」读成「自动计量」。轮次的 token 与成本账本已经存在：当宿主在模型调用前调用 `economics reserve`、调用后调用 `economics settle` 时会强制上限；绑定到轮次（`HARNESS_ROUND`）的 Claude Code 或 Codex 会话会按轮预留、并从工具的记录逐次结算，子 Agent 的调用也在内；普通会话和其他 Agent 工具不计量。评分的会话税一行保持 `not metered (A3)`。计数型人类注意力预算也一样：案例定义了目标（五条决策消息）；看板还不显示花费。

## 本页不是什么

与[设计纲要](design-brief.zh-CN.md#未覆盖的内容)相同的边界：

- 不是 Windows 或沙箱的故事。
- 不替代 CI：harness 记录本机跑了什么；合并策略仍由你决定。
- 不声称协作成本能压缩到零：供应商账号修复、评审队列和真实订单按设计留在两小时工程师预算之外——它们必须作为请示出现，而不是第三周才发现的意外等待，也不能被误读为负责人「不够努力」（那是把协作成本和人类注意力成本混为一谈）。

## 接下来去哪

- [已落地的评估](#已落地的评估)——`harness economics` / `--json` / `diff`
- [轮次预算](#轮次预算预留结算对账a3-记账)——`round` · `reserve` · `settle` · `release` · `void` · `reconcile`
- [把 Agent 会话计入轮次](#把-agent-会话计入轮次)——`HARNESS_ROUND`，从 Claude Code 或 Codex 的记录结算
- [RSI 与 evolve](#rsi-与-evolvescore-作为适应度)——ΔScore 作为保留门槛
- [命令参考](cli.zh-CN.md)——`economics` 在其他命令中的位置
- [基准案例](case-hotel-benefits.zh-CN.md)——实测的 25 天运行与十三个原因
- [设计纲要](design-brief.zh-CN.md)——**A3**、**A9**、**M11**，以及把它们变成机制的版本
- [工程方法](methodology.zh-CN.md)——`token-efficiency` 和其他手册
- [架构](architecture.zh-CN.md#常驻加载的文本要小)——为什么常驻约定保持简短
