# Taste RSI T03 · 可恢复、限额的增量采集任务（issue #143）

**结论：** 在 `experiments/taste/collector/` 下落地了一次性采集入口 `collect.py`（`run` / `replay` / `reenable`）、
来源清单 `sources.json`、样例状态 `state/`、离线测试 `tests/test_collector.py`（37 个）、离线重放 `replay.sh`、
在线真实增量演示 `demo_live.py` / `demo_live.sh` 与演示产物 `demo/`，并接入 `make verify`（`rust/tests/taste.rs`）。
核心保证：按 `(来源, 查询, 时间窗)` 幂等落盘，**先写快照再推进游标**；同一窗口第二次运行 0 请求（`skipped_fresh`），
不重复计数；快照已提交而游标未推进时重启**领养快照**（`recovered_adopted`）且不重取；403 停用该源并报告、
其余源继续；429 按 `Retry-After` 退避重试；空 202/空响应、结构漂移、失败均**保留旧值并标 `stale`，绝不填零**；
每次请求记一行账本（请求、字节、延迟、tokens=0、cost=0.0、人工分钟=0）；基础采集**零模型调用**；预算耗尽即停
（`budget_exhausted`）；**不安装**任何 cron/launchd/后台任务。真实在线演示（GitHub Search 单源，3 次请求、
16206 字节、每次间隔 ≥1.2 s、未认证限额 10 次/分与 60 次/时远未触达）完成两次真实增量（4708 → 4708，新窗口）
与一次中断恢复。未改 Rust 产品代码与 `rust/command-line.txt`，未触碰 T01/T02/T05/T07/T08/T09 文件，未调用模型、未花钱。

## 交付物

| 文件 | 内容 |
|---|---|
| [`sources.json`](sources.json) | 来源清单 `harness.taste.collector.sources/v1`：3 个源（`chrome-csspopularity`、`chrome-timeline-508`、`github-search`），每个含 `kind`、`url`/`query` 模板、`terms` 访问条款、`cache_freshness`（含按节奏的 `max_age_seconds`）、`rate_limit`、`enabled` 开关、`budget`、`on_403`、`on_429`、`stale_after_failures`、`cadences` |
| [`collect.py`](collect.py) | 一次性采集入口（纯标准库、Python 3.9 兼容）：`run`（在线；`--dry-run`/`--offline` 不联网）、`replay`（离线）、`reenable`（人工重新启用被 403 停用的源）；复用 T02 `history.py` 的 `urllib_fetcher`、`_sha256`、`_sanitize_github_body`、`version_of` 与 T01 `taste.py` 的规范摘要与 `protocol_sha256` |
| [`state/`](state/) | 样例状态目录（`cursor.json`、`units.json`、`ledger.jsonl`），由离线假 fetcher 生成，用来展示状态形状；真实运行状态写在 `--state-dir` 指定的位置 |
| [`tests/test_collector.py`](tests/test_collector.py) | 37 个离线测试（unittest，纯标准库，注入假 fetcher / 假 sleep / 假 clock，零真实等待、零网络）：打印 `ok - <name>` 与末行 `taste collector tests: 37/37 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试并离线重放 `demo/state` 两次（同摘要、0 网络、3 条账本、含恢复单元）；末行 `taste-collector-ok tests=37/37 requests=3 digest=<短 sha>` |
| [`demo_live.py`](demo_live.py) / [`demo_live.sh`](demo_live.sh) | **在线**演示脚本（单源 `github-search`，3 次真实请求）：拉取→同窗跳过→次日新窗→快照后崩溃→重启恢复→离线重放 |
| [`demo/`](demo/) | 真实在线演示产物：`registry.json`、`state/`（`cursor.json`、`units.json`、`ledger.jsonl`、`snapshots/github-search/*.json.txt` + `.meta.json`）、`ledger.jsonl`、`report.json`、`summary.json`。GitHub 响应已脱敏为 `items: []` 只留 `total_count` 与 `incomplete_results`，每个 58 字节 |
| [`rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 追加 `the_taste_collector_tests_hold` 与 `the_taste_collector_replay_runs_end_to_end`：以 `PYTHONDONTWRITEBYTECODE=1` 运行测试与 `replay.sh`，断言摘要行、末行 `taste-collector-ok` 与必需测试名 |

## 来源清单、访问条款与限额

| 来源 id | kind | URL / 查询 | 访问条款 | 限流 | 缓存时效（daily / weekly / monthly） | 启用 |
|---|---|---|---|---|---|---|
| `chrome-csspopularity` | `chrome_status_csspopularity` | `GET https://chromestatus.com/data/csspopularity`，核对 `property_name == backdrop-filter` 且 `bucket_id == 508` | 公开、无认证、只读 GET、礼貌（每次运行最多 1 次、间隔 ≥1 s） | 1 次/60 s，`min_interval_seconds=1`，`max_retries=2`，默认退避 5 s | 43200 / 604800 / 2678400 秒 | `true` |
| `chrome-timeline-508` | `chrome_status_timeline` | `GET https://chromestatus.com/data/timeline/csspopularity?bucket_id=508`（约 375 KB） | 公开、无认证、只读 GET、礼貌（周/月节奏，每次最多 1 次） | 1 次/60 s，`min_interval_seconds=1`，`max_retries=2`，默认退避 5 s | 43200 / 604800 / 2678400 秒（daily 关闭：体积大，增量改由 csspopularity 承担） | `true` |
| `github-search` | `github_search` | `GET https://api.github.com/search/repositories?q=glassmorphism+in:name,description+fork:false+created:YYYY-07-01..YYYY-11-30&per_page=1` | 公开、无认证（未登录 Search 限额 10 次/分、60 次/时）、只读 GET、只留 `total_count` 与 `incomplete_results`，`items` 写盘前置空 | 10 次/60 s，`requests_per_hour=60`，`min_interval_seconds=7`，`max_retries=2`，默认退避 7 s | 43200 / 604800 / 2678400 秒 | `true` |

- **只读**：`load_registry` 拒绝任何 `query.method != GET` 的来源；代码只用 `history.urllib_fetcher`（一次 GET，无 POST、无认证头、无 cookie）。
- **预算**：每个源 `max_tokens=0`、`max_cost_usd=0.0`、`max_human_minutes=0`，`load_registry` 拒绝任何非零值；`max_requests_per_run`：Chrome 源 1、github 5（3 个历史年份 + 至多 2 次 429 重试；每次 HTTP 尝试都占预算并记一行账本）；`max_bytes_per_run`：csspopularity 131072、timeline 524288、github 65536。
- **禁用开关**：注册表 `enabled`（人工维护）与游标里的 `enabled`（403 自动置 `false`，人工 `reenable` 恢复）取与；任一为假即跳过该源，不删已有快照与旧值。
- **不绕过限制**：403/401 立即停用该源、不重试；429 只按响应头 `Retry-After`（缺失时用注册表默认退避）等待至多 `max_retries` 次，仍 429 则保留旧值标陈旧；同一源请求间强制 `min_interval_seconds`。

## 一次性入口与节奏（daily / weekly / monthly）

```sh
python3 -B experiments/taste/collector/collect.py run --registry experiments/taste/collector/sources.json --state-dir experiments/taste/collector/state --out experiments/taste/collector/state --cadence daily --now 2026-12-24T10:00:00Z
python3 -B experiments/taste/collector/collect.py run --registry experiments/taste/collector/sources.json --state-dir experiments/taste/collector/state --out experiments/taste/collector/state --cadence weekly --now 2026-12-24T10:00:00Z
python3 -B experiments/taste/collector/collect.py run --registry experiments/taste/collector/sources.json --state-dir experiments/taste/collector/state --out experiments/taste/collector/state --cadence monthly --now 2026-12-31T10:00:00Z --compare experiments/taste/snapshots/2026-12-23
python3 -B experiments/taste/collector/collect.py replay --registry experiments/taste/collector/sources.json --state-dir experiments/taste/collector/demo/state --cadence daily --now 2026-12-26T10:05:51Z
python3 -B experiments/taste/collector/collect.py reenable --state-dir experiments/taste/collector/state --source github-search
```

| 节奏 | 做什么 | 单元（key）示例 |
|---|---|---|
| `daily` | 检查增量：csspopularity 的按日窗口 + GitHub 当前年份（7/1 之后取当年，否则取上一年）的 `created` 窗口 | `chrome-csspopularity--day-2026-12-24`、`github-search--created-2026-julnov@day-2026-12-24` |
| `weekly` | 刷新技术指标：csspopularity + timeline（`week-YYYY-Www` 窗口）；github 的 weekly 在注册表中默认关闭 | `chrome-timeline-508--week-2026-W52` |
| `monthly` | 复核历史：重新抓取并核对 2024–2026 三个 GitHub `created` 窗口与 Chrome 技术指标，与锁定 T02 快照（`--compare experiments/taste/snapshots/2026-12-23`）比较并报告漂移（从不写回锁定快照）；所有单元 `reverify=true` | `github-search--created-2024-julnov@month-2026-12` |
| `manual` | 按触发时刻的 `manual-YYYY-MM-DD` 窗口执行所有启用源 | `chrome-csspopularity--manual-2026-12-24` |

- 其他选项：`--dry-run`（只报告 `would_fetch`/`would_skip_fresh`/`would_adopt_committed_snapshot`，0 请求、不写游标）、`--offline`（等价 `replay`，0 请求）、`--max-requests N` / `--max-bytes N`（全局每运行上限覆盖）、`--fetcher <module>`（或环境变量 `HARNESS_TASTE_COLLECTOR_FETCHER`，模块暴露 `fetcher(url) -> {status, headers, body, error}`，测试与离线回放用）、`--crash-after-snapshot`（故障注入，用于中断恢复演示）。
- 每次运行写出 `report.json`（`harness.taste.collector.report/v1`），含 `units`、`counts`、`budget`、`sources`、`backoffs`、`ledger`、`drift`、`limits`、`report_digest`。有单元落入 `403`/`429`/`empty_202`/`structure_drift`/`error`/`incomplete_results` 或预算耗尽时退出码为 1，全部正常或跳过后为 0。

## 幂等键、写序（先快照后游标）与崩溃恢复

- **幂等键**：`<source>--<window>`，如 `github-search--created-2026-julnov@day-2026-12-24`；窗口含节奏与时间（`day-YYYY-MM-DD`、`week-YYYY-Www`、`month-YYYY-MM`、`manual-YYYY-MM-DD`），GitHub 还含 `created` 年份。同一键在 `units.json` 中只有一行（`requests` 累计该键的所有 HTTP 尝试，成功值只有一个 `snapshot`）。
- **新鲜跳过**：已提交快照且距 `fetched_at` 小于 `cache_freshness.by_cadence[cadence]`（缺省 `max_age_seconds`）→ 不发请求，结果 `skipped_fresh`，账本不新增行，不重复计数；不新鲜则重取并覆盖同名键的快照（月份复核会在新 `month` 键下重取历史年份）。
- **写序**（成功路径）：
  1. 原始响应写入同目录临时文件，`fsync` 后回读，校验 `sha256` 与字节数，`os.replace` 原子改名为 `snapshots/<source>/<key>.json.txt`（GitHub 先脱敏 `items: []`）；
  2. 写清单 `snapshots/<source>/<key>.meta.json`（`harness.taste.collector.snapshot/v1`：URL、查询、http_status、fetched_at、sha256、bytes、version 头、抽取后的 `value`）；
  3. 更新 `units.json` 中该键的一行；
  4. 最后推进 `cursor.json`（`harness.taste.collector.cursor/v1`：每源 `last_success_at`、`last_key`、`last_digest`、`last_window`、`last_attempt_at`、`enabled`、`disabled_reason`、`consecutive_failures`、`stale`、`stale_reason`、`last_failure_at`、`last_failure_reason`、`committed{key: digest}`、`series{...}`）。
- **崩溃恢复**：若在第 1–2 步之后、第 4 步之前中断（`--crash-after-snapshot` 或 `after_snapshot_hook` 注入），快照与清单已在盘上、游标落后；下次运行发现该键的已提交快照但游标 `committed` 中没有对应摘要 → **领养**：不重取、不新增账本行，把 `units.json` 该键标 `recovered: true`、推进游标，结果 `recovered_adopted`。快照缺失或 sha256/字节数不符的残留文件不视为已提交，会重新抓取。

## 失败矩阵（保留旧值、标陈旧、绝不填零）

| 情况 | outcome | 值 | 状态 | 行为 |
|---|---|---|---|---|
| HTTP 403 / 401 | `403` | 旧值；无旧值则 `{"unknown": "forbidden_403: ..."}` | 游标 `enabled=false`、`disabled_reason="403"`、`stale=true`；单元 `stale=true` | 不重试、不绕过、不覆盖旧快照；报告 `sources.<id>.disabled_reason="403"`；后续运行 `skipped_disabled`（0 请求），其余源继续；人工 `reenable` 后恢复 |
| HTTP 429 | `429` | 旧值；无旧值则 `{"unknown": "rate_limited_429..."}` | 若重试耗尽仍 429：`stale=true`、`consecutive_failures+1` | 每行账本记 `outcome=429`、`retry_after_s`、`backoff_sleep_s`；按 `Retry-After`（秒，缺失用默认退避）调用休眠至多 `max_retries` 次；源保持 `enabled` |
| HTTP 202 或空响应体（200/202 空 body） | `empty_202` | 旧值；无旧值则 `{"unknown": "empty_202: ..."}` | `stale=true` | 不视为成功、不提交快照、不重试、不填零；时间线空数组同样 `empty_202: empty_timeline` |
| 结构漂移（缺 `day_percentage` / 属性改名 `property_name_mismatch: 核对属性名` / `bucket_id` 不符 / 缺整数 `total_count` 或缺布尔 `incomplete_results` / 非 JSON / 非数组） | `structure_drift` | 旧值 | `stale=true` | 拒绝使用新载荷、不覆盖已提交快照、不填零；原因写入 `reason` 与游标 `last_failure_reason` |
| `incomplete_results: true` | `incomplete_results` | 旧完整值（不采用部分计数） | `stale=true` | 原始载荷仍记入账本，但单元不提交为新值 |
| 其他 HTTP 非 200 / 网络异常 / 超时 | `error` | 旧值 | `stale=true` | 原因如 `http_503`、`fetch_failed: URLError: timed out` |
| 预算耗尽（请求数或字节数达上限） | `budget_exhausted` | 旧值；无旧值则 `{"unknown": "max_requests_per_run=N"}` | `stale=true` | 不再发起请求；`report.budget.budget_exhausted=true`；其余单元继续被标 `budget_exhausted` |

失败时 `units.json` 该键的一行保留旧 `value` 与旧 `snapshot` 引用，并记 `old_value_from`；`cursor.json` 的源级与 `series` 级 `stale`/`consecutive_failures`/`last_failure_at` 同步更新（`stale_after_failures` 默认 1，即首次失败即标陈旧）。所有 `{"unknown": ...}` 都是显式未知，报告中永不出现用 0 代替缺失。

## 预算与记账

- `state/ledger.jsonl`：**每次 HTTP 尝试一行**，字段 `schema`、`at`、`run_id`、`cadence`、`source`、`key`、`url`、`attempt`、`http_status`、`bytes`（响应原始字节数，脱敏前）、`latency_ms`（注入 clock 可测）、`tokens: 0`、`cost_usd: 0.0`、`human_minutes: 0`、`outcome`（`ok|429|403|empty_202|structure_drift|incomplete_results|error`）、`retry_after_s`、`backoff_sleep_s`、`error`。
- 每运行上限：`rate_limit.max_requests_per_run`（每源）与 `--max-requests`（全局）、`budget.max_bytes_per_run`（每源）与 `--max-bytes`（全局）；每次发起请求前检查（重试也计一次），耗尽后剩余单元 `budget_exhausted`，已得数据保留。
- 费用、Token、人工：基础采集全部为 0（`report.budget.tokens=0`、`cost_usd=0.0`、`human_minutes=0`、`model_calls=0`）；账本与单元行里逐条为 0。
- **零模型调用**：`collect.py` 不导入任何模型 SDK（测试断言源码与 `sys.modules` 都不含模型客户端模块名；若运行前 `sys.modules` 已有则报 `model_client_loaded` 拒绝运行）；不做任何基于模型的增强。

## 不安装后台任务

`collect.py` 是纯一次性命令：不写 cron、launchd plist、systemd unit 或任何后台文件（测试 `test_run_writes_no_background_task_files` 扫描全部写出文件，`test_collector_has_no_scheduler_installation_code` 断言源码不含 `crontab`/`launchctl`/`LaunchAgents`/`LaunchDaemons`/`systemctl`/`schtasks`/`atexit`）。调度器（用户自己的 cron/CI/编排）按节奏调用 `collect.py run --cadence daily|weekly|monthly` 即可；本仓库不安装任何调度。

## 联网与离线分开

- **在线入口**：`collect.py run ...`（或 `demo_live.sh`）。只有这一条路径会调用 `history.urllib_fetcher`。
- **离线入口**：`collect.py replay ...`、`collect.py run --offline ...`、`demo_live.py --offline`、`replay.sh`、37 个测试。`replay_state` 只读注册表、`state/cursor.json`、`state/units.json`、`state/ledger.jsonl` 与 `snapshots/`，逐键校验快照 sha256/字节数与 `units.json` 引用一致（不一致记入 `integrity`、`invariants.snapshots_verified=false`），重算 `report.json` 并给出 `invariants`（零模型调用、零 token、零费用、零人工、无重复 ok 键、快照全部校验通过；`network_calls=0`）。测试里把 `history.urllib_fetcher` 替换为直接抛错的函数，证明离线路径不触网。

## 演示：命令与真实增量结果

**离线（回归用，零网络）**：

```sh
python3 -B experiments/taste/collector/tests/test_collector.py
sh experiments/taste/collector/replay.sh
python3 -B experiments/taste/collector/demo_live.py --demo-dir experiments/taste/collector/demo --offline
cargo test --test taste
```

`sh experiments/taste/collector/replay.sh` 末行可断言：

```text
taste-collector-ok tests=37/37 requests=3 digest=bc668740af75
```

**在线（单源 `github-search`，3 次真实请求，间隔 1.2 s，未认证限额 10 次/分、60 次/时）**：

```sh
sh experiments/taste/collector/demo_live.sh
```

2026-12-24T10:05:51Z 起的真实运行结果（`demo/summary.json`、`demo/ledger.jsonl`、`demo/report.json`）：

| 步骤 | 节奏与 `--now` | outcome | 请求 | 字节 | 值（`total_count`） |
|---|---|---|---|---|---|
| 1 首次拉取 | daily `2026-12-24T10:05:51Z` | `ok` | 1 | 5402（脱敏后落盘 58） | 4708 |
| 2 同窗再跑 +1h02m | daily `2026-12-24T11:07:51Z` | `skipped_fresh` | 0 | 0 | 沿用 4708 |
| 3 次日新窗口（真实增量） | daily `2026-12-25T10:05:51Z` | `ok` | 1 | 5402 | 4708 |
| 4 新窗口快照后崩溃（`--crash-after-snapshot`） | daily `2026-12-26T10:05:51Z` | `simulated_crash`：快照已提交、游标落后 | 1 | 5402 | 快照 4708 |
| 5 重启恢复 | daily `2026-12-26T10:10:51Z` | `recovered_adopted` | 0 | 0 | 沿用 4708 |
| 6 离线重放 | `replay`（0 网络） | `ok` ×3 | 0 | 0 | 三个键各一行，`recovered=true` |

账本汇总：请求 3、字节 16206（原始响应；落盘快照各 58 字节）、tokens 0、cost_usd 0.0、human_minutes 0；`invariants` 全真，
`report_digest=bc668740af75...`。说明：步骤 3、4 通过把 `--now` 前进 +1、+2 天来指向新的每日窗口（窗口由 `--now` 决定），
计数是执行时刻的真实响应；2026-07-01..2026-11-30 窗口当天为 4708（T02 在 2026-12-23 锁定为 4709，差 1 是不同时刻的真实波动，
不属于本演示的漂移比较；月度 `--compare` 会如实报告差异）。步骤 4 通过 CLI 退出码 3 与 `{"simulated_crash": true, "snapshot_committed": true, "cursor_advanced": false}` 报告中断。

## 输入版本

| 项 | 版本 / 值 |
|---|---|
| 注册表 | `sources.json`，`harness.taste.collector.sources/v1`；`report.registry_sha256` 为规范 JSON 的 sha256 |
| T01 协议 | `protocol_sha256 = 57343a1d2343b70da94f2c8dccca1f6c1b45b54d9f3a970cf9b3c6af4d1be795`（`report.protocol_sha256`） |
| Chrome csspopularity | 每次成功快照的 `sha256`、`bytes`、响应头 `date`/`cache-control`/`expires` 记在 `*.meta.json` 的 `version` 与 `sha256` |
| Chrome timeline | 同上；抽取 `rows`、最新日期/值与 2024–2026 年 11 月中位数（`november_median_percent`、`november_unknown`） |
| GitHub Search | 未认证 GET；快照为脱敏后 `{"incomplete_results":..., "items":[], "total_count":...}` 的 sha256；`version` 记 `date`、`cache-control` 与 `x-ratelimit-*` |
| 锁定 T02 快照 | `experiments/taste/snapshots/2026-12-23/`（`manifest.json`、`expected.json`），只读用于 `--compare` |

## 限制

- **GitHub 未认证限额**：Search 10 次/分钟、60 次/小时；`min_interval_seconds=7` 且每运行最多 5 次尝试，单调度器串行调用远低于限额；并发多个调度器同时跑不在保护范围内（可加 `--max-requests` 进一步压低）。
- **Chrome 端点无版本号**：`/data/csspopularity` 与 `/data/timeline/csspopularity` 不提供 etag/last-modified，版本只能以 `date` 头 + 内容 sha256 记录；接口只发布 `day_percentage`（页面加载占比），不发布分母、网站占比、用户偏好或渲染效果证明。
- **不安装调度器**：只提供一次性入口，每日/每周/每月的触发由外部调度器负责；本仓库不写 cron/launchd。
- **不做基于模型的增强**：基础采集零模型调用；任何付费或模型调用都不在本任务范围内。
- **月度漂移比较仅覆盖 6 个基线数值**（Chrome 3 年 11 月中位数、GitHub 3 年计数）；`--compare` 之外的指标不比较；未复核的年份显式记 `{"unknown": "not_reverified_this_run"}`。
- **窗口由 `--now` 决定**：同一自然日内重复调用同节奏同窗口是幂等的；跨越 `max_age_seconds` 后同一窗口会重取覆盖（仅当显式重复触发同一窗口时）。
- **演示时机**：真实增量演示的 3 次请求发生在 2026-12-24T10:05Z 左右；后续复跑 `demo_live.sh` 会以新的 `--now` 重写 `demo/` 并得到当时真实的值。

## 对应 issue #143 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 一次性采集入口供调度器调用 | `collect.py run/replay/reenable`、`sources.json` | `test_registry_lists_three_sources_with_terms_limits_and_switches`、`test_dry_run_makes_zero_requests_and_writes_no_cursor` |
| 按来源、查询、时间窗幂等落盘，不重复计数 | 幂等键 `<source>--<window>`、`units.json` 每键一行、`skipped_fresh` | `test_two_runs_in_the_same_window_second_does_zero_requests`、`test_new_day_fetches_only_the_new_window_unit` |
| 先写快照再推进游标；中断恢复 | 临时文件→校验→原子改名→清单→`units.json`→`cursor.json`；`recovered_adopted` | `test_crash_after_snapshot_before_cursor_adopts_without_refetch`、`test_after_snapshot_hook_can_interrupt_on_second_unit` |
| 每日增量、每周技术指标、每月历史复核与漂移 | `plan_units`、`cadences`、`_drift_report` | `test_daily_skips_fresh_weekly_refreshes_metrics_monthly_rechecks_history`、`test_monthly_reverify_against_locked_snapshot_reports_no_drift_and_is_deterministic`、`test_monthly_reverify_reports_changed_live_value_as_drift`、`test_monthly_drift_unknown_when_a_year_failed` |
| 403 停用并报告，其余源继续；`reenable` | `403` 分支、`reenable` 子命令 | `test_403_disables_source_reports_it_and_other_sources_continue`、`test_403_after_good_snapshot_keeps_old_value_and_marks_stale` |
| 429 按响应退避；持续 429 保留旧值标陈旧 | `_retry_after_seconds`、`backoffs`、账本 `retry_after_s`/`backoff_sleep_s` | `test_429_retry_after_sleeps_given_seconds_and_retry_succeeds`、`test_429_then_success_on_attempt_two`、`test_persistent_429_after_good_snapshot_keeps_old_value_and_marks_stale`、`test_429_without_retry_after_uses_default_backoff` |
| 空 202/空响应、结构漂移、失败保留旧值并标陈旧，绝不填零 | `classify_response`、`extract_value`、`units.json` 旧值引用 | `test_empty_202_is_stale_with_reason_never_zero`、`test_empty_body_on_200_is_empty_202_and_never_zero`、`test_empty_202_on_first_ever_fetch_is_unknown_not_zero`、`test_structure_drift_missing_day_percentage_is_refused_old_value_kept`、`test_structure_drift_renamed_property_is_refused`、`test_structure_drift_on_github_missing_total_count_is_refused`、`test_incomplete_results_keeps_old_value_marks_stale_never_counts_partial`、`test_failed_fetch_keeps_old_value_and_marks_stale`、`test_network_exception_is_error_and_keeps_old_value` |
| 记录请求、字节、费用、Token、人工 | `ledger.jsonl` 每请求一行、`report.budget`/`report.ledger` | `test_zero_model_calls_zero_tokens_zero_cost_zero_human_minutes` |
| 预算耗尽停止；零模型调用 | `budget_exhausted`、`NO_MODEL_CLIENT_MODULES` 守卫 | `test_max_requests_one_stops_after_first_and_reports_budget_exhausted`、`test_max_requests_one_with_prior_value_keeps_old_value_stale`、`test_budget_exhausted_keeps_old_values_not_zero`、`test_source_level_budget_and_byte_cap_recorded`、`test_monthly_source_request_cap_allows_three_github_years`、`test_zero_model_calls_zero_tokens_zero_cost_zero_human_minutes` |
| 默认不安装后台任务 | 无调度代码、只写 `state/` | `test_run_writes_no_background_task_files`、`test_collector_has_no_scheduler_installation_code` |
| 重放 403、429、空 202、结构漂移不绕过限制 | 假 fetcher/假 sleep/假 clock 注入；`backoffs` 记录休眠秒数不真实等待 | 上述 403/429/empty_202/structure_drift 测试与 `test_source_skips_when_registry_disabled` |
| 联网与离线分开 | `run` vs `replay`/`--offline`；`replay_state` 只读状态 | `test_replay_reads_only_state_and_snapshots_with_zero_fetcher_calls`、`test_replay_flags_tampered_snapshot`、`sh experiments/taste/collector/replay.sh` |
| 两次真实增量与一次中断恢复 | `demo_live.sh`、`demo/` | `demo/summary.json` 的 `checks` 全真；`replay.sh` 断言 3 条账本与 `recovered=1` |
| 附可复跑命令、输入版本、结果与限制；仓库改动通过 make verify | 本 README、`replay.sh`、`rust/tests/taste.rs` | `cargo test --test taste --test docs`、CI 的 `make verify` |
