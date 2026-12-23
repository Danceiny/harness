# Taste RSI T08 · 隔离个人偏好、实际暴露与专业审美判断（issue #148）

**结论：** 在 `experiments/taste/preference/` 下落地了四类版本化记录（`harness.taste.preference/v1`、
`harness.taste.exposure/v1`、`harness.taste.professional_judgment/v1`、`harness.taste.exploration/v1`）、
一个按 `(scope, owner_id, project_id)` 严格隔离命名空间的文件存储 `PreferenceStore`、近期暴露/衰减/置信度计算、
inbox 反馈作用域路由、过期/撤销/重新探索机制、离线 CLI、合成样例场景（2 个用户、2 个项目、1 个公开样本）、
56 个自动测试与一条可断言的复跑命令 `replay.sh`，并接入 `make verify`（`rust/tests/taste.rs`）。
未授权写入一律 `unauthorized` 拒绝；跨用户/跨项目读写一律具名拒绝；生成未展示不计暴露；用户拒绝一次不降低专业评价；
品牌一致性不自动判疲劳；过期与撤销立即移出 brief；`reexplore` 只把条目作为低置信度探索候选重新暴露。
本实验只做 T08：未改 Rust 产品代码、未改 CLI 语法、未改 T01 文件、未改 T02/T05 的 `history.py`/`snapshots/`/`fatigue/`、
未联网、未调用模型、未使用真实个人数据、未写真实 `~/.harness`。

## 交付物

| 文件 | 内容 |
|---|---|
| [`schema/preference.json`](schema/preference.json) | `harness.taste.preference/v1`：偏好记录；`kind` 四选一（`explicit_requirement` / `task_constraint` / `project_standard` / `inferred_preference`），`polarity`（`prefer`/`avoid`）、`source`、`scope`（`user`/`project`/`public_sample`）、`owner_id`、`project_id`、`scenes`、`task_id`、`authorized` + `authorization_ref`、`created_at`、`expires_at`、`decay`、`revoked`/`revoked_at`/`revoked_reason`、`confidence`（仅推断偏好）、`synthetic` |
| [`schema/exposure.json`](schema/exposure.json) | `harness.taste.exposure/v1`：暴露记录；`subject`、`scene`、`shown_at`、`action`（`shown`/`selected`/`modified`/`rejected`/`generated`）、`reason`（拒绝必填）、`counts_as_exposure`（仅 `shown` 为 true）、`context`（匿名化 project/task）、`confidence`、`decay`、`brand_consistent`、`source`、授权与作用域字段 |
| [`schema/professional_judgment.json`](schema/professional_judgment.json) | `harness.taste.professional_judgment/v1`：独立专业评价（`subject`、`metric`、`score` 0–100、独立 `judges`、`blind`、`basis`、`recorded_at`）；与用户偏好、拒绝信号完全分开存储 |
| [`schema/exploration.json`](schema/exploration.json) | `harness.taste.exploration/v1`：`reexplore` 打开的探索窗口（`subject`、`scene`、`opened_at`、`closed_at`、`reason`、`revoked_preference_id`） |
| [`model.py`](model.py) | 记录模型与校验：复用 T01 `taste.py` 的 `SchemaChecker`、`canonical_digest`、`unknown`、`private_content_hits`（不修改 T01）；`PreferenceError`（`code` 为稳定拒绝码）；确定性 id（内容摘要前 12 位，无墙钟） |
| [`store.py`](store.py) | 文件存储 `PreferenceStore(root)`：`record_preference`、`record_exposure`、`record_judgment`、`revoke`、`reexplore`、`brief`、`exposure_score`、`exposure`、`professional_score`、`user_preference_signal`、`read_namespace`、`namespaces`；拒绝以真实 `~/.harness` 作为根目录（`unsafe_store_root`） |
| [`exposure.py`](exposure.py) | 纯函数：按场景的近期暴露（指数衰减，半衰期参数）、`confidence_from_observations`、`effective_confidence`、`rejection_signal`、`rejections_since`、`preference_decay_state`、`professional_score`、`assess_fatigue` |
| [`routing.py`](routing.py) | inbox 反馈作用域路由：`personal` → 用户偏好、`task` → 仅当次 brief 的任务约束（不持久化）、`project` → 项目规范、无 scope → 仅当次 brief；`apply_route` 只在 `persisted: true` 时写存储 |
| [`pref.py`](pref.py) | 离线 CLI：`record-preference`、`record-exposure`、`revoke`、`reexplore`、`brief`、`exposure`、`route`、`record-judgment`、`score`、`validate`；全部要求 `--store` 与 `--now`（无墙钟） |
| [`samples/`](samples/) | 合成样例：11 个版本化 JSON 记录（5 偏好、4 暴露、1 专业评价、1 探索窗口）+ `scenario.py`（2 用户 `u1`/`u2`、2 项目 `proj-a`/`proj-b`、1 公开样本，含拒绝、撤销+重新探索、过期；全部 `synthetic: true`，无真实个人数据） |
| [`tests/test_preference.py`](tests/test_preference.py) | 56 个自动测试，打印 `ok - <name>` 与末行 `taste preference tests: 56/56 passed` |
| [`replay.py`](replay.py) / [`replay.sh`](replay.sh) | 一条命令跑全部测试 + 两次加载场景并断言摘要一致 + 8 项场景断言 + 一次 CLI 端到端 brief；末行 `taste-preference-ok tests=56/56 scenarios=8 digest=<12 位>` |
| [`rust/tests/taste.rs`](../../../rust/tests/taste.rs) | 接入 `make verify`：新增两个测试运行 T08 测试套件与 `replay.sh`（`PYTHONDONTWRITEBYTECODE=1`，不产生 `__pycache__`），断言摘要行与必需测试名；保留 T01 的两个测试；无 python3 时打印跳过信息 |

未改 `rust/command-line.txt` 与任何 Rust 产品代码：`harness` 的 CLI 与行为不变。

## 记录类型与隔离/授权模型

所有记录是 JSON 对象，`schema` 字段是版本化 id；JSON Schema 在 [`schema/`](schema/)，校验由 `model.validate_record`
在 T01 的 `SchemaChecker` 之上执行并附加跨字段规则。

### 存储命名空间（`(scope, owner_id, project_id)`）

| 作用域 | 目录 | 含义 |
|---|---|---|
| `user` + 具体项目 | `<root>/user/<user_id>/<project_id>/records.json` | 该用户在该项目的偏好/暴露/探索窗口 |
| `user` + `*` | `<root>/user/<user_id>/_all_/records.json` | 跟随该用户跨项目的偏好（`project_id: "*"`） |
| `project` | `<root>/project/<project_id>/records.json` | 项目规范：只属于该项目、项目内共享（`owner_id == project_id`） |
| `public_sample` | `<root>/public_sample/records.json` | 公开合成样本：`owner_id: "public"`、`project_id: null`、必须 `synthetic: true` |
| 专业评价 | `<root>/judgments.json` | 独立专业评价，不按用户/项目隔离，也绝不被用户拒绝或偏好改写 |

隔离是结构性的：每个命名空间是独立目录与文件，`brief` 只读取 `user/<user_id>/<project_id>`、`user/<user_id>/_all_`
与 `project/<project_id>`；`public_sample` 永不进入任何用户/项目 brief，也不与用户暴露相加。

### 授权

- 写偏好、写暴露、写探索窗口都必须 `authorized=true` 且有非空 `authorization_ref`；否则 `unauthorized`，**不落盘**（测试断言目录未变）。
- 未授权调用 `brief` 时返回 `authorized: false`、`read_stored: false`、`stored_preferences_read: 0`，只含当次调用传入的
  `current_constraints`（`scope: "current_call"`），**不读取任何已存偏好**。
- 拒绝码汇总：

| 拒绝码 | 触发 |
|---|---|
| `unauthorized` | 无授权或缺失 `authorization_ref` 的写入 / 未授权 `reexplore` / 个人作用域缺少用户 |
| `cross_user` | 用户作用域记录写了另一个用户、或读取/撤销另一个用户的记录 |
| `cross_project` | 项目作用域记录写了另一个项目、从另一个项目上下文写入、或读取另一个项目的命名空间 |
| `cross_scope` | 作用域/所有者/项目不一致（如 `public_sample` 带非 `public` 所有者；项目记录 `owner_id != project_id`） |
| `private_data_in_public` | 公开样本含本机路径/邮箱/凭据/个人来源（复用 T01 `private_content_hits`）；公开样本非 `synthetic` |
| `private_data_refused` | 任何私有记录含同类私有内容 |
| `inferred_without_source` | 推断偏好缺 confidence（0..1）、source.ref 或指数衰减半衰期 |
| `confidence_out_of_range` | confidence 不在 0..1 |
| `kind_mismatch` | 复用同一 id 改写为另一种 kind（显式永不改写为推断，反之亦然）；非推断带 confidence 或 task_id |
| `exposure_flag_mismatch` | `counts_as_exposure` 与 `action` 不一致（仅 `shown` 为 true） |
| `future_record` | `shown_at` 晚于调用时钟 `now`（无前瞻） |
| `expiry_before_created` | `expires_at <= created_at` |
| `revocation_inconsistent` | `revoked=true` 缺 `revoked_at`/`revoked_reason`，或反之 |
| `judgment_not_independent` | 专业评价的评委是 `user:*` 或 `self` |
| `unsafe_store_root` | 试图把真实 `~/.harness` 作为 store 根目录 |
| `invalid_schema` / `invalid_identifier` / `not_found` / `ambiguous_id` / `invalid_scope` / `missing_clock` / `duplicate_id` | 其他具名拒绝 |

## 四类偏好分别存储、永不合并

| kind | 含义 | 必填约束 | brief 位置 |
|---|---|---|---|
| `explicit_requirement` | 用户显式要求（消息/反馈原文） | 无 confidence、无 task_id | 第 1 |
| `task_constraint` | 仅当前任务有效的约束 | 必须有 `task_id`；只在 `brief(task_id=…)` 匹配时出现 | 第 2 |
| `project_standard` | 项目规范（项目内共享） | `scope=project`、`owner_id=project_id` | 第 3 |
| `inferred_preference` | 从选择/修改/拒绝推断的偏好 | 必须有 `confidence`（0..1）、`source.ref`、指数衰减与 `half_life_days`；不得有 `task_id` | 第 4（带 confidence） |

为什么分开：显式要求是用户说过的话，推断偏好是系统的猜测且会衰减——把推断写成显式会伪造用户意图；任务约束只对当天任务有效，
不能沉淀为项目规范；项目规范属于项目而非个人。测试 `test_four_kinds_are_stored_separately_and_never_rewritten` 与
`test_explicit_requirement_is_never_rewritten_as_inferred_and_vice_versa` 断言：同一 id 不能换 kind 重写（`kind_mismatch`），
`brief` 按 `explicit_requirement → task_constraint → project_standard → inferred_preference` 分区输出，推断项带
`confidence` / `effective_confidence` 并排最后。

## 暴露、衰减与置信度

- **只有实际展示计入暴露**：`action == "shown"`（`counts_as_exposure: true`）才计入。`generated`（生成未展示）、
  `selected`、`modified`、`rejected` 一律不计入暴露分；`counts_as_exposure` 与 action 不一致即 `exposure_flag_mismatch`。
- **按场景计算**：`exposure_score(subject, scene, now)` 只汇总该场景的展示事件。
- **指数衰减**：每个事件权重 `0.5 ** (age_days / half_life_days)`（默认半衰期 30 天）；`shown_at > now` 的事件被忽略（无前瞻）。
- **拒绝信号**：`rejected` 事件是用户对该 subject 的负向偏好信号（`rejection_signal`），**只改变用户偏好信号**；
  独立专业评价记录（`professional_judgment`）不受影响——测试 `test_one_rejection_does_not_lower_the_professional_judgment_of_the_work`
  断言拒绝一次前后 `professional_score` 的分数与记录摘要都不变。
- **置信度**：`confidence_from_observations(n) = n / (n + 2)`；推断偏好的 `effective_confidence = confidence × 时间衰减 × 0.5^(拒绝次数)`；
  `rejections_since` 只统计同一隔离命名空间内、创建之后、当前场景的拒绝，其他用户/项目的拒绝不计。
  低于 `min_confidence`（默认 0.2）时状态为 `decayed`，不再影响 brief。
- **品牌一致性不自动判疲劳**：`assess_fatigue` 只在「非品牌一致的暴露权重 ≥ 3 且存在显式拒绝」时才 `flagged: true`；
  全部为 `brand_consistent: true` 的重复展示时状态为 `brand_consistent_only`（暴露分升高但永不判疲劳），
  无拒绝时状态为 `no_explicit_rejection`，无暴露时为 `unknown`（不是 0）。

## inbox 作用域路由（`routing.py`）

对齐 harness 自身 inbox triage 的作用域概念（`--scope personal | task | project`，描述见 `docs/concepts.md`）：

| inbox scope | 去向 | 持久化 | 存储作用域 | TTL |
|---|---|---|---|---|
| `personal` | 用户偏好（`explicit_requirement`） | 是 | `user`（仅该用户，绝不进项目） | 跟随用户 |
| `task` | 当前 brief 的任务约束 | **否** | 无（不写存储） | 仅当前任务 |
| `project` | 项目规范（`project_standard`） | 是 | `project`（项目内共享） | 与项目共享 |
| 未给出 / 空 | 仅当次 brief 的约束 | **否** | 无 | 仅当次 brief |

`apply_route` 在 `persisted: false` 时返回 `stored: false` 且不触碰存储。测试覆盖四种去向及跨项目隔离
（proj-a 的项目规范永不出现在 proj-b 的 brief，反之亦然）。未知 scope 以 `invalid_scope` 拒绝。

## 过期、撤销与重新探索

- **过期**：`expires_at <= now` 立即移出 brief（计入 `excluded.expired`）；`expires_at` 必须晚于 `created_at`。
- **撤销**：`revoke(id, reason, now)` 置 `revoked: true`、记录 `revoked_at` 与原因，立即移出 brief（计入 `excluded.revoked`）；
  记录保留用于审计；重复撤销幂等；无原因、未知 id 或跨用户/跨项目撤销被拒绝。
- **重新探索**：`reexplore(subject, scene, now)` 清除该 subject 在该场景的抑制（返回 `cleared_suppression` 的偏好 id），
  并打开一个 `exploration` 窗口。下一次 `brief` 仍排除已撤销的旧偏好，但把该条目列在 `exploration_candidates`，
  置信度为 `EXPLORATION_CONFIDENCE = 0.1`（低于默认阈值 0.2，属于低置信度探索候选而非强偏好）；条目可以再次展示并重新评估。
- **重新探索后的第二次拒绝**：推断偏好的 `effective_confidence` 随拒绝次数指数下降（0.5^2），测试断言两次拒绝后
  置信度低于一次拒绝后（0.2 < 0.4）。

## 合成样例场景（[`samples/scenario.py`](samples/scenario.py)）

固定时钟（`T0` 2026-11-01 → `T4` 2026-12-01），全部 `synthetic: true`：

- 用户 `u1`、`u2`；项目 `proj-a`、`proj-b`；公开样本 `public`。
- `u1`/`proj-a`：显式避免 `glassmorphism`（`web_hero`）、`task-1` 的任务约束 `liquid-glass`、14 天半衰期的推断偏好
  `brutalism`（confidence 0.55）、12 月 10 日过期的 `neubrutalism`、被撤销后重新探索的 `mobile_sheet` 偏好；
  `proj-a` 项目规范；`u2`/`proj-a` 自己的偏好；`u1`/`proj-b` 的 `skeuomorphism`；`proj-b` 项目规范；公开样本偏好。
- 暴露：3 次 `shown`、1 次 `generated`（不计）、1 次 `modified`、1 次 `rejected`、3 次品牌一致 `shown`（`brand-system`）。
- 独立专业评价：`glassmorphism` 78 分（盲评双评委）、`minimalism` 81 分。
- 一次 `revoke` + `reexplore`，一次通过路由写入的项目规范。

两次独立加载得到相同存储摘要（`cfe06c517fbb`）。

## 怎样运行

从仓库根目录运行（离线、纯标准库 Python，Python 3.9+）：

```sh
python3 -B experiments/taste/preference/tests/test_preference.py
sh experiments/taste/preference/replay.sh
python3 -B experiments/taste/preference/pref.py validate experiments/taste/preference/samples/preferences/P-explicit-avoid-glassmorphism.json
STORE="$(mktemp -d)"
python3 -B experiments/taste/preference/samples/scenario.py "$STORE" --now 2026-12-01T09:00:00Z
python3 -B experiments/taste/preference/pref.py brief --store "$STORE" --now 2026-12-01T09:00:00Z --scene web_hero --project proj-a --user u1 --task task-1 --json
python3 -B experiments/taste/preference/pref.py exposure --store "$STORE" --now 2026-12-01T09:00:00Z --subject glassmorphism --scene web_hero --user u1 --project proj-a --json
python3 -B experiments/taste/preference/pref.py brief --store "$STORE" --now 2026-12-01T09:00:00Z --scene web_hero --project proj-a --user u1 --unauthorized --json
```

`replay.sh` 末行可断言：

```text
taste-preference-ok tests=56/56 scenarios=8 digest=cfe06c517fbb
```

在 `make verify` 中运行：`cargo test --test taste`（`rust/tests/taste.rs` 以 `PYTHONDONTWRITEBYTECODE=1` 运行上面的测试套件与
`replay.sh`，断言摘要行与必需测试名；无 python3 时打印跳过信息）。T01 的两个测试保持不变并继续通过。

## 对应 issue #148 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 仅在授权范围内记录实际展示、选择、修改、否定及原因 | `store.record_exposure` + `model._validate_exposure`（拒绝必填 reason） | `test_refuses_unauthorized_exposure_write`、`test_rejected_exposure_needs_a_reason`、`test_selected_modified_rejected_do_not_add_to_exposure_score` |
| 显式要求、任务约束、推断偏好和项目规范分开存储 | 四种 `kind` + 各自字段与 brief 分区 | `test_four_kinds_are_stored_separately_and_never_rewritten`、`test_explicit_requirement_is_never_rewritten_as_inferred_and_vice_versa`、`test_task_constraint_only_applies_to_its_task` |
| 用户、项目及公开样本隔离 | `(scope, owner_id, project_id)` 命名空间 + `_guard_actor` / `read_namespace` | `test_cross_user_isolation`、`test_cross_project_isolation`、`test_public_sample_isolation`、`test_public_sample_exposure_never_counts_for_a_user` |
| 测试拒绝授权 | `unauthorized` + 未授权 brief 只读当次约束 | `test_refuses_unauthorized_preference_write`、`test_refuses_unauthorized_exposure_write`、`test_unauthorized_brief_reads_only_the_current_call_constraints`、`test_unauthorized_reexplore_refused`、`test_unauthorized_write_leaves_store_untouched_on_disk` |
| 跨项目隔离 | 项目命名空间与写入守卫 | `test_cross_project_isolation`、`test_route_project_a_never_appears_in_project_b_brief`、`test_route_project_is_a_project_standard_shared_with_the_project` |
| 过期恢复 | `expires_at` 过期排除 + `revoke` + `reexplore` 探索窗口 | `test_expired_preference_stops_influencing_the_brief`、`test_revoked_preference_stops_influencing_the_brief_immediately`、`test_reexplore_clears_suppression_and_opens_a_low_confidence_exploration_window`、`test_reexplore_then_show_and_evaluate_again`、`test_reexplore_does_not_resurrect_a_decayed_inferred_preference`、`test_decayed_inferred_preference_leaves_the_brief` |
| 按场景计算近期暴露，记录置信度和衰减 | `exposure.py` 指数衰减 + `confidence_from_observations` / `effective_confidence` | `test_exposure_decays_exponentially_with_the_half_life`、`test_exposure_is_per_scene`、`test_confidence_from_observations`、`test_effective_confidence_decays_and_drops_on_rejection`、`test_no_lookahead_events_after_now_are_ignored` |
| 生成未展示不计暴露 | `counts_as_exposure` 只对 `shown` 为 true | `test_generated_but_not_shown_never_counts_as_exposure`、`test_exposure_flag_must_match_action` |
| 用户拒绝一次不降低专业评价 | 独立 `professional_judgment` 存储 + `professional_score` | `test_one_rejection_does_not_lower_the_professional_judgment_of_the_work`、`test_professional_score_is_unknown_without_a_judgment_not_zero`、`test_judgment_judges_must_be_independent` |
| 品牌一致性不自动判疲劳 | `assess_fatigue` 的 `brand_consistent` 分支 | `test_brand_consistency_is_not_fatigue_by_itself`、`test_exposure_alone_without_rejection_is_not_fatigue`、`test_non_brand_exposure_with_rejection_can_flag_fatigue` |
| 由 inbox 反馈作用域决定去向 | `routing.route` / `apply_route` | `test_route_personal_is_user_scoped_only`、`test_route_task_is_a_task_constraint_for_the_current_brief_only`、`test_route_project_is_a_project_standard_shared_with_the_project`、`test_route_with_no_scope_stays_in_the_current_brief_only`、`test_route_all_four_destinations_are_distinct` |
| 未授权时只用当次 brief | `brief(authorized=False)` 不读存储 | `test_unauthorized_brief_reads_only_the_current_call_constraints` |
| 附可复跑命令、输入版本、结果与限制；联网与离线分开；仓库改动通过 make verify | `replay.sh`、CLI、本 README、`rust/tests/taste.rs` | `test_replay_is_deterministic_and_prints_the_assertable_summary`、`test_synthetic_samples_validate_and_pass_the_private_data_scanner`、`test_t01_records_remain_compatible_and_reusable`、`cargo test --test taste` |

## 真实与模拟

| 部分 | 性质 |
|---|---|
| 四类 schema、`model.py`/`store.py`/`exposure.py`/`routing.py`/`pref.py`、56 个测试、`replay.sh`、`rust/tests/taste.rs` | **确定性代码 + 合成数据**（无模型、无网络、无墙钟） |
| `samples/` 的 11 个记录与 `scenario.py` 场景 | **合成**（`synthetic: true`）；用户 `u1`/`u2`、项目 `proj-a`/`proj-b`、分数与原因均为演示用虚构值，不是真人真事 |
| 专业评价分数（78 / 81） | **合成占位**，由虚构评委 `judge:panel-a`/`judge:panel-b` 给出；本实验未调用任何模型或真实评委 |

## 限制

- **仅离线**：本目录不联网、不调用模型、不花钱、不联网采集；所有命令只读写本地（测试中的临时）目录。
- **合成样例**：`samples/` 与 `scenario.py` 的数值、原因与用户都是模拟，不可当作真实偏好数据或真实审美结论。
- **「用户」是模拟的**：没有接入真实的 `harness inbox` 或 `harness memory`；`routing.py` 只对齐了 inbox 作用域的概念
  （`personal` / `task` / `project`），把偏好写进产品里的 inbox/memory 属于后续产品决策，不在本 issue 范围内。
- **疲劳判定是保守阈值**：只在非品牌一致暴露权重 ≥ 3 且有显式拒绝时标记，仅为规则演示，不是校准过的疲劳模型（T05 另行负责）。
- **置信度公式是简单先验**：`n / (n + 2)` 与 `0.5^拒绝次数` 是该实验的确定性规则，不代表经过验证的心理测量模型。
- **不自动晋升**：任何偏好都不会自动进入产品规范或公开数据；公开样本必须 `synthetic: true` 且通过私有内容扫描。
- **未改动 T01**：`experiments/taste/taste.py`、`protocol.json`、`schemas/` 等 T01 文件原样复用；未改动 T02/T05 的任何文件。
