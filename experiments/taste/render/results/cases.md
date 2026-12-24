# T06 案例卡（cases.md）

由 `render.py report --markdown` 从合成 fixture 与收录的渲染描述符确定性地生成；像素样本来自 
`chrome_verification.json`（本地 headless Chrome 录制），不是真实网站。

## 整页玻璃（全视口玻璃面） — `fx-full-001`

- 类别/地区/站点年龄：`portfolio` / `us` / `old`；样本类型：`fixed_panel`（fixed_panel）；页面版本 `763530929f0735f3`
- 页面分类：**`full_page_glass`**（glassmorphism_rendered=True，parser_agreement=True）
- 面 `surface`：CSS `backdrop-filter: blur(18px) saturate(180%)`，alpha=0.18，layers=1，border=True，saturate=True；渲染 blur_visible=True，alpha_visible=True，layered=True，coverage=1.0，blur_changed=0.9688，alpha_delta=79.95，backdrop_stddev=38.5；原因 `blur_rendered_and_translucent_over_content,coverage_at_least_60pct`

## 局部玻璃（仅导航栏） — `fx-partial-001`

- 类别/地区/站点年龄：`booking_travel` / `global` / `old`；样本类型：`fixed_panel`（fixed_panel）；页面版本 `1cf20d2a25b3fb4e`
- 页面分类：**`partial_glass`**（glassmorphism_rendered=True，parser_agreement=True）
- 面 `nav`：CSS `backdrop-filter: blur(18px) saturate(180%)`，alpha=0.18，layers=1，border=True，saturate=True；渲染 blur_visible=True，alpha_visible=True，layered=True，coverage=0.0925，blur_changed=0.9688，alpha_delta=79.41，backdrop_stddev=33.58；原因 `blur_rendered_and_translucent_over_content,local_surface_below_60pct_coverage`

## 弹窗局部模糊（遮罩上的对话框） — `fx-modal-001`

- 类别/地区/站点年龄：`saas_dashboard` / `us` / `old`；样本类型：`fixed_panel`（fixed_panel）；页面版本 `46be575ac1e65929`
- 页面分类：**`modal_local_glass`**（glassmorphism_rendered=True，parser_agreement=True）
- 面 `dialog`：CSS `backdrop-filter: blur(20px) saturate(160%)`，alpha=0.16，layers=1，border=True，saturate=True；渲染 blur_visible=True，alpha_visible=True，layered=True，coverage=0.1987，blur_changed=1.0，alpha_delta=171.64，backdrop_stddev=22.58；原因 `blur_rendered_and_translucent_over_content,modal_dialog_small_coverage`

## 仅 CSS 声明但未呈现（被不透明层完全遮挡） — `fx-css-004`

- 类别/地区/站点年龄：`saas_dashboard` / `cn` / `new`；样本类型：`rotating_new`（triggered_css）；页面版本 `97ef1a4db3ad736d`
- 页面分类：**`css_only_not_rendered`**（glassmorphism_rendered=False，parser_agreement=True）
- 面 `ghost`：CSS `backdrop-filter: blur(18px) saturate(180%)`，alpha=0.18，layers=1，border=True，saturate=True；渲染 blur_visible=False，alpha_visible=False，layered=False，coverage=0.1481，blur_changed=0.0，alpha_delta=0.0，backdrop_stddev=0.0；原因 `occluded_by_opaque_overlay,occluded_by:cover`

## 仅 CSS 声明但未呈现（背后无可模糊内容） — `fx-css-005`

- 类别/地区/站点年龄：`docs` / `us` / `new`；样本类型：`fixed_panel`（fixed_panel）；页面版本 `2c83ad5205478165`
- 页面分类：**`css_only_not_rendered`**（glassmorphism_rendered=False，parser_agreement=True）
- 面 `surface`：CSS `backdrop-filter: blur(18px) saturate(180%)`，alpha=0.18，layers=1，border=True，saturate=True；渲染 blur_visible=False，alpha_visible=False，layered=True，coverage=0.3618，blur_changed=0.0，alpha_delta=7.76，backdrop_stddev=0.0；原因 `no_visible_content_behind,translucency_not_visible`

## 同模板多域名（去重前 5 页 → 去重后 1 件作品） — `fx-tpl-001`

- 类别/地区/站点年龄：`booking_travel` / `global` / `old`；样本类型：`rotating_new`（triggered_css）；页面版本 `169ee13cadc12db0`
- 页面分类：**`partial_glass`**（glassmorphism_rendered=True，parser_agreement=True）
- 面 `nav`：CSS `backdrop-filter: blur(18px) saturate(180%)`，alpha=0.18，layers=1，border=True，saturate=True；渲染 blur_visible=True，alpha_visible=True，layered=True，coverage=0.0825，blur_changed=0.9792，alpha_delta=79.49，backdrop_stddev=28.43；原因 `blur_rendered_and_translucent_over_content,local_surface_below_60pct_coverage`
- 面 `hero`：CSS `backdrop-filter: blur(20px) saturate(160%)`，alpha=0.16，layers=1，border=True，saturate=True；渲染 blur_visible=True，alpha_visible=True，layered=True，coverage=0.2204，blur_changed=0.8958，alpha_delta=91.67，backdrop_stddev=51.53；原因 `blur_rendered_and_translucent_over_content,local_surface_below_60pct_coverage`
- 面 `side`：CSS `backdrop-filter: blur(20px) saturate(160%)`，alpha=0.16，layers=1，border=True，saturate=True；渲染 blur_visible=True，alpha_visible=True，layered=True，coverage=0.1554，blur_changed=1.0，alpha_delta=75.06，backdrop_stddev=28.86；原因 `blur_rendered_and_translucent_over_content,local_surface_below_60pct_coverage`

## 未命名增长群组 C-unnamed-4 的成员（实色 pastel 卡片） — `fx-grow-001`

- 类别/地区/站点年龄：`ecommerce` / `us` / `new`；样本类型：`rotating_new`（random_control）；页面版本 `c564447414ef2dbd`
- 页面分类：**`not_glass`**（glassmorphism_rendered=False，parser_agreement=True）
- 面 `p1`：CSS `backdrop-filter: none`，alpha=1.0，layers=1，border=False，saturate=False；渲染 blur_visible=False，alpha_visible=False，layered=True，coverage=0.0979，blur_changed=0.0，alpha_delta=0.0，backdrop_stddev=50.25；原因 `no_glass_css_declared`
- 面 `p2`：CSS `backdrop-filter: none`，alpha=1.0，layers=1，border=False，saturate=False；渲染 blur_visible=False，alpha_visible=False，layered=True，coverage=0.0979，blur_changed=0.0，alpha_delta=0.0，backdrop_stddev=69.28；原因 `no_glass_css_declared`
- 面 `p3`：CSS `backdrop-filter: none`，alpha=1.0，layers=1，border=False，saturate=False；渲染 blur_visible=False，alpha_visible=False，layered=True，coverage=0.0979，blur_changed=0.0，alpha_delta=0.0，backdrop_stddev=25.14；原因 `no_glass_css_declared`
- 面 `p4`：CSS `backdrop-filter: none`，alpha=1.0，layers=1，border=False，saturate=False；渲染 blur_visible=False，alpha_visible=False，layered=True，coverage=0.0979，blur_changed=0.0，alpha_delta=0.0，backdrop_stddev=49.0；原因 `no_glass_css_declared`
- 面 `p5`：CSS `backdrop-filter: none`，alpha=1.0，layers=1，border=False，saturate=False；渲染 blur_visible=False，alpha_visible=False，layered=True，coverage=0.0979，blur_changed=0.0，alpha_delta=0.0，backdrop_stddev=38.36；原因 `no_glass_css_declared`

