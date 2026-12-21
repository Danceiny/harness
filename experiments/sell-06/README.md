# SELL-06 · 从 X 和 GitHub 追踪到首次合格交付，找出流失点（issue #37）

**结论先行**：本目录交付一套离线可重放的漏斗分析：三个版本化本地事件格式（个人事件、聚合曝光、删除墓碑）、一份确定性合成样例、`funnel.py`（校验 + 报表 + 关闭采集 + 删除数据）、16 条测试和一条重放脚本。合成样例（102 个去重试用用户，其中 85 个在成熟队列）显示两个渠道的流失差异：**GitHub 首次合格交付率 58.06%（18/31），X 25.00%（12/48）**，全渠道 37.65%（32/85）；X 有 48,000 次聚合曝光但只有 12 个合格交付且付费证据为 0，GitHub 3,200 次曝光、18 个合格交付、3 条付费证据（58 USD，另 1 条金额未知）。粉丝量单列（X 1,265，GitHub 410，unknown 未知）。所有样例均为**合成数据**，未导入任何真实用户、未联系任何人、未发布、未启用遥测；未改动 Rust 核心的命令行。

## 目录

| 路径 | 内容 |
|---|---|
| [funnel.py](funnel.py) | 标准库脚本：`validate`、`report`、`optout`、`delete` 四个子命令；退出码 0 正常（含零分母）、1 输入无效、2 文件不可读或参数错误 |
| [event-format.md](event-format.md) | 版本化事件格式与计算规则（字段、去重、乱序、观察期、零分母、未知归因、退出/删除） |
| [samples/make_sample.py](samples/make_sample.py) | 合成样例生成器：确定性，同输入逐字节相同 |
| [samples/events.jsonl](samples/events.jsonl) | 合成个人事件（224 行，224 个事件 id，其中 2 个重复 id；乱序写出） |
| [samples/impressions.jsonl](samples/impressions.jsonl) | 合成聚合曝光与粉丝量（6 行，其中 1 行重复 id；与个人事件分开） |
| [test_funnel.py](test_funnel.py) | 16 条测试：样例数值、重复、乱序、缺失字段、零分母、未满 7 天、两渠道差异、退出采集、删除流程、活动版本、未知归因 |
| [replay_sell06.sh](replay_sell06.sh) | 一键重放：在临时目录重新生成样例并比对、校验、出 JSON + Markdown 报表并断言主指标 |
| [results/report.json](results/report.json) | 合成样例的报表 JSON（一次真实运行的输出） |
| [results/report.md](results/report.md) | 同一份报表的 Markdown 版 |
| [results/evidence/](results/evidence/) | 用 `harness prove` 记录的验证证据元数据副本 `E-20261221-31c29c`（临时 `HARNESS_HOME`，head `df43457`，exit 0） |

## 事件格式（`harness.sell.funnel.event/v1`，摘要）

一行一个 JSON 事件，个人事件与聚合曝光分属不同文件、不同 schema：

- **个人事件** `events.jsonl`（`harness.sell.funnel.event/v1`）：`event_id`、`campaign_version`（活动版本）、`channel`（`x` / `github` / `unknown`）、`anonymous_trial_id`（匿名试用 ID，`at-…`，不含姓名/账号/邮箱）、`occurred_at`（UTC ISO 8601）、`event_type`（`trial_started` / `task_accepted` / `reused` / `paid` / `opt_out`）；`task_accepted` 带 `qualified`（是否合格真实任务）与可选 `human_minutes`（人工分钟，缺省=未知，绝不当 0）；`paid` 带 `evidence_ref`（本地付款证据引用）与可选 `amount_usd`（缺省=未知，绝不当 0）；可选 `source` 记录来源（合成或获准导入）。
- **聚合曝光** `impressions.jsonl`（`harness.sell.funnel.impressions/v1`）：`record_id`、`campaign_version`、`channel`、`period_start`、`period_end`、`impressions`（整数）、可选 `followers`（粉丝量）、必填 `source`。只用于渠道曝光与粉丝量，**不进入**任何用户级漏斗阶段。
- **删除墓碑** `tombstones.jsonl`（`harness.sell.funnel.tombstone/v1`）：`id_hash`（`sha256("sell06:" + 匿名试用 ID)` 前 16 位十六进制，不含原始 ID）、`deleted_at`、`events_removed`、`files`；报表忽略命中墓碑的事件，防止迟到副本回流。

完整字段与规则见 [event-format.md](event-format.md)。

## 主指标

> **同周（ISO 周，UTC 周一到周日）开始试用且满 7 天的去重用户中，7 天内（≤ trial_started + 7 天）完成首次合格真实任务的比例。**

- 队列 = 首次 `trial_started` 所在的 ISO 周；队列在 `as_of >= 该周周一 + 14 天`（即下一周周一 00:00Z）后才算**满 7 天**（该周所有用户都已过 7 整天）。
- 未满观察期的队列不计入分子分母，单列 `immature_users`，其比率是 `null` 而不是 0。
- 分母为 0 时输出 `status: "no_eligible_sample"`, `reason: "zero_denominator"`, `rate: null`，退出码 0，报表显示 `n/a (denominator 0)`，不显示 0%。
- 未知归因 `channel = "unknown"` 单独成行（`metric.by_channel.unknown`、`channels.unknown`、`unknown_attribution`），计入全渠道合计，绝不并入 `x` 或 `github`。
- 同屏展示：分子、分母、比率、样本量（`sample_size`）、合格样本量、未满观察期人数、人工分钟（已知/未知、合计、均值、中位数）、复用（人数/事件数）、付费证据（人数/记录数/金额，金额未知单列）。
- 粉丝量在 `follower_count` 单独一节（`listed_separately: true`），不是漏斗阶段，不进入主指标。
- 分子只取首次合格真实任务：`qualified=false` 的尝试、第 7 天之后的合格验收都不计入（分别记 `unqualified_task_accepted`、`qualified_after_window`）。

## 合成样例结果（`as_of=2026-12-21T12:00:00Z`，`campaign_version=sell06-2026-w48`）

主指标（成熟队列 2026-W48、W49、W50；W51、W52 未满 7 天单列）：

| 人群 | 分子 | 分母 | 比率 | 样本量 | 未满 7 天 | 人工分钟（已知） | 复用 | 付费证据 |
|---|---|---|---|---|---|---|---|---|
| 全渠道 | 32 | 85 | 37.65% | 102 | 17 | 32 个已知，合计 793，均值 24.78，中位数 23.5 | 24 人 / 50 次 | 3 人 / 3 条 / 58.0 USD（1 条金额未知） |
| x | 12 | 48 | 25.00% | 57 | 9 | 12 个已知，合计 387，均值 32.25，中位数 29.0 | 4 人 / 4 次 | 0 |
| github | 18 | 31 | 58.06% | 38 | 7 | 18 个已知，合计 370，均值 20.56，中位数 20.0 | 18 人 / 44 次 | 3 人 / 3 条 / 58.0 USD（1 条金额未知） |
| unknown（单列） | 2 | 6 | 33.33% | 7 | 1 | 2 个已知，合计 36，均值 18.0，中位数 18.0 | 2 人 / 2 次 | 0 |

渠道漏斗（曝光来自聚合记录，其余来自去重个人事件）：

| 渠道 | 聚合曝光 | 试用开始（去重） | 合格样本 | 7 天内首次合格 | 复用人数 | 付费证据人数 | 曝光→试用 | 合格样本→合格交付 |
|---|---|---|---|---|---|---|---|---|
| x | 48,000（2 条） | 57 | 48 | 12 | 4 | 0 | 0.12% | 25.00% |
| github | 3,200（2 条） | 38 | 31 | 18 | 18 | 3 | 1.19% | 58.06% |
| unknown | 2,400（1 条） | 7 | 6 | 2 | 2 | 0 | 0.29% | 33.33% |

粉丝量（单列）：x 1,265，github 410，unknown 未知。

**两个渠道的流失差异**：在曝光量上 X 是 GitHub 的 15 倍（48,000 vs 3,200），但成熟队列里的首次合格交付率 GitHub 比 X 高 **33.06 个百分点**（58.06% vs 25.00%）；X 的试用开始人数更多（57 vs 38）而合格交付更少（12 vs 18），且 X 用户的首次合格任务人工分钟更长（均值 32.25 vs 20.56）、复用更少（4/57 vs 18/38）、付费证据为 0。也就是说，X 的流失主要在“开始试用→7 天内完成首次合格真实任务”这一段，而不是曝光不足；GitHub 的流量小但意图更强。这是**合成样例**用来演示报表能分辨渠道流失的位置，**不是**对真实渠道的判断。

数据质量（样例中刻意埋入的情况，全部被计数而不是静默处理）：重复事件 id 2 个（丢弃 2 条、冲突 0；其中 `task_accepted` 重复 1 条合并）、重复聚合记录 id 1 个（丢弃 1 条）、乱序输入（`input_order: out_of_order`，反序/分文件结果逐字段一致）、退出采集后忽略 2 条事件（2 个退出用户：一个退出后迟到复用被忽略，一个先退出后到试用开始整户忽略）、`as_of` 之后事件 1 条、不合格尝试 16 条、超窗合格验收 1 条、因果异常 0。

## 测试覆盖（`test_funnel.py`，16/16）

| 验收点 | 测试 |
|---|---|
| 活动版本、渠道、匿名试用 ID、时间、试用开始、首次合格真实任务验收、再次使用；聚合曝光与个人事件分开；未知归因单列 | `test_sample_report_numbers`、`test_campaign_version_filter`、`test_unknown_attribution_and_followers_separate` |
| 主指标：分子分母、样本量、人工分钟、复用、付费证据；粉丝量另列 | `test_sample_report_numbers`、`test_metric_edges` |
| 重复 | `test_duplicate_events_dropped`、`test_duplicate_trial_starts_and_acceptances`（含样例中的重复聚合记录） |
| 乱序 | `test_out_of_order_events`（反序、拆两个文件，报表一致） |
| 缺失 | `test_missing_event_fields`、`test_missing_impression_fields` |
| 零分母 | `test_zero_denominator`（空输入、只有未满观察期队列） |
| 未满观察期 | `test_immature_observation_windows`（W51 在 2026-12-28T00:00:00Z 之前不计、到点计入；第 7 天整计入，第 8 天不计） |
| 两渠道流失差异 | `test_two_channel_dropoff`（合成 GitHub 8/10 vs X 2/10，差值 60 pp；同分布对照差值 0；样例差值 33.06 pp） |
| 关闭采集 | `test_opt_out_flow` |
| 删除数据 | `test_delete_flow` |
| 样例可复现、Markdown 报表 | `test_sample_reproducible_and_markdown` |

## 关闭采集与删除数据流程（仅本地文件）

**关闭采集（opt-out）**：

1. 把该匿名试用 ID 的退出请求记录为一条 `opt_out` 事件（幂等，重复执行不会追加第二条）：
   ```sh
   python3 experiments/sell-06/funnel.py optout --events <events.jsonl> --id at-xxxx --at 2026-12-21T12:00:00Z
   ```
   或在样例上练手（先复制到临时目录，勿改仓库内样例）：`cp experiments/sell-06/samples/events.jsonl /tmp/sell06-events.jsonl`，再对 `/tmp/sell06-events.jsonl` 执行上面的命令。
2. 规则：`opt_out` 是用户级事件（不按活动版本过滤）。该 `anonymous_trial_id` 在最早 `opt_out.occurred_at` **之后**的任何事件都被忽略（`after_opt_out_ignored`）；此前已发生的事件保留；若退出发生在任何事件之前（例如迟到的 `trial_started`），整户忽略。
3. 停止继续采集：本地事件文件就是唯一数据源；删除或停写该文件（及不再导入新的聚合/个人记录）即停止采集。本目录任何脚本都不会联网、不会发遥测；没有后台采集进程。
4. 输入文件校验不通过时 `optout` 拒绝写入（退出码 1，文件不变）。

**删除数据（delete）**：

1. 先预览（不改文件）：
   ```sh
   python3 experiments/sell-06/funnel.py delete --events <events.jsonl> --id at-xxxx --tombstone <tombstones.jsonl> --dry-run
   ```
2. 正式删除：去掉 `--dry-run` 再执行一次。脚本原子重写事件文件，移除该匿名试用 ID 的全部事件（`events_removed` 计数），并在墓碑文件追加一条只含 `id_hash` 的墓碑（不含原始 ID）。
3. 之后报表带上 `--tombstones <tombstones.jsonl>`：命中墓碑的事件一律忽略（`tombstoned_ignored`），因此即使旧备份或迟到副本再次进入数据，也不会回到分子分母。重复删除同一 ID 不会重复写墓碑；删除从未出现过的 ID 只写墓碑，使未来事件也被忽略。
4. 聚合曝光不含个人 ID，无法按个人删除；如需整体撤回某渠道的聚合数据，直接删除对应的 `imp-…` 行并重新生成报表（校验会拒绝缺字段的记录，因此按行删除即可）。

样例中 `test_opt_out_flow` 与 `test_delete_flow` 在临时目录完整走通以上流程：退出后复用事件被忽略且用户不重复计；删除 `at-gh-w48-02` 后该用户 6 条事件全部移除、分子减 1，付费证据从 3 人降到 2 人、金额从 58 USD 降到 29 USD（仍保留 1 条金额未知）；迟到副本经墓碑被忽略，报表与删除后的结果一致。

## 复现

在仓库根目录，只需 Python 3 标准库；全部输出写到临时目录，不触碰真实 `~/.harness`，不联网：

```sh
# 0. 校验合成样例（ok=true，224 条事件、6 条聚合记录）
python3 experiments/sell-06/funnel.py validate --events experiments/sell-06/samples/events.jsonl --impressions experiments/sell-06/samples/impressions.jsonl

# 1. 一键重放：重新生成并比对样例、校验、出 JSON+Markdown 报表并断言主指标
sh experiments/sell-06/replay_sell06.sh --out /tmp/sell06-replay

# 2. 直接出报表（等价于重放里的 report 步骤）
python3 experiments/sell-06/funnel.py report --events experiments/sell-06/samples/events.jsonl --impressions experiments/sell-06/samples/impressions.jsonl --as-of 2026-12-21T12:00:00Z --md /tmp/sell06-report.md

# 3. 全部 16 条测试（重复、乱序、缺失、零分母、未满观察期、两渠道差异、退出、删除）
python3 experiments/sell-06/test_funnel.py

# 4. 重新生成合成样例（结果应逐字节相同）
python3 experiments/sell-06/samples/make_sample.py --out /tmp/sell06-samples
cmp /tmp/sell06-samples/events.jsonl experiments/sell-06/samples/events.jsonl
```

## 实测成本

| 项 | 值 |
|---|---|
| 一个 worker 会话（本分支） | 1 个 worker-session 预算；token 按本轮账本记账 |
| `test_funnel.py`（16 条） | 3.05 s（暖机实测） |
| `replay_sell06.sh` | 0.18 s（暖机实测） |
| `funnel.py validate`（合成样例） | 0.02 s |
| 证据 `E-20261221-31c29c`（`harness prove`，临时 `HARNESS_HOME`） | 3.29 s，exit 0，head `df43457`，branch `rsi/37-funnel`，dirty=false；输出 `funnel tests: 16/16 passed` 与 `sell06-replay-ok … main=32/85=0.3765` |
| 外部服务、发布、联系客户、遥测 | 0 —— 全程离线 |

## 数据来源与真实性

- **合成**：`samples/events.jsonl` 与 `samples/impressions.jsonl` 全部由 `samples/make_sample.py` 生成（每条记录 `source` 字段标明 `synthetic: …`），不代表任何真实用户、曝光或粉丝；测试里的临时数据同样为合成。
- **未导入真实数据**：首期只导入获准数据；本 PR 没有导入任何 X、GitHub 或第三方数据，也没有调用任何网络接口。
- **未做（需另行授权）**：从 X/GitHub 实际导入获准的聚合曝光或事件、对外发布、联系客户、启用遥测。`funnel.py report` 的 `data_quality.event_sources` / `impression_sources` 会把合成来源与获准导入来源并列列出，避免混用。

## 下一条假设

若给 X 渠道的试用入口加上“首个真实任务模板”（降低首次合格任务门槛），则在同等曝光下 X 的 7 天内首次合格交付率会从 25% 升到 40% 以上，且人工分钟中位数下降；若获准导入首批真实 X/GitHub 数据后观察不到相同方向的差距，或差距完全由 `unknown` 归因解释，则停止对 X 渠道加投。证伪条件：同周队列中 X 与 GitHub 的合格交付率差 < 10 个百分点，或人工分钟与复用差异不显著。在此之前不自动发布、不联系客户、不启用遥测；下一步先申请导入一小批经授权的公开聚合数据做回放。
