# RSI-006 · 全量门禁的串行/并发测量（M1–M4，issue #18）

本文件记录 `make verify`（= `cd rust && cargo test --workspace --all-targets --no-fail-fast`）
在两个真实 git worktree 之间串行与并发的受控测量。口径来自 #34（SELL-03）给 #18 的
测量要求（`experiments/sell-03/measurement-requirements.md`）：每个合格交付一行，
M1 等待分钟、M2 重跑次数、M3 人工分钟、M4 误用验证结果次数。

机器：14 核 aarch64 macOS（Darwin 27.3.0），rustc 1.88.0；提交 `8eee4dc`（当时 origin/main 的
HEAD，含 #55 的席位隔离）。串行与并发各 3 次重复（n=3，6 条合格交付/条件）；
其余条件各 n=1，仅作辅助观察。

## 怎么测的

`experiments/rsi-006/verify_matrix.py`（Python 3 标准库）完成全部测量：

- **两条 lane 各自一个 git worktree**（`git worktree add`，各自 `target/`），来自同一提交；
  lane B 多一个提交（`lane-marker.txt`，或 crosstalk 里故意改坏一条 golden 期望），
  两条 lane 的 head 必然不同，证据绑定才有意义。
- **每条 lane 的门禁都经 `harness prove` 记录**：证据 meta 自带该 lane 的 `head`、`branch`、
  `dirty`、`exit_code`；M4 是可核对的，不靠推断。
- **门禁真正开始的时刻由 `gate_probe.py` 打点**：记录 `exec_t`（`locked` 模式还记锁等待），
  `queued_at` 由调度器在排队时记；M1 = 两者之差（UTC 秒级），不用日志 mtime 近似。
- **门禁日志按 `Running <target>` / `test result: … finished in Xs` 解析**，得到
  lib/docs/golden 各阶段耗时；`Finished \`test\` profile … in Xs` 给出编译秒数（冷/暖分开）。
- **golden 阶段重叠窗口**用行到达时刻测：两条 lane 的 golden 回放同时在跑的时间。
- **外来负载采样**每 20 s 抓一次 `ps`：只把真正在跑的 verify 进程树（`make verify` /
  `cargo test` / `harness prove|verify` / 机器锁包装）算作外来，并记负载均值；受扰的重复在记录里
  标 `environment_note`。
- **受控的并发/串行/串扰实验不取机器锁**（锁等待正是被测量对象）；`locked` 模式单独量化
  「如果按机器约定走 `/tmp/harness-verify.lock` 会等多久」。
- 所有 `HARNESS_HOME` 都是 `/tmp/rsi-006-full/home-*` 下的临时目录，不碰真实 `~/.harness`。

> **2026-12-24 复核（main `ec499cd`，harness 0.2.8）**：上面是 2026-12-21 的做法，本文所有数字都是那时在
> cargo 门禁上测的，没有重测。之后有两处输出变了，脚本按原样已经量不出结果，同日已修：
>
> - `harness prove` 的回执从 `E-… PASS …` 改成了 `<label> — <command> (E-…) PASS …`（`aa99375`，2026-12-23）。
>   旧正则取不到证据 id，每条 lane 的 `evidence_id` 为空，于是 `qualified=false`、M4 的绑定核对被跳过、
>   `summarize` 里合格交付为 0。现在 `receipt_of()`（`run.py` 也用它）两种格式都认，取最后一个回执。
> - `make verify` 不再是一条 `cargo test`：它先 `cargo build --quiet`，再经 `harness queue run -- make rust-test`
>   跑 `scripts/rust-test.sh`（`c9ca5a2`、`18efbb9`，2026-12-23）。新输出没有 `Running <target>` 和 `Finished`
>   行，只有各部分结束时的 `ok      <part> (Ns)` / `FAILED  <part> (Ns)` 和 `unit tests: R of L; parts: P, F failed`。
>   解析器现在两种都读（`gate_format` 标明是哪种）：新格式按部分记秒数（`part_seconds`），`unit-<n>` 分片合计为
>   `lib_tests`；各部分按核数并行，所以领域秒数是各部分自身墙钟之和（进程秒），不是门禁墙钟里的占比，
>   不能和本文的「lib ≈64% / golden ≈35%」直接比；golden 窗口 = 该行到达时刻减去它的秒数；编译秒数由行到达时刻估算
>   （`cargo build` 回显到 `harness queue run` 回显，加上 `sh scripts/rust-test.sh` 回显到第一个部分开始），
>   精度 1 s，不含排队。回归测试：`python3 experiments/rsi-006/test_parsers.py`（旧格式样本取自已入库的 cargo 门禁日志，
>   新格式样本是 `ec499cd` 上真实的 `make verify` 输出）。
> - 仍不适用于新门禁：`interrupt` 模式等的是 `Running tests/golden.rs` 这一行（新输出没有），而且
>   `harness queue run` 把 `make rust-test` 放进了自己的进程组，按进程组 SIGKILL 杀不到它；重测前需要先改。

## 结果（原始记录：`results/full-gate-results.jsonl`；指标：`results/full-gate-metrics.json`）

### 并发 ×3（两条 lane 同时启动，不取锁）

| repeat | lane | head（前 12） | exit | 证据 id | 等待 min | 门禁 min | 编译 s |
|---|---|---|---|---|---|---|---|
| 1（冷） | A | `8eee4dc23842` | 0 | `E-20261221-42d328` | 0.001 | 11.63 | 35.27 |
| 1（冷） | B | `c9d6947b00c0` | 0 | `E-20261221-7e4cdc` | 0.001 | 11.63 | 35.27 |
| 2（暖） | A | `8eee4dc23842` | 0 | `E-20261221-722ca5` | 0.001 | 10.73 | 0.12 |
| 2（暖） | B | `c9d6947b00c0` | 0 | `E-20261221-b5bd0c` | 0.001 | 10.77 | 0.12 |
| 3（暖） | A | `8eee4dc23842` | 0 | `E-20261221-89f5bc` | 0.001 | 10.66 | 0.10 |
| 3（暖） | B | `c9d6947b00c0` | 0 | `E-20261221-e14970` | 0.001 | 10.66 | 0.10 |

- golden 阶段重叠：**250.9 s / 235.6 s / 242.4 s**（两路回放在同一时刻真正同时在跑）；
  两路 `lib_tests` 各约 394–408 s、`golden_tests` 各约 238–248 s。
- 6/6 合格交付；证据 id 两两不同，每条证据的 `head`/`exit_code` 与该 lane 一致；M4 误用 0。
- 无残留席位根、无 index 撕裂行。
- 外来负载：r1 的 `foreign_max=1` 是采样器旧版把操作者的监控 shell（命令行里带 `cargo test`
  字样）误算——已修（只认真实 verify 进程）；r2/r3 外来负载 0。

### 串行 ×3（两条 lane 同时入队，lane A 跑完才轮到 lane B，不取锁）

| repeat | lane | head（前 12） | exit | 证据 id | 等待 min | 门禁 min | 编译 s |
|---|---|---|---|---|---|---|---|
| 1（冷） | A | `8eee4dc23842` | 0 | `E-20261221-de3623` | 0.001 | 10.27 | 16.99 |
| 1（冷） | B | `0f280dd661b3` | 0 | `E-20261221-d240a2` | 10.275 | 10.06 | 18.14 |
| 2（暖） | A | `8eee4dc23842` | 0 | `E-20261221-c2d9a1` | 0.001 | 10.30 | 0.06 |
| 2（暖） | B | `0f280dd661b3` | 0 | `E-20261221-e0af8b` | 10.30 | 9.73 | 0.05 |
| 3（暖） | A | `8eee4dc23842` | 0 | `E-20261221-a064b9` | 0.001 | 9.78 | 0.06 |
| 3（暖） | B | `0f280dd661b3` | 0 | `E-20261221-c74fdb` | 9.785 | 9.68 | 0.03 |

- lane B 的等待 ≈ lane A 的门禁墙钟（10.27 / 10.30 / 9.78 分钟）——串行基线定义如此。
- 6/6 合格交付；golden 重叠 0（串行不相遇）；M4 误用 0；无残留席位根、无 index 撕裂。
- 外来负载：r2 采样到另一会话（`HARNESS_SESSION=40ed2d`）的 `make verify` 同时段运行
  （`foreign_max=3`，`environment_note` 已标注）；两路仍 exit 0，门禁时长与其它重复同量级。

### 串扰 ×1（A 通过，B 故意改坏一条 golden 期望；并发，n=1）

- A：exit 0，`E-20261221-a325d6`，head `8eee4dc23842`；B：**exit 2**（`make` 的失败码；
  golden 区域 `16 pass, 1 fail of 17`，只失败 `golden_report`），`E-20261221-993e9e`，
  head `86a0589952ff`。两路证据 id/head/exit 各自绑定，M4 误用 0。
- 说明「两个提交的证据和退出码不混用」：同一时刻跑出 0 与 2 两种结果，互不串。

### 机器锁 ×1（两 lane 都走 `/tmp/harness-verify.lock`，n=1）

- A：等锁 **342.93 s**（前面有另一会话 da7d46 的 verify 持锁），门禁 10.12 min，
  `E-20261221-fa2358`；B：等锁 **949.99 s**（等完外来的 + A 的整道门禁），门禁 10.01 min，
  `E-20261221-3c099b`。两路 exit 0，M4 0。
- 这是机器上真实 worker 的常态：锁把每道约 10 分钟的门禁串起来。

### 中断 ×1（并发起跑，A 到 golden 阶段后 8 s 被 SIGKILL 进程组，n=1）

- A 被杀 exit `-9`（约 503.9 s 时）；B 继续并 exit 0，`E-20261221-8d4417`，head
  `d3b21bdc2296`，门禁 745.83 s；**杀后到另一路完成 242.02 s**。
- 被杀 replay 留下 14 个私有席位根（`harness-golden-25257-*` 与模板根）；下一次回放
  （`cargo test --test golden golden_setup`，exit 0）把它们全部清扫（`roots_after_next_replay: []`）。

### 现有 lease + gc（n=1）

- `harness lease add path <过期席位根> --ttl 1m` → `HARNESS_NOW` 推进 2 分钟后 `harness gc`：
  `released path … removed (1 B)`，`Reclaimed 1 B.`，目录消失。

## M1–M4 汇总（每合格交付一行，串行/并发各 6 条交付）

| 指标 | 串行（n=6 合格交付） | 并发（n=6 合格交付） |
|---|---|---|
| **M1 `wait_minutes`** | 均值 **5.061**，中位 4.893，范围 0.001–10.30（A≈0，B≈前一门禁） | 均值 **0.001**，中位 0.001，范围 0.001–0.001 |
| **M2 `rerun_count`** | 0（全部首次通过） | 0（全部首次通过；无 `lock_or_seat_conflict` / `contaminated_result`） |
| **M3 `human_minutes`** | 0（脚本端到端；`human_events: []`） | 0（同左） |
| **M4 `misused_result_count`** | 0 | 0 |
| 辅助：`gate_minutes` | 均值 9.97，中位 9.92，范围 9.68–10.30 | 均值 11.01，中位 10.75，范围 10.66–11.63 |
| 辅助：`compile_seconds` | 冷 16.99 / 18.14 s；暖 0.03–0.06 s | 冷 35.27 / 35.27 s（两路同时冷编）；暖 0.10–0.12 s |
| 辅助：golden 阶段重叠 | 0 s | 均值 242.95 s（235.59–250.90） |

说明：`wait_minutes` 的「串行均值 5.06」= 6 条交付里 3 条 A（0）与 3 条 B（≈10 分钟）的平均；
逐条值见上表。`n=3` 是每个条件的重复次数，6 是每个条件的合格交付数（2 lane × 3 repeat）。

## 对 measurement-requirements 第 4 节五个问题的回答

1. **四个指标的串行/并发数值、样本量与原始记录位置**：见上表；串行与并发各 n=3 次重复
   （每条件 6 条合格交付）；原始记录 `results/full-gate-results.jsonl`，指标
   `results/full-gate-metrics.json`，证据 meta 副本 `results/evidence-full/*.meta.json`。
2. **等待主要来自哪里**：并发（不取锁）下等待 ≈ 0（0.001 min）——共享 golden 席位已被进程私有根隔离
   （overlap 242 s 仍全部通过）；真正的等待来自 **门禁总时长**（全量 `make verify` 暖 9.7–11.6 分钟：
   lib 单测 ≈ 6.5–6.8 分钟占约 64%，golden ≈ 3.4–4.1 分钟占约 35%，docs 1.6–4.6 s）和
   **外部机器锁**（`locked` 实测 342.93 s + 949.99 s 的排队；机器锁是 worker 约定、不是产品代码）。
   对 #34 的含义：等待的主因是门禁总时长而非协调，属于「改题」信号（按 lane 的快速验证 / 并行 CI），
   隔离后的 M1/M4 已可忽略。
3. **是否观测到结果串用（M4 > 0）**：没有。串行/并发/串扰/锁 共 17 条 lane 证据，`evidence.head`
   都与本 lane `git rev-parse HEAD` 相同、`exit_code` 与 lane 退出码相同、`dirty=false`，
   日志中没有另一 lane 的 head/checkout 路径、没有触碰旧共享 `/tmp/harness-golden/`；
   串扰中 A exit 0 / B exit 2 同时成立，两路 head 与证据 id 互不相同。修复前的旧代码并发
   会互相破坏（`results.jsonl` 的 `old-seat-repro`，以及 `run.py old-concurrent` 实测两路
   分别失败 16/14 个用例，串行对照 1 passed）。
4. **现有 lease/最小隔离后的变化，还缺什么让 `harness verify` 本身不再绕过锁**：私有席位 +
   过期清扫使并发 golden 零等待、零损坏（M4 0），`harness lease add path` + `harness gc` 能回收
   过期 path lease。仍缺：`harness verify` 自身没有 gate 槽/排队（只能靠外部包装锁），
   共享工程师 home 的 `dod-cache.json` / `dod-last.json` / `task.json` / `focus` 仍无锁写入
   （#9 的第 2–5 步）；另 cargo 的 package cache 锁在并发冷编译时有 2–3 次短暂
   `Blocking waiting for file lock`（`cargo_lock_waits`，数秒级，不影响结果）。

   > **2026-12-24 复核（main `ec499cd`，harness 0.2.8）**：上面「仍缺」的两项在 main 上都已落地，原文保留。
   > `harness verify` 与 `make verify` 自带每个 place 的门禁槽（默认 2 个，`rust/src/place_slots.rs`，
   > `harness queue run` / `harness queue status`；`18efbb9`，2026-12-23，#113）。`dod-cache.json` / `dod-last.json`
   > 改为每个 checkout 一份并在锁内读改写（`fd5200e`），`task.json` 在 `util::locked` 内合并、`focus` 每个 checkout
   > 一个文件并加锁（`0f04650`、`29c388c`）；`journal/*.jsonl` 仍共用、不加锁，但每条是一次整行追加，有并发回归测试。
   > 代码位置和回归测试见 [README.md](README.md)「仍须同步的信息与后续瓶颈」一节的同日复核。cargo package cache
   > 锁的等待没有复核。

5. **人工分钟里多少必须有人在**：这批测量里每条交付的 M3 都是 0——调度、排队、证据绑定核对、
   重跑决策全部由脚本完成。原本必须人在的两件事——手工串行调度、核对证据属于哪条 lane——
   已被脚本/`harness prove` 的 head 绑定替代；仍必须有人在的是「看到失败后决定是否接受/重跑」
   与「授权类操作」，本次没有触发。

## 复现命令

```sh
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
# 全部实验写到 /tmp/rsi-006-full（临时 HARNESS_HOME，不碰 ~/.harness）：
python3 experiments/rsi-006/verify_matrix.py concurrent --repeats 3 --base /tmp/rsi-006-full
python3 experiments/rsi-006/verify_matrix.py serial    --repeats 3 --base /tmp/rsi-006-full
python3 experiments/rsi-006/verify_matrix.py crosstalk --repeats 1 --base /tmp/rsi-006-full
python3 experiments/rsi-006/verify_matrix.py locked    --repeats 1 --base /tmp/rsi-006-full
python3 experiments/rsi-006/verify_matrix.py interrupt --base /tmp/rsi-006-full
python3 experiments/rsi-006/verify_matrix.py lease     --base /tmp/rsi-006-full
python3 experiments/rsi-006/verify_matrix.py summarize --base /tmp/rsi-006-full \
    --out /tmp/rsi-006-full/full-gate-metrics.json
```

`--rev` 默认取当时 `origin/main`；本次固定在 `8eee4dc238421834e76f0a4fea3ad1964c5751e7`。
每次重复打印一条 JSON 并追加到 `<base>/verify-matrix.jsonl`（入库为
`results/full-gate-results.jsonl`）。

> **2026-12-24 改动**：最后一行原来写的是 `--out experiments/rsi-006/results/full-gate-metrics.json`，
> 照做会直接覆盖入库文件，而入库文件的 `answers`（其中 `answers.m1_wait_minutes` 被 `experiments/sell-08/` 引用）
> 和 `notes` 是生成后手写的，`summarize` 不会写出它们。现在复现写到临时目录；不给 `--out` 时默认也是
> `<base>/full-gate-metrics.json`。要有意刷新入库副本时：先写到临时目录，与 `results/full-gate-metrics.json`
> 比较；确认要换后再用 `--out experiments/rsi-006/results/full-gate-metrics.json` 重写，把 `answers` 和 `notes`
> 按新数字重新写回（`git diff` 能看出脚本删掉了什么），并在本文记下日期和原因。用入库记录核对时，把
> `results/full-gate-results.jsonl` 复制成 `<base>/verify-matrix.jsonl` 再跑 `summarize`，除 `machine`、`answers`、
> `notes` 外应与入库文件一致（`test_parsers.py` 里有这项检查）。
