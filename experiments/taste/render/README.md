# Taste RSI T06 · 用真实渲染验证风格并发现未命名趋势（issue #146）

**结论：** 在 `experiments/taste/render/` 下落地了离线、确定性的**渲染验证探针**（`probe.py` + 受控 CSS/DOM
子集解析器 `css_subset.py`）、**冻结抽样计划**（`sampling_plan.json`，`plan_sha256 = 5241441a7a59…`）、
**模板去重**（`dedup.py`）、**触发偏差校验**（`bias.py`）、**未命名聚类发现**（`cluster.py`）、**视觉成本核算**
（`cost.py`）、**T01 桥接**（`t01_bridge.py`，输出可被 `taste.py` 校验的 `render_probe` 来源与观测）、
一条离线 CLI（`render.py`，`plan / probe / run / dedup / bias / cluster / report`）、36 个离线测试、
可断言末行的 `replay.sh`，并在 `rust/tests/taste.rs` 追加两个测试接入 `make verify`。语料是**合成的**：
39 个 fixture 页面（36 个可渲染页面 + 2 个合成失败/超时 + 1 个未授权跳过），其中 **36 个
渲染描述符**由本机 **headless Chrome（Google Chrome for Testing 149.0.7827.55，chrome-headless-shell，
1280×800@1x）真实录制一次**（`capture_chrome.py`，只手动运行，不在测试/CI 中），离线探针与全部测试只读
JSON 描述符、**从不启动浏览器**。核心结果：三段必需反例全部命中——**仅 CSS 声明但未呈现**（6 个子例：
`display:none`、`visibility:hidden`、零尺寸、被不透明层遮挡、背后无内容可模糊、不透明背景）均判
`css_only_not_rendered`；**弹窗局部模糊**（遮罩上的 500×320 玻璃对话框，覆盖 15.6%–19.9%）判
`modal_local_glass` 而非整页；**同模板多域名**（同一模板 5 个域名）去重后由 5 件塌缩为 1 件作品，全体
**去重前 36 页 → 去重后 26 件**（玻璃占比 47.22% → 38.46%）。触发偏差：CSS 触发样本玻璃率 **0.6429
（9/14）** vs 随机对照 **0.2000（2/10）**，偏差 **+0.4429**，bootstrap 95% CI **[+0.0857, +0.7571]**，
超过阈值 0.15 → 标记 **`biased_upward`**（触发样本率绝不当作总体率）。聚类发现一个**增长群组**
`C-unnamed-4`（实色 pastel 卡片 + 大圆角 + 多层阴影，p1 2/21=0.0952 → p2 4/11=0.3636，+0.2684），
**未自动命名**：`name=null`、`named_by=null`、`status=pending_human_review`；只有显式人工调用
`name_cluster(...)` 才可命名。成本：**0 模型调用、0 token、$0、0 网络**；仅本地渲染 38 次
（ok 36 / failed 1 / timeout 1；未授权 0 次），平均 **1180.68 ms/页**（每去重作品 1725.62 ms）。本实验完全
离线、无真实网站、无个人数据、无原始 URL（仅 `url_digest`），未改 Rust 产品代码与 `rust/command-line.txt`，
未触碰 T01–T05/T07–T11 文件，未调用模型、未花钱。

## 交付物

| 文件 | 内容 |
|---|---|
| [`sampling_plan.json`](sampling_plan.json) | 冻结抽样/分类/去重/偏差/聚类/成本规则 `harness.taste.render.sampling/v1`，含 `plan_sha256`（测试校验） |
| [`common.py`](common.py) | 规范 JSON、sha256、`url_digest`、私有数据扫描（复用 T01）、计划加载与哈希校验、命名拒绝 `RenderError` |
| [`css_subset.py`](css_subset.py) | 离线 CSS/DOM 子集解析器：`<style>`、选择器（标签/类/id/后代）、内联样式、rgba/hsla/hex 颜色、`backdrop-filter` 的 blur/saturate、背景层数、边框高光、几何与可见性（display/visibility/opacity） |
| [`probe.py`](probe.py) | 渲染探针：输入 HTML + 收录描述符 → `render_observation`（`harness.taste.render.observation/v1`），每面 `css_declared` / `rendered` / `classification` / `reason_codes` / `parser_agreement` |
| [`sampling.py`](sampling.py) | 分层设计、`page_record`（`harness.taste.render.page_record/v1`）、授权门控、失败计入分母的会计 `account` |
| [`dedup.py`](dedup.py) | 模板去重：`template_key`（显式 `template_id` 或 DOM 骨架 sha256，忽略文本）、`dedup_key`、去重前后计数与比率 |
| [`bias.py`](bias.py) | 触发偏差：CSS 触发样本 vs 随机对照，分层 percentile bootstrap（2000 次，seed 20261224），阈值 0.15 |
| [`cluster.py`](cluster.py) | 9 维桶向量、确定性 k-means（Lloyd，farthest-first，k=4）、增长群组判定、永不自动命名、`name_cluster` 人工命名路径 |
| [`cost.py`](cost.py) | 视觉成本核算：`render_calls / render_ms / html_bytes / screenshot_pixels`，`model_calls=0 / tokens=0 / cost_usd=0` |
| [`t01_bridge.py`](t01_bridge.py) | T01 桥接：`render_probe` 来源记录 + `share_of_pages_pct` 观测（分母 = `rendered_ok` / 去重作品），用 `taste.py` 校验 |
| [`run.py`](run.py) | 离线流水线：`run_period(p1|p2)`、`run_all()`、可断言末行 `assertable_last_line` |
| [`render.py`](render.py) | CLI：`plan` `probe --fixture ...` `run --period p1|p2` `dedup` `bias` `cluster` `report [--out DIR] [--markdown]` |
| [`build_fixture.py`](build_fixture.py) | fixture 构建工具（手工运行一次；输出已提交；探针与测试不执行它） |
| [`capture_chrome.py`](capture_chrome.py) | **手动**本地 headless Chrome 录制器（不在测试/CI 中），用标准库 PNG 解码做像素核验，写描述符与 `chrome_verification.json` |
| [`fixture/`](fixture/) | 合成语料：`pages.json`（39 页清单，含 `manifest_digest`）、`fx-*.html`（合成页面，无真实品牌/域名/个人/邮箱）、`descriptors/fx-*.json`（36 个真实录制的渲染描述符） |
| [`chrome_verification.json`](chrome_verification.json) | 真实 Chrome 录制摘要：浏览器版本、每页每面的 `blur_changed_fraction` / `alpha_delta` / `backdrop_stddev` 与抽样像素 RGB |
| [`results/`](results/) | 提交的确定性输出：`report.json`、`p1.json`、`p2.json`、`clusters.json`、`bias.json`、`dedup.json`、`cost.json`、`p1-cost.json`、`p2-cost.json`、`t01-observations.json`、`cases.md` |
| [`tests/test_render.py`](tests/test_render.py) | 36 个离线测试（unittest，纯标准库，3.9 兼容）：打印 `ok - <name>` 与末行 `taste render tests: 36/36 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试 + 两次重算 report（临时目录，逐文件比对字节且与提交的 `results/` 一致），末行可断言 |
| [`../../../rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 追加 `the_taste_render_tests_hold` 与 `the_taste_render_replay_runs_end_to_end`（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`） |

## 分层抽样设计（`sampling_plan.json`）

| 维度 | 取值 | 说明 |
|---|---|---|
| 产品类别 `category` | `saas_dashboard`、`booking_travel`、`portfolio`、`ecommerce`、`docs` | 语料中每个取值都实际出现 |
| 地区 `region` | `global`、`us`、`eu`、`cn` | 语料中每个取值都实际出现 |
| 站点年龄 `site_age` | `new`（12 个月内首次观测）/ `old` | 语料中每个取值都实际出现 |

- **两种样本类型分开计数、绝不相加**：`fixed_panel`（同一批固定站点在 p1/p2 重复渲染，配对比较；每站
  `sampling_probability = 1.0`，是该面板的普查，**不是**任何总体的概率样本）与 `rotating_new`（每期新抽站点，
  每站带冻结的 `sampling_probability` 与 Horvitz–Thompson 包含权重 `1/p`）。`accounting.py` 的
  `by_sample_kind` 分块输出，输出中不存在跨类型合计字段。
- **抽样来源 `sample_origin`**：`fixed_panel`、`triggered_css`（因声明 `backdrop-filter` 被 CSS 触发器选中）、
  `random_control`（与 CSS 无关的均匀随机对照，种子 20261224，比例 10%）。随机对照设计写在冻结计划的
  `random_control` 节。
- **仅授权页面渲染**：`authorized: false` 的页面（`fx-unauth-001`）记 `render_status: skipped_unauthorized`、
  `failure_reason: authorization_not_granted`、`render_ms: 0`、无描述符、**0 次渲染调用**；计入 `selected`，
  **排除**在已渲染分母之外并在报告中单列。
- **失败计入分母**：`failed`（`synthetic_navigation_error`）与 `timeout`（`synthetic_render_timeout_30000ms`）
  带原因记录，留在 `rendered_attempted = ok + failed + timeout` 中；`rendered_ok`（status ok）是渲染率的分母。
  p1：`fixed_panel` selected 6 / attempted 6 / ok 6；`rotating_new` selected 22 / attempted 21 / ok 19
  （failed 1、timeout 1、skipped_unauthorized 1，失败率 2/21 = 9.52%）。
- **每页记录**（`harness.taste.render.page_record/v1`）：`page_id`、`site_id`、`strata`、`period`、
  `sample_kind`、`sample_origin`、`authorized`、`sampling_probability`、`inclusion_weight`、`url_digest`
  （URL 的 sha256 前 16 位，不存原始 URL）、`page_version`（规范化 HTML 的 sha256 前 16 位）、`rendered_at`、`render_status`、
  `failure_reason`、`device`（固定 1280×800@1x + UA 版本经 `captured_with` 记录）、`probe_page_class`、
  `descriptor_digest`、`render_ms`、`html_bytes`、`screenshot_pixels`。

## 四个渲染信号与分类规则

每个 `data-probe="surface"` 的玻璃状表面都输出 `css_declared`（`backdrop_filter`、`background_alpha`、
`layers`、`border_highlight`、`saturation`）与 `rendered`（`blur_visible`、`alpha_visible`、`layered`、
`coverage`，以及像素证据 `blur_changed_fraction`、`alpha_delta`、`backdrop_stddev`、`occluded` 等）：

| 信号 | 判据（冻结在 `classification.rules`） |
|---|---|
| 透明度 `alpha_visible` | CSS `background-color` alpha < 1 **且** 把该 alpha 强制为 1 后渲染像素平均变化 `alpha_delta >= 10.0`（在可见内容之上） |
| 模糊 `blur_visible` | CSS `backdrop-filter` blur > 0 **且** 浏览器计算值 blur > 0 **且** 去掉 `backdrop-filter` 后像素变化 `blur_changed_fraction >= 0.25` **且** 背后有可见内容（`backdrop_stddev >= 3.0`） |
| 背景层次 `layered` | 表面自身背景层数 + 其下可见绘制层数 ≥ 2（且表面可见） |
| 覆盖范围 `coverage` | 裁剪到视口的绘制面积 / 视口面积 |

分类（按优先级取页面最强类）：

| 类别 | 规则 |
|---|---|
| `full_page_glass` | 玻璃已渲染（`visible ∧ blur_visible ∧ alpha_visible`）且 `coverage >= 0.60` |
| `modal_local_glass` | 玻璃已渲染且 `coverage < 0.60` 且处于弹窗上下文（`data-probe="modal"` 祖先或全视口深色半透明遮罩之上） |
| `partial_glass` | 玻璃已渲染且 `coverage < 0.60` 且非弹窗（如导航栏、卡片） |
| `css_only_not_rendered` | 声明了玻璃类 CSS（blur / alpha / saturate）但未达到玻璃已渲染：`display:none`、`visibility:hidden`、`opacity:0`、零尺寸、被不透明元素遮挡 ≥ 95%、不透明背景盖住模糊、背后无可见内容 |
| `not_glass` | 没有玻璃 CSS 声明且没有玻璃已渲染的表面（如实色 pastel 卡片、纯白面板、无模糊的实色对话框） |

**渲染优先**：`css_declaration` 永不证明渲染效果。测试
`test_rendered_effect_requires_pixel_evidence_not_css_declaration` 把整页玻璃描述符的像素证据清零后，同一张
声明 `backdrop-filter: blur(18px)` 的页面被判 `css_only_not_rendered`。解析器（`css_subset.py`）与浏览器
计算样式逐面比对（blur、alpha、display、visibility），不一致记 `parser_agreement=false` 与
`parser_disagreements`；全部 36 个可渲染 fixture 页 `parser_agreement=true`。

## 误判矩阵（验收核心）

页面级混淆矩阵（行 = 合成真值，列 = 探针判定；36 个已渲染 fixture 页，全部对角线命中）：

| 真值 \ 判定 | full_page | partial | modal_local | css_only | not_glass | 合计 |
|---|---|---|---|---|---|---|
| `full_page_glass` | **3** | 0 | 0 | 0 | 0 | 3 |
| `partial_glass` | 0 | **11** | 0 | 0 | 0 | 11 |
| `modal_local_glass` | 0 | 0 | **3** | 0 | 0 | 3 |
| `css_only_not_rendered` | 0 | 0 | 0 | **7** | 0 | 7 |
| `not_glass` | 0 | 0 | 0 | 0 | **12** | 12 |
| 合计 | 3 | 11 | 3 | 7 | 12 | 36 |

（按去重工作计：full 2、partial 6、modal 2、css_only 6、not_glass 10 = 26 件；跨期去重前 36 页的池化计数见下表。矩阵按 36 个已渲染页面（p1 25 + p2 11）计。）

三类必需反例与逐页明细：

| 反例 | 页面 | CSS 声明 | 渲染证据 | 判定与原因码 |
|---|---|---|---|---|
| **仅 CSS 未呈现（隐藏）** | `fx-css-001` | `backdrop-filter: blur(18px) saturate(180%)`，alpha 0.18 | display:none，`blur_changed=0`，`alpha_delta=0` | `css_only_not_rendered`：`display_none` |
| 仅 CSS 未呈现（invisible） | `fx-css-002` | 同上 | visibility:hidden，rect 有面积但未绘制，`blur_changed=0` | `css_only_not_rendered`：`visibility_hidden` |
| 仅 CSS 未呈现（零尺寸） | `fx-css-003` | 同上 | 0×0 元素 | `css_only_not_rendered`：`zero_size` |
| 仅 CSS 未呈现（被遮挡） | `fx-css-004` | 同上 | 上方 z-index 10 不透明 `#cover` 覆盖 100%，`blur_changed=0`，`alpha_delta=0` | `css_only_not_rendered`：`occluded_by_opaque_overlay, occluded_by:cover` |
| 仅 CSS 未呈现（背后无内容） | `fx-css-005` | 同上 | 背后为纯色 `#f5f5f5`，`backdrop_stddev=0`，`blur_changed=0`，`alpha_delta=7.76`（<10） | `css_only_not_rendered`：`no_visible_content_behind, translucency_not_visible` |
| 仅 CSS 未呈现（不透明背景） | `fx-css-006` | blur 存在但 `background-color:#ffffff` | alpha=1，`alpha_delta=0`，`blur_changed=0` | `css_only_not_rendered`：`backdrop_filter_not_visible, opaque_background_hides_blur` |
| **弹窗局部模糊** | `fx-modal-001` | `blur(20px) saturate(160%)`，alpha 0.16 | 500×320 对话框 = 19.87% 覆盖，在 65% 黑遮罩之上；`blur_changed=1.0`，`alpha_delta=171.64`，`backdrop_stddev=22.58` | `modal_local_glass`：`modal_dialog_small_coverage`（**不是**整页） |
| 弹窗局部模糊（变体） | `fx-modal-002` | 同上 | 560×340 对话框 = 23.23% 覆盖，`modal_context=true`，`blur_changed=1.0`，`alpha_delta=171.36` | `modal_local_glass` |
| 实色弹窗（反例对照） | `fx-modal-003` | 无 blur，实色 pastel | 有遮罩但对话框 alpha=1、无 blur | `not_glass`（不是 `modal_local_glass`） |
| 整页玻璃 | `fx-full-001` / `fx-full-002` | `blur(18px) saturate(180%)` / `blur(12px)`，alpha 0.18 / 0.22 | 裁剪后均为 100.0% 覆盖（元素框 1282×802 略大于视口），`blur_changed=0.9688` / `0.9792`，`alpha_delta=79.95` / `69.21`，`backdrop_stddev=38.5` | `full_page_glass`：`coverage_at_least_60pct` |
| 局部玻璃（导航栏） | `fx-partial-001` | `blur(18px) saturate(180%)`，alpha 0.18 | 1280×72 = 9.25% 覆盖，`blur_changed=0.9688`，`alpha_delta=79.41` | `partial_glass`：`local_surface_below_60pct_coverage` |
| 局部玻璃（两玻璃卡 + 一实色卡） | `fx-partial-002` | 玻璃卡 + pastel 卡 | 2 面 `partial_glass` + 1 面 `not_glass` | `partial_glass`（面级：partial 2、not_glass 1） |
| **同模板多域名** | `fx-tpl-001..005` | 同一模板、同一 CSS 骨架，仅品牌文本不同 | 5 页均 `partial_glass`（3 个玻璃面）；`page_version` 各不相同 | 去重后 1 件作品 `work:fx-tpl-001`（见下节） |
| 未授权 | `fx-unauth-001` | 整页玻璃 HTML | 不抓取、不渲染、无描述符 | `skipped_unauthorized`（0 次渲染调用） |
| 合成失败/超时 | `fx-fail-001` / `fx-timeout-001` | 导航栏/弹窗 HTML | 无描述符 | `failed` / `timeout`，留在分母 |

## 模板去重前后（验收核心）

模板键：显式 `template_id`（fixture 声明的 `tpl-booking-001`）或**规范化 DOM 骨架**的 sha256（标签 + 排序后的
class + `data-probe` + 内联 `style` 几何，按文档顺序，**忽略全部文本**）；`dedup_key = work:<族内最小 page_id>`。
5 个域名的模板只差品牌文本，DOM 骨架逐字节相同（测试 `dom_skeleton(fx-tpl-001) == dom_skeleton(fx-tpl-005)`），
而 `page_version` 不同——所以按内容摘要去重不够，必须按模板骨架。

| 集合 | 去重前（页） | 去重后（作品） | 塌缩 | 玻璃率（full+partial+modal）前 → 后 |
|---|---|---|---|---|
| p1 + p2 池化 | **36** | **26** | **10** | 17/36 = 47.22% → 10/26 = 38.46% |
| p1（含 5 域名模板） | 25 | 21 | 4（tpl-001..005 → 1，即 4 页塌缩） | 13/25 = 52.00% → 9/21 = 42.86% |
| p2 | 11 | 11 | 0 | 4/11 = 36.36% → 36.36% |

池化去重前的类别计数（页）与去重后（作品）：

| 类别 | 去重前 | 去重后 | 去重前占比 | 去重后占比 |
|---|---|---|---|---|
| `full_page_glass` | 3 | 2 | 8.33% | 7.69% |
| `partial_glass` | 11 | 6 | 30.56% | 23.08% |
| `modal_local_glass` | 3 | 2 | 8.33% | 7.69% |
| `css_only_not_rendered` | 7 | 6 | 19.44% | 23.08% |
| `not_glass` | 12 | 10 | 33.33% | 38.46% |
| 合计 | 36 | 26 | 100% | 100% |

7 个模板族（`work:fx-tpl-001` 含 5 页；`fx-full-001`、`fx-partial-001`、`fx-modal-001`、`fx-css-005`、
`fx-none-001`、`fx-rand-001` 这 6 个固定面板站点各含 p1+p2 两页）。

## 触发偏差校验（验收核心）

CSS 触发样本（因声明 `backdrop-filter` 被选中）天然高估玻璃普及。池化 `rotating_new` 已渲染页面：

| 样本 | n | 玻璃页 | 玻璃率 | bootstrap 95% CI（2000 次，seed 20261224） |
|---|---|---|---|---|
| `triggered_css` | 14 | 9 | **0.6429** | [0.3571, 0.8571] |
| `random_control` | 10 | 2 | **0.2000** | [0.0000, 0.5000] |
| 差（偏差） | — | — | **+0.4429** | **[+0.0857, +0.7571]** |

偏差 0.4429 > 阈值 0.15 → `flag = biased_upward`；`triggered_rate_reported_as = biased_upward`，
`population_estimate = random_control`（小样本总体估计，附 CI，绝不把触发样本率报告为总体率）。分周期：
p1 触发 9/14=0.6429 vs 对照 1/5=0.2000，偏差 +0.4429 → `biased_upward`（p1 偏差 CI `[-0.0286, 0.7857]` 跨 0：
点估计越过阈值但小样本 CI 较宽，如实报告）；p2 没有 `triggered_css` 页面 → `flag = unknown`（`empty_sample`，
不填 0），对照 1/5=0.20。合成测试 `test_constructed_extreme_trigger_bias_and_threshold` 覆盖 1.00 vs 0.20 →
`biased_upward`、0.25 vs 0.20 → `within_threshold`；`test_failed_and_skipped_pages_do_not_enter_bias_rates`
断言失败/跳过页面不进入偏差率。

## 未命名群组发现（验收核心）

- **特征向量**（9 维整数桶，冻结于 `clustering.feature_definition`）：`blur_bucket`（0 无 / 1 <8px / 2 <16px /
  3 ≥16px）、`alpha_bucket`（0 不透明 / 1 ≤0.10 / 2 ≤0.25 / 3 ≤0.50 / 4 >0.50）、`coverage_bucket`（0 无 /
  1 <60% / 2 ≥60%）、`layering_bucket`（0/1/2）、`radius_bucket`（0 无 / 1 small / 2 medium / 3 large /
  4 pill）、`palette_bucket`（0 warm / 1 neutral / 2 cool）、`shadow_bucket`（0/1/2/3+ 层阴影）、`blur_rendered`、
  `alpha_rendered`。每个已渲染页面取主导表面（首个玻璃真实渲染的表面，否则首个可见表面）。
- **算法**：确定性 k-means（Lloyd），k=4，farthest-first 初始化（从字典序最小 id 开始，平局按 id），最多 50 轮，
  欧氏距离（桶值不缩放）。输入是两个周期池化的**去重后作品**（每期内部按模板去重）：p1 21 件、p2 11 件。
- **增长规则**：`share_p2 - share_p1 >= 0.10` 且 p2 成员数 `>= 3`（`min_size_floor`）且份额上升。结果是
  **`C-unnamed-1..4` 四个群组，只有 `C-unnamed-4` 增长**：

| cluster_id | 成员数 p1/p2 | 份额 p1 → p2 | 份额变化 | growing | 质心要点（桶） | name / named_by / status |
|---|---|---|---|---|---|---|
| `C-unnamed-1` | 8 / 2 | 0.3810 → 0.1818 | −0.1992 | 否 | 无 blur/无 alpha/无圆角/无阴影（纯白面板） | `null / null / pending_human_review` |
| `C-unnamed-2` | 5 / 3 | 0.2381 → 0.2727 | +0.0346 | 否 | blur 2.875、alpha 2.0、layered 2、radius 0（直角整页玻璃） | 同上 |
| `C-unnamed-3` | 6 / 2 | 0.2857 → 0.1818 | −0.1039 | 否 | blur 2.875、alpha 1.75、radius 2.75、shadow 0.75（局部/弹窗玻璃） | 同上 |
| **`C-unnamed-4`** | **2 / 4** | **0.0952 → 0.3636** | **+0.2684** | **是** | **blur 0、alpha 0（实色）、radius 3.0（大圆角）、shadow 3.0（多层阴影）、palette 0.5（warm 为主）** | **`null / null / pending_human_review`** |

- **`C-unnamed-4` 的成员**：p1 为 `fx-modal-003`（实色 pastel 弹窗）与 `fx-rand-002`（实色 pastel 卡片页）；
  p2 为 `fx-grow-001..004`（四个新产品的实色 pastel 卡片页面）。**全部 `probe_page_class = not_glass`**——
  它不是玻璃拟态，而是一个尚未命名的「实色 pastel 卡片 + 大圆角 + 多层阴影」增长趋势，因此被独立聚类出来，
  与已命名的 glassmorphism 风格分开匹配（`contains_glassmorphism_rendered=false`；含玻璃的
  `C-unnamed-2`/`C-unnamed-3` 仍是未命名群组）。
- **绝不自动命名**：自动运行的输出恒为 `name: null`、`named_by: null`、`status: "pending_human_review"`，
  `all_names_null=true`；`replay.sh` 断言自动化运行后没有任何群组被命名。`name_cluster(cluster_output, cluster_id,
  name, reviewer)` 只在显式人工调用时返回新文档（不修改原文档），并要求具名的人工评审人：空、`auto`、`system`、
  `kmeans`、`None` 等一律 `human_reviewer_required`，空名 `invalid_name`，未知 id `unknown_cluster`。测试
  `test_name_cluster_requires_an_explicit_human_reviewer` 模拟一次人工命名：仅目标群组变为
  `named_by_human`，其余保持 `pending_human_review`，原自动输出保持不变。

## 视觉调用成本

| 范围 | render_calls | render_ms | html_bytes | screenshot_pixels | 每页 ms | 每去重作品 ms | model_calls / tokens / USD / network |
|---|---|---|---|---|---|---|---|
| p1 | 27（ok 25 / failed 1 / timeout 1） | 40418 | 97698 | 25600000 | 1496.96 | 1924.67（21 件） | 0 / 0 / 0.0 / 0 |
| p2 | 11（ok 11） | 4448 | 41806 | 11264000 | 404.36 | 404.36（11 件） | 0 / 0 / 0.0 / 0 |
| 池化 | **38**（ok 36 / failed 1 / timeout 1） | **44866** | 139504 | 36864000 | **1180.68** | **1725.62**（26 件） | **0 / 0 / 0.0 / 0** |

- “一次视觉调用” = 对一张已授权页面的一次本地 headless 浏览器渲染尝试（ok、failed 或 timeout）；
  `skipped_unauthorized` 是 0 次调用。`render_ms` 是录制时每次 `--screenshot` 调用的墙钟毫秒（含失败/超时的合成
  声明值 840 ms / 30000 ms；成功页为 `capture_ms`，含进程启动，因此不是纯 GPU 时间）。
- 每页成本分母是 `rendered_attempted`（ok + failed + timeout），每去重作品成本分母是去重后的不同作品数；
  去重让单作品成本高于单页成本（池化 1725.62 vs 1180.68 ms）。`cost.json` 是提交的核算文件，`report` 重算结果
  与之一致（`cost_digest = ce0bd37de6d8…`）。**零模型调用、零 token、零美元、零网络**；未做任何付费调用。

## 案例卡

完整生成版见 [`results/cases.md`](results/cases.md)（由 `render.py report --markdown` 确定性生成）。摘要：

| 案例 | 页面 | 要点 |
|---|---|---|
| 整页玻璃 | `fx-full-001` | `blur(18px) saturate(180%)`，alpha 0.18，裁剪后 100.0% 覆盖（元素框 1282×802）；真实像素 `blur_changed_fraction=0.9688`、`alpha_delta=79.95`、`backdrop_stddev=38.5`；抽样像素（320,200）=rgb(191,191,201)、(641,401)=rgb(188,232,111)、(961,601)=rgb(212,153,235) |
| 局部玻璃 | `fx-partial-001` | 仅 1280×72 导航栏（9.25% 覆盖）玻璃；`blur_changed=0.9688`、`alpha_delta=79.41`；抽样像素 (320,18)=rgb(255,176,80) 等 |
| 弹窗局部模糊 | `fx-modal-001` | 500×320 对话框（19.87% 覆盖）在 65% 黑遮罩上；`blur_changed=1.0`、`alpha_delta=171.64`；抽样像素 (527,332)=rgb(59,59,64)、(665,425)=rgb(86,106,75)、(802,517)=rgb(57,84,119) |
| 仅 CSS 未呈现 | `fx-css-004` | 玻璃元素被 z-index 10 不透明层 100% 覆盖：CSS 声明 blur(18px) 但 `blur_changed=0`、`alpha_delta=0` → `css_only_not_rendered` |
| 仅 CSS 未呈现 | `fx-css-005` | 背后是纯色底：`backdrop_stddev=0`、`blur_changed=0` → `css_only_not_rendered` |
| 同模板多域名 | `fx-tpl-001..005` | Tideway / Wavelane / Driftly / Coastora / Surfline 五个域名同一模板：DOM 骨架相同、`page_version` 不同；去重后 1 件 `work:fx-tpl-001` |
| 未命名群组成员 | `fx-grow-001` | p2 新产品实色 pastel 卡片：`not_glass`，无 blur、无 alpha、radius 32px（bucket 3）、三层阴影（bucket 3）→ `C-unnamed-4`（`name=null`） |

## 真实录制 vs 合成（输入版本）

| 部分 | 性质 |
|---|---|
| 39 页 fixture HTML、`pages.json`、采样概率、分周期/分来源分配 | **合成**（`synthetic: true`；无真实品牌/域名/个人/邮箱；无原始 URL） |
| 36 个渲染描述符 `fixture/descriptors/fx-*.json` | **真实 headless Chrome 录制一次**：`chrome-headless-shell`，`Google Chrome for Testing 149.0.7827.55`，`Darwin arm64`，headless new，1280×800@1x，2026-12-24T15:05:29Z；含真实计算样式、`elementsFromPoint` 类 DOM 层与真实截图像素核验（去 `backdrop-filter` 对比、alpha 置 1 对比、隐藏表面后背景亮度标准差）；每描述符 10–17 KB，无 PNG 提交 |
| `chrome_verification.json` | 上述真实录制的摘要（`evidence_digest = 5824951a2f4a…`） |
| 探针、解析器、去重、偏差、聚类、成本、测试、回放 | **确定性代码**（无浏览器、无网络、无模型、无墙钟） |
| `fx-fail-001`、`fx-timeout-001`、`fx-unauth-001` | 合成失败/超时/未授权记录（无描述符；`synthetic_outcome` 明示） |
| `results/` 全部数字 | 对合成语料 + 真实录制描述符离线计算的结果，**不是**任何真实网站总体或玻璃拟态真实普及率 |

**本机真实渲染验证了什么**：`capture_chrome.py` 实际启动本地 Chrome 147/149 无头模式截图并用标准库
PNG 解码抽样像素，确认：(1) `backdrop-filter: blur(...)` 的 CSS 声明在真实渲染中确实改变像素
（去掉后 `blur_changed_fraction` 0.90–1.00），而 `display:none`/`visibility:hidden`/被遮挡/背后纯色/不透明背景
时为 0；(2) alpha 背景把 alpha 置 1 后像素平均差 79–172，而纯色背景元素为 0；(3) 弹窗对话框覆盖 19.87% 且
在遮罩之上仍真实模糊；(4) 实色 pastel 卡片的 `blur_changed=0`、`alpha_delta=0`。离线探针的分类与这些真实像素
证据一致（36/36 页）。

**输入版本**（仓库内落盘的摘要字段统一取 sha256 前 16 位十六进制：足以标识，且不让仓库文本扫描的地址正则回溯变慢；`sampling_plan.json` 的 `plan_sha256` 与 T01 的 `protocol_sha256` 仍为完整 64 位）：

| 输入 | 值 |
|---|---|
| 冻结抽样计划 `sampling_plan.json` | `plan_sha256 = 5241441a7a59b9ab14ec2880346bf4ba58b9f051b15cec290c42138884d7572a` |
| T01 协议 | `protocol_sha256 = 57343a1d2343b70da94f2c8dccca1f6c1b45b54d9f3a970cf9b3c6af4d1be795`（只读引用） |
| T01 风格记录 | `styles/glassmorphism.json`、`styles/liquid-glass.json`（只读引用，未改） |
| fixture 清单 `fixture/pages.json` | `manifest_digest = 54b2d3758b118524` |
| 描述符采集 | `Google Chrome for Testing 149.0.7827.55`（chrome-headless-shell），`chrome_verification.json` `evidence_digest = 5824951a2f4a6eca` |
| 离线运行 | `run_digest = 678b1b34fac732a7`（p1 `efd485903d78bf69`，p2 `f0b4d13d92a6ba70`，集群 `b422a29bffcf1d48`，去重 `4916d358f10ca3f8`，偏差 `cbb8d66d7c17664c`，成本 `ce0bd37de6d8d223`） |

## 可复跑命令（离线，零网络）

```sh
python3 -B experiments/taste/render/tests/test_render.py
python3 -B experiments/taste/render/render.py plan
python3 -B experiments/taste/render/render.py probe --fixture fx-modal-001
python3 -B experiments/taste/render/render.py probe --fixture fx-css-004 --json
python3 -B experiments/taste/render/render.py run --period p1
python3 -B experiments/taste/render/render.py run --period p2
python3 -B experiments/taste/render/render.py dedup
python3 -B experiments/taste/render/render.py bias
python3 -B experiments/taste/render/render.py cluster
python3 -B experiments/taste/render/render.py report --markdown
sh experiments/taste/render/replay.sh
```

`sh experiments/taste/render/replay.sh` 末行可断言（两次运行逐文件字节一致，且与提交的 `results/` 一致）：

```text
taste-render-ok tests=36/36 pages=25 works=21 full=2 partial=6 modal=2 css_only=6 unnamed_clusters=4 bias=biased_upward
```

**联网与离线分开**：

- **离线（全部测试、`replay.sh`、`make verify`）**：只读 fixture HTML、JSON 描述符、`sampling_plan.json`；
  `render.py`/`probe.py`/`run.py` 等不导入 `urllib`/`socket`/`http`/`requests`（静态检查），测试
  `test_offline_path_never_invokes_a_browser` 在禁用 `subprocess.run` 与 `os.system` 的情况下跑完整流水线并得到
  相同 `run_digest`。
- **手动录制（不在测试/CI）**：`python3 -B experiments/taste/render/capture_chrome.py` 在配有本地 Chrome /
  Chrome for Testing / chrome-headless-shell 的机器上可重新记录 36 个描述符与 `chrome_verification.json`
  （仅加载本地 `file://` 合成页面，无网络请求；浏览器版本记录在描述符与 `chrome_verification.json` 中）。
  若重新录制，描述符与 `chrome_verification.json` 的摘要会变化，需提交新描述符并重跑 `render.py report --markdown`
  更新 `results/`；`replay.sh` 会断言 `results/` 与重算一致。
- `make verify`：`cargo test --test taste` 中追加的两个 Rust 测试用 `PYTHONDONTWRITEBYTECODE=1` 运行
  `tests/test_render.py` 与 `replay.sh`（不产生 `__pycache__`），断言测试摘要行、末行与必需测试名；无 `python3`
  时打印跳过信息。

## 限制

- **合成语料，不是总体**：39 页手工合成的 fixture（36 个已渲染页面，其中 6 页是固定面板的 p2 重渲染），
  不是任何真实网站总体的概率样本，也不是玻璃拟态的真实普及率或增长；所有比例只用于验证规则与反例。
- **描述符是录制快照**：36 个描述符由一台 Mac 上的一次 headless Chrome 149 录制（固定 1280×800@1x）；
  真实网站在不同视口/DPR/浏览器/支持的 `backdrop-filter` 差异只通过描述符里的 `supports_backdrop_filter`
  与固定设备剖面体现，本实验未抓取任何真实网站、未验证其他设备剖面。
- **探针是受控子集**：`css_subset.py` 只解析 fixture 用到的 CSS/DOM 子集（单 `<style>`、无媒体查询、简单选择器、
  px/vw/vh/% 长度、绝对定位几何）；遇到子集外输入会以 `unsupported_html` 拒绝而不是猜测。它用浏览器录制的
  计算样式与几何逐面核对（`parser_agreement`），不是通用浏览器引擎。
- **遮挡/层次是简化模型**：遮挡按“绘制顺序更高（z-index, 文档序）+ 不透明背景 + 覆盖 ≥ 95%”判定；层次按“自身
  背景层 + 更低绘制顺序的重叠可见元素数”计数；不是完整合成器（未处理 `clip-path`、`mix-blend-mode`、
  `transform`、滚动裁剪、`filter` 等）。语义透明但视觉上等效不透明的渐变等未建模。
- **阈值是预声明的启发式**：`blur_changed_min=0.25`、`alpha_delta_min=10.0`、`backdrop_stddev_min=3.0`、
  `occluded_fraction=0.95`、`full_page_coverage=0.60`、`modal_max_coverage=0.60`、偏差阈值 0.15、聚类
  `k=4`/`min_size_floor=3`/`min_share_gain=0.10` 均冻结在 `sampling_plan.json`，未用真实人工标签校准；它们是对
  合成 fixture 的可解释判据，换语料时应作为新版本计划重新声明。
- **样本量小，CI 宽**：随机对照池化仅 10 页（2 玻璃），bootstrap CI [0, 0.50]；触发偏差点估计 0.4429 的 CI 为
  [+0.0857, +0.7571]，p1 单期 CI 跨 0；p2 没有 CSS 触发页面故 `bias=unknown`。偏差标记只说明“触发样本率高估”
  这个方向，不给出精确总体率。
- **聚类是启发式且小样本**：k=4 为冻结常数；特征为 9 个 0–4 桶值、不做缩放；`C-unnamed-4` 的“增长”只有
  p1 2 件 / p2 4 件，属于线索（lead），不是统计显著的趋势结论；聚类标签 `C-unnamed-N` 仅在同一 `run_digest`
  下稳定，换语料或周期会重新编号。未做稳定性检验（不同 k / 种子 / 重采样）。
- **没有自动命名、没有真实命名**：所有群组 `name=null`、`status=pending_human_review`；README 与 `cases.md`
  中对 `C-unnamed-4` 的任何中文描述（「实色 pastel 卡片」）只是对其质心的说明，不是风格命名；命名只能由具名
  人工通过 `name_cluster` 完成（测试中仅为模拟）。
- **T01 桥接观测是合成的**：`t01_bridge.py` 输出的 9 条 `render_probe` 观测与来源记录带 `synthetic: true`、
  `authorization_scope: curated_only`，`event_at` 落在 2025-12（T01 探索窗口）只为通过冻结协议的时间切分校验；
  它们不是 2025 年的真实历史测量，也不代表任何总体。`render_probe` 不能证明全站占比、采用或用户偏好。
- **未做**：未联网采集任何真实站点、未做真实授权页面抓取、未调用模型、未做付费渲染服务成本比较、未改动
  T01–T05/T07–T11 任何文件、未改 Rust 产品代码与 CLI 语法、未接入 T07 趋势判定或 T13 进化循环。

## 对应 issue #146 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 按产品类别、地区、新旧站点分层；固定站点与轮换新样本分开；仅对获准页面按固定设备渲染，记录页面版本、失败与抽样概率 | `sampling_plan.json`、`sampling.py`、`page_record`（`url_digest`、`page_version`、`render_status`、`failure_reason`、`sampling_probability`）、`device` 1280×800@1x | `test_plan_sha256_matches_computed_digest`、`test_plan_strata_cover_category_region_and_site_age`、`test_fixed_panel_and_rotating_new_are_kept_separate`、`test_unauthorized_pages_are_skipped_and_counted_never_rendered`、`test_failures_stay_in_the_denominator_never_dropped`、`test_fixture_manifest_digest_and_page_versions` |
| 用透明度、模糊、背景层次、覆盖范围区分局部与整页；未呈现的 CSS 声明不算 | `probe.py`、`css_subset.py`、`classification.rules` | `test_every_fixture_classifies_as_expected_with_parser_agreement`、`test_four_signals_present_on_every_surface`、`test_full_page_vs_partial_split_by_coverage`、`test_not_glass_pages_have_no_glass_rendered`、`test_rendered_effect_requires_pixel_evidence_not_css_declaration` |
| 保留随机对照样本校验触发偏差 | `bias.py`、`random_control` 抽样设计、阈值 0.15、bootstrap CI | `test_trigger_bias_flag_when_triggered_rate_far_above_random`、`test_p1_trigger_bias_and_p2_insufficient_is_unknown_not_zero`、`test_constructed_extreme_trigger_bias_and_threshold`、`test_failed_and_skipped_pages_do_not_enter_bias_rates` |
| 向量聚类发现增长群组，人工复核后才命名；未命名群组可暂存 | `cluster.py`、`feature_definition`、`name_cluster`、`pending_human_review` | `test_cluster_growth_detected_and_cluster_names_stay_null`、`test_glassmorphism_style_is_matched_separately_from_the_unnamed_group`、`test_name_cluster_requires_an_explicit_human_reviewer`、`test_cluster_algorithm_is_deterministic_and_validates` |
| 误判矩阵、模板去重前后结果、视觉调用成本和案例 | 本 README 误判矩阵 / 去重表 / 成本表、`results/report.json`、`results/cases.md`、`cost.json` | `test_dedup_before_and_after_numbers`、`test_dedup_key_ignores_brand_text_and_keeps_distinct_layouts_apart`、`test_cost_accounting_has_zero_model_calls_and_render_calls`、`test_t01_source_and_snapshot_validate_with_taste_py` |
| 仅 CSS 声明但未呈现、弹窗局部模糊、同模板多域名均有反例 | 6 个 `css_only` 页面、`fx-modal-001/002`、`fx-tpl-001..005` | `test_counterexample_a_css_only_not_rendered_six_subcases`、`test_counterexample_b_modal_local_glass_is_not_full_page`、`test_counterexample_c_same_template_multi_domain_collapses_to_one_work` |
| 附可复跑命令、输入版本、结果与限制；联网与离线分开；仓库改动通过 make verify | 本 README、`replay.sh`、`render.py`、`capture_chrome.py`（手动）、`rust/tests/taste.rs` | `test_assertable_last_line_matches_committed_report`、`test_two_runs_are_identical_across_hash_seeds`、`test_no_network_imports_or_calls_in_offline_modules`、`test_offline_path_never_invokes_a_browser`、`test_private_data_scan_passes_and_no_raw_urls`、`test_descriptors_are_recorded_with_browser_version_and_digest`、`test_committed_results_match_a_fresh_report`、`test_no_pycache_is_committed`、`cargo test --test taste --test docs`、CI 的 `make verify` |
