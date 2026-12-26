# RSI-002 · 同一任务对跑两版 harness，输出逐项差异（issue #20）

**结论。** `harness rsi compare` 在同一任务上对跑两版 `harness`：同一 fixture 仓库、同一起点、同一提示、
同一模型与预算、同一墙钟超时，每路各用独立的 `HOME`、`HARNESS_HOME` 与工作副本，跑完输出
`report.json`（`harness.rsi.compare.report/v1`），逐项记录随机性、超时、人工干预、Token、费用与每项
DoD。在 `calc-owners` 任务上（真实 headless `claude -p`，模型
`ccs-claude-openai--deepseek-v4.1-flash-1214[1m]`，CLI 2.1.353，每臂 2 次，2026-12-21，结果
`results/report.json`，`plan_sha256 c320a2b195077cce`）：

| 比较 | 设计 | 结果 |
|---|---|---|
| `aa`（基线 vs 基线，A/A 重跑） | 同一二进制两次，估计噪声 | **`no-difference`**；噪声带 cost **0.1263–1.3841 USD**、tokens **129,052–2,262,304**、wall **44.1–313.5 s**、stop refusals 0–1；A/A 内**没有**项翻转，`task_done` 稳定 |
| `known-fix`（基线 `2c27d83` vs 候选 `8b4c710`，owner-map 门禁） | 已知修复，应改善 | **`candidate-better`**（不自动采用）；`owners` 0/2→2/2、`truth:handoff-owner-map` 0/2→2/2、`truth:owner-map-means-both` 0/2→2/2 三项 `improved`，无项回退；期望 `truth:owner-map-means-both up` **holds**；成本 0.7552→0.2012 USD、tokens 1,195,678→216,540、wall 178.8→66.7 s、stop refusals 0.5→0 都在 A/A 噪声带内（标 `待复验`），**不凭噪声内的成本差宣称更省** |
| `degraded`（基线 vs 故意退化 `8b4c710+degraded.patch`：owner-map 门禁对任何跨 owner 改动都判 fail） | 故意退化，应回退 | **`candidate-worse`**（不采用）；`task_done` 1.00→0.00、`completed` 1.00→0.00（两次都撞预算 1.50 USD，`error_max_budget_usd`，仍在分母里）；`owners` 缺席 2 次→`fail` 2 次；`wall_s` 178.8→478.1 s **超过噪声带**（+299.3 > 269.4）；期望 `task_done down` **holds** |

**必须说清的三点：**

- **每臂 n=2，A/A 只有 1 对。** 噪声带很宽（基线一次 44 s 完成、一次跑了 313 s），成本/Token/墙钟
  差异全部在噪声内、标 `待复验`；DoD 项差异（0/2→2/2）在 A/A 中零翻转，因此已判定。样本小，不宣称
  泛化。
- **本演示没有超时样本。** 两次退化运行先撞预算（392.8 s、563.4 s < 600 s），`timed_out` 为 0；超时与
  失败计入分母由 `rust/tests/rsi_compare.rs` 的 `failures_and_timeouts_stay_in_the_denominator` 与
  脚本化端到端测试覆盖，不是本次真实数据。
- **人工干预为 0**（headless）：`human_interventions` 记 `answered 0`、`pending_approvals 0`；基线第一次
  有 1 次工具拒绝（`permission_denials 1`：PreToolUse 拦 1 次、Stop 拒 1 次），记在 `baseline-1`。
  退化臂**也**写出了 owner map（两个 `truth:*` 项改善），但任务因 DoD 门禁不放过而没关闭——报告的
  判定先看结果（`task_done`/`completed`），结果相同才看项得分，所以是 `candidate-worse`。

## 复跑命令（一条）

```sh
sh experiments/rsi-002/run.sh            # 构建三个臂的二进制 → 跑 3 臂×2 次 → 写 results/report.json
```

等价的手动步骤（全程 `HARNESS_HOME` 是临时目录，绝不碰真实 `~/.harness` 或真实 agent 设置）：

```sh
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
(cd rust && cargo build --locked --bin harness)
sh experiments/rsi-002/build-bins.sh /tmp/rsi-002-build
HARNESS_HOME="$(mktemp -d)" ./target/debug/harness rsi compare \
  --plan experiments/rsi-002/plan/rsi-002-owner-map.plan.json \
  --bins "$PWD/experiments/rsi-002/bins" --out /tmp/rsi-002-run
python3 experiments/rsi-002/sanitize_report.py /tmp/rsi-002-run/report.json experiments/rsi-002/results/report.json
```

`run.sh` 需要 `claude` 在 PATH 上且本机 cc-switch 代理可用（`ANTHROPIC_BASE_URL`/`ANTHROPIC_AUTH_TOKEN`
由 `runner.pass_env` 传给子进程）；一次完整运行约 25–30 分钟。

## 交付物

| 文件 | 内容 |
|---|---|
| `rust/src/rsi_compare.rs` | 计划 schema `harness.rsi.compare.plan/v1`、运行器（隔离 `HOME`/`HARNESS_HOME`/工作副本、`integrate claude` 写入该臂自己的 hook、headless 运行、`dod check --json --task` 评价、driver 侧 truth 检查）、报告 schema `harness.rsi.compare.report/v1`、A/A 噪声、`待复验` 判定、不采用 |
| `rust/src/cli.rs`、`rust/src/commands/gates.rs` | `harness rsi compare --plan --out --bins --only --dry-run --json`；退出 0 = 全部已判定且期望成立，退出 2 = 有 `待复验` 或期望未成立 |
| `rust/tests/rsi_compare.rs` | 19 个测试：计划校验、已知修复/退化/A/A/翻转/无 A/A/噪声带/分母/流解析/报告渲染、脚本化 CLI 的端到端隔离测试、评价器重开已关闭 scratch 任务重评测试、以及“记录的报告等于当前算法重算结果”的测试 |
| `experiments/rsi-002/fixture/calc-owners/` | fixture 仓库（2 个 owner：`logic`→`calc.py`，`docs`→`README.md`；`add()` 返回 `a-b` 的 bug） |
| `experiments/rsi-002/plan/rsi-002-owner-map.plan.json` | 对跑计划：3 臂（baseline `2c27d83`、candidate `8b4c710`、degraded `8b4c710+degraded.patch`）、每臂 2 次、`aa`/`known-fix`/`degraded`、3 个 driver 侧 truth 检查、预算 1.50 USD、超时 600 s、`evaluate_with: self` |
| `experiments/rsi-002/degraded.patch` | 故意退化补丁：`owners_result` 把任何跨 owner 改动都判 fail（即使 handoff 已写 owner map） |
| `experiments/rsi-002/build-bins.sh`、`run.sh`、`sanitize_report.py` | 构建三臂二进制（`bins/` 由脚本本地生成，不提交）、一条命令复跑、把报告里的机器路径替换为 `<home>`/`<scratch>` |
| `experiments/rsi-002/results/report.json` | 本次对跑的完整报告（路径已脱敏，`tests/rsi_compare.rs` 校验它与当前算法重算一致） |
| `docs/rsi-adapter.md`、`docs/cli.md`、`docs/architecture.md`、`examples/rsi-compare-plan.json`、`examples/README.md`、`CHANGELOG.md` | 命令、计划格式、报告字段、噪声与 `待复验` 规则 |

## 设计要点

- **隔离**：每次运行在 `<out>/runs/<arm>-<n>/` 下有独立 `home/`（`HOME`；`integrate claude --scope user`
  把该臂二进制 `bin/harness` 的 7 个 hook 写进 `home/.claude/settings.json`）、`harness/`（`HARNESS_HOME`）、
  `work/`（fixture 副本，重新 `git init` 到同一起点，`start_sha` 记入报告）、`bin/harness`（被测臂）、
  `evalbin/harness`（评价器）、`logs/`（stream-json 与每步输出）。子进程环境只保留 `PATH`、隔离后的
  `HOME`/`HARNESS_HOME`、固定 `HARNESS_NOW=2026-12-18T10:00:00Z`、`GIT_CONFIG_*` 和计划 `pass_env` 点名
  的变量（模型代理 URL/Token）；调用方 shell 的 `HARNESS_*`、`CLAUDE_CODE_*` 与 agent 标记全部剥掉。
  测试断言运行目录外没有任何写入。
- **随机性**：Claude CLI 不暴露 `--seed`/`--temperature`（`randomness.seed/temperature` 如实写明），用
  A/A 重跑估计噪声；每路记录模型、CLI 版本、二进制 SHA-256、fixture 树 SHA-256、prompt SHA-256 与完整
  argv（prompt 以 sha256 代替）。六次运行 fixture/prompt SHA 相同（`4958c394cc1d` / `2d0753da7f8a`），
  `start_sha` 每次是新的本地提交但树相同。
- **失败与超时计入分母**：`attempts` 是每个臂所有率的分母；`completed` 要求 `agent_exit == 0` 且
  `is_error == false` 且 subtype 为 success；`timed_out` 由墙钟超时杀进程组；没有 result 封套的运行
  Token 记“未知”（`tokens_known: false`，不填 0），费用 `null`。
- **每项 DoD**：跑完用 `dod check --json --task <id>` 取全部项（generic、project、任务项和 driver 侧
  `truth:*`）；若任务已被臂关闭而评价器是另一份二进制（`evaluate_with` 指向另一臂），评价器先重开
  scratch 里的任务记录再评树，避免候选靠“自己关闭时写下的结论”过关（有专门测试）。本次计划用
  `evaluate_with: "self"`：`2c27d83` 不认识 `owners` 项、忽略 `[[owners.area]]`，用旧二进制评价会把
  “旧代码不认识 owner map”误算成不通过与契约争议；因此各臂用它自己的二进制评价，并用 driver 侧
  truth 检查（不经被测二进制）锚定真实结果。
- **`待复验` 与不采用**：无 A/A 估计（`runs < 2`，或 A/A 两侧二进制 SHA 不同）、任一项/结果在同一臂
  两次运行间翻转、或在 A/A 内翻转，该项与比较都标 `待复验`（`label: "待复验"`，`decision: "reverify"`，
  退出码 2）；成本、Token、墙钟、stop refusals 与 A/A 区间比较，|Δ| ≤ 噪声带宽标 `within-noise` 并带
  `待复验` 标签，不算改进；A/A 自身是 `same-arm`/`no-difference`。`adoption.auto: false`，每个比较
  `adopt: false`；采用仍由人或 `harness evolve keep` 决定。
- **判定**：先看结果（`task_done`、`completed`），结果相同才看 DoD 项得分。

## 实耗（本次，2026-12-21）

| 项 | 实耗 |
|---|---|
| 最终对跑（6 次运行） | **4.9724 USD**、7,275,116 tokens、agent 墙钟 1,447.2 s（约 24.1 min），外层约 25.7 min（15:45–16:11 +04） |
| 试跑与调试（smoke 2 次 + 4 轮 × 6 次，其中 2 轮跑满、2 轮中途停止） | 约 25–30 USD（按会话记账，未逐笔入账；以最终报告为准） |
| 构建（base/fix/degraded 三份 + 测试） | 约 10 分钟（暖缓存） |
| 人工干预 | 0 |

## 未解决 / 限制

- 每臂 n=2、A/A 仅 1 对：噪声带宽，成本类差异不能判定；判定成本需要更多次运行（3–5 次/臂）。
- 真实数据没有超时样本（退化臂先撞预算）；超时路径仅由单元/端到端测试覆盖。
- `truth:*` 检查由 driver 直接在运行工作副本上执行，是给“每项 DoD”加的锚，不属于产品 DoD 项名，命名
  空间 `truth:` 与 harness 自己的项不冲突。
- `run.sh` 的 `build-bins.sh` 需要仓库里有 commit `2c27d83` 与 `8b4c710` 的历史（本仓有）。

## 下一条假设

在 A/A 跑 3–5 次/臂、预算 2.50 USD 与超时 600 s 下，退化臂会至少出现一次 `timed_out`，且 `known-fix` 的
成本差超出噪声带；可证伪方式：重跑 `sh experiments/rsi-002/run.sh`，若 `degraded` 的 `timed_out` 仍为 0
或 `known-fix` 的 `cost_usd` 仍为 `within-noise`，则该假设不成立。

## 2026-12-25 复核 · 在为第 2 轮预留预算之前（issue #90 / RSI-015）

> 这一节说的是**本实验（issue #20）**下一笔钱。路线图 #14 给 #90 点名的是 **#22 / RSI-005** 的三轮循环，
> 那笔钱另有一份决定：[`experiments/rsi-015/cases/rsi-005-three-rounds/README.md`](../rsi-015/cases/rsi-005-three-rounds/README.md)。

**先别按上面“下一条假设”里的参数预留 7.5–12.5 USD。** 上面那条假设（每臂 3–5 次、预算 2.50 USD、
超时 600 s）被原样送进 RSI-015 的时机策略，在预留预算之前裁了一次；**本节不改写上面的任何结论或数字**，
冻结结果 `results/report.json` 一字未动（`plan_sha256 c320a2b195077cce`，sha256
`44f04d9235f98baaa506c0bb245c7014fe7245996814965d4b7f839493587e2c`，由 `experiments/rsi-015/case.py` 在运行前后比对）。

- **决定：先试**（真实 `harness evolve queue --timing FILE --json` 给出 `pilot`，
  `authorization: required`）。这次先试**零成本**：对本报告逐项重算，0 token / 0 USD。
- **分句 a（更高预算下退化臂出现 `timed_out`）：可达，但 2.50 USD 给低了。** 两次退化运行是撞预算停的
  （392.8 s / 563.4 s），燃烧速率 0.003967 / 0.002665 USD/s；活到 600 s 最费的一次需要 **2.3802 USD**，
  2.50 USD 只留 **5.0%** 余量，而这个速率只有两次观测。建议 **≥ 3.00 USD**（26% 余量），超时仍留 600 s。
- **分句 b（每臂多跑几次把 `known-fix` 的成本差推出噪声带）：加次数做不到，这一分句应当停止。**
  噪声带是 A/A 臂的**样本极差**（`rust/src/rsi_compare.rs` 的 `range_of()`，`max - min`），
  运行次数增加只会让它不变或变宽；分句 b 需要带宽从 **1.2578 USD 降到 0.5540 USD 以下**（现宽度的 44.0%）。
  要动它得换判据（例如两均值之差的置信区间）或让基线波动变小——**都不花模型钱**。
- **费用比报价高。** 7.5–12.5 USD 是按本轮每次实耗估的，而本轮退化臂被 1.50 USD **截断**；
  抬到 2.50 USD 后退化臂改为跑到超时，每次约 1.9895 USD，同参数的完整对跑是
  **8.84 USD（每臂 3 次）/ 14.73 USD（每臂 5 次）**。分句 a 不需要 A/A 估计，
  `harness rsi compare --plan <plan> --bins <dir> --out <dir> --only degraded` 两臂各 2 次约 **5.49 USD**。

- **交付日（负责人 2026-12-25 回答：今天）下的最晚开工点：`2026-12-25T22:10:26Z`**
  （按工作日 17:00Z 读则 `15:10:27Z`）= 交付日 − 实施 52.28 min（**实测**墙钟）− 独立复验 52.28 min
  （**假设**：本仓没有独立重跑 `rsi compare` 的实测时长）− 回退 5 min（**假设**）。**还没过期**：
  真实时钟下两种读法分别余约 13.6 h / 6.6 h。**决定因此仍是「先试」，只是被定了日期**——同一个案例
  拿到那个时刻去问，真实二进制答 `now`（现在做），理由 `latest start reached`。
  **交付日并没有让「等」变得可判**：拿掉 `pilot`、补上完整 `wait` 后真实二进制答 `owner_review`
  （`unknown costs or conflicting units`），因为「等能省下什么」仍然未知。分句 b 与交付日无关，仍然是死的。

决定、证据、证伪条件与策略判不了的部分：
[`experiments/rsi-015/cases/rsi-002-round-2/README.md`](../rsi-015/cases/rsi-002-round-2/README.md)。
**预留与花钱仍由负责人决定**：这次调度的结果是 `authorization_required`，一笔都没预留。
