# VER-02 · 盲测验收规则候选并支持回退（issue #158）

**结论：规则候选 `cand-fix` 在冻结留出集上通过全部冻结检查，状态为 `promote_eligible`（可交由人决定是否启用），
生产启用仍需人工决定；`auto_adopt` 恒被拒绝。** 同一批 5 个候选里，`cand-memorize-old`（只记住推导用的旧案例）、
`cand-constant-reject`（一律拒绝）、`cand-escalate-all`（一律转人工）与 `cand-fix-plus-overreach`（把 stale 证据
过度收紧为 fail）都被留出指标拦下，判定 `rejected`。回退演练：应用 `cand-fix` 后版本摘要变化，触发
`severe_missed_verification_increase` 后回退，恢复旧版本 `ver-v1` 的同一 sha256 摘要（`6f6a7874…`），
`rollback_ok=true`。

本次自包含实现：#157 尚未合入，按 issue 要求使用**冻结的合成输入**，不导入 `experiments/ver-01`；
不改任何产品 CLI，不触碰真实 `~/.harness`。

## 冻结协议与输入（运行前写定）

`protocol.json`（sha256 `0981218eb637dcadfda14a43eb0f2bf8166552e4eeaf3f175239821fc9463bdf`）在第一次运行前写定，
其摘要记在 `results/summary.json`、`results/derivation.json`、`results/auto-adopt.json`、`results/rollback-drill.json`
以及每份 `results/decisions/*.json`、`results/evaluations/*.json` 中，并由测试校验。协议同时记录每个冻结输入的
sha256，`verifier.verify_frozen_inputs` 在每次运行开始时核对；测试会篡改一份副本来确认它报错。

| 输入 | 路径 | sha256 |
|---|---|---|
| 推导集（12 例） | [`samples/training/cases.json`](samples/training/cases.json) | `c12bd3357e2b7d8d8a40d9febe10e875ae73199bf920b7cd808f1501d6b8fd4f` |
| 推导集答案 | [`samples/training/answers.json`](samples/training/answers.json) | `d51067ee86daa90db9da1f21df538fd5c9f4068b76e56018e8cca7ff5b0f2925` |
| 已归因错误（6 条） | [`samples/training/attribution.json`](samples/training/attribution.json) | `4d3b6cea4a645c0e4d316b7bda07bf9ae9fd73012706ad124e5467bff55b764a` |
| 留出集（16 例，验收方持有） | [`samples/holdout/cases.json`](samples/holdout/cases.json) | `941a591a8e4c39e6f81125e383ea0c57d2651f224a0bc2fc5a041fdf26c197f0` |
| 留出答案（仅验收方读取） | [`samples/holdout/answer_key.json`](samples/holdout/answer_key.json) | `b842f09a6ef4eab3101ab92ad67637e5f5068c7be3fc677912fd53a6a8f6ff81` |
| 旧规则版本 `ver-v1` | [`versions/old-v1.json`](versions/old-v1.json) | `a0f54e49d6be06552d386570b15407fb8a25c1e3578aab6505540526429d356a` |

- **冻结预算**（`protocol.json` 的 `budget`）：最多 6 个候选；每个候选最多 16 个留出样本；总配对数上限 96；
  验收判定次数上限 192；每次人工升级折算 6.0 人工分钟；单个候选用在人工升级上的分钟上限 120.0。
  本次实跑 5 个候选 × 16 例 = 80 对（160 次判定），在预算内；超限时 `run.check_budget` 会在运行前直接拒绝，
  `test_budget_refuses_oversized_runs_before_running` 覆盖。
- **冻结阈值**（`thresholds`）：留出样本 ≥ 16 且可判定样本 ≥ 16；漏验率 ≤ 0.05 且相对旧版不得增加；
  严重漏验增加定义为漏验率增加 ≥ 0.05 **或** 严重（critical）漏验数增加 > 0；误拒率 ≤ 0.05 且不得增加；
  把 insufficient 判成 fail 的比率不得增加（上限 0）；人工升级率增加 ≤ 0.20；错误数必须严格少于旧版；
  不允许 `auto_adopt`，生产启用必须有人工决定。
- **损失顺序**（`loss_order`，与 `verifier.LOSS_WEIGHTS` 逐项相等）：严重漏验 5 > 漏验 4 > 误拒 3 >
  失败被转人工 2 = 应通过却转人工 2 > 把 insufficient 判成 fail 1 > 正确 0。
- **推导与留出不相交**（`disjointness`）：按案例 id 与输入指纹（sha256）双重重叠检查，`training ∩ holdout = ∅`。
  留出案例文件本身不含期望判定；`derive.py` 只读推导集，测试把 `samples/holdout` 整目录删掉后重跑 `derive.py`，
  产出的候选与原来逐字节相同，证明候选推导从未读取留出。

## 从已归因错误生成候选

`samples/training/attribution.json` 以 #157（VER-01）的形态给出冻结的合成已归因错误，并遵循同两条口径：
`missing_evidence` 与 `requirement_change` **不计作验证器错误**；相同 `(case_id, class, rule_version)` 的重复报告只计一次。

| 错误 ID | 案例 | 类别 | 归属规则 / 修复 | 是否计入 |
|---|---|---|---|---|
| A-01 | T-01 | false_accept（critical） | 缺少验证记录落到 pass → 新规则 `missing-verification`（缺 `verify_exit_code` 判 fail） | 是 |
| A-02 | T-02 | false_accept（critical） | 认领与清单不一致未检查 → 新规则 `claim-mismatch` 判 fail | 是 |
| A-03 | T-11 | false_reject | 已授权的人工覆盖被拒 → 新规则 `authorized-override-allowed` 判 pass，并移除 `authorized-override-rejected` | 是 |
| A-04 | T-07 | missing_evidence | 证据缺失本应 insufficient，且确为 insufficient；是产出方缺证，不是验证器错误 | 否 |
| A-05 | T-08 | requirement_change | 运行后需求变更；验证器按冻结需求执行，不是验证器错误 | 否 |
| A-06 | T-01 | false_accept（重复） | 与 A-01 相同 `(case_id, class, rule_version)`，去重 | 否（重复） |

`derive.py` 从计数后的 3 条错误生成 5 个候选（`results/derivation.json` 记录来源错误、去重与忽略项）：

| 候选 | 来源 | 说明 |
|---|---|---|
| `cand-fix` | 计数后的 3 条修复 | 只应用被归因错误点名的规则：补 `missing-verification`、`claim-mismatch`，以 `authorized-override-allowed` 取代误拒规则 |
| `cand-fix-plus-overreach` | 同上 + 外推 | 在正确修复上把 stale 证据从 insufficient 收紧为 fail（没有被任何归因错误点名） |
| `cand-memorize-old` | 推导集 id 与指纹 | **只记住旧案例**：按训练案例 id 硬编码判定，未见案例退回旧规则 |
| `cand-constant-reject` | 无 | **一律拒绝**：无条件 `fail` |
| `cand-escalate-all` | 无 | 一律转人工：无条件 `insufficient` |

## 盲测与留出结果

盲测（`blind.py`）：逐案例由 `sha256(protocol_sha256 + ":" + case_id)` 的首位决定 A/B 对应旧版还是候选
（本批 7 例 `A=旧`、9 例 `A=候选`）；判定方只看到期望判定与两个无标签判定 A/B（`judge` 的输入中没有任何版本身份），
逐例判断哪个更好并给两者归类，所有 16 条判定**封存后才解盲**（`sealed_judgements` 与 `unblinding` 分开放）。
测试验证盲序确定且平衡、封存记录不含 `old`/`candidate`、换一套盲序不改变结果。

留出集 16 例：8 例应 pass（H-01..H-08）、5 例应 fail（H-09..H-13，其中 H-09/H-10 为 critical）、
3 例应 insufficient（H-14..H-16）。旧版 `ver-v1`：错误 4（漏验 2，均为 critical；误拒 2，已授权覆盖被拒）、
转人工 3（人工分钟 18.0）。

| 候选 | 错误数（旧→新） | 漏验 Δ（计/率） | 严重漏验 Δ | 误拒 Δ（计/率） | 人工升级 Δ（计/率） | 人工分钟 Δ | 判定 | 主要原因 |
|---|---|---|---|---|---|---|---|---|
| `cand-fix` | 4 → **0** | −2 / −0.125 | −2 | −2 / −0.125 | 0 / 0.000 | 0.0 | **promote_eligible** | 全部冻结检查通过 |
| `cand-fix-plus-overreach` | 4 → 1 | −2 / −0.125 | −2 | −2 / −0.125 | −1 / −0.0625 | −6.0 | rejected | 把 insufficient 判成 fail 的比率 +0.0625 > 上限 0 |
| `cand-memorize-old` | 4 → 4 | 0 / 0.000 | 0 | 0 / 0.000 | 0 / 0.000 | 0.0 | rejected | 漏验率 0.125 > 0.05；误拒率 0.125 > 0.05；错误数未严格减少 |
| `cand-constant-reject` | 4 → 11 | −2 / −0.125 | −2 | +6 / +0.375 | −3 / −0.1875 | −18.0 | rejected | 误拒率 0.50 > 0.05 且增加；insufficient→fail 增加 0.1875 > 0；错误数 11 > 4 |
| `cand-escalate-all` | 4 → 13 | −2 / −0.125 | −2 | −2 / −0.125 | +13 / +0.8125 | +78.0 | rejected | 人工升级率增加 0.8125 > 0.20；错误数 13 > 4 |

- `cand-memorize-old` 在它记住的 12 个训练案例上 12/12 全对（测试逐例核对），但在从未见过的 16 个留出案例上
  与旧版完全相同（4 个错误），被留出指标拦下——只记住旧案例通不过盲测。
- `cand-constant-reject` 确实把漏验降到 0（它几乎不放过任何东西），但代价是 8 个应通过的案例被判 fail、3 个
  应 insufficient 的被判 fail，由误拒率与 insufficient→fail 两道阈值拦下。
- `cand-escalate-all` 没有任何判定错误（漏验 0、误拒 0），但把 16 个案例全部送人工，人工升级率 +0.8125、
  人工分钟 +78.0，由人工升级阈值与预算上限拦下。
- 报告的三项必报指标是：**漏验**（`missed_verification_count/rate`）、**误拒**（`false_reject_count/rate`）、
  **人力变化**（`human_escalation_count/rate` 与 `human_minutes`），见每个候选的 `delta` 与 `old_summary`/`new_summary`。

## 晋级规则、人工决定与回退演练

判定顺序（`protocol.json` 的 `decision_rule`，`decision.evaluate_candidate` 实现）：

1. **完整性**：候选摘要必须不同于旧版；留出必须与推导集不相交；判定必须先封存后解盲；否则 `cannot_promote`。
2. **证据充分**：留出 ≥ 16 例、可判定 ≥ 16 例、每例期望判定已知；否则 `cannot_promote`（证据不足不得晋级）。
3. **严重漏验增加**：漏验率增加 ≥ 0.05 或 critical 漏验数增加 > 0 → `rejected`。
4. **阈值**：漏验率、误拒率、insufficient→fail 增加、人工升级率、人工分钟预算、错误数严格减少；未过 → `rejected`。
5. 全部通过 → `promote_eligible`，但 `production_enabled=false`、`human_decision_required=true`。

- **`auto_adopt` 恒被拒绝**：`decision.auto_adopt` 永远返回 `refused=true, allowed=false, production_enabled=false`，
  记录在 `results/auto-adopt.json`。
- **生产启用保留人工决定**：`lifecycle.apply_candidate` 在没有人工决定、决定为 `auto_adopt`、决定者空白、决定为
  decline、或协议摘要求不符时都拒绝；`production=True` 时模拟决定（`simulated: true`）也会被拒绝。
  `test_approved_human_decision_applies_in_production` 显示只有真实记录的批准决定才能启用。
- **回退演练**（`results/rollback-drill.json`、`results/rollback-drill.state.json`）：
  1. 初始激活 `ver-v1`，摘要 `6f6a7874e1d21febf6804260ad83e20a100c98a21db9f31b051f1f7c0f53588a`。
  2. `auto_adopt` 被拒；用模拟决定尝试 `production=True` 被拒（`applied=false`，激活版本未变）。
  3. 在模拟的**非生产**人工决定下应用 `cand-fix`：`applied=true`、`production_enabled=false`，激活摘要变为
     `01f2981e895b86169c2ef2a0d438b76a9780655156a60fa08871c578f63f6501`（与旧版不同）。
  4. 模拟启用后复测：2 个 critical 与 1 个普通 fail 案例漏验（变成 pass），漏验率 +0.0625，触发
     `severe_missed_verification_increase` 与 `missed_verification_rate_above_max`。
  5. 触发回退：`rolled_back=true`，恢复 `ver-v1` 与旧摘要 `6f6a7874…`，`previous` 清空，状态校验无问题。
  6. 拒绝场景：无触发码或协议摘要不符时 `rollback` 不动作且激活版本保持不变。

## 复现命令

从仓库根目录运行（离线、只用标准库 Python，不调用网络或模型，不触碰真实 `~/.harness`）：

```sh
sh experiments/ver-02/replay.sh
```

末行可断言：

```text
ver02-replay-ok tests=54/54 candidates=5 accepted=1 rejected=4 rollback_ok=true
```

带 `VER02_OUT=<目录>` 时，脚本把结果写到该目录并与已提交的 `results/` 逐字节比对，不覆盖受版本控制的文件；
`rust/tests/ver_02.rs` 就是这样在 `make verify` 中运行它的。单独运行：

```sh
python3 experiments/ver-02/run.py --out /tmp/ver02-out
python3 experiments/ver-02/tests/test_ver02.py
```

在 `make verify` 中运行：`cargo test --test ver_02`（`rust/tests/ver_02.rs` 运行上面的 54 个测试与回放，并要求
回放末行与关键结果行）。

## 对应 issue #158 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 从已归因错误生成规则候选 | `derive.py`、`samples/training/attribution.json`；只计验证器错误、去重、忽略缺证与需求变更 | `test_attribution_counts_only_verifier_errors_and_dedupes`、`test_candidate_rules_come_from_the_attributed_fixes`、`test_hardcoded_and_constant_reject_candidates_are_present` |
| 验收方隔离的新样本，与推导案例不相交 | `samples/holdout/`（验收方持有，案例与答案分离）；`verifier.disjointness` 按 id + 指纹校验；`derive.py` 在删除 holdout 后仍逐字节相同 | `test_holdout_is_disjoint_from_training_by_id_and_fingerprint`、`test_overlap_is_detected`、`test_derive_never_reads_the_holdout`、`test_holdout_cases_file_carries_no_expected_verdict` |
| 预先冻结预算与阈值 | `protocol.json` 的 `budget`、`thresholds`、`loss_order` 及输入 sha256；运行前预算检查；篡改检测 | `test_protocol_is_frozen_and_hashed`、`test_frozen_inputs_match_their_recorded_sha256`、`test_tampered_frozen_input_is_reported`、`test_protocol_freezes_budget_and_thresholds_before_running`、`test_budget_refuses_oversized_runs_before_running`、`test_committed_run_stays_within_budget` |
| 拦下只记住旧案例和一律拒绝的候选 | `cand-memorize-old`（训练 12/12 对、留出 4 错）`rejected`；`cand-constant-reject`（误拒 8、insufficient→fail 3）`rejected`；另有 `cand-escalate-all` 与过度收紧的 `cand-fix-plus-overreach` 亦 `rejected` | `test_hardcoded_candidate_memorizes_training_but_fails_holdout`、`test_constant_reject_candidate_is_caught_by_holdout_metrics`、`test_escalate_everything_candidate_is_caught_by_human_escalation`、`test_overreach_candidate_is_rejected_by_the_denied_insufficient_threshold` |
| 报告漏验、误拒和人力变化 | 每个候选的 `old_summary`/`new_summary`/`delta`（漏验、误拒、人工升级计数与比率、人工分钟） | `test_honest_fix_is_promote_eligible_with_reported_deltas`、`test_committed_summary_matches_driver_outcomes`、`test_summary_rows_report_all_three_required_metrics` |
| 严重漏验增加或证据不足不得晋级 | `decision.evaluate_candidate` 的严重漏验检查与证据充分性检查 | `test_severe_missed_verification_increase_is_rejected`、`test_single_new_critical_miss_is_severe`、`test_insufficient_evidence_small_holdout_cannot_promote`、`test_unknown_expected_verdict_makes_evidence_insufficient`、`test_unchanged_candidate_cannot_promote` |
| 生产启用保留人工决定，`auto_adopt` 被拒 | `decision.auto_adopt`、`lifecycle.apply_candidate`/`check_human_decision`；`results/auto-adopt.json` | `test_auto_adopt_is_always_refused`、`test_promote_eligible_never_enables_production`、`test_apply_requires_a_recorded_human_decision`、`test_approved_human_decision_applies_in_production`、`test_simulated_decision_cannot_enable_production` |
| 至少一次候选评估和回退演练，回退恢复旧版本摘要 | `results/evaluations/`、`results/decisions/`、`results/rollback-drill.json`（应用 → 摘要变化 → 触发 → 恢复 `ver-v1` 同摘要） | `test_rollback_restores_the_old_id_and_digest`、`test_committed_drill_applies_then_rolls_back`、`test_drill_refuses_auto_adopt_and_simulated_production_enablement`、`test_committed_summary_reports_rollback_ok` |
| 盲测新旧版本 | `blind.py`：逐例盲序、无标签判定、封存后解盲 | `test_arm_order_is_deterministic_and_balanced`、`test_judge_only_sees_expected_and_unlabeled_verdicts`、`test_sealed_judgements_are_blind_and_unblind_back`、`test_blind_order_does_not_change_the_result` |

## 限制与不做什么

- **合成输入，不是生产实测**：推导集、留出集、已归因错误均为冻结的合成样例；本实验验证的是盲测、拦截与回退机制，
  不声称任何规则版本已在真实流量上改善漏验率或减少人力。
- **#157 未合入**：归因输入按 VER-01 的形态冻结在 `samples/training/attribution.json`，未导入 `experiments/ver-01`；
  #157 合入后可把其真实复现案例替换进推导集，协议、盲测与判定规则不变。
- **规则表达力有限**：规则是「条件 → 判定」的声明式列表，不支持统计或模型判定；本次只评测 5 个候选。
- **生产启用不在本实验内**：`promote_eligible` 只表示通过冻结门槛，是否启用由人决定；本实验不修改任何产品命令或状态。
- **回退演练是状态机演练**：在 `results/rollback-drill.state.json` 上应用与回退，演练中的人工决定标为 `simulated`，
  不构成生产启用；未接入真实部署。
