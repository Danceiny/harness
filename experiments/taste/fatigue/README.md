# Taste RSI T05 · 从评论识别疲劳并排除无关负面情绪（issue #145）

**结论：** 在 `experiments/taste/fatigue/` 下落地了 HN Algolia 固定窗口评论采集与锁定快照
（`snapshots/2026-12-23/`，联网 `fetch.py` 与离线 `replay.py` 分开）、先规则后受限模型的评论分类器
（`classify.py`）、T01 观测记录生成（`records.py`）、模拟人工标注留出集与指标（`holdout/labels.json`、
`calibration.py`）、36 个离线测试与 `replay.sh`，并接入 `make verify`（`rust/tests/taste.rs`）。
三条验收在锁定快照上离线回放通过：**厌倦刘海（49044238）判为 `object=notch, cause=unrelated`，不是厌倦
Liquid Glass / glassmorphism**；**47807730 判为 `template_sameness`（模板化，否定态度），45690934 判为
`preference`（正面偏好），两者语境与原因保持不同**；**43 与 49 条非穷尽读数（`exhaustiveNbHits=false`）只作
线索，不得解释为增长，不能外推大众**。人工标注是**模拟**的（无真实独立人工标注者），因此系统**未校准，只输出
线索（leads），绝不输出校准后的疲劳判定**。未改 Rust 产品代码与 `rust/command-line.txt`，未触碰 T02 的文件，
未调用任何在线模型、未花任何钱。

## 交付物

| 文件 | 内容 |
|---|---|
| [`classify.py`](classify.py) | 规则优先的评论分类器（纯标准库、3.9 兼容）：对象 / 态度 / 原因 / 证据区间（字符偏移 + 引文）/ 规则 id / 歧义标记；受限模型通道 `classify_with_model(item, model_fn, caps)`，`model_fn` 注入、绝不联网调用 |
| [`fetch.py`](fetch.py) | **在线**采集：`items/<id>` 取 3 条参考评论（49044238 连同子评论），固定窗口 `search_by_date` 分页取评论并保存穷尽标记；只写 `raw/*.json.txt` 与 `manifest.json` |
| [`records.py`](records.py) | 从锁定快照确定性生成 T01 记录（`records/`：2 style + 1 source + 3 observation + snapshot meta），并校验 |
| [`replay.py`](replay.py) | **离线**回放：校验快照 sha256、重算并比对 T01 摘要、回放三条参考评论与三条验收、列出全部窗口的穷尽标记与"只作线索"约束 |
| [`calibration.py`](calibration.py) | 留出集指标：逐类精确率 / 召回率、疲劳类精确率与召回率对协议 MMI、标注者一致率（原始一致率 + Cohen's kappa）、分歧、弃判、校准状态 |
| [`holdout/labels.json`](holdout/labels.json) | 26 条留出样本（12 条公开 HN 评论 + 14 条合成），A/B 两名标注者，**全部 `real_human: false`（模拟）** |
| [`snapshots/2026-12-23/`](snapshots/2026-12-23/) | 锁定 HN 快照：`manifest.json`（`harness.taste.hn-manifest/v1`）、`raw/*.json.txt`、`records/`（有效 T01 快照） |
| [`tests/test_fatigue.py`](tests/test_fatigue.py) | 36 个离线测试，打印 `ok - <name>` 与末行 `taste fatigue tests: 36/36 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试 + 两次离线回放并断言；末行 `taste-fatigue-ok tests=36/36 refs=3 windows=12 exhaustive=false digest=1dc40b659aa0` |
| [`rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 接入 `make verify`：新增 `the_taste_fatigue_replay_runs_end_to_end`，运行测试与 `replay.sh` 并断言摘要行与必需测试名；T01 原有两条测试保持不变 |

## 分类口径（taxonomy）

| 维度 | 取值 |
|---|---|
| `object` | `glassmorphism` \| `liquid-glass` \| `notch` \| `ios-ui` \| `redesign` \| `tailwind-template` \| `other` \| `unknown` |
| `attitude` | `negative` \| `positive` \| `mixed` \| `neutral` \| `unknown` |
| `cause` | `fatigue`（厌倦）\| `template_sameness`（模板化）\| `performance`（性能）\| `readability`（可读性）\| `nostalgia`（怀旧）\| `preference`（偏好）\| `unrelated`（无关）\| `unknown` |

输出记录字段：`comment_id`、`object`、`objects`、`attitude`、`cause`、`evidence_span: {start, end, quote}`
（`start`/`end` 是**纯文本**的字符偏移，`plain_text` 把 HN 的 `<p>` 转为空行、解码 HTML 实体；测试断言
`plain_text[start:end] == quote`）、`labels`、`rule`、`confidence`、`ambiguous` / `ambiguous_reason`、`method`
（`rule` \| `model` \| `human`）、`output_kind`（恒为 `线索`）、`calibrated`（恒为 `false`）、`note`。

**Liquid Glass 单列**：`liquid-glass` 是独立对象，绝不并入 `glassmorphism`；`R-FATIGUE-TIRED` 提到
"tired of liquid glass" 时对象判为 `liquid-glass`。**否定情绪归因优先**：`R-NOTCH` 与 `R-REDESIGN-DISORIENT`
先于通用规则命中，且带 `not_fatigue` / `not_about_liquid_glass` / `not_about_glassmorphism` 标签。

### 规则集（按顺序匹配；`R-PREFERENCE-LIKE`、`R-FATIGUE-TIRED` 有对象护栏）

| 规则 id | cause | attitude | 触发要点 |
|---|---|---|---|
| `R-NOTCH` | `unrelated` | negative | "tired of the notch" 等：对硬件刘海的负面，不是对风格的厌倦 |
| `R-REDESIGN-DISORIENT` | `unrelated` | negative | "constant UI redesigns leave users disoriented" 等：对重设计折腾的负面 |
| `R-PREFERENCE-LIKE` | `preference` | positive | 明确喜欢（"I like / love the glassmorphism…"），且句中出现风格/对象；"looks like" 不算赞美 |
| `R-TEMPLATE-CLICHE` | `template_sameness` | negative | "cards and pills for every UI component"、玻璃拟态 + "every/all UI"、"template / cliché / same frosted glass cards" |
| `R-PERF` | `performance` | negative | slow / lag / heavy / battery / GPU 与 blur / glass / effect / UI 同句 |
| `R-READABILITY` | `readability` | negative | hard to read / low contrast / washed out / blurry 与 glass / text / card 同句 |
| `R-NOSTALGIA` | `nostalgia` | negative | miss the old / used to look better / bring back the classic / nostalgia |
| `R-FATIGUE-TIRED` | `fatigue` | negative | "tired of / sick of / bored of glassmorphism（或 liquid glass）"、"glassmorphism everywhere / overused / oversaturated" |
| `R-UNRELATED` | `unrelated` | negative | subscription / pricing / expensive / privacy / ads / RAM / storage 等商业或平台负面 |

**歧义判定**：没有规则命中、同一文本里两条规则原因冲突、或匹配窗口附近出现否定词（not / never / don't /
hardly…）或（对偏好/模板化规则）转折词（but / however…），即标 `ambiguous: true`、`cause: unknown`、只给
`线索`。规则特定的对象规则（notch、redesign、模板化、点名风格的厌倦）优先于通用规则（unrelated、nostalgia、
preference），避免一段文本里的顺带词压过主句。

## 受限模型通道（绝不联网调用）

`classify_with_model(item, model_fn, caps, usage=None, seen=None)`：

- `model_fn(payload)` 是注入的回调（测试用 stub）；`classify.py` 不 import 任何网络库或模型 SDK，本实验没有
  任何在线模型调用、没有 API key。
- **只对规则判为 `ambiguous` 的样本调用**：规则已判定的样本返回 `model_called: false, reason: "not_ambiguous"`，
  回调不会被调用（测试断言调用次数为 0）。
- **必须声明绝对上限**：`caps` 需同时含 `per_call_max_tokens`、`per_call_max_cost_usd`、`per_run_max_tokens`、
  `per_run_max_cost_usd`（正数）；缺任何一项或为 `None` 即 `CapsError`（`caps_not_declared` / `invalid_caps`），
  不发起调用——对齐 T01 冻结协议"未声明上限时只允许离线回放"。
- 用量如实记账：回调必须返回 `usage: {tokens, cost_usd}`（负数或非数字即 `invalid_usage`）；超逐调用上限即
  `per_call_token_cap_exceeded` / `per_call_cost_cap_exceeded`，不提交；累计到逐运行上限即拒绝后续调用
  （`run_token_cap_*` / `run_cost_cap_*`）；同一 `comment_id` 在 `seen` 里去重，不重复付费（`duplicate_item`）。
- 模型产出仍标 `method: "model"`、`output_kind: "线索"`、`calibrated: false`，测试里的用量是 stub 模拟值。

## 留出集与指标（未校准 → 只输出线索）

`holdout/labels.json`：26 条（12 条来自锁定快照的公开 HN 评论，`synthetic: false`；14 条合成，`synthetic: true`），
每条的 `annotators.a` 是"独立人工标注者"、`annotators.b` 是"第二标注者（用于分歧）"，**两者都标
`real_human: false`、`role` 写明 `(simulated)`**，文档级 `real_human_labels: false`。这**不是**真实人工标注：
没有真人参与，只是把预期标签写成留出集来检查规则与指标计算。

运行 `python3 -B experiments/taste/fatigue/calibration.py` 的结果（确定性）：

| 指标 | 值 |
|---|---|
| 留出样本 / 可评估 | 26 / 23（2 条标注者分歧、1 条双方弃判不计入金标） |
| 疲劳类 precision / recall | **1.0 / 0.5**（tp 2, fp 0, fn 2）→ 未达协议 MMI（precision ≥ 0.80 且 recall ≥ 0.60） |
| 其余类 | template_sameness 1.0/1.0；unrelated 1.0/0.5；preference 1.0/0.5；readability 1.0/0.5；performance 0.5/1.0；nostalgia 0.5/0.5 |
| 标注者一致率 | raw 0.913043（21/23），Cohen's kappa 0.894253（23 对） |
| 标注者分歧 | 2 条（49304931：fatigue vs template_sameness；44658768：readability vs fatigue） |
| 弃判 | 标注者 A 3 条、B 1 条；分类器 11 条（规则歧义 → unknown） |
| 校准状态 | `calibrated: false`，`output_kind: "线索"`，原因 `labels_are_simulated_not_real_human` + `below_mmi_precision_0.80_recall_0.60` |

`calibration.evaluate` 只在 `real_human_labels: true` **且** 达到 MMI 时才置 `calibrated: true`（测试
`test_simulated_labels_never_calibrate_even_when_mmi_is_met` 覆盖）。所以本实验只输出**线索**，不声称人工校准，
不输出校准后的疲劳判定；人工分钟上限也未声明（T01 协议要求 T05 启动前单独声明，本离线实验不计人工分钟）。

## 三条验收的离线回放

运行 `python3 -B experiments/taste/fatigue/replay.py --snapshot experiments/taste/fatigue/snapshots/2026-12-23`，
逐条断言（`replay.sh` 同样断言）：

| 验收 | 评论 | 结果 | 证据区间（纯文本字符偏移，引文精确切片） |
|---|---|---|---|
| 1. 厌倦刘海 ≠ 厌倦 Liquid Glass | 49044238（Grombobulous，2026-07-25） | `object=notch, attitude=negative, cause=unrelated, rule=R-NOTCH`，标签含 `not_fatigue`、`not_about_liquid_glass`；对象**不是** `liquid-glass` / `glassmorphism` | `tired of the notch`（原文 "I also didn’t like Liquid Glass and oddly I got tired of the notch more than anything."） |
| 1b. 子评论重设计迷失 | 49044499（CTDOCodebases，2026-07-25） | `object=redesign, attitude=negative, cause=unrelated, rule=R-REDESIGN-DISORIENT`，标签含 `not_about_glassmorphism` | `constant UI redesigns` |
| 2a. 模板化不是纯疲劳 | 47807730（ljm，2026-04-17） | `object=glassmorphism, attitude=negative, cause=template_sameness, rule=R-TEMPLATE-CLICHE`，标签含 `not_necessarily_fatigue`，`cause != fatigue` | `glassmorphism, text size xs in tailwind, and cards and pills for every UI component` |
| 2b. 正面偏好 | 45690934（hereme888，2025-10-24） | `object=glassmorphism, attitude=positive, cause=preference, rule=R-PREFERENCE-LIKE`，标签含 `not_fatigue` | `I like the glassmorphism of the pill-shaped FAB on your site` |
| 3. 非穷尽 43/49 只作线索 | 全部 12 个搜索窗口 | 全部 `leads_only: true`、`may_interpret_as_growth: false`、`may_generalize_to_public: false`、`exhaustiveNbHits: false` → `count_status: non_exhaustive_lead_only` | 43 在锁定窗口 `search-2024-2026-freeze`、`search-2024-2026-freeze-p1/p2`、`search-alltime-hpp40` 的 `nbHits` 中出现；49 见下文"43 与 49 读数" |

**47807730 的定性决定**：它是**模板化（`template_sameness`）**——把 glassmorphism 与 `text size xs in tailwind`、
`cards and pills for every UI component` 并列为"Web 4.0"的陈词滥调，态度负面，但语气是讽刺模板同质化，
**不一定等于对 glassmorphism 本身的厌倦**，故 `cause=template_sameness`（不是 `fatigue`），并带
`not_necessarily_fatigue` 标签。**45690934** 是明确喜欢 `pill-shaped FAB` 上的 glassmorphism，判 `preference`。
两者 `object` 同为 `glassmorphism`，但 `attitude`、`cause`、`rule`、证据区间都不同，没有被压成同一类。

## 43 与 49 条非穷尽读数

HN Algolia `search_by_date` 的 `exhaustiveNbHits` 在 `query=glassmorphism&tags=comment` 下始终为 `false`，
且**同一查询的 `nbHits` 在请求之间会漂移**（侦察期间同一 all-time 查询见过 43、45、46、48、49、50）。本快照：

| 读数 | 锁定快照里的来源（`manifest.json`） | 说明 |
|---|---|---|
| **43** | `search-2024-2026-freeze`（`created_at_i>=1704067200,<1798045200`，hpp=100）`nbHits=43`；`search-2024-2026-freeze-p1`、`-p2` 分页也报 `nbHits=43`；`search-alltime-hpp40` `nbHits=43` | 全部 `exhaustiveNbHits=false`；分页查询 `nbPages=3`、每页 20 条，三页去重后唯一 `objectID` 43 个 |
| **49** | `manifest.reconnaissance_readings`：侦察期间（2026-12-24T02:50Z–04:20Z）三次观察到 `nbHits=49`：`glassmorphism` + `tags=comment` all-time `hitsPerPage=40`（`nbPages=2`）；`created_at_i<1798070400`（仅上界）`hitsPerPage=100`；all-time `hitsPerPage=100` | 49 是**漂移的非穷尽计数**，无法按需复现：锁定快照抓取时同一 all-time 查询得到 `nbHits=50`（`search-alltime` 与重复请求 `search-alltime-repeat` 两次正文 sha256 相同，都是 50），`search-alltime-hpp40` 得 43、`search-upper-1224` 得 48；`exhaustiveNbHits=false`，只作线索 |

**43 与 49 都不得解释为增长，不能外推大众**：它们是 HN Algolia 非穷尽搜索在某一刻返回的计数（无分母、无样本量，
`denominator` 与 `sample_size` 显式 `{"unknown": …}`，缺失页记 unknown、绝不填 0），既不是时间序列上的增长证据，
也不代表大众观点或未校准的群体疲劳。`records.py` 只为三个完整落在 T01 split 窗口内且不晚于冻结时刻的年度窗口
生成 T01 `observation`（2024: 4、2025: 17、2026 至冻结: 19，均为非穷尽 `comment_count`）；跨 split、all-time、
上界-only、冻结后与分页窗口留在 `manifest.json` 与 `replay.py` 报告中，不进 T01 记录（T01 会以
`cross_split_time` / `future_record` 拒绝跨边界或越过冻结时刻的窗口）。

## HN Algolia 能证明什么、不能证明什么

- **能证明**：固定时间段内 `search_by_date` 分页返回的匹配评论及其文本、计数（`comment_count`），并保留
  `nbHits`、`nbPages`、`hitsPerPage`、`exhaustiveNbHits`、`exhaustive` 原样；公开评论文本可用于抽取对象、
  态度、原因与证据区间。
- **不能证明**：大众观点、未校准的群体疲劳、需求、增长趋势（非穷尽计数漂移、无分母、无样本量）；HN 评论不是
  大众（HN 用户不代表公众），搜索结果也不是全量。

## 联网与离线分开

- **在线采集（单独命令，只跑过一次，未由测试/replay 调用）**：
  `python3 -B experiments/taste/fatigue/fetch.py --out experiments/taste/fatigue/snapshots/2026-12-23`
  逐请求、间隔 1.2 s、共 15 个请求（3 条 `items/<id>` + 12 个 `search_by_date`），全部 HTTP 200；只保存公开
  评论正文与作者 handle、不含资料页、邮箱或其他个人数据；`raw/*.json.txt` 与 `manifest.json` 记录每个 URL、
  HTTP 状态、`fetched_at`、sha256、字节数与分页/穷尽标记。`taste.private_content_hits` 在全部 `records/`、
  `raw/`、`manifest.json`、`holdout/labels.json` 上均为空。
- **离线回放（零网络、零模型、无墙钟）**：
  `python3 -B experiments/taste/fatigue/replay.py --snapshot experiments/taste/fatigue/snapshots/2026-12-23`
  只读快照目录；测试用禁用 `socket.socket` 与 `urllib.request.urlopen` 断言回放路径不开 socket；
  `fetch.py` 只用注入的假 fetcher 测试，`replay.py` / `classify.py` / `calibration.py` / `records.py` 不 import
  `fetch` 或网络库。

## 输入版本

| 输入 | 来源 | 版本 / 校验 |
|---|---|---|
| 3 条参考评论 | `https://hn.algolia.com/api/v1/items/49044238`（含子评论 49044499、49045145）、`/items/47807730`、`/items/45690934` | `raw/item-*.json.txt`；sha256 见 `manifest.json`；`fetched_at` 2026-12-24T00:24Z 前后；`as_of` = `2026-12-24T00:24:53Z` |
| 搜索窗口 | `https://hn.algolia.com/api/v1/search_by_date`，`query=glassmorphism`，`tags=comment` | 12 个条目：`search-2024`、`search-2025`、`search-2026`、`search-2024-2026-freeze`、`search-2024-2026-1224`、`search-alltime`、`search-2024-2026-freeze-p0/p1/p2`、`search-alltime-hpp40`、`search-upper-1224`、`search-alltime-repeat`；逐条 sha256/URL/状态/分页见 `manifest.json` |
| 冻结协议 | [`../protocol.json`](../protocol.json) | `protocol_sha256=57343a1d2343b70da94f2c8dccca1f6c1b45b54d9f3a970cf9b3c6af4d1be795` |
| T01 记录 | [`snapshots/2026-12-23/records/`](snapshots/2026-12-23/records/) | 7 个文件（2 style + 1 source + 3 observation + snapshot），快照摘要 `1dc40b659aa0`（完整值见 `replay.py` 输出） |

## 复跑命令

```sh
python3 -B experiments/taste/fatigue/tests/test_fatigue.py
python3 -B experiments/taste/fatigue/replay.py --snapshot experiments/taste/fatigue/snapshots/2026-12-23
python3 -B experiments/taste/fatigue/calibration.py
python3 -B experiments/taste/fatigue/records.py --snapshot experiments/taste/fatigue/snapshots/2026-12-23
sh experiments/taste/fatigue/replay.sh
cargo test --test taste
```

`replay.sh` 末行可断言：

```text
taste-fatigue-ok tests=36/36 refs=3 windows=12 exhaustive=false digest=1dc40b659aa0
```

## 真实与模拟

| 部分 | 性质 |
|---|---|
| 锁定快照的 HN 评论与搜索计数 | **实测**（在线抓取一次，`synthetic: false`），公开 HN 内容，非合成 |
| 规则分类、T01 记录生成、离线回放、指标计算、36 个测试 | **确定性代码**（无网络、无模型、无墙钟） |
| `holdout/labels.json` 的标注（含 12 条真实 HN 评论上的标签） | **模拟**（`real_human: false`）：不是独立人工标注者写的，只用于检查规则与指标计算；因此未校准、只输出线索 |
| 模型通道的用量（tokens / cost） | 测试中为 **stub 模拟值**；本实验零在线模型调用、零费用 |
| 14 条合成留出评论 | **合成**（`synthetic: true`），用于覆盖每类原因、歧义与弃判 |

## 限制

- **没有真实人工标注**：留出集标签是模拟的，`calibrated: false`，系统只输出**线索（线索）**，不输出校准后的疲劳
  判定；要达到 T01 协议 MMI（precision ≥ 0.80、recall ≥ 0.60）并校准，需要真实独立人工标注者与单独声明的人工
  分钟上限。
- **没有在线模型调用**：模型通道只有接口、上限检查与 stub 测试；未声明任何付费上限，按协议只做离线回放。
- **HN 评论不是大众**：非穷尽搜索、用户自选择、计数漂移；不能外推公众，不能把 43/49 读成增长。
- **规则覆盖有限**：留出集上分类器 11/26 条弃判（歧义 → unknown），疲劳类召回 0.5；这是诚实的规则基线，不是
  校准后的检测器。
- **快照的 `as_of` 晚于冻结时刻**：T01 协议冻结时刻是 2026-12-23T17:00:00Z，本次抓取发生在 2026-12-24T00:24Z；
  T01 记录只用窗口结束不晚于冻结时刻的年度窗口（`event_at` = 窗口末，`collected_at` = 抓取时刻，`collected_at <= as_of`
  且 `window.end <= freeze` 通过校验），all-time 与 2026-12-24 上界的读数只作侦察线索留在 manifest 与 replay 报告中。
- **43/49 的 49 不在锁定 `raw` 页里**：49 是侦察期间观察到的漂移读数，记录在 `manifest.reconnaissance_readings`；
  锁定快照抓取时同一查询返回 43/48/50，不能按需复现 49。
- **未改 T01 文件与 Rust 产品代码**：只新增 `experiments/taste/fatigue/` 并在 `rust/tests/taste.rs` 追加一条测试；
  未在 `experiments/taste/README.md` 加指针以避免与并行 T02 的编辑冲突。
