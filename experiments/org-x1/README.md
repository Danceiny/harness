# ORG-X1 · 可迁移的组织经验：导出版本化 Org Pack、导入空白工作区并重放回归案例（issue #159）

**结论。** 离线、只用标准库 Python 的实验（`experiments/org-x1/`），在临时 `HARNESS_HOME` 里用真实
`harness` 二进制构造一个合成组织（`starling-press`），把**已批准复用**的验收契约、规则、检查和回归案例打成
一个带版本与来源的 Org Pack 包，导入一个空白工作区并用真实二进制重放 12 个回归案例——全部按预期退出码通过，
每个案例都有接收方自己新记的证据 id（真实二进制 `harness prove` 记录的）。默认排除原始日志、客户数据、凭据、授权记录与旧通过结论，**清单为每个排除项
列出类别和理由**。重复导入是幂等的 no-op（状态摘要不变）；篡改（改内容、改清单、改声明摘要、删条目）
与版本冲突（同版本不同摘要、降级）一律拒绝且不改变已安装树；新版本可原地升级并重放 13 个案例；载荷里有敏感内容
（手机号、密钥等）时导出直接拒绝，只报类型和位置、不回显原值。

| 指标（记录运行，`results/report.json`） | 值 |
|---|---|
| 导出纳入 / 排除 | **4** / **56**（其中 raw-logs 13、credentials 2、customer-data 2、authorizations 5、old-pass-verdicts 11、runtime 17、not-approved 1、approval-record 1、outside-assets 4）。个人提问档案、Obelisk 召回索引和会话绑定各按目录整体排除，清单不列内部文件名。 |
| 包标识 | `starling-release-second-review` 版本 `1.0.0`，来源组织 `starling-press`，digest `80a14ee2…` |
| 导入空白工作区 | `imported`，12/12 回归案例通过（`harness prove`，各自新证据 id，`proved=true`） |
| 二次导入 | `noop`，状态摘要一致（`90295e75…`） |
| 篡改拒绝 | 4/4 拒绝，已安装树不变（改条目内容 / 改清单版本 / 改声明摘要 / 删条目） |
| 版本冲突拒绝 | 2/2 拒绝，已安装树不变（同版本另一摘要 / 旧版本 0.9.0） |
| 升级 | `1.0.0` → `1.1.0` 原地升级并重放 13/13 |
| 导出拒绝 | 审批后被改的资产被排除并注明原因；载荷含手机号时导出拒绝且不回显（`value_echoed=false`，未写出包） |
| 泄漏扫描 | 8 类标记（客户 ID/邮箱、发布 token、inbox 私有标记、旧通过结论、原始日志行、授权记录）在包内 0 命中 |

## 清单

一次导出的清单（`manifest`）固定包含：

| 字段 | 内容 |
|---|---|
| `id`、`version` | 包 id 与语义化版本号（`1.0.0`） |
| `source_org` | 来源组织 id（`starling-press`） |
| `conditions` | 适用条件：何时适用（`applies_when`）、依赖（`requires`：POSIX sh、git）、何时不适用（`does_not_apply_when`）、可迁移（`transferable`） |
| `maintainer` | 维护者姓名、角色、组织、联系方式（合成示例 `maren@example.invalid`） |
| `revocation` | 撤销方式（`method`，具体步骤）、是否需人工（`requires_human: true`）、撤销后恢复的行为（`restores`） |
| `approved_by`、`approved_at` | 组织内批准复用的记录（批准人与时间） |
| `included` | 纳入项：`path`（包内路径）、`asset`（源路径）、`kind`、`sha256`、`bytes`、`approved: true` |
| `excluded` | 排除项：`path`、`class`、`reason`（每一行都带理由） |
| `counts` | 纳入数、排除数与按类计数 |
| `digest` | 对 `schema` + 清单（身份、来源、条件、维护者、撤销、批准记录、纳入项的 sha256）+ 全部条目内容摘要做规范化 JSON 的 SHA-256；导入时重新计算，不一致即拒绝 |

### 记录运行中纳入的 4 个资产

| 资产 | sha256 | 类别 |
|---|---|---|
| `acceptance/release-second-review.md` | `c427ca8b…` | acceptance-contract（验收契约） |
| `rules/release-second-review.json` | `ba379995…` | rule（规则：范围、检查、维护者、撤销） |
| `checks/review-check.sh` | `b3d26ef0…` | check（回归检查脚本） |
| `regression/cases.json` | `94a86390…` | regression-case（12 个合成回归案例） |

### 默认排除的类别与理由

| 类别 | 记录运行中的例子 | 理由（写入清单） |
|---|---|---|
| `raw-logs` | `engineers/mira/evidence/…/output.log`、`journal/`、`inbox/`、`sessions/`、`raw/publish-1.5.0.log` | 原始命令输出、日志、会话与 inbox 原文留在来源组织；导出只带引用，不带日志 |
| `customer-data` | `customers/customers.csv`、`customers/contact.txt` | 客户记录与客户标识不是可复用的验收资产 |
| `credentials` | `credentials/prod-credentials.json`、`credentials/api-token.txt` | 凭据、密钥和 token 绝不离开来源组织 |
| `authorizations` | `authorizations/grants.json`、`engineers/mira/auth.json`、`policy.toml`、`worker.json` | 授权/审批记录是来源组织的权限事实，接收组织自己决定自己的授权 |
| `old-pass-verdicts` | `results/old-verdict.json`、`verdicts/release-1.5.0-pass.json`、`projects/**/dod-last.json`、`contracts/*.json`、`tasks/**` | 旧通过结论不是给接收方的证明；接收方自己重放回归案例 |
| `runtime` | 会话绑定目录 `engineers/mira/gate-home/`、锁文件、`machine.toml`（以及导出前被剪除的 `pressure.json`/`reclaim.lock`，见下） | 机器运行时状态，不导出 |
| `not-approved` | `org-pack/rules/release-brevity-draft.md` | 未在批准记录里标记为可复用；默认不导出 |
| `approval-record` | `org-pack/approval.json` | 批准记录是生成清单的输入，不是导出条目 |
| `outside-assets` | `docs/private-notes.md`、`engineers/mira/lessons.jsonl` 等 | 不是 org-pack 验收资产（文档、运行时存储），不导出 |

另有 `approval-digest-mismatch`：资产在批准后被改动（批准记录里的 sha256 对不上）时**拒绝**该资产并写明理由。

## 限制

- **离线实验，不改产品 Rust 行为**：`pack.py` 是实验代码，不是 `harness` 的新命令；它证明的是格式、排除清单、
  摘要校验、导入/冲突/幂等/重放这套语义，不声称二进制已经会导出 Org Pack。
- **敏感内容检测是 `#235` 的 Python 复刻**：`sensitive.py` 与 `rsi/235-export-redact` 分支上的
  `rust/src/sensitive.rs` 同形（手机号、18 位身份证、PEM 私钥、常见前缀密钥、JWT、高熵 token、base64 先解码），
  `#235` 合入 main 前它不是产品能力；它找不到名字、地址、邮箱、银行卡、非中国大陆证件、无固定形状的口令。
- **只按路径与批准记录分类**：排除靠文件名/目录匹配（`pack.py` 的 `EXCLUSION_CLASSES`），放错目录的非资产文件会落到
  `outside-assets` 而不是它真正的类；不做内容语义分类。载荷扫描是兜底：命中即拒绝导出。
- **平台无关**：二进制只在磁盘或负载超过阈值时写 `engineers/<name>/pressure.json`（+ `.lock`）与 `reclaim.lock`，不同机器上会出现或消失；`pilot.py` 在导出前剪除这些条件性运行时文件（`prune_conditional_runtime`），因此同一份 `results/` 在 Linux 与 macOS CI 上一致。
- **合成数据，非真实组织**：`starling-press`、维护者、客户、token 都是虚构样例；记录运行里的"旧通过结论"由合成
  `results/`、`verdicts/` 文件与二进制写出的 `dod-last.json`/`contracts/` 共同构成，合成任务因项目规则未提交而没有
  关单（`done_exit=2`），这正好留下二进制真实写出的旧判定缓存供排除。
- **版本比较是数字点分**：`1.0.10 > 1.0.9` 成立；带字母后缀的预发布版按文本比较，未定义 semver 预发布语义。
- **重放依赖二进制**：`harness prove` 需要在项目检出内运行（`materialize_case` 为每个案例写最小
  `.harness/project.toml`）；没有二进制时 `pack.py import` 也能跑，但 `runner` 记为 `direct`、无证据 id，
  `replay.sh` 要求存在可执行二进制。
- **幂等只对同一摘要成立**：同版本但内容不同（另一摘要）按版本冲突拒绝，不覆盖；升级是新版本的另一份包。
- **不涉及网络、模型调用、发布或真实 `~/.harness`**：所有二进制调用都在临时 `HARNESS_HOME` 里。

## 复现

```sh
python3 experiments/org-x1/pilot.py --binary target/debug/harness --out experiments/org-x1/results
sh experiments/org-x1/replay.sh
python3 experiments/org-x1/tests/test_org_x1.py
cargo test --manifest-path rust/Cargo.toml --test org_x1
```

`replay.sh` 末行可断言：

```text
orgx1-replay-ok tests=40/40 exported=4 excluded=56 imported_ok=true idempotent=true tamper_refused=true
```

单步命令（离线）：

```sh
python3 experiments/org-x1/pack.py export --org-home <合成 org home> --out <bundle.json>
python3 experiments/org-x1/pack.py import <bundle.json> --workspace <空白工作区> --binary target/debug/harness
python3 experiments/org-x1/pack.py state --workspace <空白工作区>
```

## 文件

| 路径 | 内容 |
|---|---|
| `pack.py` | 导出 / 校验 / 导入 / 状态摘要：排除类别表、清单、包摘要、版本比较、重放 |
| `sensitive.py` | 敏感内容检测（`#235` 同形规则的 Python 版；只报类型与位置，不回显值） |
| `pilot.py` | 用真实二进制构造合成组织 home，跑导出→导入→重放→幂等→篡改→冲突→升级→泄漏扫描，写 `results/` |
| `fixture_org.py` | 无二进制也能用的合成 org home 与 pack 源素材 |
| `fixtures/pack/` | 已批准复用的 4 个资产 + 1 个未批准草稿 |
| `fixtures/org/` | 默认排除的非资产样例：客户、凭据、授权、旧通过结论、原始日志、私有文档 |
| `tests/test_org_x1.py` | 40 个自动测试 |
| `replay.sh` | 一条复跑命令，末行可断言；`ORGX1_OUT=<dir>` 时与已提交的 `results/` 比对 |
| `results/report.json`、`report.md` | 记录运行（已脱敏：无机器路径、无随机 id） |
| `../../rust/tests/org_x1.rs` | 接入 `make verify` 的 Rust 集成测试（记录运行断言 + 复跑 Python 套件 + 复跑 `replay.sh`） |

## 对应 issue #159 验收清单

| 验收项 | 落地 | 自动测试 |
|---|---|---|
| 以组织为单位打包已批准复用的验收资产，记录来源、版本、适用条件、维护者和撤销方式 | `fixtures/pack/` 的 4 个资产 + `approval.json`；`pack.py` 的 `build_manifest` 写 `id`/`version`/`source_org`/`conditions`/`maintainer`/`revocation` | `test_manifest_records_identity_provenance_conditions_maintainer_revocation`、`test_export_includes_only_the_four_approved_assets`、`test_asset_changed_after_approval_is_refused_by_exclusion` |
| 在空白工作区导入脱敏样包并重放 | `pack.py import` 安装到 `org-packs/installed/<id>/`，12 个案例经 `harness prove` 重放 | `test_import_into_an_empty_workspace_installs_and_replays_every_case`、`the_recorded_run_exports_imports_replays_and_refuses`（Rust） |
| 默认排除原始日志、客户数据、凭据、授权和旧通过结论 | `EXCLUSION_CLASSES` 五类 + 每行 `reason`；未批准与审批后被改的资产也排除 | `test_default_exclusions_cover_raw_logs_customer_data_credentials_authorizations_old_verdicts`、`test_unapproved_asset_is_excluded_with_its_reason_and_never_exported`、`test_bundle_carries_no_excluded_content` |
| 摘要损坏或版本冲突时拒绝覆盖 | `verify_bundle` 重算条目与包摘要；同版本不同摘要、降级拒绝；已安装树不变 | `test_tampered_item_is_refused_and_the_installed_tree_is_unchanged`、`test_same_version_with_another_digest_refuses_to_overwrite`、`test_older_version_refuses_to_downgrade` |
| 重复导入幂等 | 同摘要第二次导入为 `noop`，`state_digest` 不变 | `test_second_import_is_a_noop_with_the_same_state_digest` |
| 给出导出清单和排除理由 | 清单 `included`（含 sha256）与 `excluded`（每行带类别与理由）、`results/report.md` 的排除表 | `test_every_included_item_carries_a_matching_sha256`、`test_default_exclusions_cover_...`、Rust 记录运行断言 |
| 脱敏与敏感内容 | `sensitive.py` 扫描导出载荷；命中即拒绝、不回显值、不写包 | `test_sensitive_content_in_the_payload_refuses_the_export_without_echoing_the_value`、`test_listed_kinds_are_found_and_the_value_is_not_kept` |
