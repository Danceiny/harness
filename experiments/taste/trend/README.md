# Taste RSI T07 · 生成有证据和时效的趋势判断（issue #147）

**结论：** 在 `experiments/taste/trend/` 下落地了可解释判定表 `table.assess(key, signals, now)`
（`harness.taste.trend/v1`）：以 `{style, audience, region, window}` 为键，对九个维度——存量 `stock`、新增 `new`、
动量 `momentum`、需求 `demand`、认可 `recognition`、暴露 `exposure`、疲劳 `fatigue`、模板化 `templating`、
差异性 `differentiation`——逐项给出状态、值、来源、覆盖、时效、不确定性、反证与可回溯记录；**分别**输出
流行阶段 `popularity_stage` 与疲劳风险 `fatigue_risk`（允许高普及与高疲劳共存），并输出双源 `growth_call`。
阈值与规则冻结在 [`trend_protocol.json`](trend_protocol.json)（`trend_protocol_sha256` 由测试校验）。
在 2026-12-23 锁定的 T02 双源快照与 T05 HN 快照上离线回放**玻璃拟态**（key `{style: glassmorphism,
audience: public_web, region: global, window: 2024-2026}`）：

- **`popularity_stage = growing`（`technical_expansion`，技术扩张）**：Chrome 11 月页面加载占比中位数
  22.23% → 28.61%（+28.7%）→ 38.48%（+34.5%），GitHub 7–11 月新建匹配仓库 371 → 2010（+441.8%）→ 4709
  （+134.3%）；存量、新增、动量均 `rising`。这只是供给/使用信号的技术扩张，不是公众偏好。
- **`fatigue_risk = unknown`（公众疲劳未知）**：T05 的 HN 评论是非穷尽的线索（`exhaustiveNbHits=false`，
  `calibrated=false`，`generalizable_to_key=false`），不能外推公众，也没有校准后的人工标签，因此不输出任何
  校准后的疲劳判定，也没有"未观察到疲劳"的说法。
- **`growth_call = meaningful_growth`**：两个协议来源同向上升且各自相对声明窗口（2024→2026）变化 ≥ 10%
  （Chrome +73.08%，GitHub +1169.27%）。
- `demand`、`recognition`、`exposure`、`differentiation`、`templating` 均为 `unknown` 并附原因；`liquid-glass`
  作为独立风格单列（无锁定测量，全 `unknown`，绝不并入 glassmorphism）。
- 合成反例 9 个（高频经典、过度采用、复兴、来源冲突、过期、单源变化、缺失需求、空样本、前瞻拒绝）全部按预期
  判定；43 个自动测试、`replay.sh` 可断言末行 `taste-trend-ok tests=43/43 cases=10
  glassmorphism_stage=growing fatigue=unknown growth=meaningful_growth digest=50055342ca47`，并接入
  `make verify`（`rust/tests/taste.rs`）。本实验完全离线：零网络、零模型调用、不读墙钟、不碰真实 `~/.harness`；
  未改 T01/T02/T05/T08/T09 的文件、未改 Rust 产品代码与 `rust/command-line.txt`。

## 交付物

| 文件 | 内容 |
|---|---|
| [`trend_protocol.json`](trend_protocol.json) | 冻结规则表：九个维度与允许的 `evidence_kind`（供给不能填需求、普及不能填暴露、使用不能填认可）、阈值、`popularity_stage` / `fatigue_risk` / `growth_mmi` 判定顺序、新鲜度 TTL、无前瞻、扩展钩子、限制；含 `trend_protocol_sha256` |
| [`trend_protocol.py`](trend_protocol.py) | 协议加载与哈希校验、RFC 3339 解析、`{"unknown": "原因"}` 工具、TTL 与新鲜度计算（纯函数、3.9 兼容） |
| [`signals.py`](signals.py) | 信号校验与规范化：必填来源/版本/窗口/覆盖/不确定性/反证/证据引用；`evidence_kind` 与维度匹配；**前瞻拒绝**（`lookahead_refused`）；序列点级记录；新鲜度 |
| [`cells.py`](cells.py) | 九个维度单元格的构建：序列方向（最近一步相对变化 vs ±10% 平坦带）、标量水平、覆盖不足 `insufficient`、过期 `stale`、跨源冲突动量、疲劳校准护栏 |
| [`table.py`](table.py) | `assess(key, signals, now)` → `TrendJudgment`；`popularity_stage` 与 `fatigue_risk` 两张独立规则表；`growth_mmi`；`trace(judgment)` |
| [`replay.py`](replay.py) | 离线回放：只读 `experiments/taste/snapshots/2026-12-23/`（T02）与 `experiments/taste/fatigue/snapshots/2026-12-23/`（T05），输出玻璃拟态判断、基线、增量与可断言末行 |
| [`trend.py`](trend.py) | CLI：`assess --key ... --signals <file> --now ...`、`replay --glassmorphism`、`trace`、`protocol [--check]` |
| [`schema/judgment.json`](schema/judgment.json) | `harness.taste.trend/v1` 的 JSON Schema（draft 2020-12） |
| [`samples/`](samples/) | 9 个合成反例样例（`harness.taste.trend.sample/v1`，各自带 `expected`）：`high_frequency_classic`、`over_adoption`、`revival`、`source_conflict`、`stale`、`single_source`、`missing_demand`、`empty_sample`、`lookahead` |
| [`tests/test_trend.py`](tests/test_trend.py) | 43 个自动测试（unittest、纯标准库、3.9 兼容），打印 `ok - <name>` 与末行 `taste trend tests: 43/43 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试 + 两次回放并断言判断摘要一致 + 10 个样例断言（含前瞻拒绝）；末行 `taste-trend-ok tests=43/43 cases=10 glassmorphism_stage=growing fatigue=unknown growth=meaningful_growth digest=50055342ca47` |
| [`../../../rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 追加两个端到端测试，接入 `make verify`（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`） |

## 九个维度与证据类型

每个维度单元格 `{status, value, unit, source, source_version, window, coverage, freshness, uncertainty,
counter_evidence, evidence_refs, records}`。`status` ∈ `rising | flat | falling | unknown | insufficient | stale`；
缺失输入一律 `value = {"unknown": "原因"}` 且 `status` 为 `unknown` / `insufficient` / `stale`，**绝不为 0**，
也**绝不从其他维度推断**。

| 维度 | 中文 | 允许的 `evidence_kind` | 规则 |
|---|---|---|---|
| `stock` | 存量 | `usage` / `presence` | 序列最近一步变化 vs ±10%；水平分 `low`/`medium`/`high`/`ubiquitous`（<5% / ≥5% / ≥20% / ≥50%） |
| `new` | 新增 | `supply` / `usage` | 同存量；GitHub 新建仓库数（供给）或 T04 供给信号 |
| `momentum` | 动量 | `derived` / `usage` / `supply` | 由存量与新增序列派生：同向取该方向；方向相反 → `unknown`（`sources_conflict`，不确定性 `high`）；单源 → 方向 + 提高不确定性 |
| `demand` | 需求 | `demand` | **只**读需求证据；供给（模板/仓库/npm/WordPress/Product Hunt）永远不填需求，尝试放进 `demand` 维度直接 `evidence_kind_not_allowed` |
| `recognition` | 认可 | `recognition` | 只读独立评委/校准认可（T09）；使用/普及不填认可；≥0.75 为 `high` |
| `exposure` | 暴露 | `exposure` | 只读实际暴露测量（T08）；流行不填暴露 |
| `fatigue` | 疲劳 | `fatigue` | 只读校准且可泛化到该受众的疲劳测量（T05 校准后）；未校准线索只到 `leads_only` |
| `templating` | 模板化 | `templating` / `supply` | ≥0.5 为 `high`；未接入 T04 时 `unknown`（`source_missing: T04`） |
| `differentiation` | 差异性 | `differentiation` / `render` | ≤0.3 为 `low`；未接入 T06 时 `unknown`（`source_missing: T06`） |

- **标量 vs 序列**：序列（存量/新增/动量，或带 `series` 的维度）的状态是**最近一步方向**（前一个数值点到最后一点
  的相对变化与 ±10% 平坦带比较）；单个标量测量（认可、暴露、疲劳、模板化、差异性）的 `status = flat` 表示
  "实测水平而非方向"，并用 `level` 给出 `low`/`high`。
- **覆盖**：`coverage` 如 `{days_present: 90, days_expected: 90}`；`days_present < days_expected`、序列数值点
  少于 2 个、或声明窗口内有 `{"unknown": …}` 点 → `status = insufficient` 且 `value = {"unknown": "insufficient_coverage: …" / "unknown_points_in_window: …"}`，不外推、不填零。
- **时效**：`freshness = {collected_at, age_seconds, stale, ttl_seconds}`，`age_seconds = now - collected_at`。
  TTL 顺序：信号自带 `freshness_ttl_seconds` → 协议 `ttl_overrides[metric]`（本实验为 7 天 = 604800 s）→
  信号上的 T01 源 `cache_freshness.max_age_seconds` → 协议默认。超过 TTL 即 `stale: true`：单元格
  `status = stale`、`value = {"unknown": "stale: …"}`，**不用于**当前阶段/疲劳/增长判定。
- **无前瞻**：`collected_at`、`event_at`、`window.end` 或任一序列点的 `collected_at`/`event_at`/`window.end`
  晚于 `now` → 在任何单元格计算之前抛出 `TrendError("lookahead_refused")`。
- **键**：`{style, audience, region, window}`（`window` 为 `YYYY-YYYY`）；信号的 `region`/`audience` 与键不符时
  被排除并记入 `excluded_signals`（如 `audience_mismatch: hackernews != public_web`）。

## 两个独立输出：流行阶段 vs 疲劳风险

`popularity_stage` **只**由 `stock / new / momentum / recognition` 计算；`fatigue_risk` **只**由
`fatigue / templating / differentiation` 计算；两者输入不相交，因此**高普及与高疲劳可以共存**（测试
`test_mainstream_and_elevated_fatigue_coexist_as_two_independent_outputs` 断言同一组信号给出
`mainstream + elevated`，把疲劳测量改为低值后阶段仍是 `mainstream`、疲劳变为 `none_observed`）。

**`popularity_stage`** ∈ `unknown | emerging | growing | mainstream | saturated | declining | reviving`（规则按序，见 `trend_protocol.json`）：

| 规则 | 条件 | 结果 |
|---|---|---|
| `R-STAGE-UNKNOWN-EMPTY` | 存量/新增/动量/认可都没有可用证据 | `unknown` |
| `R-STAGE-CONFLICT` | 存量与新增方向相反（一升一降） | `unknown`（`sources_conflict`，`uncertainty: high`） |
| `R-STAGE-REVIVING` | 存量序列曾有一个 ≤ −10% 的低谷、最近一步 ≥ +10%、当前仍低于此前峰值，且有怀旧上下文或新增上升 | `reviving` |
| `R-STAGE-DECLINING` | 存量最近一步 ≤ −10% | `declining` |
| `R-STAGE-SATURATED` | 存量水平高、最近一步平坦、新增正在下降 | `saturated` |
| `R-STAGE-MAINSTREAM-CLASSIC` | 存量水平高、最近一步平坦、认可高 | `mainstream`（`detail: classic`；老而稳**不是**衰退） |
| `R-STAGE-MAINSTREAM` | 存量水平高/极普及，且认可高或最近一步平坦或极普及 | `mainstream` |
| `R-STAGE-GROWING` | 动量上升，且存量水平高或存量与新增同时上升 | `growing`（`detail: technical_expansion`，技术扩张） |
| `R-STAGE-EMERGING` | 存量水平低/中且最近一步上升 | `emerging` |
| `R-STAGE-UNKNOWN` | 其他（如单点平坦低存量、无方向） | `unknown` |

**`fatigue_risk`** ∈ `unknown | none_observed | leads_only | elevated`（注意 `templating`/`differentiation`
本身永远不足以给疲劳判定）：

| 规则 | 条件 | 结果 |
|---|---|---|
| `R-FATIGUE-ELEVATED` | 新鲜、**已校准**、`generalizable_to_key=true` 的疲劳测量 ≥ 0.5 | `elevated`（`calibrated_verdict: true`） |
| `R-FATIGUE-LEADS-ONLY` | 新鲜、**未校准**（`calibrated != true`）、可泛化到键的疲劳线索 | `leads_only`（`calibrated_verdict: false`） |
| `R-FATIGUE-NONE-OBSERVED` | 新鲜、已校准、可泛化的疲劳测量全部 < 0.5 | `none_observed`（`calibrated_verdict: true`） |
| `R-FATIGUE-UNKNOWN-NON-GENERALIZABLE` | 有疲劳信号但不可泛化到该受众/非穷尽（如 T05 HN 对 `public_web`） | `unknown`（`label_zh: 公众疲劳未知`） |
| `R-FATIGUE-UNKNOWN-MISSING` | 没有疲劳信号 | `unknown` |

**未校准护栏**：T05 的 `calibrated=false` 线索只能给 `leads_only` 或 `unknown`，永远不能给 `elevated` 或
`none_observed`；`calibrated_verdict` 只有在已校准规则下才为 `true`。

**`growth_call`** ∈ `meaningful_growth | reported_not_trend | unknown`（协议 MMI `secondary_trend`）：

| 规则 | 条件 | 结果 |
|---|---|---|
| `R-MMI-DUAL-SOURCE` | 两个协议来源（`css_share_november_median`、`github_new_repo_count_jul_nov`）都新鲜且有数值、同向上升、各自在**声明窗口**内相对变化 ≥ +10.0% | `meaningful_growth` |
| `R-MMI-FALLING-BOTH` | 两者同向下降且各自 ≤ −10.0% | `reported_not_trend`（有意义下降，不是增长） |
| `R-MMI-DISAGREE` | 两者都存在但方向相反，或方向相同但有来源未达 10% | `reported_not_trend`（反证列出冲突/未达标来源） |
| `R-MMI-SINGLE-SOURCE` | 只有一个协议来源存在且新鲜（单源变化只报数值） | `reported_not_trend` |
| `R-MMI-MISSING` | 两个来源都缺失/过期/值为 unknown | `unknown` |

## 玻璃拟态回放（真实锁定快照，离线）

输入（只读磁盘）：

- T02 [`../snapshots/2026-12-23/`](../snapshots/2026-12-23/)：`records/observations/` 6 条 T01 观测
  （Chrome `chrome-status-timeline-508` 三条，`source_version=7ded2e7c7da5…`；GitHub `github-search-YYYY-julnov`
  三条，`source_version` 各为该查询响应 sha256）；`as_of=2026-12-23T20:53:28Z`。
- T05 [`../fatigue/snapshots/2026-12-23/`](../fatigue/snapshots/2026-12-23/)：`manifest.json`
  （`as_of=2026-12-24T00:24:53Z`）+ `records/observations/` 3 条 HN 非穷尽年度计数
  （2024: 4、2025: 17、2026 至冻结: 19，`exhaustiveNbHits=false`，`calibrated=false`）。

回放时刻 `now = 2026-12-24T12:00:00Z`（`collected_at` 距 `now` 约 15–16 小时，未超 7 天 TTL）。

| 年份 | Chrome `backdrop-filter` 11 月占比中位数 | 相对上一年 | GitHub 7–11 月新建匹配仓库 | 相对上一年 |
|---|---|---|---|---|
| 2024 | **22.23%**（22.2311205） | — | **371** | — |
| 2025 | **28.61%**（28.6105215） | **+28.7%** | **2010** | **+441.8%** |
| 2026 | **38.48%**（38.476767） | **+34.5%** | **4709** | **+134.3%** |

判断（`judgment_digest = 50055342ca47282847e7ea1a1dfa58e43f58fb5fc965e85c8c1aadccfe43977d`）：

| 输出 | 值 | 规则 | 说明 |
|---|---|---|---|
| `popularity_stage` | **`growing`**（`technical_expansion`，技术扩张） | `R-STAGE-GROWING` | 存量 `rising`（38.48%，水平 `high`，最近一步 +34.48%）、新增 `rising`（+134.28%）、动量 `rising`；仅供给/使用技术扩张，不称公众偏好 |
| `fatigue_risk` | **`unknown`**（公众疲劳未知） | `R-FATIGUE-UNKNOWN-NON-GENERALIZABLE` | T05 HN 非穷尽、未校准、不可泛化到 `public_web`；`calibrated_verdict: false` |
| `growth_call` | **`meaningful_growth`** | `R-MMI-DUAL-SOURCE` | 双源同向且各自 ≥ 10%：Chrome +73.08%、GitHub +1169.27%（2024→2026） |

九维单元格：

| 维度 | status | 值 / 原因 | 来源与窗口 |
|---|---|---|---|
| `stock` 存量 | `rising` | 38.476767%；2024→2026 +73.08%，最近一步 +34.48%；水平 `high` | `chrome-status-timeline-508`，2024/2025/2026 各 11 月（30/30 天） |
| `new` 新增 | `rising` | 4709；+1169.27%，最近一步 +134.28% | `github-search-YYYY-julnov`，各年 7/1–11/30 |
| `momentum` 动量 | `rising` | 双源同向（stock=rising, new=rising） | 由 stock 与 new 派生 |
| `demand` 需求 | `unknown` | `no demand evidence; source_missing: T04/T06/T08 (supply, render and exposure are not demand)`；反证：GitHub 供给信号存在，但供给不是需求 | — |
| `recognition` 认可 | `unknown` | `no recognition evidence; source_missing: T09 independent judge/recognition` | — |
| `exposure` 暴露 | `unknown` | `no exposure measurement; source_missing: T08 exposure/preference` | — |
| `fatigue` 疲劳 | `unknown` | `public fatigue unknown: t05-hn-fatigue-leads: calibrated=False generalizable_to_key=False`；引用 3 条 T05 HN 记录，但不用于判定 | T05 HN 非穷尽线索 |
| `templating` 模板化 | `unknown` | 非穷尽 HN 线索不可泛化 + `source_missing: T04 supply (template sameness)` | — |
| `differentiation` 差异性 | `unknown` | `no differentiation measure; source_missing: T06 render/differentiation` | — |

为什么是 `fatigue_risk = unknown` 而不是 `leads_only`：T05 的线索来自 HN Algolia 非穷尽搜索（`exhaustiveNbHits=false`、
计数漂移、HN 用户不是公众）且 `calibrated=false`；把它记为 `leads_only` 会暗示它对 `public_web` 有可泛化含义。
因此回放把 T05 信号挂到键的受众下但标 `generalizable_to_key=false`：疲劳单元格 `unknown`，`label_zh` 为
**公众疲劳未知**，反证列出 T05 的全部限制（`calibrated=false`、非穷尽、49044238 与 45690934 不是疲劳）。若未来
T05 产出可泛化到 `public_web` 的未校准线索，规则 `R-FATIGUE-LEADS-ONLY` 会给出 `leads_only`；只有真实独立人工
标签且达到 MMI（precision ≥ 0.80、recall ≥ 0.60）校准后，才可能 `elevated` / `none_observed`。

`liquid-glass` 是独立风格：`replay.py --liquid-glass` 以同样的键（`style=liquid-glass`）回放，所有单元格 `unknown`
（没有任何锁定源测量 Liquid Glass），绝不并入 glassmorphism 的计数或趋势。

## 合成反例（`samples/`，全部 `synthetic`；五个必需反例 + 四个补充）

| 样例 | 场景 | 输入要点 | 预期与结果 |
|---|---|---|---|
| `high_frequency_classic` | 高频经典 | 存量 31.0/32.0/31.5（高且平坦）、新增 4000/4100/4050、认可 0.82（已校准）、疲劳 0.12（已校准） | `popularity_stage=mainstream`（`classic`，规则 `R-STAGE-MAINSTREAM-CLASSIC`），`fatigue_risk=none_observed`，`growth_call=reported_not_trend`，认可 `level=high`；**不因老而判衰退** |
| `over_adoption` | 过度采用 | 存量 35/45/55 仍升、模板化 0.72（高）、差异性 0.15（低）、疲劳线索 0.60（**未校准**）、认可 0.80（已校准） | `popularity_stage=mainstream` 与 `fatigue_risk=leads_only` **共存**；`templating=flat(high)`、`differentiation=flat(low)`；未校准线索不给 `elevated` |
| `revival` | 复兴 | 存量 18.0 → 12.0（−33.3% 低谷）→ 15.5（+29.2%，仍低于 2024 峰值）、新增 300/200/450 上升、怀旧上下文信号、疲劳 0.08（已校准） | `popularity_stage=reviving`（`revival`，`R-STAGE-REVIVING`），`fatigue_risk=none_observed`；**不是** `declining` |
| `source_conflict` | 来源冲突 | Chrome 20/25/31（+55%）上升，GitHub 2000/1500/1100（−45%）下降 | `growth_call=reported_not_trend`（`R-MMI-DISAGREE`，反证列出 `source conflict` 与 `disagreeing source`）；`popularity_stage=unknown`（`sources_conflict`，`uncertainty=high`）；动量 `unknown` |
| `stale` | 过期 | 两段序列都在 `2026-11-01T00:00:00Z` 采集，距 `now=2026-12-24T12:00:00Z` 53 天 > 7 天 TTL | 存量/新增 `status=stale`、`freshness.stale=true`、`value={"unknown": "stale: …"}`；`popularity_stage=unknown`、`growth_call=unknown`（`R-MMI-MISSING`），反证列 `stale source` |
| `single_source` | 单源变化 | 只有 Chrome 22/28/38，GitHub 缺失 | `growth_call=reported_not_trend`（`R-MMI-SINGLE-SOURCE`）；仍是 `growing`（单源技术扩张，不确定性 `medium`） |
| `missing_demand` | 缺失需求 | T04 风格供给信号（npm 包数、WordPress 主题数）在 `new`/`templating` 维度 | `demand=unknown`，原因 `source_missing: …`，反证 `supply signals present (npm_package_count, wordpress_theme_count) but supply is not demand`；`records=[]`、`evidence_refs=[]` |
| `empty_sample` | 空样本 | 无信号 | 九维全部 `unknown`+原因，阶段/疲劳/增长 `unknown`，绝不为 0 |
| `lookahead` | 前瞻 | `collected_at=2026-12-25T00:00:00Z > now` | 拒绝：`TrendError("lookahead_refused")`（CLI 退出非零并打印 `not ok - lookahead_refused: …`） |

## 扩展钩子（已定义，未接入运行）

`assess` 接受任意带合法 `dimension` 与 `evidence_kind` 的信号；缺少时单元格为 `unknown` 且原因写明
`source_missing: <T0x>`：

| 子任务 | `evidence_kind` | 可填维度 | 永不填 | 缺失原因示例 |
|---|---|---|---|---|
| T04 供给（npm / WordPress / Product Hunt） | `supply` | `new`、`templating`、`stock` | **`demand`** | `source_missing: T04 supply (npm/WordPress/Product Hunt)` |
| T06 渲染/差异性 | `render` | `differentiation` | `demand`、`fatigue` | `source_missing: T06 render/differentiation` |
| T08 暴露/偏好 | `exposure` | `exposure` | `recognition`、`fatigue` | `source_missing: T08 exposure/preference` |
| T09 独立评委/认可 | `recognition` | `recognition` | `fatigue`、`exposure` | `source_missing: T09 independent judge/recognition` |
| T05 校准疲劳 | `fatigue` | `fatigue` | `stock`/`new`/`momentum` | `source_missing: T05 calibrated labels (leads only)` |

测试 `test_adding_t04_supply_does_not_populate_demand` 与 `test_extension_hook_signals_populate_only_their_own_dimensions`
断言：加入 T04 供给信号**不会**填充 `demand`（与未加时 `demand` 单元格逐字节相同，反证新增供给项名）；
T06/T08/T09 信号只填各自维度，其他维度保持 `unknown`。

## 可复跑命令

```sh
python3 -B experiments/taste/trend/tests/test_trend.py
python3 -B experiments/taste/trend/replay.py --glassmorphism
python3 -B experiments/taste/trend/replay.py --liquid-glass
python3 -B experiments/taste/trend/trend.py protocol --check
python3 -B experiments/taste/trend/trend.py assess --signals experiments/taste/trend/samples/over_adoption.json --json
python3 -B experiments/taste/trend/trend.py trace --signals experiments/taste/trend/samples/revival.json --json
sh experiments/taste/trend/replay.sh
cargo test --test taste
```

`replay.sh` 末行可断言：

```text
taste-trend-ok tests=43/43 cases=10 glassmorphism_stage=growing fatigue=unknown growth=meaningful_growth digest=50055342ca47
```

两次运行逐字节一致（测试 `test_assess_is_deterministic_across_two_runs_and_hash_seeds` 在三个
`PYTHONHASHSEED` 下比较），`replay.sh` 内也两次回放并比较 `judgment_digest`。

## 输入版本

| 输入 | 路径 | 版本 / 摘要 |
|---|---|---|
| 趋势冻结协议 | [`trend_protocol.json`](trend_protocol.json) | `trend_protocol_sha256 = e911a04958e466ba4f328918838edda9e09d54afcc746b6693e2d016ce7f62d0`；父协议 `57343a1d…` |
| T02 锁定快照 | [`../snapshots/2026-12-23/`](../snapshots/2026-12-23/) | `as_of=2026-12-23T20:53:28Z`；T01 记录摘要 `83425951f174`；Chrome `source_version=7ded2e7c…`、GitHub `eb34344c…`/`d03f4dc3…`/`5b3c5835…` |
| T05 锁定快照 | [`../fatigue/snapshots/2026-12-23/`](../fatigue/snapshots/2026-12-23/) | `as_of=2026-12-24T00:24:53Z`；T01 记录摘要 `1dc40b659aa0`；`source_version=adc268a2…` |
| 合成反例 | [`samples/*.json`](samples/) | `synthetic`；所有数值为演示用，不是实测 |
| 玻璃拟态判断 | `replay.py` 输出 | `judgment_digest = 50055342ca47282847e7ea1a1dfa58e43f58fb5fc965e85c8c1aadccfe43977d` |

## 真实与模拟

| 部分 | 性质 |
|---|---|
| 玻璃拟态回放中的 Chrome/GitHub 数字（22.23/28.61/38.48；371/2010/4709） | **实测**（T02 锁定快照 2026-12-23，`synthetic: false`） |
| 玻璃拟态回放中的 HN 计数（4/17/19） | **实测但非穷尽**（T05 锁定快照，`exhaustiveNbHits=false`，只作线索、不读作增长） |
| 判定表、规则、协议、43 个测试、回放脚本 | **确定性代码**（无网络、无模型、无墙钟） |
| `samples/` 全部样例 | **合成**（`synthetic: true`），只用于验证规则与反例 |
| 疲劳的"已校准"路径（`elevated`/`none_observed`） | 只在合成信号上测试过；**真实世界没有已校准疲劳测量**，玻璃拟态回放为 `unknown` |

## 限制

- **离线**：只读锁定快照；`replay.py` / `table.py` / `cells.py` / `signals.py` / `trend_protocol.py` 不 import
  `urllib`/`socket`/`http` 等网络库（测试静态检查 + 禁用 `socket.socket`/`urllib.request.urlopen`），零模型调用、零费用。
- **公众疲劳未知**：T05 未校准（`calibrated=false`）、非穷尽、HN 用户不代表公众；本实验不声称任何真实疲劳结论，
  `fatigue_risk` 对玻璃拟态为 `unknown`。
- **供给 ≠ 需求**：Chrome 占比是页面加载占比（不是网站占比、不是用户偏好、不是渲染效果）；GitHub 计数是创建窗口
  内名称/描述匹配的仓库数（不是采用、不是生产使用、不是需求）；模板/npm/WordPress/Product Hunt 供给永远不填需求。
- **只报技术扩张**：`growing`/`technical_expansion` 仅表示供给与使用信号在上升，不表示公众喜欢、设计质量或网站占比；
  `meaningful_growth` 只是协议 MMI 的数值判定。
- **7 天 TTL 是声明值**：协议 `freshness` 为闭合历史窗口的回放声明了 7 天观察有效期（T01 源记录的 `cache_freshness`
  是 HTTP 缓存指令，1 小时/24 小时）；过期样例把 `now` 放在采集后 53 天。这是冻结协议参数，不是实测结论。
- **阈值是预声明的可解释启发式**：平坦带 ±10% 沿用 T01 MMI `secondary_trend`；存量水平带（5/20/50%）、认可 0.75、
  模板化 0.5、差异性 0.3、疲劳 0.5 是预先声明的表规则，未用真实人工标签校准。
- **未做**：未联网采集新数据；未接入 T04/T06/T08/T09 的真实输出；未做 T12 预测回测；未改任何 T01/T02/T05/T08/T09
  文件、未改 Rust 产品代码与 CLI 语法。

## 对应 issue #147 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 以风格、受众、地区、时间窗为键，分列九个维度，每项附来源、覆盖、时效、不确定性及反证 | `table.assess`、`cells.py`、`signals.py`、`schema/judgment.json` | `test_judgment_output_has_all_required_fields_and_traceable_windows`、`test_missing_dimension_is_unknown_with_reason_never_zero` |
| 先实现可解释判定表，分别报告流行阶段与疲劳风险；允许高普及和高疲劳共存 | `_stage_from_cells`、`_fatigue_from_cells`、`trend_protocol.json` | `test_mainstream_and_elevated_fatigue_coexist_as_two_independent_outputs`、`test_uncalibrated_leads_never_give_elevated_or_a_calibrated_verdict`、`test_templating_and_differentiation_alone_never_produce_a_fatigue_verdict` |
| 可选接入 T04/T06/T08；缺失不能用供给代替需求 | 扩展钩子 + `evidence_kind` 匹配（`evidence_kind_not_allowed`） | `test_adding_t04_supply_does_not_populate_demand`、`test_supply_signal_cannot_be_placed_in_demand_dimension`、`test_usage_does_not_fill_recognition_and_popularity_does_not_fill_exposure`、`test_extension_hook_signals_populate_only_their_own_dimensions` |
| 玻璃拟态回放支持技术扩张、公众疲劳未知 | `replay.py` 读 T02 + T05 锁定快照 | `test_glassmorphism_replay_is_technical_expansion_with_public_fatigue_unknown`、`test_glassmorphism_replay_uses_the_locked_t02_baseline_and_deltas`、`test_glassmorphism_replay_never_reads_non_exhaustive_hn_counts_as_growth`、`test_glassmorphism_replay_cli_prints_assertable_last_line` |
| 高频经典、过度采用、复兴、来源冲突、过期反例 | `samples/*.json` + 规则表 | `test_counterexample_high_frequency_classic`、`test_counterexample_over_adoption_allows_high_prevalence_and_fatigue_together`、`test_counterexample_revival_is_not_decline`、`test_counterexample_source_conflict_blocks_meaningful_growth`、`test_counterexample_stale_is_not_a_current_verdict`、`test_counterexample_single_source_is_reported_not_trend`、`test_counterexample_missing_demand_not_filled_by_supply`、`test_counterexample_empty_sample_is_unknown_never_zero`、`test_counterexample_lookahead_is_refused_with_named_error` |
| MMI 规则（双源同向且各 ≥ 10%）与无前瞻 | `growth_mmi`、`validate_signal` | `test_mmi_both_sources_same_direction_and_each_at_least_10_percent`、`test_mmi_below_10_percent_on_one_source_is_reported_not_trend`、`test_mmi_exactly_10_percent_counts_as_meaningful`、`test_mmi_both_falling_is_reported_not_trend`、`test_mmi_declared_window_restricts_points`、`test_lookahead_refused_for_event_at_window_end_and_series_point` |
| 每个结论能回溯原始窗口 | `records` + `trace(judgment)`（键→单元格→来源→记录→原始窗口） | `test_trace_chain_key_to_cell_to_source_to_record_to_raw_window_for_every_cell`、`test_trace_includes_unknown_cell_reasons_without_inventing_records` |
| 附可复跑命令、输入版本、结果与限制；联网离线分开；通过 `make verify` | 本 README、`replay.sh`、`trend.py`、`rust/tests/taste.rs` | `test_protocol_is_frozen_and_hashed`、`test_editing_the_protocol_changes_its_hash_and_check_fails`、`test_protocol_cli_check_passes_on_frozen_file`、`test_assess_is_deterministic_across_two_runs_and_hash_seeds`、`test_replay_makes_no_network_calls`、`test_modules_import_no_network_or_model_client`、`test_cli_assess_trace_and_replay_commands`、`cargo test --test taste` |
