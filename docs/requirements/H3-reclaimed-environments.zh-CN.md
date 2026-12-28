# H3 · 环境被回收

[English](H3-reclaimed-environments.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.3 |
| 跟踪 | [#182](https://github.com/Danceiny/harness/issues/182)、[#104](https://github.com/Danceiny/harness/issues/104) |
| 核对基准 | `bf74eeb6`，2026-12-28 |

**在 Claude Code 里，能证明由会话启动的东西由 hook 登记，会话结束或崩溃后归还。** 其他 Agent 工具里无法把进程对应到会话，仍靠手工登记。
在 Agent 替身下，用真实的 docker 守护进程、真实浏览器和真实 node 进程验证过；还没有跑过真实的 Agent 工具会话（[h3-live](../../experiments/h3-live/README.md)）。

## 需求与范围

任务结束后，机器恢复原样：不留服务、容器、临时目录或工作树。不碰别人的东西，也不丢未提交的工作。

不在范围内：重型任务排队（[#103](https://github.com/Danceiny/harness/issues/103)）；构建缓存（[主机资源](../host-resources.zh-CN.md)）。

## 设计

### 现在怎么工作

- `harness lease add` 登记进程、路径、容器、工作树，或任何带清理命令的东西：占用的是什么、属于哪个任务和检出、到什么时候为止（默认 8 小时）。
  进程连同启动时间一起记录，pid 被复用时不会认错。
- 完成标准里有 `leases` 一项。手工登记的东西还在，任务就不能关闭；hook 登记的不拦。
- `harness gc` 归还三类东西：已过期的、任务已关闭的、本来就不在了的。只会删除工作区、harness home 和临时目录里的路径。
  工作树通过 `git worktree remove` 删除，有未提交改动时 git 会保留。`.gitignore` 点名的内容不会拦住工作树，
  会随它一起删除，归还时说明有多少条这样的路径一并没了。若让被忽略的内容拦住工作树，构建过的检出就再也回收不到任何东西；
  而仅从路径形态上也分不出构建目录和 `.env`。
- `harness gc` 还会**点名、但不碰**自己所站检出里没有任何租约覆盖的工作树——各占多少，以及目录已经不在时说明
  `git worktree prune` 能清掉那条记录。租约、过期证据、陈旧会话记录是 `gc` 回收的那三本账；工程师或 Agent 工具手工
  建的工作树哪一本都不在，于是 `gc` 曾在十五个这样的工作树旁边说「Nothing to reclaim」。git 自己有一本账，`gc` 现在读它。
  也只是读：`gc` 没有登记过的工作树，拿不出「它不是另一个会话的检出」的证据，「只在有证据时登记」既让登记过的可以被回收，
  也同样让没登记的不被碰。这里的检出是项目根目录；没有已 adopt 的项目时，是当前目录所在的那个仓库。由 hook 启动的后台
  `harness gc --auto` 不做这份清点，所以 hook 仍然安静。
- `harness gc` 也删除 harness 自己的一种文件：进程被终止、还没来得及改名而留下的临时文件（[说明](../concepts.zh-CN.md#租约与回收)）。
- hook 会自动登记和回收，时机见下表。回收在后台以 `harness gc --auto` 运行，`[resources] auto_reclaim = false` 可以关闭。

| 时机 | 做什么 | 需要什么证明 |
|---|---|---|
| 命令执行后 | 把后台进程、容器和工作树登记到手头任务 | 进程带有本会话的编号，或 `docker run -d` 打印了容器 id，或 compose 在命令所在目录列出该容器且它在会话开始后创建，或工作树由本会话创建 |
| 会话结束 | 在后台归还 hook 登记的东西 | 租约写明属于本会话 |
| 会话崩溃 | 任何会话的下一次 hook 负责归还 | Agent 进程已经不在 |
| 过期或任务已关闭 | 手工登记的也归还，路径和带清理命令的除外 | 租约本身 |
| 磁盘或负载超过阈值 | 提醒一次，指出登记物占用最多的任务 | 实测值 |

证明不了归属的列为「未知」，不动它。无论以什么身份运行，都不向 1 号进程和当前命令的祖先进程发信号。

### 目标方案

凡是能传递会话编号的 Agent 工具都做到同样的效果，并在真实会话和真实容器引擎上看到结果。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 有证明才登记 | 按名字或端口猜 | 误杀一次别的会话的数据库，比忘掉十个服务代价更高 |
| 在后台归还 | 在 hook 里归还 | 停止一个进程可能要几秒，hook 等不起 |
| 保留的东西说明原因 | 强制删除 | 未提交的工作找不回来 |
| 自动登记的租约不拦任务关闭 | 和手工租约用同一道闸门 | 否则要先删工作树，才能完成里面的工作 |

### 失效情形

- **工具自己转入后台**（构建服务、终端复用器）。可能还在为别人服务。列为未知，不动。
- **Agent 工具不传递会话编号。** 在那里什么都找不到，仍靠手工登记。
- **服务要留到会话之后。** 由 Agent 手工登记更长的时间。
- **归还失败。** 租约连同原因保留，稍后再试。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 找出会话留下的东西、在后台归还、告警 | [reclaim.rs](../../rust/src/reclaim.rs) | `note_processes`、`note_command`、`kick`、`take_notice` |
| 记录、判断是否到期、归还 | [leases.rs](../../rust/src/leases.rs) | `add_in`、`due`、`release`、`held_for` |
| 删除和发信号的安全限制 | [leases.rs](../../rust/src/leases.rs) | `may_delete`、`stop_process`、`never_signalled`、`release_worktree` |
| 进程祖先关系 | [lineage.rs](../../rust/src/lineage.rs) | `ancestors`、`proc_stat`、`alive` |
| 拦住任务关闭的检查项 | [tasks.rs](../../rust/src/tasks.rs) | `held_for`、`forget_gone` |
| 命令 | [gates.rs](../../rust/src/commands/gates.rs) | `cmd_gc`、`stale_sessions` |
| 点名没有租约覆盖的东西 | [gates.rs](../../rust/src/commands/gates.rs) | `unleased_worktrees`、`standing_checkout`、`say_unleased` |
| 命令执行后、停止时和会话结束时 | [hooks.rs](../../rust/src/hooks.rs) | `note_started`、`note_left`、`session_end` |
| 本页自己那份工作树位置清单 | [docs.rs](../../rust/tests/docs.rs) | `worktree_sites`、`the_h3_page_names_every_place_the_product_makes_a_worktree` |

### 产品在哪里创建工作树，又在什么时候给它上租约

2026-12-28 从 `rust/src` 数出来，不含测试模块。harness 自己创建的临时工作树都有租约;其中两处是在工作树已经存在之后
才上租约，所以这中间崩溃一次，就会留下一棵哪本账上都没有的树。

| 位置 | 创建什么 | 租约 |
|---|---|---|
| [correct.rs](../../rust/src/correct.rs) | 一次更正用的临时树 | 在 add **之前**拿，add 失败则归还 |
| [rsi.rs](../../rust/src/rsi.rs)（`rsi rollback`） | 一棵 detached 临时树 | 在 add **之前**拿 |
| [rsi_seeds.rs](../../rust/src/rsi_seeds.rs)（`export_tree`） | 一棵 detached 临时树 | 在 add **之前**拿，add 失败则归还 |
| [evolve/mod.rs](../../rust/src/evolve/mod.rs)（`replay_one`） | scratch 目录下的一棵临时树 | 在 add **之后**才拿 |
| [lanes.rs](../../rust/src/lanes.rs)（`lane start`） | 这条 lane 自己的工作树 | 在 add **之后**才拿，而且只在还没有租约指向它时 |
| [rsi.rs](../../rust/src/rsi.rs)（`make_sample`） | 它搭出来的样例仓库里的 `candidate/` | **没有**:那个目录是用户在命令行上指名的，而且那棵工作树属于那个样例仓库，不属于当前 checkout |

此前的一次清点说有五处、点名了其中三处。它漏掉了 `correct.rs`、`rsi_seeds.rs` 和 `evolve/mod.rs`——其中两处恰恰是
在 add 之前就上租约的，所以那次清点是往「harness 更糟」的方向错的。上面这份是按参数列表搜出来的，而不是按它周围的
提示字符串——后者正是上次清点匹配到的东西。

### 剩余工作

1. 每种 Agent 工具跑一次真实会话。完成标准：一次真实会话结束后什么都不留。
   [`live-claude.sh`](../../experiments/h3-live/live-claude.sh) 是 Claude Code 的版本；还没有运行，因为它需要一个不弹权限确认的会话。
2. `evolve/mod.rs` 的 `replay_one` 和 `lanes.rs` 的 `lane start` 是在工作树已经存在之后才上租约。完成标准：像 `correct.rs`
   和 `rsi_seeds.rs` 那样先上租约再创建。这两次调用之间的窗口，在进程外没有任何测试能看见，所以这是一个关于顺序的论证，
   不是测出来的失效：目前没有任何已知案例是这样留下残留的。而且这个窗口里留下的树仍然是当前 checkout 的 linked
   worktree，所以在那个 checkout 里跑 `harness gc` 就会点名它，哪怕没有租约——2026-12-28 用 harness home 的 scratch
   目录下的一棵工作树实测过。于是这件事是「整洁」而不是「窟窿」：代价是少了一次不需要人介入的回收，而不是留下一棵没人
   找得到的树。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 遗留 | 会话结束 5 分钟后仍在的进程、容器和工作树 ÷ 该会话启动的全部 | 不超过 5% |
| 误回收 | 被回收、但属于其他会话或含未提交工作的东西 | 0 |
| 未知 | 列为未知的东西 ÷ 启动的全部 | 按 Agent 工具分别报告 |
| hook 增加的耗时 | 有无登记时 post-tool hook 的 p95 之差 | 不超过 5 毫秒 |

### 用例

| 用例 | 预期 |
|---|---|
| `nohup server &`，然后会话结束 | 服务已停止。用 Agent 替身验证，已成立 |
| Agent 被杀 | 任何会话的下一次 hook 归还该服务。用替身验证，已成立 |
| 反例：pid 被别的程序复用 | 不动它，只删记录。现在已成立 |
| 反例：工作树有未提交的改动 | 保留并说明原因。现在已成立 |
| 只有被忽略内容变脏的工作树 | 归还，并在归还信息里说明有多少条被忽略的路径一并没了。已实测，现在已成立 |
| 反例：以 root 运行，租约指向 1 号进程 | 拒绝，不发信号。现在已成立 |
| 并行会话的进程 | 不登记，不动 |
| `docker run -d`，然后会话结束或 Agent 被杀 | 容器消失；会话外启动的容器照常运行。真实 docker、Agent 替身下已成立 |
| `docker compose up -d`，项目里有一个服务在会话前就在跑 | 本次创建的服务消失，早先那个照常运行。真实 docker compose v5.8.1、Agent 替身下已成立 |
| 无头浏览器、监听进程、会派生 worker 的开发服务器，然后会话结束 | 它们下面的进程全部消失，浏览器的辅助进程也在内；会话外的开发服务器照常运行。Agent 替身下已成立 |
| 磁盘一小时内两次超过阈值 | 只提醒一次 |

### 已经跑过什么

2026-12-24 在 Linux 上以 root 运行，PR #253 与 `main` 合并后：`make verify` 通过。其中包括涉及 1 号进程的 golden 租约用例，
以及 `rust/tests/reclaim.rs`：在 Agent 替身下启动真实的服务和工作树，再让会话结束或崩溃。容器只测试了命令行和输出，macOS 只测试了进程列表的解析。
较早的一次本地替身实验中，三个任务关闭并运行 `harness gc` 后，
闲置的已登记进程从 9 个降到 0（[HOST-104](../../experiments/host-104/README.md)，2026-12-23）。

2026-12-28，在 Agent 替身下用 docker 29.10.2、Chromium 1243 和 node 22 运行（[h3-live](../../experiments/h3-live/README.md)）：
会话启动的容器和服务，在会话结束后、以及 Agent 被杀后另一个会话的第一次 hook 运行后，都已消失；`docker compose up -d` 创建的服务也消失了，而项目里会话前就在跑的服务照常运行。这次运行起初发现，一个在会话开始的同一秒、但早于会话
创建的容器被当成了会话的：开始时间只记到秒，所以现在容器要晚一秒以上才算；无头浏览器、监听进程和
开发服务器的 14 个进程在会话结束后全部消失。会话外启动的容器和开发服务器照常运行。CI 现在在 Linux runner 上跑这三个脚本。

2026-12-28，在一台繁忙的 Mac 上，在新的租约登记表刚以临时文件名出现时终止 `harness lease add`。先发 SIGTERM、1.3 秒后发 SIGKILL（Claude Code 2.1.288
对超时的 hook 就是这样做的）：0.2.14 的 9 次登记全都丢失或只记了一半，改动后的 8 次全部完整。直接发 SIGKILL（Codex 0.160.0 的做法）：两个版本都有
7 次留下文件（分别共 10 次和 11 次），由 `harness gc` 删除。登记了 120 个进程时，命令执行后的 hook 在 0.2.14 里要 15.5 秒，改动后 7.4 秒；没有登记时
是 7.2 秒和 5.0 秒（各 6 次的中位数，两个版本轮流运行）。时限是 10 秒，所以在这么忙的机器上，hook 仍可能超时。

### 说明不了什么

没有人统计过真实会话会留下多少东西，所以第一个指标没有基线。隐藏了来源的进程，看上去和人自己启动的没有区别。

## 待决问题

- 容器里写过数据时要不要保留？现在会连同数据一起删除，文档写明了这一点。建议在启动它的会话提示里点名该容器。
