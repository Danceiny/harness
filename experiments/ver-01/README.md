# VER-01 · Verifier 持续改进：把误放和误拒归因到具体规则版本（issue #157）

> **先读这一条：下面所有数字都来自固定种子的合成反馈流，不是真实交付的测量。** 没有真实验收项、没有真实用户纠正、
> 没有真实生产日志。合成流用来证明归因规则、去重、分母口径和未知项处理可以复跑；它不能证明任何规则版本在真实交付上
> 误放率更低或更高。`experiments/idv/` 的离线盲测记录是唯一来自本仓库已有实验的输入（只读适配），它 24/24 命中、
> 没有任何反馈，所以错误率分母为 0、结果为 `null`（未知），不是 0。

**结论：归因模型、四类复现案例与按版本的指标表在确定性合成流上全部成立。** 默认种子 `1` 的反馈流共 25 条原始反馈，
按「验收项 + 规则版本 + 内容摘要」去重后 17 条（去掉 8 条重复）；其中误放 4、误拒 2、缺证 5、需求变更 3、未知 3。
只有误放与误拒计作验证器错误（共 6 条），缺证与需求变更（共 8 条）计入错误率分母的「已裁决反馈」但不计入分子。
按规则版本看，错误率（分子/分母）为 `rules-v1` 3/5、`rules-v2` 2/5、`rules-v3` 1/4，但它随合成场景的分配而变，
**不是**规则版本好坏的因果结论。四类各有一个可单独重放的复现案例，末行的 `replay.sh` 结果可断言。

本实验不改 Rust 产品代码，不调用模型、不联网、不触碰真实 `~/.harness`；只用 Python 标准库（3.9+）。

## 方法

### 1. 归因模型（`attribution.py`，规则见 [`rules.json`](rules.json)）

每条反馈先关联到 4 个东西：

| 关联对象 | 字段 | 说明 |
|---|---|---|
| 原验收项 | `item_id` | 反馈指向的验收项；不在验收清单里则归为未归因 |
| 验证器规则版本 | `verifier_version` | 原判时使用的规则版本；未注册的版本归为未归因 |
| 证据 | `evidence[]` | 每条证据带 `evidence_id`、`kind` 与 `usable`；`usable=false` 的自述/截图不算证据 |
| 原判与契约 | `verdict`（`pass`/`fail`/`insufficient`）、`contract_version` | 原判时的契约版本与当前版本，用于识别需求变更 |

去重发生在分类之前：键为 `(item_id, verifier_version, content_digest)`。内容规范化只做小写、折叠空白、去掉句尾标点
（`。.!！?？;；`），不做改写或同义合并；同键多份按 `(at, feedback_id)` 最早的一份为准，其余记入
`duplicate_feedback_ids`，并保留所有来源（例如独立裁决与用户纠正都报了同一件事）。每条去重后的反馈只进入一次分类和计数。

分类按 [`rules.json`](rules.json) 的固定顺序，第一条命中的规则生效；每条裁决都保留规则编号与判定的全部事实
（`basis`：`rule`、`explanation`、`item_id`、`verifier_version`、`source`、`content_digest`、`claimed_direction`、
`verifier_verdict`、`contract_at_verdict`、`contract_now`、`usable_evidence`、`unusable_evidence`）：

| 顺序 | 规则 | 类 | 验证器错误？ | 何时命中 |
|---|---|---|---|---|
| 1 | `R-UNKNOWN-ITEM` | `unknown` | 否 | 验收项不在清单里（未归因） |
| 2 | `R-UNKNOWN-VERSION` | `unknown` | 否 | 规则版本未注册（未归因） |
| 3 | `R-UNKNOWN-NO-VERIFICATION` | `unknown` | 否 | 该项 + 该版本没有原判记录（未归因） |
| 4 | `R-REQ-CHANGE` | `requirement_change` 需求变更 | **否** | 判定时契约版本 ≠ 当前契约版本 |
| 5 | `R-UNKNOWN-CLAIM` | `unknown` | 否 | 反馈没有声称对或错（也说不清是否变更） |
| 6 | `R-MISSING-EVIDENCE-NO-EVIDENCE` | `missing_evidence` 缺证 | **否** | 没有任何可用证据（空，或全部 `usable=false`） |
| 7 | `R-MISSING-EVIDENCE-NO-VERDICT` | `missing_evidence` 缺证 | **否** | 原判不是决定性的 `pass`/`fail`（如 `insufficient`） |
| 8 | `R-FALSE-ACCEPT` | `false_accept` 误放 | **是** | 原判 `pass`，可用证据说交付是错的 |
| 9 | `R-FALSE-REJECT` | `false_reject` 误拒 | **是** | 原判 `fail`，可用证据说交付是对的 |
| 10 | `R-UNKNOWN-AGREES` | `unknown` | 否 | 反馈与原判一致，没有声称错误 |
| 11 | `R-UNKNOWN-MISMATCH` | `unknown` | 否 | 反馈方向与原判对不上，不硬凑成错误 |

注意顺序：需求变更与缺证先于误放/误拒判定，所以契约改过的项即使证据说「错」也只算需求变更，不会被算成验证器误放。
未归因的 3 条规则（`R-UNKNOWN-ITEM`、`R-UNKNOWN-VERSION`、`R-UNKNOWN-NO-VERIFICATION`）不计入任何版本的分母，单独列在
`unattributed` 与 `unknown` 中；`unknown` 类本身也不计入错误率（见下）。

### 2. 指标口径（每个规则版本都带分子、分母与定义文字）

| 指标 | 分子 | 分母 | 未知怎么处理 |
|---|---|---|---|
| `error_rate` 错误率 | `false_accept + false_reject` | 已裁决的去重反馈：`false_accept + false_reject + missing_evidence + requirement_change` | `unknown` 与未归因不计入分子分母，数量记在 `unknown_excluded` 与 `unknown` |
| `false_accept_rate` | `false_accept` | 原判为 `pass` 的已裁决去重反馈 | 同上 |
| `false_reject_rate` | `false_reject` | 原判为 `fail` 的已裁决去重反馈 | 同上 |
| `reverification_agreement` 复验一致率 | 复验结果等于原判的验证次数 | 有复验结果的验证次数 | 复验结果为空（`null`）的验证**不进分母**，列在 `unknown_rechecks` |
| `human_escalation_rate` 人工升级率 | `escalated=true` 的验证次数 | 有升级答复的验证次数 | 答复为空（`null`）的验证**不进分母**，列在 `unknown_escalations` |
| `cost` 成本 | `tokens` / `usd` / `human_minutes` 各自求和与均值 | 有该字段值的验证次数 `n_known` | 缺失字段只按已知值求平均，绝不按 0 计；缺失的验证 ID 列在 `unknown_verification_ids` |

任何分母为 0 的指标，值一律为 `null`（未知），不写成 0。每个版本还保留 `verdict_counts`、`feedback.ids`（每个类别的
反馈编号）、复验不一致清单 `disagreements`、`unknown` 汇总清单与 `definition` 文字。

### 3. 复现案例（`repro_cases.py`）

对四类各取一条已归因到版本的反馈，把它连同它所在的验收项、原判和该项的重复副本抽成一个最小流（一个验收项、一条验证、一条去重后的反馈），
重新跑一遍归因；观察到类别、规则编号与「是否验证器错误」都与原报告一致，才记 `reproduced: true`。
每个案例记录输入流（`input`）、输入摘要 `input_sha256`、期望类别与期望规则、`basis`、可用证据、以及重放后的观察
`observed`。默认种子下 `unknown` 类也有一例。

### 4. 合成反馈流（`stream.py`，固定种子）

`protocol.json` 冻结了 20 个种子（默认 1）与指标前提。流里有 18 个验收项、3 个规则版本（`rules-v1`、`rules-v2`、
`rules-v3`），每个版本 6 个验收项。场景分配写死（见 `stream.py` 的 `ITEM_PLAN` 与 `FEEDBACK_PLAN`），随机性只用于成本、
人工升级答复、复验是否缺失，以及 1–2 条随种子变化的额外重复；随机数来自 `SHA-256("ver01:<seed>:<count>")`，
与 Python 版本无关、不读时钟。每种子都包含四类反馈、重复（含大小写/空白/句尾标点不同的副本与跨来源副本）、
缺证（无证据、只有不可用证据、原判 `insufficient`）、需求变更（原判时 `c1`、现在 `c2`）、未知（无主张、未知验收项、
未知版本）以及未知成本/未知升级/未知复验（`item-017` 与 `item-018` 缺项）。

### 5. IDV 只读适配（`idv_adapter.py`）

读取 `experiments/idv/verifier/` 已提交的答案、两轮盲测结果与修复记录（只读，不改写、不运行其脚本），映射为
`ver01.stream/v1`：

- 一个规则版本 `idv-blind-v1`，12 个验收项；第 1 轮为原判，第 2 轮为同一项的复验结果（两轮是同一套冻结规则的两次隔离运行）；
- 只有第 1 轮与原判/答案不一致时才生成「独立复验」反馈；已提交记录 24/24 命中，所以 0 条反馈，错误率 0/0 = **`null`**；
- IDV 记录没有成本与人工升级答复，全部标为未知（12 条验证均 `n_unknown=12`，升级率 `null`）；
- `H12-replaced-contract` 是冻结契约 pin 拒绝替换后的契约（`reason: binding`），不是 `pass`，映射为 `insufficient`，不算误放；
- 修复场景 `H04-wrong-api-revision` 是**改了交付后**的重新验证（fail → pass），不是同一交付的复验，单独列出，不计入复验一致率，也不计入错误。

## 结果（默认种子 1；原始数据在 [`results/report.json`](results/report.json)）

### 总览

| 原始反馈 | 去重后 | 去掉重复 | 误放 | 误拒 | 缺证 | 需求变更 | 未知 | 验证器错误 | 非错误（缺证+需求变更） | 错误率（分子/分母） |
|---|---|---|---|---|---|---|---|---|---|---|
| 25 | 17 | 8 | 4 | 2 | 5 | 3 | 3 | **6** | **8** | 6 / 14 = 0.428571（未知 3 条不计入） |

未归因 2 条：`F-016`（验收项 `item-999` 不在清单）与 `F-017`（规则版本 `rules-v0` 未注册）；另有 1 条已归因但无主张
（`F-011`，`item-012` / `rules-v2`），合计 `unknown` 3 条、`unattributed` 2 条。

### 按验证器规则版本

| 版本 | 验证数 | 原判 pass/fail/insufficient | 原始/去重反馈 | 误放 | 误拒 | 缺证 | 需求变更 | 未知 | 错误率（分子/分母） | 误放率（分子/分母） | 误拒率（分子/分母） | 复验一致 | 未知复验数 | 人工升级 | 未知升级数 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `rules-v1` | 6 | 5 / 1 / 0 | 7 / 5 | 2 | 1 | 1 | 1 | 0 | 3 / 5 = **0.60** | 2 / 4 = 0.50 | 1 / 1 = 1.00 | 3 / 5 = 0.60 | 1 | 3 / 6 = 0.50 | 0 |
| `rules-v2` | 6 | 3 / 2 / 1 | 9 / 6 | 1 | 1 | 2 | 1 | 1 | 2 / 5 = **0.40** | 1 / 2 = 0.50 | 1 / 2 = 0.50 | 5 / 5 = 1.00 | 1 | 1 / 5 = 0.20 | 1 |
| `rules-v3` | 6 | 4 / 1 / 1 | 8 / 5 | 1 | 0 | 2 | 1 | 0 | 1 / 4 = **0.25** | 1 / 2 = 0.50 | 0 / 1 = 0.00 | 3 / 4 = 0.75 | 2 | 1 / 4 = 0.25 | 2 |

- 错误率的分母是该版本的「已裁决去重反馈」（四类之和），不含 `unknown`，也不含未归因到该版本的反馈。
- `rules-v3` 有 1 条未归因反馈（`F-016`，未知验收项 `item-999`）：`feedback.deduped` 为 5，但进入错误率分母的只有 4。
- 复验一致率的分母是有复验结果的验证；`rules-v1` 的 `V-004`、`rules-v2` 的 `V-009`、`rules-v3` 的 `V-017`/`V-018`
  复验为空，被排除并列在 `unknown_rechecks`；不一致项（`V-002`、`V-003`、`V-013`）列在 `disagreements`。
- 三个版本的场景分配是写死的（每个版本 6 项），错误率随版本下降是场景安排，不是规则改进的因果效果。

### 按版本成本（缺失只按已知值算，缺失 ID 列出）

| 版本 | Token 合计（已知/未知条数） | USD 合计（已知/未知条数） | 人工分钟合计（已知/未知条数） | 成本未知的验证 |
|---|---|---|---|---|
| `rules-v1` | 25,175（6 / 0） | 9.3388（4 / 2） | 51.5（6 / 0） | `V-002`、`V-006` |
| `rules-v2` | 28,288（6 / 0） | 10.7832（5 / 1） | 46.0（6 / 0） | `V-012` |
| `rules-v3` | 23,276（5 / 1） | 11.3189（5 / 1） | 34.0（5 / 1） | `V-017`（整条成本缺失） |

`item-017`（`V-017`）没有成本记录也没有升级答复：它按 0 条已知、1 条未知计入，**不是**一条成本为 0 的验证。

### 复现案例（[`results/repro.json`](results/repro.json)）

| 案例 | 验收项 / 版本 | 反馈 | 期望类别 | 期望规则 | 验证器错误？ | 重放结果 | 输入摘要（前 16 位） |
|---|---|---|---|---|---|---|---|
| `repro-false_accept` | `item-001` / `rules-v1` | `F-001` | `false_accept` 误放 | `R-FALSE-ACCEPT` | 是 | 复现成功 | `e8cd06368f5fc7df` |
| `repro-false_reject` | `item-003` / `rules-v1` | `F-003` | `false_reject` 误拒 | `R-FALSE-REJECT` | 是 | 复现成功 | `9d15e1d4b8b175c0` |
| `repro-missing_evidence` | `item-004` / `rules-v1` | `F-004` | `missing_evidence` 缺证 | `R-MISSING-EVIDENCE-NO-EVIDENCE` | **否** | 复现成功 | `c7da270daceb4fdd` |
| `repro-requirement_change` | `item-005` / `rules-v1` | `F-005` | `requirement_change` 需求变更 | `R-REQ-CHANGE` | **否** | 复现成功 | `dc54eb3b2e95f0fc` |
| `repro-unknown` | `item-012` / `rules-v2` | `F-011` | `unknown` 未知 | `R-UNKNOWN-CLAIM` | 否 | 复现成功 | `1578ed164bd1d500` |

每条案例的输入是自包含的：只含该项、原判和这条反馈的副本，可直接喂回 `attribution.attribute` 得到同一类别。
前两例各含 2 份重复副本，重放后去重为 1 条、仍判为对应的误放/误拒。

### 从 `experiments/idv/` 只读适配的结果（[`results/idv-report.json`](results/idv-report.json)）

| 版本 | 验证数 | 反馈 | 错误率 | 误放率 / 误拒率 | 复验一致率 | 成本 Token/USD/人工分钟 | 人工升级率 |
|---|---|---|---|---|---|---|---|
| `idv-blind-v1` | 12 | 0 | 0 / 0 = **`null`** | `null` / `null` | 12 / 12 = **1.00** | `null` / `null` / `null`（12 条均未知） | 0 / 0 = **`null`**（12 条均未知） |

IDV 的 12 项原判全部等于答案，说明没有可归因的误放/误拒反馈；但「0 条反馈」不等于「误放率 0」，所以错误率是 `null`。
`H12-replaced-contract` 的 `binding` 拒绝映射为 `insufficient`，不算误放；修复场景 `H04`（fail → pass，改了交付）不算复验一致率，
也不计入错误。IDV 文件的内容摘要在报告的 `provenance.files` 中，测试会重新校验这些文件在适配前后逐字节不变。

## 复现

在本目录用 Python 3.9+ 标准库运行（不需要网络、模型、Rust 或真实 `~/.harness`）：

```sh
python3 -B experiments/ver-01/run.py --seed 1 --out experiments/ver-01/results/report.json --repro-out experiments/ver-01/results/repro.json
python3 -B experiments/ver-01/run.py --idv --out experiments/ver-01/results/idv-report.json
python3 -B experiments/ver-01/tests/test_ver01.py
sh experiments/ver-01/replay.sh
```

`replay.sh` 重新生成三份结果文件、跑全部测试并校验不变量，最后一行可断言：

```text
ver01-replay-ok tests=68/68 feedback=25 deduped=17 errors=6 false_accept=4 false_reject=2 missing_evidence=5 requirement_change=3 unknown=3 duplicates_removed=8
```

在 `make verify` 中运行：`cargo test --locked --offline -p harness --test ver_01`（`rust/tests/ver_01.rs` 运行上面的测试
与 `replay.sh`，并核对末行计数；没有 `python3` 时跳过并打印说明）。测试不会写入提交的 `results/` 之外的文件；
`results/` 的重新生成由 `replay.sh` 完成，测试只校验提交的结果等于重算结果。

## 文件

| 路径 | 内容 |
|---|---|
| [`protocol.json`](protocol.json) | 冻结的种子、类别、去重键、指标前提与验收口径 |
| [`rules.json`](rules.json) | 归因规则（有序）、类别定义、指标口径与分母定义 |
| [`common.py`](common.py) | 规范 JSON、SHA-256、内容规范化、原子写文件 |
| [`stream.py`](stream.py) | 固定种子的确定性合成反馈流生成器 |
| [`attribution.py`](attribution.py) | 关联、去重、分类、按版本聚合与报告不变量检查 |
| [`repro_cases.py`](repro_cases.py) | 四类复现案例的抽取、重放与问题检查 |
| [`idv_adapter.py`](idv_adapter.py) | 只读适配 `experiments/idv/verifier/` 已提交记录 |
| [`run.py`](run.py) | 命令行入口：合成流报告/复现案例，或 IDV 报告 |
| [`replay.sh`](replay.sh) | 重新生成结果、跑测试、校验并打印可断言末行 |
| [`tests/test_ver01.py`](tests/test_ver01.py) | 68 个离线测试（分类、去重、复现、指标、未知项、IDV 适配、CLI） |
| [`results/report.json`](results/report.json) | 默认种子 1 的完整报告（含每条裁决的 `basis` 与去重组） |
| [`results/repro.json`](results/repro.json) | 四类 + 未知的复现案例 |
| [`results/idv-report.json`](results/idv-report.json) | IDV 只读适配报告与来源摘要 |
| `rust/tests/ver_01.rs` | 接入 `make verify` 的 Rust 测试（运行测试与 `replay.sh`） |

## 限制

- **全部是合成数据，不是实测。** 20 个种子、场景分配、成本与升级答复都是编的；`experiments/idv/` 的记录也只是离线
  合成盲测（模拟探针、身份与时钟）。没有任何数字能当成真实规则版本的误放率、误拒率、成本或人工升级率。
- **版本差异不是因果结论。** 每个版本 6 个验收项、场景写死，错误率 0.60 → 0.40 → 0.25 只反映场景怎么分配。要判断规则
  版本改动是否减少误放，需要在同一批验收项上做对照（或至少同一项在两个版本下复算），本实验没有做。
- **反馈来自「声称 + 证据可用性」，不做语义核实。** 归因相信反馈里的 `claimed_direction` 与 `usable` 标记；
  它不会读日志、重跑探针或判断证据是否真的支持主张。真实使用时，`usable` 必须由独立取证或人裁决来填，否则「有一条
  可用证据」本身就可能是假的。
- **去重只做格式规范化，不做语义去重。** 同一件事换一种说法（「报价错了」vs「价格不对」）不会合并，会被算成两条；
  反过来，同一文本在不同验收项或不同规则版本下也不会合并。跨来源的时间窗口、同一用户的多次反馈去重没有做。
- **`unknown` 不等于没错。** 无主张、反馈与原判一致、未归因的反馈都不进错误率分子分母，单独计数；`unknown` 比例高时，
  只看错误率会低估真实问题，必须同时看 `unknown` 与 `unattributed` 的数量。
- **IDV 适配只有一个版本且没有反馈。** 适配只读已提交的两轮盲测与修复记录；两轮用的是同一套冻结规则，所以复验一致率
  1.00 衡量的是同一规则两次隔离运行的一致性，不是规则版本间的比较。IDV 没有成本、升级和冲突反馈，各项均为 `null`。
- **复验不一致、人工升级、成本都依赖记录完整。** 没有记录的字段一律保留为未知并列出 ID；若上游系统把缺失写成 0，
  本实验无法区分「真的是 0」与「没记录」。
- **没有真实 `harness` 集成。** 本实验不读真实验收记录、任务或回执；把归因接到真实裁决/纠正/生产反馈上，需要先定义
  稳定的验收项 ID 与规则版本字段。Rust 侧只新增一个运行 Python 实验的测试，不改产品行为。
