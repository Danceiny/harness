# SELL-03 客户问题卡：多 Agent 并行时，验证门禁的等待与协调

| 项 | 值 |
|---|---|
| 卡片 ID | `opp-20261221-parallel-verify-wait` |
| schema | `harness.sell.problem-card/v1`（机器可读副本见 [problem-card.json](problem-card.json)） |
| issue | Danceiny/harness#34（路线图 #14 · SELL-03） |
| 版本 | v1 · 2026-12-21；v2 · 2026-12-24（只新增 §11 的 v2 判定与对 v1 两条规则的取代，并标注 §4.2 引文的时间；v1 正文与数字原样保留） |
| 状态 | **待验证（单一来源）** — 只有本仓 owner 的报告和本机一次被动观测，没有外部访谈或试用 |
| 决定 | v1（2026-12-21）：继续小步验证，不投入扩张；先由 #18 给出受控测量（见 [measurement-requirements.md](measurement-requirements.md)）。**v2（2026-12-24）：按 v2 的停止第 1 条，停止为 v1 的问题定义（共享固定席位）投入；不判"继续"；剩余等待记为改题候选**，见 [§11 v2 判定](#v2-判定2026-12-24) |
| 负责人 / 预算 | Seller worker（分支 `rsi/34-problem-card`），1 个 worker 会话；仅公开数据，不联系客户、不发布、无遥测 |

结论先行：**问题真实存在于本仓一次观测中（第二个 lane 等锁 11 分 29 秒；并发验证结果有结构性串用风险），但
"小团队技术负责人愿意为它试用/付费"目前没有任何外部证据。** 现有证据只能区分出：这更像**协调失效**（共享的
固定验证席位、仓库外可选的锁、`harness verify` 不经过锁），而不是**机器资源不足**（14 核 / 48 GB，负载约 8.5，
两个 `cargo test` 同时跑完，无 OOM）。下一笔投入应花在 #18 的受控测量和 3 个以上独立外部来源上，而不是先写功能。

## 1. 来源（Source）

| 来源 | 内容 | 证据强度 |
|---|---|---|
| 本仓 issue #9（Danceiny，2026-12-20） | "本地多个 worktree 多个会话并行时出现卡点，比如 `make verify` 等；需要优化任务并行机制，避免干扰，但保持必要信息同步"；正文为空 | **单一来源**，owner 自述，无复现步骤、无时长、无次数 → 待验证 |
| 本机被动观测（2026-12-21T03:43:43Z–04:16:36Z，见 [evidence-log.md](evidence-log.md)） | 三个 worktree 同时使用本机：一个 `harness verify`、一个经机器锁的 `make verify`、一个在锁外等待；记录见 [results/observation.json](results/observation.json) 与 [results/seatwatch.log](results/seatwatch.log) | 1 个数据点，非受控实验；只证明机制存在，不证明市场规模 |
| 公开 issue（见 [evidence-log.md](evidence-log.md) 的反例与佐证） | 其他团队报告同类现象：并行 worktree 抢端口/锁/数据库（anthropics/claude-code #115505、GoogleChromeLabs/project-sesame #230、rpnunez/wp-ai-scheduler #2497） | 外部**类别**佐证，不是对本卡具体受众的验证；均为公开 issue，非访谈 |

**证据等级**：问题存在 = 本仓已复现（n=1 观测 + 1 条 issue）；问题普遍性 = 待验证；付费意愿 = 未知。

## 2. 使用者（User）

- **直接使用者**：在**同一台机器**上同时跑 2 个以上 coding agent（每个 agent 一个 git worktree / 一个会话）
  的**小团队技术负责人**，以及在这些 lane 里等门禁的 agent 本身。
- **间接受影响者**：同团队其他工程师（被要求串行、帮忙重跑、核对证据属于哪个提交）。
- **本仓的实例**：Orca 多 worktree 并行开发，每个 worker 在自己 worktree 里跑 `make verify`；本卡的观测就是
  三个 worktree（main checkout、issue17、issue16）同时跑门禁。

## 3. 预算决策者（Budget decider）

| 场景 | 谁决定 | 证据 |
|---|---|---|
| 本仓 / harness 自身 | owner（Danceiny）按 #14 决定投入、停止或改方向；Seller 提问题，Builder 交付 | issue #14 正文；本仓 `.harness/project.toml` |
| 目标小团队（2–5 人） | **假设**是技术负责人（团队工具/工时预算的持有人）；是否需要上级批准、是否愿意为开发工具付费：**未知** | 无外部证据 → 待验证 |
| 个人开发者 | 本人，但付费能力与意愿通常更低；本仓 benchmark 案例（一人 + 两个 agent）显示其代价主要是**人工注意力**而非团队协调 | [case-hotel-benefits.md](../../docs/case-hotel-benefits.md)（本仓历史案例，非外部客户） |

## 4. 触发场景（Trigger scenario）

1. 同一仓库被检出多个 worktree，2 个以上 agent 在各自 worktree 里改代码并各自跑完整验证门禁
   （本仓是 `make verify`，即 `cargo test --workspace --all-targets --no-fail-fast`）。
2. 门禁使用**机器级固定席位**：golden 用例在 `/tmp/harness-golden/<case>` 回放
   （[rust/tests/golden/README.md](../../rust/tests/golden/README.md)："Cases run in fixed seats, so two replays at once
   work in the same directories: run one at a time"）。两个回放同时跑会写同一目录，互相踩坏结果。
   *（2026-12-24 标注：这句引文是 `d5cb9de` 之前的 README。`d5cb9de`（RSI-006，#18）起每次回放的席位进程私有，
   `$TMPDIR/harness-golden-<pid>-<seq>/<case>`，README 现写 "Each replay runs in seats of its own"；该修复随 0.2.1 发布，
   见 [CHANGELOG.md](../../CHANGELOG.md) 0.2.1 的 "Two `make verify` runs at once no longer corrupt each other"。
   本节描述的是 v1 观测时的门禁。）*
3. 团队已有的缓解是**仓库外**的可选包装脚本：机器级 `flock`（`/tmp/harness-verify-locked.sh`），后到的 lane 阻塞等待。
4. 但 `harness verify` 自己**不经过这把锁**：本仓 2026-12-21 的观测里，main checkout 的 `harness verify`
   在锁外启动（03:43:43Z），与持锁的 issue17 `make verify` 重叠 14 分 44 秒；issue16 的包装脚本从 04:05:05Z
   等到 04:16:34Z 才拿到锁（等锁 **689 秒 = 11 分 29 秒**）。
5. 人被迫做协调：记住"要走包装脚本"、判断两条 lane 的结果是否串了、在锁外运行时决定要不要杀掉重来。

**一句话触发**：*两个 agent 在各自 worktree 里同时说"跑一下全量门禁"，第二个开始等，或者两个一起跑然后 golden 结果被对方写坏。*

## 5. 当前替代做法（Current alternatives）

| 替代做法 | 谁在做 | 代价 / 局限 | 证据 |
|---|---|---|---|
| 手工串行：一次只让一个 lane 跑全量门禁 | 本仓默认纪律 | 第二个 lane 干等约 23–24 分钟（一次全量门禁的墙钟），或先做别的再回来 | 本次观测：单次门禁 1407–1448 s |
| 机器级 `flock` 包装脚本（`sh /tmp/harness-verify-locked.sh make verify`） | 本仓 worker 靠任务提示词得知 | 只覆盖走了包装的调用；`harness verify` 绕过它；脚本不在仓库里、不随代码版本化；走包装的 `make verify` 不产生证据 id | 本次观测：issue17 持锁跑完，issue16 等锁 689 s；main 的 `harness verify` 在锁外 |
| 各 lane 用独立 checkout / 容器 / VM，或推到 CI 跑 | 公开 issue 中的团队常见做法 | 要维护容器镜像、端口、数据库；本地反馈变慢；CI 分钟计费 | 公开 issue #115505、#114784、project-sesame #230（见证据日志） |
| 只跑窄测试，全量门禁只由人跑一次 | 本仓 #15 之后的建议做法（[rsi-000/README.md](../rsi-000/README.md) 下一轮假设） | 依赖人记得跑；窄测试与全量门禁不一致时漏检 | 本仓 rsi-000 报告 |
| 出错就重跑 | 公开 issue 里的普遍抱怨（"silent killer"） | 浪费一次 23 分钟门禁；串用结果时重跑也未必发现 | rpnunez/wp-ai-scheduler #2497 |

## 6. 损失（Loss，尽量量化）

### 6.1 本机一次被动观测（n=1，2026-12-21，macOS arm64 14 核 / 48 GB）

| 量 | 值 | 来源 |
|---|---|---|
| 一次全量门禁墙钟（main checkout，`harness verify`，冷 target 编译 16.17 s） | **1447.92 s = 24 分 08 秒**，exit 0 | 证据 `E-20261221-2b0acd`；[results/verify-main-summary.txt](results/verify-main-summary.txt) |
| 其中 lib 单测 / docs / golden | 1267.42 s（21 分 07 秒）/ 1.40 s / 154.95 s | 同上 |
| 一次全量门禁墙钟（issue17 worktree，经锁 `make verify`，编译 0.81 s） | **约 1407 s = 23 分 27 秒**，exit 0 | [/tmp/issue17-merge-verify.log](results/verify-issue17-summary.txt)；无证据 id（走包装的 `make verify` 不记证据） |
| 两条 lane 重叠时长（main ∩ issue17） | **884 s = 14 分 44 秒** | 进程启动/结束时间（`ps`）与日志 |
| 第三条 lane 等锁时长（issue16 包装脚本） | **689 s = 11 分 29 秒**（04:05:05Z 启动 → 04:16:34Z 拿到锁） | `ps`：PID 552 的 flock 等待，04:16:34Z 才拉起 make |
| golden 席位占用 | 采样 187 次（3 s 间隔，04:07:09Z–04:16:36Z），56 次有席位在用，91 个不同席位，**最多同时 6 个** | [results/seatwatch.log](results/seatwatch.log) |
| golden 阶段是否重叠 / 是否观测到串用 | **未重叠**（main 约 04:05:08Z–04:07:43Z，issue17 约 04:13:58Z–04:16:33Z）；**未观测到串用** | 由阶段耗时与席位采样推算 |
| 冷 target 编译（本 worktree，`cargo test --no-run -j 8`，cargo 缓存已热） | 16.51 s | [results/build.log](results/build.log) |
| 人工分钟（本次观测窗口内） | **未知**（未计时；协调靠任务提示词和 worker 自行等待） | — |
| 重跑次数（本次观测窗口内） | **未知**（两条 lane 均一次通过；未见重跑） | — |
| 误用验证结果次数（本次观测窗口内） | **0 次观测到**；结构性风险存在（固定席位 + 锁外运行 + 共享证据库） | 见下 |

*（2026-12-24：上表是 v1 的被动观测，原样保留。#18 之后的受控测量——每次合格交付的等待、重跑、人工分钟、误用结果——
见 [§11 v2 判定](#v2-判定2026-12-24)。）*

**损失怎么读**：

- 对一条被串行的 lane，**每次合格交付的等待 ≈ 11–24 分钟**（取决于前面有几条 lane、门禁是否已编译热缓存）。
  瓶颈主要是 **lib 单测 21 分钟**，不是 golden 的 2.5 分钟；所以"只隔离 golden 席位"省不掉等待。
- **协调失效的代价**：锁是仓库外的、可选的、靠提示词口口相传的；`harness verify` 不持锁，所以纪律一松，
  两条 lane 就会同时进 golden 阶段。一旦重叠，结果被对方覆盖，**证据 id 属于哪个提交、哪条 lane 会混**。
  本次没撞上只是时间错开（main 的 golden 先跑完，issue17 的 lib 单测跑了 20 分钟后才进 golden），不是机制保证。
- **机器资源不足的代价**：本次**不是**主因。14 核 / 48 GB，负载均值约 8.5（未打满），两个 `cargo test` 同时跑完，
  无 OOM、无超时；重叠期间 lib 单测 1267 s vs 1249 s（相差约 18 s，<2%），说明并发本身没有把单测拖慢多少。
  公开 issue #114784 是真正的资源不足（48 GB 被 17 个 jest worker + 并发 `tsc` 耗尽），其解法是限并发/限内存，
  不是锁。

### 6.2 换算成钱（仅示意，不是报价）

本卡不掌握任何团队的实际人力成本，**不做金额断言**。可复核的换算公式留给试用方自己填：
`每次交付等待成本 = 等待分钟 × 被阻塞的人/agent 数 × 每分钟成本`；本机一次数据只能给出等待分钟（11–24 分钟）。

## 7. 反证（Counter-evidence）

反证按"削弱本卡哪一条假设"列出；全部来自公开来源或本仓记录，未联系任何人。

| # | 反证 | 削弱了什么 | 来源 |
|---|---|---|---|
| C1 | 本次观测中两条 lane 的 golden 阶段**没有重叠**，没有发生结果串用；重叠的只是 CPU 时间，而单测耗时只差 <2% | 削弱"并行验证已经造成实际损失"——在本机这次只是**潜在**风险 | [results/seatwatch.log](results/seatwatch.log)、[results/observation.json](results/observation.json) |
| C2 | 一个 10 行的 `flock` 包装脚本就挡住了 golden 串用；本仓实际就是这么做的 | 削弱"需要买一个产品来解决"——团队可以自己用脚本/CI 绕过 | `/tmp/harness-verify-locked.sh`（仓库外）；本仓 worker 任务提示词 |
| C3 | 门禁 23 分钟里 21 分钟是单测，不是共享席位；把 lane 分到独立机器/容器、或只跑窄测试，也能省等待 | 削弱"根因是 harness 的验证资源隔离"——根因可能是**门禁太慢**和**缺少按 lane 的快速验证** | 本次观测阶段耗时；[rsi-000/README.md](../rsi-000/README.md) |
| C4 | anthropics/claude-code #77268：并行会话的工作树被回收删除、未提交工作丢失，用户最终的结论是"只有独立 clone 才活得下来" | 削弱"worktree 并行本身已足够安全、只差验证隔离"；也提示买家可能认为这是 **workbench（Orca 等）** 的责任而非 harness | https://github.com/anthropics/claude-code/issues/77268 |
| C5 | anthropics/claude-code #115505：用户要的是仓库级"运行动作并发模式"（nonconcurrent 自动停掉其他 worktree 的同名服务）；project-sesame #230 提出的首选是**动态端口**而非锁 | 说明公开需求里"锁/串行"只是选项之一；如果上游 workbench 或测试框架自己做了，harness 的增量价值变小 | https://github.com/anthropics/claude-code/issues/115505 · https://github.com/GoogleChromeLabs/project-sesame/issues/230 |
| C6 | anthropics/claude-code #114784：并行 jest + tsc 耗尽 48 GB 内存导致机器卡死；这是**机器资源不足**，不是协调失效 | 提醒：若多数受访团队的问题是资源不足，本卡的问题定义（协调失效）就要改题或缩窄 | https://github.com/anthropics/claude-code/issues/114784 |
| C7 | Claude Code 官方文档只承诺 worktree 隔离**文件编辑**；共享 `.git`、插件、权限审批，且每个 worktree 要自己初始化环境（`.worktreeinclude`） | 说明"worktree 并行要自己搭环境"是官方已知边界，团队已有预期和惯例；不构成"愿意付费"的证据 | https://code.claude.com/docs/en/worktrees.md |
| C8 | 本仓 benchmark 案例（一人 + 两个 agent、25 天）里，主要损失是**人工注意力**（159 条人工消息、33 次纠正、82 版测试报告），而不是团队间协调 | 削弱"小团队技术负责人是首要买家"——个人开发者/单 agent 场景的损失可能更大，但那不是本卡受众 | [case-hotel-benefits.md](../../docs/case-hotel-benefits.md) |

**反例分类（机器资源不足 vs 协调失效）**：

| 来源 | 归类 | 理由 |
|---|---|---|
| 本仓 #9 + 本次观测 | **协调失效为主** | 固定席位共享、锁在仓库外且可选、`harness verify` 绕过锁；CPU/内存未打满 |
| anthropics/claude-code #115505 | 协调失效（端口/锁/数据库/后台服务被多个 worktree 共享） | "Parallel agents fight over the same ports, lock files, databases or background services" |
| GoogleChromeLabs/project-sesame #230 | 共享资源冲突（可用锁或动态端口两种解法） | 固定端口 8081 被并发 `npm test` 抢占 |
| rpnunez/wp-ai-scheduler #2497 | 混合：端口/名字冲突（协调）+ 缺 `.env`（环境初始化） | "name/port conflict, or the silent killer of missing the .env file" |
| anthropics/claude-code #114784 | **机器资源不足** | 17 个 jest worker + 并发 tsc 耗尽 48 GB RAM |
| anthropics/claude-code #77268 | 协调失效，但在 workbench 层 | 工作树回收器删掉兄弟会话的工作树 |

## 8. 未知项（Unknowns）

| 未知 | 为什么重要 | 怎么才能知道 |
|---|---|---|
| 外部小团队是否真的每周遇到 ≥1 次验证等待或串用 | 决定问题是"本仓特例"还是"可复用的客户问题" | 3 个以上独立来源（公开反馈或获授权访谈），每个给出频率与时长 |
| 每次合格交付的人工分钟、重跑次数、误用验证结果次数 | 本卡只有 n=1 观测且三项都没测到 | #18 的受控测量（见 [measurement-requirements.md](measurement-requirements.md)） |
| 预算决策者是谁、是否愿意付费 | 没有预算决策者就没有生意 | 获授权访谈里直接问"谁批工具预算、现在花在哪" |
| 目标团队的规模分布（2–5 人还是 1 人还是 20+ 人） | 不同规模痛点和替代方案不同（见第 9 节） | 试用报名表/访谈样本 |
| 团队是否已有 CI 或容器隔离，是否已够用 | 若已够用，harness 的增量价值只剩"本地更快" | 访谈 + 公开 issue 检索 |
| workbench（Orca、Claude Code、Conductor 等）是否会自己解决 | 若上游做了，harness 应做"证据归属"而非"锁" | 跟踪上游 release notes / issue |
| 地区和语言的差异 | 没有证据就不应做定位差异 | 见第 10 节：当前**无证据**，不主张任何差异 |
| 真实门禁时长与失败率（目标团队的语言/工具链） | 本仓是 Rust 21 分钟单测；别的栈可能 2 分钟或 2 小时 | #18 记录冷暖缓存与失败率；访谈问"一次全量门禁多久" |

## 9. 对比另一种团队规模

本卡主张的受众是**小团队（2–5 名工程师，技术负责人同时跑 2–4 个 agent）**。作为对照，比较**单人开发者
（1 人，1–2 个 agent）**，并附带一行更大组织（仅标未知，不做主张）。

| 维度 | 单人开发者（1 人，1–2 agent） | 小团队技术负责人（2–5 人，2–4 agent）——**本卡受众** | 更大组织（20+ 人，有 CI 集群） |
|---|---|---|---|
| 证据 | 本仓 benchmark 案例（1 人 + 2 agent，25 天，[case-hotel-benefits.md](../../docs/case-hotel-benefits.md)）；公开 issue 多为个人用户自述（如 #115505、#77268） | **仅本仓 #9 + 本次观测**（本仓当前就是多 worktree 并行，n=1） | **无证据** |
| 主要损失 | 人工注意力：159 条人工消息、33 次纠正、20 次在"完成"声明后纠正；82 版测试报告；等待与返工占 23 天 | 假设是**等待 + 人工协调**：被串行的 lane 每次交付等 11–24 分钟；需要人记住锁、核对证据归属 | 未知；可能已有每 PR 独立 CI runner，本地席位冲突较少 |
| 替代做法的成本 | 自己等、自己重跑、自己看报告；没有"协调"对象 | 串行 / flock 脚本 / 容器 / CI；协调成本落在技术负责人身上 | 已有 CI 基础设施，边际成本低 |
| 预算决策者 | 本人 | 假设是技术负责人；是否需要上级批准未知 | 平台/采购部门，未知 |
| 触发频率 | 一次只跑一个门禁时**不触发**；开两个会话才触发 | 多 worktree 并行是常态 → 更可能频繁触发 | 本地并行可能少，但 CI 排队是另一个问题 |
| 对本卡的结论 | **不是首要受众**；其损失更偏人工注意力（另一张卡） | **假设的早期采用者**，待外部验证 | **暂不主张**；若访谈发现其 CI 排队才是痛点，属于另一问题 |

**规模对比的证据等级**：单人一列有本仓历史案例（非外部客户）；小团队一列只有本仓 n=1；更大组织一列全未知。
因此本卡只把"小团队技术负责人"写成**待验证的首选假设**，不写成结论。

## 10. 地区与语言差异

**无证据支持任何地区或语言上的损失差异，本卡不做主张。** 只记录可核验的事实：

- 本仓 issue（#9、#14、#34）与文档中英混排；本卡作者用中文书写，面向本仓 owner。
- 检索到的公开同类报告以英文为主（anthropics/claude-code #115505、#115307、#77268，project-sesame #230 等）；
  #114784 的提问是韩文（"the prompt was in Korean"）。这只说明**问题在多语言社区都被报告**，
  不说明损失大小、付费意愿或触发频率存在地区/语言差异。
- 未做任何地区定价、渠道或合规判断；对外发布与联系客户需另行授权（#14）。

## 11. 决定继续、改题或停止的证据

以下阈值在下一轮开始前冻结；由 owner 按 #14 决定，Seller 只提供证据。

### 继续（继续验证同一问题，可进入 #36/#37 的试用设计）

同时满足：

1. **#18 测量**：受控并发 vs 串行对照中，隔离措施使每次合格交付的等待分钟下降（且不靠降低验收要求），
   并证明两条 lane 的证据 id、退出码、golden 结果不混用；中断一路后另一路能完成。
2. **外部来源 ≥3 个独立来源**（公开反馈或获授权访谈，至少 1 个访谈），其中 ≥2 个能给出具体数字：
   每次全量门禁 ≥5 分钟，且每周 ≥1 次因并行验证等待或结果串用而返工/重跑。
3. **至少 1 个团队愿意做一次可计时的试用**（明确试用动作、起点和撤销步骤），并能说出预算决策者是谁。

### 改题（换问题定义或换受众）

出现任一：

- 外部反馈说最痛的不是"等门禁"，而是**证据归属**（不知道结果属于哪个提交）或**人工协调**（不知道谁在跑什么）
  → 改成"并行 lane 的证据归属/协调"问题卡，验证隔离降级为实现手段。
- 多数外部来源的根因是**环境初始化**（端口、`.env`、依赖）或**门禁太慢**，不是共享席位
  → 改成"按 lane 的快速验证/环境隔离"问题卡（对应 C3、C5）。
- 多数外部来源是**机器资源不足**（OOM、CPU 打满，如 #114784）→ 这不是 harness 的问题，应改题或停止。
- 受访者主要是**单人开发者**且痛点是人工注意力（C8）→ 换受众，另开问题卡。
- 上游 workbench（Orca / Claude Code）已提供 per-worktree 的验证并发控制（C4、C5）→ 改题或停止。

### 停止（不再为这个问题投入 Token）

出现任一：

- #18 证明现有最小隔离（锁/独立席位）已把等待与串用降到可忽略，或并发没有可测的额外损失（C1、C2 成立）。
- 经过约定次数的公开渠道触达（不联系个人、不群发）后，**没有**任何团队能给出具体频率/时长，或无人愿意试用。
- 没有可识别的预算决策者，或访谈明确说"不会为此付费/不会换工具"（C7）。
- 反例显示多数团队已用 CI/容器解决且不认为这是问题。

### 当前判定（v1）

**继续小步验证，不扩张。** 理由：本仓已观测到真实等待（689 s 等锁、1447.92 s 门禁）和结构性串用风险，
足以支撑 #18 的受控测量；但外部证据为零，不满足"继续"的全部条件，也**没有**触发"停止"的条件
（#18 未出结果、外部触达未开始）。下一笔投入 = #18 测量 + 3 个外部来源；不先写功能。

### v2 判定（2026-12-24）

> 复核于 2026-12-24（main `ec499cd`，harness 0.2.8）。上面的 v1 规则与 v1 判定原样保留，是当时冻结的记录；
> 本节只取代其中两条（继续第 1 条、停止第 1 条），其余规则不变。决定仍由 owner 按 #14 作出，Seller 只给证据与建议。

**#18 交付的受控测量**（来源 [experiments/rsi-006/results/full-gate-metrics.json](../rsi-006/results/full-gate-metrics.json)，
`harness.sell.verify-metrics/v1`，卡片 `opp-20261221-parallel-verify-wait`；全量 `make verify`；提交 `8eee4dc`（已含 `d5cb9de` 的私有席位，harness 0.2.0 版本号）；
单机 macOS arm64，`machine.cores` = 10、34.4 GB——#18 的评论写"14 核"，以 JSON 为准；证据元数据副本在
[experiments/rsi-006/results/evidence-full/](../rsi-006/results/evidence-full/)）：

| 指标（[measurement-requirements.md](measurement-requirements.md)） | 串行对照（n=6 合格交付） | 并发、私有席位（n=6 合格交付） | 证据 id |
|---|---|---|---|
| M1 每次合格交付的等待分钟 | 均值 5.061，中位 4.893，范围 0.001–10.30 | 均值 **0.001**，中位 0.001 | 串行 `E-20261221-de3623`、`-d240a2`、`-c2d9a1`、`-e0af8b`、`-a064b9`、`-c74fdb`；并发 `E-20261221-42d328`、`-7e4cdc`、`-722ca5`、`-b5bd0c`、`-89f5bc`、`-e14970` |
| M2 重跑次数 | 0（6/6 首次通过） | 0（6/6） | 同上 12 条 |
| M3 人工分钟 | 0.0 | 0.0 | 同上 12 条；`human_events: []`——全程脚本驱动，**不是**一个团队的真实人工时间 |
| M4 误用验证结果次数 | 0 | 0 | 同上 12 条，加 crosstalk `E-20261221-a325d6`（exit 0）/ `-993e9e`（exit 2）、locked `-fa2358` / `-3c099b`、中断幸存 `-8d4417`，共 17 条 lane 证据 |
| 辅助：门禁时长 | 9.68–10.30 分钟 | 10.66–11.63 分钟 | 同上 |
| 辅助：走外部机器锁（n=1） | 等锁 342.93 s / 949.99 s（5.717 / 15.835 分钟） | — | `E-20261221-fa2358`、`E-20261221-3c099b` |

另：并发两路的 golden 阶段真实重叠 235.6–250.9 s，17 例全部通过；中断一路（SIGKILL）后另一路 exit 0（`E-20261221-8d4417`，
杀后 242.02 s 完成），被杀一路留下的私有席位根由下一次回放清扫。

**v1 规则的重叠**：按 v1 原文，这个结果同时满足"继续"第 1 条（隔离使等待下降、证据/退出码/golden 不混用、中断一路另一路能完成）
和"停止"第 1 条（最小隔离已把等待与串用降到可忽略）。两条测的是同一件事——"隔离能否降低等待"——只是方向相反，
所以同一个结果会同时点亮两边。v1 下"继续"要求三条同时满足（第 2、3 条外部证据为零，未满足），"停止"任一即成立，
字面结论已是停止；但规则本身自相矛盾，需要取代。

**v2 取代（只换这两条，按"剩余损失"二选一，互斥）**：

- **继续第 1 条（v2，取代 v1 继续第 1 条）**：在已发布的最小隔离（进程私有席位，0.2.1）之上，受控测量仍有**可归因于协调**
  （不是门禁时长、不是机器资源）的等待或结果串用：并发 M1 均值 ≥ 1 分钟，或 M4 ≥ 1。
- **停止第 1 条（v2，取代 v1 停止第 1 条）**：在同样的最小隔离之上，并发 M1 均值 < 1 分钟且 M4 = 0——共享席位问题已被
  一个免费、已发布的修复解决，不再为它投入。
- 两条由同一组数字（并发 M1 均值与 M4）二选一，不能同时成立。1 分钟约为一次暖门禁（约 10 分钟）的 10%，低于它的等待记为可忽略。

**v2 判定：停止第 1 条（v2）成立，继续第 1 条（v2）不成立 → 停止为 v1 的问题定义（"共享固定席位导致的并行验证等待与串用"）投入；不判"继续"。**
理由：并发 M1 均值 0.001 分钟（< 1）、M4 = 0（17 条证据），并且这个隔离已随 0.2.1 发布给所有用户，没有剩下可卖的增量。
剩余的等待来自**门禁时长**（9.68–11.63 分钟，#18 记为暖门禁；lib 单测约 64%，对应 C3）和**外部机器锁**（n=1 的 342.93 s / 949.99 s；
#18 测量时真实 worker 仍在用它，因为当时 `harness verify` 自身没有门禁槽、工程师 home 的共享状态仍无锁写——#9 第 2–5 步，#18 未测到由此造成的串用；此后 main 上 `harness verify` 与 `make verify` 已按位置取门禁槽（`18efbb9`），`dod-cache.json`、`dod-last.json`、`task.json`、`focus` 已按 checkout 加锁（`fd5200e`、`0f04650`、`29c388c`），见 [experiments/rsi-006/README.md](../rsi-006/README.md) 的 2026-12-24 复核）。
这指向"改题"的第二条（门禁太慢 → 按 lane 的快速验证），与 #18 自己的解读一致；但该条以"多数外部来源"为条件，
外部来源仍为零，所以**改题只是候选，不是判定**。卡片状态仍是**待验证（单一来源）**；不先写功能。
若 owner 要继续，应以改题后的新卡重新开始，并先取得 ≥3 个独立外部来源（规则第 2 条照旧）。

## 12. 给 #18 的测量要求（摘要）

完整定义、字段、样本量与交付格式见 [measurement-requirements.md](measurement-requirements.md)。四个必测指标：

| 指标 | 定义（一句话） | 单位 |
|---|---|---|
| 每次合格交付的等待分钟 | 从 lane 准备好跑门禁，到它自己的门禁结果出来，被锁或他人运行阻塞的墙钟分钟；只统计达到 DoD 且有自己证据 id 的交付 | 分钟 / 次 |
| 重跑次数 | 为同一次交付跑门禁的次数（含失败、超时、冲突、结果串用导致的重跑），并记原因 | 次 / 交付 |
| 人工分钟 | 人在这条交付上花的时间（读报告、重跑、解冲突、核对证据） | 分钟 / 交付 |
| 误用验证结果次数 | lane 用了不属于自己提交/席位的验证结果的次数（证据 id 的 head 与 lane HEAD 不符，或串行重跑后结果改变） | 次 |

## 13. 文件与复跑

| 文件 | 内容 |
|---|---|
| [problem-card.json](problem-card.json) | 本卡的机器可读版本（`harness.sell.problem-card/v1`） |
| [measurement-requirements.md](measurement-requirements.md) | 给 #18 的测量要求 |
| [evidence-log.md](evidence-log.md) | 来源、观测、公开反例/佐证与检索命令 |
| [results/observation.json](results/observation.json) | 本次被动观测的结构化记录 |
| [results/seatwatch.log](results/seatwatch.log) | 席位占用采样原始日志（187 行，3 s 间隔） |
| [results/build.log](results/build.log) | 本 worktree 冷编译日志（16.51 s） |
| [results/verify-main-summary.txt](results/verify-main-summary.txt) · [results/verify-issue17-summary.txt](results/verify-issue17-summary.txt) | 两条 lane 的测试结果摘要行 |
| [results/evidence/E-20261221-2b0acd.meta.json](results/evidence/E-20261221-2b0acd.meta.json) | main 验证证据元数据副本（原记录在 engineer 证据库） |
| [results/evidence/E-20261221-c7112a.meta.json](results/evidence/E-20261221-c7112a.meta.json) | 本 PR 分支经锁 `make verify` 证据元数据副本（exit 0） |
| [scripts/watch_seats.sh](scripts/watch_seats.sh) | 可复跑的席位/锁采样脚本（只读） |
| [scripts/check_card.py](scripts/check_card.py) | 最小校验：必填字段非空、无本机绝对路径 |

复跑校验（只读，不碰真实 home）：

```sh
python3 experiments/sell-03/scripts/check_card.py experiments/sell-03
sh experiments/sell-03/scripts/watch_seats.sh 30 /tmp/sell-03/seatwatch-check.log
```
