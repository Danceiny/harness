# 真实待决案例 · RSI-002 第 2 轮对跑（在 #22 预留预算之前）

**这是一个真实的待决案例，不是合成样本。** 本目录把 [`experiments/rsi-002`](../../../rsi-002/README.md)
记在自己 README 里的“下一条假设”——issue #22 三轮循环下一笔要花的钱——原样送进 RSI-015 的时机策略
（[`policy.py`](../../policy.py)），由真实二进制给出 #86 决定，由真实账本给出余额状态。
**在预留预算之前执行，结论先于那笔钱。**

跑一次：`python3 experiments/rsi-015/case.py`（离线、不调用模型、不花钱、不预留，
产物 [`results/cases/rsi-002-round-2/decision.json`](../../results/cases/rsi-002-round-2/decision.json)）。

## 决定：**先试**（`pilot`），而且这次“先试”已经零成本跑完了

| 项 | 值 | 出处 |
|---|---|---|
| #86 决定 | **`pilot`** = 表里的**先试** | 真实 `harness evolve queue --timing FILE --json`（`rust/src/evolve/timing.rs`） |
| 理由 | `a bounded check could change the decision` | 同上 |
| 下一步 | `Ask the owner before acting.` | 同上（`authorization: required`） |
| 策略调度结果 | `authorization_required`，**预留 0 笔、派发 0 次** | `policy.select` |
| 账本状态 | `capped=false`、`token_cap=null`、`cost_ceiling_micro=null` → 仅离线回放 | 真实 `harness economics reconcile --round econ-rsi002-round-2 --json` |

为什么不是另外三个（按 #14 的判断依据逐条核对）：

- **现在做**：没有交付或授权受影响，没有延误损失，也不是“只有先行者能让全队受益”。本案例是一次测量，
  不是止损。
- **等**：#14 的“等”要求**有可观察的外部变化**、预期节省超过延误与复查代价、**且有最晚开工点**。
  三条都不成立：上游没有已排期的变化会让这次测量变便宜（运行器仍不暴露 `--seed`/`--temperature`，
  这正是 A/A 噪声带宽的原因）；没有客户或路线图交付日，于是 #14 的“交付日倒扣实施、独立复验与回退”
  **没有被减数**，算不出最晚开工点。**没有最晚开工点就不能判“等”**——这是本案例的主要发现之一，
  也是 #86 把余额算成 `Uncertain` 的原因（`save` 与 `delay` 都是 unknown 并写明了理由）。
- **停止**：假设没有被整体证伪，需求也没消失；但它的**第二个分句**按下面的证据已被证伪，所以是
  “停掉那一个分句并重订”，不是整案停止。

## 先试：问题、预算上限、什么结果继续、什么结果停手

| 项 | 内容 |
|---|---|
| 要回答的问题 | 这条假设点名的参数（每臂 3–5 次、预算 2.50 USD、超时 600 s）**能不能**产生它宣称的两个结果？ |
| 预算上限 | **0 token / 0 micro-USD**：用冻结的第 1 轮报告逐项重算，不跑对跑、不调用模型（登记在 [`timing.json`](timing.json) 的 `pilot`） |
| 继续的结果 | 任一分句在该参数下可达 → 按重算给出的参数重订后再请负责人预留 |
| 停手的结果 | 某个分句在该参数下不可达 → **停掉那个分句**，在预留任何预算之前重订 |
| 实耗 | 0 USD、0 token、0 人工分钟（`case.py` 自动重算）；冻结结果读完后 sha256 不变 |

### 先试的结果（全部来自冻结的 `experiments/rsi-002/results/report.json`）

**分句 a（“更高预算下退化臂至少出现一次 `timed_out`”）：可达，但参数给低了。**
两次退化运行都是撞预算停的（392.8 s / 563.4 s，`timed_out=0`）。按各自实耗折算的燃烧速率是
0.003967 和 0.002665 USD/s；要活到 600 s 超时，最费的那次需要 **2.3802 USD**。假设提的 2.50 USD
只留 **5.0% 余量**（1.050×），而这个速率只有两次观测：下一次只要贵 5%，就又是撞预算、`timed_out`
还是 0，7.5–12.5 USD 原地复现同一个缺口。**3.00 USD 留 26% 余量**；若改为压低超时，
360–420 s 能让两次退化运行都超时，但 420 s 只有基线最慢一次（313.5 s）的 1.34 倍，
会把基线也打成超时、污染 A/A 估计。

**分句 b（“每臂跑更多次能把 `known-fix` 的成本差推出噪声带”）：加次数做不到，按本假设所写应当停止。**
噪声带是 **A/A 臂的样本极差**（`rust/src/rsi_compare.rs` 的 `range_of()`，`max - min`），
判定是把**两均值之差**和这个极差比。极差**不会因为增加运行次数而变窄**（样本集变大，`max - min`
只增不减；对任何非退化分布，它的期望随次数上升）。分句 b 需要带宽从 **1.2578 USD 降到 0.5540 USD
以下（现观测宽度的 44.0%）**，而 `known-fix` 的 |Δ| 恰好是 0.5540。能动它的只有两条路：换判据
（例如改用两均值之差的置信区间，而不是原始极差），或者让基线本身的波动变小——而运行器不暴露
`--seed`/`--temperature`。**两条都不花模型钱**，都不是“多买几次运行”。

**顺带一条和预留直接相关的算术：这笔钱比报价贵。** 7.5–12.5 USD 是按第 1 轮的每次实耗估的，
但第 1 轮的退化臂是被 1.50 USD 预算**截断**的；把预算抬到 2.50 USD，退化臂改为跑到超时，
每次约 1.9895 USD。同样参数的完整对跑因此是 **每臂 3 次 8.84 USD、每臂 5 次 14.73 USD**，
两端都高于报价。而分句 a 根本不需要 A/A 估计（`timed_out` 是逐次事实）：
`harness rsi compare --plan <plan> --bins <dir> --out <dir> --only degraded` 只保留 baseline 与
degraded 两臂，各 2 次，约 **5.49 USD**。

## 给负责人的一句话（预留预算时看这一条）

**先别按原参数预留 7.5–12.5 USD。** 分句 b 停掉（加次数在现判据下不可能成立，要动的是
`rust/src/rsi_compare.rs` 的判据或基线波动，均不花模型钱）；分句 a 保留，但把预算从 2.50 USD 提到
**≥ 3.00 USD**（对已观测最费速率留 26% 余量）并维持 600 s 超时，先用 `--only degraded` 的
**约 5.49 USD** 小跑回答它，再决定要不要买完整对跑。**预留与花钱仍然只由负责人决定**：
策略这次的调度结果就是 `authorization_required`，一笔都没预留。

## 可证伪（没有证伪条件就不算决定）

| 本案例的结论 | 被什么观测推翻 |
|---|---|
| 分句 b 不可达：加次数不会收窄噪声带 | 一次每臂 3–5 次的重跑，其 `noise.cost_usd` 带宽 **< 0.5540 USD**，且 `known-fix` 的 `cost_usd.status` 变成 `lower`（不再是 `within-noise`） |
| 分句 a 在 2.50 USD 下余量不足 | 一次 2.50 USD 预算、600 s 超时的重跑报出 `degraded.timed_out ≥ 1` |
| 这笔钱比报价贵（8.84–14.73 USD） | 一次 2.50 USD 预算、每臂 3 次的重跑总花费 **≤ 7.5 USD**（即退化臂并未花到上限或超时） |
| “没有最晚开工点所以不能判等” | 负责人给出这次重跑的交付日（于是能按 #14 倒扣实施、复验与回退算出最晚开工点） |

三条都在重跑自己的 `report.json` 里可读，不需要另外立项。

## 策略没能判定什么：一处策略缺口，一处确实缺证据

1. **策略缺口（不是缺证据）：能定案的那次检查成本为 0，策略却无法执行它，只能上报。**
   `pilot` 在策略里是“受绝对上限约束的登记小实验”，默认它会花钱：
   [`schema.json`](../../schema.json) 要求 `plan.reserve_tokens >= 1`，`policy.budget_check` 要求
   `pilot.max_tokens >= 1`，于是一次 0 token / 0 micro-USD 的离线重算在**有额度的轮上也会被判
   `pilot_invalid`**（`decision.json` 的 `policy_limits` 里是对真实账本输出直接调用 `budget_check`
   量出来的，不是推断）。**表里最便宜的那个改变排期的动作，策略做不了。** 最窄的修法是给策略加一类
   “不预留的离线检查”（`max_tokens=0` 且 `max_cost_micro=0` 时跳过预留与计价，仍登记问题与停止条件），
   但那会改变“登记上限”的含义，应当单独立项决定，本 PR 不改。本次这个先试是在策略之外、由
   `case.py` 零成本跑完的。
2. **确实缺证据（但这次缺得诚实）：没有交付日，也没有已排期的上游变化。**
   于是 #86 的余额是 `Uncertain`（`save`、`delay` 都是 unknown 并写明理由），策略**判不了“这笔钱值不值”**，
   只能判“下一步是先试”。这不是策略的毛病：#14 的“等”本来就需要一个可观察的外部变化和一个最晚开工点，
   两样都不存在时，“等”不该被判出来。补齐它只需要负责人的一句话（交付日 / 是否有在等的上游变化），
   不需要任何测量。

**结论不是 `insufficient_evidence`**：先试已经跑完并给出了两个分句的答案。判不了的只有“值不值”这一项，
原因写在上面第 2 条。如果负责人只想要一次最便宜的离线测量来补齐第 2 条，那就是**给出这次重跑的交付日
（或明确说没有）**——这是零成本的，并且直接决定“等”这一格能不能用。

## 真实与模拟

| 部分 | 性质 |
|---|---|
| `harness evolve queue --json`、`harness evolve queue --timing FILE --json` | **真实二进制**（scratch `HARNESS_HOME`，固定 `HARNESS_NOW=2026-12-25T00:00:00Z`）；本案例的真实队列是空的，候选是映射里独立的 `external:rsi-002-round-2` 研究案例 |
| `harness economics round --uncapped`、`harness economics reconcile` | **真实二进制与真实账本**；本案例的轮**没有绝对上限**，因为负责人没有为这件事设上限 |
| 策略选择（`policy.select`）与上限探测（`policy.budget_check`） | **真实策略代码**，输入是上面两项的真实输出 |
| 分句 a / 分句 b / 费用的全部数字 | **对冻结结果的离线算术**（`experiments/rsi-002/results/report.json`，只读，运行前后 sha256 一致） |
| 第 2 轮对跑本身 | **没有运行**：不调用模型、不花钱、不预留；`reserved_calls=0`、`settled_calls=0` |
| 退化臂在更高预算下的每次花费 | **按已观测燃烧速率外推**（线性假设，两次观测），不是实测；这是重订参数的依据，不是结论 |

## 本目录

| 文件 | 内容 |
|---|---|
| [`timing.json`](timing.json) | #86 时机案例：假设、证据（逐条指向冻结报告与判据代码）、`reconsider_if`、`authorization: required`、`signal: none`、无 `latest_start`、成本（`save`/`delay` 为 unknown 并写明理由）、登记的 0 成本 `pilot` |
| [`mapping.json`](mapping.json) | `harness.rsi015.policy/v1` 显式映射：候选 ↔ `external:rsi-002-round-2` ↔ 方案（补丁、假设、`reserve_tokens`） |
| [`round-2.plan.patch`](round-2.plan.patch) | 候选真正要改的东西：把对跑计划的 `budget_usd` 1.5 → 2.5、`runs` 2 → 3 |
| [`protocol.json`](protocol.json) | 时钟、轮 id、模型、冻结报告路径与 `plan_sha256`、报价、超时、每臂次数与预期结果（断言用） |

`plan.reserve_tokens = 13,000,000` 的来历：第 1 轮 7,275,116 token / 4.9724 USD = 1,463,090 token/USD，
按上面每臂 3 次的 8.84 USD 折算约 12.93M，向上取整到 13,000,000。它只是映射里登记的预留额，
本次没有预留。
