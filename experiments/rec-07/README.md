# REC-07 · 认领是有期限的声明：版本化事件流、判定器与真实历史回放（issue #427）

**结论：认领不是锁，是「我到 X 时刻为止在做这件事」的声明；按宿主顺序回读，结构化认领在
自己的 `timeout` 之前有效，过期后进入有界核查，核查结束即可由更高代次的认领接手；旧执行者
带着旧代次回来，一切动作都被拒写。** 参考实现是一个纯函数判定器（`claim_lease.py`，标准库
Python），同一事件流与同一 `now` 在任何机器上输出逐字节相同。

真实历史（本仓 84 个工作项、111 条认领评论，脱敏）回放的结论：

- **现有做法在协议下全部「证据不全」**：111 条认领里 0 条写明执行者 id、代次或到期时间，
  只有 42 条写了运行实例（dispatch）。全部认领评论出自**同一个 GitHub 账号**，账号无法区分
  执行者——这正是 issue 要求「禁止依赖共享账号识别人」的实证。
- **3 次「什么都没落地」的重启被规范事件流当场推翻**（#18、#28、#35）：评论说「分支、PR、
  worker 均不存在」，而同一分支上的 PR 在那一刻已经合并（#55、#56/#58）或正开着（#54）。
  协议会拒绝这三次重启：它们没有点名要接续的 PR。
- **「评论说 worker 没了」不等于核查**：只读评论时，16 次真实重新认领里 6 次要等有界核查
  （≤2 小时）才生效；把「worker 已不存在」标注为宿主核查后，只有 1 次（#41，距上次认领 2.7
  小时）从等 2 小时变成立即生效——其余 5 次等的是前一条重新认领留下的核查窗口，核查指向的
  是更早的那个 worker。
- **11 次并发竞领**（同一工作项几分钟内被认领两次）在协议下全部要等 2 小时核查，没有一次
  能直接抢单；**5 个工作项**在几分钟内被重复重新认领两次，按服务端顺序先到者先得。
- **2 个工作项**（#235、#271）的分支上已有实现但没开 PR，协议看不到它——宿主必须把工作
  产物登记成事件，否则「需接续」无从触发。

没有改动任何产品命令；`cargo test --test rec_07` 把本实验接进 `make verify`。

## 怎样算输（先于运行写定）

`protocol.json` 在第一次运行前写定，sha256 记在 `results/decision.json`，由
`test_protocol_is_frozen_and_hashed` 校验。判定顺序、四个时长、集成边界都在里面；判定器只按
它读，不读时钟、环境、网络。

| issue #427 验收项 | 落地 | 自动测试 |
|---|---|---|
| 解析结构化认领、续租和释放；普通留言只触发有限核查，不授予永久所有权 | `claim_lease.py` 的 `Ledger`；`note` 只调用 `_ask` | `a_comment_never_grants_ownership`、`a_plain_comment_starts_a_bounded_check`、`the_holder_answers_the_check` |
| 区分有效、失联待核查、已过期可重新竞领、已有 PR 需接续、证据不全 | [状态表](#状态表) | `test_every_state_is_reached` |
| 长任务可续租，不能因没有评论直接抢单 | `renew` 保持代次、延长到期；有效租约不被留言或竞争认领缩短 | `silence_is_not_absence`、`a_competing_claim_does_not_disturb_a_valid_lease`、`renew_extends_the_lease` |
| 按服务端顺序回读竞争认领，首个有效者胜出 | 事件按 `(seq, at, key)` 排序，与传入顺序无关 | `test_the_first_valid_claim_wins_whatever_order_it_arrives_in`、`waiting_claims_are_settled_in_server_order` |
| 旧执行者恢复后必须核对租约代次，过期或换人禁止继续写 | `resume_check` | `an_old_instance_that_wakes_up_is_refused`、`test_the_old_executor_is_refused_for_every_reason` |
| 宿主对外部写操作负责原子校验 | [集成边界](#集成边界) | `test_a_comment_is_not_a_lock`、`test_the_judge_cannot_tell_a_forged_record` |
| 用真实历史做只读回放，合成并发、续租、过期、延迟恢复反例 | `history/`、`history_adapter.py`、`synthetic.py` | `RealHistoryTests` 全部 |
| 一个工作项一个规范共享事件流；issue 评论、PR 评论、共享文件、本地镜像同一版本化格式 | `comment_events`、`read_jsonl`；副本按 `event_id` 或内容归一 | `test_four_carriers_give_one_answer`、`copies_of_an_event_are_one_event`、`a_mirror_event_is_not_on_the_stream` |
| 禁止依赖进程 ID、机器路径或共享 GitHub 账号识别人 | 只读 `executor` 与 `run`；pid 形、路径形、账号形 id 被拒 | `test_a_pid_a_path_and_an_account_are_not_identities`、`a_process_id_a_path_and_an_account_are_not_identities` |
| 重启后从共享记录识别同一执行者；区分自己旧实例、他人、匿名、无主 | `identify` | `test_identify_tells_an_old_instance_from_a_new_one` |
| 匿名不永久阻塞，过期可再竞争；新实例不能直接继承写入权限 | 不完整认领最多持有 `incomplete_ttl`；新 run 不能 renew 或 claim | `an_anonymous_claim_does_not_block_forever`、`an_anonymous_claim_lapses`、`a_new_instance_does_not_inherit` |
| 每次续租、释放、交接均引用前代 | `generation` 字段；不匹配即拒 | `only_the_holder_renews`、`handoff_moves_the_claim`、`release_gives_the_item_back` |
| 独立干净环境对同一历史得出相同结果 | 纯函数 + 固定 `now`；另进程、另目录、另哈希种子复算 | `test_a_clean_environment_gives_the_same_bytes`、`test_the_real_replay_is_deterministic` |
| 验证并发、失联、超时、旧实例复活、PR 占用、信息不全 | 46 个反例（[反例与回放](#反例与回放)） | `test_every_counterexample_holds` |
| 评论只能协作仲裁，强一致写入需宿主校验代次；禁止把评论当原子锁 | [集成边界](#集成边界) | `test_a_comment_is_not_a_lock` |
| 可重复测试；失败反例与集成边界；无私有数据进公开仓库 | `replay.sh` 一条命令；`test_the_history_is_desensitized` | `test_the_committed_results_are_what_a_fresh_run_writes` |

## 协议

**一个工作项一个规范事件流**。每条记录是同一份 JSON，载体（issue 评论、PR 评论、共享文件、
本地镜像）只是把它送到哪里；`source` 说明副本从哪来，不参与含义。副本按 `event_id` 归一，
没有 `event_id` 的副本按内容归一。**顺序由宿主决定**：`seq`（事件在流里的位置）→ `at`（宿主
时钟）→ 记录自身的 key。宿主没给位置的记录（缺 `work_item`、`seq` 或 `at`）不在流里，不生效；
`at` 晚于 `now` 的记录还没发生，不读。

| 字段 | 谁填 | 含义 |
|---|---|---|
| `schema` | 发布者 | `harness.claim-lease/v1`；不认识的版本按证据不全处理 |
| `kind` | 发布者 | `claim` / `renew` / `release` / `handoff` / `note` / `pr` / `check` |
| `work_item` `seq` `at` `source` | 宿主 | 工作项、位置、服务端时刻、载体 |
| `executor` | 发布者 | 稳定执行者 id，不透明 |
| `run` | 发布者 | 一次运行实例 id，由宿主铸造，不透明 |
| `generation` | 发布者 | `claim`：它建立的代次；`renew`/`release`/`handoff`：它作用的前代 |
| `new_generation` `to_executor` `to_run` | 发布者 | 仅 `handoff`：新代次与接手者 |
| `timeout` | 发布者 | 到期时刻（带时区的绝对时刻），持有者自己承诺的归期 |
| `pr` | 发布者 | `claim`：它接续/跟随的 PR；`pr` 事件：PR 编号 |
| `action` / `result` / `authority` | 发布者 | `pr` 的 `opened`/`closed`/`merged`；`check` 的 `gone`/`alive` 与 `host`/`comment` |
| `event_id` | 发布者（可选） | 跨载体去重用 |

`release` 不建立新租约，所以不带 `timeout`；`note`、`pr`、`check` 不是租约事件，不带代次。
`renew`、`release`、`handoff` 都要引用自己持有的代次，对不上就拒。

评论里的写法：正文照常写，结构化记录放在 `harness.claim-lease` 围栏（三个反引号加
`harness.claim-lease`）里；围栏外的正文是一条 `note`。声明给别的 `work_item` 的围栏会被丢弃。

```json
{"schema": "harness.claim-lease/v1", "kind": "claim", "executor": "exec-luyuan",
 "run": "run-20261226-1540", "generation": 3, "timeout": "2026-12-27T15:40:00Z"}
```

**身份**只来自 `executor` 与 `run`，别的字段都不能让两条记录变成同一个执行者。参考实现拒绝
纯数字（pid 形）、含 `/` 或以 `~`/`.` 开头（路径形）、含 `@`（账号形）的 id，这样的认领按证据
不全处理。

## 状态表

| 状态 | 何时 | 谁能写 | 别人能做什么 | 何时结束 |
|---|---|---|---|---|
| `open` 无主 | 从没被认领，或持有者 `release` | 无人 | 发结构化认领，先到先得 | 认领到达 |
| `valid` 有效 | 完整认领，`now` 在 `timeout` 之前 | 持有者（`executor`+`run`+`generation` 全中） | 留言、竞争认领都不改变它；竞争认领记为 `lost_race` | 到 `timeout` |
| `missing` 失联待核查 | `timeout` 已过，有界核查未结束 | 无人（持有者须先 `renew`） | 留言或竞争认领开启 2 小时核查窗口；**不能认领** | 窗口到点，或持有者 `renew` |
| `expired` 已过期可重新竞领 | 核查结束：到期后 24 小时无人问，或有人问后 2 小时 | 无人 | 结构化认领（代次高于 counter）；已有 open/merged PR 时须在 `pr` 点名 | 认领到达 |
| `hijack_pr` 已有 PR 需接续 | 没有有效认领，且有 open PR | 无人 | 只能接续：认领必须写 `pr`；旧 PR 的生产者被拒写 | 认领到达或 PR 关闭 |
| `incomplete` 证据不全 | 缺 `executor`/`run`/`generation`/`timeout`、身份不合法、版本不认识 | 无人（宿主无法校验代次） | 任何留言或竞争认领**立即**开启 2 小时核查；没人问则最多持有 8 小时 | 核查到点（转 `expired`）或补齐重报 |

`missing` 的持有者仍可 `renew`（带自己的代次）；`incomplete` 的持有者无法 `renew`——没有代次
可引用——所以任何一次追问都会让它在 2 小时后让位。有效租约期间的问询只被记下，不缩短租约，
也不在到期时预先开启核查。判定器对「没点名 PR」的认领只在它**写下时已存在**的 PR 上要求点名；
之后才开的 PR 会被报告，留给下一个持有者接续。

### 旧执行者恢复

`resume_check(report, executor, run, generation)` 给出裁决，宿主照它执行：

| 裁决 | 何时 | 必须改为 |
|---|---|---|
| `write_allowed` | 自己就是持有者、代次相符、`valid` | — |
| `generation_mismatch` | 是持有者但代次不符 | 核对当前代次 |
| `lease_past_due` | 自己是持有者但已 `missing` | 在核查结束前 `renew` |
| `superseded` | 已换人（自己的代次低于持有者） | 停止写入；请求交接，或等租约失效后重新竞领 |
| `held_by_other` | 别人有效持有 | 请求交接，或等租约失效 |
| `superseded_by_own_newer_run` | 自己的新实例已接手 | 停止写入 |
| `new_instance_cannot_inherit` | 同一执行者的新 run 面对旧 run 的有效租约 | 从旧 run 显式 `handoff` 给自己，或等可竞领时再认领 |
| `lease_ended` | 租约已失效且无人持有 | 用更高代次重新认领 |
| `never_held` / `evidence_incomplete` | 从未持有 / 证据不全 | 先认领 / 补齐重报 |

### 重启识别

`identify(report, executor, run)` 从共享记录回答「现在是谁的、和我什么关系」：`self_current`
（我自己在做）、`self_old_instance`（我的旧实例曾持有、现在已被我自己或别人接走）、
`self_new_instance`（我刚起来，租约还在我自己的旧实例名下）、`other`、`anonymous`
（持有者没有可用的执行者 id）、`unowned`（无主）。关系只说身份；只有在 `valid` 且
`self_current` 时才 `may_write`——点名了自己但缺代次或到期时间的持有者仍是持有者，仍不能写。

## 集成边界

判定器给裁决，不做强制。以下由宿主保证（`protocol.json` 的 `integration_boundaries`）：

1. **评论只能协作仲裁，不是原子锁。** 两条评论可以同时写下，谁先到都不证明什么；宿主给位置。
2. **强一致写入由宿主校验代次**：推分支、改 PR、写共享文件之前，宿主原子地比对代次与持有者
   再写。判定器说谁能写，宿主让它成立。
3. **校验与写入是宿主侧一步**，中间不能插别的动作。
4. **宿主认证执行者、铸造 run id。** 判定器无法分辨伪造的记录：谁写出带持有者字段的
   `handoff`，在它看来就是持有者。
5. **`check` 只有 `authority: host` 才算数**；评论里的「worker 没了」只是评论。判定器信任宿主
   记录，但当流里还有该 run 的 open/merged PR 时会告警。
6. **宿主把工作产物登记成事件**。有提交没开 PR 的分支对协议不可见。
7. **宿主放置每条记录**：`work_item`、`seq`、`at` 是它的顺序和时钟，不是认领者的。
8. **四个时长是协议的一部分**；改了就是另一段历史，宿主要在记录里说明。

## 反例与回放

46 个合成反例在 `synthetic.py`（固定时钟，起点 2026-12-01T00:00:00Z），逐条的期望写在与
事件同处的地方，失败即 `results/scenarios.json` 里 `ok: false`：

| 主题 | 反例 |
|---|---|
| 并发竞领 | `first_valid_claim_wins_a_race`、`a_competing_claim_does_not_disturb_a_valid_lease`、`waiting_claims_are_settled_in_server_order`、`a_stale_waiting_claim_is_skipped`、`a_claim_below_the_counter_is_stale` |
| 续租 | `renew_extends_the_lease`、`the_holder_answers_the_check`、`only_the_holder_renews`、`a_renewal_without_a_timeout_is_refused`、`a_timeout_is_capped` |
| 失联与超时 | `past_due_is_missing_then_expired`、`a_plain_comment_starts_a_bounded_check`、`a_comment_never_grants_ownership`、`silence_is_not_absence` |
| 延迟恢复与旧实例复活 | `delayed_recovery_inside_the_window`、`delayed_recovery_after_the_window`、`an_old_instance_that_wakes_up_is_refused` |
| 重启与交接 | `a_new_instance_does_not_inherit`、`handoff_moves_the_claim`、`a_handoff_needs_a_target_and_a_new_generation`、`a_handoff_after_the_claim_lapsed_is_refused`、`release_gives_the_item_back`、`a_release_while_past_due_still_counts` |
| PR 占用 | `an_open_pull_request_must_be_continued`、`a_merged_pull_request_must_be_acknowledged`、`one_executor_follows_its_own_pull_request`、`a_pull_request_by_somebody_else_does_not_move_a_valid_lease`、`a_closed_pull_request_needs_no_acknowledgement` |
| 信息不全 | `an_anonymous_claim_does_not_block_forever`、`an_anonymous_claim_lapses`、`a_claim_without_a_generation_is_incomplete`、`a_claim_without_a_timeout_is_incomplete`、`a_claim_whose_timeout_has_passed_is_incomplete`、`an_unknown_schema_version_is_incomplete`、`a_process_id_a_path_and_an_account_are_not_identities`、`a_mirror_event_is_not_on_the_stream`、`an_unknown_kind_is_ignored` |
| 宿主核查 | `the_hosts_check_ends_a_hold`、`a_check_in_a_comment_decides_nothing`、`a_check_that_the_holder_is_alive_closes_the_probe`、`a_check_aimed_at_another_run_changes_nothing` |
| 跨宿主与确定性 | `copies_of_an_event_are_one_event`、`copies_that_disagree_are_reported`、`the_future_is_not_visible`、`open_item_is_unowned`、`a_valid_claim_holds` |

### 真实历史（`results/real-replay.json`）

观察时刻固定为 `2026-12-26T16:00:00Z`。同一段历史读两遍：`comments_only`（只读评论，评论里
的「worker 已不存在」只是评论）与 `host_checks`（人工标注：这些句子来自评论之外的查证，按
宿主核查处理）。

| 16 次重新认领 | `comments_only` | `host_checks` |
|---|---|---|
| 立即生效 | 7 | 8 |
| 等有界核查后生效（≤2 小时） | 6 | 5 |
| 被拒（未点名要接续的 PR） | 3 | 3 |

11 次并发竞领在两种读法下都要等满 2 小时核查才生效。

- **被流推翻的「不存在」**：`#18`（PR #55 已合并）、`#28`（PR #56、#58 已合并）、`#35`（PR #54
  正开着）。三次重启在两种读法下都被拒（`merged_pr_not_acknowledged`）；`#18` 当场被拒，
  `#28`、`#35` 等到核查结束才被拒。
- **只靠宿主核查才立即生效的**：`#41`，距上次认领 2.74 小时。其余 12 次生效的重新认领里，7 次
  距上次认领 8.6–11.4 小时，早已超过 8 小时的不完整持有上限；5 次等的是前一条重新认领留下的
  2 小时核查。
- **几分钟内重复重新认领**：`#233`（1 分钟）、`#234`（2.2）、`#235`（7.2）、`#266`（3.5）、
  `#271`（5.7）；第一条立即生效，第二条等 2 小时。
- **分支有实现、没开 PR**：`#235`、`#271`。
- **观察时刻快照**：77 个工作项 `expired`；`#327` 因 PR #403 仍开着而是 `hijack_pr`；`#419`、
  `#420`、`#421`、`#427`、`#433`、`#435` 六条 15:50 的认领是 `incomplete`（含本实验自己的
  那条）。没有任何一条真实认领是 `valid`，也没有任何执行者被允许写。

### 真实、标注与合成

| 部分 | 性质 |
|---|---|
| `history/comments.jsonl`、`history/pulls.jsonl` | **真实**：一个公开仓库的评论与 PR，去掉账号名、dispatch id 换成假名、正文截到 400 字符；只读，不改写 |
| `history/annotations.json` | **人工标注**：读这些记录的人写下的事实（每个工作项几条认领、哪条是重新认领、是否点名 run、关联哪些 PR）；判定器不读它，测试拿它校对适配器 |
| `host_checks` 模式 | **人工标注**：把「worker 已不存在」的句子当作宿主核查；记录本身不说明谁查过 |
| `synthetic.py` | **合成**：反例，不进真实历史 |

## 复现

```sh
sh experiments/rec-07/replay.sh
```

末行可断言：

```text
rec07-replay-ok tests=51/51 scenarios=46/46 real_work_items=84 real_claims=111 digest=55f307f5357bfb8c determinism=ok
```

把回放记成证据（临时 home，不碰真实 `~/.harness`）：

```sh
HARNESS_HOME="$(mktemp -d)" target/debug/harness prove --label "rec-07 replay" -- sh experiments/rec-07/replay.sh
```

在 `make verify` 中运行：`cargo test --test rec_07`（先跑测试校对已提交的结果，再重放覆盖
它们）。单独重跑：`python3 experiments/rec-07/tests/test_rec07.py`、
`python3 experiments/rec-07/replay.py`。离线、只用标准库 Python、不读时钟、不碰真实
`~/.harness`。

## 产物

| 路径 | 内容 |
|---|---|
| `protocol.json` | 冻结协议：字段、状态、判定顺序、四个时长、集成边界、不保证什么 |
| `claim_lease.py` | 参考实现：放置与去重、判定器、`resume_check`、`identify`、评论/JSONL 载体 |
| `history_adapter.py` | 把脱敏的真实评论与 PR 读成协议事件（两种读法） |
| `synthetic.py` | 46 个反例：事件、时刻、期望 |
| `replay.py` / `replay.sh` | 回放真实历史与反例，写 `results/`；一条命令，末行可断言 |
| `tests/test_rec07.py` | 51 个自动测试 |
| `history/` | 脱敏的真实评论、PR 与人工标注 |
| `results/` | 一次真实运行的产物：`scenarios.json`、`real-replay.json`、`decision.json` |
| `../../rust/tests/rec_07.rs` | 接入 `make verify` |

## 限制与未做

- **没有改产品代码**。现有的 `harness lease add` 租的是任务启动的东西（端口、目录、
  worktree），任务记录里的 session 是谁认领了任务；本协议租的是跨宿主、带代次的「工作项认领
  权」，落地时由宿主在写入前校验代次。
- **真实历史只来自一个公开仓库**。父路线图提到的第二个仓库是私有仓库，没有获授权的脱敏
  导出，因此没有纳入；判定器接受任何符合格式的事件流，导出后可直接回放。
- **不完整认领无法续租**，所以证据不全的持有者遇到任何追问都会在 2 小时后让位——真实历史里
  111 条认领全部如此，这是采纳协议后最直接的行为变化。
- **判定器不判断交付**。PR 合并不等于工作项关闭（`test_the_judge_does_not_close_an_item_on_a_merge`）。
