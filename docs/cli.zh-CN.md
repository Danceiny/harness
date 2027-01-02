# 命令参考

[English](cli.md)

```text
harness [-C <dir>] [--project <id>] <command> [<args>]
```

不带参数运行 `harness` 会打印总览；`harness <command> --help` 解释一个命令及其全部选项。`-C <dir>` 相当于在该目录启动。`--project <id>`（写在子命令之前）让这条命令针对某个已登记的项目，供不在任何仓库内的 shell 使用。工程师和任务板是机器级的、跨仓库的 → [概念](concepts.zh-CN.md#项目与工程师主目录)。本页列出所有命令及其用途；选项以帮助文本为准。

## 退出码

脚本、hook 和其他工具据此分支。

| 码 | 含义 |
|---|---|
| `0` | 完成、同意、允许 |
| `1` | 错误：请求或设置有问题 |
| `2` | 未完成：完成标准有未通过项（`dod check`、`done`）——或来自 hook 的拒绝 |
| `3` | 等待人的批准 |
| `4` | 否：被拒绝、撤回或过期——或该命令属于人而 Agent 运行了它 |
| `64` | 用法错误 |

`harness prove -- <command>` 返回它所运行命令的退出码。`harness x <operation>` 也一样——或者当操作需要尚未获得的批准时返回 `3` / `4`。

有些命令是**人的**：它们改变谁能做什么，所以当运行的 shell 属于 Agent 工具时会被拒绝（退出码 `4`）。下文中标记为*人的*。→ [授权](authorization.zh-CN.md#agent-不能做什么)

## 启动

| 命令 | 做什么 |
|---|---|
| `harness setup` | 创建本机工程师：身份、策略、记忆。再次运行保留已有内容；`--force`（*人的*）重写身份 |
| `harness engineer record` | 本机每位工程师在各领域、各层级做成过什么，来自已关闭的任务；用 `--area` 和 `--layer` 问谁做过这样的事 → [关闭记录](record.zh-CN.md#谁做过这样的事) |
| `harness engineer as` | 这位工程师的角色；由*人*选择（Agent 要加 `--from M-n`） → [工程基本功](fundamentals.zh-CN.md#选择角色) |
| `harness project list` | 这位工程师知道的项目：工程师主目录里的注册表，以及 `projects/` 下未登记的（仅有状态的）目录（标为 unregistered）；当前项目带标记；`--json`（`harness.projects/v1`） |
| `harness project add` | 在项目注册表里登记一个仓库：`harness project add <path>`（`--id`、`--name`）；id 和名称取自它的契约或自动派生 |
| `harness project remove` | 把项目移出注册表。它的状态（`projects/<id>/`、证据、任务）保留 |
| `harness project use` | 把某个已登记项目设为当前项目，用于在仓库外运行的命令；`--none` 清除 |
| `harness project current` | 当前项目，或说明未选择（`--json`） |
| `harness init` | 采用所在仓库：找到验证命令，写入 `.harness/project.toml`；找到的测试级别写成注释草稿，缺失的列出来；并在项目注册表里登记它。`--accept`（*人的*）按现状接受被放松的项目契约 |
| `harness integrate` | 把 harness 接入本机 Agent 工具；`--list`、`--dry-run`、`--scope`；`--remove`（*人的*）。无法读写某文件时会点名并原样保留（退出码 1）；其他工具仍然接入。在仓库之外，user 作用域工具照常接入，仅 project 作用域的工具（`dsh`）被跳过并说明原因；没有项目时显式 `--scope project|local` 仍然报错 |
| `harness doctor --features` | 在初始化的项目中用 JSON 查看生效的提问记忆、反馈候选、规划提示、工具审计、快照压缩和其他本地开关。宿主接线请另用常规检查。 |
| `harness doctor` | 检查一切：运行时、工程师、策略、项目、Agent 工具、分层、桥。写明 `PATH` 上的 `harness`、它的版本以及其安装凭据说它来自发布 tag 还是某次构建；当该二进制比当前 checkout 的 `rust/Cargo.toml` 旧时发出警告。能读到 Claude Code 的 `disableAllHooks: true` 时报告该键。项目固定 `[packs]` 时，报告固定版本的副本是否已同步、manifest 是否有效（以及声明的 domain / stack id 能否解析）。失败时退出 1 |
| `harness whoami` | 这位工程师是谁 |
| `harness worker` | Worker 记录（`harness.worker/v1`）：一个在执行它的 Agent 工具变化时仍保住负责人、组织、预算余额、交付物、未完成项和执行历史的席位。`init` 写入它（`--org`、`--owner`、`--round`）；`show` 读取它（`--json`、`--worker`）；`use` 追加一次带版本的执行（会话：`HARNESS_SESSION`，否则取命令上方记下的 Agent 会话，否则不记）；`deliver` 在一个交付键下记录内容寻址的交付物，并把该键在 worker 的轮次里标为有效，只标一次；`check` 校验它，并为每个交付物与每次执行说明其证明是在本机、在本机读不到的某个证据库里，还是哪里都没有；`migrate` 从旧 Engineer 数据派生一个 → [worker 记录](worker-record.zh-CN.md) |
| `harness version` | 版本 |
| `harness followup request` | [发起一次追问请求](followup.zh-CN.md) |
| `harness followup stream` | [在同一项目和身份下逐行处理本地请求](followup.zh-CN.md) |
| `harness followup serve` | [处理一次已认证的团队请求](followup.zh-CN.md) |
| `harness followup tick` | [处理到期刷新和补投](followup.zh-CN.md) |
| `harness self path` | harness 安装在哪里 |
| `harness self update` | 立即升级。安装好的发布版在你使用时会自己升级 → [自动升级](updates.zh-CN.md) |
| `harness self changes` | 上次升级改了什么；`--short` 只看当时提示的那几行 |
| `harness self rollback` | 退回上次升级之前的版本；那个版本不会再自动装上 |
| `harness self trial` | 用这个版本做事的情况，和上一个版本对比 → [先在一台机器上试](updates.zh-CN.md#先在一台机器上试) |
| `harness self vouch` | 让等着这位工程师的机器装上这个版本；由*人*决定（Agent 要加 `--from M-n`）。`--withdraw` 收回 |
| `harness self refresh` | 把已经接入的 hook、约定和技能更新到当前版本；每次升级都会运行它 |

## 工作

| 命令 | 做什么 |
|---|---|
| `harness brief` | 当前状况：任务、时钟、未完成项、等待人的事项。`--mode trimmed` 选择裁剪版式。当 `PATH` 上的 `harness` 比它所在的 checkout 旧时，写出两个版本号（→ [会话简报](concepts.zh-CN.md#会话简报)） |
| `harness board` | 所有打开的任务及其理由：先是正在发生的损害，再是人说过的顺序，然后按 severity 和优先级；`--team` 加上本机所有工程师，只读；`--json` 输出[供其他程序读取的快照](#供其他程序读取的-json) |
| `harness summary export` | 预览（默认，不写任何文件）或导出本工程师的只读团队进展汇总（`harness.team.summary/v1`）供其他机器读取：未完成事项、截止时间、阻塞、待决定事项和证据编号（`--out FILE`、`--json`；`--dry-run` 即使给了 `--out` 也只预览）→ [跨机器的团队进展汇总](concepts.zh-CN.md#跨机器的团队进展汇总) |
| `harness summary merge` | 把多台机器的汇总文件合并成一份文件，按延期风险和待决策排序，标出每份的来源 `generated_at`，较早于 `--stale-after`（默认 `24h`）的来源标为不是最新（`--out FILE`、`--json`）→ [跨机器的团队进展汇总](concepts.zh-CN.md#跨机器的团队进展汇总) |
| `harness incident` | 用一个事实新建事故并请人宣布；不带参数时显示当前生效的事故和已准备的步骤 → [工程基本功](fundamentals.zh-CN.md#事故期间) |
| `harness task debt` | 把留到以后的事建成有期限、有代价说明的任务；有提交去掉代码里的标记后才能关闭。不带内容时，列出这里欠下的事 → [工程基本功](fundamentals.zh-CN.md#留到以后的事) |
| `harness task improve` | 把以后要改进的做法建成有期限的任务 → [工程基本功](fundamentals.zh-CN.md#复盘) |
| `harness task needs` | 写明一个任务要等另一个完成；对分叉使用时给兄弟分叉排先后并拒绝循环；`--drop` 取消 |
| `harness plan show`、`harness plan save`、`harness plan review`、`harness plan check` | [读取、修订和独立复核同一份 Markdown 计划](planning.zh-CN.md) |
| `harness task plan` | 拆解后的任务：谁承接什么、什么决定日期、哪里有风险、哪些块还在等谁；`--all` 汇总所有未关闭任务里需要你处理的 → [工程基本功](fundamentals.zh-CN.md#拆解) |
| `harness task rollout` | 用一页说明这次发什么、还缺什么 → [工程基本功](fundamentals.zh-CN.md#上线之前) |
| `harness task watch` | 留下一个任务，到期提醒查看上线效果 |
| `harness clock` | 还剩多少时间，以及这改变什么 |
| `harness task new` | 普通任务默认 P2。用 `--why-important` 说明交付承诺。不可错过的窗口用 `--critical-at <ISO 时间戳>` 指定最晚开始时间，配合 `--due` 和 `--why-urgent`。其他选项有`--dod`、`--signer "<谁>"`（由谁签收 `--dod` 项）、`--check "TEXT :: COMMAND"`、`--urgent`、`--important`、`--from M-n`、`--for <audience>`（谁读它的报告）、`--layer <task\|module\|system\|cross_org\|platform\|company>`、`--severity <class>` 与 `--severity-evidence "<事实>"`（高于阶梯最低级的等级必须给出事实）。`--why-urgent` 与 `--why-important` 保留 200 字符（从末尾截断）；更长的理由仍以截断后的形式存储，但命令会说明丢了多少字符。`--from-session` 用[过去的会话](sessions.zh-CN.md#转成任务)建任务。 |
| `harness task list` | 按优先级列出任务 |
| `harness task show` | 显示一个任务 |
| `harness task card` | 一页需求卡：范围、验收项、决定、未决疑问、变更，以及还没人说清的内容 |
| `harness task focus` | 在当前检出拿起一个任务（每个检出一个手头任务：兄弟工作树各有各的）。让另一个活动任务让位由人决定：`--from M-n` 指名他们如此说的消息。目录没了的任务会[换到这里](concepts.zh-CN.md#任务) |
| `harness task detach` | 把当前会话（`HARNESS_SESSION` 或 `--session`）从任务上解绑，不改变全局任务状态 |
| `harness task pause` | 放下任务；它留在看板上。人的决定：在终端，或用 `--from M-n`。交接里没写下一步时拒绝（`harness checkpoint --next`） |
| `harness task block` | 说明任务走不动、需要人提供什么，并可选 `--recommend` 给出你建议的选项/默认值，以及 `--ask <id>` 指明承载阻塞的已发请示（草稿、未知、已答复或已撤回的请示会被拒绝）。高于阶梯最低级的任务还必须至少给出一条 `--tried "<在自己权限内已经尝试过的路径>"`（可重复）和 `--why-human "<为什么只有人能推进>"`。交接里没写下一步时拒绝（`harness checkpoint --next`）。 |
| `harness task unblock` | 重新拿起被阻塞的任务（已有手头任务时排队） |
| `harness task cancel` | 取消任务。像暂停一样是人的决定——但由 Agent 创建且从未开始的排队任务除外；分叉也例外：Agent 写明 `--why` 即可了结该分叉，让父任务得以关闭，理由会写进父任务的交接 |
| `harness task due` | 设置或清除截止时间。把留到以后的事再往后推，要写 `--why` |
| `harness task edit` | 修改标题、目标、最晚开始时间（`--critical-at`）、紧急度、重要度、各自的理由（`--why-urgent`、`--why-important`，保留 200 字符，超长从末尾截断并由命令说明丢了多少）、损害状态（`--harm now\|possible\|none`）、读者（`--for <audience>`）、层级或 severity（`--severity <class> --severity-evidence "<事实>"`；`--severity none` 清除） |
| `harness task order` | 把人自己定的顺序放上看板：依次写任务 id；`--from M-n` 写明是哪条消息（Agent 必须写），`--clear` 取消 |
| `harness task depth` | 单个任务按 `light`、`full` 或 `deep` 验证，不受项目风险等级限制；`auto` 恢复。少验需要人的消息：`--from M-n` |
| `harness task escalate` | 记录根因位于该任务层级之上（`--layer <above> --why "<the root cause>"`）；在任务提升到该层级或向该层 owner 发送请示之前不能关闭 |
| `harness task move` | 把已经开始的任务换到干活的检出：在同一仓库的另一棵工作树里运行 `harness task move --here`。从哪里算起由 harness 从历史里读；`--why` 写明留下的东西为什么不用计入 → [每个检出一个手头任务](concepts.zh-CN.md#任务) |
| `harness task transfer` | 把未关闭任务移交给本机另一位工程师：记录移到对方主目录，owner 改变 |
| `harness task export` | 把一个任务写成可移植任务包（`harness.task.bundle/v1` JSON）：记录、交接、请示及其引用的证据记录，每个文件绑定 SHA-256（`--out FILE`，默认 stdout）。`--with-forks` 还会带上该任务未完成的分叉，各自带交接、请示和证据（已关闭的分叉不带）。先列出将带走的每个文件及大小；发现常见敏感内容时拒绝导出并指出位置，绝不回显内容；人可用 `--allow-sensitive S-…` 逐项放行（记入任务包）。默认**不**带原始日志，需要 `--with-logs`：每条记录仍带命令、退出码、提交以及日志的 SHA-256 与大小。不携带租约、授权、焦点指针、其他任务、记忆、收件箱、日志、产物或工程师身份/策略 |
| `harness task import` | 把任务包导入本工程师主目录（`--to <engineer>` 给本机另一位工程师，`--root PATH` 指定本地检出）：校验 schema、任务 id 和每条证据摘要，把 `root` 重指向本地检出，放置任务包携带的分叉并打印下一个就绪的块，拒绝用不同内容覆盖已存在的任务 id（父任务或分叉）或证据。任务包未携带原始日志的记录写为「原文未附带」，不算已核对：`harness evidence show` 会显示 `raw output not carried` |
| `harness dod list` | 该任务的完成含义，包括项目的 `[[dod.item]]` 中声明了签收人的项及其在本任务上的签收状态 |
| `harness dod add` | 添加验收项，可选带 `--check <command>`；由指定的人或角色签收时用 `--signer "<谁>"` |
| `harness dod rm` | 移除任务自己的项，带 `--why`：保留在记录中，关闭时展示 |
| `harness dod attest` | 为命令无法证明的项做证明，`--evidence` 要指明一次通过的运行（`E-…`）或人的消息（`M-…`）；`--quote` 写出其中能说明这一项的原话（P6 及以上引用运行时要写，没写层级的任务也要） → [签收](fundamentals.zh-CN.md#签收) |
| `harness dod waive` | 豁免一项，记入档案，带 `--why`；可选 `--until <when>`（到期后重新打开该项并留下一个后续任务）、`--compensate "<control>"` 和 `--because <class>`（优先级阶梯上的等级）。`harness dod waive risk` 豁免高风险改动的检查，只有人能做 |
| `harness dod check` | 评估所有项。只有全部通过才退出 0；`--json` 供工具使用 |
| `harness done` | 关闭任务：运行整套完成标准，仅在通过时关闭 |
| `harness checkpoint` | 在任务交接中记录进展。`--next "<line>"` 会把这一行写到「## Next steps」的最前面——接手的人下一步做什么——原有内容按顺序留在它下面（`--sync` 仅为兼容保留；不会提交任何东西） |
| `harness handoff` | 打印交接；`--check` 检查它是否可移植 |
| `harness sync` | 空操作：任务记录和交接只保存在工程师主目录，永不提交。用 `harness task export` / `harness task import` 迁移任务 |
| `harness inbox list` | 尚未归类的人的消息。`--all` 列出全部记录，并标出不是人写的 |
| `harness inbox show` | 完整查看一条消息 |
| `harness inbox add --summary "<summary>"` | 无钩子时补录脱敏摘要，仅保存在本地，不能代表用户叫停或决策。 |
| `harness inbox triage` | 说明一条消息是什么：task、change、question、decision、feedback、stop、other。`--kind task` 需要 `--task <id>`（或 `harness task new --from M-n`）；没有时退出 1，消息保持未处理。新反馈必须选 `--scope personal`、`--scope task` 或 `--scope project`。项目要求需用 `--rule` 引用仓库规范或测试，详见[概念](concepts.zh-CN.md) |
| `harness ask add` | 把别人要做的事记为草稿；`--default` 表示这是由对方拍板的疑问，并写明答复前先怎么做 |
| `harness ask list` | 任务的请示，最早的在前（`--json`） |
| `harness ask send` | 发送草稿请示——`--channel notify\|human\|other`，或用 `--channel engineer --to <engineer>` 发给本机另一位工程师（对方 worker 属于另一组织时拒绝，退出码 4）。不写编号时发出该任务的全部草稿 |
| `harness ask answer` | 记录对方的答复或所做的事；`--from M-n` 指明答复所在的消息 |
| `harness ask reply` | 回复本工程师邮箱里的同伴请示；回复会送回提问方。另一组织的同伴邮件不列出、不显示，回复它被拒绝（退出码 4） |
| `harness ask board` | 所有已发送但未答复的请示，按任务 |
| `harness ask withdraw` | 请示不再需要：说明原因 |
| `harness ask followup` | 跟进已发出的请示：联系了谁、对方说了什么（`--note`）；`--by <when>` 约定新期限 |
| `harness ask reschedule` | 为已发出的请示约定新期限（`--by <when>`）；旧期限不再提醒，新期限到期后提醒一次 |
| `harness intake` | 从目标、完成条件和证据起草任务；`--commit` 创建它 |
| `harness decision show` | 展示任务的微变更账本（dawn show-work） |
| `harness decision record` | 记录一条微变更（动作 / 判定 / 证据） |
| `harness decision resolve` | 处理最近一条待决事项（`keep` / `discard`） |

## 证明

| 命令 | 做什么 |
|---|---|
| `harness verify` | 运行项目验证门禁，记录为证据。声明了 `[[gates.part]]` 时只运行所读文件有变化的部分；`--whole` 全部运行。输出会写明运行了哪些部分、哪些沿用之前的通过记录及原因；改为运行整条门禁时会点名原因（当前检出尚无通过记录、未知路径、待确认的契约变更、混合部分、显式 `--whole`）。开发时用 `--part ID` 单独检查一个已声明的部分，显示为 `check`，结果不能抵扣门禁。`[[gates.input]]` 和脏子模块扩展缓存键；同一键的第二个进程加入运行；`live = true` 的部分总是运行。人尚未接受的契约变更按仍然生效的条款运行整条门禁。`--workspace <sandbox>:<name>` 在挂载处验证一个 [LayerFS Commit](integrations.zh-CN.md#验证一个-commit本机或-sandbox)；`--publishable` 还检查验证过的内容能否进入 main（[LayerFS Commit](integrations.zh-CN.md#发布前检查) 或 [git 推送](authorization.zh-CN.md#推送到受保护分支)），并给出命令。门禁占用一个整机重型槽位和一个位置槽位。本次运行期间写入、匹配 `project.toml` 中 `[evidence] artifacts` 的文件会随记录保留 |
| `harness queue status` | 显示本位置的门禁槽位：持有者、等待者、pid 和进程组 |
| `harness queue run` | 在整机重型槽位和位置门禁槽位里运行重命令：`harness queue run -- <command>`。按 Ctrl-C，或对 `harness queue status` 显示的 pid 执行 `kill`，命令会一起停下并放出槽位 |
| `harness prove` | 运行任意命令并保留输出作为证据：`harness prove -- <command>` |
| `harness evidence list` | 手上项目的最近运行（`--json`）：工作目录所在仓库、`--project <id>` 或当前项目；`--all` 跨所有项目，`--task <id>` 只看一个任务（已经不在这里的任务要给完整编号）。在仓库外且没有当前项目时说明情况并以 0 退出 |
| `harness chain` | 画出交接里的调用链连同它停下来的地方，并核对时间、重试和形状（有问题时以 2 退出）；`--from <file.py>:<函数>` 从 Python 代码起草表格，含强弱；`--against <file.py>:<函数>` 指出代码和表格不一致的地方 → [调用链](configuration.zh-CN.md) |
| `harness timeline` | 把提交、有记录的运行、事件，以及导入的部署、配置或日志文件放到同一个时钟（UTC）下，每条都带来源；没人记录的时段写 `no data` → [发生了什么，为什么](concepts.zh-CN.md#发生了什么为什么) |
| `harness upkeep` | 没人提但已到期的事：旧的锁文件、在同一提交上既通过又失败的检查，以及 `[[upkeep]]` 里声明的事；每条都有依据和建任务的命令；它不执行也不建任务 → [日常维护](fundamentals.zh-CN.md#日常维护) |
| `harness review` | 把别人的改动放到一页上：`harness review <分支>`、`<base>..<tip>`，或 `-t <任务>`。列出分量重的文件、改了或少了的测试、作者的说法、还不知道的事，以及由此产生的问题。不运行，也不检出 → [读别人的改动](fundamentals.zh-CN.md#读别人的改动) |
| `harness judge` | 开工前要回答的问题：`worth`、`budget`、`who`，站在任务的层级或 `--layer` 指定的层级看。写上其中一个，或 `option`、`test`、`turn`，就只看那个岔口；标题没对上场景时，用 `--scene` 自己选。每个问题附上已有的事实 → [判断力](fundamentals.zh-CN.md#判断力) |
| `harness judge take` | 把某个岔口的回答和依据（`--why`）记在任务旁边。Agent 的是建议；人的（`--from M-n`，或在自己的终端里）为准。用在 `budget` 上时，`--stop-at` 写明何时重新想一想 |
| `harness bet add` | 写下一个选择、放弃了什么（`--over`）、预计会看到什么（`--expect`）、哪天回来看（`--in`）→ [判断力](fundamentals.zh-CN.md#判断力) |
| `harness bet list` | 现在该回头看的、还没到日子的，以及已有结果的 |
| `harness bet settle` | 说出一条的结果：`--held`、`--missed` 或 `--unclear`，并写明看到了什么（`--saw`） |
| `harness hypothesis add` | 写下一个可能的原因，以及它预测什么（`--predicts`） |
| `harness hypothesis confirm` | 用两次结果不同的运行证实：一次有这个原因（`--with`），一次没有（`--without`） |
| `harness hypothesis refute` | 用一次运行或一条记录（`--by`）证伪 |
| `harness hypothesis list` | 列出所有假设、各自的预测，以及由什么得出结论 |
| `harness interrogate` | 只读审查：每条断言都要引用一次失败运行 |
| `harness correct` | 在坏树和好树上重放检查；先红后绿后 `--promote` |
| `harness evidence show` | 一次运行：什么、在哪、在哪个提交上，其命令所运行脚本、make 目标或 package 脚本的内层 argv，输出末尾（`--log` 查看全部，`--json`），以及记录是否仍是当时写下的内容：不是时以 2 退出 |
| `harness evidence mirror` | 把一条记录脱敏后复制到本机之外：`--to <dir:/路径\|命令>`（默认 `[mirror] target`）；`--flush` 重试排队记录；`--verify` 按 `MIRROR.json` 的摘要核对本地镜像副本。镜像失败不影响本地记录，只进入队列 |
| `harness tools` | 组织、工程师和项目的操作：各自执行什么、需要什么批准、怎么预演、怎么撤销（`--json`） |
| `harness x` | 运行已登记的操作：经过授权、有记录。名称前加 `--dry-run` 则执行它声明的预演 |
| `harness testbed list` | 本项目和本工程师可用的可验证环境提供方 → [H8](requirements/H8-verifiable-environments.zh-CN.md) |
| `harness testbed discover` | 提供方有哪些实例 |
| `harness testbed identify` | 提供方读出的实例取值，带版本号（`--key`、`--instance`） |
| `harness testbed conform` | 对提供方跑一致性测试，输出它达到的级别（L0 到 L4） |
| `harness testbed ledger` | 任务还占着哪些认领、还有哪些副作用没撤销；两者都清空才能关闭 |
| `harness testbed resolve` | 现在就读出每个项目检查项对环境的要求：已就绪的、缺口、为只有人能给的东西起草的请示。`harness task new` 也会做 |
| `harness testbed claim` | 在资源自己的系统里认领单用资源，各自拿到防护令牌，要么全部认领要么一个不占（先请示） |
| `harness testbed unclaim` | 退回认领 |
| `harness testbed act` | 通过提供方驱动业务场景（先请示）；它报告的每个副作用都会挡住任务关闭 |
| `harness testbed compensate` | 通过提供方撤销一个副作用（先请示） |
| `harness testbed schema` | 输出提供方协议的 JSON Schema：`request`、`response` 或 `manifest` → [协议](testbed-protocol.zh-CN.md) |
| `harness testbed serve` | 作为内置桥接器充当提供方，写在清单的 `command` 里：`harness testbed serve k8s-lane --baseline staging` 用 `kubectl` 读泳道（`--context`、`--kubectl`），加 `--cluster` 则读写一个集群快照文件 |

用 `harness dod add "<item>" --signer "<谁>"`（或 `harness task new … --dod "<item>" --signer "<谁>"`）建的验收项由那个人关闭：在 Agent 会话里，`harness dod attest`、`harness dod waive` 和 `harness dod rm` 对它都会拒绝并说明该找谁，因此没有他们，`harness done` 关不掉任务。项目的 `[[dod.item]]` 也可以写 `signer = "<谁>"`（带不带 `run` 都行），它的签收记录保存在任务上，由人在自己的终端或已登记渠道运行 `harness dod attest <项 id> --evidence "…"`。他们从自己的终端或已登记的聊天桥签收，记录保留被当作他们的身份、渠道、时间、所看内容的版本（项的文字以及评审文件的快照摘要）和提交；内容变化或签收之后的提交都会让它失效。这能证明和不能证明什么，见[授权](authorization.zh-CN.md#它拦不住什么)。

用 `harness prove --jobs 2 --check 'make lint' --check 'make test'` 一起跑独立检查。只组合能在同一工作目录互不干扰的 shell 命令。默认串行，最多八路。每项单独计时（`--timeout` 以分钟计），各有证据编号和日志，可用 `harness evidence show <id> --log` 阅读。超时的检查会连同它启动的一切一起停下，按 Ctrl-C 则全部停下。某项失败后其余项照跑。回执按命令顺序列出，退出码取这个顺序里的首个非零值。需要实时输出、`--artifact` 或 `--on-read` 时用单命令形式。

`harness prove --on-read hw='cat /sys/…/revision' --on env=staging -- <command>` 记录提交之外这次运行测的是什么：命令读出的值（`--on-read`，连同命令一起保留），或你声明的值（`--on`，记为声明）。用 `harness dod add "<断言>" --on hw=B` 建的检查项，只有记录了 `hw=B` 的通过运行才能证明它。

当命令与项目验证命令完全一致时，`harness prove` 遵守项目超时限制，也可以指定更短的时间。在同一工作区上验证通过且内容未变时，`harness verify` 和 `harness done` 会复用该证据。请直接运行验证命令。包含其他操作的包装脚本只保留自身的执行记录。

## 授权

| 命令 | 谁 | 做什么 |
|---|---|---|
| `harness auth check` | 任何人 | 这个操作需要批准吗？不改变任何东西。单个参数会被当作整条命令行（`'cd pkg && npm publish'`）；多个参数是同一命令的多个词 |
| `harness auth request` | Agent | 在绊线抓不到的不可撤销操作前请示 |
| `harness auth wait` | Agent | 阻塞直到请求被答复；Agent 最多等到[时间模式](concepts.zh-CN.md#时钟)允许的时长 |
| `harness auth plan` | Agent | 说明红线操作的影响面（`--impact`）和回滚方法（`--rollback`，或用 `--no-rollback` 写明原因）；之后才会问人。[在另一台机器上](authorization.zh-CN.md#在另一台机器上)的改动还要 `--rehearsal <运行编号>`，或用 `--no-rehearsal` 写明原因 |
| `harness auth withdraw` | Agent | 走了可撤销路线后撤回请求 |
| `harness auth list` | 任何人 | 等待人处理的请求，几个工作树问的[同一个问题](authorization.zh-CN.md#答复)只占一行；`--all` 列出提过的全部；`--json` |
| `harness auth show` | 任何人 | 一个请求（`--json`）。退出码 0 已批准，3 等待中，4 被拒绝或消失 |
| `harness auth policy` | 任何人 | 生效的场景和绊线；`--edit` 是人的 |
| `harness auth audit` | 任何人 | 哪些操作没有询问就执行了，按原因分组（`--task`、`--reason`、`--json`），需要项目[开启审计](authorization.zh-CN.md#哪些操作没有询问就执行了)。`on`、`off`、`auto` 切换；少记要引用人的消息：`--from M-n` |
| `harness auth approve` | 人 | 批准请求；红线还要写出目标名：`<id> <target>`。`--shown <digest>` 在请求已不是当时显示的那条时拒绝。`--once` 不计入连续次数，`--always` 立即生成长期授权 |
| `harness auth deny` | 人 | 拒绝请求 |
| `harness auth codex-list` | 任何人 | 把所有仓库的待决请求作为一份编号清单读出：每个选项带仓库、请求、动作和绑定值，以及该选项可用的确认入口；带清单编号时回读该清单，看每个选项变成了什么。从不记录决定（→ [跨仓库的编号清单](authorization.zh-CN.md#跨仓库的编号清单561)） |
| `harness auth codex-reply-list` | 宿主 | 仅已登记的 Codex 宿主：记录清单某一项绑定的一次性决定（`--answer <number>=approve|deny --binding <digest>`，红线加 `--target`）。Agent 会话不能运行 |
| `harness auth replay` | 任何人 | 本地审批回放，输出 JSON。`--everywhere` 汇总各项目独立回放结果 |
| `harness auth grants` | 任何人 | 长期授权及距离新授权的计数 |
| `harness auth grant` | 人 | 写一个长期授权：`<scenario> --scope <label>` 覆盖规则标签下的全部，或 `--like R-…` 恰好覆盖某个请求所问；`--project`、`--all-projects`、`--expires` |
| `harness auth revoke` | 人 | 撤销长期授权 |
| `harness auth channel` | 人 | 允许你的某个程序转达你的答复：[桌面 app](desktop.zh-CN.md) 用 `harness auth channel desktop`，[Android app](android.zh-CN.md) 用 `harness auth channel phone`。`--remove` 取消。只能在你自己的终端运行 |
| `harness secret run` | Agent | 运行一条命令，凭据放进它的环境变量，并从输出里换掉：`--use <名字> -- <命令>`。先问你；`--for`、`--commands`、`--from M-n` 说明同意管多远 → [按名字使用凭据](authorization.zh-CN.md#按名字使用凭据) |
| `harness secret list` | 任何人 | 已登记的凭据、现在允许什么、最近一次使用；`--json`。从不显示真值 |
| `harness secret check` | 人 | 凭据能否读到。不显示真值 |
| `harness secret revoke` | 任何人 | 从现在起重新询问 |

## 思考与委派

| 命令 | 做什么 |
|---|---|
| `harness playbook` | 工程方法，每个一页：自带的、你自己的，以及别人传给你的 |
| `harness playbook add` | 保存你自己的 playbook：`--file`，加上 `--title` 和 `--when` |
| `harness playbook rm` | 移除你自己的 playbook |
| `harness playbook share` | 把你自己的 playbook 传给其他工程师：`--to` 写给谁（`@名字` 在另一台机器上），`--task` 写一个用过它、已关闭的任务；由*人*决定（Agent 要加 `--from M-n`） → [把知道的传给别人](concepts.zh-CN.md#把知道的传给别人) |
| `harness playbook shared` | 你传出的 playbook 在谁手里，那边打开过几次 |
| `harness playbook withdraw` | 把传出的 playbook 从所有接收方收回 |
| `harness template` | 任务简报、上下文简报、设计、ADR、RCA、测试计划、状态；**pack-repo**、**pack-domain**、**pack-stack** 脚手架 |
| `harness packs sync` | 按 `[packs] remote` 与 `rev` 取到工程师主目录（`packs/org/<project-id>/<rev>/`），只读；离线或远程不可达时用已有副本并说明；同步失败不影响任务。pack 里的 `tools.toml`（组织的操作）随之而来：新版本给契约加的要求立刻生效，删掉的要求交给人决定，在那之前仍然有效。`--rev`/`--remote` 一次性取另一个版本。→ [组织 pack 命令](data-organization.zh-CN.md#组织-pack-命令) |
| `harness packs list` | 列出固定版本副本里的每个 pack——id、kind、scope、path、extends——标出 `[domains].ids` 与 `[stacks].ids` 声明的 id；`--dir` 指定目录，`--json` |
| `harness packs show` | 按 id 显示一个 pack 的正文与 bindings；不带名字时显示 manifest（`--dir`、`--json`） |
| `harness packs check` | 检查 `manifest.toml` 与每个正文：编号唯一、类型/范围/路径与内容一致、front matter 一致、custom domain 的 bindings 为 5–9 个、没有孤儿目录、**不携带授权键或授权文件**、`tools.toml` 里只有 `[tools.<name>]`；有错误则退出 1 |
| `harness packs new` | 从随附模板创建最小 pack，或向已有组织 pack 追加一个（`--kind`、`--scope`、`--extends`、`--dir`），并用同一套检查验证 |
| `harness route` | 哪个模型层级做什么 |
| `harness delegate` | 把一件有边界的工作作为工单交给某个层级 |
| `harness drive` | 把无头 Agent 约束在任务上，直到完成、阻塞或预算耗尽 |
| `harness schedule` | 同一工程师跨项目的去重任务清单：`ready`、带等待原因的 `waiting`、损坏记录进 `gaps`，暂停任务绝不列为就绪。`--passes`/`--slots` 追加容量与选中项；每个就绪行解释自己（`ordering_basis`，未选中写 `not_selected` 原因），每行带走到根的 `dependency_chain` 并点名循环，预览确定、不启动进程也不调用模型。`--once`/`--watch`/`--stop` 控制派工 → [全局调度](global-scheduler.zh-CN.md#跨项目统一任务清单) |
| `harness lane start` | 在后台做任务，每个任务一个工作树；超出上限的排队。`--worktree <path>` 使用已有的工作树 → [通道](concepts.zh-CN.md#通道同时在后台做几个任务) |
| `harness lane list` | 按任务记录和检查结果列出每条通道的状态；默认是手上项目（`--project <id>`，或在仓库外时的当前项目），`--all` 列出所有检出；`--json` |
| `harness lane wait` | 有通道需要汇报时返回 |
| `harness lane limit` | 从现在起同时运行更多或更少的通道；`auto` 恢复配置。Agent 要调高必须指明人的消息：`--from M-n` |
| `harness lane stop` | 结束通道，保留它的工作 |
| `harness lane resume` | 从交接继续停下或中断的通道 |
| `harness lane drop` | 取消通道并归还工作树；里面有未提交的内容时拒绝 |
| `harness report` | 面向受众的结论先行报告骨架，可以一次给几位读者（`--for lead,quality`）；`harness report lint` 按读者检查草稿，比对多个版本，并核对根因引用的是已证实的假设 |
| `harness report --pr` | 打印拉取请求正文的 `## Before / After` 区块。按需保留行为表或指标表，两者都有时行为表在前。用 `harness report lint --pr body.md` 检查字段。见[实测留档](fundamentals.zh-CN.md#性能结论) |

## 项目关系

[项目关系使用说明](project-relations.zh-CN.md)

| 命令 | 用途 |
|---|---|
| `harness relation projects` | 查看包含托管主机、仓库和嵌套项目路径的项目身份 |
| `harness relation scan` | 从本地依赖声明、任务和工作区变化中收集线索 |
| `harness relation list` | 按项目、资源、版本或环境查询当前可见的关系 |
| `harness relation show` | 查看一条关系和允许读取的依据 |
| `harness relation record` | 记录或修正依赖及线索，默认仅本机可见 |
| `harness relation withdraw` | 撤回本机的观察，保留历史 |
| `harness relation trace` | 列出变更可能影响的消费者以及要核对的修订 |
| `harness relation assess` | 记录影响结论，必要时自动请求协查或修复 |
| `harness relation access` | 为一个项目设置或撤销成员权限（由人决定） |
| `harness relation route` | 指定或冻结项目接单节点（由人决定） |
| `harness relation sync` | 刷新已授权的关系并重试协作请求 |
| `harness relation waits` | 查看收到的请求，或用 `--task` 查看本地等待的步骤 |
| `harness relation reply` | 按请求的版本与环境返回获准披露的结论 |
| `harness relation cancel` | 撤销本地请求，不代表验收通过 |

## 记忆

| 命令 | 做什么 |
|---|---|
| `harness govern guide` | [本地任务与历史会话治理](governance.zh-CN.md)。`--request -` 从标准输入读 JSON，`--json` 输出供程序读取。 |
| `harness session import` | 把本机各个 Agent 工具里过去的会话收到 harness 名下：`--dry-run` 只看有什么，`--agent` 指定工具（可重复）。可以重复运行 → [过去的会话](sessions.zh-CN.md) |
| `harness session list` | 本仓库的会话，最近的在前：`--all`、`--project`、`--agent`、`--limit`；`--automated` 加上程序打开的 |
| `harness session show` | 一个会话：在哪里工作、原文在哪、怎么接着做。`--digest` 显示模型会看到的内容 |
| `harness session recall` | 用 `--usf FILE` 预览本地 [Obelisk 导出文件](../experiments/obelisk/README.md)，追加 `--allow ID` 授权当前仓库使用一条预览过的用户发言。无参数列出授权，`--search TEXT` 检索，`--drop ID` 撤销。新建任务最多展示两条匹配的历史片段。 |
| `harness distill` | [本地提问记忆与组织试点](question-distillation/pilot.zh-CN.md)。用 `--status` 检查状态，`--off` 暂停，`--on` 恢复，`--tick` 重试，`--keep-days` 设置本地原件保留期限。|
| `harness session distill` | 让 scribe 角色的模型读过去会话的摘录，提出值得记住的内容；发送前先问。`--dry-run` 什么都不发，`--since`（30d），`--all` 读所有项目，`--keep` 直接记住、不再问 → [发出去什么](sessions.zh-CN.md#提炼出值得记住的) |
| `harness session keep` | 模型的提议：列出来，留下 `K-n` 或 `all`，`--drop` 不要；由*人*决定，或带 `--from M-n` |
| `harness session forget` | 删掉 harness 这边的一个会话，工具自己的文件不动（`--imported`：导入时加进来、之后没有接着做过的全部）；由*人*决定 |
| `harness memory add` | 记住一条事实、偏好、反馈或线索 |
| `harness memory auto` | harness 是否自己记下候选（由人类开关） |
| `harness memory candidates` | 记下了、还没确认的内容 |
| `harness memory confirm` | 把候选变成记忆或教训 |
| `harness memory drop` | 丢弃一条候选 |
| `harness memory list` | 列出记忆 |
| `harness memory show` | 显示一条 |
| `harness memory rm` | 忘掉一条后来发现错误的记忆 |
| `harness memory share` | 把记忆传给其他工程师（`--to`；`@名字` 在另一台机器上），或更新他们那份；由*人*决定（Agent 要加 `--from M-n`） → [把知道的传给别人](concepts.zh-CN.md#把知道的传给别人) |
| `harness memory shared` | 你传出的记忆在谁手里，和你现在知道的是否一致 |
| `harness memory withdraw` | 把传出的记忆从所有接收方收回 |
| `harness memory search` | 搜索记忆（配置了 OpenViking 时也搜索它） |
| `harness mcp serve` | 通过 MCP 向工具提供简报、记忆检索和候选记录 |
| `harness mcp relay` | 记录启动回执后 exec MCP stdio 服务端，stdio 原样保留（`--service <name>`）；成为孤儿后 harness 可以回收 → [主机资源管理](host-resources.zh-CN.md#跨进程的-mcp-stdio-实例) |
| `harness lesson add` | 记录哪里出错以及防止它的规则；再次出现时用 `--same L-n` |
| `harness lesson list` | 列出教训 |
| `harness lesson promote` | 把教训变成项目的完成标准检查 |
| `harness lesson share` | 把教训传给其他工程师：`--to` 写给谁（`@名字` 在另一台机器上），`--run` 写证明它有效的运行；由*人*决定（Agent 要加 `--from M-n`） → [把知道的传给别人](concepts.zh-CN.md#把知道的传给别人) |
| `harness lesson shared` | 你传出的教训在谁手里，那边有没有再犯 |
| `harness lesson withdraw` | 把传出的教训从所有接收方收回 |
| `harness skill list` | 本机 Agent 工具里的 skill，以及其他机器传来、等人同意的 |
| `harness skill show` | 看一个等待中的 skill 的全部文件 |
| `harness skill accept` | 安装其他机器传来的 skill，内容和看到的完全一致；由*人*决定（Agent 要加 `--from M-n`） → [传到另一台机器](concepts.zh-CN.md#传到另一台机器) |
| `harness skill share` | 把 skill 传给其他机器上的工程师：`--to @名字`，`--task` 写一个用过它、已关闭的任务；由*人*决定（Agent 要加 `--from M-n`） |
| `harness skill shared` | 你传出的 skill 装在了哪里 |
| `harness skill withdraw` | 把传出的 skill 从所有装了它的机器收回 |
| `harness team exchange` | 指定团队共用的 git 仓库，或不带参数时显示它；由负责人设置；由*人*运行 → [团队网络](team-network.zh-CN.md) |
| `harness exchange join` | 加入用来和其他机器上的工程师互传的 git 仓库；`--as` 是你在那里的名字；由*人*决定（Agent 要加 `--from M-n`） → [传到另一台机器](concepts.zh-CN.md#传到另一台机器) |
| `harness exchange sync` | 收进别人传来的，交出你要传的，并回报别人的内容在这里效果如何 |
| `harness exchange list` | 仓库里有谁，各自上次同步是什么时候，在跑哪个版本 |
| `harness exchange leave` | 离开：别人传来的从这里移除，你的从那边移除 |
| `harness peer pair` · `join <配对码>` | 把你的两台机器配对，一次即可；由人类运行；`--at` 指定对方 → [你自己的几台机器](concepts.zh-CN.md#你自己的几台机器) |
| `harness peer serve` | 监听，运行期间与配对机器保持记忆和教训一致；由人类运行 |
| `harness peer sync` · `list` · `remove <编号>` | 同步一次（`--at` 指定一个地址）；列出配对机器；停止与某台同步（由人类运行） |
| `harness lesson rm` | 移除教训 |
| `harness retro` | 日志对工作过程的回顾，包括检查占用的时间比例；`-t` 复盘[单个任务](fundamentals.zh-CN.md#复盘)；`--hygiene` 运行 Day-1 反官僚主义与维护税审计 |
| `harness growth` | 只给你自己看：成果草稿，每行都有出处；`--gaps` 对照层级看缺哪类经历，不打分 → [工程基本功](fundamentals.zh-CN.md#只给你自己看的成果) |
| `harness estimate` | 只给你自己看：你给的日期和实际结果的对比，以及延期是不是在到期前说的；`--days`，默认 90 → [工程基本功](fundamentals.zh-CN.md#守得住的日期) |
| `harness takeover` | 接手一个系统、目录或文件：怎么运行、从哪里读、有哪些记录、可以问谁，以及没有找到什么；`--days` 设定统计改动的天数（默认 365） → [工程基本功](fundamentals.zh-CN.md#接手一个系统) |
| `harness delivery review` | 从任务[整理复核证据并跟踪回访](deliveries.zh-CN.md)，在本地记录人工投入、实际调用的能力版本和接收方反馈。 |
| `harness record` | 工程师的关闭记录，只读：按项目，把当前周期与上一个等长周期对比（`--period`，默认 `7d`）——已关闭任务（分母）、每个已关闭任务的纠正、停止闸门拒绝、无支撑断言和决定、保留检查的命中、授权使用情况；少于 3 个已关闭任务时不可比较；跨模型更换时按模型分别报告；`--project`、`--json` → [关闭记录](record.zh-CN.md) 加 `--deliveries FILE` 读取[跨仓交付和投入对照](deliveries.zh-CN.md)。 |
| `harness economics score` | 按奖励指标和成本账给聚焦任务（或 `--task`）打分；`--layer <task\|module\|system\|cross_org\|platform\|company>` 给本机所有工程师在该责任层的全部任务打分；`--json` 供机器读取 |
| `harness economics usage` | 按任务和层级列出 `--days`（30）天内的 Token、成本和时间，含主会话 → [Token 效率](requirements/A3-token-efficiency.zh-CN.md)；`--task` 只看一个任务，`--pricing <file>` 另加估算，`--json` |
| `harness economics diff` | 两个评分 JSON 基线之间的 ΔScore；奖励指标回退时非零退出（拒绝 keep） |
| `harness economics round` | 启动有上限的实验轮（`--id` 配 `--tokens`、`--cost`，可选 `--pricing`），或 `--uncapped` 仅用于回放；显示某一轮；`--effective <run:candidate\|mainline:run>` 标记计入的交付；`--list`；`--json` |
| `harness economics reserve` | 在派发模型调用前，针对轮次上限和会话的 50/10/40 份额预留 token 与成本上界。超预算、无价格、已预留、用量未知或仅回放时退出 2 并打印 `REFUSED (reason)`；`--no-write` 只检查不写入 |
| `harness economics settle` | 用实际用量结算已预留的调用（`--event` JSON/文件/stdin，或 `--input`/`--output`/`--cache-read`/`--cache-write`/`--actual-cost`）。重试和重复的 `--event-id` 合并为一次计费，取较大值；`--usage-unknown` 记录未知用量，绝不当成零 |
| `harness economics release` | 把预留未使用地归还：不计费 |
| `harness economics void` | 作废被持有的预留或用量未知的结算，使其不再阻塞或占用上限 |
| `harness economics reconcile` | 对账一轮：去重计数与发现、实际对比估算成本、50/10/40 分配、单独列出未知调用、每次有效交付成本以及零交付情况；`--offline --events <file\|json\|->` 只读回放原始事件且不写入任何东西；`--json` |
| `harness rsi check` | 验证外部 RSI 候选目录（manifest + 证据 id）；不保留任何东西 |
| `harness rsi adopt` | 验证后准备采用；`--baseline` 应用经济学适应度；playbook/tool/config 变成 owner 请示 |
| `harness rsi sample` | 在 `<dir>` 下生成自包含的样例源码候选（仓库 + 链接工作树 + 轮次 + v1 manifest） |
| `harness rsi check` | 验证外部 RSI 候选：v0 manifest + 证据 id，或 v1 源码绑定（base/candidate SHA、diff 哈希、范围、轮次、工作树、回滚）；不保留任何东西 |
| `harness rsi adopt` | 验证后准备采用；`--baseline` 应用经济学适应度；playbook/tool/config/source 变成 owner 请示；从不写 base 分支或合并 |
| `harness rsi pr` | 为已验证的源码候选写可评审 PR 草稿（`--out PATH`）；纯文本，从不推送或合并 |
| `harness rsi rollback` | 在分离的临时工作树中演示源码候选的回滚，并证明 base 分支没有移动 |
| `harness rsi seeds` | 从历史回放种子：验证拆分，`--blind <dir>` 写出给生成器的包，`--verify` 检查 base 失败而修复通过，`--report` 打印分组与缺口 |
| `harness rsi compare` | 在隔离的临时主目录里用同一任务（同 fixture、模型、预算、超时）运行基线与候选 harness；JSON 逐项 diff，含 A/A 噪声、把失败和超时计入分母、不稳定结果标为待复验且永不采用（`--plan`、`--out`、`--bins`、`--only`、`--dry-run`、`--json`） |
| `harness rsi reverify` | 独立复验：冻结的 holdout 折、验证方一侧的评分器、预声明的最小增益、重复配对测量、用基线提交的 golden 语料对候选二进制回放（`--candidate-bin` 指定外部程序；`source.expected_changes` 声明预期变化；未声明却变或声明却没变都拒绝，有用例没跑到判证据不足）、针对硬编码 / 跳过验证 / 增加人工负担的筛查、带证据 id 的 accept/reject/insufficient-evidence、给提案方的摘要与轮换 |

## Evolve

| 命令 | 做什么 |
|---|---|
| `harness evolve list` | 记录中的每个信号：手工修复、失败两次的工具链、遇到两次的停滞、听到两次的纠正、被退回的断言。`--kind hand-fix\|toolchain\|stall\|correction\|claim` |
| `harness evolve queue --timing FILE` | 从指定时点的文件生成只读排期建议。见 [RSI-013](rsi-adapter.zh-CN.md#何时开工rsi-013)。 |
| `harness evolve queue` | 调研队列：每个候选带来源、假设、预期影响、预算和证伪条件，附理由排序；未知估计标为 unknown。`--slots`、`--explore`、`--no-explore`、`--manual ID=SCORE`、`--all`、`--json` |
| `harness evolve reject` | 拒绝一个假设：它离开队列，只有出现新证据才回来；`--reason`、`--undo` |
| `harness evolve review` | 对账一个候选的预测与实际（`--round <id>` 计入经济学轮次的结算；`--note`）；`--list`、`--json` |
| `harness evolve order` | 让 Agent 为候选措辞其检查的工单 |
| `harness evolve replay` | 在两次录制运行的树上测量一个检查；不保留任何东西 |
| `harness evolve settle` | 在本机测量手工修复的步骤；不保留任何东西 |
| `harness evolve keep` | 再次测量、询问人，并把验证过的内容写到它所在的位置——工具步骤、`[[toolchain]]` 声明（M14，只声明）或完成标准条目。保留合约检查需要至少一个保持安静的 `--quiet` 提交，或用 `--no-quiet "<原因>"` 说明为何不存在这样的提交 |
| `harness evolve revert` | 永久放下一个检查：记入日志，且不会为该证据再次提出 |

### 工具清单（M14）

| 命令 | 做什么 |
|---|---|
| `harness bootstrap` | 检测本仓库的工具链并打印清单（`--write` 写出 `.harness/tools.toml` 和生成的脚本；`--boundaries`、`--linters`、`--environments` 起草其他内容） |
| `harness tool learn` | 把一次手工修复学成仓库工具里的步骤，并写明两次运行：`--failed`、`--passed`、`--what`、`--run`、`--check`、`--name` |
| `harness tool note` | 说明手工修复其实是代码的问题：`--because`、`--task` |
| `harness tool change` | 记录一次写明两次运行的工具改动：`--failed`、`--passed`、`--what`、`--file`、`--task`；只有点名的文件在失败运行之后写过，停止闸门才认 |
| `harness tool declare` | 从两次有记录的运行声明一条 `[[toolchain]]`：`--name`、`--need`、`--check`、`--runs`（可重复）。只声明，从不安装 |
| `harness tool generate` | 按 `.harness/tools.toml` 重新写出脚本、技能和 README |
| `harness tool check` | 指出被手工改过或缺失的生成文件（以 2 退出） |

## 保持机器干净

| 命令 | 做什么 |
|---|---|
| `harness lease add` | 登记任务启动的进程、路径、容器或工作树；`--env <name>` 记录它服务的环境（同一端口或 profile 名在不同环境里不是同一个东西） |
| `harness lease list` | 当前持有什么 |
| `harness lease release` | 立即归还一个 |
| `harness gc` | 归还过期租约、已关闭任务的租约以及超过保留期的证据和原文随之删除的会话记录，删除[写到一半被终止](concepts.zh-CN.md#租约与回收)留下的文件，说明[归还了多少磁盘、内存和处理器](concepts.zh-CN.md#租约与回收)，并点名（但不碰）本检出里没有租约覆盖的 git 工作树；`--dry-run`；`--all` 处理所有项目，不加只处理本项目。`--task <id>` 归还这个任务持有的全部东西，不论从哪里登记，别的租约一律不动。`--auto` 是 hook 运行的方式：只处理无需请求就已到期的，且不点名任何东西。带租约、含已初始化子模块或带无原因裸 git 锁的工作树，只要干净就归还；脏子模块和带原因的锁会保留并在输出里说明（→ [租约与回收](concepts.zh-CN.md#租约与回收)） |
| `harness resource status` | 以 JSON 显示主机容量、压力、活跃命令持有者、优先级与等待队列 |
| `harness resource run` | 在共享槽位中运行前台命令：`--priority interactive\|normal\|low`、`--interactive`、`--parent <id>`、`--task <id>`、`--adaptive`；见[主机资源管理](host-resources.zh-CN.md#使用-p1-2压力优先级与父预算) |
| `harness resource disk` | 统计托管临时目录和可选路径（KiB）；只有 `--apply` 会删除闲置的托管临时目录 |
| `harness resource costs` | 本检出中每条缓存检查学习到的 p95 耗时，以及缓存命中和运行中合并避免的执行（`--json`）；见[主机资源管理](host-resources.zh-CN.md#使用-p2-1合并确定性检查并学习命令耗时) |
| `harness resource mcp` | 统计跨进程 MCP stdio 实例的数量、RSS/CPU、归属（`harness` 或 `external`）、判断依据与脱敏后的参数：`--service <name>`、`--json`（`harness.resource.mcp/v1`）、`--apply` 在 `--grace <duration>`（默认 10m）后回收 harness 管理的孤儿；不加 `--apply` 时只读；见[主机资源管理](host-resources.zh-CN.md#跨进程的-mcp-stdio-实例) |

## 桥

| 命令 | 做什么 |
|---|---|
| `harness loopx bind` | 为项目绑定一个 LoopX 目标 |
| `harness loopx unbind` | 解除绑定 |
| `harness loopx push` | 把任务作为 todo 加入已绑定的目标，完成校验绑定其完成标准 |
| `harness loopx show` | 绑定关系以及已推送的任务 |
| `harness loopx status` | 只读 todo 状态拉取（从不认领） |
| `harness loopx version-ok` | 已安装的 LoopX CLI 是否匹配 `loopx::SUPPORTED` |
| `harness rsi check` | 验证 RSI 候选目录（`manifest.json` + 坏/好证据，或 v1 源码绑定） |
| `harness rsi adopt` | 通过 `correct` 或 owner 决策采用已验证候选 |
| `harness rsi pr` | 为已验证源码候选生成 PR 草稿（不推送、不合并） |
| `harness rsi rollback` | 为已验证源码候选做回滚演示 |
| `harness rsi seeds` | 验证回放种子目录与拆分；`--blind`、`--verify`、`--report`、`--json` |
| `harness rsi compare` | 在隔离环境中用同一任务运行两个 harness 二进制；逐项 JSON diff、A/A 噪声、不稳定结果标为待复验、永不采用 |
| `harness rsi reverify` | 在验证方一侧的冻结 holdout 折上独立复验源码候选 |
| `harness comments scan` | 列出文件中只复述下一行代码的注释。`--changed`：只看手头任务在各文件里新增的 |
| `harness comments apply` | 删除文件中整行的复述性注释 |
| `harness formal init` | 在 `.harness/formal/<name>/` 下写一个模块名与文件名一致的 TLA+ 模型、一个必须违反性质的改坏版本、配置和 README |
| `harness formal check` | 对模型和改坏的版本运行 `tlc`；配置里没有不变式或性质时拒绝，解析错误算失败，只有模型成立且改坏的版本违反性质时才通过 |
| `harness comments scan` | 列出文件中只复述下面代码的注释。`--changed`：只看手头任务在各文件里新增的。注释整条判断；字符串、here-document、块标量和 Markdown 标题不读 |
| `harness comments apply` | 删除文件中整行的复述性注释。写这些注释的会话不能执行（退出码 4），由另一个会话或人执行，并记录每条删掉的注释原文 |
| `harness comments keep` | 记录一条可疑注释保留，用 `--because "<理由>"` 写明原因 |
| `harness comments replace` | 记录一条注释换成了命名、类型、断言或 lint；`--check "<带 {path} 的命令>" --bad <文件> --good <文件>` 先证明检查在坏样例上失败、在好样例上通过 |
| `harness comments report` | 已记录的每条结果：删除、保留（附理由）或替换；`--json` |
| `harness comments score` | 在标注样本上算扫描器的准确率和召回率（每条 `restatement: true|false`）；`--json` |
| `harness formal init` | 在 `.harness/formal/<name>/` 下写 TLA+ 骨架 |
| `harness formal check` | 存在时对形式化骨架运行 `tlc` |
| `harness channel` | 把一个通知事件（stdin JSON）投递到聊天；供 `[notify] command` 使用 |
| `harness hook` | Agent 工具 hook 的入口（从 stdin 读取工具的 JSON 事件） |

## 配方

**从头到尾完成一个任务**

```sh
harness task new "Rate-limit the export endpoint" --due 4h \
    --dod "Limit agreed with the API owner" \
    --check "Limiter tests pass :: make test-limiter"
# ... work ...
harness checkpoint -m "Token bucket per account; 429 with Retry-After" --next "wire the config flag"
harness dod attest D1 --evidence "API owner agreed 60/min, M-3"
harness dod check
git add -A && git commit -m "Rate-limit the export endpoint" && git push   # -A: new files count too
harness done --summary "Export endpoint is limited to 60 requests a minute per account"
```

**把任务迁移到另一台机器或另一位工程师**

```sh
harness task export T-payments-20260301-add-retry --out retry.task.json
harness task export T-payments-20260301-add-retry --out retry.task.json --with-logs   # carry raw output too
harness task import retry.task.json                 # into this engineer's home, root re-pointed here
harness task import retry.task.json --to grace --root ~/work/payments   # another engineer on this machine
```

任务包（schema `harness.task.bundle/v1`）包含 `task.json`、`HANDOFF.md`、`asks.json` 以及任务引用的证据记录，每个文件带大小与 SHA-256。`--with-forks` 会加上 `forks` 列表，列出未完成的分叉，每个分叉的结构与任务包本身相同（不含 schema）。它**不**包含租约、授权请求或授权、焦点指针、其他任务、记忆与教训、收件箱消息、日志、证据产物或会话记录、微变更账本、EKB 发布记录，或工程师的身份与策略。导入会在写入任何东西前校验整个任务包，拒绝被篡改的摘要、缺失的必需文件、未知 schema、已存在的任务 id（父任务或分叉），或已存在但内容不同的证据 id；同一任务包第二次导入会报告任务已存在且不做任何更改。

**带走什么，以及检查能找到什么。** 写入前，`harness task export` 会先列出将带走的每个文件、大小以及是否真的带走。原始日志（`output.log`）默认**不**携带，需要 `--with-logs`：每条证据记录仍带命令、退出码、提交以及日志的 SHA-256 与字节数（`log_sha256`、`log_size`、`log_included`），接收方据此知道跑了什么，之后也能比对日志；未带原始日志导入的记录标为「原文未附带」（`harness evidence show --json` 的 `omitted`，文本显示 `raw output not carried`），不算已核对，需要完整记录的检查会拒绝它，直到重新运行。`--allow-sensitive S-…` 由人按编号逐项放行；放行记录（工程师、通道、时间、位置）写入任务包的 `sensitive_allowances`，Agent 会话不能做这个决定。

检查会读取任务记录、交接、请示、任务包携带的每条证据记录的 `meta.json`（`label`、`command`、`under_test` 及其他字段）与每份日志（包括解码后的 base64 片段），寻找：中国大陆手机号、带合理出生日期的 18 位中国大陆身份证号、PEM 私钥（`-----BEGIN … PRIVATE KEY-----`）、已知前缀的密钥（`AKIA…`、`sk-…`、`sk_live_…`、`ghp_…`、`xox…-…`、`AIza…`、JSON Web Token），以及高熵 token（32 个以上字母、数字与 `+ / = _ -`，同时含大小写和数字，非十六进制、非路径，40 字符以下每字符熵 ≥ 4.5，40 及以上 ≥ 4.2）。命中时拒绝导出（退出码 1），只指出类型、位置与 finding 编号，绝不回显内容。

检查**找不到**的类型（读者不要假定它能找到）：姓名、住址与邮箱；银行卡号；中国大陆以外的手机号、身份证号等标识；旧版 15 位身份证号；没有固定形态的口令与密钥（一句话里的密码、跨行的密钥）；加密或压缩过的数据；图片与其他二进制产物；任务包不携带的内容（租约、收件箱、记忆、日志、产物、其他任务）。导出通过只表示没有发现上述形态。

**不可撤销的操作**

```sh
harness auth check -- npm publish                 # would this ask?
harness auth check -- 'cd sdk && npm publish'     # a whole command line: quote it
harness auth request publish --what "Publish payments-sdk 2.4.0 to the public registry" --scope npm
harness auth wait R-20260301-a1b2c3 --timeout 15m # exit 0: go · 3: still waiting · 4: no
```

**把有边界的工作交给快层级**

```sh
harness route coder
harness delegate --role coder "Add table-driven tests for limiter.Allow in limiter_test.go; run make test-limiter"
```

**无人值守运行**

```sh
harness drive --max-iterations 8 --time-limit 3h
```

**清理**

```sh
harness lease list
harness gc --dry-run
harness gc
```

**从记录生成调研队列**

```sh
harness evolve queue                               # top slots with the reasons for each position
harness evolve queue --slots 5 --explore 20       # persist how many slots, and the exploration share
harness evolve queue --manual Q-1063a97f=50 --note "blocks the release"
harness evolve reject Q-efa92ec1 --reason "a one-off, not a wall"
harness evolve review Q-1063a97f --round round-1 --note "after the round"
harness evolve review --list
```

**带 token 与成本上限的轮次**

```sh
harness economics round --id round-1 --tokens 200000 --cost 2.00
harness economics reserve --round round-1 --call c1 --run rsi-run-1 --candidate cand-1 --model sonnet --session rsi --tokens 40000
# ... dispatch the model call ...
harness economics settle --round round-1 --call c1 --input 40000 --output 4000 --cache-read 5000 --attempt 1 --event-id e1
harness economics round --id round-1 --effective rsi-run-1:cand-1
harness economics reconcile --round round-1 --offline --events events.json
```

## 供其他程序读取的 JSON

面板或 app 通过下面这些命令读取 harness，不直接读文件：

| 命令 | `schema` |
|---|---|
| `harness board --json` | `harness.board/v1` |
| `harness project list --json` · `harness project current --json` | `harness.projects/v1` |
| `harness auth list --json` · `harness auth show <id> --json` | `harness.auth.requests/v1` · `harness.auth.request/v1` |
| `harness ask list --json` | `harness.asks/v1` |
| `harness evidence list --json` · `harness evidence show <id> --json` | `harness.evidence.list/v1` · `harness.evidence/v1` |
| `harness handoff --json` | `harness.handoff/v1`：上次写入的内容，读取前不更新 |
| `harness resource mcp --json` | `harness.resource.mcp/v1` |
| `harness summary export --json` · `harness summary merge --json` | `harness.team.summary/v1`，`kind` 为 `engineer` 或 `merge` |

它们不运行任何检查，也不写入任何内容，仓库和工程师主目录都不写。`harness dod check` 不在其列：即使加了
`--no-run`，它也会写日志，并为过期豁免创建后续任务。同一 schema 下可能增加字段；字段被移除或含义改变时会
换新版本。

几个工作树在等[同一个问题](authorization.zh-CN.md#答复)时，它在 `requests` 里只占一条，其余请求的编号在 `also` 里；
`harness auth list --all --json` 逐条列出每个请求。

看板覆盖这位工程师在所有项目里的工作：等待人处理的 `requests`、未答复的 `asks`、按优先级排列的 `open`
任务，以及最近二十个 `closed` 任务。每个任务带有每一项的最近判定：

- `status` 为 `pass`、`fail`、`skip`、`waived`、`not-run`（没有时间跑）或 `unchecked`。过期的豁免是 `fail`。
- `tree` 说明这些判定现在还算不算数：`same` 与判定时的代码树相同，`changed` 之后改过，`unknown` git 没有
  回答，`unchecked` 还没有判定，已关闭的任务为 `recorded`。只有 `tree` 为 `same` 或 `recorded` 时，才能把通过
  显示为通过。它只比较仓库内容，不包括其他变化，例如之后新到的消息。

记录无法读取时返回错误且不输出 JSON，不会给出一份缺项的看板。输出可能包含项目的私有文字、命令和路径。
