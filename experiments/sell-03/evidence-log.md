# SELL-03 证据日志（来源、观测、公开反例/佐证、检索方法）

对应卡片：[problem-card.md](problem-card.md)（`opp-20261221-parallel-verify-wait`）。
本文件只记录**公开或获准数据**与**本机只读观测**；没有联系任何人、没有发布、没有启用遥测。

## 1. 本仓来源

| 来源 | 获取方式 | 原文/要点 | 证据强度 |
|---|---|---|---|
| issue #9（2026-12-20，Danceiny） | `gh issue view 9 -R Danceiny/harness` | 标题："本地多个 worktree 多个会话并行时出现卡点，比如 make verify 等；需要优化任务并行机制，避免干扰，但保持必要信息同步"；正文为空；0 评论 | **单一来源，owner 自述**，无复现步骤/时长/次数 → 待验证 |
| issue #14（路线图） | `gh issue view 14 -R Danceiny/harness` | 首轮用 #9 验证一个具体问题："多 Agent 并行时，能否减少每次合格交付的等待与人工协调，同时避免串用验证结果？先在本仓验证，再测外部团队是否愿意复用。技术通过、用户采用、付费分别记账。" Seller 提可证伪问题，Builder 交付，负责人决定投入/停止/改方向 | 定义了问题与角色，不是需求规模证据 |
| issue #18（RSI-006） | `gh issue view 18 -R Danceiny/harness` | 验收：两 worktree 同时 `make verify`，记录锁等待/构建目录/端口/证据写入位置；可重复并发脚本与串行对照；现有 lease 或最小隔离证明两个提交证据和退出码不混用；中断一路另一路能完成 | 本卡测量要求的接收方 |
| 固定席位机制 | `rust/tests/golden/README.md:24`、`rust/tests/support/mod.rs:381-391` | "Cases run in fixed seats, so two replays at once work in the same directories: run one at a time."；`seat()` = `/tmp/harness-golden/<case>`，每个 case 先 `remove_dir_all` 再复制模板 | 证明串用是**结构性**的：并发回放会写同一目录 |
| 机器级锁 | `/tmp/harness-verify-locked.sh`（仓库外，本机文件） | `fcntl.flock` 锁 `/tmp/harness-golden-verify.lock` 后 `exec make verify`；仓库内检索无此脚本（`grep -rn "harness-golden-verify\|verify-locked" .` 只命中 `experiments/rsi-000/README.md` 的引用） | 锁是外部、可选、未版本化的缓解 |
| `harness verify` 不持锁 | `rust/src/commands/gates.rs:916-940`、`rust/src/tasks.rs:2780-2809` | `cmd_verify` → `run_verify` → `ev.command(..., "make verify", ...)`，只记录证据，不获取任何 flock | 解释为什么 main checkout 的 `harness verify` 与持锁 lane 重叠 |
| benchmark 案例（单人 + 两 agent） | `docs/case-hotel-benefits.md` | 25 天里 159 条人工消息、33 次纠正（20 次在"完成"声明后）、82 版测试报告、0/18 合并；结论"the other twenty-three days went to verification, environments and waiting" | 本仓历史案例，非外部客户；用于团队规模对比（单人一列） |

## 2. 本机被动观测（2026-12-21T03:43:43Z–04:16:36Z，n=1，非受控）

**性质**：SELL-03 worker 在本机执行任务期间**被动记录**到的三条 lane 并发使用门禁的情况；不是为
#18 设计的受控实验，没有人为制造冲突。**单点数据，不构成市场验证。**

### 2.1 方法与命令

- 进程与时间：`ps -eo pid,ppid,lstart,etime,command | grep -E "make verify|cargo test|harness verify"`（每 3 秒轮询，
  人工读数；启动/结束时间取自 `ps -o lstart` 与日志）。
- 锁持有者：`lsof /tmp/harness-golden-verify.lock`。
- 席位占用：后台 shell 每 3 秒 `ls /tmp/harness-golden` 并检查两个 cargo PID 是否存活，写 `/tmp/sell-03/seatwatch.log`
  （187 行，04:07:09Z–04:16:36Z；原始文件复制为 [results/seatwatch.log](results/seatwatch.log)）。
  可复跑的只读版本见 [scripts/watch_seats.sh](scripts/watch_seats.sh)（字段略有不同：`lock=free|held seats=[...] n=...`）。
- main 验证证据：`E-20261221-2b0acd`（engineer default 证据库，元数据副本
  [results/evidence/E-20261221-2b0acd.meta.json](results/evidence/E-20261221-2b0acd.meta.json)，输出摘要
  [results/verify-main-summary.txt](results/verify-main-summary.txt)）。
- issue17 验证：`/tmp/issue17-merge-verify.log`（摘要 [results/verify-issue17-summary.txt](results/verify-issue17-summary.txt)）；
  由任务 `T-harness-20261221-pr-43-main` 的 worker 通过 `sh /tmp/harness-verify-locked.sh make verify` 启动，无 `harness prove` 证据 id。
- 本 worktree 冷编译：`cargo test --workspace --all-targets --no-run -j 8` → 16.51 s（[results/build.log](results/build.log)，
  build-start `2026-12-21T04:14:12Z`，build-end `04:14:29Z`；cargo registry 已热，target 目录为本 worktree 新建）。
- 机器：macOS arm64（Darwin 27.4.0），14 核，48 GB；04:13Z 负载均值 8.47 / 8.92 / 9.33（`uptime`）；`/tmp` 剩余 91 GiB。

### 2.2 三条 lane

| lane | 命令 | 是否走机器锁 | 启动 (UTC) | 结束 (UTC) | 墙钟 | 结果 | 证据 id |
|---|---|---|---|---|---|---|---|
| main checkout（`harness verify`，任务 T-harness-20261221-pr-43-main，分支 `Danceiny/multi-engineer-phase3`，head `5bd027068af5`） | `harness verify` → `make verify` | **否** | 03:43:43Z | 04:07:51Z（started+duration 1447.92 s） | 1447.92 s = 24 分 08 秒 | exit 0；lib 954 过 / 0 败 / 1 ignored，docs 18 过，golden 15 过，bridge 8 过 | `E-20261221-2b0acd` |
| issue17 worktree（分支 `rsi/17-token-budget`，head `f41d990`，04:39Z 只读核对） | `sh /tmp/harness-verify-locked.sh make verify` | **是**（03:53:07Z 拿锁） | 03:53:07Z | 04:16:34Z | ≈1407 s = 23 分 27 秒 | exit 0；lib 968 过 / 0 败 / 1 ignored，docs 18 过，golden 15 过，bridge 8 过 | 无（包装脚本不记证据） |
| issue16 worktree | `sh /tmp/harness-verify-locked.sh make verify` | **是**（等待中） | 包装 04:05:05Z；`make` 04:16:34Z 才启动 | 观测窗口结束时仍在跑（窗口外结果：exit 0，见下） | **等锁 689 s = 11 分 29 秒** | 窗口结束时未完成；窗口外完成 exit 0（lib 976 过 / 0 败 / 1 ignored，docs 18 过，golden 15 过） | 无（日志 /tmp/rsi16/verify-gate-merge.log） |

### 2.3 关键推算

- 两条 lane 重叠：main（03:43:43Z–04:07:51Z）∩ issue17（03:53:07Z–04:16:34Z）= **03:53:07Z–04:07:51Z = 884 s = 14 分 44 秒**。
- 阶段耗时（来自测试输出的 `test result:` 行）：
  - main：compile 16.17 s，lib 1267.42 s，docs 1.40 s，golden 154.95 s；合计 1440.0 s + 启动开销 ≈ 1447.92 s。
  - issue17：compile 0.81 s，lib 1249.01 s，docs 1.50 s，golden 155.24 s；合计 1406.6 s ≈ 1407 s。
  - 重叠期间两者 lib 单测都只跑一次且均通过；1267.42 vs 1249.01 s 相差 18.41 s（1.47%）。
- golden 阶段（由 started + 各阶段耗时推算）：
  - main：03:43:43Z + 16.17 + 1267.42 + 1.40 ≈ 04:04:48Z 开始，04:07:43Z 结束。
  - issue17：03:53:07Z + 0.81 + 1249.01 + 1.50 ≈ 04:13:58Z 开始，04:16:33Z 结束。
  - **两段没有重叠**；席位采样在 04:07:12Z–04:07:49Z 看到 main 的尾部（每次 1 个席位），在 04:14:01Z–04:16:33Z
    看到 issue17 的 golden（最多同时 6 个席位，91 个不同席位名，56/187 个样本有席位在用）。
  - 因此本次**没有观测到结果串用**；但固定席位路径（`/tmp/harness-golden/<case>`）+ `harness verify` 不持锁意味着
    一旦两条 lane 的 golden 阶段重叠，就会互相 `remove_dir_all` 并覆盖结果。
- 采样局限：watcher 于 04:07:09Z 才启动（任务开始后约 16 分钟），没有覆盖 main 的 lib 单测阶段和 golden 阶段的前 2 分钟；
  04:07:12Z–04:07:49Z 的非空样本是 main golden 的尾部；"golden 阶段不重叠"是推算结论，不是全程直接观测。
- 观测窗口内**人工分钟、重跑次数**未记录（未知）；**误用验证结果次数**观测为 0（未见串用），结构性风险仍在。
- 窗口结束后 issue16 的 `make verify` 于 04:16:34Z 拿到锁，随后 exit 0（lib 976 过 / 0 败 / 1 ignored，docs 18 过，golden 15 过，见 /tmp/rsi16/verify-gate-merge.log）；issue17 于 04:32:40Z 再次排队、04:39:58Z 开跑。这两次都在观测窗口外，只作后续记录，不计入本卡指标。

### 2.5 窗口外的后续观测（2026-12-21T04:36:59Z–06:24:51Z，单次，非受控；不计入 2.2/2.3 的指标）

本 PR 自己的门禁也经历了一次排队，并顺带记录到一条与 C1/C6 相关的失败：

- 04:36:59Z：本卡 PR 分支（`rsi/34-problem-card`，head `0d2bd59`）通过 `harness prove ... sh /tmp/harness-verify-locked.sh make verify`
  排队（PID 73555）。前面的持锁者换了几轮（issue17 重跑、issue16、issue17 再次排队等），直到 **09:42:16Z** 才拿到锁开跑
  —— **等锁约 5 小时 05 分（305 分钟）**，这是排队拥堵，不是单次门禁成本。
- 09:42:16Z–10:24:51Z：本 PR 门禁完成，exit 0，证据 `E-20261221-c7112a`（prove 记录的总时长 3047.98 s 含等锁；测试自身：
  lib 1387.85 s / 950 过 / 0 败 / 1 ignored，docs 1.89 s / 18 过，golden 191.39 s / 15 过，bridge 8 过；摘要
  [results/verify-pr-branch-summary.txt](results/verify-pr-branch-summary.txt)）。机时 09:00:58 起进入 Clamshell Sleep，直到 10:00:13 才 Wake
  （`pmset -g log`），期间进程被挂起，所以 lib 单测比 04:xx 的 1267–1249 s 慢了约 2 分钟。
- **同时段有一路未持锁的 `harness prove --task T-harness-20261221-rewrite-the-readme-as-storytelle -- make verify`**
  （main checkout，分支 `docs/founder-promise`，head `5103531`，05:00:46Z 启动，1633.41 s，exit 2，证据 `E-20261221-f41604`）：
  - 失败 1：`auth::tests::a_very_long_command_is_weighed_quickly` —— `the long commands took 12.892624833s`（断言 <10 s；
    `rust/src/auth.rs:4710`）。这是**机器负载/挂起导致的计时类失败**（机器在 09:00:58–10:00:13 休眠，另有并行负载），
    不是结果串用。
  - 失败 2：`docs` 2 例 —— `CHANGELOG.md:28`、`docs/cli.md:148`、`docs/cli.md:173` 写了 “harness rsi seeds”（该分支二进制无此子命令），而该分支的二进制
    没有这个子命令（该分支自己的文档与代码不一致），与本卡无关。
  - 该 lane 的 golden 15 过（188.00 s）。它在 09:42Z 之后与本 PR 的持锁运行重叠；两条 lane 的 golden 均通过，
    **本窗口同样未观测到 golden 串用**，但两条 lane 的 golden 都落在 09:42–10:25 的休眠/唤醒窗口内，"未串用"不能当作隔离有效的证明。
- 结论：这条后续记录不改变 v1 判定；它给 #18 的提醒是：等待分钟必须区分**排队时长**与**门禁自身时长**，计时类断言在
  机器休眠/高负载下会误报，属于机器资源/环境因素而非协调失效。

### 2.4 复跑命令（只读）

```sh
# 1) 看当前谁在跑门禁、谁持有机器锁
ps -eo pid,ppid,lstart,etime,command | grep -E "make verify|cargo test|harness verify" | grep -v grep
lsof /tmp/harness-golden-verify.lock 2>/dev/null
# 2) 采样席位与锁 30 秒（只读，不碰 ~/.harness）
sh experiments/sell-03/scripts/watch_seats.sh 30 /tmp/sell-03/seatwatch-check.log
# 3) 本 worktree 冷编译计时（自己的 target 目录）
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
(cd rust && cargo test --workspace --all-targets --no-run -j 8)
```

## 3. 公开来源：检索方法与结果

### 3.1 检索工具与限制（如实记录）

- **WebSearch 工具不可用**：三次调用均返回 `API Error: 402 [code=insufficient_balance]`（工作区 API 余额不足）。
  因此没有做通用网页检索。
- 可用工具：`gh api -X GET search/issues`（GitHub 公开 issue 搜索，限速 30 次/分钟，未认证 10 次/分钟）与
  `WebFetch`（读取公开文档页）。
- 检索时间：2026-12-21T03:57Z–04:10Z。
- 检索是**关键词抽样**，不是系统综述；结果是公开 issue 文本，作者身份/环境未核实，也不代表受访者样本。

实际使用的查询（`gh api -X GET search/issues -f q='...'`）：

| 查询 | 命中总数 | 抽取条数 |
|---|---|---|
| `worktree parallel agents test port conflict in:title,body type:issue` | 1903 | 15 |
| `repo:anthropics/claude-code worktree parallel sessions` | 572 | 20 |
| `repo:anthropics/claude-code worktree "running tests" OR "test suite" OR "port" parallel agents` | 436 | 8 |
| `repo:anthropics/claude-code "multiple instances" tests slow OR conflict` | 49 | 8 |
| `repo:anthropics/claude-code "target directory" OR "CARGO_TARGET_DIR" worktree` | 502（Server Error，重试未果） | 0 |
| `worktree parallel agents "port already in use" OR "database" tests in:title,body type:issue` | 21058 | 8 |
| `repo:anthropics/claude-code "worktree" "parallel" "tests" "slow" OR "waiting" OR "serialized" OR "serialize" in:title,body type:issue` | 63 | 15 |
| `"multiple agents" "same repo" OR "same repository" "tests" "conflict" OR "collide" OR "contention" in:title,body type:issue` | 9564 | 15 |

### 3.2 公开 issue（反例与佐证，逐条）

所有条目均为 open，通过 `gh api repos/<owner>/<repo>/issues/<n>` 读取标题、日期与正文摘录。

| # | URL | 标题 | 创建 | 类型 | 要点（原文摘录） | 归类 | 对本卡是 |
|---|---|---|---|---|---|---|---|
| P1 | https://github.com/anthropics/claude-code/issues/115505 | Named repo run actions with cross-workspace concurrency and exclusivity modes | 2026-12-08 | 功能请求 | "I run several Claude Code sessions in parallel, each in its own worktree of the same repository. Each session verifies its work by starting the app." "Parallel agents fight over the same ports, lock files, databases or background services. Startups fail, or an agent tests against another worktree's server without noticing. Lock scripts and port offsets are fragile workarounds that leave orphaned processes." 提议 `nonconcurrent` 自动停掉其他 worktree 的同名动作 | **协调失效**（共享端口/锁/数据库/后台服务） | 佐证问题存在；**反证**"锁/串行是用户想要的方案"（C5） |
| P2 | https://github.com/anthropics/claude-code/issues/114784 | [MODEL] Background jest sweep with default workers plus a concurrent tsc exhausted 48 GB RAM and froze the machine | 2026-12-07 | bug/模型行为 | jest 默认 17 workers + 第二个 worktree 并发 `tsc --noEmit` → "The machine ran out of memory and became unresponsive"；单进程 `--runInBand` 峰值约 5.0 GB RSS | **机器资源不足** | **反证**"根因是协调失效"（C6）；若多数人如此应改题 |
| P3 | https://github.com/anthropics/claude-code/issues/77268 | [BUG] Worktree recycling destroys live sibling sessions' worktrees — including locked ones and uncommitted work | 2026-07-13 | bug | "peak ~18 registered worktrees"；工作树被回收删除，7 个未提交文件永久丢失；"falling back to plain `git clone` ... as the only isolation that survives" | **协调失效（workbench 层）** | 反证"worktree 并行已够安全"（C4） |
| P4 | https://github.com/anthropics/claude-code/issues/104026 | [BUG] Parallel subagents with worktree isolation fail on concurrent git worktree add (config lock, commondir) and leave orphaned branches | 2026-10-21 | bug | 3+ 并行 `git worktree add` 抢 `.git/config.lock` / 读到半成品 `commondir`；"13 failures in 4 repositories between 2026-10-01 and 2026-10-20" | **协调失效**（共享 `.git` 锁） | 佐证：共享写锁会造成并行失败 |
| P5 | https://github.com/anthropics/claude-code/issues/109707 | Workflow: parallel agents on one tree need exclusive file ownership | 2026-11-13 | 功能请求 | 6 个并行 agent 改同一棵树会重叠编辑/丢更新；"parallelism is safe only at the granularity of exclusive write ownership" | 协调失效（写所有权） | 佐证（同树，不是验证门禁） |
| P6 | https://github.com/anthropics/claude-code/issues/115307 | Enforced disjoint file ownership (write_paths) and writer leases for parallel agents | 2026-12-08 | 功能请求 | 提议 `write_paths` 与"scoped writer lease"；"Treat unrestricted shell or build steps as exclusive barriers" | 协调失效（写所有权） | 佐证："独占屏障/lease"是公开被提出的方向 |
| P7 | https://github.com/anthropics/claude-code/issues/115395 | Parallel worktree subagents: snapshot the dirty tree as a shared baseline and apply patches back in task order | 2026-12-08 | 功能请求 | worktree 不继承未提交改动，结果也不自动回写；"the lead agent or I merge by hand" | 协调失效（workbench 层） | 反证：并行 worktree 的痛点不只在验证 |
| P8 | https://github.com/anthropics/claude-code/issues/113310 | Cross-session awareness: show which live session is changing which file, and ask before overlapping another session's uncommitted work | 2026-12-01 | 功能请求 | "I often run several Claude Code sessions at once on one machine, frequently in the same repository"；会话间互不知情 | 协调失效（同仓多会话） | 佐证：多会话同仓是常见用法 |
| P9 | https://github.com/anthropics/claude-code/issues/118014 | Feedback from Claude, on behalf of a Max user: Claude Code burns usage on overhead, and users are building their own workarounds | 2026-12-17 | 反馈 | 用户协调约 15 个 helper 会话，手工做 handover、token 上限、便宜模型跑测试 | 人工注意力/会话成本 | 反证：并行 agent 的主要抱怨可能不是门禁等待 |
| P10 | https://github.com/GoogleChromeLabs/project-sesame/issues/230 | Avoid Firestore emulator port contention during concurrent test runs | 2026-09-29 | issue | "When multiple agents, developers, or worktrees execute `npm run check` (or `npm test`) concurrently, `firebase emulators:exec --only firestore` attempts to start the Firestore emulator on port `8081` ... the second instance fails"；首选方案是**动态端口**，其次才是文件锁 | 协调失效（固定端口） | 佐证问题存在；**反证**"锁是首选解法"（C5） |
| P11 | https://github.com/rpnunez/wp-ai-scheduler/issues/2497 | Fix Docker Tests not running when working with multiple agents | 2026-12-08 | issue | "2-3 agents working in parallel on different worktrees. Getting tests to run can be a pain sometimes, and it's usually either a name/port conflict, or the 'silent killer' of missing the .env file." | **混合**：端口/名字冲突 + 环境初始化 | 佐证；也提示根因可能是环境初始化 |
| P12 | https://github.com/unionai-oss/flyte-agent-factory/issues/56 | Parallel projects collide on the same files: declare and lease the paths each project owns | 2026-11-19 | issue | 多项目并发跑同一仓库，冲突在交付时才暴露；"declare and lease the paths each project owns" | 协调失效（写路径） | 佐证："lease" 是公开团队自建方案 |
| P13 | https://github.com/anthropics/claude-code/issues/115398 | [FEATURE] Built-in per-file mutex for parallel Edit and Write calls in a shared checkout | 2026-12-08 | 功能请求 | 同 checkout 并行编辑需要互斥 | 协调失效（同 checkout） | 佐证（非验证门禁） |

### 3.3 公开文档

| 来源 | 要点（原文摘录） | 用途 |
|---|---|---|
| https://code.claude.com/docs/en/worktrees.md（WebFetch，2026-12-21） | "They isolate file edits."；"What worktrees share with the main checkout: The repository's `.git` directory ... Plugins ... Permission approvals ... Untracked skills, agents, and commands"；"A worktree is a fresh checkout, so initialize your development environment there"；`.worktreeinclude` 复制被 gitignore 的文件 | 反证 C7：官方只承诺文件编辑隔离，环境初始化是已知边界；也说明团队已有惯例 |
| https://code.claude.com/docs/en/common-workflows（重定向后同一站） | "Run parallel sessions with worktrees ... without the edits colliding" | 说明 worktree 并行是官方推荐用法，用户基数存在（不证明痛点频率） |

## 4. 单一来源标注

- **本卡的核心问题陈述（"小团队技术负责人会为减少并行验证等待与协调而试用 harness"）目前只有单一来源**：
  本仓 owner 的 issue #9 + 本机 n=1 被动观测。按 issue #34 要求标注为 **待验证**。
- 公开 issue P1–P13 是**别人的问题报告**，只能佐证"这类问题在公开社区被反复报告"，
  不能替代"目标受众愿意试用/付费"的证据；且其中 P2 指向机器资源不足、P10/P1 指向锁以外的解法、
  P7/P3 指向 workbench 层问题——都已列入反证。
- 未做任何获授权访谈（没有联系任何人）；访谈是下一轮"继续"判定的必要条件之一。

## 5. 本卡证据的已知局限

1. n=1 被动观测，单机（14 核 / 48 GB），单仓库（Rust，门禁 23 分钟，其中 21 分钟是 lib 单测）；不可外推到其他技术栈。
2. 观测窗口开始于 main 验证启动后约 16 分钟，watcher 未覆盖 main 的 lib 单测与 golden 前 2 分钟；
   golden 不重叠为推算。
3. issue17 的 `make verify` 走外部包装脚本，没有 `harness prove` 证据 id，只有日志文件；main 的 `harness verify`
   有正式证据 `E-20261221-2b0acd`（已复制元数据到 `results/evidence/`）。
4. 人工分钟与重跑次数在本次观测中未测（未知），不得用 0 代替。
5. 公开检索受工具限制（WebSearch 402；GitHub 搜索为关键词抽样、单次 502），可能漏掉相关报告；未检索 X/知乎/Reddit 等渠道。
6. 所有金额换算均为公式示意，不含任何团队的真实人力成本。
