# 真实待决案例 · #22 三轮循环的下一次运行（在预留预算之前）

**这是路线图 #14 为 #90 点名的那笔钱。** #14 的勾选项写的是“在 **#22** 的三轮实验预留预算前执行排期”，
而 #22 是 **RSI-005《连续跑三轮研究，支持断点恢复和预算停机》**
（[`experiments/rsi-005`](../../../rsi-005/README.md)）。本目录把它下一次运行送进 RSI-015 的时机策略
（[`policy.py`](../../policy.py)），在预留预算之前得出决定。
（另一个案例 [`../rsi-002-round-2/`](../rsi-002-round-2/README.md) 是 **#20 / RSI-002** 的下一笔钱，
不是这一笔——两者是不同实验，见那份 README 开头的说明。）

跑一次：`python3 experiments/rsi-015/case.py --case experiments/rsi-015/cases/rsi-005-three-rounds`
（离线、不调用模型、不花钱、不预留，产物
[`results/cases/rsi-005-three-rounds/decision.json`](../../results/cases/rsi-005-three-rounds/decision.json)）。

## 待决的是什么

RSI-005 的三轮演示**一次模型都没调用**：`rsi compare` 的工程师是
[`scripts/fake_agent.sh`](../../../rsi-005/scripts/fake_agent.sh)（确定性假脚本，固定信封
3,000 input + 300 output），`candidate` 步骤的 12,000+2,000 token 是 `rounds.json` 里 fixture 声明的，
`rsi reverify` 是 0 模型 token 的确定性 grader。账本里那 **116,800 tokens / 0.516 USD 是模拟用量走真实账本**，
**真实模型花费 = 0**。它自己 README 的第一条未解决项就是：下一轮把 `proposal_usage` 换成真实
`claude -p` 提案调用上报的 usage，把脚本回放的秒数换成真实操作者的分钟数。

**那笔钱要多少、值不值**，就是这次要在预留之前回答的。

## 决定：**先试**（`pilot`），先试已零成本跑完

| 项 | 值 | 出处 |
|---|---|---|
| #86 决定 | **`pilot`** = 表里的**先试**；`authorization: required` | 真实 `harness evolve queue --timing FILE --json` |
| 策略调度结果 | `authorization_required`，**预留 0 笔、派发 0 次** | `policy.select` |
| 账本状态 | `capped=false`、两个上限都是 null → 仅离线回放 | 真实 `harness economics reconcile --round econ-rsi005-next --json` |
| 先试 | 问题、0 token / 0 micro-USD 上限、停止条件登记在 [`timing.json`](timing.json)；用冻结产物与产品自带价目表重算，实耗 **0 USD / 0 token / 0 人工分钟** | [`../../case.py`](../../case.py) |

为什么不是另外三个：**现在做**——没有交付或授权受影响，没有延误损失；**等**——没有可观察的外部变化，
也没有交付日，于是 #14 的“交付日倒扣实施、独立复验与回退”**没有被减数**，算不出最晚开工点，
“等”这一格用不了；**停止**——假设没被证伪，需求也在。

## 先试的结果：这条假设是两半，便宜的那半现在就能买

**便宜的一半（真实提案调用）：三轮 0.1980 USD（sonnet），不需要改任何计划。**
按产品自己的价目表（`rust/src/economics/ledger.rs` 的 `DEFAULT_PRICING`，`builtin-2026-12-20`，
也就是 `economics reserve/settle` 计价用的那张表）给 fixture 声明的 12,000 input + 2,000 output 定价：
每轮 **66,000 micro-USD**（sonnet）/ 330,000（opus）/ 17,600（haiku），三轮即
**0.1980 / 0.9900 / 0.0528 USD**。这正是 RSI-005 自己点名要做的那半。

**贵的一半（比较器里换真实工程师）：三轮 1.52–18.70 USD，而且先被计划本身卡住。**
三轮 × 每轮 2 次 × 2 臂 = **12 次真实运行**。本仓唯一测过的真实 headless 工程师运行是 RSI-002 的
6 次：**0.1263 / 0.8287 / 1.5584 USD**（min/mean/max），墙钟 44.1 / 241.2 / 563.4 s。12 次即
**1.52 / 9.94 / 18.70 USD**。但比较计划
[`compare/plan-template.json`](../../../rsi-005/compare/plan-template.json) 至今带着假工程师的上限：
**`budget_usd: 0.05`、`timeout_s: 60`**。0.05 USD 比本仓**测过的最便宜一次真实运行还低 2.5 倍**
（0.1263 USD），60 s 会把 6 次里的 **5 次**中途砍断。**不先抬这两个上限就换真实工程师，买到的是 12 次
撞预算的运行和零个比较。** [`real-engineer-caps.plan.patch`](real-engineer-caps.plan.patch)
就是这个前置改动（0.05 → 1.50 USD、60 → 600 s），它是本候选 `plan.patch` 指的东西——
**不是**这条假设本身。

**比例**：RSI-005 点名的那半只占平均总额 10.14 USD 的 **2.0%**；它没点名的那半是全部的钱。
**两半可以分开买，没有任何理由必须一起买。**

## 给负责人的一句话（预留预算时看这一条）

**先买便宜的那半：三轮真实提案调用 0.1980 USD（sonnet），不改计划、不碰比较器**，
这就让“循环的账是实测还是声明”这个问题有了真实答案。**贵的那半先别预留**：它需要先合入
`real-engineer-caps.plan.patch`（否则 12 次运行全被 0.05 USD 砍掉），抬上限之后预算按
**1.52–18.70 USD** 报，按 #14 的规矩在开轮前设绝对 token 与费用上限。
**预留与花钱仍由负责人决定**：本次调度结果是 `authorization_required`，一笔都没预留。

## 可证伪

| 本案例的结论 | 被什么观测推翻 |
|---|---|
| 便宜的一半是 0.1980 USD（三轮、sonnet） | 一次真实提案调用结算后超过 **0.35 USD**（即超过 fixture 声明价的 5 倍） |
| 0.05 USD 的上限挡住真实工程师 | 一次真实工程师运行在这个 fixture 上结算**不超过 0.05 USD** |
| 60 s 超时会砍断多数真实运行 | 真实工程师在这个 fixture 上的墙钟**中位数低于 60 s** |
| 贵的一半是 1.52–18.70 USD | 12 次真实运行的实际总额落在这个区间之外（任一端） |
| “没有最晚开工点所以不能判等” | 负责人给出这次运行的交付日 |

前四条在那次运行自己的账本（`harness economics reconcile --json`）和 `report.json` 里可读。

## 策略没能判定什么

和 [`../rsi-002-round-2/`](../rsi-002-round-2/README.md) 完全同一处，而且**这次是第二次出现，
所以不是偶然**：

1. **策略缺口**：定案的那次检查成本为 0（离线重算），而 `pilot` 必须登记正数 `max_tokens`、
   `plan.reserve_tokens >= 1`，于是 0 成本检查在有额度的轮上也被判 `pilot_invalid`
   （`decision.json` 的 `policy_limits` 是对真实账本输出直接调用 `budget_check` 量出来的）。
2. **缺证据**：没有交付日、没有已排期的上游变化 → #86 余额 `Uncertain` → 策略判得了“下一步是先试”，
   判不了“值不值”，也判不出“等”。**两个真实案例都卡在同一句话上**：负责人从没给过 RSI 工作的交付日。
   一次零成本的补齐就是给出（或明确否认）交付日。

## 真实与模拟

| 部分 | 性质 |
|---|---|
| `harness evolve queue --timing`、`harness economics round --uncapped`、`harness economics reconcile` | **真实二进制与真实账本**（scratch `HARNESS_HOME`，固定 `HARNESS_NOW=2026-12-25T00:00:00Z`） |
| 提案调用的定价 | **产品自带价目表**（`builtin-2026-12-20`）乘 fixture 声明的用量；这是 `economics settle` 会用的同一张表 |
| 12 次真实工程师运行的单价 | **跨任务外推**：取自 RSI-002 在 `calc-owners`（3 个文件）上的 6 次实测；RSI-005 的 fixture 是本仓自己，任务更大，所以这些数字是**下界**，不是对该任务的估计 |
| 计划上限 0.05 USD / 60 s 与“2.5 倍”“6 次里 5 次” | **冻结产物的直接读数与算术** |
| 三轮运行本身 | **没有运行**：不调用模型、不花钱、不预留 |
