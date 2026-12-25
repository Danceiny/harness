# RSI-005 · 连续跑三轮研究：断点恢复、幂等触发与停机条件（issue #22）

## 结论

**脚本驱动的轮次循环落地在 [`loop.py`](loop.py)。** 一次触发执行一轮的七个步骤，全部调用真实的
本地 `harness` 子命令：`plan`（建任务 + 建带绝对额度的 economics round）→ `select`（`evolve queue`
+ 父轮 `next_hypothesis`）→ `candidate`（`rsi check` + 一次 `economics reserve`）→ `compare`
（`rsi compare`）→ `reverify`（`rsi reverify` 冻结留出折）→ `decide`（接受则 `rsi pr` + `rsi adopt`
落 owner-decision ask；否则写否决记录）→ `next`（下一条假设、effective delivery、关闭任务）。
每步有幂等键写入持久化状态文件；重复触发不重提、不重扣；中断后从第一个未完成步骤恢复；超预算、
无合格候选（`rsi check` 拒绝或 `rsi reverify` 否决）或人工暂停（状态目录的 `PAUSE` 停机文件，
或 answered ask 说 pause）都会停在该步边界，阻断任务，并在下一次触发时从断点继续。

本次演示在真实二进制（`target/debug/harness`）上跑了 **三轮**，另跑 3 个停机/否决演示轮：

| 轮 | 父实验 | 候选 | 结果 | 折 | 成本（ledger 记账） | 下一条假设 |
|---|---|---|---|---|---|---|
| `rsi-005-r1` | `rsi-011` | 默认 brief 预算 1500→2000（人工五步提交） | **accept** → owner ask + `rsi pr` 报告 + rollback 演示；**未合并** | fold-a | 27,200 tok · $0.12 · 1 个有效交付 | 特判样例标题（`Add retry`）的过拟合候选应在变体留出检查上被拒 |
| `rsi-005-r2` | `rsi-005-r1` | 特判 `Add retry`（**自动提交，改进 r1 最费人工的步骤**） | **reject**（hardcoding screen 命中，增益 1.0 < 2.0）；否决记录，**未采用** | fold-a（第 2 次用，轮换到 fold-b） | 27,200 tok · $0.12 · 0 个有效交付 | 轮换到 fold-b 后重测非过拟合的预算修复 |
| `rsi-005-r3` | `rsi-005-r2` | 预算修复（自动提交） | **accept** → owner ask + 报告；**未合并** | **fold-b** | 27,200 tok · $0.12 · 1 个有效交付 | 测试 skip-verification 反例：质量增益过线也要被 screen 拦下 |
| `rsi-005-budget-stop` | `rsi-005-r1` | 预算修复，轮额度 20,000 tok / $0.20 | **stopped_budget** 在 `compare` 前停止 | — | 8,000 tok · $0.036（仅 candidate；compare 未 reserve/settle） | 提高预算或另起一轮 |
| `rsi-005-check-refusal` | `rsi-005-r2` | 预算修复，但 `allowed_paths` 只声明 `brief.rs` | **stopped_no_qualified_candidate**（`rsi check` 拒绝越界文件） | — | 0 tok · $0.00（reservation 已释放） | 把实际改动的文件加入 `allowed_paths` 再提交 |
| `rsi-005-human-pause` | `rsi-005-r1` | 预算修复 | **stopped_human_pause** 在 `compare`，清掉 `PAUSE` 后恢复到 **accept**；**未合并** | fold-b | 27,200 tok · $0.12 | 人工解除暂停后继续 |

**最费人工的一步及其改进**：第 1 轮的候选提交是发布前的人工流程——五条命令（linked worktree、`git
apply`、`git commit`、算 diff sha256 并写 manifest、`rsi check`），由
[`scripts/manual_prepare.sh`](scripts/manual_prepare.sh) 逐步回放并计时：**5 个操作步骤、1.44 s**
（`results/state/operator-log.json`）。第 2 轮明确改进这一步：`candidate` 步骤改用
[`scripts/prepare_candidate.py`](scripts/prepare_candidate.py) 一条命令完成同样五件事，**人工步骤
5 → 0**，脚本耗时 0.48 s（第 3 轮 0.52 s）。`rsi-005-r2` 的 `improvement` 字段记录并校验了
`target_was_previous_most_expensive = true`、`verified = true`。

## 真实与模拟（边界）

| 部分 | 性质 |
|---|---|
| `harness economics`（`round` / `reserve` / `settle` / `release` / `reconcile`）（额度、50/10/40 拆分、按 `call_id`/`event_id` 去重、超额度拒绝、释放） | **真实**二进制，真实账本文件 |
| `harness task new`、`harness task block`、`harness task unblock`、`harness checkpoint`、`harness dod attest`、`harness done`、`harness evolve queue`、`harness ask send`、journal | **真实**二进制，临时 `HARNESS_HOME` |
| `harness rsi check`、`harness rsi pr`、`harness rsi adopt`（owner-decision ask）、`harness rsi rollback` | **真实**二进制，真实 scratch git 仓库（基线 `cb50517`） |
| `harness rsi compare` 的 runner | **模拟**：`scripts/fake_agent.sh` 是确定性的假工程师（checkpoint → `done`，写固定 stream-json 信封）；**没有调用模型**，它报告的 3,300 tokens / $0.0135 是 fixture 声明的模拟用量 |
| `harness rsi reverify` | **真实**二进制与冻结留出规格（`experiments/rsi-011/holdout/holdout.json`）；确定性 shell grader，**0 模型 token**；evidence id 是真实录制的（120 条） |
| 候选提案步骤（`candidate`）的 14,000 token 用量 | **模拟**（fixture 在 `rounds.json` 的 `proposal_usage` 中声明 12,000 input + 2,000 output）：没有模型调用，但记账走真实 `economics reserve/settle` 与去重 |
| 中断（`--crash-after candidate` / `--crash-after-reserve` / `--crash-after submission`） | **模拟**：在步骤边界或 reserve 与 settle 之间退出（exit 75），不是真的杀进程；状态文件与账本状态是真实的，恢复路径真实执行 |
| 人工暂停 | 真实机制：`PAUSE` 停机文件；单元测试另测 answered `harness ask` 回答 “pause”/“resume” 的路径 |

**未授权不合并**：`rsi adopt` 只落 owner-decision ask（`rsi-adopt-source`）并返回 exit 2；每轮的
`decide` 结果都写 `adopted: false, merged: false`。演示全程没有写基线分支，也没有替换运行中的
binary。`rsi-005-r1` 的 `harness rsi rollback` 演示在 detached scratch worktree 里 revert 并确认树与基线一致
（`restored (identical)`）。

## 状态机与幂等

- **状态文件**：`<state-dir>/<round>.json`（schema `harness.rsi005.state/v1`）保存 `parent_experiment`、
  `hypothesis`、`steps`（每步 `status`、`idempotency_key`、`result`）、`resume_from`、`budget`、`cost`、
  `result`、`human_cost`、`improvement`、`next_hypothesis`、`interruptions`、`pauses`、`stopped`。
- **幂等键**：每个 economics 调用用确定性的 `call_id`（`<round>:candidate`、`<round>:compare`）与
  `event_id`（`<round>:candidate:settle` 等）。`economics reserve` 对已持有的 call 返回
  `already_reserved`（不重复占额）；`economics settle` 对同一 `event_id` 返回 `duplicate` 并只记一次。
  候选提交记录在 `<state-dir>/submissions.jsonl`，以 `<round>:candidate:<candidate_id>` 为键；恢复时若
  该键已存在，只重跑 `rsi check` 校验，不 reserve、不 settle、不追加第二行。
- **轮锁**：每个轮一个 `flock` 锁文件；并发触发得到 exit 2 且不写任何东西。已终止状态
  （`awaiting_owner` / `stopped_*`）的重复触发放回 `duplicate_noop`（exit 0）。
- **恢复**：每次触发从 `resume_from`（第一个未 `done` 步骤）继续；已 `done` 的步骤直接跳过。
  `reverify` 若已有该候选的 `report.json` 则复用，不重跑 grader。
- **任务**：`plan` 用 `task new` 建轮任务；停机时 `task block --reason --need --recommend`；正常结束
  `checkpoint` → `dod attest D1` → `done --no-sync`；恢复时先 `task unblock`。

## 中断恢复与重复触发（`rsi-005-r1`、`rsi-005-r2`）

- **r1 中断在 `candidate` 之后**：触发 1 等待人工候选（`waiting_manual_candidate`，已 reserve 15,000
  未 settle）；`manual_prepare.sh` 写入 manifest 并计时；触发 2 完成 `candidate`（settle 14,000）后
  模拟中断（exit 75，`resume_from=compare`）；触发 3 从 `compare` 恢复并走完 `reverify`（fold-a）、
  `decide`、`next`；触发 4、5 是完成后的重复触发 → `duplicate_noop`，无新调用。
  账本 `reconcile`：`calls = [rsi-005-r1:candidate(settled, 14,000), rsi-005-r1:compare(settled,
  13,200)]`，`committed_tokens 27,200`、`committed_cost_micro 120,000`、`dedupe.duplicate_events 0`；
  `submissions.jsonl` 中 r1 只有 1 行。
- **r2 中断在 reserve 与 settle 之间**（`--crash-after-reserve`）：触发 1 只完成 `plan`、`select`，
  `candidate` 已 reserve 15,000 后退出（`resume_from=candidate`）；触发 2 恢复时拿到
  `already_reserved`，随后 settle 一次（14,000），`compare` 一次（13,200），`reverify` 否决；
  触发 3 是完成后的重复触发 → `duplicate_noop`。账本每个 call 恰好 1 条 settle、2 个 call，无重复扣费。
  单测 `test_candidate_submitted_event_interrupts_after_submission_without_resubmitting` 另测了
  提交记录落盘后、步骤标记 done 前中断的情形：恢复后 `reserve` 只调用过 1 次、`settle` 只调用过 1 次、
  `submissions.jsonl` 仍只有 1 行。

## 停机条件

- **超预算**（`rsi-005-budget-stop`）：轮额度 20,000 tok / $0.20 → rsi 份额 10,000 tok。`candidate`
  reserve 15,000 并 settle 8,000（7,000+1,000）后，`compare` 的 reserve 5,000 被账本拒绝
  （`over_budget`：`tokens: session rsi has 8000 committed of its 50% share 10000; 5000 requested`）。
  循环在派发 `compare` 前停止：状态 `stopped_budget`、`resume_from=compare`、`stopped.budget` 快照、
  任务 `task block`（reason 带预算原因、need 为“提高额度或另起一轮”）。账本只有 candidate 一个 call，
  `held_tokens 0`。再次触发为 `duplicate_noop`。
- **无合格候选**：
  - `rsi-005-check-refusal`：`rsi check` 因越界文件拒绝（`docs/configuration.md`、`rust/src/config.rs`
    不在 `allowed_paths [rust/src/brief.rs]`）→ `stopped_no_qualified_candidate`，reservation 被
    `economics release` 释放，`committed_tokens 0`、`cost_micro 0`，没有进入 `compare`/`reverify`；
    写 `rejection.json`（`rejected-at-check`）。
  - `rsi-005-r2`：`rsi reverify` 否决 → `stopped_no_qualified_candidate`，原因 `counterexample screen
    hardcoding hit: adds fixture literal "Add retry"`，质量 `base 3.0 → candidate 4.0`（增益 1.0 <
    `min_gain` 2.0），三份 screen `[hit, pass, pass]`。
- **人工暂停**（`rsi-005-human-pause`）：触发 1 `candidate` 后中断；放入 `state/PAUSE` 停机文件；
  触发 2 在 `compare` 前停止（`stopped_human_pause`，`pauses[0].pause.source = stop_file`），稍早的
  `stopped.budget` 快照显示只有 candidate 一个 settled call、`held_tokens 0`；触发 3 仍暂停
  （`still_paused`，无新调用）；删除 `PAUSE` 后触发 4 清除暂停并从 `compare` 恢复走完（`accept`,
  fold-b）。单元测试覆盖 answered ask：`ask answer <id> "pause: ..."` 会停，之后一条回答
  “resume/continue” 的 ask 会放行。

## 否决路径与可审查候选报告

- **否决路径**（`rsi-005-r2`）：`results/artifacts/rsi-005-r2/rejection.json`（schema
  `harness.rsi005.rejection/v1`）记录 decision `reject`、fold-a、三份 screen 明细、理由、
  quality、28 个 evidence id、`not_adopted: true`、`adopted: false`、`merged: false`。该轮没有调用
  `rsi pr` 或 `rsi adopt`，没有 candidate-report，没有 owner ask，没有 effective delivery；任务以
  “rejected by reverify (reject); rejection recorded, not adopted” 关闭。同一路径也覆盖
  `rejected-at-check`（`rsi-005-check-refusal`）。
- **可审查候选报告**：`results/artifacts/rsi-005-r1/candidate-report.md`、
  `results/artifacts/rsi-005-r3/candidate-report.md`（`harness rsi pr` 生成的 draft），含 Binding
  （base/candidate/diff sha256/round）、Hypothesis、Evidence、Allowed scope、Changed files、Commits、
  Rollback、Reproduce、Adopt gate 清单。r1/r3 的 owner-decision ask 已 `ask send` 到 human 通道
  （r1 `Q-20261222-9b5a28`，r3 `Q-20261222-05fd75`），但未获回答，也未合并。
- **回退演示**：`results/artifacts/rsi-005-r1/rollback.txt`——detached scratch worktree 里 revert 候选
  后与基线树一致（`127186a3…`），`main` 仍在 `cb50517`。

## 产物

| 路径 | 内容 |
|---|---|
| `loop.py` | 循环驱动：`run`（单轮推进/恢复/重复触发/停机）、`status`、`list` |
| `rounds.json` | 6 个轮的定义（三轮 + 预算停机 + check 拒绝 + 人工暂停），schema `harness.rsi005.rounds/v1` |
| `scripts/prepare_candidate.py` | 自动候选提交（幂等：已有同 id manifest 则复用并只重跑 `rsi check`） |
| `scripts/manual_prepare.sh` | 第 1 轮人工五步的回放与计时（`operator-log.json`） |
| `scripts/fake_agent.sh` | `rsi compare` 的离线确定性假工程师（模拟 token 用量固定 3,000+300） |
| `compare/plan-template.json`、`fixture/brief-fixture/` | compare 计划模板与 fixture 仓库（DoD check：`harness brief --source resume` 保留尾部） |
| `patches/brief-budget.patch`、`patches/hardcoding.patch` | 两种候选：预算修复（accept）、特判样例标题（reject） |
| `run_demo.sh` | 一条命令重跑全部 6 轮并归档脱敏产物到 `results/` |
| `tests/test_loop.py` | 14 个状态机测试（对 `tests/stub_harness.py` 跑真实 `loop.py`） |
| `tests/check_results.py` | 61 项对 `results/` 的验收清单检查 |
| `results/summary.json` | 6 轮摘要：父实验、成本、结果、下一条假设、人工成本、改进、证据 id |
| `results/state/` | 每轮状态文件、账本 `reconcile`、触发日志 `triggers.jsonl`、提交日志 `submissions.jsonl`、`operator-log.json` |
| `results/artifacts/` | 候选报告、rollback 演示、否决记录 |
| `results/reports/` | 每轮的 compare 计划与精简报告、reverify 报告与 proposer summary |
| `results/evidence/` | 复验 verdict 引用的 120 条 evidence 元数据（路径脱敏） |
| `results/timings.txt` | `run_demo.sh` 的完整终端记录（路径脱敏） |

## 复现命令

```sh
(cd rust && cargo build --locked --bin harness)
sh experiments/rsi-005/run_demo.sh            # 约 8–10 分钟（暖 cargo target；含 4 次 rsi reverify 构建/运行）
python3 experiments/rsi-005/tests/test_loop.py    # 状态机 14 个测试，约 20–40 s
python3 experiments/rsi-005/tests/check_results.py    # 产物验收 61 项
```

`run_demo.sh` 只在 `${TMPDIR:-/tmp}/rsi-005-demo.*` 下建临时 `HARNESS_HOME` 和 `HOME`，从不触碰真实
`~/.harness`。单轮可手工驱动：

```sh
export HARNESS_HOME="$(mktemp -d)"
python3 experiments/rsi-005/loop.py run --round rsi-005-r1 --state-dir "$HARNESS_HOME/state" --harness ./target/debug/harness
python3 experiments/rsi-005/loop.py status --round rsi-005-r1 --state-dir "$HARNESS_HOME/state" --json
python3 experiments/rsi-005/loop.py list --state-dir "$HARNESS_HOME/state"
```

（`rsi-005-r1` 的 `prep: manual-operator` 需要先由操作者跑 `scripts/manual_prepare.sh` 并在
`<state-dir>/operator-log.json` 留计时记录；其余轮 `prep: auto`。）

## 测试

- `experiments/rsi-005/tests/test_loop.py`（14 个）：中断后恢复不重复扣费/提交、reserve 与 settle 之间
  中断、提交落盘后中断不重提、完成后的重复触发为 no-op、运行中并发触发被锁拒绝、预算停机、
  `rsi check` 拒绝释放 reservation、`rsi reverify` 否决走否决路径、停机文件暂停与恢复、answered ask
  暂停与 resume 回答、首步前暂停、人工候选等待与 operator 计时、三轮父/成本/结果/下一条假设/改进记录、
  拒绝真实 `~/.harness`。
- `rust/tests/rsi_005.rs`：调用上面两个 Python 套件（无 python3 时跳过并打印消息），并断言测试名与
  产物清单。

## 实耗

- 最终演示（`tests/rsi-005-demo-run4`，暖 cargo target）：`run_demo.sh` 墙钟 **475.7 s**（约 7.9 分钟），
  其中 4 次真实 `rsi reverify` 共 321 s（75.5 + 72.0 + 83.1 + 90.5 s，每次构建 base+candidate 两个臂
  并跑 28–32 次 grader）、4 次 `rsi compare` 共 71.9 s、首次 arm 构建 38.6 s。
- 模拟账本记账（**不是真实付费**）：6 轮合计 116,800 tokens / $0.516（r1/r2/r3/human-pause 各
  27,200 tok · $0.12，budget-stop 8,000 tok · $0.036，check-refusal 0）。其中 (12,000+2,000) 提案
  用量按轮 × 4 + (7,000+1,000) × 1 为 fixture 声明；compare 的 3,300/run 来自假工程师信封；
  reverify 为 0 模型 token。**真实模型花费 = 0。**
- 人工介入：轮内 **0**（r1 的 5 步人工候选提交是发布前流程的回放，计时 1.44 s）；owner 审阅
  待定，未计入人工时间。
- 调试期间另运行 `run_demo.sh` 4 次（每次 475–580 s）用于修正归档与轮次联动；不计入最终产物。

## 未解决与下一条假设

- **演示没有真实模型调用**：提案用量是 fixture 声明的，compare 的工程师是假脚本。下一轮应把
  `proposal_usage` 换成真实 `claude -p` 提案调用的 usage（由调用方上报后 `economics settle`），并把
  `rsi-005-r1` 的人工提交计时改为真实操作者的分钟数而非脚本回放秒数。
- **中断是模拟的**（步骤边界/预留后主动退出，exit 75），不是 SIGKILL；真实进程在 `rsi compare`
  或 `rsi reverify` 进行中被杀时，临时目录与 lease 的回收依赖 `harness gc`，尚未在演示中覆盖
  （`rsi reverify` 自己为 arm tree 加了 lease）。下一轮：在 `reverify` 运行中 `kill -9` 并验证恢复。
- **人工暂停只演示了停机文件**；answered ask 的 “pause”/“resume” 只在单元测试覆盖，未在真实二进制
  的演示里走一遍（`ask answer` 需要先 `ask add/send` 一条 `rsi-loop-*` 控制 ask，循环本身目前只在
  读取时识别，不主动创建控制 ask）。
- **预算停机停在一轮中间后，恢复需要另起一轮或提高额度**：循环不会在原 economics round 上追加
  额度（账本不可改额度），状态保留 `resume_from` 供人工决定。下一轮可加“续轮”：以同一 `resume_from`
  和新的 `economics_round` 继续剩余步骤。
- **`select` 的队列输入是空的**：演示的临时 home 没有历史信号，`evolve queue --json` 返回空列表；
  轮假设实际来自 `rounds.json`（与父轮 `next_hypothesis` 做一致性校验）。下一轮可把
  `experiments/rsi-009` 的历史样本导入临时 home，让 `select` 真正从队列选题。
- **没有新增 harness CLI 命令**：循环完全是现有子命令之上的脚本；`rust/tests/docs.rs` 对新文档与
  归档产物里的 `harness …` 提及照常校验。

## RSI-015（#90）：在预留前执行的时机策略

`loop.py` 另有一个**默认关闭**的时机策略开关：`--timing-policy off|on`（或轮次定义里的
`timing_policy`），配套 `--timing FILE`（#86 时机案例）、`--timing-map FILE`（显式候选映射，
`harness.rsi015.policy/v1`）、`--now`（固定时钟）、`--events`（#88 时钟事件）、`--deferral-state`、
`--started`。关闭时原 #22 路径逐字节不变；打开后 `select` 在构建候选、`economics reserve` 与任何
付费调用之前检查真实 `evolve queue --timing --json` 决定、#88 暂缓触发状态、授权、绝对余额上限、
人工暂停与父轮建议，首位暂缓时选择下一个符合条件且有方案的候选，全都暂缓时正常结束并报告下次复查
时间、信号与负责人。详见 [`experiments/rsi-015/README.md`](../rsi-015/README.md)。

## 2026-12-25 复核 · 在为下一次运行预留预算之前（issue #90 / RSI-015）

**本循环的下一次运行已经按现行时机策略裁过一次，决定是「先试」，而那次先试零成本跑完后的结论是：
这条假设是两半，先买便宜的那半。** 在 `plan` 步骤的 `harness economics round` 设额度之前看这一节。

- **便宜的一半（本 README 第一条未解决项点名的那半）：三轮真实 `claude -p` 提案调用 0.1980 USD**
  （sonnet；opus 0.9900、haiku 0.0528），按产品自带价目表（`builtin-2026-12-20`，`economics settle`
  用的同一张表）给 `rounds.json` 里声明的 12,000+2,000 token 定价。**不需要改比较计划，现在就能买。**
- **贵的一半（本 README 没点名的那半）：比较器换真实工程师，三轮 12 次运行 1.52–18.70 USD**
  （按本仓唯一的真实 headless 工程师实测，RSI-002 的 6 次 0.1263/0.8287/1.5584 USD 外推；
  本循环的 fixture 是本仓自己，所以这是**下界**）。**而且它先被计划自己卡死**：
  [`compare/plan-template.json`](compare/plan-template.json) 仍是假工程师的上限
  `budget_usd: 0.05`、`timeout_s: 60`——0.05 USD 比最便宜一次实测真实运行还低 **2.5 倍**，
  60 s 会砍断 6 次里的 **5 次**。不先抬这两个上限就换真实工程师，买到的是 12 次撞预算的运行和零个比较。
- **比例**：第一条占平均总额 10.14 USD 的 **2.0%**；两半可以分开买。

- **交付日（负责人 2026-12-25 回答：今天）下的最晚开工点：`2026-12-25T22:55:59Z`**
  （按工作日 17:00Z 读则 `15:56:00Z`）= 交付日 − 实施 54.97 min（**实测**）− 独立复验 4.01 min
  （**实测** `rsi reverify` 均值 80.28 s × 3）− 回退 5 min（**假设**）。**还没过期**：真实时钟下两种
  读法分别余约 14.3 h / 7.3 h。**决定仍是「先试」，只是被定了日期**——同一案例拿到那个时刻去问，
  真实二进制答 `now`（现在做），理由 `latest start reached`。**交付日没有让「等」变得可判**
  （拿掉 `pilot`、补上完整 `wait` 后答 `owner_review`：等能省下什么仍然未知），
  **也没有解锁贵的那半**——挡它的是上面那两个上限，是计划问题不是钱的问题。便宜那半放得进今天。

- **补记：上面那两个上限的“挡法”即将改变，数字不变。** `claude/rsi005-real-caps` 让轮次自己指定
  比较用的工程师，并在解析计划前拒绝低于实测下界（0.1262944 USD / 313.5 s）的上限。合入后：
  换真实工程师而不抬上限，**不再是白跑 12 次撞预算的运行，而是直接被拒、一分不花**；
  抬上限有两条路，都通但不等价（`a0a1ec1` 实测）：补**共享模板**会一起抬高那道拦阻对**每一个轮次**
  的基准；写进**轮次自己的 `compare.runner`** 不会，而且只有在那里，“哪个工程师”和“什么上限”才写在
  一起。（`ca5e8ac` 上曾有一段时间补模板是空操作，已在 `a0a1ec1` 修掉。）
  上面的 0.05 USD / 60 s 与 1.52–18.70 USD 都不受影响。

决定、证据与证伪条件：
[`experiments/rsi-015/cases/rsi-005-three-rounds/README.md`](../rsi-015/cases/rsi-005-three-rounds/README.md)。
**预留与花钱仍由负责人决定**：这次调度的结果是 `authorization_required`，一笔都没预留。
（另一个案例 [`cases/rsi-002-round-2/`](../rsi-015/cases/rsi-002-round-2/README.md) 是 **#20 / RSI-002**
第 2 轮对跑的钱，不是本循环的。）
