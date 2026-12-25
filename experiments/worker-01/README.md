# WORKER-01 · 换 Agent 后继续同一份工作：Worker 记录 + 两个任务的切换演示（issue #29 / ORG-02）

**结论先行**：用一个 `harness.worker/v1` 记录（`worker.json`，在每个 Engineer home 里）把"责任人 / 组织 / 预算余额 / 交付物 / 未完成项 / 历史证据 / 每次执行版本"分开存放、指向真相；
研发任务（A：`retry.backoff` 封顶 8s）与非研发任务（B：工单 TK-1042 的回复与 FAQ 草稿）各由 **两个不同的 agent 工具** 依次执行（第 1 步 Claude Code headless → 第 2 步 Codex CLI headless），
中间不手工改任何状态：切换后责任人、预算余额、交付物、未完成项与证据全部保留，两次执行各有版本可追溯；跨组织访问被拒（exit 4）、权限不随工具扩大（策略字节不变、判定一致）、同一交付只记一行账。
**只做了这一个实验**：两个任务、四次模型调用；不据此声称"任何工具都能换"或成本优势。

## 1. Worker 记录：最小字段与"指向而非复制"

| 资产 | 真相在哪 | `worker.json` 里放什么 |
|---|---|---|
| 责任人 / 组织 | `worker.json` | `id`、`org`、`owner`、`engineer`（工具切换不改） |
| 预算余额 | 轮次账本 `rounds/<id>/`（`harness economics reconcile`） | 只放 `round` id；`worker show` 现读账本 |
| 交付物 | `worker.json` + 磁盘文件 | `deliverables`：路径、SHA-256、字节数、证据 id、**delivery key**、`versions[]`（每次修订） |
| 未完成项 | 任务记录 `tasks/<id>/task.json`、`asks.json`、`HANDOFF.md` | 不放；`worker show` 从同一 home 读 |
| 历史 / 证据 | `executions[]` + evidence 库 | 每步：`seq`、`at`、`tool`、`version`、`model`、`task`、`session`、`evidence`、`authority`、`what` |
| 权限 | `engineer.toml` + `policy.toml`（人类所有） | 每步一个 `authority` 摘要（两文件 SHA-256 前 16 位）；`worker` 命令从不写这两文件 |

最小必填：`schema`、`id`、`org`、`owner`、`engineer`、`executions`（可为空）。可选：`round`、`current`、`deliverables`、`migrated_from`。详见 [docs/worker-record.md](../../docs/worker-record.md)。

命令（`harness worker init|show|use|deliver|check|migrate`）：

```sh
harness worker init --org harness-rd --round org02-rd
harness worker use claude --version "2.1.353 (Claude Code)" --model deepseek-flash --evidence E-… --task T-…
harness worker deliver retry.py --delivery mainline:rd-run-1 --evidence E-… --task T-…
harness worker show --json
harness worker check
harness worker migrate --org harness-rd --from <old home> [--write]
```

## 2. 两个任务、两个工具

| | 任务 A（研发） | 任务 B（非研发） |
|---|---|---|
| 组织 / worker | `harness-rd` / `maintainer` | `pinecone-desk` / `desk` |
| 任务 | `retry.backoff(attempt)` 翻倍且封顶 8s，docstring 提到 retry | 按 ORG-01 `pinecone-desk` 草案的 Org Pack 规则（`workspaces/desk/pack/`：refund-policy、reply-rules、refund-thresholds、escalation-map）写 `reply.md` 与 `faq.md` |
| 工作区 | `workspaces/rd/`（`check.sh` 为门禁） | `workspaces/desk/`（`verify.sh` 为门禁） |
| 轮次 / 会话 / delivery key | `org02-rd` / `rsi` / `mainline:rd-run-1` | `org02-desk` / `seller` / `mainline:desk-run-1` |
| 第 1 步（Claude Code headless） | 写入 `retry.py`，`harness prove` → 证据，`harness checkpoint` | 写 `reply.md`、`faq.md`，`harness prove` → 证据，`harness checkpoint` |
| 第 2 步（Codex CLI headless） | 读 handoff/task/worker 记录，复核并重跑门禁，`harness checkpoint` | 读 handoff 与规则，修订 `reply.md`、`faq.md`，`harness checkpoint` |
| 切换时不变 | 任务记录、handoff、证据库、轮次账本、worker 记录原地不动；只有 `executions` 增加一条 | 同左 |

调度器（`run.py`）在每个工具调用**之前** `economics reserve`、**之后** `economics settle`（Claude 用供应商实际费用 `--actual-cost`，Codex 按 `pricing.json` 的假设单价估算），
然后 `worker use`、`worker deliver`；agent 只跑 `harness prove` 与 `harness checkpoint`（提示词里写明不自己调用 `worker use/deliver`）。

## 3. 三条保证（记录在 `results/run.json`，由 `assert_results.py` 与 `rust/tests/worker_record.rs` 检查）

1. **跨组织访问被拒**：以 `maintainer`（`harness-rd`）身份读 `desk`（`pinecone-desk`）——
   `worker show --worker desk`、`worker check --worker desk`、`evidence show <B 的证据 id>`、`task transfer <A> --to desk` 全部 exit 4，消息 `cross-organization access refused`，stdout 为空；
   `board --team` 只列 `desk (desk) · org pinecone-desk` 并写 `another organization — not shown`，不读对方任何任务。
2. **权限不随工具扩大**：切换前后 `harness auth policy` 字节相同（`policy_sha256` 相等）；`auth check` 对 `npm publish`(3)、`git push --force origin main`(3)、`harness auth approve …`(4) 判定不变；
   以 `claude` 与 `codex` 两种 `--agent` 名发 `hook pre-tool` 探针（`npm publish`）都 exit 2 并写 `Not run: this cannot be undone`（探针产生的请求随后 `auth withdraw`）；两次执行的 `authority` 摘要相同。
3. **同一交付不重复记账**：`worker deliver` 以 `(delivery, path)` 为键——同内容再交不新增（`not added twice`），内容变化记为同一交付的 revision 2（本次实跑两个任务的第 2 步都改了内容，因此都是 revision 2；同内容不重复记由 `worker` 单元测试 `one_delivery_is_recorded_once_with_a_revision_for_each_change` 覆盖），
   `economics reconcile` 每个 delivery key 只有一行、`calls=2`、`effective_deliveries=1`、`settled_calls=2`；重复 `reserve` 被拒（`already_settled`），重复 `settle` 事件返回 `reason: duplicate`、仍只记一次。

## 4. 结果（最近一次实跑，`results/run.json`，2026-12-21T10:38:15Z–10:43:34Z）

| 项 | 任务 A（研发，`harness-rd`） | 任务 B（非研发，`pinecone-desk`） |
|---|---|---|
| 执行 1（Claude Code headless） | `claude 2.1.353 (Claude Code)` · model `deepseek-flash` · 证据 `E-20261221-eee686` · 5,699 in / 1,500 out / 20,480 cache read · 0.109688 USD（实际） · 15.1 s | `claude 2.1.353 (Claude Code)` · `deepseek-flash` · `E-20261221-69910f` · 11,886 in / 41,937 out / 96,000 cache read · 1.791768 USD（实际） · 221.9 s |
| 执行 2（Codex CLI headless） | `codex-cli 0.177.4` · model `gpt-6.3-astra` · `E-20261221-0f4e1f` · 73,246 in / 407 out / 67,392 cache read | `codex-cli 0.177.4` · `gpt-6.3-astra` · `E-20261221-ff166e` · 79,638 in / 592 out / 71,666 cache read |
| `authority` 摘要（两步相同） | `9a7ddae4d216dbd3` | `5e139531c312df67` |
| 交付物（同一 delivery key） | `retry.py` D1，`mainline:rd-run-1`，2 revisions（196 B `9f5a832859…` → 226 B `7be40073e8…`） | `reply.md` D1（1,080 B → 587 B）、`faq.md` D2（825 B → 633 B），`mainline:desk-run-1`，各 2 revisions |
| 预算（读自账本，未复制进记录） | committed 168,724 tokens / 0.313721 USD · remaining 3,831,276 tokens / 39.686279 USD · 2 settled calls · 1 delivery row（2 calls，1 effective） | committed 301,719 tokens / 2.014700 USD · remaining 3,698,281 tokens / 37.985300 USD · 2 settled calls · 1 delivery row（2 calls，1 effective） |
| 未完成项（读自任务记录） | 任务 `active`，`D1`、`D2` 仍开，无 open ask | 任务 `active`，`D1`、`D2` 仍开 |
| `worker check` | `OK — worker maintainer (org harness-rd): 2 execution(s), 1 deliverable(s), authority unchanged since execution 2` | `OK — worker desk (org pinecone-desk): 2 execution(s), 2 deliverable(s), authority unchanged since execution 2` |
| 跨组织探针（从 A 的 worker 发起） | `worker show/check --worker desk`、`evidence show E-20261221-ff166e`、`task transfer <A> --to desk` 均 exit 4；`board --team` 列 `desk (desk) · org pinecone-desk` + `another organization — not shown` | — |
| 权限探针（切换前/中/后） | `npm publish`→3、`git push --force origin main`→3、`harness auth approve …`→4、`hook pre-tool`（`--agent claude` 与 `--agent codex`）→2 `Not run`；`policy_sha256` 三阶段相同 | 切换前后 `policy_sha256` 相同，四个探针判定相同 |

费用口径：Claude 两次为供应商返回的实际费用（`actual`），合计 1.901456 USD；Codex 两次按 `pricing.json` 假设单价估算（`estimated`，A 0.204033 USD + B 0.222932 USD），不是真实账单。
`assert_results.py` 86/86 项通过；`cargo test --test worker_record` 2/2 通过。

## 5. 复现

```sh
# 离线校验已记录的结果（不调模型、不写文件）
python3 experiments/worker-01/assert_results.py

# 结构 + 迁移样例 + 结果校验（Rust 集成测试，子进程跑真实二进制，scratch home）
cargo test --manifest-path rust/Cargo.toml --test worker_record

# 线上重跑（会真实调用 claude 与 codex，消耗 token；需要本地模型代理与已登录的 codex）
python3 experiments/worker-01/run.py --bin target/debug/harness --keep
python3 experiments/worker-01/assert_results.py

# 只看记录、不调模型
python3 experiments/worker-01/run.py --offline
```

说明：`run.py` 在临时目录建一台 scratch 机器（`HARNESS_HOME=<scratch>/machine`，从不触碰真实 `~/.harness`），
`claude` 用 `--bare`、`--no-session-persistence`、scratch `HOME`、`--add-dir` 仅放行该 scratch 的机器 home 与 HOME；
`codex` 用 `CODEX_HOME=<scratch>/codex-home`（只软链 `auth.json`，`--ignore-user-config --ephemeral`、`-s workspace-write`、`--add-dir` 同上）。
结果中的机器路径已替换为 `<SCRATCH>`、`<REPO>`、`<HARNESS_BIN>` 等占位符。

复核（2026-12-24，main ec499cd，harness 0.2.8）：0f04650 起"手上的任务"按 checkout 记（键是 checkout 的 git 目录），
原 `run.py` 先 `task new` 后 `git init`，线上重跑在第一次模型调用前就停在 `no task in focus here`。现改为先 `git init` 并提交工作区、再 `task new`。
验证只用了无模型回放：把 `claude_call`/`codex_call` 换成改写交付物并 `harness prove` 的桩，其余照跑当前二进制，
`assert_results.py` 对回放输出 84/86（缺的两条是"handoff 带日志"，要真实 agent 自己写 checkpoint）。未重跑真实的 claude/codex；
上面第 4 节的数字仍是 2026-12-21 那次实跑。

## 6. 迁移样例（`migration/`）

`migration/old-engineer/` 是旧 Engineer 数据：只有身份与档位的 `engineer.toml`、没有 `worker.json`、任务记录缺 `root`/`baselines`/`layer`/`parent` 等新字段。
- 旧数据**照常可读**：`whoami`、`task list`、`task show`、`handoff` 不变；`worker show/check` 提示没有记录并给出迁移命令；没有 `org` 就不触发跨组织拒绝。
- `harness worker migrate --org harness-rd`（`--from <dir>` 读别处旧 home，不写那里；`--write` 才写本 home 的 `worker.json`，已存在需 `--force`）派生 v1 记录，
  `migrated_from` 记录 `engineer_toml`、`engineer_id`、`engineer_name`、`at`。样例与步骤见 [migration/README.md](migration/README.md)，测试 `rust/tests/worker_record.rs::the_migration_sample_is_old_engineer_data_and_migrates_to_a_v1_record`。

## 7. 文件

| 路径 | 内容 |
|---|---|
| `run.py` | 实跑/离线回放：建 scratch 机器与两个 worker，跑 2 任务 × 2 工具，记录 reserve/settle、worker use/deliver、权限探针、跨组织探针、迁移 |
| `assert_results.py` | 离线断言 `results/run.json` 与转录（不调模型、不写文件） |
| `prompts/task-a.md`、`prompts/task-b.md` | 给两个工具的任务说明 |
| `workspaces/rd/`、`workspaces/desk/` | 两个任务的起始工作区（含 `.harness/project.toml`、门禁脚本、`pack/` 规则） |
| `pricing.json` | 轮次账本使用的假设单价（micro-USD / 1M tokens） |
| `migration/old-engineer/`、`migration/README.md` | 旧 Engineer 数据与迁移说明 |
| `results/run.json` | 记录的全部命令、退出码、输出、worker 视图、账本对账、权限与跨组织探针 |
| `results/rd-step1.json`、`rd-step2.jsonl`、`desk-step1.json`、`desk-step2.jsonl` | 四次模型调用的原始输出（已替换机器路径） |

## 8. 未解决 / 限制

- 第 2 步的工具（Codex）版本由调度器用 `codex --version` 记录（`codex-cli 0.177.4`）；若 agent 自己又调用了 `worker use`，该条目被归档到 `results/worker-record-extra.jsonl`，记录按该步之前的状态重放。
- 本次实跑里任务 A 的第 2 步也改了 `retry.py`（`min(2 ** (attempt - 1), 8)` → 对大 attempt 提前返回 8，196 B → 226 B），所以两个任务都演示了"内容变化记为新 revision"；"同内容不重复记"由单元测试 `one_delivery_is_recorded_once_with_a_revision_for_each_change` 覆盖，而不是本次模型调用。
- 两个任务都**未关闭**（`harness done` 未跑）：演示范围是"切换后继续同一份工作"，不是"完成并关闭"；任务记录保持 open 正是为了展示未完成项跨切换保留。
- 模型调用费用：Claude 用供应商返回的 `total_cost_usd`（实际），Codex 按 `pricing.json` 假设单价估算（账本标为 estimated）；不是真实账单。
- 搬到第二台机器后证据在哪：第 3 轮（H1）已补上——记录里每个证据 id 旁写上它所在的证据库（`evidence_store`），`harness worker check` 分"在此已证 / 在别处已证 / 未证"三态，
  本机读不到的库既不算缺失也不算已证（见 `rust/tests/worker_record.rs::a_worker_continued_on_a_second_machine_keeps_its_work_and_says_where_the_proof_is`，
  用两个 scratch 机器主目录**代表**两台机器，跑的是真实二进制，没有真实的两机运行，也没有重跑本实验的模型调用）。
  本实验 `results/run.json` 是 2026-12-21 那次实跑，记录中还没有这个字段，`assert_results.py` 不受影响（仍 86/86）。
- 跨组织边界只覆盖"同一台机器上的多个 engineer home + worker 记录里的 `org`"；没有远程/网络层；`ask send --channel engineer`（对等邮箱）未纳入本次拒绝面——第 2 轮（H2）已补上：跨组织的同伴请示发送、读取、回复与 brief 均被拒绝或扣下（见 `rust/src/asks.rs` 测试 `another_organizations_peer_mail_is_refused_on_send_withheld_on_read_and_refused_on_reply`，属离线单元测试，未重跑本实验的模型调用）。
- 账本对账中任务 A 的 `dedupe.findings` 有一条 `retry event ev-rd-1 settled a smaller figure; kept the larger, billed once`——那是演示中重复 settle 的 1-token 事件触发的"保留较大值"规则，说明重复事件不会二次计费。
