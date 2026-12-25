# RSI-000 · Day 0 用现有 CLI 完成首个源码改进实验（issue #15）

## 结论

**保留（keep）。** 盲测候选的代码 diff 与已合入的参考修复 `2b710a9`（合并提交 `162aadc`）**逐字节相同**；
冻结断言 23/23 通过，旧版 `cb50517` 在长输入上恰好失败 3 条（被截掉的 `Skills`、`Method`、`Done is harness done`
三行），短输入对照与 240 字符预算守卫在旧版和候选上都通过。候选把旧版失败的单元测试
`brief::tests::the_session_brief_says_who_you_are_and_what_is_in_hand` 从失败转为通过（917/917）。

**必须说清的两点：**

- `make verify` 在候选上**仍是红的**（exit 2）：失败的 9 个 golden 用例与旧版**完全相同**，因为候选按提示词
  没有重录 golden 期望文件；参考修复 `2b710a9` 做的正是把这 9 个用例重录。作为独立候选，它离全绿还差这一步
  机械重录；作为源码修复，它与参考一致。
- 修复已合入 main，**无需再次合并**；本 PR 只新增 `experiments/rsi-000/`，不改产品代码。

## 起点与冻结

| 项 | 值 |
|---|---|
| 起点 SHA（修复前） | `cb505175c0f8cdbafaeee90572414bfe340c5d3c`（PR #6 合并提交，含 1500 默认预算与 Levels 行） |
| 参考修复（候选不可见） | `2b710a9ffbd4fcc3f885b39c1603b0418ee75895`，合并为 `162aadcca9092aad9f58f93956f3b2da182b0090` |
| 构建命令 | `cd rust && cargo build --locked --offline`（rustc / cargo 1.96.0，stable-aarch64-apple-darwin） |
| 候选模型 | `ccs-claude-openai--deepseek-v4.1-flash-1214[1m]`，经本机 cc-switch 代理，`claude -p --bare --restricted`（claude CLI 2.1.353） |
| 预算 | 候选每次调用 `--max-budget-usd` 3.00（前两次）/ 2.50（第三次）；实耗见“实耗” |
| 冻结断言脚本 | `assert_brief.py`，sha256 `11960126a307e9c169823614eda72effd43ea62af549b71adc9521cb0c37908d` |
| 冻结时间 | 脚本写定于 `2026-12-20T22:58:36Z`；候选第一次落盘编辑在 `2026-12-20T23:28:00Z`（见 `FREEZE.json`） |

诚实说明：断言脚本是在前两次候选尝试（A、B，均未留下任何编辑）之后写定的，但早于最终候选（C）的第一次编辑
30 分钟；候选运行在独立克隆里、无网络、看不到本目录，从未见过断言脚本。脚本写定后未再修改（哈希未变）。

## 冻结断言（`assert_brief.py`）

只用 Python 3 标准库。对给定 `harness` 二进制在 `/tmp` 下搭建三个隔离世界（各自的 `HARNESS_HOME`、
`HOME`、`GIT_CONFIG_GLOBAL=/dev/null`、固定 `HARNESS_NOW=2026-12-18T10:00:00Z`），运行 `harness brief`：

| 变体 | 构造 | 断言 |
|---|---|---|
| `long` | 任务有 goal、2 条 DoD、layer=module、handoff 里有 next step；默认预算 | 11 条：退出码 0；`Task in hand`、标题、`Goal`、`Level: P6 (2-1) — P6 [layer=module]`、`Next: …`、`Problem:`、`Read the handoff`；尾部三行 `Skills: …`、`Method: harness playbook …`、`Done is harness done, never a sentence.` |
| `control` | 短输入对照：最小任务（无 goal、无 deadline、一条 DoD）；默认预算，旧版上就不截断 | 7 条：任务行、`Still to prove`、`Level: P5`、尾部三行都在 |
| `budget` | 同上短任务 + `[brief] max_chars = 240` | 5 条：保留 `You are Ada` 与 `Task in hand`，且不含 `Method:`、`Skills:`（防止靠删掉截断逻辑过关） |

共 23 条断言；全部通过退出 0，否则退出 1。注：brief 的“下一步”行是正文里的 `Next: …`（来自 handoff 的
`## Next steps`），它在截断前就属于正文、旧版并未丢失；旧版真正丢掉的是尾部 `Skills`、`Method`、`Done` 三行。
断言仍校验 `Next:` 行被保留（“任务、层级、下一步”不丢）。

## 候选生成（盲测）

- 隔离：`/tmp/rsi-000/blind` 是 `git init` 后只从本地工作树 fetch `cb50517` 的新克隆，删除 `FETCH_HEAD`、
  无 `origin`；`git show-ref` 只有 `refs/heads/work`，`git cat-file -t 2b710a9` 失败（修复对象不存在）。
  `HOME=/tmp/rsi-000/blind-home`（全新，只拷入 `.cargo/registry` 供离线构建）；`claude --bare --restricted`
  不加载用户/项目 hooks、插件、CLAUDE.md 自动发现与设置；`env -i`、`CARGO_NET_OFFLINE=true`、无网络。
  扫描三次运行的全部流：无 `curl`/`wget`/`gh`/`git fetch`/`git clone`/http(s)；`2b710a9`、`162aadc` 出现 0 次。
- 提示词：`problem-statement.md`（问题描述）、`prompts/attempt-A-and-B.txt`（A、B 用）、`prompt.txt`（C 用，
  即最终候选的逐字提示）。`prompt.txt` 复述了候选自己在 A/B 中量到的数字（1768 / 1809 / 1554 字符），要求先改、
  只跑一条窄测试；**没有**提到 2000，也没有提到参考修复。
- 三次尝试（同一模型）：

| 尝试 | UTC 窗口 | 提示词 | 结果 | 花费(USD) | 轮次 |
|---|---|---|---|---|---|
| A | 22:30:15–22:55:14 | attempt-A-and-B | 被 `timeout 1500` 杀掉；只加了探针测试又还原，树干净 | 无结果事件 | 65 次工具调用 |
| B | 22:59:36–23:24:21 | attempt-A-and-B | `error_max_budget_usd`，树干净 | 3.0606 | 100 |
| C | 23:26:49–23:28:44 | `prompt.txt` | `success`，3 处编辑，只跑 1 条单元测试 | 0.1760 | 21 |

C 的用量：input 13,494 / cache_read 112,256 / output 4,979 tokens，20 次工具调用，115.3 s。
候选 diff 见 `candidate.diff`（3 文件 3 行改动：`rust/src/config.rs`、`rust/src/brief.rs`、
`docs/configuration.md` 的 1500→2000），与 `reference-code.diff`（`2b710a9` 的代码部分）`diff` 为空。
在 `/tmp/rsi-000/candidate` 应用后提交为 `90d88bc0a1b7cbbfa596f34237c8027f7beea567`（tree
`4f31ba4897fadd4af54e20edc615c2335a81741a`，父 `cb50517`），并以此树构建候选二进制。

## 结果

全部证据用 harness 自身 CLI 记录在**临时** `HARNESS_HOME=/tmp/rsi-000/evidence-home`（未触碰真实
`~/.harness`），记录元数据副本在 `results/evidence/`，索引为
`/tmp/rsi-000/evidence-home/engineers/default/evidence/harness/index.jsonl`。

### 同一组冻结断言（旧版 / 候选 / 参考修复二进制）

| 二进制 | sha256（前 12） | 退出码 | 通过/失败 | 耗时 | 证据 ID | 结果文件 |
|---|---|---|---|---|---|---|
| 旧版 `cb50517` | `b4e4e8642a1d` | 1 | 20 / **3**（long: `tail.skills`、`tail.method`、`tail.done`） | 2.08 s | `E-20261220-4cb871` | `results/old.json` |
| 候选（C 的 diff） | `353a898d8f9a` | 0 | 23 / 0 | 2.13 s | `E-20261220-c78417` | `results/candidate.json` |
| 参考修复 `2b710a9` | `7dd8f1226ea4` | 0 | 23 / 0 | 2.33 s | `E-20261220-02be62` | `results/reference.json` |

brief 字符数：`long` 旧 1453 → 候选 1738 → 参考 1815；`control` 1462 / 1463 / 1462；`budget` 952 / 953 / 952。

### `make verify`（经机器级锁 `sh /tmp/harness-verify-locked.sh make verify`，用 `harness prove` 记录）

| 树 | 退出码 | 耗时 | 证据 ID | lib 单测 | docs | golden |
|---|---|---|---|---|---|---|
| 旧版 `cb50517` | 2 | 1224.69 s | `E-20261220-0fccb5` | 916 过 / **1 败**（`the_session_brief_says_who_you_are_and_what_is_in_hand`）/ 1 ignored | 18 过 | 12 过 / 3 区域败：init-v1 10/11、tasks-v1 59/61、hooks-v1 34/40，共 9 例 |
| 候选 | 2 | 1380.78 s | `E-20261220-bda65f` | **917 过 / 0 败** / 1 ignored | 18 过 | 12 过 / 3 区域败：同 9 例 |
| 本 PR 分支（main `43fbde0` + `experiments/rsi-000/`） | **0** | 1262.4 s | `E-20261221-727794` | 933 过 / 0 败 / 1 ignored | 18 过 | 15 过 / 0 败 |

旧版与候选的 9 个失败 golden 用例集合完全相同（`results/verify-old-summary.txt`、
`results/verify-candidate-summary.txt`）：`init-v1/brief-after-init`、`tasks-v1/brief`、
`tasks-v1/brief-no-task`、`hooks-v1/silent-unadopted`、`hooks-v1/session-start-brief`、
`hooks-v1/session-start-resume`、`hooks-v1/session-start-no-task`、`hooks-v1/session-start-contract`、
`hooks-v1/session-end-keeps-transcript`。原因：`cb50517` 里这些期望文件还是 Levels 行之前录的（旧版自己就
失败）；候选修复后输出变成新的 Levels 文本，仍未重录。已合入的 `2b710a9` 正是重录这 9 例（`expected/`
三个文件 13 行改动），本次实验未把重录算进候选（提示词禁止跑 golden）。

PR 分支的 `make verify` 全绿（`E-20261221-727794`，exit 0，1262.4 s；lib 933 过、docs 18 过、golden 15 过；摘要见
`results/verify-pr-branch-summary.txt`），证明新增的 `experiments/` 文件不破坏文档测试与 golden。

另：`E-20261220-b93ef6` 是首次 `harness prove` 的失败尝试（`env` 未把 cargo 放进 `PATH`，0.14 s，
`cargo: command not found`），不计入结果。

## 判定与理由

- **保留（keep）**。理由：同一组冻结断言上旧版恰好失败在被截掉的尾部三行、候选与参考修复都 23/23 通过；
  短输入对照与 240 字符预算守卫在旧版和候选上行为一致（没有把截断删掉）；候选的 lib 单测从 1 败变为全绿；
  候选代码 diff 与已合入参考修复逐字节相同。
- 限定：候选作为独立提交不能单独让 `make verify` 变绿，差的 9 个 golden 期望文件重录是机械步骤（参考修复已做，
  且已合入，无需再合并）。
- 复跑者只需重跑 `assert_brief.py`（约 2 秒/二进制）和按需重跑 `make verify`；结论应可复现。

## 2026-12-24 复验（main `ec499cd`，harness 0.2.8）

独立复验者在当前 main 上重跑了同一组冻结断言（`assert_brief.py` 的 sha256 仍等于 `FREEZE.json`，记录的数字全部可复核）：

- **17/23，exit 1**。其中 4 条是格式漂移：任务行现在是 `Task in hand: <标题> (<id>) [active P0] — due in 3h …`，
  冻结的字面量 `Task in hand: <id>` 与 `— Add retry — due in 3h` 不再出现，内容仍在（`task.line` × 3、`task.title`）。
- 另 2 条是**本实验修过的缺陷复发**：`long` 变体丢了 `tail.method` / `tail.done`。简报后来又长了（优先级阶梯一行、
  授权行带上审批标题、任务行带上优先级与用时），满任务的简报约 1969–2019 字符，而默认预算 2000；
  余量从交付时的约 185 字符降到 0–31，结尾那行（`Method: … Done is harness done`）又被第一个挤掉。
  当时能过，只因原跑的 `--root` 很短（简报里有交接文件的绝对路径）。
- 修复（与本复验同一 PR）：结尾行先占住自己的位置，其他可选行只在给它留足位置时才加入（`rust/src/brief.rs`），
  默认预算 2000 → 2400（RSI-008 测得简报字符几乎不影响会话输入 Token），并有单元测试
  `a_brief_near_its_budget_drops_an_optional_line_before_the_closing_line` 守住。修复后用一个刻意很长的 `--root`
  重跑：**19/23**，`tail.method` / `tail.done` 通过（`long` 简报 2086 字符），余下 4 条只是上面的格式漂移。
  冻结断言不改：它描述的是当时的输出。

## 复跑命令

从仓库根目录（本实验目录在 `experiments/rsi-000/`）：

```sh
# 当时的机器是 macOS arm64（PATH 里加了 stable-aarch64-apple-darwin）；任何能跑 `cargo` 的 PATH 都行。
export HARNESS_HOME="$(mktemp -d)"            # 临时 home，绝不指向真实 ~/.harness

# 1) 旧版（cb50517）与候选各自的构建（独立克隆，避免动到当前工作树）
git init /tmp/rsi-000/old && git -C /tmp/rsi-000/old fetch --depth=1 "file://$PWD" cb505175c0f8cdbafaeee90572414bfe340c5d3c
git -C /tmp/rsi-000/old checkout -b old FETCH_HEAD
(cd /tmp/rsi-000/old/rust && cargo build --locked --offline)
git init /tmp/rsi-000/candidate && git -C /tmp/rsi-000/candidate fetch --depth=1 "file://$PWD" cb505175c0f8cdbafaeee90572414bfe340c5d3c
git -C /tmp/rsi-000/candidate checkout -b candidate FETCH_HEAD
git -C /tmp/rsi-000/candidate apply "$PWD/experiments/rsi-000/candidate.diff"
(cd /tmp/rsi-000/candidate/rust && cargo build --locked --offline)

# 2) 冻结断言：旧版应 exit 1（3 条尾部失败），候选应 exit 0（23/23）
python3 experiments/rsi-000/assert_brief.py /tmp/rsi-000/old/target/debug/harness --root /tmp/rsi-000/w-old
python3 experiments/rsi-000/assert_brief.py /tmp/rsi-000/candidate/target/debug/harness --root /tmp/rsi-000/w-cand

# 3) 门禁。当时用的是作者机器上的锁脚本 /tmp/harness-verify-locked.sh（不在仓库里），因为那时两个并发
#    make verify 会互相踩 golden 席位；#18 之后每次回放用自己的席位，当前的 make verify 自己经
#    `harness queue run` 排队取门禁席位，直接跑即可。
cd /tmp/rsi-000/candidate && make verify
```

用 `harness prove` 留证据（替换 `<label>` 与命令即可）：

```sh
harness prove --label "rsi-000 frozen assertions on candidate" --timeout 5 -- python3 experiments/rsi-000/assert_brief.py /tmp/rsi-000/candidate/target/debug/harness --root /tmp/rsi-000/w-cand --out /tmp/rsi-000/assert-cand.json
harness prove --label "rsi-000 candidate make verify" --timeout 45 -- make verify
harness evidence show E-20261220-c78417
```

## 实耗

| 项 | 实耗 |
|---|---|
| 候选模型 | 有结果事件的两轮共 $3.2366（B $3.0606 + C $0.1760）；A 被超时杀掉无费用数字；C 实际 115 s / 21 轮 |
| `make verify` × 2（旧版 + 候选，串行经锁） | 1224.69 s + 1380.78 s = 2605.47 s（约 43.4 min 墙钟） |
| 冻结断言 × 3 个二进制 | 6.54 s |
| 构建（旧版 25 s、当前 main 16 s、候选 29 s） | 约 70 s |
| 协调者墙钟 | 约 6 小时（2026-12-20T18:49Z 起，2026-12-21T00:55Z 止），绝大部分是等两次 `make verify` 与三次候选 |

## 最费人工的步骤 → 下一轮假设

最费人工的两步：(1) 候选前两次各跑了 25 分钟、耗 $3.06 仍没落盘（模型在仓库里反复读 golden、探针、量长度），
直到提示词只给“一条窄测试 + 先改”才在 2 分钟内完成；(2) 验证方对旧版和候选各跑了一遍约 20 分钟的
`make verify`，且第一次 `harness prove` 因 `PATH` 没带 cargo 空跑。

**下一轮假设（#15 之后）**：如果候选提示词点名那一条失败的单元测试命令并禁止跑全量套件，且验证方先用约 2 秒的
冻结断言加那一条窄测试筛选、只对候选跑一次全量门禁（旧版基线复用已记录的 `E-20261220-0fccb5` 或同类基线，
不重跑），那么盲测候选一次约 2 分钟、约 $0.18 就能产出修复，验证方每次候选只花一次门禁而不是两次。
可证伪方式：下一轮记录候选尝试次数、候选墙钟/费用、门禁次数，若候选仍需多次尝试或断言无法在 2 秒内给出与全量
门禁一致的判定，则该假设不成立。

## 目录

| 文件 | 内容 |
|---|---|
| `README.md` | 本报告 |
| `assert_brief.py` | 冻结断言脚本（sha256 见 `FREEZE.json`） |
| `FREEZE.json` | 冻结时间、哈希、候选首次编辑时间 |
| `problem-statement.md` | 交给候选的问题描述 |
| `prompt.txt` | 最终候选（C）的逐字提示词 |
| `prompts/attempt-A-and-B.txt` | 前两次尝试（A、B）的逐字提示词 |
| `prompts/attempt-C.txt` | **不是 C 跑的提示词**，见文末 2026-12-25 的补记 |
| `candidate.diff` | 候选 diff（与 `reference-code.diff` 相同） |
| `reference-code.diff` | 参考修复 `2b710a9` 的代码部分（仅供复验者对照） |
| `results.json` | 机器可读的结果汇总 |
| `results/old.json` `results/candidate.json` `results/reference.json` | 三个二进制上的冻结断言完整输出 |
| `results/candidate-runs.json` | 三次候选尝试的流统计、用量与最终消息 |
| `results/verify-old-summary.txt` `results/verify-candidate-summary.txt` | 两次 `make verify` 的摘要行 |
| `results/evidence/*.meta.json` | `harness prove` 证据记录的元数据副本 |


## 补记 2026-12-25

原报告不改一字，以下是后来查出的两件事。

### 一、`prompts/attempt-C.txt` 不是尝试 C 跑的提示词

C 实际用的是 `prompt.txt`（`results.json` 的 `attempts.C.prompt` 和上面第三轮表格都这么记）。
`prompts/attempt-C.txt` 与它逐字不同，差别正是让 C 从 25 分钟变成 2 分钟的那两处：

- 它没有复述候选自己在 A/B 里量到的字符数（1768 / 1809 / 1554）；
- 它没有「在头几次工具调用里就动手改、不要重新探索仓库」这条，而是给了「约 20 分钟」，
  并允许 `cargo test --lib brief::`（一次编译加整组 brief 测试），而不是只跑那一条单测。

这个文件和报告的其余部分同在首个实验提交 `3a19412` 里，`FREEZE.json` 只哈希了 `assert_brief.py`，
没有覆盖提示词，所以它从一开始就在，没被任何检查拦住。它按尝试编号命名、内容却不是那次尝试跑的东西，
而且原来的文件清单里没有它。

**已经误导过一名读者**：有人据此认为「窄提示词还没写出来，要先写」，差点让下一轮重做一件已经做完的事。
要复现 C，用 `prompt.txt`。

### 二、`0.1760 USD` 不是 Claude 的价钱

`results.json` 的 `candidate.model` 记的是 `ccs-claude-openai--deepseek-v4.1-flash-1214[1m]`，
`provider` 是本地 cc-switch 代理（127.0.0.1:15721）。那个金额来自这个模型，不是 Claude。
拿同一次记录下来的 token（输入 13494、缓存读 112256、输出 4979）按产品内置价目表
（`rust/src/economics/ledger.rs` 的 `DEFAULT_PRICING`）重算：

| 模型 | 同一次运行 |
|---|---|
| haiku | 0.0397 USD |
| sonnet | 0.1488 USD |
| opus | 0.7442 USD |

0.1760 接近 sonnet 是巧合。引用这个实验的花费时必须带上模型名，否则在 opus 上会低估 4.2 倍。
