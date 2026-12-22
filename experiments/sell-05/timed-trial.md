# 可计时试用脚本 — SELL-05

脚本：[`try.sh`](try.sh)（POSIX sh，可执行）。两版表达的首屏、GitHub description、README 首段、
Changelog、X 草稿**统一指向这一个动作**：

```sh
sh experiments/sell-05/try.sh
```

需要：本仓库 checkout（`d5cb9de` 或之后，即包含 `rust/tests/support/mod.rs` 的 `fn private_seat_root`；
修复首次进入该函数是 `65ec82e`，`4c53dae` 合并进 `d5cb9de`），Rust 工具链 1.85+（`cargo` 在 PATH），
`git`，POSIX sh；`seat_contention` 步骤调用的 `experiments/sell-04/measure_parallel_verify.sh` 只用 sh/sed/awk/date。
可选 `--target` 复用已有构建。不需要网络账号、不改 `~/.harness`、不发布、不联系客户、无遥测。

## 起点（start point）

- 在 `Danceiny/harness` 仓库根（`d5cb9de` 或之后；本材料记录于 `rsi/36-positioning` 分支）。`git status` 干净或
  有未提交修改都可以；脚本只读仓库，所有写入都在一个临时目录（`--root` 或 `mktemp -d` 的
  `$TMPDIR/sell05-try.XXXXXX`）里，外加 cargo 自己的注册表缓存。
- 计时起点：脚本打印 `# SELL-05 trial …` 到 `sell05-try-ok` 退出 0。
- 可选参数：`--target target` 复用仓库已有构建（本机热构建耗时 1 s，整次试用 15.65 s）；不带则在新临时目录里冷构建（本机 12 s，整次试用 29.02 s）。
  `--full` 跑全量 17 例 golden（每路约 3.5 分钟）；默认 `--area golden_setup`（1 例，两条并发 lane 本机 9–11 s）。
  `--keep` 保留临时目录；`--seat-seconds N` 调整席位持有秒数（默认 1）。

## 预期输出（expected output）

末行必须是：

```text
sell05-try-ok
```

完整输出形如（本材料记录的热构建实跑，`E-20261221-f3dbd3`，15.65 s；冷构建 `E-20261221-9ab3ac`，29.02 s；见
[`results/trial.json`](results/trial.json)、[`results/warm.log`](results/warm.log) 与 [`results/cold.log`](results/cold.log)）：

```text
# SELL-05 trial (no publishing, no customer contact, no telemetry; scratch HOME, TMPDIR and cargo target; nothing touches ~/.harness)
commit=4a9dc427265f version=0.2.0 fix=private-seat-roots
scratch=$TMPDIR/sell05-try.XXXXXX
step=build build_s=1 log=$TMPDIR/sell05-try.XXXXXX/logs/build.log
step=seat_contention seat_s=5 concurrent_wait_s=0,1 serial_wait_s=0,0 contention_reproduced=yes serial_clean=yes results_isolated=yes
step=concurrent_golden area=golden_setup wall_s=9 lane_a_exit=0 lane_b_exit=0 lane_a_s=9 lane_b_s=9 passed_per_lane=1 leftover_seat_roots=0
timings total_s=15 build_s=1 seat_s=5 concurrent_golden_wall_s=9
scratch_cleaned=yes
sell05-try-ok
```

各步断言（任一不满足即失败）：

| 步骤 | 断言 | 对应证据 |
|---|---|---|
| `build` | `cargo test --locked --test golden --no-run` exit 0 | — |
| `seat_contention` | `measure_parallel_verify.sh` exit 0 且 summary 为 `contention_reproduced=yes serial_clean=yes results_isolated=yes`（并发时 B 等待 A，串行对照不等；两提交结果不混） | `E-20261221-5e1ae5`（SELL-04 缩放复现） |
| `concurrent_golden` | 两条 lane 同时 `cargo test --locked --test golden -- golden_setup`，都 exit 0、`test result: ok`、`passed_per_lane=1`，且共享 `$TMPDIR` 下 `harness-golden*` 残留根为 0 | `E-20261221-9649e7`、`E-20261221-ae4c2a`、`E-20261221-dc5480`（#18 全量 golden，n=1） |
| 末行 | `sell05-try-ok` | `E-20261221-f3dbd3`（热构建 15.65 s）、`E-20261221-9ab3ac`（冷构建 29.02 s） |

## 失败处理（failure handling）

脚本失败时打印 `sell05-try-failed step=<步骤> reason=<原因>`，保留临时目录并打印 `logs=<目录>` 与
`rollback=rm -rf <目录>`，退出码非 0。

| 现象 | reason / 退出码 | 处理 |
|---|---|---|
| `cargo: command not found` | `step=precondition reason=cargo-not-found`，exit 2 | 安装 Rust 工具链 1.85+，把 `cargo` 放进 PATH（或设 `CARGO=<path>`） |
| 不是 harness checkout / 缺 `experiments/sell-04` | `reason=not-a-harness-checkout`，exit 2 | 在 `Danceiny/harness` 仓库根运行 |
| 代码早于私有席位修复（无 `fn private_seat_root`） | `reason=fix-not-present`，exit 2 | 切到 `d5cb9de` 或之后的提交；`v0.2.0` 标签（`b48e1bb`）不包含该修复 |
| `--root` 非空 | `reason=root-not-empty`，exit 2 | 换一个不存在的或空的目录 |
| 构建失败（cargo 缓存缺依赖、编译错） | `step=build reason=build-failed`，exit 1 | 看 `logs/build.log`；脚本用 `--locked`（锁定 `rust/Cargo.lock`），cargo 注册表缓存为空时需要能访问 crates.io 一次；不改动仓库文件 |
| 席位争用测量输出不是 `yes/yes/yes` | `step=seat_contention reason=measurement-failed` 或 `unexpected-summary`，exit 1 | 看 `logs/seat.log`；确认没有别的进程占用 `--root` 下的 seat；重跑一次 |
| 任一并发 lane 失败 | `step=concurrent_golden reason=lane-failed`，exit 1 | 看 `logs/lane-a.log` / `logs/lane-b.log`；若出现 `harness-golden` 目录冲突或残留，记录输出并当作产品问题报告（不要放宽测试） |
| 通过数不是预期或没有 `test result: ok` | `reason=unexpected-pass-count` / `no-ok-summary`，exit 1 | 同上；不要改断言 |
| 共享 `$TMPDIR` 下有 `harness-golden*` 残留 | `reason=leftover-seat-roots`，exit 1 | 看 `logs/` 与 `<scratch>/tmp/`；这是发现（席位清理回归），保留目录 |
| 被 Ctrl-C / 杀掉 | — | 手动执行回滚（下节） |

## 撤销步骤（rollback / undo）

- **正常结束**：脚本自己 `rm -rf <scratch>` 并打印 `scratch_cleaned=yes`；没有其他改动。
- **失败或 `--keep`**：脚本打印 `rollback=rm -rf <scratch>`，复制执行即可；或手动 `rm -rf <scratch>`
  （默认在 `$TMPDIR/sell05-try.XXXXXX`，或在 `--root` 指定的目录）。
- **中断（Ctrl-C / kill）**：执行 `rm -rf <scratch>`；若用了 `--target <仓库>/target`，构建产物留在仓库
  `target/` 里（已被 `.gitignore` 忽略），不需要删，也不会弄脏 `git status`。
- **未触碰**：`~/.harness`、仓库跟踪文件、`/tmp/harness-golden`（旧版共享目录）、git 历史、任何远端或账号。
  用 `git status --short` 确认工作区无新增修改。

## 已知边界

- n=1、单机（14 核 aarch64 macOS）、单仓库；`--area golden_setup` 是 1 例缩样，不是全量门禁；
  `--full` 才跑 17 例（热约 3.5 分钟，冷约 4 分钟）。全量 `make verify` 还包含约 20 分钟的 lib 单测，
  不在试用脚本里（见 [SELL-03 观测](../sell-03/results/observation.json)）。
- `seat_contention` 是 #9/#18 的确定性缩放复现（两个 worker 争一把席位锁），不是完整 `make verify`。
- `--full`（17 例并发两路）在共享高负载机器上可能因资源因素偶发失败：本材料第一次 `--full` 尝试中，一路 17/17 通过（263.25 s），
  另一路在建模板时 `harness setup` 子进程被信号终止（`exit None`），`golden_auth_check` 失败（16/17），日志见 `results/full-attempt-*.log`；
  失败时脚本保留临时目录并打印回滚命令。根因未定（未见系统崩溃报告，最可能是机器负载/资源因素，非席位混用）。默认 `--area golden_setup` 更稳。
- 试用结果不是市场验证：`validations.user` / `validations.paid` 仍为 `not_started`（见
  [`../sell-04/opportunity.json`](../sell-04/opportunity.json)）。
