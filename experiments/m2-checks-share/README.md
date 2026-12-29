# M2-CHECKS-SHARE · 把 M2 的 30% 拿去测（issue #14）

**结论：30% 这个数在本仓库量不出来，因为它在本仓库从未限制过任何一项检查；能量出来的是另一个数，而且不好看。**

- 30% 是 `clock::CHECKS_SHARE`，只被 `clock::checks_cap` 读，只在
  `tasks::further_item` 里改变行为：它限制的是**标了 `further = true` 的 `[[dod.item]]`
  能占用多少挂钟时间**，`cap = min(模式上限, 30% × (剩余时间 + 已花时间))`。
  它不是「跑多少测试」「覆盖多少代码」「跑几个 part」的比例。
- **本仓库声明了 0 个 `further = true` 的检查项**（`.harness/project.toml`），
  也没有 `[risk.*]`、没有 `[time.*]`、没有提交任何带 deadline 的任务记录。
  所以这个常量在本仓库的门禁上一次也没生效过，本仓库的历史无法验证它，也无法量出一个替代值。
- 能测的是门禁的 **part 选择率**：`[[gates.part]]` 到底帮一个改动省下了多少。
  答案是 **90%–97% 的改动要跑整条门禁**，part 机制只在 3.3%–10.2% 的改动上省下东西。
- 30% 只在短模式里是真正起作用的那一项：blitz 的 83%、sprint 的 50%、standard 的 30%、
  deep 约 0%、open 永远不起作用（没有 deadline 时 cap 就是模式上限）。

> **先读这一条：** 下面的 part 选择率和门禁耗时是本仓库真实历史与真实门禁的测量；
> 关于 30% 本身的部分**不是测量，是对实现的推导**（读代码 + 跑已有测试确认），因为没有可测的语料。
> 本文不给 30% 的替代值：没有依据的新数字和没有依据的旧数字一样坏。

## 怎么测的

三个脚本，Python 3 标准库 + git，全部离线，不调用任何模型：

| 脚本 | 回答 |
|---|---|
| `selectivity.py` | 一个改动会让门禁的哪些 part 失效，整条门禁要不要跑 |
| `gate_cost.py` | 整条门禁的耗时分布，从 `scripts/rust-test.sh` 的 `ok <name> (<n>s)` 行读 |
| `cap_binding.py` | `min()` 的哪一项真正限制了 further 检查的预算，按模式分 |

`selectivity.py` 不自己发明判据，它照搬产品的规则，三处都对着源码移植：

- `util::glob_match`（`rust/src/util.rs`）决定一个 glob 是否匹配路径——
  注意 `*.md` 编译成 `^[^/]*\.md$`，**只匹配仓库根目录的 .md**；
- `config::covers`（`rust/src/config.rs`）在其上应用 `!` 取反；
- `tasks::part_keys`（`rust/src/tasks.rs`）把「任何 part 都不读的文件」算进**每一个** part 的 key，
  所以这种文件会让所有 part 一起失效；本仓库 `docs` 读 `**`，故不会出现（`unread_files: 0`）。

`cap_binding.py` 直接从 `rust/src/clock.rs` 解析 `CHECKS_SHARE`、各模式的 `checks` 上限和 `BOUNDS`，
所以它跟着代码走，不跟着对代码的记忆走。

### 样本怎么选的

**不挑样本：窗口内的每一个改动都算，没有过滤。** 窗口和单位各取两种，互为对照：

- **单位**：`commit`（每个非 merge 提交，最细的粒度，任务进行中会验的那种）与
  `pr`（每个 `Merge pull request` 合并提交，取 `M^1..M`，即这个 PR 给 main 带来的净改动）。
  页面写的是「从任务开始算起改过的文件」，所以 PR 更贴近产品的口径，commit 是下界对照。
- **窗口**：全部历史（2026-12-17 起）与 `03637275..HEAD`（part 机制落地之后）。
  对机制落地之前的提交套今天的 part 定义是反事实的，所以两个窗口都给出来。

唯一被排除的是**空改动**（`M^1..M` 没有任何文件的 merge），因为它什么也不验。

## 结果

机器：4 核 x86_64，Linux 6.18.44，rustc 1.100.1；提交 `cd33b7f8`（当时 main 的 HEAD）。

### part 选择率：典型改动要跑整条门禁

| 单位 | 窗口 | 改动数 | 跑整条门禁 | 只跑一个 part |
|---|---|---|---|---|
| PR | 全部历史 | 294 | 282（**95.9%**） | 12（4.1%） |
| PR | `03637275..HEAD` | 242 | 234（**96.7%**） | 8（3.3%） |
| commit | 全部历史 | 769 | 703（**91.4%**） | 66（8.6%） |
| commit | `03637275..HEAD` | 498 | 447（**89.8%**） | 51（10.2%） |

四格一致：**一个典型改动需要跑的 part 是全部 part**。省下东西的只有纯文档改动，
而且「纯文档」的定义比看上去窄：`!docs/**` 和 `!*.md` 只排除 `docs/` 下的文件和仓库根目录的
`.md`，所以 `experiments/**/README.md`、`rust/PORTING.md`、`examples/README.md` 都算作 code。

把「只因为一个 docs/ 之外的 `.md` 就跑了整条门禁」的改动单拎出来，还要再分一次：

| 单位 | 候选的过度验证 | `rust/data/**`（门禁跑得对） |
|---|---|---|
| PR（294） | 4（1.4%） | 4（1.4%） |
| commit（769） | 52（6.8%） | 4（0.5%） |

`rust/data/playbooks/*.md` 被 `include_str!` 编进二进制（`rust/src/data.rs`），
改了它就是改了产物，整条门禁本来就该跑——这一类不是浪费。
剩下那些才是候选；之所以只说「候选」，是因为某个文件到底有没有被测试读，
这个脚本不下结论（例如 `examples/README.md` 确实被 `docs.rs` 读，但读它的 `docs` part
已经在轻路径里了，`code` part 跟着跑才是多余的那一次）。

### 门禁耗时：省下的那一次省得很多，但很少省

| | |
|---|---|
| 整条门禁（`make verify`，含 `cargo build`） | 396 s 挂钟 = **6.60 min** |
| 全部 part 的 CPU 秒数 | 1123 s = 18.7 min（并行加速 2.8×） |
| part 数 | 109；中位数 2 s，均值 10.3 s，21% 的 part 不到 1 s |
| 最长的单个 part（`rsi012`） | 261 s = **4.35 min**，占全部 CPU 秒数的 23.2% |
| 轻路径（`make docs-check`，已编译） | **1.6 s** |

最长的那个 part 是**那一棵树**挂钟的下界，不是这条门禁的下界。那 261 s 里大部分是 `harness rsi reverify`
在重放一份不可能变化的金样本语料（候选只动了 Python，两边编译出同一个二进制），
[#544](https://github.com/Danceiny/harness/pull/544) 让它在那种情况下不再重放。在 `5d07640a` 按同样的口径（含 `cargo build`）重测同一条门禁：
挂钟 322 s = **5.37 min**，110 个 part 共 1057 CPU 秒（并行加速 3.3×），最长的一段 `rsi012` 143 s = **2.38 min**，
占 CPU 秒数的 13.5%；target 预热后同一条闸门是 273 s。记录在 `results/gate-cost-5d07640a.json`
和 `results/verify-5d07640a.log`。剩下的下界是各段之和除以核数，不是其中任何一段。

把两张表合起来：按 PR 算，part 机制的**期望节省约为门禁时间的 4%**
（0.041 × (396 − 1.6) ≈ 16 s/PR）。

### 30% 在哪些模式里才是真正起限制作用的那一项

`cap = min(limits.checks, 30% × (剩余 + 已花))`，所以只有当 `30% × 剩余` 低于模式上限时，
30% 才是起作用的那一项。交叉点 = 模式上限 ÷ 30%：

| 模式 | 剩余时间范围 | 模式上限 | 交叉点 | 30% 起作用的区间占比 |
|---|---|---|---|---|
| overdue | 已超期 | 0 m | — | 不适用（上限为 0，一个 further 检查都不跑） |
| blitz | 0–60 m | 15 m | 50 m | **83%** |
| sprint | 60–240 m | 45 m | 150 m | **50%** |
| standard | 240–1440 m | 180 m | 600 m | 30% |
| deep | >1440 m | 480 m | 1600 m | 约 0% |
| open | 无 deadline | 180 m | — | 永不（`remaining` 为 `None`，cap 就是上限） |

这不是臆测：已有测试 `a_replayed_clock_gives_the_same_modes_limits_and_announcements`
（`rust/tests/time_limits.rs`）正好钉住了几个点——25 h 剩余时 deep 报 `7h30m`
（= min(8h, 30%×25h)，30% 起作用），24 h 剩余时 standard 报 `3h`、
4 h 剩余时 sprint 报 `45m`、1 h 剩余时 blitz 报 `15m`（都是上限起作用）。

### 这个预算够不够跑完一个真实的检查

拿本仓库自己的门禁当「一个真实检查」的单位（6.60 min）：要让 cap 装得下一个，
需要 `30% × 剩余 ≥ 6.6 min`，即**剩余 ≥ 22 min**。

- **blitz**：只有剩余 > 22 min 时装得下（占该模式 63%）；剩下 37% 的区间里，
  30% 的预算连一个门禁大小的检查都放不下。
- sprint / standard：总是装得下。

还有一处实现上的后果值得记下来：`further_item` 在 `left > 0` 时就会**启动**检查，
超时后记为 `not-run`——预算被一个注定跑不完的检查花光了。已有测试
`further_checks_stop_at_the_limit_and_are_said_to_be_not_run` 里的
`stopped after 2s` 就是这个形状。

## 这个测量不能说明什么

- **不能说明 30% 对不对。** 要验证它，需要：真实的 `further = true` 检查、真实的 deadline、
  这些检查的真实耗时、以及「按 30% 截断后漏掉了多少缺陷」。本仓库四样都没有。
- **part 选择率不等于 M2「过度验证」那一行指标。** 页面的 `Over-verified` 是按**风险类**
  定义的（low 类里跑了整条门禁的比例），本仓库没有声明 `[risk.low]`，low 类的改动数为 0，
  那个指标现在是 0/0，无法计算。这里量的是 part，不是风险类。
- **门禁耗时是这一台机器上的一次运行。** n=1，4 核；RSI-006 在 14 核机器上测到的中位数是
  9.92 min（2026-12-21，当时还是 cargo 门禁）。两者不可直接相比。
- **反事实窗口。** `03637275` 之前的提交身上并没有 part 机制，对它们套今天的定义只是
  「如果当时有，会怎样」。

## 复现

```sh
python3 experiments/m2-checks-share/selectivity.py --unit pr
python3 experiments/m2-checks-share/selectivity.py --unit commit --since 03637275
python3 experiments/m2-checks-share/cap_binding.py --unit-cost-minutes 6.6
( time make verify ) 2>&1 | tee /tmp/verify.log
python3 experiments/m2-checks-share/gate_cost.py /tmp/verify.log --wall-seconds 396
```

`selectivity.py` 的分母随历史增长而变，要复现本文的数字请先 `git checkout cd33b7f8`；
`cap_binding.py` 只读 `rust/src/clock.rs`，与历史无关。

`results/` 里是 `cd33b7f8` 上的这一轮：四个 `selectivity-*.json`（摘要；加 `--rows` 可带上每个改动）、
`gate-cost-cd33b7f8.json`、以及门禁原始日志 `verify-cd33b7f8.log`。门禁耗时在 `5d07640a` 上重测了一次
（`gate-cost-5d07640a.json`、`verify-5d07640a.log`）：同一台 4 核机器，`HARNESS_HOME` 用临时目录，
口径与 `cd33b7f8` 那一轮相同（挂钟含 `cargo build`）。`selectivity.py` 的数字没有重测。
