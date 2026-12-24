# RSI-006 · 复现 #9 的并行验证卡点并隔离实验资源（issue #18）

> 本文件记录 2026-12-21 首轮（golden 子集，n=1）的实验与修复；全量 `make verify` 的
> 受控串行/并发测量（M1–M4，n=3）见 [measurement.md](measurement.md)，
> 脚本为 `verify_matrix.py`，结果在 `results/full-gate-metrics.json` 与
> `results/full-gate-results.jsonl`。

## 结论

**复现并修复。** 旧代码在两个 worktree 同时跑 golden 回放时，每个用例都在机器级固定席位
`/tmp/harness-golden/<case>` 里 `remove_dir_all` 后重新拷贝（`rust/tests/support/mod.rs` 旧 `seat()`），
两路回放互相删目录；修复后每路回放用进程私有根 `$TMPDIR/harness-golden-<pid>-<seq>/<case>`，World 只删自己的根，
被杀回放留下的根由下一次回放按“pid 已死”清扫。两个提交的 `harness prove` 证据 id、head、退出码各自绑定不混用；
杀掉一路后另一路正常完成；过期资源可被下一次回放或现有 `harness lease add path` + `harness gc` 回收。

| 实验 | 观察 |
|---|---|
| 旧席位逻辑复现（`repro_old_seat.py`，旧 `seat()`/`from_template`/`Drop` 三步序列） | 确定性复现：A 在运行中读到 B 的文件（`saw_while_running: replay-B`），B 的席位在自己运行中被删（`null`），两路 Drop 互相删除（`collision: true`, `vanished_under_a_replay: true`）；结果见 `results/results.jsonl` 的 `old-seat-repro` 记录 |
| 修复后并发（`4c53dae` 通过提交 + `4ab2164` 故意失败提交，全量 golden 17 例） | A exit 0 / `E-20261221-9649e7`，B exit 101 / `E-20261221-dc5480`；两路各自 214.0 s，墙钟 214.1 s（串行对照 193.4–196.6 s），无失败混用、无残留席位根 |
| 并发 `harness prove`（exit 0 与 exit 3，同一临时 home） | 0.83 s；`E-20261221-9c0b9f` exit 0、`E-20261221-6c1440` exit 3，index 两行，meta 各自匹配 |
| 中断一路（`golden_tasks_v1`，8 s 后 SIGKILL 一路进程组） | 被杀 exit -9；另一路 exit 0（70.2 s，1 passed）；留下的 `harness-golden-80315-6`、`harness-golden-template-80315-0` 被下一次回放清扫（`roots_after_next_replay: []`） |
| 现有 lease + gc（过期 path lease） | `LS-20261221-6fe797` 登记 → 2 分钟后 `harness gc` 输出 `released path … removed (1 B)` |

**未复现的部分（诚实说明）**：本机没有出现 `make verify` 的“锁等待超时”或 `util::locked` 15 s 超时——
golden 席位冲突是目录级竞争（删除/重拷/残留），不是锁等待。`make verify` 自身不取任何锁；
`/tmp/harness-golden-verify.lock` 是本机 worker 约定的外部包装锁，不是产品代码。
两路 `make verify` 在**同一 checkout** 会争 cargo 的 `target/` 目录锁（cargo 自己串行化构建，属于等待而非失败），
在**不同 worktree** 各自有 `target/`，没有共享构建锁；共享的是工程师 home（`~/.harness/engineers/<name>/`）。

## 复现命令

```sh
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
# 全部实验写到 /tmp/rsi-006（临时 HARNESS_HOME，不碰 ~/.harness）：
python3 experiments/rsi-006/run.py evidence       --base /tmp/rsi-006
python3 experiments/rsi-006/run.py lease-reclaim  --base /tmp/rsi-006
python3 experiments/rsi-006/run.py serial-control --base /tmp/rsi-006
python3 experiments/rsi-006/run.py new-concurrent --base /tmp/rsi-006
python3 experiments/rsi-006/run.py interrupt      --base /tmp/rsi-006 --area golden_tasks_v1 --kill-after 8
# 旧席位逻辑的确定性复现（不碰共享 /tmp/harness-golden，可与别的 worker 并行）：
python3 experiments/rsi-006/repro_old_seat.py
# 旧代码真跑 golden（固定席位；脚本自己持有 /tmp/harness-golden-verify.lock，需排在别的 worker 的 verify 之后）：
python3 experiments/rsi-006/run.py old-concurrent --base /tmp/rsi-006 --old-rev b3858d1
```

脚本只用 Python 3 标准库；每个模式打印一个 JSON 对象并追加到 `<base>/results.jsonl`。
`--old-rev` 默认 `b3858d1`（修复前最后一个提交）；`--new-rev HEAD` 取当前检出 HEAD。

## 实测记录（2026-12-21，14 核 aarch64 macOS，rustc 1.96.0）

- 冷构建（新克隆 `cargo test --workspace --all-targets --no-run`）：23.14 s；暖构建：0.21 s。
- 串行对照全量 golden：193.37 s（exit 0，17 passed，0 failed，无残留席位根）；另一路串行对照 196.61 s（`E-20261221-ae4c2a`）。
- 修复后并发全量 golden：墙钟 214.09 s；A（通过）213.99 s exit 0 `E-20261221-9649e7`，B（故意失败）214.07 s exit 101 `E-20261221-dc5480`，
  B 只失败 `golden_report` 一例（16 passed / 1 failed）。证据 meta 的 `head` 分别是 `4c53daedb073…` 与 `4ab216485752…`，
  `exit_code` 分别 0 与 101，互不混用。结果文件 `results/results.jsonl`，证据元数据副本 `results/evidence/*.meta.json`。
- 中断实验：幸存路 70.2 s exit 0（1 passed）；被杀路进程组 `-9`；下一次回放 10.03 s exit 0 并清扫两处残留根。
- 现有 lease 回收：`LS-20261221-6fe797` → `harness gc` 删除过期 path 并 `Reclaimed 1 B`。

## 改了什么

- `rust/tests/support/mod.rs`：`private_seat_root()` = `unique("harness-golden")`（`$TMPDIR/harness-golden-<pid>-<seq>`）；
  `World::from_template` 在自己的私有根下建席位；`Drop for World` 只删 `self.root` 和 `self.private_root`；
  `Template::build` 调 `sweep_stale_seat_roots()` 清扫 pid 已死的 `harness-golden-<pid>-<seq>` 与 `harness-golden-template-<pid>-<seq>` 根
  （不碰共享 `/tmp/harness-golden` 与锁文件）。新增单测 `support::seats::*`：只删自己的根、不碰另一路与共享根；清扫死 pid 根、保留活 pid 根。
- `rust/tests/golden/README.md`：固定席位说明改为进程私有席位与清扫规则。
- `CHANGELOG.md`：`Fixed` 条目说明并发回放不再互相破坏。
- 无新 crate，无新命令；`paths::place` 对私有路径的摘要变化只出现在被 `decided` 丢弃的 `root`/`baselines` 或被 `<PLACE>`/`<FP>` 归一化的位置，golden 15 区域全过。

## 仍须同步的信息与后续瓶颈

> **2026-12-24 复核（main `ec499cd`，harness 0.2.8）**：本节下面是 2026-12-21 的原文，保留不改。
> 原文列为“无锁整文件覆盖/追加”的写入，在 main 上都已处理（行号为 `ec499cd` 时的位置）：
>
> - `dod-cache.json` / `dod-last.json`：每个 checkout 一份，在 `projects/<id>/checkouts/<checkout>/` 下
>   （`rust/src/tasks.rs:718-722` `workspace_state_dir`），在锁内读改写（`util::update_json`：
>   `tasks.rs:4214-4241` 合并 `dod-cache.json`，`tasks.rs:5332-5340` 替换 `dod-last.json`）。
>   来自 `fd5200e`（2026-12-22，#9 第 3 步）；回归测试 `tasks::tests::a_dod_cache_entry_in_one_worktree_is_not_visible_in_a_sibling`、
>   `tasks::tests::concurrent_finishes_keep_both_cache_entries`。
> - `tasks/<id>/task.json`：仍是每个任务一份（不按 checkout 分），写入时在 `util::locked` 内与磁盘上的版本合并
>   （`tasks.rs:972-990` `save_touch`）。来自 `29c388c`（2026-12-22）；回归测试 `tasks::tests::concurrent_saves_of_one_task_keep_both_writers_fields`。
> - `focus`：每个 checkout 一个文件 `tasks/focus-<checkout>`（`tasks.rs:1153-1155`），在 `util::locked` 内写
>   （`tasks.rs:1249-1265` `set_focus_in`）。来自 `0f04650`（2026-12-21）与 `29c388c`；回归测试
>   `tasks::tests::a_task_focused_in_one_worktree_is_not_in_hand_in_a_sibling`。
> - `journal/*.jsonl`：仍是工程师 home 里共用的按月文件，也不加锁；每条事件是一次 `O_APPEND` 整行写入
>   （`rust/src/util.rs` `append_text`），`journal::tests::concurrent_appends_keep_every_line_intact`
>   （4 个进程各并发写 40 条，160 行都完整可读）说明不会撕行。来自 `29c388c`。
> - 另外，`harness verify` 与 `make verify` 现在自带排队：每个 place（一个仓库及其 worktree）有门禁槽，默认 2 个
>   （`rust/src/place_slots.rs`；`harness queue run`、`harness queue status`），来自 `18efbb9`（2026-12-23，#113）。
>
> 以上 5 个回归测试在本次复核中用当前构建跑过：5 passed。没有重测的：门禁已换成
> `harness queue run -- make rust-test`（`scripts/rust-test.sh`，按核数并行跑各部分），本文和
> [measurement.md](measurement.md) 里的门禁时长、lib/golden 比例都是在旧的串行 cargo 门禁上测的；
> 并发冷编译时 cargo package cache 锁的秒级等待也没有复核。同日修复了脚本对新输出的解析
> （`harness prove` 回执改成 `… (E-…) PASS` 之后，旧正则取不到证据 id）：`run.py evidence` 重跑得到
> `E-20261224-5a9369`（exit 0）与 `E-20261224-6999b0`（exit 3），head 都是 `ec499cd8021d`，`ids_distinct: true`、
> `all_match: true`；解析的回归测试为 `python3 experiments/rsi-006/test_parsers.py`。

- **共享工程师 home（`~/.harness/engineers/<name>/`）仍是单点**：`evidence/…/index.jsonl` 是追加写（单行原子），
  `evidence/<project>/<day>/<E-id>/` 每次用随机 id 不冲突；`auth.json`、`tasks/index.json`、`leases.json` 用 `util::locked`（15 s 超时）；
  但 `dod-cache.json` / `dod-last.json`（`projects/<id>/`）、`tasks/<id>/task.json`、`focus`、`journal/*.jsonl` 仍是无锁整文件覆盖/追加——
  同一工程师两个会话对同一项目同时 `harness verify`/`dod check`/`task new` 时，最后写入者覆盖，属于下一瓶颈（建议：按项目/任务加 `util::locked`，
  或 `verify` 写 `dod-last.json` 改为按 SHA 键控并加锁）。
- **同 checkout 的两个 `make verify`** 争 cargo 的 `target/` 构建锁（等待，不损坏）；不同 worktree 各自 `target/`（首次冷构建约 23 s + 依赖）。
- **golden 席位以外的临时路径**：`util::git_content_id` 的 `TempDir::new("harness-index-")` 与 `rsi_seeds` 的 `harness-rsi-seeds-…` 已是随机/带 pid，无共享冲突。
- **外部包装锁 `/tmp/harness-golden-verify.lock`** 不再是 golden 正确性的必要条件（修复后并发无需串行）；但 `make verify` 全量 15–20 分钟仍是单机最重瓶颈，
  多 worker 排队建议改并行 CI 或按区域切片。
- **端口**：仓库测试没有绑定固定端口（`openviking` 测试用 `127.0.0.1:0` 临时端口），未观察到端口冲突。

## 对 #34（SELL-03）测量要求的回答（`results/metrics.json`）

- **M1 等待分钟**（n=1，单机）：修复后并发 0.0 分钟（无锁等待、无席位等待）；串行对照 0.0。修复前并发不等待而是互相破坏。
- **M2 重跑次数**：0 / 交付（脚本一次跑完；并发两路各自一次通过/预期失败）。
- **M3 人工分钟**：0（无人介入，脚本启动）；`human_events: []`。
- **M4 误用验证结果**：0。A `E-20261221-9649e7` head `4c53daedb073…` exit 0；B `E-20261221-dc5480` head `4ab216485752…` exit 101；
  串行对照 `E-20261221-ae4c2a`；并发 prove `E-20261221-9c0b9f`(exit 0) / `E-20261221-6c1440`(exit 3)。每条证据 meta 的 head/exit_code 与自身 lane 一致。
- **等待来自哪里**：全量 `make verify` 约 21 分钟，其中 lib 单测约 20 分钟，golden 约 3.5 分钟；共享席位在修复前造成的是**损坏**而非等待。
  隔离后共享席位不再需要串行；剩下的共享资源是工程师 home 的无锁写入与同 checkout 的 cargo `target/` 锁。
- **样本量**：每个条件 n=1，不能当作稳定结论；负载均值 11–15（14 核）。
