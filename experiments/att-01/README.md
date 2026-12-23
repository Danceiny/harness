# ATT-01 · 人类注意力调度：只进只读队列的待决事项（issue #155）

**结论：只把必须由人决定的事项送进一个只读队列。** 队列把授权请求、阻塞/停顿/暂停的任务、失败的验收项汇总成一条条待决事项，
逐项显示决策人、截止时间、延误损失、建议和证据，并按「正在发生的损害优先 → 最早截止时间 → 不可逆优先」排序。
20 条事件回放（含重复、已解决、自动重试和紧急项）确认：重复提醒合并、授权作用域彼此独立、紧急项不漏；
提醒回执 `notified` 持久化在一个小状态文件里，**重启后不会重复提醒，也不丢待决项**；同一事项只有新版本才替换并重新提醒。
接入层只调用 `harness` 的只读命令读取真实数据，读取前后 scratch `HARNESS_HOME` 逐文件字节一致；
**不发通知、不自动审批、不设强制门禁**。

所有数据均为合成样本或临时 scratch 目录；不接常驻服务、不调用模型、不花钱、不触碰真实 `~/.harness`。

## 队列做什么

- **只收必须由人决定的事项**：等待人工批准的授权请求（`approval`）、阻塞/停顿/暂停的任务（`blocker`）、
  失败的验收项（`verification`）。自动重试（`auto_retry`）永远不产生待决项。
- **排序**：正在发生的损害（`active_harm=true`）排最前；其次最早 `deadline`；再其次不可逆（`reversible=false`）优先；
  最后按 `(task, kind, scope, request)` 稳定排序。
- **逐项显示**：决策人（`owner`）、截止时间（`deadline`）、延误损失（`delay_cost`）、建议（`recommendation`）、
  证据（`evidence`）、是否需要提醒（`reminder_due`）。
- **去重**：同一 `(task, kind, scope, request)` 的重复 `needs_human` 只保留最新版本；
  同一请求的不同 `scope` / `scope` 组合保持独立（例如 `publish/api#…` 与 `publish/web#…`）。

## 事件格式

事件是 JSON 对象；`ingest`/`replay` 接受 JSON 数组、单个对象或 JSON Lines。必填字段如下：

| 字段 | 类型 | 说明 |
|---|---|---|
| `task` | string | 任务 ID（没有关联任务时为 `""`） |
| `kind` | string | `approval` / `blocker` / `verification`（也可自定义） |
| `scope` | string | 作用域；授权请求用 `scenario/scope`，保证不同作用域独立 |
| `request` | string | 请求/事项 ID；同一 `(task, kind, scope)` 下区分不同事项 |
| `revision` | int | 版本；同一 `(task, kind, scope, request)` 只有更大的 `revision` 才替换 |
| `action` | string | `needs_human` / `notified` / `resolved` / `auto_retry` |
| `active_harm` | bool | 损害是否正在发生（排序第一关键字） |
| `deadline` | string 或 null | RFC3339 UTC，或可比较的标量；null 排最后 |
| `reversible` | bool | 是否可逆；同优先级时 `false`（不可逆）优先 |
| `owner` | string | 决策人 |
| `delay_cost` | string | 延误损失：不决定的代价 |
| `recommendation` | string | 建议动作 |
| `evidence` | string | 证据（请求 ID、任务 ID、证据 ID 等） |

`needs_human` 事件外加的可选字段：`source`（`harness` 表示来自只读接入层）、`stream`（`auth`/`tasks`/`dod`）、
`fingerprint`（接入层对观察到的事实的摘要，见下文「状态文件与重启规则」）。

示例事件：

```json
{
  "task": "T-att01-demo-20261223-fix-the-broken-quote-version",
  "kind": "approval",
  "scope": "publish/api#e3127d0cde",
  "request": "R-20261223-fb110f",
  "revision": 1,
  "action": "needs_human",
  "active_harm": false,
  "deadline": "2026-12-23T14:39:35Z",
  "reversible": false,
  "owner": "human",
  "delay_cost": "approval pending since 2026-12-23T12:39:47Z: push the corrected quote to the customer API",
  "recommendation": "approve or deny R-20261223-fb110f as the human (harness auth show R-20261223-fb110f shows the request; harness auth approve R-20261223-fb110f / harness auth deny R-20261223-fb110f)",
  "evidence": "R-20261223-fb110f — push the corrected quote to the customer API (task T-att01-demo-20261223-fix-the-broken-quote-version)",
  "source": "harness",
  "stream": "auth",
  "fingerprint": "…"
}
```

`python3 -B decisions.py`（旧 stdin 模式）和 `python3 -B decisions.py replay [FILE]` 都只做纯回放：读有序事件，
输出 `snapshot(events)` 的 JSON，不写任何文件。

## 状态文件与重启规则

- 状态文件是 JSON，`schema` 为 `harness.att01.state/v1`，记录 `applied`（已应用事件数）、`pending`（待决项）和
  `notified`（已发送提醒回执的 `(task, kind, scope, request, revision)` 列表）。
  默认路径 `$HARNESS_HOME/att-01-state/state.json`，可用 `--state PATH` 指定；测试与实验使用临时目录。
- 规则：
  - `notified` 回执只抑制**完全匹配**的 `(task, kind, scope, request, revision)` 的 `reminder_due`；新 `revision` 会重新提醒。
  - `resolved` 只在 `revision` 相同时移除待决项；迟到的旧版本 `resolved` 不会移除新版本。
  - 同一事项出现更新的 `revision` 时替换并重新提醒。
  - 重启（新解释器进程）加载同一状态文件：已提醒的不再提醒，待决项不丢失；把完整有序日志重新应用到状态文件，队列不变。
  - 接入层事件带 `fingerprint`（观察到的事实摘要）：事实未变时保持 `revision`（提醒过就不再提醒）；
    事实变化时 `revision` 加 1（替换并重新提醒）；被提醒过的事项若先解决又从只读源重新出现，`revision` 取已提醒版本之上的下一个值。
- 写入只发生在状态文件路径（原子替换）；`show` 只读；除 `ingest` 外不带 `--state` 的命令都不写状态文件。

## 只读接入层

`sources.py` 的 `read_harness_events(binary, cwd, harness_home, now, home=None)` 用真实 `harness` 二进制
（`HARNESS_BIN` 或仓库下的 `target/debug/harness`）在临时 `HOME` 与 scratch `HARNESS_HOME` 下只读运行：

| 调用的只读命令 | 映射为 | 字段来源 |
|---|---|---|
| `harness auth list`、`harness auth show <id>` | `kind=approval` | `scope=scenario/scope`（不同作用域独立）、`request=请求 ID`、`owner=human`、`deadline`=请求关联任务的截止时间、`delay_cost`=何时开始等待+`what`、`recommendation`=由人 `harness auth approve`/`harness auth deny`、`evidence=请求 ID + what (+任务)`；`auth show` 退出码 0（已批准）或 4（拒绝/消失）的不再算待决 |
| `harness task list --json` | `kind=blocker`（`blocked`/`stalled`/`paused`） | `scope`=状态、`request=任务 ID`、`owner=human`、`deadline`=任务截止时间、`delay_cost`=状态+`blocked.reason`/`need`（或暂停/停顿原因）、`recommendation=blocked.recommend`、`evidence=任务 ID (+`blocked.tried`/`why_human`/`since`)` |
| `harness dod check --json --no-run -t <task>` | `kind=verification`（仅 `status=fail` 的验收项） | `scope`=验收项 ID、`request=任务:验收项`、`owner=human`、`deadline`=任务截止时间、`delay_cost`=失败的验收项文本、`recommendation=detail`、`evidence=任务 + DoD 项 (+evidence 字段 + 最近证据 ID)`；通用项 `approvals` 与授权请求重复，跳过 |
| `harness evidence list -t <task>` | 只用于给 `verification` 补最近证据 ID | — |

- **`active_harm` 规则（简单且固定）**：仅当数据说损害正在发生才为 `true`——任务 `severity` 为 `incident`，
  或阻塞原因文本含 `already happening`。默认 `false`。
- **为什么 `dod check` 跑在 `HARNESS_HOME` 的私有副本上**：当前 main 上 `harness dod check --no-run` 会写
  `dod-last.json` 并向 journal 追加一行（默认模式的 `harness brief` 也会写 `dod-last.json`）。
  为了让接入层对真实 `HARNESS_HOME` 零写入，适配器把 `HARNESS_HOME` 复制到临时目录后在那里运行 `dod check`，
  结束后删除副本；`harness brief` 不被调用。`auth list`/`auth show`/`task list --json`/`evidence list` 在真实
  scratch home 上直接运行，读取前后逐文件比对 sha256 与 mtime 完全一致。
- **绝不调用会写的命令**：不会调用 `harness task new`、`harness task edit`、`harness task block`，不会调用
  `harness auth approve`、`harness auth deny`、`harness auth request`，不会调用 `harness inbox triage`，
  也不会调用不带 `--no-run` 的 `harness dod check`。假二进制测试断言了实际调用序列只包含上述只读命令。
- **失败开放**：命令缺失、退出码异常或输出不可解析时，在 `problems` 里报告原因，绝不凭空造出待决事项；
  某个读取流失败时，下一次轮询也不会用空结果去 `resolved` 该流上的旧事项。
- **不发通知、不审批、不设门禁**：适配器只产生事件；是否提醒由队列的 `reminder_due` 表示，本实验不发送任何通知。

## 运行

```sh
# 旧的原型命令仍然可用
cd experiments/att-01
python3 -B test_decisions.py | python3 -B decisions.py
python3 -B -m unittest -v

# 新测试（23 项：契约、持久化重启、适配器纯函数/假二进制、真实二进制只读证明）
HARNESS_BIN="$PWD/../../target/debug/harness" python3 -B tests/test_att01.py

# 接入 make verify 的 Rust 测试
cd ../..
cargo test --test att_01
```

队列 CLI（都在 `experiments/att-01/` 下运行）：

```sh
# 读只读源并持久化状态（只在 --state 指定的状态文件里写入）
python3 -B decisions.py ingest --from-harness --state /tmp/att01-state/state.json \
  --cwd <项目目录> --harness-home <scratch HARNESS_HOME> --now 2026-12-23T16:10:00Z

# 只读查看队列（人读文本；加 --json 输出 JSON）
python3 -B decisions.py show --state /tmp/att01-state/state.json
python3 -B decisions.py show --state /tmp/att01-state/state.json --json

# 写入提醒回执（例如一批 notified 事件）
python3 -B decisions.py ingest --state /tmp/att01-state/state.json < receipts.json
```

真实二进制的只读证明测试在临时 `HOME` 与 `HARNESS_HOME` 中依次运行 `harness setup`、
`harness init --id att01-demo --verify true`、`harness task new "..." --due 2h --dod "..."`、
`harness task block --reason ... --need ... --recommend ...`、`harness auth request publish --what "..." --scope api`
（退出码 3，留下一个待决请求），然后：

1. 记录 scratch `HARNESS_HOME` 与项目目录每个文件的相对路径、sha256、大小与 mtime；
2. 运行只读接入层，断言前后逐文件完全一致、`problems` 为空；
3. 断言事件里包含待决授权（`approval`，`scope` 为 `publish/api#…`）与阻塞任务（`blocker`）；
4. 通过 CLI `ingest` 写入状态文件、`show` 在另一个进程读出，断言每项都有 `owner`/`deadline`/`delay_cost`/
   `recommendation`/`evidence`/`reminder_due`，且排序正确；
5. 在另一个进程写入 `notified` 回执后再次轮询真实二进制：不再重复提醒、待决项不丢；
6. 在 scratch `engineer.toml` 的 `[auth] channels` 里登记测试通道后用 `HARNESS_HUMAN_CHANNEL` 运行
   `harness auth approve`，断言该请求不再以待决状态出现，队列在下一次轮询时把它解决掉。

## 未做（按 #155 范围外）

- **未接入实时通知与聊天桥**：不发送任何提醒、消息或桌面通知；`reminder_due` 只是队列输出字段。
- **未做任何自动审批、自动解除阻塞或自动执行建议**：所有决定仍由人做出。
- **未引入强制门禁**：`make verify` 只运行本目录测试，产品 CLI 与行为、`rust/command-line.txt` 均未改动。
- **未接入真实 `~/.harness` 作为默认扫描目标**：只读适配器要求显式传入 scratch `HARNESS_HOME`；
  默认状态路径在 `$HARNESS_HOME/att-01-state/` 下，测试使用临时目录。
- **产品侧观察**：当前 main 上 `harness dod check --no-run` 与默认 `harness brief` 会写 `dod-last.json`（`dod check` 还会写 journal）。
  本实验用私有副本绕开，不修改产品；是否让 `--no-run` 真正零写入留给产品决定。
- **跨分支集成（错版本→单次人工提醒→重启去重→旧报价不得解除→新报价复验通过后解除）**：由后续独立 worker 在 IDV 分支完成后补齐；
  本分支不改 `experiments/idv`。

## 交付物

| 文件 | 内容 |
|---|---|
| [`decisions.py`](decisions.py) | 纯 `snapshot(events)` 契约（保持不变）+ 持久化状态 `harness.att01.state/v1` + CLI `replay`/`ingest`/`show` |
| [`sources.py`](sources.py) | 只读接入层：解析/映射纯函数 + 真实 `harness` 只读命令运行器（`dod check` 跑在私有副本上） |
| [`test_decisions.py`](test_decisions.py) | 原型 2 个公开回归测试（保持不变） |
| [`tests/test_att01.py`](tests/test_att01.py) | 23 个测试：20 条事件回放、持久化重启、新版本替换与重新提醒、`notified` 精确匹配、适配器映射、真实二进制只读证明 |
| [`../../rust/tests/att_01.rs`](../../rust/tests/att_01.rs) | 接入 `make verify`：运行 `tests/test_att01.py` 与旧的 `test_decisions.py` 管道，断言摘要与测试名 |
