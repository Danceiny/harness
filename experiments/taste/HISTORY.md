# Taste RSI T02 · Chrome 与 GitHub 双源历史回放（issue #142）

**结论：** 用 Chrome Status `/data/csspopularity` 核对 `backdrop-filter`（`bucket_id=508`）并在
`/data/timeline/csspopularity?bucket_id=508` 上逐年算 11 月 30 个日比例的中位数，再用 GitHub Search
`glassmorphism in:name,description fork:false` 按 `created` 窗口（7 月 1 日–11 月 30 日）统计新建匹配仓库数，
统一输出 T01 的 `observation` 记录。2026-12-23 锁定快照离线回放的实测基线是：

| 年份 | Chrome `backdrop-filter` 11 月页面加载占比中位数 | `days_present` | GitHub 7–11 月新建匹配仓库数 | `incomplete_results` |
|---|---|---|---|---|
| 2024 | **22.23%**（精确 `22.2311205`，ratio `0.222311205`） | 30/30 | **371** | `false` |
| 2025 | **28.61%**（精确 `28.6105215`，ratio `0.286105215`） | 30/30 | **2010** | `false` |
| 2026 | **38.48%**（精确 `38.476767`，ratio `0.38476767`） | 30/30 | **4709** | `false` |

Chrome 三年与验收值 22.23 / 28.61 / 38.48 完全一致。**GitHub 实测是 371 / 2010 / 4709**，比验收描述
371 / 2011 / 4710 各少 1（2025 与 2026；`incomplete_results` 均为 `false`）。本目录不把数字改成验收值：
`expected.json` 锁定的是 2026-12-23 实测值，验收读数（2011、4710）单列在
`acceptance_2026_12_23` 与 `report.json` 的 `acceptance` 字段里，`replay` 与测试显式报告差异
（`delta=-1`），在线 `drift` 另行核对。2026-12-23 当天 20:53Z（本快照）与 21:06Z（drift 复跑）两次
联网结果都是 371 / 2010 / 4709。未改 T01 的协议、schema、style 定义、`taste.py` 与公共样例。

## 交付物

| 文件 | 内容 |
|---|---|
| [`history.py`](history.py) | 采集与回放 CLI（纯标准库、`urllib.request`、Python 3.9 兼容）：`fetch`（联网写锁定快照）、`replay`（离线只读快照）、`drift`（联网复跑、只报漂移、绝不覆盖锁定快照）；可注入假 fetcher 做单测 |
| [`snapshots/2026-12-23/manifest.json`](snapshots/2026-12-23/manifest.json) | 快照清单 `harness.taste.history-manifest/v1`：`as_of`、`protocol_sha256`、5 个来源的 `{id, url, http_status, fetched_at, sha256, bytes, version}` |
| [`snapshots/2026-12-23/raw/`](snapshots/2026-12-23/raw/) | 锁定原始响应（`*.json.txt`）：两个 Chrome 数组 + 三个 GitHub 聚合响应（只保留 `total_count`、`incomplete_results`、`items: []`，丢弃仓库/用户条目） |
| [`snapshots/2026-12-23/expected.json`](snapshots/2026-12-23/expected.json) | 基线 `harness.taste.history-expected/v1`：四舍五入到 2 位小数的验收值、精确值、ratio、`days_present`、GitHub 计数与查询文本 |
| [`snapshots/2026-12-23/report.json`](snapshots/2026-12-23/report.json) | 离线重算的报告 `harness.taste.history-report/v1`（含 `report_digest`、字段含义与禁止推断项） |
| [`snapshots/2026-12-23/records/`](snapshots/2026-12-23/records/) | 由快照生成的 **合法 T01 快照目录**：1 个 style、4 个 source、6 个 observation + `snapshot.json`（`taste.py validate-snapshot` / `replay` 可直接校验） |
| [`tests/test_history.py`](tests/test_history.py) | 23 个离线测试：锁定快照回放、基线断言、同摘要重放、零网络回放，以及假 fetcher 的失败模式（429、403、`incomplete_results: true`、缺 11 月某日、空响应、属性改名 `核对属性名`、结构变化缺 `day_percentage`、失败保留旧值并标 stale、drift 不覆盖快照） |
| `rust/tests/taste.rs` | 追加两个端到端测试：运行 `test_history.py` 并断言必需测试名；运行 `history.py replay` 并断言 JSON 里的基线数字；`experiments/taste/replay.sh` 追加 T02 历史测试与锁定快照回放 |

未改 Rust 产品代码、CLI 语法与 `rust/command-line.txt`。

## 联网与离线分开

**离线（回归用，零网络）**：`replay` 只读锁定快照目录里的 `manifest.json` 与 `raw/`，校验每个响应的
sha256 与字节数，重算 `report.json`、`expected.json` 的比对和 `records/`，并对生成的 T01 快照调用
`taste.validate_snapshot` / `taste.replay_snapshot` 两次断言摘要一致。

```sh
python3 -B experiments/taste/history.py replay --snapshot experiments/taste/snapshots/2026-12-23
cargo test --test taste
sh experiments/taste/replay.sh
```

`replay` 打印 JSON 摘要（`ok: true`、`diffs: []`、`chrome_rounded_2dp`、`github_total_count`、
`records_digest`、`report_digest`、`acceptance` 漂移表）；`sh experiments/taste/replay.sh` 末行可断言：

```text
taste-replay-ok tests=42/42 history=23/23 digest=4f2ebe2ebe11 records=83425951f174
```

**在线（采集或漂移核对时手动运行，一次每个查询，查询间 sleep 7 秒）**：

```sh
python3 -B experiments/taste/history.py fetch --out experiments/taste/snapshots/2026-12-23
python3 -B experiments/taste/history.py drift --snapshot experiments/taste/snapshots/2026-12-23
```

`fetch` 会重写 `--out` 目录（用于建立新快照，例如新日期目录）；`drift` 只发请求、与锁定快照比较并打印
`changed` 与逐年的 locked/live 值，**绝不写入或覆盖锁定快照**。本仓库提交的是 2026-12-23 的锁定快照；
回归只看它，在线漂移另报（例如接口更新一天后 `drift` 会报 `changed: true`）。

## 输入版本（2026-12-23 锁定快照 `as_of = 2026-12-23T20:53:28Z`）

| 来源 id | URL | HTTP | 抓取时刻 (UTC) | 响应 sha256 | 字节 |
|---|---|---|---|---|---|
| `chrome-csspopularity` | `https://chromestatus.com/data/csspopularity` | 200 | `2026-12-23T20:52:54Z` | `90c5d33f95fd29ab502faf469ba3e75161d7db3dc35cb6b98b2fbfaa348016de` | 98358 |
| `chrome-timeline-508` | `https://chromestatus.com/data/timeline/csspopularity?bucket_id=508` | 200 | `2026-12-23T20:52:59Z` | `7ded2e7c7da547d1f2bc5e2279bc1ff14ba2d1106eb13509e4167b307671a626` | 375531 |
| `github-search-2024-julnov` | `https://api.github.com/search/repositories?q=glassmorphism+in%3Aname%2Cdescription+fork%3Afalse+created%3A2024-07-01..2024-11-30&per_page=1` | 200 | `2026-12-23T20:53:11Z` | `eb34344c5d8ee38cade18a2293f765148da91824c73c3e1ab9983c50e17a4820` | 57 |
| `github-search-2025-julnov` | `https://api.github.com/search/repositories?q=glassmorphism+in%3Aname%2Cdescription+fork%3Afalse+created%3A2025-07-01..2025-11-30&per_page=1` | 200 | `2026-12-23T20:53:19Z` | `d03f4dc35fbf8581fd5773839281969ec11c73ed4f3b780ecb8f53b38fa811f9` | 58 |
| `github-search-2026-julnov` | `https://api.github.com/search/repositories?q=glassmorphism+in%3Aname%2Cdescription+fork%3Afalse+created%3A2026-07-01..2026-11-30&per_page=1` | 200 | `2026-12-23T20:53:28Z` | `5b3c583565b81af82551dc0eb0f41ccc742f72caeee7d35f604a6042cd58d0e4` | 58 |

`version` 字段记录响应头里存在的 `date`、`cache-control`、`expires`、`etag`/`last-modified`（如有）与
`x-ratelimit-*`（GitHub）。Chrome 两个响应不提供 `etag`/`last-modified`，以 `date` 与内容 sha256 为版本。
GitHub 原始响应含仓库与 owner 条目；`history.py` 写入快照前只保留 `total_count`、`incomplete_results`
并把 `items` 置空，只存聚合计数，不存任何仓库名、owner 或个人信息（`sha256` 是精简后字节的摘要）。
`records/` 里每条 observation 的 `source_version`、`evidence.response_digest` 都指向该 sha256。

## 口径与计算规则

**Chrome（`chrome_status_timeline`，`unit=share_of_page_loads`，`unit_scale=percent`）**

1. 先请求 `/data/csspopularity`，找到 `property_name == "backdrop-filter"` 的行，核对
   `bucket_id == 508` 且 `day_percentage` 为数值；否则记 unknown 并拒绝使用时间线。
2. 请求 `/data/timeline/csspopularity?bucket_id=508`，逐行核对 `property_name == "backdrop-filter"`、
   `bucket_id == 508`、`date` 与 `day_percentage` 为数值；任何一行属性名不是 `backdrop-filter` 都
   **拒绝使用**并报 `property_name_mismatch: 核对属性名`（测试 `test_renamed_property_is_refused_as_unknown`）。
3. 每年取 11 月 `YYYY-11-01..YYYY-11-30` 的日 `day_percentage`（0–1 的 ratio）：要求 30 天齐全、
   无同日冲突。中位数用 `Decimal` 计算（偶数个取中间两值的平均），乘 100 得 percent；同时保存精确字符串。
4. `event_at = YYYY-11-30T23:59:59Z`，`window = [YYYY-11-01T00:00:00Z, YYYY-11-30T23:59:59Z]`，
   `collected_at` = 时间线抓取时刻，`region = global`（接口只发布全局聚合，不发布地区）。
5. 交叉核对：`/data/csspopularity` 的 `backdrop-filter` 最新一天与时间线最后一行（日期与数值）必须一致，
   记入 `report.json` 的 `chrome.cross_check`。

**GitHub（`github_search`，`unit=repo_count`，`unit_scale=count`）**

1. 查询 `glassmorphism in:name,description fork:false created:YYYY-07-01..YYYY-11-30`，`per_page=1`。
2. 保留 `total_count` 与 `incomplete_results`；`incomplete_results: true` 记
   `{"unknown": "incomplete_results: true ..."}`，绝不填零；HTTP 403/429 记 `{"unknown": "rate_limited: http_..."}`；
   其它非 200 或结构变化（缺 `total_count`/`incomplete_results`、空响应、非 JSON）记 `{"unknown": "..."}`。
3. 403/401 的源在 T01 source 记录里 `enabled=false`（T01 协议的停止条件 `source_forbidden_403`）。
4. `event_at = YYYY-11-30T23:59:59Z`，`window = [YYYY-07-01T00:00:00Z, YYYY-11-30T23:59:59Z]`，
   `collected_at` = 该查询抓取时刻，`region = global`。

**缺日、限流、搜索不完整都不填零**（`expected.json` / `report.json` 中相应 `value` 是 `{"unknown": "原因"}`）：

| 情况 | 报告与观测里的值 | 规则 |
|---|---|---|
| 11 月缺任意一天（少于 30 天） | `value = {"unknown": "missing_days: ..."}`, `days_present` 照实记 | 不做插值/外推/当 0；该年 unknown，其余年不受影响 |
| 同日重复且值冲突 | `{"unknown": "duplicate_day_conflict: ..."}` | 拒绝计算 |
| 缺 `day_percentage` / 非数值 / 越界 0..1 | `{"unknown": "structure_change: ..."}` | 拒绝该年 |
| `bucket_id` 不符或时间线属性名不是 `backdrop-filter` | `{"unknown": "property_name_mismatch: 核对属性名 ..."}` | 整个时间线拒绝使用 |
| GitHub HTTP 403 / 429 | `{"unknown": "rate_limited: http_403"}`（429 类似） | 不重试绕过；403 源 `enabled=false` |
| GitHub `incomplete_results: true` | `{"unknown": "incomplete_results: true ..."}` | 保留 `total_count` 与 `incomplete_results: true` 原值供核查，值仍为 unknown |
| 空响应 / 结构变化 / 其它 HTTP 错误 | `{"unknown": "empty_response" / "structure_change: ..." / "http_5xx"}` | 不填零 |
| 某次 fetch 失败（有上一份快照时） | 保留上一份快照的值，manifest 标 `stale: true` + `stale_reason` | 不丢数据、不当作新值 |

`chrome` 与 `github` 的 `denominator`、`sample_size` 都是显式 `{"unknown": "原因"}`（见下节）。

## 全站对照分母：显式缺失

Chrome Status 的 `/data/csspopularity` 是 962 行 `{bucket_id, date, day_percentage, property_name}` 的数组，
`/data/timeline/csspopularity?bucket_id=508` 是 3799 行同样结构的数组，**只发布 `day_percentage`（该属性在
Chrome 页面加载中的占比，0–1 的 ratio）**，不发布页面加载总数、站点数或总样本量；数组里没有汇总行
（`property_name: "all"` 是另一个普通属性，`day_percentage=0.165`，不是分母）。因此：

- Chrome 观测的 `denominator = {"unknown": "chrome_status_publishes_day_percentage_only_no_page_load_total_exposed"}`，
  `sample_size = {"unknown": "chrome_status_day_percentage_has_no_sample_size"}`；百分比的隐含分母是
  “记录了该属性的 Chrome 页面加载”，但分母数量接口不暴露，不编造。
- GitHub Search 观测的 `denominator = {"unknown": "repository_search_has_no_known_universe"}`，
  `sample_size = {"unknown": "search_total_has_no_sample_size"}`；搜索总库规模不可知。
- GitHub 搜索甚至只返回 `total_count`，不给出可枚举的 `items`（`per_page=1` 仅取 1 条且已丢弃）；不是
  全站仓库占比。

## 限制（禁止推断网站占比或用户喜爱）

- **Chrome 口径**：`day_percentage` 是包含 `backdrop-filter` CSS 属性的 Chrome 页面加载占比，**不是**
  网站占比（按站点计数）、**不是**用户偏好或喜爱度、**不是**渲染效果证明（CSS 声明不等于渲染出模糊）、
  也**不是**大众审美或采用率。它只是供给/使用信号。
- **GitHub 口径**：`total_count` 是名称/描述在**采集当天**匹配 `glassmorphism` 且 `created_at` 落在
  7 月 1 日–11 月 30 日的仓库数（`fork: false`）。**创建时间与今天可检索的描述必须分开看**：`created:`
  过滤的是仓库创建时间；名称/描述匹配的是**今天**的文本。一个 2024 年创建、2026 年才改描述加上
  `glassmorphism` 的仓库会计入 2024；一个创建时带该词、后来改掉描述的仓库则不会计入。因此这不是
  “创建时就叫 glassmorphism 的仓库数”，不是采用、不是生产使用、不是需求、不是质量，也不是用户喜爱。
- **两源只说明供给/使用信号在增长**：2024→2026 两个来源同向上升（Chrome 22.23%→28.61%→38.48%，
  GitHub 371→2010→4709），这是 T07/T12 的“探索基线”；它们对**大众疲劳**、**用户是否喜欢**、
  **设计质量**一无所知（T05/T09/T10/T11 的职责）。禁止由本基线推断网站占比或用户喜爱。
- **验收差异**：GitHub 2025/2026 实测 2010/4709，与验收描述 2011/4710 各差 1；原因未定位（同日两次
  联网与不同参数写法一致返回 2010/4709），按“在线漂移另报”记录，不改锁定值、不向 2011/4710 对齐。
- **不完整与限流**：未认证 GitHub Search 限流 10 次/分钟；一次仅 3 个查询、间隔 7 秒；任何 403/429/
  `incomplete_results: true`/缺日都输出 unknown，不填零。
- **未做的事**：未取全年 `created` 窗口（12 个月）作为次级核对，未取全站分母（接口不提供），未拉取
  仓库条目明细，未改 T01 冻结协议与 schema，未做 T03 增量采集，未调用模型、未花钱。

## 下一步

- **T07 #147 趋势判断**：用本基线（`expected.json` 与 `records/` 的 6 条 observation）做双源趋势与
  MMI（`>= 10%` 相对变化、双源同向）判断；疲劳与喜爱保持 unknown，待 T05/T09/T10。
- **T03 #143 增量采集**：在本 `history.py` 之上做可恢复、限额的每日采集（新日期目录，每次 `replay`
  形成新快照，`drift` 对新旧快照报差异）；本文件的 `drift` 与 `stale` 机制是起点。
- **复跑**：`python3 -B experiments/taste/tests/test_history.py`、`sh experiments/taste/replay.sh`、
  `cargo test --test taste`、`make verify`。

## 对应 issue #142 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 2026-12-23 探索基线 2024–26 年 22.23%、28.61%、38.48% 和 371、2011、4710 | Chrome 三年一致；GitHub 实测 371/2010/4709，差异单列在 `expected.json.acceptance_2026_12_23` 与 `report.json.acceptance` | `test_locked_snapshot_replays_exact_chrome_baseline`、`test_locked_snapshot_replays_exact_github_counts`、`test_acceptance_drift_is_reported_separately_not_hidden` |
| 锁定快照做回归，在线漂移另报 | `snapshots/2026-12-23/`（`raw/` + `manifest.json` + `expected.json`）、`history.py replay`（离线）、`history.py drift`（在线不覆盖） | `test_locked_snapshot_replays_to_the_same_digest_twice`、`test_replay_makes_no_network_calls`、`test_drift_reports_changes_without_overwriting_locked_snapshot` |
| 缺日、限流和搜索不完整均不填零 | `compute_chrome_year`、`parse_github`、`{"unknown": ...}` | `test_missing_november_day_is_unknown_never_zero`、`test_429_is_rate_limited_unknown_never_zero`、`test_403_is_rate_limited_unknown_and_disables_source`、`test_incomplete_results_is_unknown_never_zero`、`test_empty_response_is_unknown_never_zero`、`test_renamed_property_is_refused_as_unknown`、`test_structure_change_missing_day_percentage_is_unknown`、`test_failed_fetch_keeps_previous_value_and_marks_stale` |
| 禁止推断网站占比或用户喜爱 | `report.json.field_notes`、`records/` 里 T01 source 的 `cannot_establish`、本 README 限制 | `test_observations_carry_explicit_unknown_denominator_and_sample_size`、`test_public_samples_validate_against_schemas`（T01 源记录仍声明不能证明用户偏好/网站占比） |
| 附可复跑命令、输入版本、结果与限制；联网离线分开；通过 `make verify` | 本 README、`history.py` 的 `fetch`/`replay`/`drift`、`records/` 通过 T01 校验、`rust/tests/taste.rs` | `test_records_validate_with_t01_and_replay_aggregates`、`cargo test --test taste`、`make verify` |
