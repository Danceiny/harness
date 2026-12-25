# RSI-010 · 让 RSI 用等额预算改进自己的选题与搜索策略（issue #26）

**结论：本批证据不足，保留原策略（`keep_original_policy`）。** 在同一个预先声明的协议下（同一批 3 个未见任务
`rsi007-exploration-3`、每臂最多 $1.50 模型费用、最多 2 个候选评估、质量下限 2/3、胜出条件：超过下限且
每百万 Token 的已验证净收益最高并领先至少 0.1），三个臂的结果是：

| 臂 | 实测? | 候选通过 | Token 总数（input+cache_read+output） | 模型花费 (USD) | 失败成本（分） | 已验证净收益（分） | 每百万 Token 净收益 | 结论 |
|---|---|---|---|---|---|---|---|---|
| 直接提案 `direct-proposal` | **真实**（rsi-007 real） | **1/3**（Δ −1） | 1,905,151 | 1.4378 | 0.3333（3 次尝试中 2 次失败） | **−1.3333** | **−0.6998** | 不合格：低于质量下限 2/3 且净收益 ≤ 0 |
| 固定 Gear 算法 `fixed-gear` | **真实**（rsi-007 real，Gear 0.2.5 ACE） | **2/3**（Δ 0，提名 anchor） | 1,119,719 | 1.0885 | 0.3333（6 次尝试中 4 次失败） | **−0.3333** | **−0.2977** | 不合格：净收益 ≤ 0（通过数与基线持平） |
| 历史选择策略 `history-policy` | **模拟/投影**（rsi-009 队列历史，未在未见批次实测） | 无 | 未知 | 未知 | 未知 | 未知 | 未知 | 证据不足：没有实测运行，不能胜出 |

**决策：`keep_original_policy`，选中策略 `original-policy`（当前策略保持不变）。** 依据是冻结规则逐条计算的结果，
不是主观判断：直接提案退化且低于质量下限；固定 Gear 算法没有超过基线（ACE 提名 anchor，通过数 2/3 = 基线），
加上失败成本后净收益为负；历史选择策略只有队列历史（`Q-1063a97f`、`Q-efa92ec1` 等停门禁卡点），没有在
`rsi007-exploration-3` 上跑过候选，Token、费用、通过数都未知——按规则未知不是 0，证据不足保留原策略。

## 冻结协议（先于运行写定）

`protocol.json` 的 sha256 记在 `results/decision.json` 与 `results/selection.json` 的 `protocol_sha256` 字段，
测试 `test_protocol_is_frozen_and_hashed` 校验它与当前文件一致：

| 项 | 值 |
|---|---|
| 唯一改变的决策点 | 候选选择顺序：下一个评估哪个候选（直接提案 / 固定 Gear ACE / rsi-009 队列历史） |
| 保持不变 | 模型 `ccs-claude-openai--deepseek-v4.1-flash-1214[1m]`、同一批未见任务 `rsi007-exploration-3`、任务尝试上限（40 轮 / $0.80 / 480 s）、元调用上限（2 轮 / $0.10 / 120 s）、独立复验（隐藏验收 + `harness prove`） |
| 同一预算 | 每臂最多 **$1.50** 模型花费、最多 **2** 个候选评估、每个候选 3 次任务尝试（每个未见任务 1 次）；共享基线 $0.4626 只记一次 |
| 质量下限 | 候选通过 ≥ **2/3** 未见任务，且无任何反例 screen 命中 |
| 失败成本 | `0.5 × 失败尝试数 / 总尝试数`；失败 = 非 0 退出、超时、`error_max_turns`、`error_max_budget_usd`、费用未知 |
| 已验证净收益 | `(candidate_passed − baseline_passed) − failure_cost_points`；只有严格为正才合格 |
| 每百万 Token 净收益 | `已验证净收益 / (total_tokens / 1,000,000)`；Token = 候选搜索尝试的 input + cache_read + output 加上元调用的 input + output，每次调用只计一次 |
| 合并拆分的小改动 | 按稳定 id（Gear `entry_…`，或规范化文本的摘要）合并；同一改动跨条目/文件/轮次只计一次，`merged_changes` 记录合并数 |
| 胜出条件 | 合格臂中每百万 Token 净收益最高，且领先次高合格臂至少 **0.1**；平局或没有合格臂 → 保留原策略；未实测的臂 → 证据不足 |
| 回退条件 | 见 `protocol.json` 的 `rollback_conditions`：下一批复查不达标、screen 命中、reverify reject/insufficient、净收益低于其他合格臂、超预算、费用或 Token 未知、协议哈希变化 → 回退原策略 |

## 决策规则检查器与测试

`decide.py` 实现冻结规则（预算 → 质量下限 → 未知成本 → 失败成本 → 净收益 → 每百万 Token → 胜出/平局/证据不足），
`recheck.py` 实现下一批复查与回退。`test_decide.py` 共 **22 个测试**（`rsi010 tests: 22/22 passed`）：

- 干净的胜出臂；预算超支的候选不能胜出；评估超过 2 个候选不能胜出；低于质量下限不能胜出；screen 命中不能胜出；
- **证据不足保留原策略**（Token/费用未知、未实测的臂）；失败成本计入净收益并可把增益变成负数；
- 拆分的小改动按稳定 id 合并、只计一次；接近的两臂（差距 < 0.1）保留原策略；margin 生效；空输入为证据不足；
- 下一批复查：原策略不复查；胜者在下一批确认；下一批缺失/低于下限/被另一臂超过 → 回退；
- 提交的 `results/measurements.json` 必须等于从 rsi-007 / rsi-009 报告重新读取的结果，`results/decision.json`
  必须等于用当前协议重算的结果，`results/selection.json` 必须带协议哈希、回退条件和复查记录。

## 真实与模拟（分清）

| 部分 | 性质 | 说明 |
|---|---|---|
| 共享基线 2/3、$0.4626 | **真实** | `experiments/rsi-007/results/real/baseline/report.json`：3 个未见任务上的 headless `claude -p` 任务尝试，隐藏验收经 `harness prove` 记证据（`E-20261221-a940a0`、`E-20261221-55f210`、`E-20261221-cef834`） |
| 直接提案臂 | **真实** | `experiments/rsi-007/results/real/direct/report.json`：1 次元调用（$0.0572）+ 1 个候选 3 次任务尝试（$1.3806，1 次 max-turns、1 次 max-budget）；证据 `E-20261221-d01f80`、`E-20261221-9843b7`、`E-20261221-4ed001` |
| 固定 Gear 臂 | **真实** | `experiments/rsi-007/results/real/ace/report.json`：Gear 0.2.5 ACE 状态机 2 轮，2 次元调用（$0.0647）+ 2 个候选评估 6 次任务尝试（$1.0238，2 次超时费用未报）；证据 `E-20261221-2b9b46`、`E-20261221-c80cb6`、`E-20261221-a18015`、`E-20261221-09cf7b`、`E-20261221-21e538`、`E-20261221-d16e94` |
| 历史选择策略臂 | **模拟/投影，未实测** | 只读取 `experiments/rsi-009/results/queue.json`（2026-12-20/21 一位工程师的记录：7 个任务、412 条 journal、348 条 inbox、21 次 evidence 运行）的队列历史，见 `results/history-projection.json`；**没有**在 `rsi007-exploration-3` 上运行候选、**没有**模型调用、没有 Token/费用/通过数/证据 id。它不参与胜出，也不能被当作实测结果 |
| 本实验的决策、合并、失败成本、每百万 Token 计算 | **真实脚本计算** | 输入是上述已提交报告中的真实数字；`measurements.py` 可重复读取并得到相同结果 |

**实耗**：本实验**没有新的模型调用**（复用 rsi-007 的真实运行，合计已花 $0.4626 + $1.4378 + $1.0885 = $2.9889，
均为 rsi-007 已记录的费用）；人工介入 0；脚本与测试运行 < 1 s。本 worker 会话耗时约 1.5 小时（含阅读与探索，
按本轮实际 token 记账）。

**未做/未解决**：

- **历史选择策略没有在未见任务上实测**：rsi-009 的队列是停门禁卡点（`D1`–`D4`、`verify`、`handoff` 等），
  不是 `rsi007-exploration-3` 的源码候选；要把它变成可测臂，需要先在下一批任务上把它选出的候选实际跑一遍
  （同一预算、同一 verifier），本轮没有发起新的真实模型运行（成本与时间原因，如实标明）。
- **样本小**：3 个任务 × 每候选 1 次尝试，±1 个任务就是噪声范围；rsi-007 README 已记录这一点。
- **固定 Gear 臂的 2 次超时尝试费用未知**：报告中的 `cost_usd` 是已报告费用之和，未把未知当 0；本实验的
  每百万 Token 计算用已报告的 Token 总数，`cost_unknown` 反映在失败成本里（失败尝试计 1 次）。
- **没有新增或修改 harness 产品代码/CLI**：本实验是 `experiments/rsi-010/` 下的脚本、协议、数据与测试；
  `CHANGELOG.md` 不改（产品行为未变）。

## 复现命令

把 `OUT` 指向临时目录即可在不改动已提交产物的前提下复现（`OUT=experiments/rsi-010/results` 则是有意重录）：

```sh
(cd rust && cargo build --locked --bin harness)     # 仅在需要重新生成 rsi-007/rsi-009 产物时
OUT=/tmp/rsi-010-replay && mkdir -p "$OUT"
python3 experiments/rsi-010/measurements.py --out "$OUT/measurements.json"   # 从 rsi-007 / rsi-009 已提交报告读取三臂测量
python3 experiments/rsi-010/decide.py \
  --measurements "$OUT/measurements.json" \
  --out "$OUT/decision.json"
python3 experiments/rsi-010/recheck.py \
  --decision "$OUT/decision.json" \
  --out "$OUT/recheck.json"
python3 experiments/rsi-010/decide.py \
  --measurements "$OUT/measurements.json" \
  --out "$OUT/decision.json" \
  --record "$OUT/selection.json" \
  --recheck "$OUT/recheck.json"
python3 experiments/rsi-010/test_decide.py           # 22 个测试
```

（`selection.json` 中的 `recheck` 字段由 `recheck.py` 的输出嵌入，所以 `decide.py` 必须在 `recheck.py` **之后**
再跑一遍并带上 `--recheck`：少了它，`selection.json` 的 `recheck` 只会是 `{"status": "pending"}`，与已提交的记录
对不上。`test_decide.py` 校验三者与当前协议一致。2026-12-24 在 main `ec499cd` 上按上面的顺序复跑：
`measurements.json`、`decision.json`、`recheck.json` 与已提交文件完全相同，`selection.json` 字节一致。）

## 产物

| 路径 | 内容 |
|---|---|
| `protocol.json` | 冻结协议：预算、质量下限、胜出条件、唯一改变的决策点、失败成本、合并规则、回退条件、复查规则 |
| `decide.py` | 冻结规则检查器（预算/质量下限/未知成本/失败成本/净收益/每百万 Token/胜出/证据不足） |
| `recheck.py` | 下一批复查与回退规则 |
| `measurements.py` | 从 rsi-007 real 报告与 rsi-009 队列读取三臂测量（真实数字，不改写） |
| `test_decide.py` | 22 个测试 |
| `results/measurements.json` | 三臂测量（直接提案、固定 Gear 为真实；历史策略为未实测投影） |
| `results/decision.json` | 决策：`keep_original_policy`，`original-policy`，协议 sha256、每臂理由与证据 id、回退条件 |
| `results/selection.json` | 选择记录（`harness.rsi010.selection/v1`）：选中策略、证据、回退条件、复查状态 |
| `results/recheck.json` | 下一批复查记录（`not_run_keep_original`，未采用任何胜者） |
| `results/history-projection.json` | 历史策略的投影（**模拟**，标 `measured: false`） |

## 下一条假设

在下一批未见任务上（例如 `experiments/rsi-011/holdout/holdout.json` 的 `fold-b`，本批未用于三臂对比），
把 rsi-009 队列排名第一的卡点（`Q-1063a97f`，未分诊消息导致 stop 门禁拒绝 11 次）做成一个真实候选，用同一
预算、同一质量下限和同一独立复验跑一次 `history-policy` 臂；若它在下一批上实测通过 ≥ 2/3 且每百万 Token
已验证净收益为正并领先其他合格臂 ≥ 0.1，则下一轮可以宣布胜者；否则继续保留原策略。可证伪方式：重跑
`measurements.py`（加入下一批真实测量）与 `decide.py` / `recheck.py`，看决策是否从 `keep_original_policy` 变为
`winner` 并在 `recheck.json` 中 `confirmed`。
