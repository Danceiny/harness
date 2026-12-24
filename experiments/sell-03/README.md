# SELL-03 · 第一张客户问题卡：多 Agent 并行时，验证门禁的等待与协调（issue #34）

**结论先行**：从 #9 的多 worktree `make verify` 卡顿出发，本目录交付 `opp-20261221-parallel-verify-wait`
的 v1 客户问题卡。本仓有一次被动观测佐证问题存在（第三条 lane 等机器锁 11 分 29 秒；一次全量门禁 24 分 08 秒；
共享的固定 golden 席位使并发回放有结构性串用风险），但**外部证据为零**，卡片状态标为**待验证（单一来源）**，
判定为**继续小步验证、不扩张**：下一笔投入是 #18 的受控测量 + ≥3 个独立外部来源，而不是先写功能。

**v2（2026-12-24）**：#18 已交付受控测量（[experiments/rsi-006/results/full-gate-metrics.json](../rsi-006/results/full-gate-metrics.json)）：
私有席位下并发每次合格交付等待均值 0.001 分钟（串行对照 5.061，n=6），重跑 0，误用结果 0（17 条 lane 证据），人工分钟 0
（脚本驱动，不是团队的人工时间）。按 v2 规则判定**停止为 v1 的问题定义（共享固定席位）投入**；剩余等待来自门禁时长与外部机器锁，
记为改题候选（外部来源仍为零，不是判定）。见 [problem-card.md §11 v2 判定](problem-card.md#v2-判定2026-12-24)。

## 目录

| 文件 | 内容 |
|---|---|
| [problem-card.md](problem-card.md) | 客户问题卡正文（来源、使用者、预算决策者、触发场景、替代做法、损失、反证、未知项、团队规模对比、地区/语言、继续/改题/停止规则；v2 判定见 §11） |
| [problem-card.json](problem-card.json) | 同一张卡的机器可读版本（`harness.sell.problem-card/v1`） |
| [measurement-requirements.md](measurement-requirements.md) | 给 #18（RSI-006）的测量要求：每次合格交付的等待分钟、重跑次数、人工分钟、误用验证结果次数 |
| [evidence-log.md](evidence-log.md) | 证据日志：本仓来源、本机被动观测、公开 issue 佐证与反例、检索命令与工具限制 |
| [results/observation.json](results/observation.json) | 本次被动观测的结构化记录 |
| [results/seatwatch.log](results/seatwatch.log) | golden 席位占用采样原始日志（187 行，3 s 间隔，04:07:09Z–04:16:36Z） |
| [results/build.log](results/build.log) | 本 worktree 编译日志（`cargo test --no-run -j 8`，16.51 s） |
| [results/verify-main-summary.txt](results/verify-main-summary.txt) | main checkout `harness verify` 的测试结果摘要行 |
| [results/verify-issue17-summary.txt](results/verify-issue17-summary.txt) | issue17 worktree 经锁 `make verify` 的测试结果摘要行 |
| [results/evidence/E-20261221-2b0acd.meta.json](results/evidence/E-20261221-2b0acd.meta.json) | main 验证证据元数据副本（原记录在 engineer 证据库） |
| [results/evidence/E-20261221-c7112a.meta.json](results/evidence/E-20261221-c7112a.meta.json) | 本 PR 分支经锁 `make verify` 证据元数据副本（exit 0，950 lib + 18 docs + 15 golden + 8 bridge） |
| [results/verify-pr-branch-summary.txt](results/verify-pr-branch-summary.txt) | 本 PR 分支 `make verify` 的测试结果摘要行 |
| [scripts/watch_seats.sh](scripts/watch_seats.sh) | 只读采样脚本：golden 席位占用（d5cb9de 之前的 `/tmp/harness-golden/<case>` 与之后的 `${TMPDIR:-/tmp}/harness-golden-<pid>-<seq>/<case>`）与机器锁状态 |
| [scripts/check_card.py](scripts/check_card.py) | 最小校验脚本：必填字段、四个指标、继续/改题/停止规则、单一来源标注、无本机绝对路径 |

## 一句话问题

小团队技术负责人同时让 2–4 个 agent 在各自 worktree 里跑全量验证门禁时，第二个 lane 要么等约 11–24 分钟，
要么一起跑然后共享的固定席位互相覆盖、证据归属说不清；团队现在靠手工串行、仓库外的 `flock` 包装脚本或 CI 绕过。

## 对 #18 的四项测量要求（摘要）

| 指标 | 单位 | 定义 |
|---|---|---|
| 每次合格交付的等待分钟 | 分钟 / 次 | lane 准备好跑门禁 → 自己的门禁开始运行之间的被阻塞墙钟（锁等待 + 席位/端口等待 + 排队） |
| 重跑次数 | 次 / 交付 | 同一次交付的门禁执行次数减 1，每次记原因（失败/超时/冲突/串用/中断） |
| 人工分钟 | 分钟 / 交付 | 人在该交付上实际介入的时间（读报告、重跑、解冲突、核对证据归属） |
| 误用验证结果次数 | 次 / 实验 | lane 采用了不属于自己提交/席位的结果（证据 head ≠ lane HEAD、串行重跑结果改变等） |

完整口径、建议 JSON 字段、样本量（每条件 ≥3 次重复）见 [measurement-requirements.md](measurement-requirements.md)。

## 判定规则（冻结于本轮）

- **继续**：#18 证明隔离降低等待且不降低验收、证据/退出码/golden 结果不混用、中断一路另一路能完成；
  ≥3 个独立外部来源（含 ≥1 个访谈），≥2 个给出数字（全量门禁 ≥5 分钟且每周 ≥1 次返工）；≥1 个团队愿做可计时试用并说出预算决策者。
- **改题**：痛点主要是证据归属/协调；或根因是环境初始化/门禁太慢；或多数是机器资源不足（如 #114784）；或受众主要是单人开发者；或上游 workbench 已解决。
- **停止**：最小隔离已使等待/串用可忽略；或约定公开触达后无团队给出具体频率/时长或愿试用；或无预算决策者/明确不愿付费。

**v1 判定（2026-12-21）**：继续小步验证、不扩张（本仓已观测到真实等待与结构性风险；外部证据为零；#18 未出结果）。

**当前判定（v2，2026-12-24）**：#18 的结果同时点亮了 v1 的"继续"第 1 条与"停止"第 1 条（两条测同一件事、方向相反）。
v2 用一条按剩余损失二选一的规则取代这两条：私有席位（0.2.1 已发布）之上，并发等待均值 ≥ 1 分钟或误用 ≥ 1 才算"继续"，
否则"停止"。实测 0.001 分钟、误用 0 → **停止为共享席位问题投入**；门禁时长（9.68–11.63 分钟）与外部锁等待
（342.93 s / 949.99 s，n=1）是剩下的等待，指向"改题"（门禁太慢），但外部来源为零，只是候选。其余 v1 规则不变。

## 已知局限

- 观测是 **n=1 的被动记录**（单机 14 核 / 48 GB、单仓库 Rust 门禁），不是受控实验，更不是市场验证。
- 观测窗口内 golden 阶段**没有重叠**，未观测到串用；串用风险是结构性的（固定席位 + `harness verify` 不持锁）。
- 人工分钟与重跑次数本次未测（未知，不以 0 代替）；误用验证结果次数观测为 0。
- 窗口外后续（见 [evidence-log.md](evidence-log.md) 2.5 节）：本 PR 经锁 `make verify` 排队约 5 小时 05 分后 exit 0（`E-20261221-c7112a`，head `0d2bd59`）；同窗口一路未持锁的 `make verify`（`E-20261221-f41604`）因机器休眠/负载计时断言失败 1 例、并因该分支自己的文档与代码不一致失败 2 例 docs，golden 15 过——未观测到 golden 串用，但两条 lane 的 golden 都在休眠/唤醒窗口内。
- WebSearch 工具返回 402（余额不足），公开反例/佐证来自 GitHub issue 搜索（关键词抽样）与官方文档；
  未联系任何人，未发布，未启用遥测。

## 复跑校验（只读）

```sh
python3 experiments/sell-03/scripts/check_card.py experiments/sell-03
sh experiments/sell-03/scripts/watch_seats.sh 30 /tmp/sell-03/seatwatch-check.log
```
