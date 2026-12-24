# SELL-01 · 用第一轮自研实验（RSI-000）写两份可核验的故事（issue #30）

**结论先行**：本目录是 #30 的交付——围绕已合入的 RSI-000（issue #15，[experiments/rsi-000/](../rsi-000/README.md)）
写两份一页稿：[CEO 版](story-ceo.md)（招聘、配置、部门预算与交付）与[投资人版](story-investor.md)（单位成本、上游复用与复利证据），
附[三分钟可复演演示](demo.md)（脚本 [demo.sh](demo.sh)）、[五个客户访谈问题、试点报价假设与否决条件](interview-and-pricing.md)。
**只准备材料：没有联系任何人，没有发布，没有对外发送任何东西。**

**最重要的一句限定**：RSI-000 是**一次**修复、**一个**约 3 行的默认值改动、**一次**成功的盲测尝试（3 次里 1 次）。
它证明的是"这条流水线能在一个小修复上产出与已合入修复逐字节相同的补丁，并留下可核验的证据"，
**不能**据此推算整家公司节省的岗位、比例或金额。两份故事里每个数字都标了 **已验证 / 估算 / 待验证**，并写明什么会证伪它。

## 目录

| 文件 | 内容 |
|---|---|
| [story-ceo.md](story-ceo.md) | 一页稿 · 给 CEO：招聘、配置、部门预算、交付 |
| [story-investor.md](story-investor.md) | 一页稿 · 给投资人：单位成本、上游复用、复利证据 |
| [demo.md](demo.md) | 三分钟演示讲稿：投入、产物、人工介入、失败（含两次失败尝试与费用/时间） |
| [demo.sh](demo.sh) | 演示脚本：在 `/tmp/sell-01-demo` 重建旧版与候选、跑 23 条冻结断言、比对 diff 与 `2b710a9` |
| [interview-and-pricing.md](interview-and-pricing.md) | 五个客户访谈问题、试点报价假设、否决条件（仅材料） |
| [results/demo-run.log](results/demo-run.log) | 本次 `demo.sh` 经 `harness prove` 的完整输出（`E-20261221-a19eb9`，exit 0，25.5 s） |
| [results/evidence/E-20261221-a19eb9.meta.json](results/evidence/E-20261221-a19eb9.meta.json) | 演示证据元数据副本（记录在临时 `HARNESS_HOME=/tmp/sell-01/evidence-home`，未触碰真实 `~/.harness`） |
| [results/evidence/index.jsonl](results/evidence/index.jsonl) | 该临时证据库的索引（只含本次演示一条） |
| [results/verify-pr-branch-summary.txt](results/verify-pr-branch-summary.txt) | 本 PR 分支的门禁结果：原定的机器级锁 `make verify` 未留下记录；文件里是 PR #57 的 GitHub CI `make verify` 摘要行（见 [README 末节](#本-pr-分支的门禁)） |
| [scripts/check_stories.py](scripts/check_stories.py) | 最小校验脚本：必需文件、两份故事的三个标签与否证条件、证据 id 都有元数据副本、演示四要素、五个问题/报价/否决条件、无本机绝对路径、`demo.sh` 可执行且语法合法 |

## 证据总表（每个数字的出处）

| 编号 | 事实 | 状态 | 证据 |
|---|---|---|---|
| F1 | 旧版 `cb50517` 在 23 条冻结断言上 20/23、exit 1，恰好失败 `long/tail.skills`、`long/tail.method`、`long/tail.done` | **已验证** | `E-20261220-4cb871`（[meta](../rsi-000/results/evidence/E-20261220-4cb871.meta.json) · [old.json](../rsi-000/results/old.json)）；本次复跑 `E-20261221-a19eb9`（[demo-run.log](results/demo-run.log)） |
| F2 | 盲测候选（尝试 C）23/23、exit 0 | **已验证** | `E-20261220-c78417`（[meta](../rsi-000/results/evidence/E-20261220-c78417.meta.json) · [candidate.json](../rsi-000/results/candidate.json)）；本次复跑 `E-20261221-a19eb9` |
| F3 | 参考修复 `2b710a9`（合并 `162aadc`，PR #7）的二进制 23/23、exit 0 | **已验证** | `E-20261220-02be62`（[meta](../rsi-000/results/evidence/E-20261220-02be62.meta.json) · [reference.json](../rsi-000/results/reference.json)） |
| F4 | 候选 diff 与已合入修复 `2b710a9` 的代码 diff 逐字节相同（3 文件 3 行：`1500→2000`，`docs/configuration.md`、`rust/src/brief.rs`、`rust/src/config.rs`） | **已验证** | [candidate.diff](../rsi-000/candidate.diff) 与 [reference-code.diff](../rsi-000/reference-code.diff) sha256 均为 `d51042d4…`；`demo.sh` 步骤 4 现场 `git diff 2b710a9^ 2b710a9` 比对（`E-20261221-a19eb9`） |
| F5 | 冻结断言脚本 `assert_brief.py` 写定于 `2026-12-20T22:58:36Z`，早于候选首次编辑 `23:28:00Z` 30 分钟，且早于尝试 A/B（均未留编辑）之后；脚本冻结后未改（sha256 `11960126…`） | **已验证** | [FREEZE.json](../rsi-000/FREEZE.json)；本次 `shasum -a 256` 复核一致 |
| F6 | 三次盲测尝试：A 被 `timeout 1500` 杀掉（65 次工具调用，无落盘编辑，无费用结果事件）；B 100 轮触 `$3.00` 上限、`error_max_budget_usd`、`$3.0606`、1484.9 s、无落盘编辑；C `success`、21 轮、115.3 s、`$0.1760`、20 次工具调用、input 13,494 / cache_read 112,256 / output 4,979 tokens | **已验证** | [candidate-runs.json](../rsi-000/results/candidate-runs.json)；[README 候选生成](../rsi-000/README.md#候选生成盲测) |
| F7 | 有费用数字的两轮合计 `$3.2366`（B + C）；A 无费用数字（未知，不记为 0） | **已验证** | [results.json](../rsi-000/results.json) `cost` |
| F8 | `make verify`：旧版 exit 2、1224.69 s、lib 916 过/1 败、golden 9 例败；候选 exit 2、1380.78 s、lib 917 过/0 败、golden 同 9 例败；PR #48 分支 exit 0、1262.4 s、lib 933、docs 18、golden 15 | **已验证** | `E-20261220-0fccb5`、`E-20261220-bda65f`、`E-20261221-727794`（[verify-old-summary.txt](../rsi-000/results/verify-old-summary.txt) · [verify-candidate-summary.txt](../rsi-000/results/verify-candidate-summary.txt) · [verify-pr-branch-summary.txt](../rsi-000/results/verify-pr-branch-summary.txt)） |
| F9 | 候选单独不能使 `make verify` 变绿：差的 9 个 golden 期望重录是机械步骤，参考修复 `2b710a9` 做的正是这 9 例（`expected/` 3 文件 13 行） | **已验证** | `git show --stat 2b710a9`；`E-20261220-bda65f` |
| F10 | 冻结断言一次约 2 s（旧版 2.08 s、候选 2.13 s、参考 2.33 s；本次复跑 25.5 s 含两次从零构建） | **已验证** | `E-20261220-4cb871`、`E-20261220-c78417`、`E-20261220-02be62`、`E-20261221-a19eb9` |
| F11 | 候选运行在独立克隆（仅 fetch `cb50517`、无 `origin`、`git cat-file -t 2b710a9` 失败、独立 `HOME`、`--bare --restricted`、`env -i`、无网络）；三次流扫描无网络调用、`2b710a9`/`162aadc` 出现 0 次 | **已验证（按记录）** | [results.json](../rsi-000/results.json) `candidate.isolation`；原始流未入库（`/tmp/rsi-000/candidate-stream*.jsonl`） |
| F12 | 协调者墙钟约 6 小时（2026-12-20T18:49Z–2026-12-21T00:55Z），绝大部分是等两次 `make verify` 与三次候选 | **已验证（自报）** | [results.json](../rsi-000/results.json) `cost.coordinator_wall` |
| F13 | RSI-001（#16，PR #49）把同一问题（`brief-default-budget-fits-levels`，起点 `cb50517`，修复 `162aadc`）收为 4 个回放种子之一（3 个探索 + 1 个 holdout 变体，3 个问题组） | **已验证** | [rsi/README.md](../../rsi/README.md)；`harness rsi seeds --report`（临时 home 复跑，4 seeds / 3 groups） |

## 已验证 / 估算 / 待验证（全目录统一口径）

- **已验证**：有证据 id、提交哈希或可复跑命令，且本次交付中复核过（上表 F1–F13）。
- **估算**：由已验证数字做的算术（例如"按 C 的单次成本算，10 次约 $1.76"），**不是**观测；必须写出假设与区间。
- **待验证**：没有数据，或只有单一来源/自报。故事里凡涉及"客户是否愿意付费、能否省人、能否推广到别的修复"都在此列，并写明证伪条件。

**不做的事**：不从一次修复推算整家公司节省的岗位；不把"一次成功"说成"成功率 1/3"（3 次尝试是同一模型、同一任务、提示词不同的开发过程，不是独立同分布样本）；
不把"候选 23/23"说成"候选可独立合入"（F9：单独仍红 9 例 golden）。

## 三分钟演示（摘要，讲稿见 [demo.md](demo.md)）

```sh
sh experiments/sell-01/demo.sh            # 约 30–60 s 墙钟；打印结果并退出 0 表示复现成功
```

本次实跑：`E-20261221-a19eb9`，exit 0，25.5 s（两次从零构建 + 两组断言 + diff 比对；见 [results/demo-run.log](results/demo-run.log)）。
旧版 20/23 exit 1（`tail.skills`、`tail.method`、`tail.done`），候选 23/23 exit 0，候选 diff 与 `2b710a9` 代码 diff 逐字节相同。
brief 字符数与记录值相差 +5，恰好等于 scratch 根路径长度差（`/tmp/sell-01-demo` 比 `/tmp/rsi-000` 长 5 字符）；把路径替换后，6 份 brief 与 [results/old.json](../rsi-000/results/old.json)、[results/candidate.json](../rsi-000/results/candidate.json) 中的记录逐行一致。

校验材料（只读）：

```sh
python3 experiments/sell-01/scripts/check_stories.py experiments/sell-01
```

**复跑时发现的两处记录小瑕疵（不影响结论，已如实记下）**：
1. [rsi-000/README.md](../rsi-000/README.md#复跑命令) 的"复跑命令"块把构建产物路径写成 `/tmp/rsi-000/old/target/debug/harness`，
   但 `rust/.cargo/config.toml` 设了 `target-dir = "../target"`，按块内 `cd .../rust && cargo build` 构建出的二进制在 `old/target/debug/harness`
   （本次 `demo.sh` 直接捕获该路径；原实验记录用的是 `/tmp/rsi-000/bin/harness-old` 等副本，sha256 见 F4/F10）。
   逐字复制该块会在第 2 步报找不到二进制。`demo.sh` 是修正后的可执行版本。
2. 重新构建出的二进制 sha256 与记录的 `b4e4e864…` / `353a898d…` 不同（构建路径嵌入产物），断言结果相同；因此演示比对的是**断言结果与 diff**，不是二进制哈希。

**浅克隆（2026-12-24 复核，main `ec499cd`）**：`demo.sh` 第 1 步原用 `git fetch <本仓路径> cb50517`，在浅克隆里会被拒
（`shallow roots are not allowed to be updated`，随后 `FETCH_HEAD` 不是提交）。现改为 `git fetch --depth=1 file://<本仓> cb50517`，
并在开头检查本仓含 `cb50517` 与 `2b710a9^`（浅克隆截得太短时直接说明原因并退出 2）。改后各复跑一次：浅克隆（`--shallow-since=2026-12-20`）
109 s、完整克隆 160 s，两次都是 REPRODUCED（旧版 exit 1、20/23，失败 `tail.skills`、`tail.method`、`tail.done`；候选 exit 0、23/23；diff 相同）。
两次用的 scratch 根比 `/tmp/sell-01-demo` 短 6 个字符，brief 字符数相应为 1452/1461/951 与 1737/1462/952；这两次没有经 `harness prove` 记录。

## 本 PR 分支的门禁

原计划：经机器级锁 `sh /tmp/harness-verify-locked.sh make verify` 跑本分支门禁，用 `harness prove` 记录，跑完后由后续提交补上结果行。

**复核说明（2026-12-24，main `ec499cd`，harness 0.2.8）**：那次经锁的本地门禁**没有留下记录**——没有证据 id，
PR #57 于 2026-12-21T07:55:00Z 合入，之后也没有评论补上；这里不补写它的结果。
实际留下的门禁记录是 PR #57 上的 GitHub CI（2026-12-24 从 check-runs API 与作业日志读回）：
CI 检出 `refs/pull/57/merge` = `1147dba`（PR 头 `de1d21e` 合在 main `c3e1032` 之上），跑 `make verify`：
`verify (Linux)` success（lib 980 过/0 败、docs 18、golden 15、rsi_seeds 5、bridge 8），
`verify and installer (macOS)` success（同样的计数），`installer (Linux)` success。
摘要行与作业编号见 [results/verify-pr-branch-summary.txt](results/verify-pr-branch-summary.txt)。
这是 CI 记录，不是 `harness prove` 证据，因此 `results/evidence/` 下没有对应的元数据副本。

## 未做 / 未解决

- 未联系任何客户、未发布、未发送任何外部消息（#30 明确要求"仅准备材料，不对外发送"）。
- 访谈问题、报价假设与否决条件**未经真实访谈校准**；没有外部样本。
- RSI-000 的原始候选流文件（`candidate-stream*.jsonl`）未入仓，F11 依赖实验记录；本次未重跑候选模型（重跑需要模型端点与预算，不在 #30 范围）。
- `experiments/rsi-000/README.md` 的复跑命令路径瑕疵未改动（那是已合入的实验记录，不在 #30 范围）。
