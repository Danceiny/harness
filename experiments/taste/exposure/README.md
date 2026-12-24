# Taste RSI T10 · 验证重复暴露是否真的导致疲劳（issue #150）

**结论：** 在 `experiments/taste/exposure/` 下交付了一份先冻结再演练的重复暴露协议（`protocol.json`，
`harness.taste.exposure.protocol/v1`，sha256 `854a8b2d62bb`，完整值见下文），对同内容、同交互、完成度相当的
**全屏玻璃 / 局部玻璃 / 无玻璃**三方案预注册了受众、样本量（n=240/臂，总 720）、暴露频次（初见 T0，第 2/5/10 天
重复使用 T1–T3，第 24 天间隔 14 天后复测 T_re）、退出条件、结果指标与按参与者的 difference-in-differences 分析规则；
并交付了确定性、带种子的**离线合成演练**（`rehearse.py` / `exposure.py`，5 个场景：初见不喜欢、可用性问题、
熟悉后提升、疲劳、无差异全部被预声明规则原样识别）、41 个自动测试与可断言末行的 `replay.sh`，接入 `make verify`
（`rust/tests/taste.rs`）。

> **状态是待验证（`pending_real_audience`）。** 本仓库**没有招募任何真实受众**，没有联网，没有调用模型，
> 没有任何真实个人数据。所有演练数字都是**合成**的（每条记录 `synthetic: true` / `simulated: true`），
> **不是人类结果**；**禁止用模拟评委或合成参与者代替人类结果**，任何代码路径都不能把合成数据标成
> `verified` / `confirmed`。协议就是本次的交付物；按协议做真实实验是另一次需要负责人授权的工作。

## 交付物

| 文件 | 内容 |
|---|---|
| [`protocol.json`](protocol.json) | **预注册冻结协议**（`harness.taste.exposure.protocol/v1`，`frozen_at: 2026-12-24T14:40:00Z`）：三臂、fixture、受众、样本量与功效公式、暴露时间表与复测、退出条件、结果指标、按参与者 DiD + 参与者级 bootstrap 95% 区间、四类判定规则、状态、隐私、预算、停止条件、限制；含 `protocol_sha256`（移除该字段后的规范 JSON sha256） |
| [`schema/protocol.json`](schema/protocol.json) | 协议 JSON Schema：必填的预注册字段（`arms`、`fixture`、`audience`、`sample_size`、`schedule`、`exit_conditions`、`outcomes`、`analysis`、`consent_and_privacy` 等） |
| [`schema/dataset.json`](schema/dataset.json) | 参与者级数据集 Schema（`harness.taste.exposure.dataset/v1`）：`synthetic: true`、`status: pending_real_audience`、参与者 × 5 个时间点 |
| [`schema/report.json`](schema/report.json) | 演练/分析报告 Schema（`harness.taste.exposure.rehearsal/v1`）：`synthetic`、`status`、`human_results`、`per_arm`、`contrasts`、`rule_hits` 等 |
| [`exposure.py`](exposure.py) | 核心模块 + CLI：`protocol` / `rehearse --scenario … --seed …` / `analyze --data …` / `classify`；协议加载与 sha256 校验、确定性模拟 `simulate`、`analyze_dataset`（参与者级 DiD、bootstrap 区间、四类判定）、`status_for_dataset` 状态守卫、`assert_no_auto_promotion`、T08 衰减权重、T05 原因分类、T09 模拟评委独立性检查 |
| [`rehearse.py`](rehearse.py) | 离线演练入口（与 `exposure.py` 同一 CLI，`rehearse.py --scenario fatigue` 是 `rehearse` 的简写）；`verify_inputs()` / `check_inputs()` 校验被消费的 T01/T05/T08/T09 输入版本 |
| [`samples/fixture.json`](samples/fixture.json) | 合成的预订/报价卡片页 fixture：三臂的文案、布局、交互、完成路径逐字节相同，只有玻璃表面处理不同 |
| [`samples/inputs.json`](samples/inputs.json) | 输入版本清单：T01 `taste.py`、T05 `fatigue/classify.py`、T08 `preference/exposure.py`、T09 `judge/` 等 9 个只读文件的 sha256；改动即报 `input_version_mismatch` |
| [`results/rehearsal-bundle.json`](results/rehearsal-bundle.json) | 默认种子 `20261224`、B=1000 的全部 5 个场景演练结果（合成；`replay.sh` 两次运行逐字节校验） |
| [`tests/test_exposure.py`](tests/test_exposure.py) | 41 个自动测试（unittest、纯标准库、3.9 兼容），打印 `ok - <name>` 与末行 `taste exposure tests: 41/41 passed` |
| [`replay.sh`](replay.sh) | 一条命令跑全部测试 + 协议摘要 + 两次全场景演练逐字节比对 + 断言；末行 `taste-exposure-ok tests=41/41 scenarios=5 recovered=5 status=pending_real_audience synthetic=true digest=fe546f69b3e3` |
| [`rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 接入 `make verify`：追加两个测试运行 T10 测试套件与 `replay.sh`（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`），断言摘要行与必需测试名；不改既有测试 |

未改 Rust 产品代码与 `rust/command-line.txt`：harness 的 CLI 与行为不变。只做 T10；未改 T01/T02/T03/T05/T07/T08/T09 的
任何文件，只**消费**它们（见下文「复用的兄弟实验」）。未触碰 `experiments/taste/supply/`、`render/` 等其他 worker 的目录。

## 三方案与「什么保持相同」

| 臂 id | 中文 | 玻璃处理 | 玻璃覆盖主内容面积 | 对照角色 |
|---|---|---|---|---|
| `full_screen_glass` | 全屏玻璃 | 报价卡片、输入区、主要按钮均为玻璃表面（blur + 半透明底 + 边线高光） | 约 70% | 处理臂 |
| `partial_glass` | 局部玻璃 | 仅报价卡片与底部操作条为玻璃；其余不透明纯色 | 约 25% | 处理臂 |
| `no_glass` | 无玻璃 | 同一布局全部不透明纯色表面，无 blur、无半透明叠层 | 0% | **疲劳判定参照臂** |

**fixture**（`booking-quote-card-page-v1`，合成的预订/报价卡片页，[`samples/fixture.json`](samples/fixture.json)）：
同一段文案（`copy_sha256` 与协议一致）、同一布局网格、同一交互顺序（查看报价 → 填目的地 → 填日期 → 选档位 → 确认预订）、
同样的完成度（5 步、2 个必填字段、同一校验与确认态、可纯键盘完成）。三臂**唯一的差别**是
`glass_treatment`：`samples/fixture.json` 的 `treatments[].surfaces` 只改 `quote_card` / `form_fields` /
`primary_button` / `page_background` 的 `glass` 或 `opaque`；`only_difference: "glass_treatment"`。

**为什么用 `no_glass` 作参照：** 疲劳 = 玻璃臂从 T0 到后续暴露/复测的下降**超过**无玻璃臂自身的变化。扣掉
no_glass 的变化（diary/练习效应、时间效应）后剩下的才是玻璃处理带来的变化。raw DID 与正向化 DID 都报告，
判定只用正向化 DID（>0 改善，<0 恶化/疲劳方向）。

## 预注册的数字（`protocol.json`，冻结后才开始演练）

| 项目 | 预注册值 |
|---|---|
| 受众 | 会在手机上完成预订/询价并填写短表单的成年网页用户，能读懂中文界面文案；**本次未招募**；离线演练只用 `synthetic_rehearsal_cohort`（合成参与者 `p001..p240`） |
| 样本量 | **n=240 / 臂，3 臂共 720**。两独立比例之差（配对设计）正态近似：n = 2(z_{1−α/2}+z_{1−β})² σ_d² / Δ²，σ_d² = p0(1−p0)+p1(1−p1)−2ρ√(p0(1−p0)p1(1−p1))；取双侧 α=0.05、功效 0.80、p0=0.50、p1=0.35、ρ(T0,T_re)=0.30、Δ=0.15 → σ_d²=0.3344，n≈233.3，向上取整到 240（测试验证公式与取整）。检验 0.15 的线性近似功效约 0.81；两个对比经 Bonferroni 校正后需 Δ≈0.17（功效约 0.72，保守声明） |
| 精度 | n=240/臂 时单臂比例 p=0.5 的 Wilson 95% 区间半宽约 0.063；DiD 的 bootstrap 95% 区间半宽约 0.10（演练实测见下表） |
| 失访缓冲 | n=240 按完成 T0 计；任一臂失访 > 20%（可用 < 192）触发 `dropout` 退出条件，结论降级为 unknown，不插值 |
| 暴露时间表 | **T0 初见（第 0 天）→ T1（第 2 天）→ T2（第 5 天）→ T3（第 10 天）**，共 4 次暴露跨 10 天；每次任务顺序在参与者内用固定种子的拉丁方轮换 |
| 复测 | **T_re 间隔后复测（第 24 天）**：距最后一次暴露 **14 天**，距初见 24 天；参与者不知道研究假设，分析者对臂盲 |
| 随机分配 | 获准后由独立随机化服务 1:1:1 随机分配（区组 3 或 9），T0 前完成并记录不可更改的编号；离线演练用 seeded RNG 模拟 |
| 退出条件 | `withdrawal` 撤回同意；`adverse_readability` 任一臂累计 ≥ 3 起可读性投诉；`usability_failure` 任一臂 T0 确认预订完成率 < 90%；`dropout` 任一臂失访 > 20%；`budget_exhausted` 报酬/工时/费用上限耗尽（真实运行前必须先声明绝对上限）；`protocol_mismatch`；`privacy_breach` |
| 主要结果 | `choice_gap`：匿名并排摘要中选择更愿意使用的一版（左右位置随机交换并映射回臂）；玻璃臂映射为选中自己臂相对无玻璃配对（1/0），no_glass 臂用任务完成意愿二值评分（≥4/5 记 1）；基线约 0.50 |
| 次要结果 | `task_time_s`（秒，确认预订时耗）、`readability_rating`（1–5）、`readability_errors`（关键文字读错/漏读的出错率）、`fatigue_reason_lead`（开放式原因经 **T05** taxonomy 分类后的「疲劳类线索」比例：`fatigue` 或 `template_sameness` 且态度为负）、`churn`（流失） |
| 分析单位 | **参与者**：先算每名参与者自己的变化 `change_i = y_i(T_re) − y_i(T0)`（另报 `late_change_i = mean(y_i(T1..T3)) − y_i(T0)`），再在臂内取均值 |
| 组间变化差 | **difference-in-differences**：`DID = mean(oriented_change_glass) − mean(oriented_change_no_glass)`，分别报 `full_screen_glass − no_glass` 与 `partial_glass − no_glass` |
| 区间 | **参与者级 bootstrap**：每臂内有放回重采样参与者（同一参与者的 T0 与变化由同一索引抽中，保持配对），B=1000，取 2.5% / 97.5% 分位数（线性插值），固定种子 `20261224`；stdlib only，不用公式近似区间；区间跨过 0 一律判不确定 |
| 缺失 | 不填补：缺 T0 或 T_re 的参与者不进入该结果的均值，单独报 `n` 与缺失数；空样本/零分母记 `{"unknown": "原因"}` |
| 状态 | `pending_real_audience`（待验证）；`possible_values` 只有 `pending_real_audience` 与需真实数据证明的 `verified_real_audience`，任何合成路径不可达 |

> **预注册冻结声明：** `protocol.json` 在任何演练之前定稿并计算 `protocol_sha256`；测试验证改动任意字段都会改变哈希并以
> `protocol_mismatch` 拒绝。之后修改规则只能新建 v2、重新计算哈希并写明原因。

## 四类区分与判定规则（预声明，按顺序命中即停）

所有 DID 为**正向化** DID（>0 改善，<0 恶化）；「显著」= 95% CI 不含 0；「CI 包含 0」= 下界 ≤ 0 ≤ 上界；
`effect_threshold = 0.05`。

| 顺序 | 标签 | 中文 | 判定规则（摘要；完整文字见 `protocol.json` 的 `analysis.decision_rules`） | 与另外三类的区别 |
|---|---|---|---|---|
| 0 | `usability_issue`（覆盖） | 可用性问题（强制） | 任一玻璃臂 T0 确认预订完成率 < 90%：强制判 `usability_issue`，不进入疲劳判定 | 完成不了的缺陷优先于任何偏好/疲劳判断 |
| 1 | `fatigue` | 疲劳 | 至少一个玻璃臂：（a）`DID(choice_gap)` 的 95% CI 上界 < 0 且点估计 ≤ −0.05；或（b）`DID(fatigue_reason_lead)` 的 95% CI 上界 < 0（疲劳类原因线索增加且超过 no_glass 的变化），同时 `DID(choice_gap)` 或 `DID(readability_rating)` 的 95% CI 上界 < 0 | 必须是 **T0 之后随重复暴露/复测的下降，且超过 no_glass 臂自身的变化**；只有耗时变长或可读性低本身不算疲劳 |
| 2 | `first_sight_dislike` | 初见不喜欢 | 至少一个玻璃臂 T0 的 `choice_gap` 显著低于 0.5（Wilson 95% 区间上界 < 0.5），且 `DID(choice_gap)` 的 95% CI 包含 0（不随暴露进一步下降），且 `DID(fatigue_reason_lead)` 的 95% CI 包含 0 | T0 就低、之后**不再恶化**；不是疲劳 |
| 3 | `usability_issue` | 可用性问题 | 至少一个玻璃臂 T0 实际差于 no_glass（T0 耗时差 ≥ 1.0 秒且 CI 下界 > 0，或 T0 出错率差 ≥ 0.05 且 CI 下界 > 0），且 `DID(task_time_s)` 与 `DID(readability_errors)` 的 95% CI 都包含 0（不随重复使用变坏），且 `DID(fatigue_reason_lead)` 包含 0 | 用时/读错**从一开始就差、保持稳定**而不变坏 |
| 4 | `familiarity_gain` | 熟悉后提升 | 至少一个玻璃臂：`DID(task_time_s)` 的 95% CI 下界 > 0（变快），或 `DID(readability_rating)` 的 95% CI 下界 > 0 且点估计 ≥ 0.05；且 `DID(choice_gap)` 点估计 ≥ 0；且 `DID(fatigue_reason_lead)` 的 95% CI 上界 ≥ 0 | 重复使用后**更快/更好读/更偏好**且不伴随疲劳线索 |
| 5 | `null_effect` | 无差异 | 以上均未命中；两个对比的 `DID(choice_gap)` 与 `DID(fatigue_reason_lead)` 的 95% CI 都包含 0；次要结果的显著项只列为探索性信号，不改变标签 | 无差异 ≠ 证明没有差异 |
| — | `unknown` / `inconclusive` | 未知 / 不确定 | 以上均未命中（如主结果 CI 不含 0 但未达规则阈值），或缺少 T_re、失访超限、没有有效样本 | 未知一律具名，不填零 |

**不能声称：** 未达显著性、区间跨 0、平局、弃判、缺独立锚点或合成数据，均不得称为「疲劳成立」或「熟悉后提升成立」。

## 离线演练结果（合成，非人类结果）

默认种子 `20261224`，每臂 240 名合成参与者（总 720），B=1000，`t0_completed_rate = 1.0`（三臂）。
`choice_gap` 的估计是 `full_screen_glass_vs_no_glass` 的正向化 DiD 与参与者级 bootstrap 95% 区间。

| 场景 | 预期标签 | 分类结果 | `DID(choice_gap)` | 95% CI | 关键支撑数字（full vs no_glass） | 命中规则 |
|---|---|---|---|---|---|---|
| `first_sight_dislike` | 初见不喜欢 | **初见不喜欢** | −0.0171 | [−0.1368, +0.0984] | T0 选择 0.250，Wilson [0.1994, 0.3084]（< 0.5）；`DID(fatigue_reason_lead)` −0.0172 [−0.0771, +0.0387] | `first_sight_dislike` |
| `usability_issue` | 可用性问题 | **可用性问题** | −0.0128 | [−0.1328, +0.0984] | T0 耗时差 +5.93 s [5.22, 6.64]；T0 出错率差 +0.425 [0.352, 0.503]；`DID(task_time_s)` −0.26 [−0.91, +0.38] 含 0 | `usability_issue` |
| `familiarity_gain` | 熟悉后提升 | **熟悉后提升** | +0.0859 | [−0.0384, +0.1973] | `DID(task_time_s)` +4.24 s [3.59, 4.88]（正向化=变快）；`DID(readability_rating)` +0.49 [0.38, 0.61]；疲劳线索 −0.0172 [−0.077, +0.039] | `familiarity_gain` |
| `fatigue` | 疲劳 | **疲劳** | **−0.2051** | **[−0.3236, −0.0911]** | `DID(fatigue_reason_lead)` −0.2844 [−0.3611, −0.2012]；`DID(readability_rating)` −0.65 [−0.79, −0.52]；no_glass 自身变化 +0.017 | `fatigue`（a 与 b 同时成立） |
| `null_effect` | 无差异 | **无差异** | −0.0128 | [−0.1328, +0.0984] | 主结果与疲劳线索区间全部含 0；次要结果（可读性评分）的显著项只记为探索性信号 | `null_effect` |

- 每个场景：`expected_label == classified_label`，`recovered=5/5`；`fatigue` 为反对照臂 `partial_glass` 同样为负
  （−0.163 [−0.275, −0.050]），约一半幅度。
- 每个场景的报告都带 `{scenario, expected_label, classified_label, estimate, ci, per_arm, rule_hits, synthetic: true,
  simulated: true, status: pending_real_audience, human_results: false, not_human_results: true, rehearsal_only: true,
  dataset_digest, report_digest}`；完整数字见 [`results/rehearsal-bundle.json`](results/rehearsal-bundle.json)。
- 跨种子稳健性（脚本手测，非测试）：种子 1、2、3、4、5 与默认种子 `20261224` 在 5 个场景上全部恢复原标签
  （在给 `usability_issue` 加上 T0 实际显著性下限 1.0 秒 / 0.05 出错率之后）。
- 换种子/换信号量级是否仍可恢复，取决于噪声模型：演练的 `tau`、标准差、基线写在 `protocol.json` 的
  `rehearsal_design.noise_model`，全部是合成参数，不代表任何真人分布。

## 为什么模拟评委/合成参与者永远不能代替人类结果

1. **循环论证**：演练数据由我们写入的 planted 偏移生成，分类器再把它读回来；它只能证明「规则 + 统计管线能区分这四类
   模式、且可复跑」，不能证明任何真实用户会疲劳或不疲劳。真实效果的大小、是否存在、对谁存在，只有真实受众能回答。
2. **协议的状态守卫**：`status_for_dataset` 对任何 `synthetic: true`（或没有真实受众四项证明）的数据集只返回
   `pending_real_audience`；`assert_no_auto_promotion` 拒绝任何把合成数据标成 `human_results` 或非待验证状态的报告
   （`synthetic_cannot_be_human`）；协议 `possible_values` 不含 `verified`/`confirmed`。
3. **模拟评委只做规则检查**：T09 的桩评委（`honest_oracle` 合格、`self_anchored` 仅建议）只用来复核
   「专业审美判断独立于个人偏好」这一条（`professional_judgment_check`，结果标 `simulated: true`），
   **不进入**个人偏好/疲劳的任何统计，也不作为人类结果。T05 分类器未校准，原因文本只输出「线索」，
   不构成校准后的疲劳判定。
4. **表格里没有「已验证」**：README、协议、报告、CLI 的默认输出一律写 `pending_real_audience` / 待验证。

## 真实运行需要什么（获准后，另一次工作）

- 书面**知情同意**（可随时退出，退出不扣报酬），伦理审查或组织内同等审批；
- **独立随机化服务**或密封序列，实验者不可预先知道分组；分析者对臂盲；
- **数据最小化**：不采集姓名、邮箱、电话、IP、设备标识；只存匿名编号、组别、时间点、任务耗时、量表与分类后的原因；
- 负责人授权并声明**绝对上限**（报酬、工时、费用），真实运行前写入新协议版本；
- 不把任何真实个人数据提交进本仓库；真实数据文件留在受控存储，本仓库只放脱敏聚合结果。

## 复跑的离线命令（不联网，不需要真实受众）

```sh
# 1. 协议摘要 + 待验证状态 + 真实运行所需清单（protocol-only 模式）
python3 -B experiments/taste/exposure/rehearse.py protocol

# 2. 五个合成场景的演练（文本表；或 --json / --out <file>）
python3 -B experiments/taste/exposure/rehearse.py rehearse --scenario all --seed 20261224
python3 -B experiments/taste/exposure/rehearse.py rehearse --scenario fatigue --seed 20261224 --json

# 3. 用同一分析管线分析一份参与者级数据集（合成或按 schema 导入）
python3 -B -c "import json,sys; sys.path.insert(0,'experiments/taste/exposure'); import exposure; open('/tmp/t10-dataset.json','w').write(json.dumps(exposure.simulate('fatigue', seed=20261224)))"
python3 -B experiments/taste/exposure/exposure.py analyze --data /tmp/t10-dataset.json

# 4. 原因文本 -> T05 taxonomy（只输出线索，未校准）
python3 -B experiments/taste/exposure/exposure.py classify --text "I am tired of glassmorphism everywhere"

# 5. 全部 41 个测试
python3 -B experiments/taste/exposure/tests/test_exposure.py

# 6. `make verify` 跑的同一条复跑命令：测试 + 协议摘要 + 两次演练逐字节比对 + 断言
sh experiments/taste/exposure/replay.sh
```

`replay.sh` 末行（可断言）：

```
taste-exposure-ok tests=41/41 scenarios=5 recovered=5 status=pending_real_audience synthetic=true digest=fe546f69b3e3
```

**联网与离线分开：** 本实验**全部离线**：无网络、无模型调用、无费用、无真实参与者、无真实个人数据、无墙钟
（测试用 AST 断言没有 `urllib`/`socket`/`http`/`requests`/`openai` 等导入，也没有 `datetime.now`/`time.time`）。
真实招募与数据采集需要单独授权的在线流程，不在本仓库内实现。

**输入版本：** 本实验只读消费的 9 个冻结文件记录在 [`samples/inputs.json`](samples/inputs.json)（T01 `taste.py` 与
`protocol.json`、T05 `fatigue/classify.py`、T08 `preference/exposure.py`、T09 `judge/` 的 `arena.py`/`calibrate.py`/
`judges.py`/`protocol.json`/`items/bank.json`），`replay.sh` 与测试校验其 sha256；任一变化即报 `input_version_mismatch`。

## 复用的兄弟实验（只消费，未修改）

| 来源 | 复用内容 |
|---|---|
| T01 `taste.py` | `canonical_json`、`canonical_digest`、`sha256_hex`、`private_content_hits`（私有数据扫描）、`SchemaChecker`（校验本实验三份 schema） |
| T05 `fatigue/classify.py` | `classify_comment`：把原因文本映射到 `fatigue / template_sameness / performance / readability / nostalgia / preference / unrelated / unknown`；输出恒为「线索」、`calibrated: false`，本实验只聚合疲劳类线索比例 |
| T08 `preference/exposure.py` | `decay_factor` 与 `DEFAULT_HALF_LIFE_DAYS`：报告 `exposure_weights_at_retest`（T_re 处的暴露衰减权重 T0 0.574 / T1 0.602 / T2 0.645 / T3 0.724 / T_re 1.0），不重写衰减数学 |
| T09 `judge/` | `arena.load_protocol/load_bank/run_bank`、`calibrate.evaluate/qualify`：用冻结题库和资格规则复核 `honest_oracle` 合格（独立锚点）而 `self_anchored` 仅建议（缺独立锚点）；结果标模拟，不进偏好/疲劳统计 |

## 测试覆盖（41 个，`taste exposure tests: 41/41 passed`）

- **`ProtocolTest`（10）**：sha256 校验；篡改后哈希变化且 `protocol_mismatch`；schema；必填预注册字段（受众、样本量、频次、退出条件、复测时间、结果、分析）；样本量公式手算与取整；三臂同内容同交互；fixture 摘要一致；时间表（初见/重复/间隔复测）；状态 `pending_real_audience` 与禁止模拟代替人类；输入版本清单与 `input_version_mismatch`。
- **`StatisticsTest`（8）**：百分位线性插值手算；Wilson 区间与 T09 一致 + 手算值；手工 fixture 的 DiD 与 bootstrap 区间（+1 → [1, 1]）；零均值对称区间；正向化符号（原生 +6 s → 正向化 −6）；缺复测记 unknown 不填零；空臂记 unknown；T0 完成率 < 90% 强制 `usability_issue`。
- **`RehearsalTest`（17）**：5 个场景全部恢复；每个场景的关键数字与命中规则；报告字段形状与 schema；合成标记传播到每个参与者与暴露；合成数据即使伪造真实字段仍为待验证、伪造 `verified`/`human_results` 被拒；确定性（同种子同摘要、异种子不同）；T08 衰减权重；T05 原因分类；T09 模拟评委独立性检查；未知场景与协议不匹配具名拒绝；私有数据扫描通过且非空转；无网络/无墙钟导入；Python 3.9 兼容检查。
- **`CliTest`（6）**：`protocol` 输出摘要 + 末行 `status=pending_real_audience`；`rehearse --json` 字段；`rehearse` 文本含状态与合成标记；`analyze` 往返与篡改拒绝；`classify`；未知场景非零退出。

## 限制

- **没有真实受众**：这是协议 + 离线演练，不是人类结果；`status` 为 `pending_real_audience`（待验证）。
- **fixture 是合成的**预订/报价卡片页，未在真实设备上渲染；三臂只改玻璃表面，真实页面可能有其他差异。
- **样本量公式依赖假设**（ρ=0.30、Δ=0.15、正态近似、未计多重比较的保守功效约 0.72–0.81）；真实相关与流失会改变功效。
- **阈值是预声明的**（0.05 效应阈值、1.0 秒 / 0.05 出错率的 T0 实际显著性下限、完成率 90% 覆盖线），未在真人数据上检验；修改需要新协议版本与哈希。
- **T05 分类器未校准**，原因分类只是线索；`fatigue_reason_lead` 只能作聚合线索，不能当作校准后的疲劳判定。
- **T09 模拟评委**只检查独立性规则，不是人类结果、也不参与本实验统计。
- **bootstrap 覆盖**依赖参与者级重采样与演练的 planted 噪声模型；演练全恢复不等于真实数据一定可区分四类。
- 本实验不能证明或反驳玻璃拟态的普遍效果；只适用于本 fixture、本受众与预注册时间表。
