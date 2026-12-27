# REC-03 · 按业务结果判定交付阶段（issue #421）

**结论：五个阶段的证明齐备才建议完成；缺任何一项都点名列出、不建议完成；回滚把五个阶段清零并让旧证明作废，
而完整审计历史一条不丢。** 21 条合成事件流（3 条建议完成、15 条缺项、3 条整条拒绝）与 50 个测试全部按
运行前写定的预期通过；重复投递不改变结论，回放只读、不读时钟、不接网络、不碰真实主目录，也不调用产品代码。

本实验是父路线图 #418 第一阶段的一部分：离线、可回放、只读的调度决策。所有样本都是合成的，
提交号、PR 号、回滚号、订单号一律带 `SYNTH-` 前缀，分支一律带 `rec03/` 前缀，仓库里没有任何私有原始数据。

## 五个阶段

每个阶段由自己那种事件证明，并且绑定到**当前在役的那个提交**：

| 阶段 | 事件 `kind` | 证明什么 | 必须带 |
|---|---|---|---|
| 实现 | `implemented` | 分支上的提交 | `commit`、`branch` |
| 合并 | `merged` | PR 已合并 | `pr`、`commit` |
| 部署 | `deployed` | 目标环境已部署该修订 | `environment`、`revision` |
| 场景验证 | `scenario_verified` | 每个必需场景在该修订上通过 | `scenario`、`revision`、`environment`、`passed`、`run` |
| 结果凭据 | `outcome_credential` | 业务结果可查 | `credential{kind,value}`、`revision`、`environment` |

链是硬的：后一个阶段必须等前一个阶段已被证明，否则该事件不算证明（`prerequisite_not_proven`），
但它仍然留在审计历史里。`scenario_verified` 要求协议里列出的**每一个**必需场景都有一条通过记录
（`quote-200` 与 `refund-cancel`），只过一半不算验证。

## 判定

| 结论 | 条件 |
|---|---|
| `recommend_completion` | 五个阶段同时处于「已证明」，`missing` 为空 |
| `incomplete` | 至少一个阶段未证明：`missing` 按流水线顺序点名，`blocked_by` 指出每个阶段被谁挡住 |
| `refused` | 事件流本身读不通（缺事件、乱序、同一位置两条事件）：**不给任何阶段结论** |

`refused` 是刻意选的：缺口里可能正好是一条回滚，猜不得。所以整条流拒绝，每个阶段报 `unknown`，
`recommend_completion` 为假，`audit` 里每条事件记 `not_evaluated`。

## 动作键与顺序号（沿用 #419 的约定）

#419 尚未交付，所以这套约定在这里写成协议并由回放**重算核对**，而不是信任宿主传来的值。

- **动作键** = `rec03:<task>:<kind>:<subject>`，subject 由事件自身内容决定：
  `implemented` 是 `<branch>@<commit>`，`merged` 是 `<pr>`，`deployed` 是 `<environment>/<revision>`，
  `scenario_verified` 是 `<scenario>@<revision>#<run>`，`outcome_credential` 是 `<credential.kind>:<credential.value>`，
  `rollback` 是 `<id>`。键里**不含** `seq` 与 `at`：同一件事在别的时刻重投是同一件事，宿主可以据此去重。
  键与内容对不上的事件不算证明（`action_key_mismatch`）。
- **顺序号** = 一条流一个计数器，从 1 开始逐步加 1。跳号（`missing_event`）、倒退或时间戳倒退（`out_of_order`）、
  同一位置两条（`duplicate_seq`）都让整条流被拒绝。
- **重复的动作键**只拒绝那一条事件（`duplicate_action_key`），不动结论：至多一次投递下重投不该改变任何判定，
  这就是幂等重放。审计里会留下这次重复。

## 回滚

`rollback` 事件把五个阶段全部清零、把在役提交退役，并记录 `reset: {by: "rollback", seq, at}`。
后果有三条，都有测试：

1. **旧验证不再有效**：退役的提交**不能**被重新证明（`stale_reference`），换分支、换 PR、换场景尝试序号都没用。
2. **历史仍可审计**：`audit` 与输入事件流逐条对应、长度相同，回滚之前那些「已接受」的证明原样保留，
   `rollbacks` 记录退役了哪个提交。
3. **重新证明后可以再次建议完成**：`rollback_then_reprove` 用第二个提交走完五个阶段，结论回到 `recommend_completion`，
   审计里两代证明都在。

另外两条让旧证明作废的规则：换了提交（`new_commit`）会作废前一个提交的证明；场景重跑失败
（`scenario_regression`）会同时作废场景验证和**凭它读出来的结果凭据**——已知失败的场景不许导向建议完成。

## 事件流与结论（21 条）

| 事件流 | 结论 | 缺什么 / 为什么 |
|---|---|---|
| `complete` | 建议完成 | — |
| `rollback_then_reprove` | 建议完成 | —（回滚后用第二个提交重新证明） |
| `redelivered_duplicate` | 建议完成 | —（末尾事件重投一次，结论不动） |
| `missing_implementation` | 不建议 | 五个全缺：没有在役提交，什么都证明不了 |
| `missing_merge` | 不建议 | `merged`、`deployed`、`scenario_verified`、`outcome_credential` |
| `missing_deploy` | 不建议 | `deployed`、`scenario_verified`、`outcome_credential` |
| `missing_scenario` | 不建议 | `scenario_verified`、`outcome_credential` |
| `missing_outcome` | 不建议 | `outcome_credential` |
| `rollback_then_nothing` | 不建议 | 五个全缺（回滚清零），审计 7 条全在 |
| `rollback_stale_reproof` | 不建议 | 五个全缺：退役提交被 `stale_reference` 拒绝 |
| `new_commit_supersedes` | 不建议 | 前一个提交的证明被新提交作废 |
| `deploy_wrong_env` | 不建议 | 部署到 staging 不等于部署到 prod（`wrong_environment`） |
| `scenario_failed` | 不建议 | 必需场景没通过（`scenario_not_passed`） |
| `partial_scenarios` | 不建议 | 两个必需场景只过了一个（`partial_scenario_coverage`） |
| `scenario_regression` | 不建议 | 重跑失败，验证与结果凭据一起作废 |
| `key_mismatch` | 不建议 | 动作键与内容对不上（`action_key_mismatch`） |
| `credential_not_synthetic` | 不建议 | 凭据不合合成规则（`bad_credential`） |
| `event_after_clock` | 不建议 | 事件晚于钉住的时钟（`after_as_of`） |
| `seq_gap` | 整条拒绝 | `missing_event`：第 3 号从未到达 |
| `seq_reversed` | 整条拒绝 | 两条事件换了位置：计数器跳号再倒退，时间戳也倒退 |
| `duplicate_seq` | 整条拒绝 | `duplicate_seq`：一个位置两条事件 |

原始结果在 [`results/replay.json`](results/replay.json)，包含每条流的完整判定与逐条审计。

## 运行

需要 Python 3.9+（仅标准库）、`sh` 与 `cksum`。全程离线。

```sh
sh experiments/rec-03/replay.sh          # 测试 + 全部事件流 + 末行可断言
cd experiments/rec-03
python3 -B replay.py                     # 逐条事件流的结论，并核对已提交结果
python3 -B replay.py --list              # 事件流与各自被写定的结论
python3 -B replay.py --stream complete   # 一条流的完整判定（JSON）
python3 -B replay.py --events FILE       # 宿主自己的事件流：JSON 数组、单个对象或 JSON Lines，- 为标准输入
python3 -B replay.py --json              # 只要汇总数字
python3 -B replay.py --write             # 重写 results/replay.json（唯一会写文件的方式）
python3 -B tests/test_rec03.py           # 50 个测试
cd ../../rust && cargo test --locked --test rec_03
```

`replay.sh` 的最后一行形如：

```
rec03-replay-ok tests=50/50 streams=21 recommend=3 incomplete=15 refused=3 expected_held=true rollback_ok=true history_ok=true idempotent=true readonly=true
```

`readonly=true` 的含义是：`results/replay.json` 在回放前后的 `cksum` 相同。`replay.sh` 不改写任何已提交文件。

## 集成边界

- **只读、离线、固定时钟**：回放是「事件流 + 协议」的纯函数，不读墙上时钟（三个模块都不导入 `time`/`datetime`/`random`，
  换时区输出逐字节相同），不读网络，不读真实主目录。唯一会写的是显式的 `--write`。
- **不接产品代码**：本阶段不调用 `harness`，不读它的状态，不改它的任何行为。它是一份可回放的判定规范。
- **宿主责任**：按顺序投递；投递前按动作键去重；不补写、不改写、不合并历史。回放会把宿主没做到的地方
  变成拒绝或整条拒绝，而不是替它猜。
- **回放只判断「证明是否齐备」，不判断「证明是否为真」**：凭据真伪、签名、独立复核属于 IDV（`experiments/idv/`），
  不属于这里。这里也不判断复查是否新增了证据，那是 #420。
- **一条流一个任务、一个必需环境**：任务号与 `prod` 钉在协议里。多任务、多环境矩阵没有做。
- **必需场景清单是写定的**，不会从历史学习；换清单就是换协议，协议摘要会变，已提交结果随之失效。
- **动作键公式与 #419 的约定尚未对齐**：#419 未交付，这里是同构的自建约定，宿主与 #419 之间的对齐没有验证过。
  需要统一的有两处：事件身份（这里用由内容重算的 `action_key`，不信任宿主传来的值）与顺序号语义
  （这里在**缺口、同一位置两条、顺序或时间倒退**上整条拒绝，因为缺口里可能藏着一条回滚；
  若 #419 选择「只拒绝那一条事件、缺口仅提示」，两种语义必须先统一再合并）。

## 未做

- 没有接真实事件源，没有真实交付样本，全部是合成流。
- 没有与 `harness` 的完成定义对接；「建议完成」只是判定输出，不会关闭任何任务。
- 没有多任务、多环境、多仓库的依赖矩阵（那是 #418 第二阶段）。
- 没有凭据真伪与独立复核。

## 交付物

| 文件 | 内容 |
|---|---|
| [`stages.py`](stages.py) | 判定实现：事件校验、动作键、顺序号、五个阶段、回滚、审计、判定输出 |
| [`protocol.json`](protocol.json) | 运行前写定的阶段、环境、必需场景、凭据规则、动作键公式与每条流的预期 |
| [`events.py`](events.py) | 21 条合成事件流与各自被写定的结论 |
| [`replay.py`](replay.py) | 回放与 CLI：全部流、单条流、宿主流、汇总、写入已提交结果 |
| [`replay.sh`](replay.sh) | 离线回放：测试 + 全部流 + 只读校验，末行 `rec03-replay-ok` 可断言 |
| [`results/replay.json`](results/replay.json) | 全部结果；测试会重算并逐字节比较 |
| [`tests/test_rec03.py`](tests/test_rec03.py) | 50 个测试：五阶段、各缺项、回滚、幂等、只读、无时钟、无私有数据 |
| [`../../rust/tests/rec_03.rs`](../../rust/tests/rec_03.rs) | 接入 `make verify`：跑测试与 `replay.sh` |
