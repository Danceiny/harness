# SELL-02 · 用第二家公司试算组织配置成本、同等质量对照与客户回本区间（issue #33）

Issue [#33](https://github.com/Danceiny/harness/issues/33)（路线图 #14，前置 #30、#32 已合入）。
本目录是一次**离线、可回放、只用合成数据**的试算：用第二家公司（[ORG-01](../org-01/README.md) 的虚构客户服务公司
Pinecone Desk）的部署视角，拆分四类成本；沿 [RSI-012](../rsi-012/README.md) / [ORG-03](../org-03/README.md) 两家
虚构公司 A=Helioscope Press（发布需第二席位审批）与 B=Bramble Hollow（owner 直接发布）的相反规则，做「手工配置 vs
复用机制」的同等质量对照；按 5 / 20 / 100 个任务给出回本区间（含**无法回本**的情况）；产出客户可核验的资产清单
与试点验收表。**不发布、不联系客户、不启用遥测、不花钱；全部数字来自仓库内已有合成实验，逐条绑定到上游文件并在
`validate` 时重新回读。**

**结论先行**：合成试算里**没有一致的证据表明第二次部署更便宜**——只看成功那次模型调用，第二家公司的 Org Pack 草案
$3.0385 比第一家 harness-rd 的 $2.3274 贵 30.5%（转数 25 vs 50、审阅修改 3 行 vs 5 行更少）；把各自失败尝试也算上，
第二家反而更便宜（$6.0721 vs $6.7172），因为第一家经历了两次失败调用（一次调试探针 $1.3043 + 一次 schema 输出流程
$3.0855）。人工审阅分钟从未计过。**复用机制在同等质量下省人工（估计）**：A 的审批规则用手写
检查 vs 通用检查 + 本地策略，两者都是漏审 **0/8**、误拦 **0/5**（同等质量）；估计 owner 分钟 **1.0 → 0.0**，
接入**不需 owner 审批**（0 次）；代价是多 1 个文件（4 vs 3）和 11 字段的本地策略。**检查耗时不算收益**：记录里的
196.91 ms → 49.35 ms（-74.94%）是单次运行的墙钟样本、随负载变化，2026-12-24 复测方向相反（手写检查更快，见 §2 复核注）。B（无审批规则）复用是空操作，**没有收益**（手抄 A 的检查会误拦 7/7 合法发布），与 #32 的 `keep_a_local`
决定一致。**回本只在「并行 lane 省下的等待 × 时薪 ≥ 每次模型费」时发生**：8 个场景里 5 个可回本（低投入 **0.17–1.75 次**、高投入 **0.32–3.26 次
合格交付**，取整为第 1–4 次），**3 个永远无法回本**——单 lane 无等待（省 0 分钟）、低时薪（$0.50/分钟）撞上撞上限的
模型费（$3.0606 > 均值 5.06 分钟 × $0.50 = $2.53），此时每次交付净亏。全部为**合成数据**：市场验证保持待办
（`market_validation.todo=true`），不把试算当购买。

## 目录

| 路径 | 内容 |
|---|---|
| [inputs/sources.json](inputs/sources.json) | 版本化来源绑定（`harness.sell.sources/v1`）：**344 条**上游实测事实，每条带文件路径与读取方式（JSON Pointer、TOML Pointer、正则、文件统计、目录计数），`sell02.py validate` 逐条重新回读上游文件，任何一条不一致即拒绝 |
| [inputs/cost-model.json](inputs/cost-model.json) | 成本模型（`harness.sell.cost-model/v1`）：四类成本 **37 项**，每项带假设标签（measured / estimated / assumption / unknown）、来源与区间；**7 项未知** 为 `null`（不是 0） |
| [inputs/comparison.json](inputs/comparison.json) | 同等质量对照（`harness.sell.comparison/v1`）：两家公司 × 手工/复用/原始共 6 条臂、对照口径、首次合格交付成本、新增审批负担 |
| [inputs/payback.json](inputs/payback.json) | 回本参数与场景（`harness.sell.payback/v1`）：结算公式、一次性投入、等待节省（RSI-006 实测）、模型费（RSI-000 实测）、时薪假设 A1、8 个场景与 8 条假设 A1–A8 |
| [inputs/assets.json](inputs/assets.json) | 资产清单与试点验收表（`harness.sell.assets/v1`）：**11 项**可带走资产、任务包不携带的 10 项（与产品常量 `harness::bundle::NOT_CARRIED` 对齐）、停服清单、**12 行**试点验收表、**12 条**仍需真实客户验证的假设 V1–V12 |
| [sell02.py](sell02.py) | 标准库脚本：`validate`（回读上游 + 校验四份输入）、`report`（写 `results/report.json` + `report.md`，末行 `sell02-report-ok …`）、`payback`（打印回本网格）；退出码 0 正常、1 拒绝、2 不可读 |
| [build_sources.py](build_sources.py) | 确定性生成 `inputs/sources.json`（`--out` 可另存比对） |
| [test_sell02.py](test_sell02.py) | **23 条**测试：来源回读与篡改、四类拆分、未知不为 0、对照口径一致、回本公式与边界（含无法回本）、任务量梯度、资产字段、任务包不携带清单、合成标注、报告确定性、CLI 退出码 |
| [replay_sell02.sh](replay_sell02.sh) | 一键重放：重新生成来源并逐字节比对 → `validate` → 重算报告并逐字节比对 → 跑 23 条测试；末行 `sell02-replay-ok …` |
| [results/report.json](results/report.json) · [results/report.md](results/report.md) | 一次真实运行的计算结果（`harness.sell.second-deployment/v1`）；两次运行逐字节相同 |
| [results/evidence/](results/evidence/) | `harness prove` 证据元数据副本（临时 `HARNESS_HOME`） |
| [../../rust/tests/sell02.rs](../../rust/tests/sell02.rs) | Rust 集成测试（3 条）：23 条 Python 测试、离线重放、提交的报告不变量（并把 `not_carried_by_task_bundle` 与 `harness::bundle::NOT_CARRIED` 比对） |

## 1. 四类成本（第二家公司的部署视角）

口径：客户成本 = 客户自己花的钱（配置 + 模型 + 维护），**不是厂商报价**（A7；SELL-01 定价全部未定价）。每项带标签：
`measured` 来自上游实测；`estimated` 来自上游脚本化演练的估计（`measured=false`）；`assumption` 是本实验显式写下的假设；
`unknown` 未知，值为 `null`、区间为 `null`，**绝不填 0**。

| 类别 | 项数 | 实测 | 估计 | 假设 | 未知 | 计入美元区间 | 未知项 |
|---|---|---|---|---|---|---|---|
| 一次性配置 one-time setup | 15 | 9 | 3 | 1 | 2 | **$3.4915 – $6.5251** | 草案审阅人工分钟、第二家公司样例任务费用 |
| 持续管理 ongoing management | 7 | 5 | 1 | 0 | 1 | —（无美元项） | 客户真实任务每次合格交付的人工分钟（M3 未测） |
| 模型费用 model spend | 7 | 5 | 0 | 0 | 2 | **$0.1760 – $3.0606** / 任务 | 超时被杀那次的费用（无记录）、第二家公司真实任务费用 |
| 客户专属资产 customer-specific assets | 8 | 6 | 0 | 0 | 2 | —（无美元项） | 每月维护人工分钟与模型费用 |

要点（每条都能在 `inputs/cost-model.json` 里按 id 找到值与来源）：

- **一次性配置**：第二家公司 Org Pack 草案模型调用 **$3.0385**（25 turns、437.5 s），加上那次撞上限的失败尝试
  **$3.0336** 得区间上限 **$6.0721**；草案人工审阅只记录了 **3 行修改**（补 bindings、改 `site.project.toml`），
  **没有分钟数** → unknown。复用机制接入需 **4 个文件**、本地策略在需要审批时 **9 个字段**（实测）、不需要审批时 **2 个字段**，
  agent 估计 **0.5 分钟**、owner **0 分钟**（`measured=false`）；#28 样例任务 **$0.4531、首次可用 42.8 s、1 次人工修改**
  （第二家公司的样例任务未跑 → unknown，回本模型按 A4 假设沿用该费用）。
- **模型费用**：RSI-000 一次成功盲测 **$0.1760**、撞 $3.00 上限的失败 **$3.0606**、超时被杀那次**无费用记录**（unknown）。
  单个任务的模型费区间就是 **$0.1760 – $3.0606**。
- **持续管理**：规则生效后每次发布 **0 个 owner 动作**（`estimated`）；B 的额外审批 **0**（实测）；复用检查中位耗时
  **A 49.35 ms / B 43.56 ms**，手写检查 **A 196.91 ms / B 11.93 ms**（记录运行里的单次墙钟样本，随负载变化，不是结论；
  2026-12-24 复测见 §2 复核注）。
- **客户专属资产**：第二家公司 Org Pack **25 个文件、42,512 字节**、2 个 custom domain 各 **5 个 binding**、**9 个待答问题**；
  本地策略字段 **3（B）– 11（A）**；规则产物 **5 项**；停服时可导出的资产包 **30 个文件**（EKB 快照 4、Org Pack candidate 24、
  correction.json 1、PR 草案 1）。

一句话：**未知项 7 个全部为 `null`**，包括最关键的「人工分钟」——上游没有人计过时。

## 2. 同等质量对照：手工配置 vs 复用机制（A、B 两套相反审批规则）

口径（`inputs/comparison.json` 的 `caliber`）：

- **同等质量** = 同一组织下，复用臂在**两个质量轴**上都与手写臂相同：漏审（非法发布被放行）与误拦（合法发布被拦下），
  都在同一组冻结的合成用例 + 一次真实发布上计。A：漏审 **0/8**、误拦 **0/5**（两者相同）→ 同等质量。
  B：B 本来就不需要审批；唯一的手写产物是「把 A 的硬编码检查抄给 B」，会误拦 **7/7** → 复用（空操作）与「什么都不做」
  相同、**不优于手写抄写**；#32 决定 `keep_a_local`，撤回候选并回滚 B。
- **手工**：一次组织专属的手写检查（A：ORG-03 的 61 行 `review-check.sh` + 门禁 publish + 1 条项目 DoD 项）。
- **复用**：通用检查器 `approval-gap.py`（173 行）+ 各组织自己的本地策略 JSON（A 11 字段、B 3 字段）+ publish + 1 条 DoD 项。
- **人工分钟**：上游脚本化演练按动作估计（`measured=false`），没有人被计时。
- **首次合格交付**：让首个交付通过站点门禁并闭合的成本（Org Pack 草案模型费 + 样例任务 + 规则接入人工分钟）。

| 公司 | 臂 | 检查中位 (ms，单次运行墙钟样本，非结论) | owner 分钟（估计） | 漏审 | 误拦 | 配置文件数 | 备注 |
|---|---|---|---|---|---|---|---|
| A | original | 0.00 | 0.0 | 8/8 | 0/4 | 0 | 不检查，漏审全部 8 条 |
| A | **manual** | 196.91 | **1.0** | **0/8** | **0/5** | 3 | ORG-03 手写检查，来自 owner 的纠正 |
| A | **reuse** | **49.35** | **0.0** | **0/8** | **0/5** | 4 | 通用检查 + A 的 11 字段策略；同等质量 |
| B | original | 0.00 | 0.0 | 0/0 | 0/7 | 0 | owner 直接发布（B 自己的规则） |
| B | manual_copy_a | 11.93 | 0.0 | 0/0 | **7/7** | 3 | 把 A 的硬编码检查抄给 B → 误拦全部合法发布 |
| B | reuse | 43.56 | 0.5 | 0/0 | 0/7 | 4 | 空操作；0.5 分钟是演练里批准回滚的动作 |

> **复核注（2026-12-24，main ec499cd，harness 0.2.8）：检查耗时不是复用的收益。** 「检查中位」是 #32 那一次记录运行里，
> 每个合成用例各启动一次检查进程的墙钟中位（A 11 个、B 6 个用例）：每条臂只有一个样本，随机器负载变化，不是重复测量。
> 复测方向相反：当天新跑一次 RSI-012，A 手写 41.43 ms、复用 137.65 ms（修复 RSI-012 夹具后再跑：11.57 ms 对 48.55 ms）；把 A 的 11 个用例各重跑 5 次，低负载下 10.13 ms
> 对 60.91 ms，负载均值约 5.5 时 35.86 ms 对 111.36 ms。手写的 sh 检查比 Python 检查器启动更快。表中 196.91 / 49.35 ms
> 与 `check_ms_reduction_pct` 74.94 保留为记录值（`sell02.py validate` 仍逐条回读 RSI-012 的记录报告），在
> `inputs/comparison.json` 的 `caliber.check_ms_note` 与成本项 `note` 里注明；结论、`verdict` 和报告标题不再把它算作节省。
> 回本模型不使用检查耗时，回本数字不变。

- **首次合格交付成本**（第二家公司）：**$3.4915 – $6.5251**（Org Pack 草案 $3.0385 + 假设的样例任务 $0.4531；上限再加
  一次撞上限的失败尝试 $3.0336）。规则接入另加 1.0 估计 owner 分钟（手工）或 0.0（复用）。**不含**：草案审阅分钟（unknown）、
  被杀那次挂起运行的费用（unknown）、样例任务人工分钟（unknown）。
- **合格交付的闭合**：#32 的 live 运行里 A 的检查臂没有闭合（`closed=false`，因为夹具里遗留的未审 `1.5.0` 让全量扫描失败，
  且 A 的 home 有未分拣的纠正消息）；真正闭合的合格交付记录在 ORG-03 的重跑 A（1.6.0，**reviewed 后 publish exit 0、
  done exit 0、closed=true**）。SELL-02 引用 ORG-03 的这个数字并写明。（2026-12-24 起 RSI-012 的试点在 A 的站点里补上
  ORG-03 对 1.5.0 的事后二审，新跑的 reviewed 运行会闭合；SELL-02 绑定的仍是之前的记录报告。）
- **新增审批负担**：接入是收紧 → **0 次 owner 审批**（立即生效，0 分钟）；放宽或撤回 → **1 次 owner 审批**
  （上限 0.5 估计分钟）；B 每次发布的额外 owner 审批 **0**；A 每次发布要第二席位审阅 1 次（公司原有规则，不是机制新增）。
- **对照口径一致性**：每条臂都记录同一组质量轴（漏审、误拦，各带分母）、同一单位的人工分钟（估计）、同一 tokens 口径
  （脚本化检查 0 tokens 实测，不是未知）；`validate` 拒绝任何把 A 的复用臂改得与手写臂质量不同、把 `measured` 改成 true、
  或把 tokens 改成非 0 的输入。

**第二家公司是否更省力**：**没有一致证据**——成功那次调用第二家 $3.0385 比第一家 $2.3274 高 30.5%，但转数 25 vs 50、
审阅修改 3 行 vs 5 行更少；含各自失败尝试则第二家 $6.0721 低于第一家 $6.7172（第一家有两次失败调用）。审阅与样例任务的
人工分钟从未计过。`second_cheaper=false`（没有一致证据），这是 V10 待验证假设。

## 3. 回本区间（5 / 20 / 100 个任务）

公式（`inputs/payback.json` 的 `formula`）：

- 每次交付的价值 = 省下的等待分钟 × 时薪（$/分钟）
- 每次交付净收益 = 价值 − 模型费
- 回本次数 = 一次性投入 ÷ 净收益（净收益 ≤ 0 → **永不回本**）
- 临界等待分钟 = 模型费 ÷ 时薪（省下的等待低于它，每次交付就是亏的）

输入（全部有来源）：一次性投入 **$3.4915 – $6.5251**（A5）；等待节省取 RSI-006 全量门禁实测的「串行 − 并发」：
**最小 0.0、中位 4.892、均值 5.060、最大 10.299 分钟**（n=3 次重复、每条件 6 条合格交付，14 核 macOS）；模型费
**$0.1760（成功）或 $3.0606（撞上限）**（RSI-000）；时薪假设 A1 三个点 **$0.50 / $1.00 / $2.00 每分钟**（$30 / $60 / $120 每小时）。

| 场景 | 省等待 (min) | 时薪 ($/min) | 模型费 ($) | 每次净收益 ($) | 回本次数（分数，低..高投入） | 首个整数次 | @5 | @20 | @100 |
|---|---|---|---|---|---|---|---|---|---|
| s1_base | 5.060 | 1.00 | 0.1760 | 4.8840 | 0.71 – 1.34 | 1 – 2 | pays_back | pays_back | pays_back |
| s2_base_capped_model | 5.060 | 1.00 | 3.0606 | 1.9994 | 1.75 – 3.26 | 2 – 4 | pays_back | pays_back | pays_back |
| s3_conservative_rate | 5.060 | 0.50 | 0.1760 | 2.3540 | 1.48 – 2.77 | 2 – 3 | pays_back | pays_back | pays_back |
| s4_optimistic_max | 10.299 | 2.00 | 0.1760 | 20.4220 | 0.17 – 0.32 | 1 | pays_back | pays_back | pays_back |
| s8_only_max_wait_low_rate_capped | 10.299 | 0.50 | 3.0606 | 2.0889 | 1.67 – 3.12 | 2 – 4 | pays_back | pays_back | pays_back |
| **s5_never_single_lane** | 0.000 | 1.00 | 0.1760 | **-0.1760** | **never**（单 lane 无等待） | never | never | never | never |
| **s6_never_low_rate_capped_model** | 5.060 | 0.50 | 3.0606 | **-0.5306** | **never**（$2.53 < $3.06） | never | never | never | never |
| **s7_never_median_wait_low_rate_capped** | 4.892 | 0.50 | 3.0606 | **-0.6146** | **never**（$2.45 < $3.06） | never | never | never | never |

- **可回本**：5 个场景，回本点 **0.17 – 1.75 次合格交付**（低投入）/ **0.32 – 3.26 次**（高投入）——最乐观 1 次交付即回本
  （s4），最常见的 base 场景 **1–2 次**（s1），最保守的可回本场景是「$1/分钟 + 每次撞模型上限」**2–4 次**（s2）。
  到 5 / 20 / 100 个任务时，可回本场景的累计净收益（低投入）分别是 **$6.51–$98.62 / $36.50–$404.95 / $196.45–$2,038.71**（最少者是 s2：$1/分钟 + 每次撞模型上限）。
- **无法回本**：3 个场景。s5 是**单 lane 客户**：没有并行就没有等待可省（saved=0），模型费仍 > 0，**永远不回本**；
  s6/s7 是**低时薪 + 每次都是撞上限的模型失败**：$0.50/分钟下临界等待是 **6.121 分钟**，高于均值 5.060 与中位 4.892，
  每次交付净亏 $0.53–$0.61，做得越多亏得越多。
- **边界**：临界等待 = 模型费 ÷ 时薪。$1/分钟：成功 $0.176 → **0.176 分钟**、撞上限 $3.0606 → **3.061 分钟**；
  $0.50/分钟：撞上限 → **6.121 分钟**（介于均值 5.06 与最大 10.30 之间）；$2/分钟：撞上限 → **1.530 分钟**。
  也就是说：**只要客户有两路并行且省下的等待 ≥ 3.1 分钟（$1/分钟）就回本；单 lane 永远不回本；低时薪时只有接近最大等待（≥ 6.12 分钟）才回本。**
- **假设**（每条都写了证伪条件，`inputs/payback.json` 的 `assumptions`）：
  - **A1** 时薪 $0.50/$1.00/$2.00 每分钟——假设，SELL-01 定价未定价、无实测。
  - **A2** 省下的等待取自 RSI-006（均值 5.060、0–10.30 分钟）——实测输入 + 范围假设（把本仓一次 14 核 macOS 的
    `make verify` 套到客户，假设两路并行且门禁时长相近）。
  - **A3** 每次模型费 $0.1760 或 $3.0606——实测输入 + 范围假设（RSI-000 一个小修复、一个模型）。
  - **A4** 第二家公司的样例任务费用沿用 harness-rd 的 $0.4531——假设（没在第二家公司跑过）。
  - **A5** 一次性投入 = 草案 $3.0385（含失败尝试 $6.0721）+ 样例 $0.4531——假设（审阅分钟与被杀那次费用未知）。
  - **A6** 自托管月维护费 $0、维护人工分钟 unknown——假设。
  - **A7** 模型里没有厂商报价，客户成本 = 客户花费——假设。
  - **A8** 5 / 20 / 100 个任务直线累计、每次省同样等待——假设（示意梯度）。

## 4. 客户可核验的资产清单与试点验收表

### 4.1 停止服务后可带走什么

每一项都写了：放在哪、归属谁、怎么带走、要核对的字段、由哪条上游事实佐证（见 `inputs/assets.json` 的 `take_away_assets`）。

| 资产 | 带走方式 | 存在哪里 | 要核对的字段 |
|---|---|---|---|
| 客户 Org Pack（客户自己的 pack 仓库） | `copy_the_directory` | 客户自己的 org pack git 仓库（`manifest.toml` 在根） | `[org].id`；packs id/kind/path；custom domain 的 `bindings/`（每个 5–9 个文件）；`seats.json`；`open-questions.md`；`approval.json`；`site.project.toml` |
| 本地策略 JSON（规则即数据） | `copy_the_file` | 客户站点仓库 `scripts/policy.json` | `schema`、`requires_approval`；需要审批时的 6 个字段 |
| 规则记录（owner、scope、version、revoke） | `copy_the_file` | 客户站点仓库 `.harness/rules/<rule-id>.json` | `id`、`owner`、`scope`、`version`、`revoke` |
| 回归检查脚本 | `copy_the_directory` | `scripts/review-check.sh` 或 `scripts/approval-gap.py` + `scripts/publish.sh` | 检查用例或策略文件；门禁调用；退出码 0/1 |
| 项目契约（门禁与 DoD 项） | `copy_the_file` | 客户站点仓库 `.harness/project.toml` | `[gates].verify`；`[[dod.item]]` 的 id/text/run；`[packs].remote/rev` |
| 任务记录（可移植任务包） | `export_with_command` | `harness task export <id> --out <file>` 写到哪里就在哪里 | `schema`、`task_id`、`not_carried`、`task`、`handoff`、`asks`、`evidence[].files[].sha256` 与 size |
| 证据记录（命令、退出码、提交、完整输出） | `export_with_command` | 工程师主目录 `evidence/<project>/<day>/<E-id>/`，被任务引用时进任务包 | `id`、`exit_code`、`head`、`command`、`duration_s`、`artifacts` |
| 关闭任务导出包（EKB 快照 + Org Pack candidate + correction + PR 草案） | `copy_the_directory` | 导出目录（可选 `[archive]` 命令写的关闭快照） | 4 个 EKB 快照、24 个 candidate 文件、1 个 correction、1 个 PR 草案；sentinel 命中 0 |
| 工程师记忆与教训 | `not_carried_by_bundle` | 工程师主目录 `memory/<name>.md`、`lessons.jsonl` | 记忆文件 front matter；lessons 行 |
| 收件箱、日志、会话记录 | `not_carried_by_bundle` | 工程师主目录 `inbox/inbox.jsonl`、`journal/<YYYY-MM>.jsonl`、`sessions/` | 三个路径存在且可读 |
| harness 二进制与通用 playbook | `copy_the_directory` | 客户自己安装的 `bin/harness` | 许可证（MIT）、版本 |

**任务包不携带什么**（与产品常量 `harness::bundle::NOT_CARRIED` 逐一核对，共 10 项）：leases、授权请求与授权、焦点指针、
其他任务、记忆与教训、收件箱消息、日志、证据产物与会话记录、微变更账本与 EKB 发布记录、工程师身份与策略。
这 10 项**不是丢了**——它们是客户工程师主目录里的本地文件（或过期即无内容的运行时状态），停服前从主目录复制即可
（`not_carried_by_task_bundle` 每项都写了 `where_it_actually_lives` 与 `can_customer_take_it`）。

**停服清单**（`stop_service`）：会停的——harness 钩子与二进制（`install.sh --uninstall`）、站点门禁与 DoD 项的求值
（命令还在 `.harness/project.toml` 里）、无遥测可关（从未开启）；留在客户手里的——Org Pack 仓库、站点仓库（含
`.harness/`、`scripts/`、`.harness/rules/`）、每个任务的可移植任务包、证据记录、关闭任务导出包、工程师主目录的
记忆/教训/收件箱/日志/会话；不退还的——运行时 leases（过期即空）、焦点指针（只是一个指针）。

### 4.2 试点验收表（12 行，`inputs/assets.json` 的 `pilot_acceptance_table`）

| # | 验收项 | 客户核验什么 | 通过条件 | 当前状态 |
|---|---|---|---|---|
| P1 | Org Pack 交付且有效 | 通过 MECE 规则校验、写明公司自己的席位与待答问题 | 校验器 exit 0 | `passed_synthetic` |
| P2 | 本地策略与书面规则一致 | `requires_approval` true（9 字段）还是 false（2 字段），字段值与规则文本一致 | 策略 JSON 合法 + 人确认与规则一致 | `passed_synthetic` |
| P3 | 检查抓违规、不拦合法 | 漏审 = 0、误拦 = 0 | missed=0 且 false_blocks=0 | `passed_synthetic` |
| P4 | 首次合格交付 | 一个真实任务过门禁与 DoD 并闭合（A 类规则要带审阅） | `dod check done=true` 且 `done exit 0` | `passed_synthetic` |
| P5 | 任务导出/导入往返 | 导出的任务包导入新 home，SHA-256 全部一致 | 导入 exit 0；改摘要被拒 | `passed_synthetic` |
| P6 | 可带走资产逐项核对 | 清单里每项在停服后都在且可读 | 全部复制或确认非客户专属 | `passed_synthetic` |
| P7 | 跨组织隔离 | 同机另一组织读不到本组织的 worker 记录、证据、团队看板 | 读取被拒、看板脱敏 | `passed_synthetic` |
| P8 | 停服演练 | 停掉 harness 后客户仍持有清单里的资产、没有数据滞留 | 每条「留在客户手里」都还在 | `not_tested` |
| P9 | 人工分钟实测 | 给试点的人工步骤计时 | 记录 `measured=true` 的人工分钟 | `needs_real_customer` |
| P10 | 真实任务模型费入账 | 每次真实任务与失败尝试的模型费 | 每次合格交付成本已知，未知尝试标 unknown | `needs_real_customer` |
| P11 | 价格与付款 | 客户是否付费、付多少（SELL-01 未定价） | 本离线试点不适用 | `not_applicable` |
| P12 | 市场验证保持待办 | 合成结果绝不当市场验证或购买 | `market_validation.todo=true` 且 `purchase_claimed=false` | `passed_synthetic` |

### 4.3 仍需真实客户验证的假设（V1–V12，`inputs/assets.json`）

| # | 假设 | 为什么未知 | 怎么验证 | 证伪条件 |
|---|---|---|---|---|
| V1 | 客户愿意为此付费（价格与付费意愿） | SELL-01 全部未定价，没有访谈或付费试点 | 有报价的试点或与预算持有人访谈 | 没有团队愿投入试点人工或付费 |
| V2 | 每次合格交付的人工分钟（M3） | #18 的 M3 仍是 pending；RSI-006 是脚本化（无人介入=0） | 真人秒表或会话时间戳 | 人工分钟 ≥ 工程师自己修的分钟（SELL-01 K7） |
| V3 | 省下的等待 = RSI-006 的均值 5.06 分钟（0–10.30） | n=3、单机 14 核 macOS、全量 `make verify` | 在客户门禁上测加/不加私有席位的等待 | 客户门禁很短或 lane 不争用（≈0） |
| V4 | 每次客户任务模型费 $0.18–$3.06 | RSI-000 是一个小修复、一个模型 | 记录每个真实任务与失败尝试的 `total_cost_usd` | 经常超过 $3.06 或多次重试 |
| V5 | 第二家公司草案与样例任务成本同第一家（$3.04 + $0.45） | ORG-01 每公司只跑一次草案、样例只在 harness-rd 跑 | 在客户输入上跑样例与第二份草案 | 真实草案要更多次尝试 |
| V6 | 审阅修改模型草案的人工分钟同 ORG-01（3 行，未计时） | 审阅没有记录分钟 | 给审阅者计时 | 审阅分钟让一次性投入高过回本 |
| V7 | 月维护费近 0、维护人工分钟未知 | 没有月度维护记录 | 记一个月维护分钟与费用 | 维护分钟吃掉省下的等待 |
| V8 | 第二家公司真的采用并坚持用（不是只过合成用例） | #32 两家都是模拟组织；B 无收益被回滚 | 真实第二家公司装自己的策略并用一个月 | 组织没有审批规则，或一周后回滚 |
| V9 | 跨组织隔离在合成 sentinel 之外成立 | 只在一台机器一个 sentinel 上验证 | 同机两个真实组织 + 跨读尝试 | 跨组织读成功 |
| V10 | 第二次部署比第一次便宜 | 合成第二份草案模型费更高（$3.0385 vs $2.3274） | 记第 3、4 次部署的费用、转数、审阅分钟 | 后续部署仍不比第一次便宜 |
| V11 | 客户的行业约束（发布签名、录音隐私、合伙方订单状态）能解决 | ORG-01 每家公司留了 8–9 个待答问题 | 客户负责人在批准前回答 | 问题一直卡住批准 |
| V12 | 本实验没有遥测、发布、联系客户 | 按构造为真：离线 + 合成数据 | 读授权状态；真实试点需另行授权 | 任何真实客户数据或消息进入试点 |

## 5. 数据来源与真实性

- **合成**：两家公司（Helioscope Press、Bramble Hollow）与两家 Org Pack 草案（harness-rd、pinecone-desk）都是虚构的，
  来自 ORG-01/ORG-03/RSI-012 的合成数据；模型费来自 RSI-000（1 次真实模型调用的记录，但任务是本仓小修复，合成对照）；
  等待来自 RSI-006（本机 14 核 macOS 的脚本化测量，n=3）。**没有任何真实客户、真实付款或遥测。**
- **来源绑定**：344 条事实在 `inputs/sources.json` 里逐条指明文件与读取方式；`sell02.py validate` 每次重新回读上游文件
  比对，任何一条不一致即 exit 1（测试里有篡改、不可读、重复 id 三条拒绝路径）。
- **未做（需另行授权）**：真实发布、联系客户、真实试点、启用遥测。`inputs/assets.json` 的 `authorization.status=offline_only`。
- **市场验证待办**：`market_validation.todo=true`、`purchase_claimed=false`、`status=open` —— 只用合成数据，不把试算当购买。

## 6. 复现

Python 3.11 及以上使用标准库 tomllib。Python 3.9 和 3.10 直接读取两份 ORG-01 草案用到的表、字符串和字符串数组，遇到超出范围的语法会报错。无需安装额外软件包。

在仓库根目录，只需 Python 3 标准库；全部写入临时目录，不触碰真实 `~/.harness`，不联网：

```sh
# 1. 校验（回读 344 条上游事实 + 校验四份输入）
python3 experiments/sell-02/sell02.py validate

# 2. 23 条测试
python3 experiments/sell-02/test_sell02.py

# 3. 重算报告（写 results/report.json + report.md，末行 sell02-report-ok …）
python3 experiments/sell-02/sell02.py report

# 4. 一键重放：重新生成来源并逐字节比对 → validate → 重算并比对 → 23 条测试；末行 sell02-replay-ok …
sh experiments/sell-02/replay_sell02.sh --out /tmp/sell02-replay

# 5. 单独打印回本网格
python3 experiments/sell-02/sell02.py payback --json

# 6. 重新生成来源事实表（应逐字节相同）
python3 experiments/sell-02/build_sources.py --out /tmp/sell02-sources.json && cmp /tmp/sell02-sources.json experiments/sell-02/inputs/sources.json
```

可断言结尾行：`sell02 tests: 24/24 passed`；`sell02-report-ok categories=4 items=37 unknown=7 scenarios=8 payback=5 never=3
payback_range_low=0.17..1.75 payback_range_high=0.32..3.26 setup=3.4915..6.5251 second_cheaper=false equal_quality_a=true`；
`sell02-replay-ok …`。

Rust 侧测试 `rust/tests/sell02.rs` 在 `make verify` 里运行：跑 23 条 Python 测试、重放 `replay_sell02.sh`、并把提交的
`results/report.json` 按不变量校验（四类、7 个 unknown 为 null、A 同等质量、5 可回本 3 不可回本、`not_carried_by_task_bundle`
与 `harness::bundle::NOT_CARRIED` 逐项相同）。

## 7. 验收映射（issue #33）

| issue #33 验收项 | 落地 | 自动测试 |
|---|---|---|
| 拆分四类成本（一次性配置、持续管理、模型费用、客户专属资产） | `inputs/cost-model.json`：37 项、四类、每项标签/来源/区间 | `test_cost_model_four_categories`、`test_cost_model_derived_values_match_sources` |
| 未知写 unknown、不填 0 | 7 项 unknown 为 `null`（值和区间都是 null），含人工分钟与维护费用 | `test_unknown_never_zero`、`test_cost_model_unknown_items_are_named` |
| 同等质量对照手工配置与复用机制 | `inputs/comparison.json`：A manual == reuse（0/8 漏审、0/5 误拦）；B 复用空操作、抄写 A 误拦 7/7 | `test_comparison_equal_quality_caliber`、`test_comparison_tamper_detected` |
| 列出人工分钟 | 1.0 vs 0.0（估计，measured=false）；未知为 null | `test_comparison_human_minutes_and_first_delivery` |
| 首次合格交付成本 | $3.4915–$6.5251（Org Pack + 假设样例任务）；闭合记录引 ORG-03 1.6.0 | `test_comparison_human_minutes_and_first_delivery` |
| 新增审批负担 | 接入 0 次；放宽/撤回 1 次（0.5 估计分钟）；每次发布 0 | `test_comparison_approval_burden` |
| 不同任务量的回本区间 | 8 个场景 × 5/20/100 任务梯度 | `test_payback_formula_and_grid`、`test_payback_volume_gradient` |
| 包含无法回本的情况 | 3 个 `never` 场景（单 lane、低时薪撞上限），并写明原因 | `test_payback_boundary_never_cases`、`test_payback_tamper_detected` |
| 明确哪些是假设 | A1–A8 各带条文与证伪条件；cost-model 的 assumption 项绑定 assumption_ref | `test_cost_model_assumption_items_name_their_assumption` |
| 客户可核验的资产清单、停止服务后可带走什么 | `inputs/assets.json`：11 项资产、10 项 not_carried（对齐产品常量）、停服清单 | `test_asset_inventory_fields_complete`、`test_assets_not_carried_matches_task_bundle`、`test_assets_stop_service_and_pilot_table` |
| 试点验收表 | 12 行、四种状态、`needs_real_customer` 至少 1 行 | `test_assets_stop_service_and_pilot_table` |
| 列出仍需真实客户验证的假设 | V1–V12，各带未知原因、验证方式、证伪条件 | `test_assets_stop_service_and_pilot_table` |
| 合成数据清楚标记 | 每份输入 `provenance=synthetic`、`synthetic_data=true`；报告同步；`offline_only` | `test_synthetic_marking_on_every_input` |
| 复现命令 + 可断言结尾行 | `replay_sell02.sh` 末行 `sell02-replay-ok …` | `test_report_numbers_and_summary_line`、`test_cli_exit_codes`、`test_report_deterministic` |

## 8. 实耗与证据

| 项 | 实耗 |
|---|---|
| 预算 | 1 个 worker 会话（分支 `rsi/33-second-deployment`，Orca dispatch `ctx_52f785672f04`）；Token/费用按本轮账本记账 |
| `sell02.py validate` | 约 0.1 s，exit 0（344 条事实重新回读） |
| `test_sell02.py`（23 条） | 约 2.4 s，exit 0（`E-20261222-dcf3bb`：2.4 s） |
| `replay_sell02.sh` | 约 2.5 s，exit 0，末行 `sell02-replay-ok …`（`E-20261222-26e862`：2.5 s） |
| 证据（均绑定 head `ae1d3bf`，`dirty=false`，记录在临时 `HARNESS_HOME`，未触碰真实 `~/.harness`；元数据副本在 `experiments/sell-02/results/evidence/`） | `E-20261222-dcf3bb`：`test_sell02.py` 23/23，2.4 s，exit 0；`E-20261222-26e862`：`replay_sell02.sh`，2.5 s，exit 0；`E-20261222-be04a4`：机器锁串行 `make verify`（合并最新 origin/main 后的最终提交），922.29 s，exit 0 —— 30 个套件 1270 passed / 0 failed / 1 ignored（lib 1153、docs 20、golden 17、sell02 3 等） |
| 外部服务 / 发布 / 联系客户 / 遥测 | 0（全程离线） |

## 9. 已知局限

- 所有数字来自**合成试算**：两家虚构公司、两家 Org Pack 草案、一个盲测候选（RSI-000 的一次本仓小修复）、一次本机 14 核
  macOS 的全量门禁测量（RSI-006，n=3）。没有真实客户、真实人工分钟、真实付费；市场验证保持待办。
- **人工分钟全是估计**（`measured=false`）：上游没有给人计时。`ongoing_management.human_minutes_per_task` 是未测的 M3，
  保持 unknown。
- **回本的等待套用了 RSI-006 的范围**（0–10.30 分钟，均值 5.06）：只对「同机两路以上并行跑同一门禁」的客户成立；
  单 lane 客户永远回不了本（s5）。
- **时薪三个点是假设**（A1）：SELL-01 明确不承诺 ROI 倍数，也不定价。
- **第二家公司的样例任务没跑**：$0.4531 是从 harness-rd 沿用（A4）；Org Pack 草案审阅分钟没有被记录（unknown）。
- **停服演练 P8 是 `not_tested`**：没有真的跑 `install.sh --uninstall` 并逐项核对；但 not_carried 清单已与产品常量
  `harness::bundle::NOT_CARRIED` 对齐，并由 Rust 测试核对。
- **未改动 Rust 产品代码**：只在 `rust/tests/` 加了 `sell02.rs`，加了 `CHANGELOG.md` / `CHANGELOG.zh-CN.md` 的 Unreleased 条目。

## 10. 下一条假设

如果一家有两路以上并行的真实客户做一次试点，且他们的门禁等待 ≥ 3.1 分钟（$1/分钟）或 ≥ 6.12 分钟（$0.50/分钟），那么
按本模型的一次性投入 $3.49–$6.53，**前 2–4 次合格交付内回本**；若客户是单 lane（无等待可省），或每次任务都撞模型预算
上限而时薪 ≤ $0.50/分钟，则**永远无法回本**（每次交付净亏）。可证伪：真实试点里首两次交付的等待节省 < 3.1 分钟，
或每次模型费 > $3.06 且时薪 ≤ $0.50/分钟。验证前不发布、不联系客户、不启用遥测；真实试点需单独的授权 ask。
