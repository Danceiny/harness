# Taste RSI T04 · 分开跟踪模板供给、下载和新产品样本（issue #144）

**结论：** 在 `experiments/taste/supply/` 下落地了三条**分开统计、绝不相加**的轨道——**供给**
（npm Registry 搜索已核验样本 + WordPress.org 主题搜索已核验样本）、**下载**（npm 每个包的明确窗口下载量）、
**新产品样本**（Product Hunt Atom feed 滚动窗口）——以及来源清单 `sources.json`、一次性 CLI `supply.py`
（`fetch` 在线 / `replay` `diff` `table` 离线零网络）、两期真实锁定快照
[`snapshots/2026-12-24/`](snapshots/2026-12-24/) 与 [`snapshots/2026-12-24T2/`](snapshots/2026-12-24T2/)、
离线测试 [`tests/test_supply.py`](tests/test_supply.py)（30 个）、离线重放 [`replay.sh`](replay.sh)。2026-12-24
两次真实、礼貌（间隔 ≥1.1 s，每次 26 请求、0 重试、0 失败）的抓取得到：npm `glassmorphism` 搜索
`search_total=1444`、已核验样本 25（`coverage=0.017313`，即只看第 1 页/共 58 页）；WordPress 主题
`glassmorphism` 6 / `glass` 43，已核验样本 43（两项各 1 页、页内全覆盖，关键词搜索含眼镜/玻璃等无关命中）；
npm 前 20 个包 `last-week` 窗口 2026-12-17..2026-12-23 各有明确值（20 行，5 个包因上限 20 未请求）；Product Hunt
feed 50 条、关键词候选 0 条（窗口内没有标题/正文命中 glassmorphism 的产品）；两期变化：npm 0 新/0 更新/25 不变/0
退出，WordPress 0/0/43/0，Product Hunt 1 新（Abralo）/0 内容更新/49 不变/1 滚出（Flytrap，`exited_from_feed`，
不是删除）/2 条仅 `updated` 时间戳变化（`metadata_touched`）。**Awwwards 登记为 `not_allowed`、
`enabled=false`，不抓取**；未改 Rust 产品代码与 `rust/command-line.txt`，未触碰 T01/T02/T03/T05/T07/T08/T09/T10
文件，未调用模型、未花钱、未安装任何后台任务。

## 交付物

| 文件 | 内容 |
|---|---|
| [`sources.json`](sources.json) | 来源清单 `harness.taste.supply.sources/v1`：`tracks` 三轨定义 + 5 个源（`npm-search`、`npm-downloads`、`wordpress-themes`、`producthunt-feed`、`awwwards`），每个含 `kind`、`track`、`url`/`query` 模板、`terms`、`authorization_scope`、`automated_fetch`、`cache_freshness`、`rate_limit`、`enabled`、`budget`、`can_establish`、`cannot_establish` |
| [`supply.py`](supply.py) | CLI（纯标准库、Python 3.9 兼容）：`fetch`（**在线**）、`replay` / `diff` / `table`（**离线零网络**）、`reenable`（人工恢复被 403 停用的源）；`fetch` 额外支持 `--previous`（写 `changes.json`/`changes.md`）、`--state-dir`（403 停用跨运行持久化）、`--disable <source>=true`（单次降级运行）、`--max-requests` |
| [`supply_lib/`](supply_lib/) | 包实现：`common.py`（命名拒绝、规范摘要、原子写、脱敏摘要）、`registry.py`（校验与授权边界、请求计划）、`providers.py`（npm/WordPress/Product Hunt/npm 下载响应解析与脱敏）、`analysis.py`（相关性抽查、模板复制检测）、`tables.py`（`harness.taste.supply.table/v1` 输出表、`sum_downloads` 窗口规则、两期变化表）、`fetch.py`（在线抓取、429 退避/403 停用/空/漂移降级、账本）、`replay.py`（离线校验与重算） |
| [`snapshots/2026-12-24/`](snapshots/2026-12-24/) | 第 1 期真实锁定快照：`manifest.json`（`harness.taste.supply.snapshot/v1`，含 `snapshot_digest`、`table_digest`、每个原始响应的 sha256/字节/URL/抓取时刻）、`raw/`（26 个脱敏原始响应）、`sources/`（4 个源分节 + `awwwards.json` 仅登记未抓取）、`table.json`、`ledger.jsonl`（26 行）、`report.json` |
| [`snapshots/2026-12-24T2/`](snapshots/2026-12-24T2/) | 第 2 期真实快照（约 36 秒后的第二次真实抓取，同一来源同一请求）：同上 + `changes.json`（`harness.taste.supply.changes/v1`）与 `changes.md`（两期变化表 + 覆盖率 + feed 窗口说明） |
| [`tests/test_supply.py`](tests/test_supply.py) | 30 个离线测试（unittest，纯标准库，注入假 fetcher / 假 sleep / 假 clock，零真实等待、零网络）：打印 `ok - <name>` 与末行 `taste supply tests: 30/30 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试并离线校验两期快照两次（同摘要、0 网络、0 完整性问题、离线重算 `changes_digest` 与提交的 `changes.json` 一致）；末行 `taste-supply-ok tests=30/30 sources=4 verified=25 coverage=0.017313 period2_new=0/0/1 digest=<短 sha>` |
| `rust/tests/taste.rs` | 追加 `the_taste_supply_tests_hold` 与 `the_taste_supply_replay_runs_end_to_end`：以 `PYTHONDONTWRITEBYTECODE=1` 运行测试与 `replay.sh`，断言摘要行、末行与必需测试名 |

## 三条轨道：分开跟踪，绝不相加

输出表 `table.json`（`harness.taste.supply.table/v1`）有三个**并列、互不合并**的轨道块，各有自己的列与单位，
文档里没有任何跨轨求和字段：

| 轨 | 单位 | 列 | 数据源 | 能说明 | 不能说明 |
|---|---|---|---|---|---|
| `supply` 供给 | `verified_sample_rows` | `term`、`search_total`、`verified_sample`、`pages_fetched`、`pages_available`、`coverage`、`relevance_summary`、`template_copies` | `npm-search`、`wordpress-themes` | 模板/包/主题的供给信号与两期增减 | 采用、需求、用户喜爱、设计质量 |
| `downloads` 下载 | `npm_window_downloads` | `package`、`downloads`、`start`、`end`、`window` | `npm-downloads`（窗口值）；`wordpress-themes` 的 `downloaded`/`active_installs` 单列为 `wordpress_reported`（累计/当前值，**不并入**） | 某包在明确窗口内的获取次数 | 使用、风格采用、需求（下载是获取行为）；重叠窗口相加 |
| `new_products` 新产品样本 | `feed_entries` | `feed_id`、`title`、`slug`、`published`、`updated`、`candidate_style_sample`、`confirmed_adoption`、`content_digest` | `producthunt-feed`（滚动窗口） | 窗口内新产品条目与关键词候选 | 全量普查（feed 漏采）；产品采用某风格（`confirmed_adoption` 恒为 unknown） |

- 供给轨里 npm 与 WordPress 各自报告 `search_total` 与 `verified_sample`，**不把两者相加**成一个"模板总数"；
- 下载轨里 20 个 npm 包各自有值，**不输出跨包合计**（`table.json` 没有 `total_downloads`；`sum_downloads` 按单包工作）；
- 新产品样本轨的 50 条条目只是 feed 窗口，不与供给数、下载数相加；
- 每份源分节和表里都带 `separation_rule` / `meaning_note` 文本，测试断言表里不存在跨轨合计字段。

## 来源清单、授权边界与限流

| 来源 id | kind | 轨 | URL / 查询 | 授权 | 限流与预算 | 启用 |
|---|---|---|---|---|---|---|
| `npm-search` | `npm_search` | supply | `GET https://registry.npmjs.org/-/v1/search?text=glassmorphism&size=25`；别名探针 `text=glass-ui&size=1`、`text=liquid-glass&size=1` | `public_no_auth` / `allowed` | 间隔 ≥1.1 s，`max_requests_per_run=9`（3 个请求 + 每个至多 2 次重试），`max_retries=2`，退避 3 s | `true` |
| `npm-downloads` | `npm_downloads_point` | downloads | `GET https://api.npmjs.org/downloads/point/last-week/<pkg>`，逐包（批量端点不支持 scoped 包：实测 400 `scoped packages are not currently supported in bulk lookups`） | `public_no_auth` / `allowed` | 间隔 ≥1.1 s，`cap_packages=20`，`max_requests_per_run=60`（20 + 2 次重试），`max_retries=2` | `true` |
| `wordpress-themes` | `wordpress_themes` | supply | `GET https://api.wordpress.org/themes/info/1.2/?action=query_themes&request[search]=<term>&request[per_page]=100&request[page]=1&request[fields][...]=1`（`terms=[glassmorphism, glass]`，字段 last_updated/last_updated_time/downloaded/active_installs/description/preview_url/homepage/author） | `public_no_auth` / `allowed` | 间隔 ≥1.1 s，`max_requests_per_run=6`（2 个词 + 重试），`max_retries=2` | `true` |
| `producthunt-feed` | `product_hunt_atom` | new_products | `GET https://www.producthunt.com/feed`（Atom，约 50 条，best 类目） | `public_no_auth` / `allowed` | 间隔 ≥1.1 s，`max_requests_per_run=3`（1 + 2 次重试），`max_retries=2` | `true` |
| `awwwards` | `other` | supply | 仅登记，**不抓取** | `not_allowed` / `not_allowed` | `max_requests=0`，`max_requests_per_run=0` | `false` |

- **授权边界**：只有 `authorization_scope=public_no_auth` 且 `automated_fetch=allowed` 的源可被抓取/启用。
  `validate_registry` 对把 `not_allowed`（或非 `public_no_auth`）源设为 `enabled=true` 的清单直接拒绝
  （`not_allowed_enabled`）；`GuardedFetcher` 在调用时只放行请求计划内的 URL（不在计划内即 `source_not_allowed`），
  所以 Awwwards 在任何路径下都不会被请求（测试 `test_awwwards_is_never_requested_and_guarded_fetcher_refuses_its_url`、
  `test_registry_refuses_a_not_allowed_source_that_is_enabled`）。Awwwards 只有在其条款允许（`licensed`）或人工策展
  （`curated_only`）时才可另立条目作补充样本；当前不抓取、不调用。
- **只读**：校验器拒绝非 GET 来源；在线路径只用一次 GET（`urllib_fetcher`），无 POST、无认证头、无 cookie。
- **零模型调用、零费用、零人工**：每个源 `budget.max_tokens=0`、`max_cost_usd=0.0`、`max_human_minutes=0`，
  校验器拒绝非零值；账本 `ledger.jsonl` 每次 HTTP 尝试一行（`tokens=0`、`cost_usd=0.0`、`human_minutes=0`）。
- **不安装后台任务**：`supply.py` 是一次性命令，不写 cron/launchd/systemd。

## 搜索总数 vs 已核验样本 vs 覆盖率；分页与 feed 漏采

- **`search_total`**：API 自报的匹配总数。npm 是模糊匹配（`glassmorphism` → 1444；别名探针 `glass-ui` → 233835、
  `liquid-glass` → 6131，只单列、绝不并入主词）；WordPress `request[search]` 是关键词搜索，`glassmorphism` → 6、
  `glass` → 43，含眼镜/玻璃/室内装修等无关命中。
- **`verified_sample`**：**只**包含实际抓取并逐行核验的行——npm 取 API 顺序前 25 条（按包名去重）、WordPress 取
  两个词第 1 页并集（按 slug 去重，43 条）。`pages_fetched` 与 `pages_available`（npm 为 `ceil(total/size)=58`，
  WordPress 为 `info.pages`）与 `coverage = verified_sample / search_total` 一起报告：npm `25/1444 = 0.017313`，
  WordPress `glassmorphism` `6/6 = 1.0`（该词页内全覆盖）、`glass` `43/43 = 1.0`。**绝不把已核验样本当作总体**；
  搜索排序偏差（npm 按相关度/流行度排序，只取第 1 页）在限制里声明。
- **WordPress 参数陷阱**：实测不带 `request[search]` 的 `search=glass` 会被 API 忽略并返回全量主题
  （`info.results=9082`）；注册表必须用 `request[search]` 形式，解析器校验 `info.results`/`info.pages`/`themes`
  并在 `results>0` 而 `themes` 为空时报 `structure_drift`。
- **feed 漏采**：Product Hunt Atom feed 是滚动窗口（best 类目最近约 50 条），不是全量新产品普查。两期之间
  上一期在 feed 内、本期不在的条目标 `exited_from_feed`（滚出窗口、不是删除），`feed_window_note` 写明
  "rolling window … not a complete census … feed miss"。窗口外的产品无法从本 feed 看到。

## 两期变化表（真实数字）

两次真实抓取：`2026-12-24T12:33:20Z`（A，`2026-12-24`）与 `2026-12-24T12:33:56Z`（B，`2026-12-24T2`），
每次 26 个请求、159730 / 159782 字节、0 重试、0 失败、0 降级。完整表见
[`snapshots/2026-12-24T2/changes.md`](snapshots/2026-12-24T2/changes.md)；`changes.json` 的 `summary`：

| 来源（轨） | A 期 total / sample / coverage | B 期 total / sample / coverage | new | updated | unchanged | exited |
|---|---|---|---|---|---|---|
| npm-search（supply） | 1444 / 25 / 0.017313 | 1444 / 25 / 0.017313（第 1 页 / 共 58 页） | 0 | 0 | 25 | 0 |
| wordpress-themes（supply） | glassmorphism 6、glass 43 / 43 / 1.0（主词）/ 1.0（glass） | 6、43 / 43 / 1.0 / 1.0 | 0 | 0 | 43 | 0 |
| producthunt-feed（new_products） | 窗口 50 条，候选 0 | 窗口 50 条，候选 0 | **1**（Abralo） | **0**（`metadata_touched` **2**） | 49 | **1**（Flytrap，`exited_from_feed`，不是删除） |
| npm-downloads（downloads） | 20 行，窗口 2026-12-17..2026-12-23 | 20 行，窗口 2026-12-17..2026-12-23 | —（窗口重叠，只逐期报告，绝不相加） | — | — | — |

- 两期间隔约 36 秒，npm 与 WordPress 完全无变化（0 新/0 更新/0 退出）——这是有效结果，如实报告，不制造变化。
- Product Hunt 滚动窗口在 36 秒内真实发生了 1 条滚出（`Post/1374553` Flytrap → `exited_from_feed`）与 1 条新入
  （`Post/1363459` Abralo），另有 2 条 Atom `updated` 时间戳变化但标题与正文摘要未变，记为 `metadata_touched`
  （不按内容更新计）；`updated` 只按实质内容（标题或 `content_digest`）变化计。
- 分类规则：`new` = 上一期已核验样本没有、本期有（可能早已存在，只是本期才进入样本/页窗口）；`updated` = 两期
  都在且指纹变化（npm：`version`+`date`；WordPress：`version`+`last_updated`；Product Hunt：`title`+`content_digest`）；
  `unchanged` = 指纹相同；`exited` = 上一期样本有、本期样本无（下架/改名或超出页限），原因
  `absent_or_beyond_page_limit`，**不是删除**。确定性合成两期样例（new/updated/unchanged/exited 各至少 1）由测试
  `test_two_period_changes_new_updated_unchanged_exited` 覆盖。

## 下载窗口规则（重叠周不得累加）与下载的含义

- 每个 npm 包一行：`{package, downloads, start, end, window}`（API 回报的窗口，不自行推算）；每次只取前
  `cap_packages=20` 个已核验包，未请求的包数记 `skipped_due_to_cap`（本期 5 个）。
- **`sum_downloads(rows)`**（`supply_lib/tables.py`）：只对**同一个包**的窗口求和；空样本 `empty_sample`；
  跨包 `mixed_packages`；任意两窗口**有重叠（含只共享端点日）**即拒绝 `overlapping_window`，默认绝不把重叠周相加；
  只有完全不重叠的窗口才相加（测试 `test_sum_downloads_refuses_overlapping_windows_and_never_adds_them` 覆盖
  重叠、端点重叠、相同窗口、跨包、空样本、负数）。两期下载轨同时存在时只逐期报告（`old_per_package`/`new_per_package`），
  不跨期相加。
- **WordPress `downloaded` / `active_installs`** 是 WordPress.org 报告的累计/当前值，**不是窗口下载量**；
  在表里单列为 `wordpress_reported`（`not_added_to_npm_window_downloads: true`），`wordpress_cumulative_separate`
  对带窗口字段的行报 `mixed_windows`，任何路径都不会把它们与 npm 窗口下载相加。
- **下载 ≠ 采用 ≠ 需求**：下载是一次获取（fetch/install 请求），可能来自 CI、镜像、自动依赖或一次性试用；
  它不说明有人使用，更不说明采用了某种风格。本期 20 行里最大的是 `react-native-liquid-glassmorphism` 4481
  （注意它属于 T01 单列的 `liquid-glass`，不属于 `glassmorphism`），其次 `@jungherz-de/glasskit` 1744、
  `@jungherz-de/glasskit-elements` 1710、`tailwind-glassmorphism` 786；这些是窗口值，不构成风格采用证据。

## 新产品样本与"产品出现不代表采用某风格"

- 每个 feed 条目按 feed id 去重，记 `published`/`updated`、链接 slug、`content_digest`（正文摘要，不落盘正文）、
  `candidate_style_sample` 与 `confirmed_adoption`。
- 相关性规则（`supply_lib/analysis.py`）：标题+正文命中 T01 glassmorphism 别名（`glassmorphism`、`glass-ui`、
  `frosted glass effect` 等，排除 `liquid glass` 等排除项）→ `candidate_style_sample: true`；只出现裸词
  `glass`/`glasses`/`glassy` 而无别名 → `needs_review`（玻璃杯、眼镜、玻璃幕墙等歧义）；命中其他风格
  （如 `liquid-glass`）→ `other_style_candidate`，绝不并入 glassmorphism；否则 `none`。实测 feed 50 条全部
  `none`（候选 0）；合成测试里关键词命中的条目为候选、裸 `glass` 为 `needs_review`。
- **产品出现不代表采用某风格**：出现在 feed 里不等于采用任何风格；关键词命中只把它标成**候选样本**，
  每条目的 `confirmed_adoption` 恒为 `{"unknown": "appearance_in_feed_does_not_mean_adoption; human_or_render_check_required"}`，
  只有人工核对或渲染探针（T06）确认后才有资格谈采用。测试
  `test_feed_candidates_appearance_is_not_adoption_and_feed_window_note` 断言候选条目的 `confirmed_adoption`
  也是 unknown。

## 抽查命中相关性；独立作品 vs 模板复制

- 实测相关性抽查：npm 25 条里 22 条 `candidate_style_sample`、3 条 `needs_review`（`react-native-liquid-glassmorphism`、
  `@jungherz-de/glasskit`、`@tinymomentum/liquid-glass-react`，正文只出现 liquid glass/玻璃样表述）；WordPress 43 条里
  6 条 `candidate_style_sample`、31 条 `needs_review`（裸 `glass`/`glasses`，如 optical-glasses、skt-glass、
  shopient/storely 等电商主题描述里的 glasses）、6 条 `none`。
- 模板复制检测（`detect_copies`）：同一规范化描述（把自身名称替换为 `<name>`，≥24 字符）、或 npm 同一 repository URL、
  或 WordPress 同一作者 + 描述骨架 → 归为一个模板族。统计 `independent_works` 与 `template_copies`（两者之和等于样本数）：
  npm 25 条 → 25 独立 / 0 复制；WordPress 43 条 → 33 独立 / 10 复制，3 个族：
  `shopient/shopiva/shoply/storely/storess/storezia`（同作者 sellerthemes、同一段模板文案换名）、
  `blog-articles/translucent-blog`、`shopcozi/shoppy`。合成重复数据测试
  `test_template_copy_detection_counts_independent_works_vs_copies` 覆盖同仓库 URL、同描述、同作者骨架。

## 降级与失败处理（沿用 T03 规则）

- **禁用/停用**：注册表 `enabled=false` 或 `--disable <source>=true` 或游标里 `enabled=false`（403 后）→ 跳过该源、
  不发请求，其他源继续，`degraded` 列表记录该源与原因（`registry_disabled` / `disabled_by_flag` / `disabled_403`），
  有上一期快照时沿用其行并标 `stale`/`carried_from_previous`，不填零。
- **403/401**：不重试、不绕过，立即停用该源（本轮后续请求也不再发，`skipped_disabled`），写游标
  `enabled=false, disabled_reason=403`（需人工 `supply.py reenable`），报告 `disabled_403` 与 `degraded`，其余源继续。
- **429**：按 `Retry-After`（缺失用 `backoff_seconds=3`）休眠并重试至多 `max_retries=2` 次，每次尝试记一行账本
  （`retry_after_s`、`backoff_sleep_s`）；仍 429 则保留上一期行、标 `stale`。
- **空响应 / 202 / 结构漂移 / 其他 HTTP 错误**：保留上一期行并标 `stale`（`carried_from_previous`），不提交坏数据、
  不填零；首次抓取即失败时对应数值是显式 `{"unknown": "原因"}`，计数为 0 只出现在"未请求"的 `requested` 上。
- **部分失败（WordPress 两个词之一失败）**：成功词的行照常提交，失败的词记 outcome/reason，整源 `stale=true`、
  `partial_failure=true` 并进 `degraded`；若失败词是主词或全部失败，主词 `search_total`/`verified_sample_count` 记
  `{"unknown": ...}` 或沿用上一期。
- 测试覆盖：`test_disabled_source_is_skipped_other_sources_continue`、`test_disable_flag_skips_a_source_for_one_run`、
  `test_403_disables_source_reports_it_and_other_sources_continue`、`test_429_backs_off_by_retry_after_and_retries`、
  `test_persistent_429_keeps_old_rows_stale_never_zero`、`test_empty_202_keeps_old_rows_stale_never_zero`、
  `test_first_ever_failure_is_explicit_unknown_not_zero`、`test_structure_drift_keeps_old_rows_stale`、
  `test_structure_drift_wordpress_ignored_search_is_caught_by_empty_themes`。

## 联网与离线分开

- **在线入口（只有这一条路径会调用网络）**：`supply.py fetch ...`（内部用 `supply_lib/fetch.py` 的
  `urllib_fetcher`，一次 GET）。`supply_lib/replay.py` 不导入任何 HTTP 客户端；`diff`/`table`/`replay` 只读快照目录。
- **离线入口**：`supply.py replay/diff/table`、`replay.sh`、30 个测试（注入假 fetcher / 假 sleep / 假 clock）。
  `replay` 校验每个 `raw/` 文件的 sha256 与字节数、`table_digest`、由 `sources/` 重算的表、`snapshot_digest`，
  并在给出 `--previous` 时重算 `changes_digest`；测试把 `fetch.urllib_fetcher` 换成直接抛错的函数证明离线路径不触网，
  并验证篡改 raw 会被 `raw_sha256_mismatch` 抓到。

## 复跑命令

```sh
# 在线（仅 fetch 会联网；礼貌间隔 >=1.1 s，每次 26 个请求）
python3 -B experiments/taste/supply/supply.py fetch --registry experiments/taste/supply/sources.json --out experiments/taste/supply/snapshots/2026-12-24
python3 -B experiments/taste/supply/supply.py fetch --registry experiments/taste/supply/sources.json --out experiments/taste/supply/snapshots/2026-12-24T2 --previous experiments/taste/supply/snapshots/2026-12-24

# 离线（零网络）
python3 -B experiments/taste/supply/supply.py replay --snapshot experiments/taste/supply/snapshots/2026-12-24T2 --previous experiments/taste/supply/snapshots/2026-12-24
python3 -B experiments/taste/supply/supply.py diff --a experiments/taste/supply/snapshots/2026-12-24 --b experiments/taste/supply/snapshots/2026-12-24T2
python3 -B experiments/taste/supply/supply.py table --snapshot experiments/taste/supply/snapshots/2026-12-24
python3 -B experiments/taste/supply/tests/test_supply.py
sh experiments/taste/supply/replay.sh
cargo test --test taste
```

`sh experiments/taste/supply/replay.sh` 末行可断言：

```text
taste-supply-ok tests=30/30 sources=4 verified=25 coverage=0.017313 period2_new=0/0/1 digest=aed4ff092e6d
```

`cargo test --test taste` 在 `rust/tests/taste.rs` 里运行 `test_supply.py` 与 `replay.sh`（`PYTHONDONTWRITEBYTECODE=1`，
不产生 `__pycache__`），断言摘要行、末行与必需测试名。

## 输入版本

| 项 | 版本 / 值 |
|---|---|
| 注册表 | `sources.json`，`harness.taste.supply.sources/v1`，规范 JSON sha256 `8de55f9195c6ae590c09666794bc78f227b9cb46634d70d9a975382edaf3a474`（两期相同） |
| T01 协议 | `protocol_sha256 = 57343a1d2343b70da94f2c8dccca1f6c1b45b54d9f3a970cf9b3c6af4d1be795` |
| 需求 Side file | T01 `styles/glassmorphism.json` 别名/排除项与 `classify_style_text`（只读引用，未改） |
| 第 1 期 A (`2026-12-24`, fetched_at `2026-12-24T12:33:20Z`) | `snapshot_digest = d2aa77f04dbc06cf275fb8fe791c167e9977cc4c0217c7ddd702e2073a7d294f`，`table_digest = 721a1a203c060f7bd7e38341e7c3ff85078509317c965b1db3a2cf395cef4dce` |
| 第 2 期 B (`2026-12-24T2`, fetched_at `2026-12-24T12:33:56Z`) | `snapshot_digest = a34600de7f440e87c76771fdd0ca64bef4854f1c5be989c69e8f103423eaf843`，`table_digest = dc74e5e69310eea6ebdd59e60a7477cd4829309671617f027bc32cd22a89f867`，`changes_digest = 69b8b039d450796508ab8d594b44889a54bb9a091a626af53dfe017be3adcca6` |

脱敏原始响应（`raw/`，sha256 为脱敏后落盘字节的摘要；每个文件在 `manifest.json.raw[]` 里还有 URL、HTTP 状态、抓取时刻、字节数）：

| 原始响应 | A 期 sha256（短） | A 字节 | B 期 sha256（短） | B 字节 | 说明 |
|---|---|---|---|---|---|
| `npm-search--primary`（`text=glassmorphism&size=25`） | `f9e21498eb2f3088` | 10556 | `f9e21498eb2f3088` | 10556 | 只保留 25 个包的 name/version/date/links；剥离 publisher/maintainers（含邮箱）、keywords、score、内嵌 downloads |
| `npm-search--alias-glass-ui`（`text=glass-ui&size=1`） | `63d06ba2a0b67dac` | 624 | `66ea5d676b401896` | 624 | 只取 `total`（233835 → 233835）与 1 条脱敏包行 |
| `npm-search--alias-liquid-glass`（`text=liquid-glass&size=1`） | `4e0ddc0d13c305b4` | 761 | `4e0ddc0d13c305b4` | 761 | `total` 6131 → 6131；独立风格探针，不并入主词 |
| `wordpress-themes--glassmorphism` | `334fcb2906440b5d` | 2988 | `334fcb2906440b5d` | 2988 | 6 个主题行；保留 slug/name/version/last_updated/downloaded/active_installs/description 摘要/homepage/preview_url/author 用户名 |
| `wordpress-themes--glass` | `4c510b1ce6a4904e` | 16511 | `4c510b1ce6a4904e` | 16511 | 43 个主题行（同字段） |
| `producthunt-feed` | `5b862b6e726e6f4b` | 13979 | `6093fef168cddd50` | 13975 | 只留 id/title/link/published/updated（去掉正文 HTML 与 author）；B 期条目内容/时间戳变化导致摘要不同 |
| `npm-downloads--<pkg>` × 20 | （见 `manifest.json.raw[]`） | 7982 合计 | （见 `manifest.json.raw[]`） | 7982 合计 | 每文件只含 `{package, downloads, start, end}` |

## 限制

- **已核验样本不是总体**：npm 只取第 1 页 25 条（`coverage=0.017313`，共 58 页），搜索排序有偏差（相关度/流行度），
  `search_total` 是模糊匹配总数；WordPress `glass` 是关键词搜索，43 条里多数与玻璃拟态无关（相关性抽查已标
  `needs_review`/`none`）；`glassmorphism` 词 6 条虽页内全覆盖，但仍是关键词命中而非风格核验。
- **feed 是滚动 best 类目窗口**：约 50 条、不能按关键词搜索，存在 feed 漏采；`exited_from_feed` 只表示滚出窗口；
  窗口内 0 候选只说明这 50 条没有关键词命中，不能推断"新产品不采用玻璃拟态"。
- **下载只是获取**：npm `last-week` 值是 API 报告的下载次数，不是使用、不是风格采用、不是需求；每期只覆盖前 20 个
  已核验包（5 个因上限跳过）；两期窗口完全重叠（同为 2026-12-17..2026-12-23），只逐期列出，不相加；
  WordPress 累计 `downloaded`/`active_installs` 不是窗口值，绝不与 npm 相加。
- **两期间隔很短**：两次真实抓取相隔约 36 秒，npm 与 WordPress 0 变化；两期变化分类的真实样本只覆盖 Product Hunt
  的 1 新/1 退出/2 元数据触碰；new/updated/unchanged/exited 的完整逻辑由确定性合成两期样例在测试里验证。
- **没有许可来源**：不抓取 Awwwards（`not_allowed`），没有 licenced/curated 补样；`licensed`/`curated_only` 的接入
  需要另行取得条款许可并另立来源条目。
- **不声称采用/需求/喜爱**：三条轨道只是环境供给与获取信号；采用确认需要人工或 T06 渲染探针，疲劳/喜爱是
  T05/T09/T10 的职责，趋势判断是 T07 的职责。
- **在线复跑会变化**：`fetch` 会写入 `--out` 指定目录；仓库提交的是 2026-12-24 的两期真实快照，回归只看锁定的它们，
  在线复跑会得到当时真实的值（可能不同）。

## 对应 issue #144 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 输出两期变化表和覆盖率 | `changes.json`/`changes.md`、`diff_snapshots`、`manifest.raw`、`coverage` | `test_two_period_changes_new_updated_unchanged_exited`、`test_committed_snapshots_replay_with_real_numbers`、`test_change_classify_is_deterministic` |
| 重叠周下载量不得累加 | `sum_downloads` 拒绝 `overlapping_window`；两期下载只逐期报告 | `test_sum_downloads_refuses_overlapping_windows_and_never_adds_them`、`test_downloads_rows_carry_window_and_cap_and_never_mix_wordpress` |
| 产品出现不代表采用某风格 | `confirmed_adoption` 恒为 unknown；关键词命中只是 `candidate_style_sample` | `test_feed_candidates_appearance_is_not_adoption_and_feed_window_note`、`test_relevance_spot_check_candidate_ambiguous_and_other_style` |
| 单源停用可降级 | `degraded`、403 停用 + `skipped_disabled`、`--disable`、`enabled=false` | `test_disabled_source_is_skipped_other_sources_continue`、`test_disable_flag_skips_a_source_for_one_run`、`test_403_disables_source_reports_it_and_other_sources_continue`、`test_429_backs_off_by_retry_after_and_retries`、`test_persistent_429_keeps_old_rows_stale_never_zero`、`test_empty_202_keeps_old_rows_stale_never_zero`、`test_structure_drift_keeps_old_rows_stale`、`test_first_ever_failure_is_explicit_unknown_not_zero` |
| 未获许可的来源不抓取 | `validate_registry` 拒绝 `not_allowed_enabled`；`GuardedFetcher` 只放行计划内 URL；Awwwards 永不请求 | `test_registry_refuses_a_not_allowed_source_that_is_enabled`、`test_awwwards_is_never_requested_and_guarded_fetcher_refuses_its_url` |
| 区分搜索总数与已核验样本、去重、分页 | `search_total` / `verified_sample` / `pages_fetched` / `pages_available` / `coverage`、按包名/slug/feed id 去重 | `test_search_total_vs_verified_sample_and_coverage`、`test_dedupe_by_package_slug_and_feed_id` |
| 抽查命中相关性、区分独立作品与模板复制 | `relevance_for_text`、`detect_copies`（`independent_works` vs `template_copies`） | `test_relevance_spot_check_candidate_ambiguous_and_other_style`、`test_template_copy_detection_counts_independent_works_vs_copies` |
| 记录请求、字节、费用、Token、人工；私有数据不外泄 | `ledger.jsonl`（tokens 0 / cost 0.0 / human 0）、脱敏 raw、邮箱脱敏、离线重放零请求 | `test_ledger_zeros_for_tokens_cost_human_and_counts_requests`、`test_private_data_scan_passes_and_no_email_in_raw_or_sanitized`、`test_offline_replay_makes_zero_fetcher_calls`、`test_replay_detects_tampered_raw_and_table`、`test_fetch_is_deterministic_for_identical_inputs` |
| 附可复跑命令、输入版本、结果与限制；联网与离线分开；仓库改动通过 make verify | 本 README、`replay.sh`、`rust/tests/taste.rs` | `test_cli_replay_diff_and_table_offline`、`cargo test --test taste --test docs`、CI 的 `make verify` |
