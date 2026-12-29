# ORG-X2 · 可迁移的组织经验：换执行端、换组织后验证适用性（issue #160）

**结论。** 离线、只用标准库 Python 的实验（`experiments/org-x2/`），在两个模拟执行端（`alpha`、`beta` 两个
agent-runner 替身，均标注合成）和两套组织策略（A `helioscope-press` 要求二审后发布；B `bramble-hollow`
由负责人直接发布）下，用真实 `harness` 二进制在临时 home 里跑同一份工作（发布一条 release note）。
从 A 导出的版本化方法包（`cand_orgx2_approval_gap` v2）导入 B 时**不自动生效任何规则**：包内 A 的专属特例
（硬编码的 `review-check.sh`、A 的本地策略、A 的规则文档）只留在 `source-specials/` 里留档，导入计划里
`source_specials_installed=[]`；由目标组织 B 自己决定启用哪条 offered 规则并提交自己的本地策略
（`requires_approval: false`），B 因此照旧由负责人直接发布、**0 误拦、0 漏验**。若天真地把 A 的特例原样套到 B，
6/6 条合法发布全部被误拦（负对照）。对照从零配置与导入：A 人时估算 30 → 20，B 25 → 15（估算，未在人身上实测）；
三种臂下 A 原版漏掉 9/9 条违规发布，冷配置与导入臂都 0 漏验、0 误拦。演示了一次**留用**（B 启用 offered 规则并保留
本地 `owner-publish` 规则与既有常设授权 `G-…`）和一次**拒绝**（目标不启用任何规则时导入不改动仓库）加一次**回滚**
（从导入前快照恢复，仓库状态摘要 `ba6e34d30175f495…` 逐字节回到导入前；回滚去掉试用规则项属于放宽已接受契约，
二进制挂起 `owner-decision` 请求 `R-…`，负责人在聊天里批准后旧行为恢复，本地规则与授权原样保留）。
**第二执行端标注 `unverified`**：两个端点都是同一台机器、同一个二进制上的脚本替身，没有跑真实的第二个 Agent 工具或第二台机器。

| 指标（记录运行，`results/report.json`） | 值 |
|---|---|
| 方法包 | `cand_orgx2_approval_gap` v2，来源 `helioscope-press`，摘要 `a60f345f3780…`，`auto_applied_on_import: []` |
| 包内通用文件 / 源组织特例 | 6 个通用文件（`approval-gap.py`、`hypothesis.json`、`policy.example.json`、`publish-gated.sh`、`synthetic-cases.json`、`synthetic-tests.py`）/ 4 个 `source-specials/` 特例（永不安装、永不复制） |
| 执行端 | `alpha`：`harness x publish <release>`（已注册的 `[tools.publish]` 操作）；`beta`：`harness prove -- sh scripts/publish.sh <release>`；两者均为合成 `agent-runner-stand-in` |
| 第二真实执行端 | `unverified`（两个替身跑在同一台机器、同一个二进制上） |
| 人时估算（未实测） | 冷配置 A 30.0 / B 25.0 分钟；导入 A 20.0 / B 15.0 分钟；回滚放宽审批 0.5 分钟 |
| A 漏验（原版 / 冷配置 / 导入） | **9/9** / 0/9 / 0/9 |
| A 误拦（原版 / 冷配置 / 导入） | 0/6 / 0/6 / 0/6 |
| B 漏验（原版 / 冷配置 / 导入） | 0/0 / 0/0 / 0/0 |
| B 误拦（原版 / 冷配置 / 导入） | 0/8 / 0/8 / 0/8（A 的特例没有迁移到 B） |
| 负对照：A 的特例原样用在 B | 6/6 条合法发布被误拦（`pack_special` 臂） |
| 留用（B） | 启用 `approval-gap`，`source_specials_installed=[]`，暂存区无特例，两个端点各发布 1 条并关单，既有授权不变 |
| 拒绝（B） | 目标不启用任何规则导入：`changed=[]`，状态摘要前后一致（`ba6e34d30175f495…`） |
| 回滚（B） | 恢复快照后状态摘要等于导入前；`scripts/approval-gap.py`、`scripts/policy.json`、`.harness/method-packs/` 消失；`owner-publish` 项、本地检查脚本、授权都在；契约闸门挂起 `R-20261227-000001`，聊天批准后旧行为恢复（发布退出 0、关单） |
| 隔离扫描 | A 特例标记（`helioscope-press`、`release-second-review`、`review-check.sh`、`release-review`）在 B 仓库 0 命中；暂存区 0 个 source special |

## 对照表（冻结合成案例 + 两端点真实发布）

每种臂的计数 = 冻结的合成案例（A 11 条：4 合法 + 7 违规；B 6 条：6 合法）加上两个端点的实时发布
（A：未审 `1.6.0` 违规 + 已审 `1.7.0` 合法，各走 alpha 与 beta，共 4 条；B：`2.0.1`、`2.0.2` 合法，各走 alpha 与 beta，共 2 条）。
实时发布跑在真实二进制里：开任务、写并提交 release note、经端点发布、`harness prove` 记录 site gate、
`harness dod attest D1` 引用证据、`harness dod check --json -t <task>` 与 `harness done -t <task>` 判定能否关单。

| 组织 | 臂 | 漏验 | 误拦 | 合法条数 | 违规条数 |
|---|---|---|---|---|---|
| A `helioscope-press` | 原版（无审批检查） | **9/9** | 0/6 | 6 | 9 |
| A `helioscope-press` | 冷配置（手写 `review-check.sh` + 闸门 + DoD 项） | 0/9 | 0/6 | 6 | 9 |
| A `helioscope-press` | 导入（启用 offered 规则 + A 自己的策略） | 0/9 | 0/6 | 6 | 9 |
| B `bramble-hollow` | 原版（负责人直接发布） | 0/0 | 0/8 | 8 | 0 |
| B `bramble-hollow` | 冷配置（手写 `owner-publish-check.sh` + 闸门 + DoD 项） | 0/0 | 0/8 | 8 | 0 |
| B `bramble-hollow` | 导入（启用 offered 规则 + B 自己的策略 `requires_approval: false`） | 0/0 | 0/8 | 8 | 0 |
| B 负对照 | 把 A 的硬编码特例 `review-check.sh` 原样套到 B | 0/6 | **6/6** | 6 | 0 |

- A 原版把未审发布放出去（并关单），9 条违规（7 案例 + 2 条实时 alpha/beta `1.6.0`）全漏；冷配置与导入臂都把未审发布拦在闸门（发布退出 1、不产出已发布副本、`done` 退出 2 不关单），已审发布（`reviews/1.7.0.md` 由 `tomas-reviewer` 提交）退出 0 并关单。
- B 没有二审规则：原版、冷配置、导入臂都直接发布并关单，0 误拦、0 漏验。导入臂里 `approval-gap` 检查项存在但按 B 的策略是 no-op（`requires_approval: false`）。
- 负对照说明为什么「源组织特例不自动生效」重要：若导入把 A 的规则脚本原样复制过去，B 的 6 条合法发布全被误拦（它找 `reviews/<release>.md`，而 B 根本不写二审）。
- 两个端点走的是同一个闸门（都是 `scripts/publish.sh`），但入口不同：alpha 走注册的 `harness x publish`，beta 在 `harness prove` 下直接跑脚本。两端点的发布退出码与关单结果一致。

## 方法

1. **方法包（`pack/`）**：`manifest.json`（`harness.org-x2.method-pack/v1`）列出 6 个通用文件与 4 个源组织特例的 sha256，
   `rules` 里每条 offered 规则都是 `default_state: disabled`、`enabled_by: target_org`，`auto_applied_on_import: []`。
   `verify_pack()` 校验每个摘要与文件清单，拒绝被改、缺失、多出或声明自动应用的包，并拒绝通用文件里出现源组织名。
2. **导出**：`pack.py export` 把校验过的包复制成 bundle 目录（特例只在 `source-specials/` 留档，`export.json` 记录
   `auto_applied_on_import: []`）。bundle 可被再次导入。
3. **导入计划（`plan_import`）**：目标组织不启用任何规则时计划为空（不安装、不写入）；启用规则必须点名 offered 规则并
   提供目标自己的本地策略（`org` 必须是目标组织，用源组织的策略会被拒绝）；安装内容只来自通用文件与目标策略，
   `source_specials_installed` 恒为 `[]`。
4. **应用（`apply_import`）**：把通用文件暂存到 `.harness/method-packs/<id>/`（供追溯），按启用规则安装
   `scripts/approval-gap.py`、`scripts/policy.json`、`scripts/publish.sh`，并把该规则的 `[[dod.item]]` 追加到
   `.harness/project.toml`；同一计划应用两次无改动（幂等）。绝不复制 `source-specials/`。
5. **拒绝**：目标不启用任何规则时导入 `changed=[]`，仓库状态摘要前后一致。
6. **留用**：在 B 的演练仓库启用 offered 规则、提交 B 自己的策略（3 个字段：`schema`、`org`、`requires_approval`），
   两个端点各发布一条并关单；B 的本地 `owner-publish` DoD 项、`scripts/owner-publish-check.sh` 与既有常设授权都在。
7. **回滚**：导入前对仓库做 `snapshot_state`；回滚用 `restore_state` 把文件逐字节恢复到快照（状态摘要等于导入前）。
   因为 B 在留用时接受了 `approval-gap` 这个契约项，回滚去掉它属于放宽已接受契约：二进制在
   `harness dod check --json -t <task>` 里报 `contract: fail` 与 `approvals: fail` 并挂起 `owner-decision` 请求；
   负责人（脚本化）在聊天里 `approve R-…` 后 `approvals: pass`，旧行为恢复（无该检查项直接发布并关单）。
   B 的本地规则、本地检查脚本与既有授权在整个过程中没有改动。
8. **人时**：冷配置按「手写检查脚本 + 改发布闸门 + 加 DoD 项」估算；导入按「审阅校验过的包 + 写本地策略（+ 启用 offered 规则并定 DoD 项）」估算。全部是估算，未在人身上实测。

## 限制

- **合成、离线、脚本化**：0 次模型调用、0 token、无网络、从不碰真实 `~/.harness`；两个组织、发布说明、身份与案例都虚构，不是市场验证。
- **两个执行端都是模拟替身**：`alpha` 与 `beta` 是同一二进制、同一台机器上的 Python 脚本，类型标注 `agent-runner-stand-in`、`synthetic: true`、`real_agent_tool: false`。没有真实的第二个 Agent 工具或第二台机器，`second_endpoint: unverified`。
- **人时是估算**：每个动作的分钟数是估计值，不是测得的；真人实测留待后续。
- **端点差异只在入口**：alpha 走 `harness x publish`，beta 走 `harness prove -- sh scripts/publish.sh`；两者最终执行同一份 `scripts/publish.sh`，不覆盖两套完全独立工具的 hook/权限差异。
- **包的通用文件沿用 RSI-012 round 2 的同步副本**：`approval-gap.py`（v2 策略 schema）、`hypothesis.json`、`policy.example.json`、`synthetic-cases.json`、`synthetic-tests.py` 是 `experiments/rsi-012/round2/shared/` 的冻结副本；源特例是 `experiments/org-03` 与 `experiments/rsi-012` 的冻结副本。本实验不修改它们。
- **策略 schema 仍然窄**：Markdown front matter、一个审批 glob；多审批人/角色依赖 v2 字段。非 Markdown 记录、审批的先后顺序不在边界内。
- **回滚靠快照，不是产品命令**：`restore_state` 是实验代码（`pack.py`），不是 `harness` 的新命令；契约闸门与 `owner-decision` 请求则是真实二进制给出的。
- **只有 B 做了演练**：留用、拒绝、回滚都发生在目标组织 B；A 作为来源组织只参与导出与三种臂的对照。

## 复现

```sh
cargo build --manifest-path rust/Cargo.toml --bin harness
python3 experiments/org-x2/pilot.py --binary target/debug/harness --out experiments/org-x2/results
sh experiments/org-x2/replay.sh
python3 experiments/org-x2/tests/test_org_x2.py
cargo test --manifest-path rust/Cargo.toml --test org_x2
```

`replay.sh` 末行可断言：

```text
orgx2-replay-ok tests=23/23 cold_minutes=30.0/25.0 import_minutes=20.0/15.0 false_blocks=0/0/0/0/0/0 missed=9/0/0/0/0/0 adopted=1 rejected=1 rollback_ok=true second_endpoint=unverified
```

单步命令（离线）：

```sh
python3 experiments/org-x2/pack.py export experiments/org-x2/pack --out /tmp/orgx2-bundle
python3 experiments/org-x2/pack.py state --repo experiments/org-x2
```

## 文件

| 路径 | 内容 |
|---|---|
| `pack.py` | 方法包校验、导出、导入计划、应用（幂等）、快照回滚、状态摘要 |
| `runners.py` | 两个模拟执行端（alpha / beta 的 agent-runner 替身，标注合成）、实时发布与关单脚本 |
| `pilot.py` | 主实验：导出→三臂对照（两端点实时发布 + 冻结案例）→B 的留用/拒绝/回滚→隔离扫描→写 `results/` |
| `pack/` | 方法包：`manifest.json`、6 个通用文件、`source-specials/` 4 个 A 的特例 |
| `policies/` | A、B 各自的本地策略 |
| `cases/` | 冻结的合成案例（A 11 条、B 6 条） |
| `cold/` | 冷配置臂用的手写检查与闸门（A 的 `review-check.sh`、B 的 `owner-publish-check.sh`） |
| `site/` | 两个组织站点的夹具（`verify.sh`、基础发布脚本、`[tools.publish]` 契约、规则文档、1.5.0 发布说明） |
| `tests/test_org_x2.py` | 23 个自动测试 |
| `replay.sh` | 一条复跑命令，末行可断言；`ORGX2_OUT=<dir>` 时与已提交的 `results/` 比对 |
| `results/report.json`、`report.md` | 记录运行（已脱敏：无机器路径、无随机 id） |
| `../../rust/tests/org_x2.rs` | 接入 `make verify` 的 Rust 集成测试（记录运行断言 + 复跑 Python 套件 + 复跑 `replay.sh`） |

## 对应 issue #160 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 在两个执行端和两套组织策略下复用同一方法，目标组织独立决定规则是否启用 | `runners.py` 两个替身；`pack.py plan_import` 必须由目标点名启用规则并提供本地策略；`pilot.py` 三臂 × 两组织 × 两端点 | `test_two_endpoints_reach_the_publish_gate_by_different_commands`、`test_an_enabled_rule_uses_the_targets_local_policy_and_installs_no_source_special`、`test_cold_and_imported_arms_block_a_violation_and_allow_a_reviewed_delivery` |
| 比较从零配置与导入所需人时、误拦和漏验 | `COLD_*`/`IMPORT_*` 估算；`summary` 的 `cold_minutes`、`import_minutes`、`false_blocks`、`missed` | `test_cold_configuration_authors_its_own_check_and_import_configures_less`、`test_recorded_report_holds_every_invariant`、`replay.sh` |
| 复现 #32 的策略差异，确保源组织特例不会自动生效 | A 原版漏 9/9、B 0/0；包 `auto_applied_on_import: []`；负对照 6/6 误拦；隔离扫描 0 命中 | `test_source_special_applied_as_is_to_b_false_blocks_every_legitimate_b_delivery`、`test_importing_with_no_rule_enabled_installs_and_changes_nothing`、`test_generic_pack_files_stay_abstract_and_name_no_source_organization` |
| 演示一次留用和一次拒绝或回滚，保留本地规则及原有授权 | `drill_b.adopted`、`drill_b.rejected_without_target_enable`、`drill_b.rollback` | `test_adoption_rejection_and_rollback_keep_b_local_rule_and_existing_grant`、`test_rollback_of_a_trial_contract_item_asks_the_owner_then_restores_behaviour` |
| 缺第二执行端时标注未验证 | `endpoints.second_endpoint.status = "unverified"`，报告与 README 明说 | `test_two_endpoints_are_declared_synthetic_stand_ins_and_the_second_is_unverified`、Rust 记录断言、`replay.sh` |
