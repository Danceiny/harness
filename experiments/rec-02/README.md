# REC-02 · 检测没有新增证据的重复复查（issue #420）

**结论：判定已经能离线回放、只读、固定时钟地给出「改变策略」提示。** 同一验收缺口的相邻两轮之间没有新增证据，就输出一条提示，写明缺口 id 和这两轮；重复投递不计轮次；新一轮带来新证据就重置；乱序或内容冲突的流整条拒绝。
59 项测试、15 条样本回放全部通过；23 种故意改坏的实现逐一被测试抓住。真实历史回放（harness 项目本机 journal，2026-12-20 至 26，已脱敏）：218 轮、105 个缺口、113 对相邻轮次，其中 **97 对（85.8%）没有新增证据**。
它只是提示：不设门禁、不发通知、不写任务、不写证据、不调用 `harness` 二进制，也没有改动产品代码。

父路线图 [#418](https://github.com/Danceiny/harness/issues/418) 第一阶段：本地可回放的只读调度决策，宿主传入有序事件。

## 判定规则

规则名 `adjacent-pair-no-new-evidence`，对每个缺口各自比较：

| 情形 | 判定 |
|---|---|
| 第 k+1 轮引用的证据都在第 k 轮里（`S(k+1) ⊆ S(k)`） | 这两轮之间没有新增证据 → 提示「改变策略」，写明缺口 id 与第 k、k+1 轮 |
| 第 k+1 轮引用了第 k 轮之外的证据 | 有新证据 → 重置：计数从第 k+1 轮重新开始，结论回到「继续」 |
| 首轮 | 基线，不构成一对；只有一轮不提示 |
| 同一轮次记录原样再次到达 | 重复投递：不计轮次、不重复提示（幂等） |
| 轮次号变小，或时间早于上一轮 | 乱序：整条流拒绝，不产出任何判定 |
| 同一轮次号再次到达但内容不同 | 冲突：整条流拒绝，不猜哪份是真的 |
| 记录缺字段、轮次号不是正整数、时间不是 RFC3339 UTC、证据不是摘要 | 整条流拒绝 |

- **「连续两轮」指一对相邻轮次**（前一轮、后一轮），后一轮没有引用前一轮之外的证据。issue 原文的「连续两轮无新增」也可以读成「连续两轮各自都没有新增」（那要三轮才触发）；这里取两轮同证据即触发，因为交付要求里的合成流是「两轮同证据→触发」。
- **证据是集合**：顺序、重复、大小写、两侧空白都不影响；少引用一条也是没有新增；空集是合法的一轮（什么都没引用）。
- **重置**：每个缺口记 `last_new_evidence_round`（最近一次带来新证据的轮次）和 `rounds_without_new_evidence`（此后连续没有新证据的轮数）。每一对相邻且无新增的轮次各产生一条提示，按轮次到达顺序排列；宿主消费每个缺口最后一条（= 该缺口的 `verdict` / `trigger`）。
- **相邻比较，不是「从未见过」**：第 3 轮重新引用第 1 轮的证据、而第 2 轮没有引用它，按相邻比较算有新证据。宿主若要「从未见过才算新」，每轮给累计集合即可（见[集成边界](#集成边界)）。

## 输入与输出

输入是轮次记录的有序流：JSON 数组、单个对象、带版本号的信封（`harness.rec02.rounds/v1` + `rounds`），或 JSON Lines。字段与形状见 [`schema.json`](schema.json)，代码是权威，测试把 schema 钉在代码上。

| 字段 | 类型 | 说明 |
|---|---|---|
| `gap` | string | 验收缺口 id；只在同一缺口内比较 |
| `round` | int ≥ 1 | 轮次号；只需递增，不必连续 |
| `at` | RFC3339 UTC | 时间戳；同一缺口内不得倒退 |
| `evidence` | string[] | 这一轮引用的证据摘要集合；16–64 位十六进制，可带算法前缀 |

输出是 `harness.rec02.decision/v1`：`gaps[]`（每个缺口的轮数、重复投递数、`last_new_evidence_round`、`rounds_without_new_evidence`、`verdict`、`trigger`、逐轮 `trail`）和 `hints[]`（全部提示）。提示的机器字段是 `action: "change_strategy"`，`message` 是给人看的中文，写明缺口与两轮。
`evaluated_at` 是固定时钟：给了 `--now` 用它，否则用流里最晚的时间戳；模块不读墙上时钟。`input_digest` 把判定绑在它所依据的流上。

拒绝时退出码 2，stdout 是 `harness.rec02.refusal/v1`（`reason`、`detail`、出错的记录序号），不打印任何判定。拒绝原因共 11 种，列在 `schema.json` 里。

**证据条目必须是内容摘要，不能是每次运行新生成的 id。** id 每次都不同，按它比较永远看不到「没有新增证据」；路径、命令、自由文本同样拒绝——它们既不能比较，也可能带出私有内容。

## 运行

```sh
# 全部测试 + 全部样本回放，最后一行可断言；只读，不写任何文件
sh experiments/rec-02/replay.sh

# 单条样本：机器读的 JSON / 给人读的文本
python3 -B experiments/rec-02/decide.py experiments/rec-02/samples/two-rounds-same-evidence.json
python3 -B experiments/rec-02/decide.py --text experiments/rec-02/samples/two-rounds-same-evidence.json

# 被拒绝的流：退出码 2
python3 -B experiments/rec-02/decide.py experiments/rec-02/samples/out-of-order.json; echo $?

# 测试是否咬得住：23 种改坏的实现逐一跑红（要跑几分钟，不进 make verify）
python3 -B experiments/rec-02/tests/mutants.py

# 接入 make verify 的 Rust 测试
cd rust && cargo test --test rec_02
```

最后一行：

```
rec02-replay-ok samples=15 decided=11 refused=4 tests=59/59 real_gaps=105 real_rounds=218 real_pairs=113 real_no_new_pairs=97 real_pairs_with_a_record_between=16 real_share=85.8
```

## 合成流与失败反例

14 条合成流在 `samples/`，逐条对应 [`counterexamples.json`](counterexamples.json) 里的一条失败反例：一种看起来合理、但会判错的朴素实现。测试逐条断言 `expect`，所以这张表是活的。

| 反例 | 样本 | 朴素实现会怎么做 | 这里怎么做 |
|---|---|---|---|
| CE-01 | `two-rounds-same-evidence.json` | 按轮次计数，不看证据 | 两轮同证据 → 提示（第 1、2 轮） |
| CE-02 | `single-round.json` | 一轮和自己比 | 首轮是基线，不提示 |
| CE-03 | `new-evidence-resets.json` | 触发后一直挂着 | 第 3 轮有新证据 → 重置，回到「继续」 |
| CE-04 | `three-identical-rounds.json` | 只报第一对 | 每对各一条提示，连续轮数递增 |
| CE-05 | `duplicate-delivery.jsonl` | 每次投递都算一轮 | 重复投递 2 次不计：3 轮、2 条提示 |
| CE-06 | `out-of-order.json` | 悄悄排序或按到达顺序比 | 乱序整条拒绝 |
| CE-07 | `timestamp-backwards.json` | 不看时间 | 时间倒退整条拒绝 |
| CE-08 | `conflicting-redelivery.json` | 后到的覆盖先到的 | 同轮号不同内容 → 拒绝 |
| CE-09 | `fresh-ids-not-digests.json` | 比较证据 id | id 不是摘要 → 拒绝 |
| CE-10 | `interleaved-gaps.json` | 整条流混在一起比 | 按缺口各自比较 |
| CE-11 | `subset-round.json` | 比较集合是否相等 | 少引用也是没有新增 → 提示 |
| CE-12 | `resurrected-evidence.json` | 按「从未见过」判断 | 按相邻比较：算有新证据 |
| CE-13 | `empty-evidence.json` | 把空集当「没有数据」跳过 | 两轮都没引用证据 → 提示 |
| CE-14 | `gap-in-numbering.json` | 要求轮次号连续 | 1 和 3 照常比较，提示写明第 1、3 轮 |

## 真实历史样本

[`samples/real-harness-history.json`](samples/real-harness-history.json) 是脱敏后的真实历史：harness 项目在本机的 journal（`dod.check` 与 `evidence` 事件）加该项目的证据索引，时间 2026-12-20 至 26，整段取用、没有挑选。它由 [`extract_real.py`](extract_real.py) 从标准输入推导而来，样本里记着推导规则和计数。

- **一轮** = journal 里一条该验收项仍在失败列表里的 `dod.check` 事件；journal 不记轮次号，按时间顺序编号。完全相同的检查事件、以及同一缺口在同一秒内的两轮，各算一次（日志分辨不出重投和一秒内的两次检查，从保守）。
- **一轮的证据集合** = 该任务在这一轮时刻及之前的全部证据记录的**内容摘要**（`command`、`exit_code`、`head`、`label` 的摘要，截断到前 16 位十六进制；不含时间与耗时——跑得更久不是新证据）。
- **脱敏**：缺口 id 是 `gap-<项目|任务|验收项 的摘要前 12 位>`；证据 id、命令、git head、任务标题、会话 id、项目名都不写。验收项自身的 id（`verify`、`D1` 这类短标识）保留，否则无法区分「复查一条规则」和「复查一条命令」。测试逐项扫描样本，确认没有家目录、路径、任务 id、证据 id、会话 id、命令、邮箱，并核对验收项只有这 21 个。
- **快照**：样本是这段历史截至它最后一轮（2026-12-26T14:10:57Z）的切片。journal 还在增长（别的会话在继续记录），所以推导带 `--until`：同一份 journal 过一个月再读，只要带上同一个 `--until`，得到的字节相同。

```sh
# 参考宿主推导（需要原始 journal 与证据索引；只读，只读标准输入）
grep -h '"kind":"dod.check"\|"kind":"evidence"' "$JOURNAL" | cat - "$INDEX" \
  | python3 -B experiments/rec-02/extract_real.py --project harness --until 2026-12-26T14:10:57Z \
  | diff - experiments/rec-02/samples/real-harness-history.json
```

回放结果（测试钉住这些数）：

| 验收项 | 相邻轮次对 | 无新增证据的对 |
|---|---:|---:|
| approvals | 24 | 23 |
| contract | 24 | 23 |
| verify | 12 | 9 |
| D1 | 11 | 8 |
| handoff | 9 | 8 |
| rule-M-874 | 5 | 5 |
| D2 | 8 | 4 |
| D3 | 6 | 4 |
| reviewed | 4 | 4 |
| tested | 4 | 4 |
| rule-M-820 | 3 | 3 |
| committed | 1 | 1 |
| inbox | 1 | 1 |
| pushed | 1 | 0 |
| **合计** | **113** | **97（85.8%）** |

读法：

- 113 对里只有 16 对在两轮之间有证据记录，这 16 对都带来了新内容；**97 对无新增的轮次，两轮之间一条证据记录都没有**。这段历史里「没有新增证据的复查」不是「重跑了同样的检查、结果一样」，而是「什么都没重跑就又查了一遍」。
- 无新增的对近一半（46/97）落在 `approvals` 和 `contract` 上：这类验收项自己不产生证据，再复查多少次也不会有。对它们，「改变策略」的意思是换一条路去拿到缺的那件东西（人的决定、新的证据），不是再查一遍。
- 36 个缺口在最后一条轮次上处于「改变策略」，其余缺口的最近一轮带来了新证据或只有一轮。
- 摘要截断到 16 位是必须的：全长 64 位的 590 条摘要让 `rust/tests/docs.rs` 的邮箱扫描（`[\w.+-]+@…`，带否定先行断言，跑在回溯引擎上）在这份 81 KB 的文件上从毫秒变成几分钟——实测 52 KB 时 0.6 秒、65 KB 时超过 90 秒、81 KB 时超过 120 秒；截断后整份文件约 0.2 秒。同一目录下 152 KB 的 `rsi-008/results/probe.json` 只要 0.5 秒，所以触发条件是「word 字符密集」而不是「文件大」。这是产品侧的发现，本实验只改了自己的样本，没有动 `docs.rs`。

## 集成边界

宿主要提供的东西，以及提供错了会怎样：

1. **按轮次的证据集合**。rec-02 不读 `harness`、不读任务、不读证据库；它只比较宿主给的集合。参考推导是 `extract_real.py`（journal + 证据索引 → 轮次），它有两处过宽，会让提示偏少：把任务的全部证据都算给它的每个缺口；把一秒内的两轮并成一轮。
2. **证据是内容摘要，不是 id**。给 id、路径、自由文本会被拒绝（CE-09）。
3. **集合的口径由宿主定**：给累计集合（这一轮为止该缺口已知的全部证据）就是「从未见过才算新」；给本轮集合就是「相邻比较」。同一口径下判定完全确定。
4. **有序**。轮次号递增、时间不倒退；重复投递可以原样重投，内容变了就拒绝。乱序不排序、不取最后一条，整条拒绝——排序会掩盖宿主丢事件。
5. **固定时钟**。判定里的时间只来自输入（`at` 或 `--now`），所以同一输入在任何时区、任何时刻回放，输出逐字节相同。
6. **实时轮询不是只读的**。`harness dod check`（含 `--no-run`）会向 journal 追加一行 `dod.check`，并可能改动任务（过期的豁免会被重新打开）。宿主若要自己轮询它来产生轮次，得先解决这一层；本实验读 journal，不调用它。
7. **提示不是门禁**。是否改变策略由宿主或人决定；rec-02 不改任务、不改证据、不发通知。

## 测试

[`tests/test_rec02.py`](tests/test_rec02.py)（59 项，标准库）：

- 规则全部分支：两轮同证据、单轮、重置、连续多轮、少引用、空集、首轮基线、旧证据复活、轮次号不连续、多缺口交错、提示顺序、集合语义。
- 幂等：重复投递不计轮次、不重复提示、晚到的重复不改变结论；同轮号不同内容拒绝。
- 拒绝：11 种原因各有测试（乱序按轮次/时间、冲突、缺字段、轮次号、缺口 id、时间戳、证据、不是 JSON、不是对象、schema 不认识、信封的 `rounds` 不是列表），以及 4 种输入形式。
- 只读：模块只 import `argparse/hashlib/json/re/sys`，没有写调用（AST 检查）；输入对象不被改动；命令行在临时 `HARNESS_HOME` 与工作目录里跑前后逐文件一致；`replay.sh` 不含任何写命令，Rust 测试在回放前后比对整个目录树。
- 固定时钟：不 import `time`/`datetime`；`--now`；同一流在三个时区下输出逐字节相同。
- 样本：14 条合成流逐条按 `counterexamples.json` 断言；真实样本的脱敏扫描、形状、测量值、按验收项的拆分。
- 推导器 `extract_real.py`：在合成 journal 上验证轮次、累计集合、合并计数、摘要不看耗时、不泄漏。
- `schema.json` 与代码一致（schema id、拒绝原因、摘要与时间正则）。

[`tests/mutants.py`](tests/mutants.py) 把实现改坏 23 种（集合按相等比较、重复投递算一轮、触发后不复位、乱序照收、id 当摘要、一轮和自己比、空轮跳过、跨缺口比较、读墙上时钟、改动输入、提示顺序错、三轮才触发、摘要含耗时、证据集合不累计、缺口 id 带任务 id……），**23 种全部被测试抓住**。它不进 `make verify`：它检查的是测试而不是产品，清单也随实现形状而变。

Rust 侧 [`../../rust/tests/rec_02.rs`](../../rust/tests/rec_02.rs) 在 `make verify` 里跑测试套件与 `replay.sh`，断言摘要行、样本结果、按验收项的拆分，并确认回放没有写任何文件。

## 未做与限制

- **没有接入产品**：没有新增 CLI 命令，`rust/command-line.txt` 与产品行为未变；没有宿主适配器。
- **真实样本只有一个项目、一台机器、一位工程师、七天**。数字是这段历史的实况，不能外推成「复查的 86% 都是浪费」；`approvals`/`contract` 这类不产生证据的验收项占了近一半。
- **journal 不记轮次号、不记检查是人工还是自动触发的**，也不记验收项当时引用了哪些证据；参考推导按任务归集证据，是过宽的近似。
- **「连续两轮」的另一种读法**（连续两轮各自都没有新增，需三轮）没有实现；如需要，规则要改成计数阈值。
- 运行级别：测试在 macOS、Python 3.14.6 上跑过；`make verify` 的 Rust 测试会再跑一遍。没有在别的 Python 版本上跑过（代码只用标准库，未用 3.9 之后的语法）。

## 交付物

| 文件 | 内容 |
|---|---|
| [`decide.py`](decide.py) | 纯判定 `decide(rounds, now=None)` + 输入解析 + 命令行；不写任何文件 |
| [`extract_real.py`](extract_real.py) | 参考宿主推导：journal + 证据索引（标准输入）→ 脱敏轮次 |
| [`schema.json`](schema.json) | 输入、判定、拒绝的形状 |
| [`counterexamples.json`](counterexamples.json) | 14 条失败反例与各自的期望结果 |
| [`samples/`](samples) | 14 条合成流 + 1 套脱敏真实历史 |
| [`tests/test_rec02.py`](tests/test_rec02.py) | 59 项测试 |
| [`tests/mutants.py`](tests/mutants.py) | 23 种改坏的实现，检验测试是否咬得住 |
| [`replay.sh`](replay.sh) | 全部测试 + 全部样本回放，只读，末行可断言 |
| [`../../rust/tests/rec_02.rs`](../../rust/tests/rec_02.rs) | 接入 `make verify` |
