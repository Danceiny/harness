# REC-01 · 跨仓依赖就绪后恢复验收：只读、可回放的调度决策（issue #419）

**结论：宿主传入有序事件流，本实验只读地算出「该检查哪个部署、该派哪次验收」，并给出稳定的动作键供宿主去重。**
最后一个所需 PR 合并后，对每个还没到位仓库的发出部署检查；环境运行全部所需修订后发出验收；乱序、重复、引用缺失的事件被拒绝并报告；
回滚、撤销合并、以及环境被后来的部署推走，都会把待验收状态撤回并保留审计历史。
33 个测试、8 个夹具（两仓合成历史 1 套、真实历史脱敏样本 2 套、失败反例 5 套）全部通过；对引擎做的 15 个故意破坏全部被测试拦下。

本实验**不派发任何东西**：不发通知、不建任务、不写证据、不调用 `harness`、不改 Rust 产品代码、不读墙上时钟、不触碰真实 `~/.harness`。
它只读事件流、输出报告；执行动作是宿主的事。

## 它怎么决定

- **三个阶段**：`waiting-merges`（还有所需 PR 没合并）→ `waiting-deploys`（全部合并了，环境还没运行全部所需修订）→
  `awaiting-acceptance`（环境正运行全部所需修订，验收待派）。
- **只在最后一个所需 PR 合并后检查部署**；此前到达的部署是事实，记下来，不再重复问。
- **一个动作只发一次**：需要同一部署的两个任务共用一次检查；重发只发生在前提被推翻之后，并且带新的键（见「动作键」）。
- **拒绝不改变任何状态**：被拒绝的事件不参与任何决定，报告里带原因和说明；同一输入重放，报告逐字节相同。

## 事件格式

事件是 JSON 对象；`resume.py replay` 接受 JSON 数组、带 `events` 的对象、单个对象或 JSON Lines。

| 字段 | 适用 | 说明 |
|---|---|---|
| `seq` | 全部 | 整数顺序号，严格递增。重复 → `duplicate-seq`；倒退 → `seq-regression` |
| `at` | 全部 | RFC3339 时间戳，必须带时区。倒退 → `time-regression`；相等允许 |
| `id` | 全部 | 事件唯一 id。重复 → `duplicate-id` |
| `kind` | 全部 | `task` / `merge` / `deploy` / `revert` / `rollback` |
| `origin` | 可选 | `real` / `annotated` / `synthetic`：事件来源，缺省 `unspecified`，报告按来源计数 |
| `task` `owner` `env` `requires` | `task` | 任务 id、负责人、目标环境、所需 PR 列表 `repo#number`（非空、不重复） |
| `repo` `pr` `sha` | `merge` `revert` | 仓库、PR 号、合并提交修订 |
| `env` `repo` `sha` | `deploy` `rollback` | 环境、仓库、修订 |

`revert` 指「`repo#pr` 在 `sha` 的合并被撤销」，`rollback` 指「`env` 上 `repo@sha` 的部署被回滚」，都按自然键引用流里已经接受的事件。
其他字段一律忽略。名称（任务、环境、仓库）限 `[A-Za-z0-9][A-Za-z0-9._/-]*`，修订限 `[A-Za-z0-9][A-Za-z0-9._-]*`，保证键能读回来。

## 动作键

| 键 | 含义 |
|---|---|
| `deploy:<env>:<repo>@<sha>` | 请宿主检查 `<env>` 是否运行 `<repo>@<sha>` |
| `accept:<task>:<rev>` | 请宿主派发 `<task>` 的验收；`<rev>` 是所需修订集合的 SHA-256 前 12 位十六进制（按仓库排序的 `repo@sha` 行） |

- **为什么验收键里是摘要而不是某个 sha**：两仓任务的修订是一个集合，不是一个 sha；摘要只取决于集合本身，与合并、部署的先后无关。
- **为什么重发要带 `#n`**：回滚之后同一个检查要再问一次。键若不变，宿主的去重表会把它当成「已处理」丢掉，任务就静默卡死。
  所以同一个动作第 n 次到期（n ≥ 2）键是 `<键>#n`。宿主只需要一条规则：**同一个键永不执行两次**。
- **动作状态**：`open`（检查未满足）/ `satisfied` / `pending`（验收待派）/ `revoked`（被回滚、撤销或漂移撤回）/ `superseded`（没人需要了）。
  宿主只执行 `open` 与 `pending`；全部动作及其状态在 `actions` 里，审计不丢。

## 拒绝与撤销

| 原因 | 何时 |
|---|---|
| `malformed` | 缺字段、类型不对、时间戳没有时区、PR 引用不是 `repo#number` 等 |
| `duplicate-seq` / `duplicate-id` | 顺序号或 id 已被接受过（重投递同一个事件也算） |
| `seq-regression` / `time-regression` | 顺序号或时间戳倒退 |
| `missing-reference` | 回滚/撤销指向流里没有的合并或部署 |
| `conflict` | 同一 PR 已在别的修订上合并、部署已被取代或已回滚过、任务改绑 |

- **回滚**（`rollback`）：待验收被撤回（`revoked`，原因 `rollback`），重新发出部署检查（新键）。
- **撤销合并**（`revert`）：任务退回 `waiting-merges`，待验收撤回（原因 `revert`）；还在等、没人再需要的检查记为 `superseded`。
- **漂移**（`deploy` 把环境推离所需修订）：待验收撤回（原因 `drift`），重新发出部署检查。调度器不猜「更新的修订大概包含它」。
- 被撤回的验收仍在 `actions` 和 `audit` 里，`revoked` 列出是谁、哪一条事件、什么时候撤回的。

## 集成边界：宿主要保证什么

1. **流是有序的**。乱序事件被拒绝后状态不变，宿主补发即可；但顺序号一旦被后来的事件越过，补发也会被拒（倒退）。
2. **每个事件有唯一 `id` 和整数 `seq`**。`seq` 不要求连续：缺口只在 `gaps` 里提示，不算错误。
3. **`deploy` 只在部署成功后发出，且 `sha` 与 `merge` 是同一修订空间**（合并提交的 sha，不是构建号）。
   公开仓库 A 的三次真实部署记录最终状态全部是 `failure`（`in_progress` 后 13–15 秒失败）：把「部署记录已创建」当成 `deploy` 事件，验收就会在失败的部署上被派发。
4. **只认精确相等**。调度器看不出祖先关系：更新的修订即使包含所需变更，也算没到位。要在共享环境里验收，就得固定部署所需修订，或接受它一直在等。
5. **同仓多个所需 PR**：只校验最后合并的那个修订，它是否包含前面的由宿主保证；报告在该任务的 `assumptions` 里写明。
6. **回滚和撤销只引用流里见过的事件**。引用缺失事件是 `missing-reference`，宿主应当补事件或改用别的键。
7. **一个任务 id 只绑定一次**。内容相同的重复绑定是无操作；改负责人、环境或所需 PR 会被拒（`conflict`），请换任务 id。
8. **动作由宿主执行和去重**。本实验不知道验收做完了没有：验收一直 `pending`，直到被撤回。

## 夹具与失败反例

每个夹具自带手写的 `expect`（不是从运行结果抄的），`replay.py` 逐字段核对。

| 夹具 | 来源 | 是什么 |
|---|---|---|
| `synthetic-two-repo.json` | 合成 | 两仓各一个 PR 的完整链；第二个任务要同仓两个 PR 加另一个仓的一个 PR |
| `real-two-repo.json` | 36 条真实 + 3 条标注 | 两个公开仓库某一天的合并记录（脱敏），加标注的绑定和两次部署，跑到验收 |
| `real-two-repo-as-recorded.json` | 36 条真实 + 1 条标注 | 同一批真实记录，只标绑定：记录里没有部署，链路停在两次部署检查上 |
| `counter-out-of-order.json` | 合成 | 顺序号倒退、时间戳倒退各一条；那条迟到的合并正是任务所需的 PR |
| `counter-rollback.json` | 合成 | 部署回滚撤回待验收、合并被撤销退回等待；同一部署再回滚一次被拒 |
| `counter-missing-event.json` | 合成 | 回滚和撤销指向流里没有的事件；部署到了但合并事件缺失，不派验收 |
| `counter-duplicate.json` | 合成 | 同一事件重投递、别的事件占用顺序号、id 复用；事实换 id 重述不重复派发 |
| `counter-drift.json` | 合成 | 环境被后来的部署推走，待验收撤回，重新检查 |

**真实样本的来源与脱敏**：`real-*` 的 36 条合并事件取自两个公开仓库同一天的公开 API 记录（PR 号、合并时间、合并提交）。
仓库名、PR 号、修订、绝对时间全部替换：名字换别名，PR 号加每仓固定偏移，修订换成 `sha256("rec01/" + 合并提交)` 前 40 位，时间整体平移到 `2026-01-05`。
事件之间的间隔、PR 号之间的间距、以及「PR 号顺序不等于合并时间顺序」都是真实的；绑定和部署是人工标注，夹具里逐条标了 `origin`。
变换脚本就是 [`desensitize.py`](desensitize.py)，原始记录不进仓库。样本里没有任何私有数据：标题、作者、链接都不取。

## 只读与固定时钟

- 折叠过程不打开任何文件、不调用 `os.open`（测试里把两者都换成会报错的桩）；源码只导入 `argparse hashlib json re sys datetime`。
- 命令行只写标准输出：在临时目录里放一个假的 `harness` 和一个 scratch `HARNESS_HOME`，运行前后目录树逐文件一致，假 `harness` 没被调用。
- 不读墙上时钟：`open_for`（动作已等了多久）按 `--now` 或最后一条被接受事件的时间算；同一输入两次运行逐字节相同。

## 复现

```sh
cd experiments/rec-01
python3 -B tests/test_rec01.py          # 33 个测试，逐个打印 ok - <名字>
python3 -B replay.py                    # 8 个夹具对着各自写好的期望；与 results/replay.json 不一致即失败
sh replay.sh                            # 两者一起，最后一行 rec01-replay-ok … 可断言
python3 -B resume.py replay fixtures/counter-rollback.json --text   # 人读的一页
cd ../.. && cargo test --test rec_01    # 接入 make verify
```

重新生成真实样本（原始记录只放在仓库外）：

```sh
gh api "repos/<owner>/<repo>/pulls?state=closed&per_page=100" --paginate \
  --jq '.[] | select(.merged_at != null) | {repo: "<repo>", pr: .number, sha: .merge_commit_sha, at: .merged_at}'
python3 -B desensitize.py RAW.json > fixtures/real-two-repo.json
```

记录证据用 `harness prove --label rec01 -- sh experiments/rec-01/replay.sh`（在临时 `HARNESS_HOME` 下）。

## 未做（按 #419 第一阶段范围外）

- **没有接入任何真实的部署或合并来源**：事件由宿主传入；本实验不轮询 GitHub、不读部署系统。
- **没有第二阶段**（#418 的跨任务资源分配），没有实时通知，没有自动执行动作。
- **没有改产品代码**：`rust/command-line.txt` 与 `harness` 行为未动；`make verify` 只多跑 `rust/tests/rec_01.rs`。
- **验收是否完成不在模型里**：没有「验收完成」事件，验收保持 `pending` 直到被撤回；宿主侧的去重与执行不在本实验。
- **真实样本只有一天的合并记录**，且记录里没有成功部署；成功部署到验收这一段在真实样本里是标注的，合成夹具才完整跑通。

## 交付物

| 文件 | 内容 |
|---|---|
| [`resume.py`](resume.py) | 纯折叠 `decide(events, now=None)` + 命令行 `replay`（只读） |
| [`replay.py`](replay.py) | 夹具回放：逐字段核对 `expect`，与 `results/replay.json` 比对 |
| [`replay.sh`](replay.sh) | 测试 + 夹具，最后一行可断言 |
| [`desensitize.py`](desensitize.py) | 真实记录 → 脱敏夹具的完整变换 |
| [`tests/test_rec01.py`](tests/test_rec01.py) | 33 个测试 |
| [`fixtures/`](fixtures/) | 8 个夹具：合成、真实脱敏、5 个失败反例 |
| [`results/replay.json`](results/replay.json) | 8 个夹具的完整报告（可与下次运行逐字节比对） |
| [`../../rust/tests/rec_01.rs`](../../rust/tests/rec_01.rs) | 接入 `make verify` |
