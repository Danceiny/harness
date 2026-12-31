# REC-05 · 按实际损害和就绪状态调度全局任务（issue #423）

**结论：宿主传入有序事件流，本实验只读地算出「现在该启动哪些单元、按什么顺序、为什么」，并给出一个可以验证的不饥饿界——一个单元就绪等待满 `promote_after` 后被提升，此后任何比它晚就绪的单元都不会排在它前面。**
跨任务的相同请求合并成一个单元、只占一个槽位；「实际损害」取自事件流里观察到的 `harm`，不取请求上的 P0/P1 标签，并沿「谁卡住了谁」传给挡住它的单元；
就绪单元先排已提升的、再按损害从大到小，同时运行的单元不超过 `max_concurrent`；每个单元都带等待年龄、损害来源和排序理由。
82 个测试、17 个夹具（2 个合成、15 个失败反例）、2 个闭环场景全部通过；对实现做的 36 种故意破坏逐一被测试拦下。
回放基线（`fixtures/`、`scenarios/`、`results/` 与 `policy.json`）按路径和内容在运行前后比对，故意改写、增删或改名任何一个文件都会失败；只有显式 `--update <样例名>` 写入，且只动命中的那个样例。

本实验**不派发任何东西**：不启动进程、不发通知、不建任务、不写证据、不调用 `harness`、不改 Rust 产品代码、不读墙上时钟、不触碰真实 `~/.harness`。
它只读事件流、输出计划；启动单元是宿主的事。

本实验是父路线图 #418 第一阶段的一部分：本地可回放、只读的调度决策，宿主传入有序事件、消费最新待办。

## 它怎么决定

- **单元**：一个单元是一件要做的事，键是 `what` 加全部 `scope` 字段（按字段名排序），例如 `verify-deploy:env=prod,repo=web,sha=r1`。
  键由调度器从内容算出，宿主不传键；宿主在 `start` / `done` 里回传这个键。
- **合并**：不同任务请求同一个键，是同一个单元——只算一次、只占一个槽位，合并记录进 `merges`（谁、哪条事件、和谁合并）。同一任务重复请求只记一条（`duplicates`）。
- **就绪**：单元的前提（`requires`）全部被宿主报告成立（`satisfied`）才就绪；合并单元等的是**所有**请求者的前提的并集。
  前提被撤回（`unsatisfied`）就回到阻塞，等待年龄重新算。
- **实际损害** = 这个单元服务的任务正在承受的损害 + 被它卡住的任务正在承受的损害，按任务去重求和。
  损害只在事件流里观察得到（`harm` / `cleared`），标签、名字、优先级都不算。每个任务只算一次：既请求了它、又排在它后面的任务也只算一次。
- **排序**（只排就绪单元）：
  1. 运行中的单元占着槽位，不参与排序；
  2. 已提升的（等待 ≥ `promote_after`）排最前，按就绪先后；
  3. 其余按实际损害从大到小，同损害按就绪先后，再按键；
  4. 阻塞的单元不派发，只说明在等什么。
- **并发**：计划只派发前 `max_concurrent − 运行中` 个；排不上的记为暂缓，并点名占了槽位的单元。
- **可解释**：每个单元带 `waiting`（等待年龄）、`damage.sources`（哪个任务、几级、被谁卡住）、`ahead` / `behind`（前后邻居和理由：`a-promoted` / `more-damage` / `older` / `key-order`）、
  `decision`（`dispatch` / `defer` / `blocked` / `running` / `done` / `withdrawn` / `withheld`）和给人看的 `reasons`。相邻两个就绪单元之间总有一条理由，测试逐对核对。

## 事件格式

事件是 JSON 对象；`schedule.py replay` 接受 JSON 数组、带 `events` 的对象、单个对象或 JSON Lines。

| 字段 | 适用 | 说明 |
|---|---|---|
| `seq` | 全部 | 整数顺序号，严格递增。重复 → `duplicate-seq`；倒退 → `seq-regression` |
| `at` | 全部 | RFC3339 时间戳，必须带时区。倒退 → `time-regression`；相等允许 |
| `id` | 全部 | 事件唯一 id。重复 → `duplicate-id` |
| `origin` | 可选 | `real` / `annotated` / `synthetic`：事件来源，缺省 `unspecified`，报告按来源计数 |
| `task` `what` `scope` | `request` `withdraw` | 任务 id、做什么、关于什么（`scope` 至少一个字段）。键 = `what` + 排序后的 `scope` |
| `requires` `priority` | `request` | 前提引用列表（可空）；声明的优先级 `P0`–`P3`（只是标签，不参与排序） |
| `ref` | `satisfied` `unsatisfied` | 某个前提成立 / 不再成立。引用可以是单元的键，也可以是宿主自己命名的事实（如 `merge:web#12`） |
| `task` `severity` `evidence` | `harm` | 任务正在承受的损害，1–5；后到的观察覆盖先到的 |
| `task` | `cleared` | 任务的损害结束 |
| `key` | `start` `done` | 宿主启动 / 结束了哪个单元 |
| `result` | `done` | `done`（默认）/ `failed` / `aborted` |

其他字段一律忽略（`follow.py` 用的 `estimate` 也是）。名称限 `[A-Za-z0-9][A-Za-z0-9._/-]*`，引用限无空白字符串，保证键能读回来。

## 不饥饿：规则、界与反例

**规则**：就绪单元等满 `promote_after` 秒即被提升；提升车道里按就绪先后排队，不看损害。

**界**：一个单元 U 只要一直就绪、没被撤回——

1. 抢在 U 前面启动的，只可能是「比 U 早就绪的单元」，和「在 U 就绪后**不到** `promote_after` 秒内才就绪的单元」；
2. U 被提升之后，任何比 U 晚就绪的单元都不会先于 U 启动；排在 U 前面的只剩比 U 早就绪的单元。

所以抢跑者的数量不超过在 `[U 就绪, U 就绪 + promote_after)` 这段时间里就绪的单元数。
**为什么成立**：提升时刻 = 就绪时刻 + `promote_after`，随就绪时刻单调；提升车道内先到先服务；未提升的单元整体排在提升车道之后。
`follow.overtaking()` 按每次启动记录（启动序号、就绪时刻）逐对检查这一条，测试在洪峰和长时间混合运行上都跑过。

**时间上的界**（依赖宿主，不是调度器的保证）：若每个单元耗时不超过 D、宿主总是把空闲槽位填满，则 U 最迟在
`U 就绪 + promote_after + ⌈前方单元数 / max_concurrent⌉ × D` 启动。

**反例**（`scenarios/flood.json`，1 个槽位）：损害 5 的单元从 08:00 起每 20 分钟来一个、每个耗时 30 分钟，一个零损害的单元 08:00 就绪。

| 排序 | 零损害单元何时启动 | 抢跑者 |
|---|---|---|
| 本规则（4 小时提升） | 12:00 整——就绪满 4 小时、槽位一空 | 7 个，全在 08:00–12:00 之间就绪 |
| 只按损害（关掉提升） | 20:00——12 小时的洪峰结束后 | 23 个 |

洪峰不停就永远不启动：把洪峰拉长到 24 小时，同样的规则下它被 71 个单元抢跑，到次日 20:00 才启动。

`counter-starvation.json` 是同一件事的手写小样（等待满 1 小时后越过损害 5 的单元先走）。

## 拒绝、撤回与序列缺口

| 原因 | 何时 |
|---|---|
| `malformed` | 缺字段、类型不对、时间戳没有时区、`scope` 为空、`severity` 越界等 |
| `duplicate-seq` / `duplicate-id` | 顺序号或 id 已被接受过（重投递同一个事件也算） |
| `seq-regression` / `time-regression` | 顺序号或时间戳倒退 |
| `missing-reference` | 启动 / 结束 / 撤回指向流里没有的东西 |
| `conflict` | 启动没就绪或正在运行的单元、结束没在运行的单元、同一任务用不同前提重复请求、撤回已撤回或已被服务的请求 |

被拒绝的事件不改变任何状态，只进 `rejected` 和 `audit`。事实、请求、损害换 id 重述都不重复计数。

**序列缺口不给待办**（fail-closed）：交付过的顺序号之间有洞，`dispatch` 为空、每个就绪单元的 `decision` 是 `withheld`，但单元、合并、拒绝照常列出，宿主能看出漏了哪一段。
全局调度里漏掉一条 `start` 会重复派发，漏掉一条 `unsatisfied` 会在已撤回的前提上派发，漏掉一条 `withdraw` 会派发没人要的工作——都不是安全方向。
被拒绝的事件不算洞（它交付过了）。宿主补齐后重放整条流即可：本实验在两次运行之间不保留状态。

> 与同路线其他实验的约定：事件信封（`seq` / `at` / `id` / `origin`）和「键由调度器从内容算出」沿用 REC-01；
> 缺口处理与 REC-02（照常比较）相反、与 REC-03（整条拒绝）同向但更克制——REC-05 仍然给出诊断，只是不给待办。#418 评论里点名的这个分歧，在这里是明确选边并写进 `policy.json` 的。

## 夹具、场景与故意破坏

每个夹具自带手写的 `expect`，`replay.py` 逐字段核对；带 `steps` 的夹具还核对「前 N 条事件之后」的计划。
`expect` 按规则写，不照抄运行结果：核对时发现不一致的，逐条分析是规则理解错了还是实现错了，改的是错的那一边。

| 夹具 | 是什么 |
|---|---|
| `synthetic-basic` | 两个任务要同一次部署检查 → 合并；一个单元等在它后面；第三个已就绪且在承受损害 |
| `synthetic-blocked-behind` | 三个验收串成一条链；后面任务的损害传给挡住它的单元；上游被宿主报告成立后逐个就绪 |
| `counter-merge-revision` | 修订或环境不同的三次检查，粗键会把它们合并成一个 |
| `counter-merge-same-task` | 同一任务请求两次并把自己改成 P0；按请求数算损害会翻倍；不同前提的重复请求被拒 |
| `counter-merge-prerequisites` | 两个任务给同一次检查写了不同的前提；只留第一条会提前一分钟派发 |
| `counter-merge-withdraw` | 合并单元逐个失去请求者：剩一个时继续、最后一个在运行中离开时变成孤儿、完成后又有人要时重开 |
| `counter-concurrency` | 宿主在两个槽位满时启动第三个：不被拒（拒了调度器就不知道它在跑），报告 `over_limit` 且不再派发 |
| `counter-starvation` | 零损害单元等满 1 小时后越过损害 5 的单元先走 |
| `counter-label` | 标 P0 的那个损害更小；损害清除后顺序跟着变（不是请求时的快照） |
| `counter-explain` | 顺序本身说明不了原因：派发的那个损害最小、损害最大的排第二、第三个的损害不在自己的任何请求上——每行都点名原因 |
| `counter-out-of-order` | 迟到的事件、已被占用的顺序号、倒退的顺序号各被拒，计划照常给出 |
| `counter-duplicate` | 同一事件重投、id 复用、请求 / 事实 / 损害换 id 重述：都不重复计数 |
| `counter-missing-event` | 启动未就绪的、结束没启动的、撤回没请求过的、启动没人要的、结束两次、服务后撤回：都被拒 |
| `counter-gap` | 3 号没到：不给待办；被拒的事件不算洞 |
| `counter-deadlock` | 两个单元互相等待：都不派发，点名环路，双方的损害各算一次 |
| `counter-failed-attempt` | 失败或被中止的单元立刻重新就绪、等待重新算、失败次数记着 |
| `counter-stale-slot` | 启动 10 小时没报完成的单元仍占着唯一的槽位：只标记，不自动释放 |

| 场景（闭环，`follow.py`） | 是什么 |
|---|---|
| `flood` | 1 槽位、损害 5 的请求每 20 分钟一个、每个 30 分钟；零损害单元在 12:00 启动 |
| `burst` | 2 槽位、30 分钟提升；9 个损害各异的单元，损害晚到、清除、请求在运行中撤回 |

`tests/mutants.py` 把实现改坏 36 种（键太粗、重复计数、只留第一条前提、不提升、提升晚一秒、阻塞的也排、并发上限被忽略、超限被拒、
理由被删、理由说错、缺口不拦、读墙上时钟、`done` 顺带满足前提……），每一种都至少让一个测试变红。

## 只读与固定时钟

- 折叠过程不打开任何文件、不启动任何进程（测试里把 `open`、`os.open`、`subprocess.Popen`、`os.system` 都换成会报错的桩）；
  `schedule.py` 只导入 `argparse json re sys collections datetime`。
- 命令行只写标准输出：在临时目录里放一个假的 `harness` 和一个 scratch `HARNESS_HOME`，运行前后目录树逐文件一致，假 `harness` 没被调用。
- 不读墙上时钟：等待年龄按 `--now` 或最后一条被接受事件的时间算；测试把 `datetime` 换成 `now()` 会报错的类再跑一遍。
- 同一输入两次运行逐字节相同（另进程、换 `PYTHONHASHSEED` 复算）。
- 回放基线按路径和内容守护（E1，[#722](https://github.com/Danceiny/harness/issues/722)）：`results/baseline.json` 记下 `policy.json` 与 `fixtures/`、`scenarios/`、`results/` 下每个文件的 SHA-256（不含本文件）。常规回放在运行前后各读一次路径与内容，并在运行后再对一次清单；改写、添加、删除、改名（显示为 `deleted:` 加 `added:`）或运行期间被写入的任何一个基线文件都会失败并点名路径，退出码 1。旧的全量 `--write` 已移除，只有在显式给出 `--update <样例名>` 时 `replay.py` 才写，且只写该样例在 `results/replay.json` 的条目与它改动到的清单摘要；未知样例、多个 `--update`、所选之外有任何基线文件变化、所选样例期望不成立、其他样例录制已过期，或清单缺失，都会被拒绝且不写任何文件。`rust/tests/support/baseline.rs` 的 golden 语料守护（`HARNESS_GOLDEN_ACCEPT=<case id>`）是同一规则在另一回放上的已有实现。

## 复现

```sh
sh experiments/rec-05/replay.sh                       # 测试 + 17 个夹具 + 2 个场景，末行可断言
python3 -B experiments/rec-05/tests/test_rec05.py     # 82 个测试，逐个打印 ok - <名字>
python3 -B experiments/rec-05/replay.py               # 夹具与场景对着各自写好的期望；比对基线路径与内容；与 results/replay.json 不一致即失败
python3 -B experiments/rec-05/replay.py --update <样例名>  # 只重录一个命名样例的结果（如 counter-gap），其余基线文件动了就拒绝
python3 -B experiments/rec-05/schedule.py replay experiments/rec-05/fixtures/counter-starvation.json --text   # 人读的一页
python3 -B experiments/rec-05/follow.py experiments/rec-05/scenarios/flood.json                                # 参考宿主的时间线
python3 -B experiments/rec-05/tests/mutants.py        # 36 种改坏的实现逐一跑红（约 3 分半，不进 make verify）
cd rust && cargo test --test rec_05                   # 接入 make verify
```

末行：

```text
rec05-replay-ok fixtures=17/17 steps=26 scenarios=2/2 events=121 accepted=108 rejected=13 units=40 merged=4 tests=82/82
```

记录证据用 `harness prove --label rec-05 -- sh experiments/rec-05/replay.sh`（在临时 `HARNESS_HOME` 下）。

## 集成边界：宿主要保证什么

`policy.json` 在第一次运行前写定（引擎里的常量由测试钉在这份文件上），其中写明：

1. **流是完整、有序的**，从调度纪元开始。本实验两次运行之间不保留状态：有缺口就整条重发。
2. **宿主放置每条事件**：`seq` 是它的顺序，`at` 是它的时钟。
3. **宿主执行计划并回报 `start` / `done`**。它可以启动计划之外的单元；报告会说 `over_limit`，并在回到上限以内之前不再派发。
4. **`done` 只释放槽位，不满足任何前提**：单元产出的东西成立时，宿主要单独报 `satisfied`。
5. **失败或被中止的单元立刻重新就绪，没有退避**：一直失败的单元会一直占槽位，直到宿主撤回请求或修好它。
6. **合并单元等所有请求者的前提**：一个反复成立 / 不成立的前提会让整个单元反复回到阻塞，等待年龄对所有人重新算。
7. **损害只取决于宿主报的 `harm`**：没观察到的损害不计入；本实验不从标签、名字、优先级推断损害。
8. **本实验不知道一个单元要花多久**：`estimate` 等字段调度时一律忽略（只有 `follow.py` 拿它模拟耗时）。

## 不保证什么

- 没有时间上的界，除非宿主给出工作耗时的上界：计划限制的是「有多少单元能排在某个单元前面」，不是「它们要多久」。
- 对没就绪的单元没有界：前提没人满足，它就一直等，报告只负责说明它在等什么。
- 不防宿主无视计划：启动不在 `dispatch` 里的单元会被接受并报告，不会被拦下。
- 不判断某次派发事后看对不对：只按当时观察到的事实排序。

## 未做（按 #423 第一阶段范围外）

- **没有真实历史回放**。本实验的输入——损害观察、启动与结束——在现有历史记录里并不存在；两仓历史回放要等宿主把真实事件按本格式导出。
  仓库里所有样本都是合成的，没有任何私有原始数据。父路线图提到的第二个仓库是私有仓库，没有获授权的脱敏导出，未纳入。
- **没有第二阶段**（#418 的跨任务资源分配）、没有实时通知、没有自动执行动作、没有接入任何真实来源。
- **没有改产品代码**：`rust/command-line.txt` 与 `harness` 行为未动；`make verify` 只多跑 `rust/tests/rec_05.rs`。
- **闭环场景里的启动是模拟动作**：它们用来检验计划自身的承诺（并发上限、不饥饿界），不能用来推算实际节省的人时。
- **`promote_after` 的默认值（4 小时）是策略选择**，不是从数据标定出来的；宿主按上面的界自己定。

## 交付物

| 文件 | 内容 |
|---|---|
| [`policy.json`](policy.json) | 冻结的策略：默认值、损害刻度、排序、饥饿界、缺口规则、集成边界、不保证什么 |
| [`schedule.py`](schedule.py) | 纯折叠 `decide(events, now=None, policy=None)`、`todo()`（给宿主的轻量待办）、命令行 `replay`（只读） |
| [`follow.py`](follow.py) | 参考宿主：严格照计划启动、到点报 `done`；`overtaking()` 逐对检查不饥饿界 |
| [`replay.py`](replay.py) / [`replay.sh`](replay.sh) | 夹具与场景回放：逐字段核对 `expect`，与 `results/replay.json` 比对；按 `results/baseline.json` 守护基线的路径与内容；`--update <样例>` 只重录命名样例；一条命令，末行可断言 |
| [`tests/test_rec05.py`](tests/test_rec05.py) | 82 个测试 |
| [`tests/mutants.py`](tests/mutants.py) | 36 种故意破坏，逐一应被测试抓住 |
| [`fixtures/`](fixtures/) | 17 个夹具：2 个合成、15 个失败反例 |
| [`scenarios/`](scenarios/) | 2 个闭环场景 |
| [`results/replay.json`](results/replay.json) | 17 个夹具、2 个场景的完整结果（可与下次运行逐字节比对） |
| [`results/baseline.json`](results/baseline.json) | 回放基线清单：`policy.json` 与 `fixtures/`、`scenarios/`、`results/` 下每个文件的 SHA-256（不含本文件） |
| [`../../rust/tests/rec_05.rs`](../../rust/tests/rec_05.rs) | 接入 `make verify` |
