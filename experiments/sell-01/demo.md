# 三分钟演示 · RSI-000（issue #15）可复演脚本

> SELL-01（issue #30）· 仅材料，未对外发送。演示的是**已合入**的实验 RSI-000，不重跑模型候选。
> 可执行脚本：[demo.sh](demo.sh)。本次实跑证据：`E-20261221-a19eb9`（exit 0，25.5 s，[results/demo-run.log](results/demo-run.log)）。

## 一条命令

```sh
sh experiments/sell-01/demo.sh
```

- 工作目录：`/tmp/sell-01-demo`（可用 `SELL01_DEMO_DIR` 改；**必须短**——路径会写进 brief 的 `Read the handoff` 行，
  macOS 的 `$TMPDIR` 太长会把旧版 brief 推过 1500 字符预算，导致旧版多失败一条 `tail.skills`、结果与记录不符；本次实测踩到过一次）。
- 不碰真实 `~/.harness`：`assert_brief.py` 自己搭 `HOME`/`HARNESS_HOME` 隔离世界；构建用 `--locked --offline`，无网络。
- 依赖：Rust 工具链（`cargo` 1.96.0 实测；脚本会在 `PATH` 缺 `cargo` 时补 `$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin`）、`git`、`python3`。
- 首次构建两次从零编译约 20–35 s；之后 `sh experiments/sell-01/demo.sh --keep` 保留目录便于翻看。`rm -rf /tmp/sell-01-demo` 清理（约 725 MB）。

## 三分钟讲稿（时间轴）

| 时间 | 动作 | 说什么 | 证据 |
|---|---|---|---|
| 0:00–0:15 | 打开 [story-ceo.md](story-ceo.md) 或 [story-investor.md](story-investor.md) 的"一句话" | "一个真实小修复，盲测候选 $0.1760 / 115 秒写出与已合入修复逐字节相同的补丁；之前两次失败，一次 25 分钟被杀，一次撞 $3.00 上限花了 $3.0606。这是一次修复，不能推算岗位。" | `E-20261220-c78417`；[candidate-runs.json](../rsi-000/results/candidate-runs.json) |
| 0:15–0:45 | 运行 `sh experiments/sell-01/demo.sh`，看 `[0s]`–`[20s]` 两行 | "脚本在 `/tmp/sell-01-demo` 重新检出修复前 `cb50517`，一份原样、一份打上候选 diff，各自 `cargo build --locked --offline`。" | `demo.sh` 步骤 1–2 |
| 0:45–1:30 | 看输出表格 | "同一组 23 条冻结断言：旧版 exit 1、20/23，恰好失败被截掉的尾部三行 `Skills`、`Method`、`Done is harness done`；候选 exit 0、23/23。短输入对照与 240 字符预算守卫在两者上都通过——候选没有靠删掉截断过关。" | `E-20261220-4cb871`、`E-20261220-c78417`；本次 `E-20261221-a19eb9` |
| 1:30–2:00 | 看 `candidate diff == merged fix 2b710a9 code diff: YES` | "候选 3 文件 3 行：1500→2000，`rust/src/config.rs`、`rust/src/brief.rs`、`docs/configuration.md`；和已合入的 `2b710a9`（PR #7）代码 diff 逐字节相同。但候选单独仍红 9 个 golden 用例——重录是参考修复做的机械步骤。" | [candidate.diff](../rsi-000/candidate.diff)、[reference-code.diff](../rsi-000/reference-code.diff)；`E-20261220-bda65f` |
| 2:00–2:30 | 翻到 [rsi-000/README.md](../rsi-000/README.md#候选生成盲测) 的尝试表 | "为什么值钱：前两次各约 25 分钟没落盘；第三次把提示词收紧到'先改、只跑一条窄测试'后 2 分钟完成。冻结脚本在候选第一次编辑前 30 分钟写定，候选在无网络独立克隆里看不到它和参考修复。" | [FREEZE.json](../rsi-000/FREEZE.json)；[candidate-runs.json](../rsi-000/results/candidate-runs.json) |
| 2:30–3:00 | 翻到 [interview-and-pricing.md](interview-and-pricing.md) 的"待验证" | "目前只有已验证的单价点；付费意愿、可推广性、人工分钟都待验证。接下来是五个访谈问题与否决条件——只是材料，还没联系任何人。" | 本目录 [README 证据总表](README.md#证据总表每个数字的出处) |

## 投入（inputs）

| 输入 | 值 | 证据 |
|---|---|---|
| 起点提交（修复前） | `cb505175c0f8cdbafaeee90572414bfe340c5d3c`（PR #6 合并提交） | [results.json](../rsi-000/results.json) `start_sha` |
| 参考修复（候选不可见） | `2b710a9ffbd4fcc3f885b39c1603b0418ee75895`，合并 `162aadcca9092aad9f58f93956f3b2da182b0090`（PR #7） | `git show 2b710a9` |
| 候选 diff | [candidate.diff](../rsi-000/candidate.diff)，3 文件 3 行（1500→2000） | sha256 `d51042d4…` |
| 问题描述与提示词 | [problem-statement.md](../rsi-000/problem-statement.md)；A/B 用 [prompts/attempt-A-and-B.txt](../rsi-000/prompts/attempt-A-and-B.txt)；C 用 [prompt.txt](../rsi-000/prompt.txt) | 原文入库 |
| 冻结断言 | [assert_brief.py](../rsi-000/assert_brief.py)，23 条（`long` 11、`control` 7、`budget` 5），sha256 `11960126…`，写定 `2026-12-20T22:58:36Z` | [FREEZE.json](../rsi-000/FREEZE.json) |
| 模型与调用方式 | `ccs-claude-openai--deepseek-v4.1-flash-1214[1m]`，`claude -p --bare --restricted`（claude CLI 2.1.353），经本机代理 | [results.json](../rsi-000/results.json) `candidate` |
| 预算 | 每次调用 `--max-budget-usd`：A 3.00、B 3.00、C 2.50 | 同上 `candidate.attempts` |
| 隔离 | 独立克隆仅 fetch `cb50517`、无 `origin`、`git cat-file -t 2b710a9` 失败、独立 `HOME`、`--bare --restricted`、`env -i`、无网络 | 同上 `candidate.isolation`（按记录） |
| 构建 | `cd rust && cargo build --locked --offline`（rustc/cargo 1.96.0） | [results.json](../rsi-000/results.json) `build` |
| 门禁 | `sh /tmp/harness-verify-locked.sh make verify`（机器级锁；golden 固定席位 `/tmp/harness-golden/<case>`） | `E-20261220-0fccb5`、`E-20261220-bda65f`、`E-20261221-727794` |

## 产物（outputs）

| 产物 | 内容 | 证据 |
|---|---|---|
| 候选补丁 | 3 文件 3 行；与参考修复代码部分逐字节相同 | [candidate.diff](../rsi-000/candidate.diff)、[reference-code.diff](../rsi-000/reference-code.diff)；`E-20261221-a19eb9` |
| 冻结断言结果 | 旧版 20/23 exit 1；候选 23/23 exit 0；参考 23/23 exit 0 | `E-20261220-4cb871`、`E-20261220-c78417`、`E-20261220-02be62`；[old.json](../rsi-000/results/old.json)、[candidate.json](../rsi-000/results/candidate.json)、[reference.json](../rsi-000/results/reference.json) |
| brief 字符数（long / control / budget） | 旧 1453 / 1462 / 952 → 候选 1738 / 1463 / 953 → 参考 1815 / 1462 / 952 | 同上；本次复跑因 scratch 根路径 +5 字符为 1458 / 1467 / 957 与 1743 / 1468 / 958 |
| 全量门禁 | 旧版 exit 2（lib 916 过/1 败、golden 9 例败）；候选 exit 2（lib 917 过/0 败、golden 同 9 例败）；PR #48 分支 exit 0 | `E-20261220-0fccb5`、`E-20261220-bda65f`、`E-20261221-727794` |
| 实验记录 | `experiments/rsi-000/`（24 个文件，提交 `3b25bab`，PR #48 合并） | `git show --stat 3b25bab`；[PR #48](https://github.com/Danceiny/harness/pull/48) |
| 回放种子（后续复用） | `brief-default-budget-fits-levels`（起点 `cb50517`，修复 `162aadc`），RSI-001 PR #49 | [rsi/seeds/brief-default-budget-fits-levels.json](../../rsi/seeds/brief-default-budget-fits-levels.json)、[rsi/hidden/brief-default-budget-fits-levels/accept.sh](../../rsi/hidden/brief-default-budget-fits-levels/accept.sh) |
| 本次演示证据 | `E-20261221-a19eb9`，exit 0，25.5 s | [results/demo-run.log](results/demo-run.log)、[meta](results/evidence/E-20261221-a19eb9.meta.json) |

## 人工介入（human interventions）

| 介入 | 谁 | 耗时 | 证据 |
|---|---|---|---|
| 写问题描述与提示词；A/B 失败后收紧提示词（点名一条失败单测、禁止全量套件、先改） | 实验协调者（人工） | 约 6 小时协调者墙钟里的一部分；**未单独计时（未知）** | [problem-statement.md](../rsi-000/problem-statement.md)、[prompts/](../rsi-000/prompts/)；[results.json](../rsi-000/results.json) `cost.coordinator_wall` |
| 写并冻结 23 条断言、搭隔离克隆与独立 `HOME` | 实验协调者 | 未单独计时（脚本写定 `22:58:36Z`，候选首次编辑 `23:28:00Z`） | [FREEZE.json](../rsi-000/FREEZE.json) |
| 判定保留/否决、写下一轮假设 | 实验协调者 | 未单独计时 | [rsi-000 README 判定与理由](../rsi-000/README.md#判定与理由) |
| 跑两次全量门禁（旧版 + 候选，经锁串行） | 实验协调者 / worker | 1224.69 s + 1380.78 s = 2605.47 s（约 43.4 分钟墙钟，绝大部分是等待） | `E-20261220-0fccb5`、`E-20261220-bda65f` |
| 首次 `harness prove` 因 `PATH` 未带 cargo 空跑 0.14 s（不计入结果） | 实验协调者 | 0.14 s | `E-20261220-b93ef6` |
| 本次演示（重建 + 断言 + diff） | 本次 worker | 25.5 s（`E-20261221-a19eb9`）；两次从零构建 | [results/demo-run.log](results/demo-run.log) |

**关键点**：模型候选只做了"改 3 行"这一步；**冻结、隔离、验证、判定都是人工/CLI 完成**。人工分钟未被单独测量（未知，不以 0 代替）。

## 失败（failures）——包括两次失败尝试

| 失败 | 发生了什么 | 代价 | 证据 |
|---|---|---|---|
| 候选尝试 A | 提示词 `attempt-A-and-B`，22:30:15Z–22:55:14Z；被 `timeout 1500` 杀掉；只加了探针测试又还原，树干净 | 25 分钟墙钟；65 次工具调用；**无费用结果事件（未知，不记为 0）** | [candidate-runs.json](../rsi-000/results/candidate-runs.json) `attempt_1` |
| 候选尝试 B | 同一提示词，22:59:36Z–23:24:21Z；100 轮后 `error_max_budget_usd`；无落盘编辑，树干净 | **$3.0606**（比 $3.00 上限高约 2%：上限事后截停）；1484.9 s；输出 99,929 tokens | 同上 `attempt_2` |
| 候选尝试 C（成功，作对照） | 提示词 `prompt.txt`，23:26:49Z–23:28:44Z；`success`，3 处编辑，只跑 1 条单测 | **$0.1760**；115.3 s；21 轮；20 次工具调用 | 同上 `attempt_3` |
| 候选单独仍红 | 候选 `make verify` exit 2：lib 917/917 全过，但 9 个 golden 期望文件未重录（提示词禁止跑 golden）；与旧版失败的 9 例完全相同 | 1380.78 s 门禁 | `E-20261220-bda65f`；[verify-candidate-summary.txt](../rsi-000/results/verify-candidate-summary.txt) |
| 旧版门禁红 | 旧版 `make verify` exit 2：lib 916 过/1 败（`the_session_brief_says_who_you_are_and_what_is_in_hand`），golden 9 例败 | 1224.69 s | `E-20261220-0fccb5` |
| 空跑证据 | 第一次 `harness prove` 没把 cargo 放进 `PATH`，0.14 s 失败，不计入结果 | 0.14 s | `E-20261220-b93ef6` |
| 本次演示踩坑 | 用 macOS `$TMPDIR`（长路径）做 scratch 根时，旧版 brief 1458→1369 字符，多截掉 `Skills` 行，旧版失败 4 条而非 3 条；改用短根 `/tmp/sell-01-demo` 后与记录一致 | 一次约 27 s 的复跑 | 本次记录；见 [demo.sh](demo.sh) 头注释 |

## 不重跑的部分与原因

- **不重跑模型候选**：需要模型端点、预算与隔离克隆，且 #30 范围是"写故事与演示材料"。候选尝试的费用/时间来自 RSI-000 的记录（[candidate-runs.json](../rsi-000/results/candidate-runs.json)）。
- **不重跑全量门禁**：一次约 20–23 分钟且要排机器级锁；结果来自已记录的 `E-20261220-0fccb5`、`E-20261220-bda65f`、`E-20261221-727794`。本 PR 分支自己的门禁结果见 [README](README.md#本-pr-分支的门禁)。
- **不重跑 RSI-001 `harness rsi seeds --verify`**：会检出两棵树、各自构建并跑隐藏验收，超出三分钟演示。

## 复跑命令（逐步，等价于 `demo.sh`）

> 2026-12-24 复核（main `ec499cd`）：原块用 `git fetch "$PWD" <sha>`，在浅克隆里会被拒（`shallow roots are not allowed to be updated`，
> 随后 `FETCH_HEAD` 不是提交）。现改为 `--depth=1 "file://$PWD"`，浅克隆与完整克隆都能用；浅克隆须仍包含 `cb50517` 与 `2b710a9^`。

```sh
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
W=/tmp/sell-01-demo            # 短路径；不要用 macOS 的 $TMPDIR
rm -rf "$W" && mkdir -p "$W"

# 1) 旧版（cb50517）
git init -q "$W/old" && git -C "$W/old" fetch -q --depth=1 "file://$PWD" cb505175c0f8cdbafaeee90572414bfe340c5d3c
git -C "$W/old" checkout -q -b old FETCH_HEAD
(cd "$W/old/rust" && cargo build --locked --offline)        # 产物在 $W/old/target/debug/harness

# 2) 候选（cb50517 + candidate.diff）
git init -q "$W/candidate" && git -C "$W/candidate" fetch -q --depth=1 "file://$PWD" cb505175c0f8cdbafaeee90572414bfe340c5d3c
git -C "$W/candidate" checkout -q -b candidate FETCH_HEAD
git -C "$W/candidate" apply "$PWD/experiments/rsi-000/candidate.diff"
(cd "$W/candidate/rust" && cargo build --locked --offline)  # 产物在 $W/candidate/target/debug/harness

# 3) 冻结断言：旧版应 exit 1（20/23），候选应 exit 0（23/23）
python3 experiments/rsi-000/assert_brief.py "$W/old/target/debug/harness" --root "$W/w-old" --out "$W/old.json" > /dev/null
python3 experiments/rsi-000/assert_brief.py "$W/candidate/target/debug/harness" --root "$W/w-cand" --out "$W/candidate.json" > /dev/null

# 4) 候选 diff 与已合入修复 2b710a9 的代码 diff 比对
git diff 2b710a9^ 2b710a9 -- docs/configuration.md rust/src/brief.rs rust/src/config.rs > "$W/reference-code.diff"
cmp "$W/reference-code.diff" experiments/rsi-000/candidate.diff && echo "candidate diff == reference code diff"
```

留证据（本次用的命令；`HARNESS_HOME` 必须是临时目录）：

```sh
HARNESS_HOME="$(mktemp -d)" ./target/debug/harness prove --label "sell-01 3-minute demo" --timeout 10 -- sh experiments/sell-01/demo.sh
```
