# Taste RSI T01 · 冻结玻璃拟态研究协议和可回放证据格式（issue #141）

**结论：** 在 `experiments/taste/` 下冻结了四类版本化记录（`style`、`source`、`observation`、`comparison`，
外加快照元数据 `snapshot`）、玻璃拟态风格记录与独立的 `liquid-glass`、一份带 `protocol_sha256` 的冻结协议、
只用标准库的离线校验器 `taste.py`、合成公共样例与故意损坏的反例样例、42 个自动测试、一条可断言的复跑命令
`replay.sh`，并接入 `make verify`（`rust/tests/taste.rs`）。同一快照重复重放得到同一摘要
（`4f2ebe2ebe11`，完整 64 位见下文）；未来记录、同源模板跨组、单位混用、摘要不符、私有数据进入公共样例、
空样本当零等都会被具名拒绝（`refuse`）。本文件是 T02+ 消费的冻结契约；只做 T01，未改 Rust 产品代码、
未改 CLI 语法、未改其他实验、未联网、未调用模型、未花钱。

## 交付物

| 文件 | 内容 |
|---|---|
| [`schemas/style.json`](schemas/style.json) | `harness.taste.style/v1`：风格 id、显示名、别名、排除项、特征表（`css_declaration` / `rendered_effect` / `visual_trait`）、相关但独立的风格、出处 |
| [`schemas/source.json`](schemas/source.json) | `harness.taste.source/v1`：数据源 id、kind、版本、端点/查询、授权范围、限流/请求上限、缓存新鲜度、启用开关、能证明/不能证明什么 |
| [`schemas/observation.json`](schemas/observation.json) | `harness.taste.observation/v1`：一条实测事实：`collected_at`、`event_at`、`window`、`region`、`unit`、`unit_scale`、`denominator`、`value`、`sample_size`、`content_digest`、授权范围、证据指针 |
| [`schemas/comparison.json`](schemas/comparison.json) | `harness.taste.comparison/v1`：两件及以上作品/变体在协议下的比较：split、方法、指标、结果（允许 `tie`/`abstain`）、引用的观测、`protocol_sha256` |
| [`schemas/snapshot.json`](schemas/snapshot.json) | `harness.taste.snapshot/v1`：快照元数据：`as_of`、`protocol_sha256`、`synthetic`、`visibility` |
| [`styles/glassmorphism.json`](styles/glassmorphism.json) | 玻璃拟态风格记录：别名、排除项、特征表、Liquid Glass 单列说明 |
| [`styles/liquid-glass.json`](styles/liquid-glass.json) | Apple Liquid Glass 独立风格 id |
| [`protocol.json`](protocol.json) | 冻结协议：研究问题、探索/保留切分、指标、最小有意义改善、预算、停止条件、未知状态、授权、防前瞻、版本规则；含 `protocol_sha256` |
| [`taste.py`](taste.py) | 离线校验器与重放 CLI（纯标准库、Python 3.9 兼容、可作模块导入）：`validate` / `snapshot` / `check-split` / `replay` / `protocol` |
| [`samples/public/`](samples/public/) | 合成公共快照（2 个 style、4 个 source、8 个 observation、4 个 comparison，全部 `synthetic: true`，无真实个人数据） |
| [`samples/broken/`](samples/broken/) | 故意损坏的反例（未来记录、摘要不符、缺授权、私有数据、`not_allowed` 公开、跨组作品、跨组时间、单位混用、空样本当零、未知引用、空样本/未知值快照） |
| [`tests/test_taste.py`](tests/test_taste.py) | 42 个自动测试，打印 `ok - <name>` 与末行 `taste tests: 42/42 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试、两次重放并断言摘要稳定、拒绝全部反例；末行 `taste-replay-ok tests=42/42 digest=4f2ebe2ebe11` |
| [`rust/tests/taste.rs`](../../rust/tests/taste.rs) | 接入 `make verify`：运行测试与 `replay.sh`（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`），断言摘要行与必需测试名；无 python3 时打印跳过信息 |

未改 Rust 产品代码与 `rust/command-line.txt`：本实验只新增 `experiments/taste/` 与 `rust/tests/taste.rs`，
`harness` 的 CLI 与行为不变。

## 记录类型（四种 + 快照元数据）

所有记录都是 JSON 对象，`schema` 字段是版本化 id；JSON Schema 写在 [`schemas/`](schemas/)（draft 2020-12，与
RSI-014 的 `schema.json` 同风格）。校验器**不使用第三方 `jsonschema`**：`taste.py` 内置手写校验器覆盖这些
schema 用到的 JSON Schema 子集（`type`、`const`、`enum`、`pattern`、`minLength`、`minimum`、`exclusiveMinimum`、
`minItems`、`uniqueItems`、`items`、`required`、`properties`、`additionalProperties`、`oneOf`、`$ref`），
再加上跨字段规则与跨记录规则。这样只需要标准库 Python，离线、可重复。

### 1. `style`（`harness.taste.style/v1`）

| 字段 | 必填 | 说明 |
|---|---|---|
| `schema` | 是 | `harness.taste.style/v1` |
| `id` | 是 | 稳定的 kebab-case 风格 id，如 `glassmorphism`、`liquid-glass` |
| `display_name` | 是 | 展示名 |
| `aliases` | 是 | 匹配时算作该风格的名称（非空、去重） |
| `exclusion_terms` | 是 | 绝不能被算作该风格的词（其他材质、实物、拼写错误、其他风格） |
| `exclusion_rules` | 否 | 每个排除项的 `{term, reason, example}` |
| `features` | 是 | 特征表，每项 `{id, kind, description, observable, proves_rendered_effect, css_property?}`；`kind` 取 `css_declaration` \| `rendered_effect` \| `visual_trait` |
| `rendered_only_note` | 否 | CSS 声明不是渲染效果证明的说明 |
| `related_styles` | 是 | `{id, relation: separate \| alias_of \| ancestor_of \| variant_of, note}` |
| `provenance` | 是 | `{defined_by, version, defined_at, synthetic, notes?}` |
| `freshness` | 否 | `{review_after}` |

校验规则：别名与排除项不得重叠；`css_declaration` 特征的 `proves_rendered_effect` 不得为 `true`
（违反即 `rendered_effect_unproven`）；至少各有一个 `css_declaration` 与 `rendered_effect` 特征。

小例子（完整示例见 [`styles/liquid-glass.json`](styles/liquid-glass.json) 与下面的 glassmorphism）：

```json
{
  "schema": "harness.taste.style/v1",
  "id": "example-minimal-style",
  "display_name": "Example Style",
  "aliases": ["example style"],
  "exclusion_terms": ["example object"],
  "features": [
    {"id": "blur-decl", "kind": "css_declaration", "description": "backdrop-filter declaration", "observable": "computed style", "proves_rendered_effect": false},
    {"id": "blur-rendered", "kind": "rendered_effect", "description": "blur visible in rendered pixels", "observable": "render probe", "proves_rendered_effect": true},
    {"id": "look", "kind": "visual_trait", "description": "reads as frosted surface", "observable": "human label", "proves_rendered_effect": false}
  ],
  "related_styles": [{"id": "example-other", "relation": "separate", "note": "not merged"}],
  "provenance": {"defined_by": "example", "version": "1.0.0", "defined_at": "2026-12-23T17:00:00Z", "synthetic": true}
}
```

### 2. `source`（`harness.taste.source/v1`）

| 字段 | 必填 | 说明 |
|---|---|---|
| `schema` | 是 | `harness.taste.source/v1` |
| `id` | 是 | kebab-case 数据源 id |
| `kind` | 是 | `chrome_status_csspopularity` \| `chrome_status_timeline` \| `github_search` \| `hackernews_algolia` \| `npm_search` \| `wordpress_themes` \| `product_hunt_atom` \| `render_probe` \| `human_label` \| `other` |
| `version` | 是 | 数据源定义版本（观测的 `source_version` 必须与之一致） |
| `endpoint` | 是 | `{url, method: GET\|POST\|local\|manual, query, notes?}` |
| `authorization_scope` | 是 | `public_no_auth` \| `licensed` \| `curated_only` \| `not_allowed` |
| `rate_limit` | 是 | `{max_requests, per_window_seconds, min_interval_seconds, notes?}` |
| `cache_freshness` | 是 | `{max_age_seconds, revalidate}` |
| `enabled` | 是 | 启用/禁用开关（`not_allowed` 必须 `enabled=false`） |
| `can_establish` | 是 | 该源能证明什么 |
| `cannot_establish` | 是 | 该源绝不能推断什么 |
| `synthetic` / `visibility` | 否 | 默认 `false` / `public` |
| `provenance` | 否 | `{defined_by, defined_at, synthetic, notes?}` |

已冻结的来源说明（公共样例里各有一份）：

| 来源 | 能证明 | 不能证明 |
|---|---|---|
| Chrome Status `/data/csspopularity`（`chrome_status_csspopularity`） | 包含该 CSS 属性（如 `backdrop-filter`）的**页面加载占比**（`share_of_page_loads`，percent） | 用户偏好、网站占比、渲染效果、采用率、大众审美 |
| Chrome Status `/data/timeline/csspopularity?bucket_id=508`（`chrome_status_timeline`） | 按时间线的 CSS 流行度，需核对属性名 | 同上 |
| GitHub Search（`github_search`） | 名称/描述匹配且 `created` 落在窗口内的新建仓库数（`repo_count`），保留 `total_count` 与 `incomplete_results` | 采用、生产使用、需求、用户偏好、网站占比 |
| HN Algolia（`hackernews_algolia`） | 固定时间段的分页评论与计数（`comment_count`），非穷尽 | 大众观点、未校准的群体疲劳、需求 |
| Render probe（`render_probe`） | 渲染像素里是否真的出现模糊/透明等效果 | 全站占比、用户偏好 |
| Human label（`human_label`） | 授权范围内的人工标注 | 未授权内容、个体偏好泄露 |

### 3. `observation`（`harness.taste.observation/v1`）

| 字段 | 必填 | 说明 |
|---|---|---|
| `schema` | 是 | `harness.taste.observation/v1` |
| `id` | 是 | 观测 id |
| `style_id` | 是 | 指向快照中存在的风格 |
| `source_id` / `source_version` | 是 | 指向快照中存在的来源，且版本一致 |
| `collected_at` | 是 | 采集时刻（RFC 3339 带时区）；必须 `<= snapshot.as_of` |
| `event_at` | 是 | 事实发生/描述的日或窗口；必须 `<= collected_at` 且落在 `window` 内 |
| `window` | 是 | `{start, end}` 闭区间 |
| `region` | 是 | 如 `global`、`us`、`eu` |
| `unit` + `unit_scale` | 是 | 单位与量纲：`share_of_page_loads` + `percent`、`repo_count` + `count`、`comment_count` + `count`、`frame_pass_rate` + `percent`、`win_rate` + `ratio` 等 |
| `denominator` | 是 | 数值（>0）或 `{"unknown": "原因"}`，绝不静默缺失 |
| `value` | 是 | 数值或 `{"unknown": "原因"}` |
| `sample_size` | 是 | 非负整数或 `{"unknown": "原因"}` |
| `content_digest` | 是 | `payload` 规范 JSON（键排序、紧凑分隔符、UTF-8）的 sha256 |
| `payload` | 是 | 被摘要覆盖的载荷 |
| `authorization_scope` | 是 | 同 source；`not_allowed` 不能出现在 public 记录里 |
| `evidence` | 是 | `{url, query, response_digest?, notes?}` |
| `synthetic` / `visibility` | 否 | 默认 `false` / `public` |

校验规则（违反即具名拒绝）：
- `event_at > collected_at` → `future_record`；`collected_at > snapshot.as_of` → `future_record`；
  `event_at` 不在 `window` 内 → `event_outside_window`；窗口越过 freeze 时刻 → `future_record`。
- `content_digest != sha256(canonical_json(payload))` → `digest_mismatch`。
- 单位/分母不一致（percent 超出 0–100、ratio 超出 0–1、分母 ≤0、`sample_size > denominator`、count 为负）→ `unit_denominator_mismatch`。
- 空样本/未知样本不得写成 0：`sample_size == 0` 或 unknown 样本配 0 值 → `empty_sample_zero`。
- 缺失或空字符串 → 为 `unknown`，不得为零：schema 要求 `denominator`、`value`、`sample_size` 必填，`{"unknown": ""}` 被拒。
- 观测窗口必须完整落在探索窗口（2024-01-01 至 2025-12-31）或保留窗口（2026-01-01 至 2026-12-31）之一；跨边界 → `cross_split_time`。

小例子（完整示例见 [`samples/public/observations/O-gh-2024-julnov.json`](samples/public/observations/O-gh-2024-julnov.json)）：

```json
{
  "schema": "harness.taste.observation/v1",
  "id": "O-example-2026",
  "style_id": "glassmorphism",
  "source_id": "github-search",
  "source_version": "2026-12-23",
  "collected_at": "2026-12-23T10:05:00Z",
  "event_at": "2026-11-30T00:00:00Z",
  "window": {"start": "2026-07-01T00:00:00Z", "end": "2026-11-30T23:59:59Z"},
  "region": "global",
  "unit": "repo_count",
  "unit_scale": "count",
  "denominator": {"unknown": "repository_search_has_no_known_universe"},
  "value": 4200,
  "sample_size": {"unknown": "search_total_has_no_sample_size"},
  "content_digest": "<sha256 of canonical payload>",
  "payload": {"q": "glassmorphism in:name,description fork:false", "created": "2026-07-01..2026-11-30", "total_count": 4200, "incomplete_results": false, "synthetic": true},
  "authorization_scope": "public_no_auth",
  "evidence": {"url": "https://api.github.com/search/repositories", "query": {"q": "glassmorphism in:name,description fork:false", "created": "2026-07-01..2026-11-30"}},
  "synthetic": true
}
```

### 4. `comparison`（`harness.taste.comparison/v1`）

| 字段 | 必填 | 说明 |
|---|---|---|
| `schema` | 是 | `harness.taste.comparison/v1` |
| `id` | 是 | 比较 id |
| `split` | 是 | `exploration` \| `holdout` |
| `works` | 是 | 至少 2 个 `{work_id, kind: work_family \| template \| repo \| domain \| variant, role: baseline \| candidate \| variant \| control \| judge_anchor}` |
| `method` | 是 | `{kind, judge, blind, pairwise, explanation}` |
| `metric` | 是 | `{name, unit, unit_scale, direction: higher_is_better \| lower_is_better \| two_sided}` |
| `outcome` | 是 | `{result: baseline_wins \| candidate_wins \| tie \| abstain \| unknown, delta, unit, unit_scale, abstain_reason, sample_size?}` |
| `observation_ids` | 是 | 必须存在于快照中；同组观测单位必须一致 |
| `protocol_sha256` | 是 | 必须等于快照与冻结协议的哈希 |
| `authorization_scope` | 是 | 同上 |
| `synthetic` / `visibility` | 否 | 默认 `false` / `public` |

校验规则：
- 同一作品族/模板/仓库/域名只能出现在**一个** split；跨组 → `cross_split_work`（含模板前缀属于另一组作品族的情况）。
- 比较引用的观测必须存在（`unknown_reference`）；同一比较内观测单位混用 → `mixed_units`；`metric` 与 `outcome` 单位不一致 → `mixed_units`。
- 比较的 split 必须与每条引用观测的时间 split 一致 → 否则 `cross_split_time`。
- 允许 `tie` 与 `abstain`；`abstain` 必须给出 `abstain_reason`；`unknown` 结果的 `delta` 必须显式 `{"unknown": "原因"}`。

小例子（完整示例见 [`samples/public/comparisons/C-hold-2026-abstain.json`](samples/public/comparisons/C-hold-2026-abstain.json)）：

```json
{
  "schema": "harness.taste.comparison/v1",
  "id": "C-example-2026-abstain",
  "split": "holdout",
  "works": [
    {"work_id": "family:holdout-glass-cards", "kind": "work_family", "role": "baseline"},
    {"work_id": "template:holdout-render-card", "kind": "template", "role": "candidate"}
  ],
  "method": {"kind": "blind_pairwise", "judge": "independent-judge", "blind": true, "pairwise": true, "explanation": "anonymous pairwise"},
  "metric": {"name": "delivery_quality_blind_win_rate", "unit": "win_rate", "unit_scale": "ratio", "direction": "higher_is_better"},
  "outcome": {"result": "abstain", "delta": {"unknown": "blind_judges_disagreed"}, "unit": "win_rate", "unit_scale": "ratio", "abstain_reason": "blind judges disagreed beyond the pre-declared threshold", "sample_size": 12},
  "observation_ids": ["O-render-2026-probe"],
  "protocol_sha256": "<frozen protocol sha256>",
  "authorization_scope": "public_no_auth",
  "synthetic": true
}
```

### 快照元数据 `snapshot`（`harness.taste.snapshot/v1`）

一个快照是一个目录，目录里的每个 `*.json` 是一条记录（按相对路径排序）。其中必须恰有一条 `snapshot` 元数据：
`{schema, id, as_of, protocol_sha256, synthetic, visibility?, description?, sources?, styles?, record_count?}`。
`as_of` 是快照截止时刻：任何观测的 `collected_at` 不得晚于它。

## 玻璃拟态风格记录与 Liquid Glass 单列

[`styles/glassmorphism.json`](styles/glassmorphism.json) 冻结了：

- **别名**（UI/设计语境下算作 glassmorphism）：`glassmorphism`、`glass morphism`、`glassmorphic`、`glass UI`、
  `glass-ui`、`frosted glass UI`、`frosted glass effect`、`frosted-glass`、`glass effect`、`translucent glass card`。
- **排除项**（不得匹配）：`glass of water`、`eyeglasses`、`eye glasses`、`spectacles`、`glass material`、`3D glass`、
  `glass bottle`、`glass window`、`drinking glass`、拼写噪声 `glassmorphsim` / `glassmorhpism`、`glassy`（无特征共现时）、
  `liquid glass` / `Liquid Glass`、字面物理描述 `frosted glass (literal physical)` / `frosted glass shower door`、
  `glass facade`、`stained glass`。
- **特征表**：
  - `css_declaration`：`backdrop-blur`（`backdrop-filter`）、`translucent-alpha-background`（`background-color` 带 alpha）、
    `background-layering`（`background-image / z-index / position`）、`border-highlight`（`border / box-shadow`）、
    `saturation-boost`（`backdrop-filter` 中的 `saturate()`）——全部 `proves_rendered_effect: false`。
  - `rendered_effect`：`frosted-blur-rendered`、`translucency-over-content-rendered`——`proves_rendered_effect: true`，
    只能由渲染探针（`render_probe`）确认。
  - `visual_trait`：`glass-surface-look`（人工/标注判断）。
- **渲染优先（rendered only）**：CSS 声明本身不是渲染效果的证明——元素可能在不支持 `backdrop-filter` 的浏览器、
  低性能设备或退化为不透明时看不出模糊。`rendered_only_note` 写明这一点；校验器强制 `css_declaration` 的
  `proves_rendered_effect` 必须为 `false`，违反即 `rendered_effect_unproven`。
- **为什么 Liquid Glass 单列**：Apple 于 2025 年推出的 Liquid Glass 具有不同的折射/透镜（refraction/lensing）行为，
  作为独立风格 id `liquid-glass` 记录于 [`styles/liquid-glass.json`](styles/liquid-glass.json)，其 `related_styles`
  把 `glassmorphism` 标为 `separate`；glassmorphism 的排除项也包含 `liquid glass`。它可以与 glassmorphism
  并列比较，但**绝不并入 glassmorphism 的计数或趋势**。测试
  `test_liquid_glass_is_not_counted_as_glassmorphism` 覆盖这一点。

## 冻结协议（[`protocol.json`](protocol.json)）

- **协议哈希**：`protocol_sha256` 是移除该字段后协议规范 JSON（键排序、紧凑分隔符、UTF-8）的 sha256；
  当前为 `57343a1d2343b70da94f2c8dccca1f6c1b45b54d9f3a970cf9b3c6af4d1be795`。修改任何冻结内容都会改变哈希，
  `taste.py protocol --check` 与测试 `test_editing_the_protocol_changes_its_hash_and_check_fails` 会失败。
- **研究问题**（来自 #140 方案概要）：以网页为首个领域，验证在相同模型和预算下，**时间感知是否提升交付质量**。
  原则：显式偏好优先；专业判断独立；流行只作环境信息；可验证缺陷走检查；主观取舍保留盲评和分歧。
- **探索 / 保留切分规则**（按作品族**和**时间双重隔离）：
  - 作品族隔离：`work_family` / `template` / `repo` / `domain` 等身份键只能出现在一个 split；同源模板的整族
    只能落在一个 split。跨组即拒绝（`cross_split_work`）。
  - 时间隔离：探索集 = `event_at` 落在 **2024-01-01T00:00:00Z 至 2025-12-31T23:59:59Z** 的观测（2024–2025）；
    保留集 = `holdout_from = 2026-01-01T00:00:00Z` 起至 **2026-12-31T23:59:59Z** 的观测（2026），保留窗口严格晚于探索窗口。
  - 冻结时刻 `freeze_instant = 2026-12-23T17:00:00Z`：之后创建的作品属于未来/不合格，只能进入下一次冻结或未冻结的在线漂移报告。
  - 观测窗口跨边界 → `cross_split_time`；保留比较引用探索观测 → `cross_split_time`。
- **冻结指标**：
  - 主指标：`delivery_quality_blind_win_rate`（交付质量盲评胜率，ratio，越高越好；匿名成对盲评，隐藏作者/版本/流行标签，平局与弃判单列不计胜）。
  - 次指标：`css_share_november_median`（11 月每日页面加载占比中位数，percent，只表示页面加载占比）；`github_new_repo_count_jul_nov`（7–11 月新建匹配仓库数，count，不表示采用）；`fatigue_signal_precision` / `fatigue_signal_recall`（疲劳信号精确率/召回率）；`judge_agreement`（独立评委与专家锚点一致率）。
- **最小有意义改善（MMI）**：
  - 主指标：相对基线至少 **+10.0%**（relative），且绝对胜率差至少 **+0.10**（proportion），两者同时满足。
  - 双源趋势：双源同向且各自相对变化 **>= 10.0%** 才称为有意义增长；单源或不足 10% 只报告数值。
  - 疲劳：精确率 **>= 0.80** 且召回率 **>= 0.60** 才可称为疲劳信号，否则只输出线索。
  - 评委：与专家锚点一致率 **>= 0.75** 才可作为独立评委，否则仅供建议。
  - 不确定规则：平局（`tie`）、弃判（`abstain`）或 95% 置信区间跨 0 → `inconclusive`，不算改善；未知不能证明改善；负结果可结题。
- **预算**（对齐 #17）：
  - 离线回放：**0** 模型调用、**0** token、**$0**、**0** 网络调用，允许且默认。
  - 付费/模型调用：默认**不允许**（`allowed=false`）；任何付费/模型调用前必须先声明逐调用与逐运行的绝对 token 上限与费用上限（`per_call_max_tokens`、`per_call_max_cost_usd`、`per_run_max_tokens`、`per_run_max_cost_usd`），**未声明上限时只允许离线回放**。未知消耗单列，不填零。
  - 人工分钟上限由 T05/T09 启动前单独声明；未声明不得开始需要人工计时的实验。
- **停止条件**：
  - 任一数据源返回 403/401 → 该源置 `enabled=false` 并明确报告失败与日期，不绕过、不填零。
  - 请求/token/费用上限耗尽或未声明上限即尝试付费调用 → 立即停止，已得部分按未知标注，未执行保持待验证。
  - 样本为空 → 结果 `unknown`（`empty_sample`），不得输出 0 或趋势结论。
  - 缺日、限流、搜索不完整（`incomplete_results=true`）→ 记 `unknown` 并附原因（`missing_days` / `rate_limited` / `incomplete_results`），不填零、不外推、不解释为增长。
  - 公共样例中出现私有数据或 `authorization_scope=not_allowed` → 拒绝进入公共聚合。
  - 摘要或协议哈希不符 → 拒绝重放。
  - 负结果或不确定结果可以结题；未执行的实验保持待验证；禁止自动晋升。
- **未知状态**：统一表示为 `{"unknown": "原因"}`；空样本的聚合/报告结果是 `{"unknown": "empty_sample: …"}`，不是 0；
  缺日、限流、不完整搜索、未知分母、未知样本量都记 unknown；缺少需求证据不能用供给（模板/仓库数）替代。

## 离线校验器与规则（[`taste.py`](taste.py)）

`taste.py` 只用标准库（无第三方 `jsonschema`、无网络、无墙钟），可直接导入：

```python
import sys; sys.path.insert(0, "experiments/taste")
import taste
taste.validate_file("experiments/taste/styles/glassmorphism.json")
taste.snapshot_digest("experiments/taste/samples/public")
taste.validate_snapshot("experiments/taste/samples/public")
taste.replay_snapshot("experiments/taste/samples/public")
taste.classify_style_text("glassmorphism card")
taste.aggregate_observations([])  # -> {'unknown': 'empty_sample'}
```

CLI 子命令：

| 命令 | 作用 |
|---|---|
| `taste.py validate <file...>` | 逐个校验记录（schema + 跨字段规则），打印 `ok - <path>: <schema id>` 或 `not ok - <path>: <code>` |
| `taste.py snapshot <dir> [--json]` | 校验整个快照并输出规范摘要（64 位 sha256）、记录计数、split 状态 |
| `taste.py check-split <dir>` | 校验快照并强制探索/保留隔离（作品族 + 时间） |
| `taste.py replay <snapshot-dir> [--json]` | 校验 + 摘要 + 聚合；同一快照重复重放得到同一摘要；空样本/全未知输出 `result: {"unknown": …}` |
| `taste.py protocol [--check]` | 打印或校验冻结协议 `protocol_sha256` |

具名拒绝码（`TasteError.code`，测试与 `replay.sh` 直接断言）：

| 错误码 | 触发 |
|---|---|
| `future_record` | `event_at > collected_at`、`collected_at > snapshot.as_of`、窗口/事件越过冻结时刻 |
| `event_outside_window` | `event_at` 不在 `window` 内 |
| `cross_split_work` | 同一作品族/模板/仓库/域名同时出现在 exploration 与 holdout（含模板属于另一组作品族） |
| `cross_split_time` | 观测窗口跨探索/保留边界，或比较 split 与引用观测的时间 split 不一致 |
| `mixed_units` | 同一比较内观测单位混用，`metric` 与 `outcome` 单位不一致，或聚合混用单位（如 percent 与 count 相加/平均） |
| `digest_mismatch` | `content_digest` 与规范 JSON 载荷不符 |
| `invalid_schema` | 缺必填字段、未知字段、类型/枚举/模式不符、缺授权范围、别名与排除重叠等 |
| `private_data_in_public` | public 记录中出现本机路径、Windows 用户路径、邮箱、`token=`/`password=`/`api_key=` 类键值、带凭据的 URL |
| `public_not_allowed` | public 记录带 `authorization_scope=not_allowed` |
| `empty_sample_zero` | 空样本或未知样本被写成数值 0 |
| `rendered_effect_unproven` | `css_declaration` 特征声称 `proves_rendered_effect=true` |
| `unknown_reference` / `source_version_mismatch` / `duplicate_id` / `protocol_mismatch` / `not_allowed_enabled` / `invalid_window` | 引用不存在、版本不一致、重复 id、协议哈希不符、`not_allowed` 源被启用、窗口不合法 |

摘要规则：**规范 JSON** = 键排序（`sort_keys=True`）、紧凑分隔符（`separators=(",", ":")`）、UTF-8、`ensure_ascii=False`，
sha256。快照摘要是对目录下全部记录按相对路径排序后 `{"files": [[relative_path, sha256(canonical(record))], ...]}` 的规范 JSON 的 sha256。
公共合成快照的摘要为 `4f2ebe2ebe1186c5306b91fd3657d0871a1db9864842b46224eefd26a80d0ff9`（短 `4f2ebe2ebe11`）。

## 公共样例与反例

- [`samples/public/`](samples/public/)：18 个合成记录文件（`styles/` 2、`sources/` 4、`observations/` 8、`comparisons/` 4）
  加 `snapshot.json` 共 19 个文件；全部 `synthetic: true`、`visibility: public`，数字全是合成，无真实个人数据。
  观测含 `share_of_page_loads`（2024/2025/2026 三个 11 月中位数 21.5 / 27.0 / 36.4）、`repo_count`（300 / 1800 / 4200）、
  `frame_pass_rate`（72.0）、`comment_count`（49，非穷尽，分母/样本量显式 unknown）。比较覆盖探索/保留、`tie`、`abstain`、`unknown`。
- [`samples/broken/`](samples/broken/)：
  - 单记录反例：`future-observation.json`（未来记录）、`digest-mismatch.json`、`missing-authorization.json`、
    `private-data-public.json`（本机路径/Windows 路径/邮箱/令牌/带凭据 URL）、`public-not-allowed.json`、
    `event-outside-window.json`、`empty-sample-as-zero.json`、`mixed-units-comparison.json`、`css-proves-rendered.json`。
  - 快照反例（[`samples/broken/snapshots/`](samples/broken/snapshots/)）：`cross-split-work`、`cross-split-time`、
    `mixed-units`、`future-collected`、`private-data`、`unknown-reference`（均被具名拒绝）；
    `empty-sample`、`unknown-value`（校验通过，但重放结果是 `unknown` 且附原因，不是 0）。

合成公共样例里的所有数值都只用于演示格式与回放，不是实测，也不是 #142 的基线数字。

## 怎样运行

从仓库根目录运行（离线、纯标准库 Python，Python 3.9+）：

```sh
python3 -B experiments/taste/taste.py validate experiments/taste/styles/glassmorphism.json experiments/taste/styles/liquid-glass.json
python3 -B experiments/taste/taste.py snapshot experiments/taste/samples/public --json
python3 -B experiments/taste/taste.py check-split experiments/taste/samples/public
python3 -B experiments/taste/taste.py replay experiments/taste/samples/public --json
python3 -B experiments/taste/taste.py protocol --check
python3 -B experiments/taste/tests/test_taste.py
sh experiments/taste/replay.sh
```

`replay.sh` 末行可断言：

```text
taste-replay-ok tests=42/42 digest=4f2ebe2ebe11
```

在 `make verify` 中运行：`cargo test --test taste`（`rust/tests/taste.rs` 以 `PYTHONDONTWRITEBYTECODE=1` 运行上面的测试与
`replay.sh`，断言摘要行与必需测试名；无 python3 时打印跳过信息）。

## 对应 issue #141 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 先固化 style、source、observation、comparison 四类记录；为 glassmorphism 建别名、排除项和特征表，Liquid Glass 单列 | `schemas/*.json`、`styles/glassmorphism.json`、`styles/liquid-glass.json` | `test_four_schemas_exist_and_are_versioned`、`test_style_records_validate_and_liquid_glass_is_separate`、`test_glassmorphism_aliases_match`、`test_glassmorphism_exclusions_do_not_match`、`test_liquid_glass_is_not_counted_as_glassmorphism`、`test_style_has_css_rendered_and_visual_features`、`test_css_declaration_cannot_prove_rendered_effect` |
| 记录采集时间、事件时间、窗口、地区、单位、分母、来源、版本、内容摘要及授权范围 | `schemas/observation.json` + `_validate_observation` | `test_public_samples_validate_against_schemas`、`test_observation_digest_must_match_payload`、`test_observation_accepts_unknown_value_and_denominator_but_not_silence`、`test_missing_authorization_scope_refused`、`test_missing_required_field_is_refused`、`test_invalid_schema_version_is_refused` |
| 定义 JSON 样例和离线校验器 | `taste.py`、`samples/public/`、`samples/broken/` | `test_replay_cli_prints_json_report`、`test_digest_mismatch_refused`、`test_unknown_reference_in_comparison_refused`、`test_public_record_with_not_allowed_scope_refused` |
| 按作品族和时间隔离探索集、保留集 | `protocol.json` 的 `split` + `_split_of_observation` / `_split_of_comparison` / 跨组检查 | `test_protocol_split_windows_are_frozen_and_ordered`、`test_same_source_template_across_exploration_and_holdout_refused`、`test_holdout_comparison_referencing_exploration_time_refused` |
| 冻结指标、最小有意义改善、预算、停止条件和未知状态 | `protocol.json` 的 `metrics`、`minimum_meaningful_improvement`、`budget`、`stop_conditions`、`unknown_state` | `test_protocol_freezes_every_required_element`、`test_protocol_mmi_budget_and_stop_conditions_are_frozen`、`test_protocol_is_frozen_and_hashed`、`test_editing_the_protocol_changes_its_hash_and_check_fails`、`test_protocol_cli_check_passes_on_frozen_file` |
| 同一快照可重放且摘要一致 | `snapshot_digest` / `replay_snapshot` / `replay.sh` | `test_same_snapshot_replays_to_the_same_digest`、`test_snapshot_digest_is_stable_across_independent_processes`、`test_snapshot_digest_changes_when_a_record_changes`、`test_canonical_encoding_is_sorted_compact_utf8`、`test_public_snapshot_validates_and_split_is_clean` |
| 未来记录、同源模板跨组、单位混用被拒绝 | `future_record`、`cross_split_work`、`mixed_units` | `test_future_record_refused`、`test_event_outside_window_and_after_collection_refused`、`test_same_source_template_across_exploration_and_holdout_refused`、`test_mixed_units_refused_in_comparison_and_aggregate`、`test_holdout_comparison_referencing_exploration_time_refused` |
| 空样本输出未知，私有数据不进入公共样例 | `aggregate_observations`、`replay_snapshot`、`private_content_hits` | `test_empty_sample_reported_as_unknown_not_zero`、`test_unknown_value_aggregates_to_unknown_not_zero`、`test_private_data_in_public_sample_refused` |
| 附可复跑命令、输入版本、结果与限制；联网与离线分开；仓库改动通过 make verify | `replay.sh`、`README.md`、`rust/tests/taste.rs` | `test_protocol_cli_check_passes_on_frozen_file`、`cargo test --test taste`（Rust 端到端）；本实验完全离线、无联网步骤 |

## 真实与模拟

| 部分 | 性质 |
|---|---|
| 四类 schema、`taste.py`、42 个测试、`replay.sh`、`rust/tests/taste.rs` | **确定性代码 + 合成数据**（无模型、无网络、无墙钟） |
| `samples/public/` 的 2/4/8/4 个记录与所有数字 | **合成**（`synthetic: true`）；样式记录与协议为 T01 冻结定义，不是实测 |
| Chrome/GitHub/HN/渲染探针的 `source` 记录 | **定义与边界声明**；T01 不发任何网络请求，实测采集由 T02/T03/T05/T06 完成 |
| `samples/broken/` | **合成反例**，用于断言拒绝码；私有数据为明显占位（非真人） |

## 限制

- **仅离线**：本目录不联网、不调用模型、不花钱；`source` 记录只是采集契约，没有证据表明任何在线源已被访问。
- **合成样例**：`samples/public/` 的数值不是实测，不可当作玻璃拟态的真实趋势或 #142 的基线（#142 要求的
  2024–26 基线 22.23%、28.61%、38.48% 与 371、2011、4710 由 T02 实测填充）。
- **这是 T01 的冻结协议**：T02–T13 消费它。后续 issue 只能通过**新增版本**（如 `harness.taste.observation/v2`）
  扩展 schema，并记录原因；不得原地修改 v1 字段语义或重写冻结协议（修改任何冻结内容都会改变 `protocol_sha256`）。
- **人工标注、盲评与渲染探针尚未执行**：`human_label` / `render_probe` 只有来源定义；与主观取舍相关的指标与 MMI
  是预声明阈值，待 T09/T10/T11 实测检验。
- **授权与经济学**：`harness` 保留对证据、授权与经济性的最终权威；`docs/rsi-adapter.md` 的规则继续适用，
  本实验不自动晋升、不公开个人数据、不改产品 CLI。
- **快速校验器不是完整 JSON Schema 实现**：`taste.py` 的手写校验器覆盖本目录 schema 用到的子集；
  若后续 schema 引入新关键字，需要同步扩展校验器（测试会失败提示）。

## T02（#142）双源历史回放

T02 在本目录之上新增 [`history.py`](history.py)、锁定快照 [`snapshots/2026-12-23/`](snapshots/2026-12-23/)、
离线测试 [`tests/test_history.py`](tests/test_history.py) 与说明 [`HISTORY.md`](HISTORY.md)；未改本文件之上的
T01 协议、schema、style 定义与 `taste.py`。2026-12-23 实测基线：Chrome `backdrop-filter` 11 月页面加载
占比中位数 22.23% / 28.61% / 38.48%，GitHub 7–11 月新建匹配仓库数 371 / 2010 / 4709（验收描述为
371 / 2011 / 4710，差异 1 在 `HISTORY.md` 与 `expected.json.acceptance_2026_12_23` 单列，不改锁定值）。

离线回归：`python3 -B experiments/taste/history.py replay --snapshot experiments/taste/snapshots/2026-12-23`；
在线采集：`python3 -B experiments/taste/history.py fetch --out experiments/taste/snapshots/2026-12-23`；
在线漂移：`python3 -B experiments/taste/history.py drift --snapshot experiments/taste/snapshots/2026-12-23`。
口径与限制（禁止推断网站占比或用户喜爱）见 [`HISTORY.md`](HISTORY.md)。

## T05（#145）HN 评论疲劳信号

T05 在本目录下新增 [`fatigue/`](fatigue/README.md)：HN Algolia 固定窗口评论锁定快照（离线回放，43/49 条非穷尽只作线索）、先规则后受限模型的分类器、模拟人工标注留出集与指标；未校准只输出线索。说明与复跑命令见 [`fatigue/README.md`](fatigue/README.md)。
