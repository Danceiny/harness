# SELL-05 · 从同一组证据生成市场教育、定位和试用入口（issue #36）

Issue [#36](https://github.com/Danceiny/harness/issues/36)（路线图 #14，依赖 #34 客户问题卡与 #35 机会包）。
本目录是**离线表达实验**：同一受众、同一组证据，两种表达（A 教读者计算多 Agent 并行的协调成本；B 直接展示如何定位验证等待），
两版的首屏、GitHub description、README 首段、Changelog 与 X 草稿统一指向**一个可复现的计时试用动作**。
**只准备材料：没有发布、没有联系客户、没有启用遥测、没有改产品代码。**

**结论。** 两版表达各有 5 份素材（共 10 份），全部指向同一个试用动作 `sh experiments/sell-05/try.sh` → 末行 `sell05-try-ok`；
每条性能数字都绑定版本（harness 0.2.0）、提交（`4c53dae` / `d5cb9de` / `5bd0270` / `b3858d1` / `4a9dc42`）和证据 id（`E-20261221-9649e7`、
`E-20261221-ae4c2a`、`E-20261221-dc5480`、`E-20261221-2b0acd`、`E-20261221-f3dbd3`、`E-20261221-9ab3ac`；2026-12-24 起 `C5` 绑定 `E-20261221-8d4417`），没有绑定的一律标为假设（`[H…]`）或
示例算术（`[EX1]`）；`claims.json` 定义全部标签，`test_materials.py` 自动检查"未绑定的性能数字为 0"。定位版本（v1）、目标群体、
想让读者记住的一句话与**复述测试**保存在 `positioning.json` 与 `restatement-test.md`；PR 模板片段在 `pr-template-snippet.md`，
并已写入 `.github/PULL_REQUEST_TEMPLATE.md`。**复述测试未对真人执行**（属于对外触达，需单独授权），所以两版状态都是
`draft_offline_not_published`，拿不出哪一版更好的读者数据——这是本 issue 交付里唯一未做的验证。

## 目录

| 路径 | 内容 |
|---|---|
| `variants/A-coordination-cost/` | 变体 A（计算协调成本）：`hero.md`、`github-description.txt`、`readme-first-paragraph.md`、`changelog-entry.md`、`x-draft.md` |
| `variants/B-locate-the-wait/` | 变体 B（定位验证等待）：同 5 份素材 |
| `try.sh` | 可计时试用脚本：构建 → 缩放复现 #9/#18 席位争用 → 两条并发 golden lane → 末行 `sell05-try-ok` |
| `timed-trial.md` | 试用脚本说明：起点、预期输出、失败处理、撤销步骤、已知边界 |
| `claims.json` | 全部性能声明标签（`C1`–`C7` 测量、`EX1` 示例算术、`H…` 假设）的版本/提交/证据 id/来源文件/数值复核 |
| `positioning.json` | 定位 v1：目标群体、两版各自的一句话（中英）、共用试用动作、下一条假设 |
| `restatement-test.md` | 复述测试：每版想让读者记住的一句话、做法、通过线、判伪（claim leak）、记录格式 |
| `pr-template-snippet.md` | PR 模板片段：用户可见变更说明谁受益、如何验证；纯内部变更可跳过；以及它在模板中的位置 |
| `test_materials.py` | 自动校验：素材齐全、同一受众/同一试用动作、X 草稿 ≤280 字符、每条标签有定义/版本/提交/证据 id、**未绑定数字为 0**、无本机路径/邮箱 |
| `results/trial.json`、`results/warm.log`、`results/cold.log` | 计时试用的结构化记录与输出（两条证据：热构建 `E-20261221-f3dbd3` 15.65 s、冷构建 `E-20261221-9ab3ac` 29.02 s） |
| `results/evidence/` | 试用证据元数据副本（`harness prove` 记录在临时 `HARNESS_HOME`，未触碰真实 `~/.harness`） |

## 两种表达（同一受众、同一组证据、同一个试用动作）

受众（`positioning.json` `audience`）：同一仓库上并行跑 2–4 个 coding agent 的技术负责人（2–5 人小团队，假设，待外部验证）。
两版共用同一组证据（SELL-03 问题卡、SELL-04 机会记录、RSI-006 测量），区别只在**表达方式**：

| | A `A-coordination-cost` | B `B-locate-the-wait` |
|---|---|---|
| 表达 | 教读者算账：每多一个并行 Agent，多一笔协调成本 | 直接给方法：先定位验证等待藏在哪里，再选修复 |
| 想让读者记住的一句话（EN） | Every parallel agent adds a coordination bill: measure it before you pay it. | Before you add another agent, find where the verification wait actually is. |
| 想让读者记住的一句话（中文） | 每多开一个并行 Agent，就多一笔协调成本：先量，再付。 | 加下一个 Agent 之前，先定位验证等待到底在哪里。 |
| 核心概念 | 每次合格交付成本 = 等待分钟 × 被阻塞 lane × 每分钟成本 + 人工分钟 × 每分钟成本（`[H2]`） | 等待藏在三处：共享席位、外部锁、门禁自身时长（`[H-B2]`） |
| 首屏钩子 | 公式 + 计时试用打印等待分钟 | 问题 + 计时试用区分席位等待与门禁时长 |
| 试用动作 | `sh experiments/sell-05/try.sh` → `sell05-try-ok` | 同左 |
| 假设（非声明） | `H1`、`H2` | `H-B`、`H-B2` |

每版 5 份素材都在正文（`---` 之前）点名同一个试用动作和预期输出 `sell05-try-ok`；正文里的每个性能数字都带 `[C…]` 标签，
文末绑定清单给出定义、版本、提交与证据 id。

## 每条性能承诺的绑定（claims.json 的摘要）

| 标签 | 类型 | 声明要点 | 版本 / 提交 | 证据 id | 来源与限制 |
|---|---|---|---|---|---|
| `C1` | 测量 | 私有席位修复后两条并发 golden 回放墙钟 214.09 s vs 串行对照 193.37 s（各 17 例） | 0.2.0 / `4c53dae`（并入 `d5cb9de`） | `E-20261221-9649e7`、`E-20261221-ae4c2a`、`E-20261221-dc5480` | `experiments/rsi-006/results/metrics.json`；n=1，单机 14 核 macOS，仅 golden |
| `C2` | 测量 | 同一次并发运行：等待 0.0 分钟、0 次重跑、0 次结果混用 | 同上 | 同上 | 证据 id 的 head/exit 各自绑定 lane（0 / 101） |
| `C3` | 测量 | 一次被动观测：全量 `make verify` 1447.92 s（24 分 08 秒），单测 1267.42 s、golden 154.95 s；第三条 lane 等锁 689 s（11 分 29 秒） | 0.2.0 / `5bd0270` | `E-20261221-2b0acd` | `experiments/sell-03/results/observation.json`；被动 n=1，非受控 |
| `C4` | 测量 | 修复前（`b3858d1`）两条回放共用固定席位：一路读到另一路的文件，两个席位都消失 | 0.2.0 / `b3858d1` | 无证据 id（见下） | `experiments/rsi-006/results/results.jsonl` 的 `old-seat-repro`；确定性复现 |
| `C5` | 测量（仅定性，不引用时长） | SIGKILL 一路后另一路仍 exit 0 完成；下一次回放清扫残留席位根 | 0.2.0 / `8eee4dc`（含修复；2026-12-21 原绑定 `4c53dae`） | `E-20261221-8d4417`（2026-12-24 绑定；原为无证据 id，见下） | `experiments/rsi-006/results/full-gate-metrics.json` 的 `other_experiments` 中 `interrupt`（全量 `make verify`，杀后 242.02 s 另一路完成，n=1）；原绑定是 `results.jsonl` 的 `interrupt`，只跑 `golden_tasks_v1` 一个区 |
| `C6` | 测量 | 席位隔离只去掉损坏与席位等待，不改变门禁自身时长（golden 约 3.5 分钟，全量门禁由单测主导） | 0.2.0 / `5bd0270`、`4c53dae` | `E-20261221-2b0acd`、`E-20261221-ae4c2a` | 同上；n=1 |
| `C7` | 测量 | 本试用脚本在 14 核 macOS 上的墙钟：热构建 15.65 s、冷构建 29.02 s | 0.2.0 / `4a9dc42` | `E-20261221-f3dbd3`（热）、`E-20261221-9ab3ac`（冷） | `results/trial.json`；n=1，各一次 |
| `EX1` | 示例算术（非测量） | 11.5 分钟 × 1 条被阻塞 lane × $1/分钟 = 每次交付 $11.50 | — | 输入 11.5 分钟来自 `C3` / `E-20261221-2b0acd` | 单价是假设，不是报价 |
| `H1` `H2` `H-B` `H-B2` | 假设（非声明） | 见 `claims.json` 的 statement 与 falsifier | — | — | 每条都写了证伪条件 |

**关于没有 harness 证据 id 的两条**：`C4`（旧席位确定性复现，`repro_old_seat.py`）与 `C5`（中断实验，`run.py interrupt`）由
`experiments/rsi-006/run.py` 直接跑 `cargo`/Python 并把 JSON 追加到 `results.jsonl`，**没有经过 `harness prove`，所以没有 E-id**；
本材料如实写"无证据 id"并给出可复核的 `results.jsonl` 模式名，没有补造 id。版本说明：`rust/Cargo.toml` 是 `0.2.0`，
最新发布标签 `v0.2.0`（`b48e1bb`）**早于**修复，修复在未发布的 0.2.0 主线树里（首次引入 `65ec82e`，`4c53dae` 定型，合并为 `d5cb9de`）。

**复核说明（2026-12-24，main `ec499cd`，harness 0.2.8）**：上段是 2026-12-21 写作时的状态，原样保留。之后有两处变化：
① 修复已随 **0.2.1** 发布（[CHANGELOG.md](../../CHANGELOG.md) 0.2.1 的 "Two `make verify` runs at once no longer corrupt each other"），
main 现为 0.2.8，`try.sh` 打印 `version=0.2.8`；10 份素材里"未发布 / `v0.2.0` 标签早于修复"的说法已改为"随 0.2.1 发布"
（测量仍是在 0.2.0 开发树上做的，绑定里照写）。② #18 交付了全量 `make verify` 的中断实验并留了证据 id，
`C5` 改绑 `E-20261221-8d4417`（元数据副本 [experiments/rsi-006/results/evidence-full/E-20261221-8d4417.meta.json](../rsi-006/results/evidence-full/E-20261221-8d4417.meta.json)），
声明与文案不变；原绑定保留在 `claims.json` 的 `C5.binding_v1`。`C4` 仍无证据 id。`positioning.json` 的机会 id 改为
`opp-20261221-parallel-verify-wait`（与 #34 问题卡、#35 机会记录一致；原为 `opp-parallel-verify-wait`）。

## 可计时试用（统一入口）

```sh
sh experiments/sell-05/try.sh
```

预期末行：`sell05-try-ok`。详细说明（起点、预期输出、失败处理、撤销步骤、已知边界）见 [timed-trial.md](timed-trial.md)。
脚本做三件事：① `cargo test --locked --test golden --no-run` 构建到临时 target；② 跑 `experiments/sell-04/measure_parallel_verify.sh`
的缩放席位争用测量（并发 vs 串行对照）；③ 在同一共享 `$TMPDIR`/`HARNESS_HOME` 下并发跑两条 golden lane（默认 `golden_setup`，
1 例约 8–12 s；`--full` 为 17 例约 3.5 分钟），断言两路 exit 0、`test result: ok` 且无残留 `harness-golden*` 根。
所有写入都在临时目录；失败时保留临时目录并打印 `logs=` 与 `rollback=rm -rf <dir>`；成功后自动清理。

本材料记录的计时试用（`results/trial.json`）：热构建 `E-20261221-f3dbd3`（15.65 s）、冷构建 `E-20261221-9ab3ac`（29.02 s），均 exit 0、末行 `sell05-try-ok`；输出见 `results/warm.log` / `results/cold.log`，元数据副本在 `results/evidence/`。

## 全量 golden 版本的实测（`--full`，17 例并发两路）

- 第一次 `--full` 尝试（14:33–14:38，机器负载均值约 14–18，同机还有别的 worker 在跑 `make verify`）：**失败**。
  lane B 17/17 通过（263.25 s）；lane A 在建模板时 `harness setup` 子进程被信号终止（`exit None`），
  `golden_auth_check` 因模板目录不完整（`rust/tests/support/mod.rs:646` 的 `append` 报 ENOENT）失败，16/17。
  失败后脚本按设计保留临时目录并打印 `rollback=rm -rf <dir>`；日志经脱敏（去掉本机绝对路径）后存为
  `results/full-attempt-lane-a.log`、`results/full-attempt-lane-b.log`、`results/full-attempt-seat.log`。
  未找到对应的系统崩溃报告，**根因未定**：最可能是高负载下 `harness setup` 子进程被杀或启动失败（属于本机资源/负载因素，不是席位混用——
  两路的席位根互不相同，lane A 的失败与 lane B 的结果无关）。`--full` 结果与重试记录见 `results/trial.json` 的 `full_runs`。
- 这说明试用脚本的默认 `--area golden_setup` 是更稳的计时试用；`--full` 在共享高负载机器上可能因资源因素偶发失败，
  失败时按 `timed-trial.md` 的失败处理保留日志并重跑一次。

## 复现与校验

```sh
# 素材与声明的自动校验（纯 Python 3 标准库，不需要网络）
python3 experiments/sell-05/test_materials.py

# 计时试用（热构建：复用仓库 target/；本机 15.65 s）
sh experiments/sell-05/try.sh --target target

# 计时试用（冷构建：默认，全部在新临时目录；本机 29.02 s）
sh experiments/sell-05/try.sh

# 试用的全量 golden 版本（17 例并发两路；热构建下每路约 3.5 分钟）
sh experiments/sell-05/try.sh --target target --full

# 在临时 HARNESS_HOME 中用 harness prove 记录一次试用（不碰 ~/.harness）
export HARNESS_HOME="$(mktemp -d)" && harness prove --label "sell-05 timed trial" -- sh experiments/sell-05/try.sh
```

`test_materials.py` 的检查项：必需文件齐全、`try.sh` 可执行且 `sh -n` 通过、两版同一受众、每份素材都点名同一试用动作和
`sell05-try-ok`、X 草稿正文 ≤280 字符、每个被引用的 `[C…]/[EX…]/[H…]` 在 `claims.json` 有定义、测量类标签有版本/提交/证据 id
（有元数据副本，或写明无 id 的原因）且其数值出现在来源证据文件中、示例有输入和"非测量"注记、假设有证伪条件、**每份素材正文中
每个小数或多位数数字都被同一素材引用的标签绑定**（版本字面量 `0.2`/`0.2.0` 除外）、`timed-trial.md` 四要素齐全、
`positioning.json` 保存版本/受众/一句话/复述测试引用、`restatement-test.md` 含一句话/通过线/判伪/记录格式、PR 片段含
who benefits / how to verify / internal、无本机绝对家目录路径和邮箱。

## 定位版本、复述测试与 PR 模板片段

- **定位 v1**（`positioning.json` `versions[0]`，状态 `draft_offline_not_published`）：目标群体、两版各自的核心概念、中英一句话、
  共用试用动作、两版共用的 `restatement_test` 引用，以及 `decision = hold both variants as offline drafts`。
- **复述测试**（`restatement-test.md`）：3–5 位目标读者、每人只看一版首屏 30 秒、10 分钟后用一句话复述；通过线 ≥3/5 复述出核心概念、
  ≥2/5 记得试用动作、0 人说出绑定表以外的性能数字（claim leak）；判伪与记录格式 `results/restatement.json` 已写定。
  **未运行**：对真人测试属于对外触达，issue #36 明确"不自动发布、联系客户"，需单独授权。
- **PR 模板片段**（`pr-template-snippet.md`）：两行放在 `**What is true now**` 之后、`**How you know**` 之前——
  "Who benefits (skip for purely internal changes)" 与 "How to verify (skip for purely internal changes)"；
  用户可见变更写清谁受益、如何验证；纯内部变更写 `skip — internal only` 或省略。已同步进 `.github/PULL_REQUEST_TEMPLATE.md`。

## 离线边界与已知局限

- **没有做（需单独授权）**：发布任何素材、改 GitHub description 或 README 正文、发 X、联系读者做复述测试、真实用户试用、付费验证。
- **证据强度**：所有测量都是本仓 n=1、单机（14 核 aarch64 macOS）、单仓库；`C3` 是被动观测非受控实验；外部来源仍为 0（见 SELL-03 问题卡）。
  两版文案都明写 n=1 与"假设非声明"；不把 `H1`/`H2`/`H-B`/`H-B2` 写成承诺。
- **试用脚本边界**：默认只并发跑 `golden_setup`（1/17 例），`--full` 才是 17 例；全量 `make verify` 的约 20 分钟单测不在脚本内。
- `C4`/`C5` 无 harness 证据 id（原因见上）；`C7` 的热/冷墙钟是本机实测，别的机器不同。

## 实耗

| 项 | 实耗 |
|---|---|
| 预算 | 1 个 worker 会话（本分支 `rsi/36-positioning`），按本轮实际 token 记账 |
| `test_materials.py --self-test` | 0.77 s，`E-20261221-3f2ded`（head `453f2e9`，exit 0；元数据副本在 `results/evidence/`） |
| 计时试用（热构建，`--target target`） | `E-20261221-f3dbd3`：见 `results/trial.json` |
| 计时试用（冷构建，默认） | `E-20261221-9ab3ac`：见 `results/trial.json` |
| 外部服务 / 发布 / 联系客户 / 遥测 | 0（全部离线；未对外发送任何内容） |

## 下一条假设

如果 3–5 位目标读者各看一版首屏 30 秒，≥3/5 能用原话复述该版的核心概念、≥2/5 记得计时试用动作、且 0 人说绑定表以外的性能数字，
那么该版可以进入经授权的试点；复述通过人数更多的那版优先发布。可证伪：<2/5 复述出核心概念，或出现任一 claim leak
（读者说出未绑定的数字），或读者只记得命令却说不清为什么值得试。执行前需单独的授权 ask（对外触达）。
