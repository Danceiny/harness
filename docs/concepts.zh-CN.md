# 概念

[English](concepts.md)

harness 的活动部件不多。本页解释每个部件是什么、为什么存在，以及涉及它的命令。

- [工程师](#工程师)
- [项目](#项目)
- [任务](#任务)
- [完成标准](#完成标准)
- [证据](#证据)
- [时钟](#时钟)
- [交接](#交接)
- [收件箱：前台](#收件箱前台)
- [模型分层、委派与驱动](#模型分层委派与驱动)
- [记忆与教训](#记忆与教训)
- [租约与回收](#租约与回收)
- [报告](#报告)
- [日志](#日志)

授权有[自己的页面](authorization.zh-CN.md)。

## 工程师

工程师是一个目录——默认 `~/.harness`，除非 `HARNESS_HOME` 另有指定。它保存一切属于*谁在工作*而非*正在做什么*的东西：

| 文件 | 是什么 |
|---|---|
| `engineer.toml` | 身份（名称、角色、关注领域、语言）、模型分层、通知渠道、保留期 |
| `policy.toml` | 授权策略：场景、阈值、绊线 |
| `auth.json` | 请求、长期授权的计数以及授权本身 |
| `contracts/` | 该工程师接受的项目契约，按检出保存 |
| `tasks/<id>/` | 每个任务一个目录：`task.json`、`HANDOFF.md`、`asks.json`——任务记录唯一存放的地方（永不提交） |
| `projects/<project>/checkouts/<checkout>/` | 完成标准缓存、最近判定与检测到的门禁，按检出保存 |
| `memory/*.md` | 长期记忆，每文件一条事实 |
| `lessons.jsonl` | 记录下来的错误，以及每个错误出现的次数 |
| `distilled.jsonl` | 模型从过去的会话里提出、等你决定的提议（→ [过去的会话](sessions.zh-CN.md#提炼出值得记住的)） |
| `playbooks/*.md` | 工程师自己的 playbook，每个一页 |
| `exchange.json`、`exchange/` | 和其他机器共用的仓库、经它传出和收进的内容，以及它的检出目录 |
| `evidence/<project>/<day>/` | 每次记录的验证：命令、输出、退出码、提交 |
| `leases.json` | 任务启动且尚未归还的东西 |
| `calls/` | 会话的每条 `git worktree add` 和 `docker compose up -d` 何时开始；超过一周的，在下一条开始时删除 |
| `journal/` | 只追加的事件日志 |
| `inbox/<project>.jsonl` | 人的消息以及每条消息的归类 |

一个主目录就是一位工程师。两台服务器就是两位工程师；同一台机器上的第二个 `HARNESS_HOME` 就是那里的第二位工程师。除非你复制，它们不共享任何东西。`harness setup` 创建工程师，`harness whoami` 显示它，`harness doctor` 检查它。hook 不指定主目录——它们从启动 Agent 工具的环境中继承 `HARNESS_HOME`——所以第二位工程师的会话就是带着它启动的会话。

角色很重要：它会出现在每个会话简报里，所以同一仓库上的「release engineer」和「frontend engineer」会从不同的直觉出发。

**同一台机器上的多位工程师。** `harness engineer add <name>` 在这位工程师旁边创建另一位工程师，拥有自己的主目录；`harness engineer list` 列出他们，以及把目录路由到各自的规则。默认情况下他们不共享任何东西——权限和记忆仍然如此。协作面是显式且基于文件的：

```sh
harness board --team                                    # every engineer here and their open tasks, read-only
harness task transfer T-… --to <engineer>               # hand one open task to them: the record moves, owner changes
harness ask send Q-… --channel engineer --to <engineer> # deliver an ask to their mailbox
harness ask reply Q-… "<what was done>"                 # answer a peer ask: the reply goes back to the asker
harness evidence show E-…                               # reads a peer's record by id when you have none (SHA-bound)
```

`harness brief` 显示你邮箱里的同伴请示以及对你已发请示的任何回复。另一位工程师的权限文件永不会被触碰（→ [授权](authorization.zh-CN.md#agent-不能做什么)）。

**Worker 记录。** 工程师主目录在 `engineer.toml` 旁边可以放 `worker.json`（`harness.worker/v1`）：worker id、所属组织与负责人、预算所在账本的轮次，以及执行历史——每一步由哪个 Agent 工具和版本运行、带证据 id 和权限摘要——和交付物历史（在一个交付键下做内容寻址）。它就是同一份工作在执行的工具变化时继续的方式（→ [worker 记录](worker-record.zh-CN.md)）。

### 跨机器的团队进展汇总

`harness board --team` 只读本机的工程师。团队分布在多台机器时，每位工程师导出一份只读汇总
（`harness.team.summary/v1`）：未完成事项及其截止时间与阻塞、待决定事项和证据编号。默认只预览、不写任何文件，
直到 `--out FILE` 指定文件；`--dry-run` 即使给了 `--out` 也只预览。

```sh
harness summary export                                  # 预览，不写文件
harness summary export --out alice-summary.json         # 写出本工程师的汇总
harness summary merge alice-summary.json bob-summary.json   # 合并全团队的未完成事项
harness summary merge --stale-after 2h --out team.json alice-summary.json bob-summary.json
```

`harness summary merge` 写出一份按延期风险和待决策排序的文件；每一项都带来源的 `generated_at`，较早于
`--stale-after`（默认 `24h`）的来源标为 `stale: true`、`latest: false`，排在最新来源之后；同一工程师较新的汇总
会取代其旧汇总。永远不会离开机器的内容：按人统计的拦截、纠正和消息数量（一旦用于排名，成员就有动机绕开
harness）、消息原文、命令、日志和绝对路径。常见敏感值（手机号、身份证号、密钥）会被替换为 `[redacted]`。
只有文件：不引入常驻服务、数据库或管理后台。

## 会话简报

会话开始（或恢复、或压缩）时给出简报：你是谁、时间、手上的任务，以及简报里会改变你下一步动作的内容。
`harness brief` 打印它；session-start hook 注入同一段文本。预算由 `[brief] max_chars` 字符控制（默认 2400）。

有两种版式，由 `engineer.toml` 的 `[brief] mode` 或单次运行的 `harness brief --mode` 选择：

| 模式 | 打印什么 |
|---|---|
| `default` | 保留开头、手头任务和待审批编号（`Waiting:`）。剩余空间用于其他未完成任务、未分流消息和提醒。 |
| `trimmed` | 保留授权（`Auth:`）、目标、未完成项和下一步。缩短可选内容，恢复或压缩会话时省略提醒。 |

两种版式都读取当前项目的待审批请求。必要字段可以超过字符预算。如果仅审批列表就超出预算，简报会先省略场景名称。
若列全编号比提示省略更省空间，就紧凑地列全。仍需省略时，简报至少保留第一个编号，标明还有几笔待批，并提示接班人先用 `harness auth list` 核对。阅读简报不会授予任何权限。

RSI-008 的冻结检查依然会否决缺失待审批编号、契约弱化、任务阻塞原因或所需条件、目标、未完成项或下一步的简报。
即使简报给出了查询方式，只要遗漏编号就仍然无法通过。

当 `PATH` 上的 `harness` 比会话所在的 checkout 旧时，简报会多出一行：两个版本号，以及该 checkout 的
`CHANGELOG.md` 说此后合入了哪些内容（标题），也就是它运行的二进制可能还没有的行为。这项比较离线读取
`rust/Cargo.toml` 和 `PATH` 上的二进制；没有 harness checkout、`PATH` 上没有 `harness`、两者版本相同或
`PATH` 上的更新时都不出声。`harness doctor` 写明 `PATH` 上的二进制、它的版本，以及它来自发布 tag 还是某次构建。

## 项目

仓库通过 `harness init` 加入，它会写入 `.harness/project.toml`——项目契约：

- `[gates] verify`——说「这棵树没问题」的那一条命令。`init` 会找到它（`make verify`、`npm run test`、`cargo test`、`go test ./...`、`pytest`、……），你也可以修改。
- `[[gates.part]]`——这条命令的一个部分，以及它读取的文件：见下文。
- `[risk.low]`、`[risk.high]`——哪些改动可以少验，哪些必须多验：见下文。
- `[[dod.item]]`——这里每个任务额外的完成标准项。
- `[tools.<name>]`——项目操作，可用 `harness x <name>` 运行。`engineer.toml` 里的同名条目让位于它，但其中要求的审批仍然保留。
- `[[auth.rule]]`——项目专属的不可撤销操作。

在仓库拥有这个文件之前，harness 在那里保持沉默：没有 hook 会说什么或阻止什么。

### 项目与工程师主目录

工程师和任务板是机器级的、跨仓库的：任务、记忆、证据和收尾记录都存在工程师主目录（`~/.harness`）里，从不放在仓库里。项目是工程师工作的地方，不是使用 harness 的前提条件。工程师主目录里有一份小注册表，列出这位工程师知道的项目（`projects.json`，schema `harness.projects/v1`：id、名称、绝对根路径、最近一次见到）以及当前项目（`current-project`）。`harness init` 在采用仓库时把它登记进注册表；`harness project add <path>` 手动登记；`harness project list` 列出注册表以及 `projects/` 下未登记的（仅有状态的）目录；`harness project use <id>` 选择当前项目，`harness project use --none` 清除；`harness project current` 显示当前项目。这些命令从不移动、重命名或删除 `projects/<id>/` 下的状态。

一条命令针对哪个项目，按以下顺序确定：

1. `HARNESS_PROJECT`，或用 `-C <dir>` / `--cwd <dir>` 进入的仓库（这两者都是显式指定）；
2. `--project <id>`，位于子命令之前的全局选项（`harness --project harness evidence list`），通过注册表解析；
3. 工作目录所在的仓库——已 adopt 的仓库优先于当前项目，所以进入一个仓库就得到那个仓库的上下文；
4. 当前项目（`harness project use <id>`），当工作目录不在任何仓库中且它记录的根路径仍在磁盘上时（根路径已消失会被报告出来，而不会被使用）；
5. 否则：没有项目。只读命令（`evidence list`、`lane list`、`brief`、`board`、`task list`、`memory list`、`record`、`retro`、`whoami`、`doctor`）会说明这一点，在列表为空时还会打印已知项目和选择方法，退出码 0。真正作用于代码树的命令（`verify`、`prove`、`delegate`、`drive`、`lane start`、`x`、……）仍会失败，错误信息指向 `harness project use <id>` 和 `--project <id>`。

hook 不属于这一套：它仍然只看工作目录所在的仓库，在未 adopt 的仓库外保持沉默，无论当前项目选了哪个。项目级接线（`harness integrate --scope project|local`）只在显式选择时写入仓库——你所在的仓库、`-C`、`HARNESS_PROJECT` 或 `--project <id>`——绝不会仅因注册表的当前项目就写入。

**只验证改动可能弄坏的部分。** 写明门禁有哪些部分，各自读取什么：

```toml
[gates]
verify = "make verify"

[[gates.part]]
id = "web"
run = "make test-web"
reads = ["web/**", "api/schema.json"]

[[gates.part]]
id = "rest"
run = "make test-rest"
reads = ["**", "!web/**"]
```

开发时可用 `harness verify --part web` 单独检查生效契约中的 `web`，首次全量运行前也能用。输入一致时，可复用门禁或开发检查的通过记录。修改其他部分的专属文件不会触发重跑。没有归属的文件算作每个部分的输入。标为 `live` 的部分每次重跑。无法读取代码树或声明的输入时，回退到整条门禁。即便逐一检查所有部分，开发检查也不能抵扣门禁。需要全量新证据时运行 `harness verify --whole`。`--part` 只供本地使用，不能与 `--whole`、`--publishable` 或 `--workspace` 合用。

一个检出里第一次 `harness verify` 运行 `make verify`，通过后每个部分都算通过。此后，只有当某部分读取的文件与它上次通过时不同，它才会再次运行。`harness verify`、`harness dod check` 和 `harness done` 都这样判断。比较的是内容，不是与某个分支的差异。

- 有变化的文件不属于任何部分时，运行整条命令；改动涉及所有部分时也一样。
- `harness verify` 的输出会写明运行了哪些部分、各自读取到的变化文件，以及哪些部分沿用了之前的通过记录。改为运行整条命令时，它会说明原因：当前检出中还没有任何部分通过过（新工作树没有通过记录）、树或声明输入读不出来、改动涉及所有部分或被某个部分都不读取的路径、某个部分本身运行的就是整条命令、存在人尚未接受的契约变更（按仍然生效的条款运行整条门禁，绝不在待确认契约下只跑某个部分），或显式要求了 `--whole`。没有声明任何部分的项目保持原来的输出不变。
- `harness verify --part ID` 显示为开发检查 `check`，开发检查永远不会成为 `harness verify`、`harness dod check` 或 `harness done` 的验证凭据。
- `reads` 必须写全会影响该部分结果的文件，包括共用代码和测试数据。harness 无法替你检查这一点。建议从 `**` 开始，再用 `!` 排除确定无关的文件。
- git 忽略的文件和仓库之外的工具不在比较范围内（在挂载的 [LayerFS Workspace](integrations.zh-CN.md#layerfs--工作区身份) 里，被忽略的文件会被比较）。`harness verify --whole` 运行全部；如果失败，会丢弃为这棵代码树记住的结果。CI 里请保留整条命令。
- 新增或修改部分会让门禁少跑一些检查，所以和其他削弱一样，要先问人。

**风险多大，就验多深。** 写明每个等级包含哪些路径，以及至少要跑哪些检查：

```toml
[risk.low]
path = ["docs/**", "*.md"]          # when nothing else changed,
run = "make docs-check"             # this runs instead of the gate

[risk.high]
path = ["payments/**", "migrations/**"]   # when any of these changed,
run = ["make e2e", "make migrate-dry"]    # these run on top of the gate
```

等级由这个任务的改动决定，不论是否已提交。只要有一个文件不在 `low` 里，就运行门禁；只要有一个文件在 `high` 里，任务就多出一个 `risk` 项。影响大小也算：severity 高于阶梯最低级的任务不会算作低风险，层级为 `system` 或更高的任务算作高风险。没有声明等级的项目，验证方式不变。

- **等级只是基准，单个任务可以在运行时调整。** 你说「快速验一下就行」或「这个要仔细测」，Agent 就用 `harness task depth light|full|deep --from M-n` 记录下来，`auto` 恢复基准。Agent 可以自己要求多验；少验必须有你的消息，而且高风险文件的检查仍然保留。
- **单元测试证明不了的地方，要求更高的测试级别。** 给 `[[dod.item]]` 写上 `level`（`unit`、`integration`、`api`、`e2e`），给 `[risk.high]`
  写上最低级别，如 `level = "integration"`。高风险路径里新增一条查询，却只有单元测试，任务就不能完成，`risk` 项会指出缺哪一级。通过只对当时那棵树有效。
  级别只是声明：harness 看不出测试是否用了真实数据库。改动已接受检查项的级别会先问你。`harness init` 按脚本名字起草找到的级别，写成注释；
  已经初始化过的仓库，用 `harness bootstrap --environments` 打印同样的草稿。
- 高风险检查只有人能豁免：人在自己的终端运行 `harness dod waive risk --why "<why>"`，或由 Agent 在 `--why` 里写明人的那条消息（`M-…`）。豁免会留下记录；改动又涉及别的高风险文件时，豁免失效。
- 新增或修改 `low`，以及从 `high` 里拿掉路径或检查，都要先问人。增加 `high` 立即生效。这些检查背后的脚本和门禁脚本一样受到监视。
- `harness retro` 显示检查占用的工作时间比例。工具的 hook 要能报告回合结束，才有这个数字。

项目可以让工程师更严格。它不能授予权限：`decision = "allow"` 的项目规则会被忽略并报告。它也不能悄悄放松自己：工程师记住每个检出接受的契约，削弱它的改动——换一个 `verify` 命令、移除检查或绊线、删除或更改归属区域、去掉操作的审批、关闭通用项——会变成向人的提问，未经同意不生效（→ [项目契约](authorization.zh-CN.md#项目契约)）。

## 任务

任务是工作的单位：标题、目标、截止时间、优先级和完成标准。

```sh
harness task new "Add retry to the payment client" --due 3h \
    --dod "Idempotency reviewed with the payments owner" \
    --check "Retry tests pass :: make test-retry"
```

**优先级**默认是 P2。上例的 `--due 3h` 告诉时钟有多少可用时间，普通任务临期或逾期都不会因此变成 P0。明确暂缓的 P3 工作可用 `--not-important`。用 `--why-important` 写明 P1 任务的交付承诺或业务影响。前置任务可以继承它所阻塞工作的优先级。

**P0 要求立即介入。** 用 `--harm now --why-urgent "订单正持续失败"` 记录损害。恢复后运行 `harness task edit --harm none` 并重评剩余工作。对于错过就无法挽回的窗口，用 `--critical-at` 指定最晚开始时间（绝对 ISO 时间戳），用 `--due` 指定窗口结束时间，用 `--why-urgent` 说明后果。仅由窗口产生的 P0 从最晚开始时间起生效，到截止时失效。用 `harness board` 查看[优先级和理由](requirements/M1-priority.zh-CN.md)。

**说明理由。** `harness task new` 和 `harness task edit` 的 `--why-urgent`、`--why-important` 记录为什么紧急、为什么重要。看板会显示理由，也会指出哪一项没有理由。`--goal` 写为谁做、改变什么，它也算理由。什么理由都没有时，会话简报和派出去的工单会直接写明「除了标题，没有别的」，并说清怎么办：人还说过什么，就按原话补上（`harness task edit --goal "<for whom, what changes>"`），没有就写明假设、继续做、去问。子任务自己没写时，用父任务的；目标只是把标题重复一遍的，不算理由。标了 `--not-important` 的任务不催。`--harm now` 表示损害正在发生（必须用 `--why-urgent` 写出事实），`--harm possible` 表示只是可能发生。`--why-urgent` 或 `--why-important` 的理由保留 200 字符，从末尾截断；超长被截时，命令在写下的当时就说明：点名是哪个标志、原长多少、harness 从末尾丢了多少字符。记录里仍存截断后的文本，未超限（正好 200 字符也算）不提示。

**谁排在前面。** 需要立即介入的工作排在前面。`harness task order <id> <id>` 让点名的任务在各自占据的位置上按人工指定的相对顺序排列。Agent 用 `--from M-n` 说明依据，可以重新指定或用 `--clear` 撤回。事实变化时，重新评估影响、延迟代价和依赖。等待时间只影响同级顺序。受阻任务保留优先级，调度器只派发满足执行条件的任务。

**优先级阶梯与 `severity`。** 每个项目的 `.harness/project.toml` 可用 `[priority] ladder` 划分影响，默认为 `incident > exposure > gate > hygiene`。单靠类别无法判断是否必须立即介入。任务用 `--severity <class>` 声明自己的等级（`harness task edit` 修改），并且除阶梯最低级（默认 `hygiene`）之外，必须用 `--severity-evidence "<错误信息、数据差异、客户影响或失败检查>"` 说出把它放进该等级的事实——没有事实的等级会被拒绝，不在阶梯上的等级也会被拒绝。等级会显示在 `harness task show`、会话简报（同时打印阶梯）和交接中，写入关闭记录（`harness record` 按 severity 统计关闭任务）。

**当较低级门禁挡住较高级任务时**，阶梯就是默认裁决：较高级可以越过较低级，但若较低级门禁本身正是为了防止较高级的伤害（例如密钥扫描门禁阻止明文凭据、资金路径场景检查），那就不算冲突——先寻找同时满足两者的路径。只有在不存在这样的路径时：按较高级处理，并记录一条例外，写明事实、门禁、尝试过的路径、补偿控制、到期时间和后续任务。高于阶梯最低级的任务调用 `harness task block` 时，必须给出 `--tried "<在自己权限内已经尝试过的路径>"`（可重复）和 `--why-human "<为什么这些路径都无法解决——只有人能提供什么>"`：缺少任一标志时命令拒绝阻塞并点名缺少的标志，停止闸门也会在两者尚未记录、或未指明已发请示（`--ask <id>`）或下文所述的精确待批事项时拒绝让 Agent 停下。例外本身就是有期限的豁免：`harness dod waive D2 --why "<why>" [--until <when>] [--compensate "<control>"] [--because <class>]` 记录到期时间（与 `--due` 相同的时长、时钟时间和 ISO 日期；过去的时间会被拒绝）、补偿控制和阶梯等级（`--because` 必须是阶梯上的等级）。带 `--until` 的豁免在时刻过去后自行重新打开：该项变成失败判定，详情写明 `waiver expired <when>` 以及补偿控制和原始原因，因此 `harness dod check` 以非零退出、`harness done` 不能关闭、停止闸门会拒绝；首次看到到期时（在 `harness dod check`、`harness done` 或停止闸门中）会创建一个排队中的后续任务 `Re-check waiver <item> on <task>`，绝不重复创建。不带 `--until` 的普通豁免与以前一样永久有效，不记录任何新字段。`harness task show`、会话简报、交接和 `harness board` 显示尝试过的路径与 why-human（为空时输出不变）；`harness task show`、`harness dod list`、会话简报、交接和关闭记录（`harness record` 按 `--because` 等级统计豁免项）将有期限的豁免显示为 `waived until <when> (because <class>; compensate: <control>)`，到期后显示 `waiver expired <when>`（普通豁免输出不变）。会话简报会打印阶梯和这条规则。（→ [授权](authorization.zh-CN.md#优先级冲突当门禁挡住更高级任务时)）

**层级（Layer）**（`--layer`、`harness task edit --layer`）是能够负责修复的最低责任层：`task`（P5）、`module`（P6）、`system`（P7）、`cross_org`（P8）、`platform`（P9）、`company`（P10）。也接受 P 编码并存储为名称；为空表示未声明。Agent 可以调高已写明的层级；调低要写明人的消息（`--from M-n`）。它会显示在 `harness task show`、会话简报和交接中；`harness task escalate --layer <above> --why "<the root cause>"` 记录根因位于任务层级之上，`escalation` 完成标准在任务提升到该层级或请示送达该层 owner 之前拒绝在更低层修复（→ [组织分层](org-layers.zh-CN.md#层级阶梯组织席位)）。

**状态**：`queued` → `active` ⇄ `paused` → `done`，另有 `blocked`（只有人能解除，且会明确说出需要什么以及由哪条已发请示或审批申请承载；高于阶梯最低级时还必须说明已经尝试过什么以及为什么只有人能推进：`--tried … --why-human …`）、`stalled`（Agent 停止取得进展；已通知人）和 `cancelled`。每个检出只有一个手头任务；当该检出已有手头任务时新建的任务在队列中等待。

**任务需要别人做的事。** 请示是任务记录旁的一条记录（`asks.json`）：做什么、找谁、为了什么、为什么这里做不了、何时要；先为草稿，发出后为已发，再到已答复或已撤回。`harness ask add` 写下它，`harness ask send <id>` 发一条，`harness ask send` 不写编号则发出该任务的全部草稿；`harness ask answer` 和 `harness ask withdraw` 把它移出看板。需要单独答复时，阻塞要指明承载它的请示（`harness task block --ask <id>`）：那条请示必须已发出，停止闸门也会拦下没指明已发请示的阻塞——发一条不相干的请示不能换来放行。请示过了 `by` 期限要有一个动作：跟进（`harness ask followup <id> --note "…"`，可带新期限 `--by`）、约新期限（`harness ask reschedule <id> --by <when>`）、答复或撤回。下一次检查（停止闸门或简报）写明那个期限和这些动作一次；该期限记在请示上（`reminded_by`、`reminded_at`），不会再提醒。新期限到期前不出声；已答复或已撤回的请示永不提醒。没有请示也没有阻塞的任务不受影响。

**如果只等一项已经发出的审批**，按 `harness dod check` 显示的阻塞命令操作。命令省略 `--ask` 时，保留完整的 `--need` 参数，红线操作还要保留目标。CLI 在阻塞和停止时分别核对任务、工作树、待批状态和渠道接收的具体内容。普通阻塞无需再发通知。另有建议、紧急工作或事故仍会通知，额外需求仍要单独请示。渠道接收不能证明人已读或同意，操作仍须获得授权。收到答复后先核对申请状态，再恢复任务。没有记录通知内容指纹的旧回执不能用作等待凭据。

**每个检出一个手头任务。** 同一仓库的兄弟 git 工作树是不同检出：各自有自己的焦点（工程师主目录里的 `tasks/focus-<checkout>`，是检出 git 目录的短摘要）。在一个工作树聚焦的任务在另一个工作树里不是手头任务，所以停止闸门、简报、时钟以及一个工作树里的 `harness done` / `dod check` / `checkpoint` 永远不会解析到兄弟工作树里拿起的任务（把任务换过去的那个会话仍受它约束，见下）；`in_hand` 回退和停止闸门的队列只提供植根于它们所运行检出的任务。会话、证据、记忆和任务仍属于工程师，跨检出共享；任务记录指明它的工作区根（`Task::root`）。仍然只有旧版单一 `tasks/focus` 的主目录可以继续工作：那条记录只对它所属任务的检出生效，无法归属时只对主检出生效，且永不被链接工作树信任。

一个目录属于哪个检出，harness 从 git 自己的文件里读出来，所以 git 回答得慢不影响结果。判断不了时，命令以退出码 1 结束，并说明 `cannot tell which checkout … Nothing was done.`：等 git 能回答了再运行一次。在 hook 里，普通操作照常进行，需要批准的操作会被拒绝，停下也会被拒绝。

任务记录了所属会话时，重启后仍按该会话检查收件箱。指定任务的审批跟随任务。未指定任务时，同一会话或归属不明的审批仍会阻塞验收。新建任务时，如果工作区只有未跟踪文件，系统会记录起始内容。只要这些文件保持原样且未暂存，就不会单独触发构建。修改或暂存这些文件会重新触发仓库检查。新增的 `.harness/` 项目文件和 `AGENTS.md` 仍需验证。

**任务可以换到干活的检出。** 任务在新建它的那个检出里检查。常见的情况是：任务建在主检出，活在工作树里干。于是别人合进主检出的改动、别人在那里没提交的文件，都算到这个任务头上，任务关不掉。这时在工作树里运行：

```sh
harness task move --here
```

之后任务就在这棵工作树里检查，只算它那条分支上的改动。任务的状态不变；在手的任务从此只在这个检出里在手。任务没关之前，换检出的那个会话在旧检出里也不能停下。你所在的检出不是任务检查的地方时，`harness task focus`、`harness dod check` 和停止被拒时的提示都会说明。

换检出不能用来绕过检查：

- **只能换到同一个仓库的另一个检出。** 克隆出来的是另一个仓库。
- **从哪里算起，harness 自己从历史里读。** 就是分支离开默认分支的那个提交，分支后来合并了也一样。没有选项能填提交。项目设置里的 `base` 写的是分支才算数；仓库有远端时，还得是远端有的分支。在默认分支上，从任务开始的地方算起。
- **原来从哪里算起，整份留在任务记录里**（`task.json` 的 `moves`）：目录、分支、起点，以及其下每个仓库的基线。
- **不再计入的东西会被点名，并且要写理由**：`--why "<是谁的，或者合到哪里了>"`。包括：
  - 旧检出里没提交的文件；
  - 任务开始之后在新旧两个检出里做的提交，合没合并都算，只要还有分支带着它；
  - 旧检出里有、默认分支上没有的提交；
  - git 说不清的部分：它给检出记的日志没记到任务开始的时候，或者默认分支换成了另一条。

  你用 cherry-pick 或变基带过来的提交在这里照样计入，不再点名。别人合进来的只报个数：提交在默认分支上，而且日志写明是从外面来的，例如拉取。其中如果有在第三个检出里为这个任务做的，或者是由一条已经删掉的分支压缩来的，harness 分不出来。
- **没了结的事跟着任务走**：这个任务还没人答复的审批请求、它占着的租约，以及它的会话在旧检出里收到、还没分类的消息。
- **换过就看得见。** 交接、`harness dod check`（带 `--json` 也有，任务关闭之后也有）、`harness task show`、`harness done`，以及任务关闭时发给你的消息，都写明从哪里换来、现在从哪里算起、现在和原来各算多少个文件、留下了什么、理由是什么。根目录下的某个仓库在新检出里没有时，也会写明它不再检查。
- **只要旧检出里有过改动，门禁在新检出里就照跑**，哪怕那里看上去什么都没改。

分支合入了默认分支，或者同一棵工作树里开始了下一个分支，就再运行一次：按同样的规则从新的分叉点算起。已关闭的任务不能换，在[通道](#通道同时在后台做几个任务)里的任务不能换；目标检出已有别的手头任务时，在手的任务也不能换过去。LayerFS Workspace 里，由 `harness task focus` 把任务带过去。

**任务的目录没了，谁接手就跟谁走。** 任务还没结束，它的工作树也可能不在了：有人删了它，或者租约到期后 `harness gc` 把它归还了。那里再也检查不了任何东西，`harness dod check` 和 `harness done` 会说明这一点，并给出有用的命令。在同一仓库的另一个检出里接手它：

```sh
harness task focus <id>
```

从此任务就在这里检查。命令用一行说明，任务日志里也会记下。什么都不重新计量：改动仍从任务开始的地方算起，所以不用写理由。旧目录里没提交的东西已经丢了，日志里同样写明。下列情况任务留在原处：

- 它的目录还在。这时按上面的规则用 `harness task move --here`；
- 在另一个仓库里。克隆出来的算另一个仓库，整个挪到别的路径的仓库也算；
- 任务记录里没写它属于哪个仓库，例如目录在仓库顶层之下。这时先把目录放回原处，工作树用 `git worktree add`；
- 在缺它一部分工作的检出里。它的工作指它那条分支上的提交；那条分支没了，或者它本来就不在任何分支上，就是 harness 为这个任务跑过东西的那些提交。由压缩合并带进来、内容相同的，不算缺。缺哪些提交，`harness dod check` 会点名。可以在它那条分支的工作树里接手，或者写明为什么不用检查它们：`harness task move <id> --here --why "<合到哪里了>"`；
- 在通道里。`harness lane drop <id>` 把它交还。

任务开始之后别人合入过改动时，就在它自己那条分支的工作树里接手，这样检查时不会带上别人的改动。磁盘没接上时，它上面的目录看起来也像没了：先接上磁盘。

**放下任务必须有人发话。** 停止闸门把 Agent 约束在手头任务上，所以暂停、取消或切换到另一个任务不能成为出路。每一项都需要人——在他们自己的终端，或由 Agent 指名他们这样说的那条消息：

```sh
harness task pause --why "the vendor moved the date" --from M-12
```

消息必须存在且比任务新；系统会向人展示被当作了授权的话（通知事件 `parked`），如果是误读，人可以用 `harness task focus <id>` 重新拿起任务——对已取消的任务也有效，但同样只能由其发话。Agent 只能独自决定自己临时起意且从未开始的任务。侧线工作根本不需要切换：直接做，然后 `harness done --task <id>` 关闭。

任务 ID 为可读性生成——见[任务 ID](task-ids.zh-CN.md)。记录**只**位于**工程师主目录**（0.2 中是 `$HARNESS_HOME/tasks/<id>/`）——永不在仓库里。要把任务迁移到另一台机器或另一位工程师，导出并导入一个可移植任务包：

```sh
harness task export <id> --out payment-retry.task.json
harness task import payment-retry.task.json            # here; --to <engineer> for another engineer on this machine
```

任务包携带任务记录、交接、请示，以及任务记录引用的证据记录——还有只在交接里出现的那些，这样下一位 Agent 在正文里读到的编号就能打开。交接里提到、而本工程师的存储拿不出来的编号，会在导出时、以及导入时再一次，列为「未携带」并说明原因：绝不悄悄漏掉。每个文件都绑定 SHA-256。任务包不携带租约、授权、焦点指针、其他任务、记忆、收件箱、日志、产物，或工程师的身份与策略。原始日志默认不携带，需要 `--with-logs`：每条记录仍带命令、退出码、提交以及日志的 SHA-256 与大小，未带原始日志的记录导入后标为「原文未附带」，不算已核对。写入前，导出会列出将带走的文件及大小，发现常见敏感内容时拒绝导出，只指出位置、绝不回显内容；人可按编号逐项放行（→ [检查能找到与找不到什么](cli.zh-CN.md#配方)）。导入在写入前校验全部内容，把 `root` 重指向本地检出（任务包的 root 不在本机时用 `--root PATH`），并拒绝用不同内容覆盖已存在的任务 id 或证据。

**动态粒度：** 一个父任务打开期间可以派生无限多个**分叉**（`harness task fork`）处理侧线；分叉可以等兄弟分叉（`--after`，循环依赖被拒绝），每个分叉用自己的完成标准关闭并**回写**父任务交接；只要有分叉未了结，父任务就不能关闭（`forks` 项指出每个未了结的分叉；写明理由取消分叉即为了结）。在另一个检出里接手的分叉会绑定到那里并在那里检查；`harness task export --with-forks` 会带上未完成的分叉。父任务 **done** 之后，可以发起无限多个**追问**（`harness task inquire`）回答后来的问题；每个回答归档到父任务上，并成为**下一次提问的上下文**。→ [任务脉络](task-lineage.zh-CN.md)。

## 完成标准

「完成」是软件领域最被滥用的词。在这里它是一个清单，每一项都由 Agent 的信心以外的东西判定。

每个任务都有**通用项**：

| 项 | 何时通过 |
|---|---|
| `acceptance` | 任务至少声明了自己的一条验收项 |
| `inbox` | 人的每条消息都已归类 |
| `approvals` | 该任务没有仍在等待的授权请求 |
| `handoff` | 交接已更新且不含机器相关路径 |
| `verify` | 项目的验证命令在当前代码树上通过 |
| `committed` | 没有未提交的内容 |
| `pushed` | 分支已推送到远端 |
| `leases` | 任务启动的东西没有还在运行或遗留 |
| `checks` | 仅当改动放松了验证它的检查时出现：做这件事的 agent 以外的人或会话已看过 |

再加上项目的 `[[dod.item]]` 条目，以及**任务自己的项**（`D1`、`D2`、……），在创建时定义、范围变化时修改（`harness dod add`、`harness dod rm --why`）。修改「完成」的含义是允许的，但绝不静默：被移除的项连同理由于留在记录中，并像豁免一样列在给人看的关闭报告里。通用项不能为单个任务移除或豁免；人可以在 `[dod] disable` 下为项目关闭某一项。

一项通过三种方式之一判定：

- **命令**——`harness dod add "Retry tests pass" --check "make test-retry"`；退出码 0 即通过，运行留存为证据；
- **证明（attestation）**——`harness dod attest D1 --evidence "limits read against the contract, E-20261224-8c9e54"`；用于命令无法判定的事。只有 agent 自己的说法会被拒绝：证据要指明一次通过的运行（`harness prove -- <command>`，在任务开始后记录，且不是单纯的 `echo` 或 `true`），或人确认此事的那条消息（`M-3`，原话会引在记录里）。人在自己的终端里可以用自己的话证明；另一个 agent 会话在 `harness dod review` 下读过成品文件后，用 `--review <digest>` 证明；
- **豁免（waiver）**——`harness dod waive D2 --why "<reason>"`；在交接和关闭记录中可见。带 `--until <when>` 时为有期限豁免，时刻过去后该项重新打开；`--compensate "<control>"` 和 `--because <class>` 记录补偿控制及其所属阶梯等级。

**验收项可以声明签收人（#234）。** `harness dod add "<item>" --signer "<人或角色>"`，任务自己的项也可在创建时用 `harness task new … --dod "<item>" --signer "<谁>"`；项目的 `[[dod.item]]` 写 `signer = "<谁>"`（带不带 `run` 都行）。这样的项只有签收人能关闭：在 Agent 会话里，对它执行 `harness dod attest`、`harness dod waive`、`harness dod rm` 都会被拒绝并说明该找谁，因此没有他们 `harness done` 关不掉任务。签收人在自己的终端或通过已登记渠道签收（任务项用 `harness dod attest`，项目项用其 id）。签收记录保留被当作他们的身份（`by`：`tty` 上是工程师的名字，已登记渠道则取 `[auth] channel_identity` 里的身份，否则为 `unverified`）、渠道、时间、所看内容的版本（项文字与评审快照摘要的摘要）和提交。这些内容变化或签收之后的提交都会让签收失效并重新打开该项。本机同一系统用户下它能防什么、防不了什么，见[授权](authorization.zh-CN.md#它拦不住什么)。

**改动不能靠自己放松过的检查来验证。** 契约记住的是门禁的命令行；命令实际运行的内容是文件，测试也是文件。harness 把任务与它开始时的提交比较（包括未提交的改动）：门禁背后的 make 目标、package 脚本或脚本文件运行的内容变了，或者整个改动里测试、断言变少，或跳过的测试变多，就会出现 `checks`。新增测试、移动测试、改注释都不会触发。如果改动是对的，由另一个 agent 会话读过 diff，或由人同意，再带上 `harness dod check` 显示的摘要记录下来：`harness dod attest checks --review <digest> --evidence "<what was compared, or M-3>"`。之后再改这些地方会重新要求。它只计数，不理解含义：断言被换成更弱的，或测试运行器自身配置的改动，它看不到；是哪个会话在说话，取自该会话的环境变量。

`harness dod check` 评估全部内容，只有全部通过才退出 0。`harness done --summary "<one line: the outcome>"` 关闭任务并记录验证时的提交和证据 id（记录留在工程师主目录，永不提交）。

**频繁检查很便宜。** 代码树未变时，已通过的命令不会重跑：结果按工作树内容缓存。失败从不缓存。这同时回答了两个失败模式——跳过验证，以及每次编辑后重跑整套门禁。

**完成标准状态属于检出。** 判定缓存（`dod-cache.json`）、最近判定（`dod-last.json`）和检测到的验证命令（`gates.json`）位于工程师主目录 `projects/<project>/checkouts/<checkout>/` 下，键与焦点相同的 git 目录摘要。一个工作树缓存通过的检查永不会被兄弟工作树信任，写入是带锁的合并，所以同一检出里的两个会话会保留彼此的回执，而不是替换文件。此前布局写入的主目录仍然可用：旧的跨项目 `projects/<project>/dod-cache.json`、`dod-last.json` 和 `gates.json` 只作为一次性种子，给其 `dod-last.json` 点名的任务所属检出（无法归属时为主检出）；其他检出永不信任它们，它们也永不被删除。

**它是强制的，不是建议。** Agent 工具有停止 hook 时，带着未完成项结束回合会被拒绝并列出未完成项。没有时，`harness drive` 从外部维持循环。持续尝试停止而中间没有任何进展的 Agent（默认三次拒绝）不会永远循环：任务变为 `stalled` 并通知人。同一回合里的每次停止都会判定，被拒绝之后的那次也一样。等待正在运行的子 Agent 或检查时，每次等待可以暂停一次。无法读取的项目文件或任务记录本身就是拒绝的理由——看不见的闸门不会打开——如果闸门本身崩溃，它仍然约束住，然后把任务交给人。

**推进队列的请求只对本轮有效。** 开启 `[stop] advance_queue` 且手头没有任务时，单独发出“继续推进队列”，停止检查会拦一次并点名下一项可执行的任务。仅询问队列情况、引用该指令或只要求交付一项工作时，无关任务不会打断答复。既不发送提问也不附带答复的宿主保留原有的一次提醒。

**列出的未完成事项要去做。** 最终消息列出尚未完成的事项（「TODO」「遗留」「待办」「remaining」「pending」「follow-up」）时会被拒绝，直到做完。没有标签的列表项只在同时有结果断言时计入。事项只有在同一行引用阻塞任务（先 `harness ask add` 和 `harness ask send`，再 `harness task block --reason "…" --need "…" --why-human "…" --ask <id>`）或待批的授权请求时才能留下。同一措辞的断言缺少证据只拒绝一次；之后的只计数留档。人暂停任务后（`harness task pause`，或把消息归类为 `--kind stop`），原先在做这个任务的会话不再被挑战：暂停把该会话记在任务上，它的后续回复放行，别的会话列出清单仍会被要求去做。

本轮消息已关联同仓库另一工作区的活跃任务时，首次拦截会记住该关联。请在答复目录用原任务编号重新核对。用运行记录回应清单时，记录须在拦截后产生，属于原任务且对应答复版本。任务的焦点、关单要求和不同提交间的证据边界保持不变。

确实需要等待决定的事项，在待办清单中每行引用一条独立的授权请求。停止检查会到原任务的工作区核对归属，排除其他任务或会话的申请。待批记录只解释等待原因，不授予权限，也不能证明操作已经发生。

**没有任务不是逃生通道。** 在已初始化的仓库里，手里没有任务的会话（harness 中途安装，或未创建任务）在声称结果后停止会被拒绝一次，并被指向 `harness task new`——一句话不是记录。断言引用的证据 id 会按与任务相同的规则对照项目自己的运行和提交检查；刚用 `harness done` 关闭任务的会话在报告一条已验证的记录，可以通过。

## 证据

没有运行的断言只是猜测。每次验证都会被记录：

```sh
harness verify                                   # the project's gate
harness prove --label bench -- make bench        # any command
harness evidence list
harness evidence show E-20260301-9d8892
```

每条记录保存命令、工作目录、退出码、耗时、完整输出、提交和分支，以及用 `--artifact` 指名的文件，还有项目 `[evidence] artifacts` 声明匹配、且在本次运行期间写入的文件。记录还保存该命令所运行脚本、make 目标或 package 脚本的**内层 argv**（`meta.json` 的 `argv`，`harness evidence show` 以 `argv:` 行打印）：每条内层命令实际运行的完整词列表，脚本不论在仓库内还是仓库外，都会读出来。同一脚本、同一提交上的两次运行可以只在 argv 上不同——比如 `cargo test -q` 与 `cargo test`，静默标志会压掉按名称引用所需的逐测试行——`argv` 就是区分它们的那一字段；`harness upkeep` 也比较它，所以这种两次运行不会被读成同一次检查时红时绿。没有内层命令的记录（普通单条命令）不写 `argv` 键，更早的记录没有它也照常可读。记录至少保留 100 天——这个下限无法通过配置取消；写得更小的数（包括写成 90 的）会被提高到 100，并说明已提高——`harness gc` 移除更旧的记录。Agent 工具交出会话记录时也会一并保存。装 harness 之前的会话，用一条命令收进来（→ [过去的会话](sessions.zh-CN.md)）。

完成标准和关闭记录通过 ID 引用证据，所以「它通过了」永远可以被打开查看。

**被改过的记录不算通过。** 每条记录生成时会计算各文件的摘要，并在记录之外串成链。之后日志、元数据或产物有变化时，`harness evidence show` 指出是哪个文件并以 2 退出，`harness dod check` 和 `harness done` 会重新运行该检查，引用这次运行的确认和最终消息会被拒绝。harness 开始保存摘要之前的记录显示为「未校验」（`not verified`），不会被当成改过。以不带日志的任务包导入的记录显示为「原文未附带」（`omitted`）：命令、退出码、提交和日志摘要都在，原始输出不在，不算已核对。没能保存的产物——缺失、复制失败、或超过单文件 64 MB / 单次运行 256 MB 上限——会连同原因一起列出。`meta.json` 读不出来、或已封存的记录目录不见了，算被改过，不算未知。如果以后要证明没有被改写过，把 `harness evidence show` 输出的 `seal:` 一行贴到这台机器改不到的地方（→ [这条链看不出什么](architecture.zh-CN.md#证据用链式摘要封存)）。

**脱敏后复制到本机之外。** 在 `engineer.toml` 设了 `[mirror] target` 时，每条写完的记录会复制出去：本地目录（`dir:/路径`）或从 stdin 接收负载的 shell 命令。所有文件先脱敏（私钥、常见 API 令牌、中国大陆手机号和身份证号），`MIRROR.json` 把发出的文件与 SHA-256 绑定，并记录原始封印和脱敏过哪些文件。发送失败不影响本地记录，只进入队列，用 `harness evidence mirror --flush` 重试；`harness evidence mirror --verify` 按清单核对恢复后的本地副本。脱敏只覆盖这些形状，不覆盖任意个人数据。

## 时钟

每个有截止时间的任务处于一个时间模式中，每次查看时重新计算：

| 模式 | 剩余时间 | 改变什么 |
|---|---|---|
| `blitz` | ≤ 1 小时 | 一个目标，范围砍到必须有；立即铺开；窄验证；不等待批准——走可撤销的路线 |
| `sprint` | ≤ 4 小时 | 并行独立部分；工作时窄验证，完整门禁一次；最多等批准 15 分钟 |
| `standard` | ≤ 24 小时 | 先规划；委派执行；完整验证；最多等 2 小时 |
| `deep` | 更长 | 先设计再写代码；记录决定；顺手偿还技术债；最多等 8 小时 |
| `overdue` | 已过期 | 先说出来，与人重新规划，削减范围 |

每个模式带三个上限，`harness clock` 会打印：后台通道数、等你答复的时长、必过检查之外的检查用时。[项目文件](configuration.zh-CN.md#projecttoml)里的
`[time.<mode>]` 可以修改。

- **等待到时不等于同意。** 下一次 hook 提醒 Agent 一次：走可撤销的方案并撤回请求，或者把任务标为受阻。你两小时没说话时，它不再等。
- **只有项目说可省的检查才能省。** 给 `[[dod.item]]` 写上 `further = true`。其余的总要跑，超期也一样。没跑的写明 `NOT RUN`，收尾时也会列出。
- **时间不够会早说。** 必过检查平时的用时超过剩余时间时，你会收到通知。

模式在会话简报里，当前时间随人的每条消息一起带上——Agent 自己没有时钟，而「你上次说话是 6 小时前」会改变下一步该怎么走。`harness clock` 打印模式及其含义；`harness task due` 修改截止时间。

## 交接

`HANDOFF.md` 位于任务记录旁边。顶部区块由 harness 从任务重写（状态、截止时间、完成标准及通过情况）；下面的内容属于正在做事的人：当前状态、决定及理由、下一步、引用、带日期的日志。

```sh
harness checkpoint -m "Backoff implemented; idempotency key still missing for refunds" \
  --next "test_refund_retry"
harness handoff            # print it
harness handoff --check    # is it portable?
```

`--next`写的是回答「我现在做什么」的那一行。它放在「## Next steps」的**最前面**，原有内容按顺序留在下面；带日期的日志照旧追加
——一条命令，下一个人需要的两半都写了。会话简报会把这第一行显示为 `Next:`，所以你写在那里的，就是下一次会话看到的。

三条规则让它跨会话、模型、Agent 工具和机器工作：

1. **它和任务记录一起留在工程师主目录，以任务包形式迁移。** `harness task export` / `harness task import` 把任务、交接及其引用的证据移到另一台机器或另一位工程师；不会向仓库提交任何东西（`harness sync` 会说明）。
2. **引用是工作区相对的。** `harness handoff --check`——以及完成标准中的 `handoff` 项——拒绝绝对路径、主目录、任何以 `/` 开头的链接目标，以及经 `../` 或符号链接解析到工作区外的链接。正文里的接口路由（例如 `/api/orders`）不是文件，可以通过；正文路径检查的根目录名单为 `/Users`、`/home`、`/root`、`/private`、`/var/folders`、`/tmp`、`/opt`、`/mnt`、`/Volumes`、`/data`、`/srv`、`/etc`、`/usr`、`/workspace` 和网络共享。
3. **它描述的就是下一个人眼前的代码。** 检查点会记下写这条记录时内容的摘要——只有摘要，没有文件名。**放下任务**时，`harness done`、`harness task pause` 和 `harness task block` 会在内容已经变过之后拒绝通过。git 以内容命名树，所以把记录描述的内容原样提交不算改动；没有记下摘要的记录也不算过期。平时还在做的时候，这只是停止时的一句提示，绝不拦截；导出时会提示但仍然写出任务包——任务常常正是因为知道它的 Agent 已经不在了才被导出。

被压缩或恢复的会话会被要求：以交接为准，而不是以自己的记忆为准。

## 收件箱：前台

人在一次对话里说话；工作有很多任务。没有结构的话，一条消息会被执行、执行一半、或遗忘。提示词钩子会记录每条消息（`M-1`、`M-2`、……），Agent 停止前必须逐条**归类（triage）**。没有钩子时，用 `harness inbox add --summary "<脱敏摘要>"` 补录，归类时使用返回的编号。

```sh
harness inbox triage M-7 --kind change --task T-20260301-add-retry --note "also retry on 429"
```

| 类别 | 含义 | 接下来做什么 |
|---|---|---|
| `task` | 新工作 | `harness task new "<title>" --from M-7 …`（消息必须指名任务：创建时用 `--from M-7`，或 `--task <id>`；没有时归类会被拒绝，消息保持未处理） |
| `change` | 已有任务的定义变了 | 更新它的完成标准 |
| `question` | 他们想要一个答案 | 回答它 |
| `decision` | 他们对悬而未决的事做了决定 | 记入交接。加 `--scope task` 表示对整个任务有效：每次拿起这个任务都会先列出它，简报里也有 |
| `feedback` | 他们希望工作怎么做 | 指定 `--scope personal`、`--scope task` 或 `--scope project` |
| `stop` | 停止或切换 | 任务暂停，Agent 可以停止 |
| `other` | 都不是 | — |

仅仅是一条批准（`approve R-…`）的消息会自行归类。

只有人自己写的才算消息。Agent 工具的通知、子 Agent 的报告、其他会话发来的消息都不记录；它们和人的话同在一条提示词里时，只记人的话。人引用报告时写在句子里、缩进写，或放在工具标明的粘贴内容里，它都仍是这条消息的一部分；照工具送来的原样复制、又没有粘贴标记的，和送来的报告看不出区别，不会记下。收到报告也不算新的一轮：停止被拒绝的次数会一直累计，直到人再次发话（[`max_blocks_per_turn`](configuration.zh-CN.md)）。

较早的版本会把这类报告记成人的消息。它们留在记录里，在 `harness inbox list --all` 中标为 `not the human's`。它们不再卡住停止；凡是以人的话为准的命令（`--from M-7`、`harness dod attest`）都会拒绝引用，并说明原因。任务已经据此接下的要求仍然有效，直到你把它放下：`harness inbox triage M-7 --kind other --note "<原因>"`。

归类是停止闸门读取的内容：没有类别的消息会卡住停止。`harness inbox triage M-7 --kind task` 没有 `--task` 会被拒绝（退出 1），而不是记成已归类却没有任务；在该规则之前写入、没有关联任务的 `task` 记录会留在 `harness inbox list` 里，像未归类的消息一样卡住停止。

### 记录共享规则

收到任务、决定、变更或反馈时先判断谁要遵守。旧记录无需迁移。收件箱在截断正文前用中英文词组识别团队规则及反复执行的工程约束，单独记录待复核标记。标记可跨会话保留。识别可能漏报或误报，不能代替对原意的复核。

`harness inbox list --all` 可查看候选及例外。候选被当作个人或本次要求时，用 `--note` 解释原因。普通变更不能跳过范围。用 `harness task new` 的 `--from` 关联候选时，先按项目规则跟踪。混合消息将共享部分关联项目，单次部分写入本次完成标准，个人部分单独补录脱敏摘要。不要把整条混合消息存为偏好。

在已接入仓库，`harness memory add --type feedback` 需要 `--from` 引用本检出已归类的个人偏好。带候选标记的原消息即使改了范围，也不能直接写进记忆。确需索引且已获准时，提交并核验项目依据后才可执行 `harness memory add --type reference --from M-8`，仅保存仓库内的路径。不要附加正文、名称或跨项目选项。

- **个人偏好**（`personal`）如汇报风格，获准后可写入个人记忆。
- **本次要求**（`task`）如这次限定测试范围，写进关联任务的完成标准。
- **项目规则**（`project`）对后续贡献者也成立，首次提出时就写入 Git。`change`、`decision` 或 `task` 引入长期要求时也可指定此范围。

例如，用户要求每次新增导出字段都更新示例。先将这项要求关联到手头任务，也可以用 `--task <id>` 指定任务。

```sh
harness inbox triage M-8 --kind feedback --scope project
```

先查最贴近当前模块的规范和测试。已有规则就修复缺失的入口或检查。新规则只写一处，说明适用条件、例外和验证方法。规则正文放在自动生成区之外，原话、个人信息和凭据留在仓库外。规则冲突时请负责人决策。引用缺失或失效时任务无法完成。

提交后重新归类，一次列出全部引用。给每个参数加引号，避免 shell 解释特殊字符。

```sh
harness inbox triage M-8 --kind feedback --scope project --rule 'AGENTS.md>docs/export.md#Update export examples' --rule 'tests/export.rs#examples_match'
```

路径相对于仓库根目录。规范引用从 `AGENTS.md` 或 `CLAUDE.md` 开始，也可从模块内的同名文件开始。每个 `>` 前面的文件都要写有下一个路径。规则就在入口里时，只需 `--rule 'AGENTS.md#Update export examples'`。`#` 后是最后一个文件中实际存在的连续文本。可直接引用 `tests/` 下的测试等检查。任务会在已提交版本（`HEAD`）、暂存区和工作区分别核对引用。

引用有效只能证明规则有据可查。运行对应测试，故意让示例过期，确认检查能拦截。另用空白记忆和全新克隆验证第二款工具能否找到要求，分别记录这两项结果。

迁移旧反馈时，只在本地审阅获准使用的记录。先去重、确认要求仍有效，再逐条补录脱敏摘要，优先引用已有规范。不要整批导入记忆。转交或移除项目引用时用 `--note` 说明原因。检查在同一工程师的本地目录里跨会话跟随任务，未采集的消息和工具自己的私有写入不可见，覆盖率应标为未知。导出任务不会携带待处理的归类记录，交接前先提交规范。其他人要在默认分支获得规则，还需合并并更新检出。

## 模型分层、委派与驱动

所有事都用最强模型又慢又贵；所有事都用最便宜的会在难的部分失败。harness 区分**角色**、**层级**和**运行器**：

- 角色 `architect`、`planner`、`reviewer`、`debugger` → `flagship` 层级；
- 角色 `coder`、`tester`、`runner`、`scribe` → `flash` 层级；
- 一个层级是一个 Agent CLI 加一个模型，在 `engineer.toml` 中设置——任何 CLI、任何模型、任何厂商。

```sh
harness route                     # who does what
harness delegate --role coder "Implement backoff in client/retry.py per the handoff; run make test-retry"
```

`delegate` 写一份**工单**——任务和为什么做、交接的相关部分、指令、边界以及要求的回复格式（`RESULT / CHANGED / EVIDENCE / CHOSE / OPEN`，其中 `CHOSE` 写工单没说清、席位自己定了的事）——在该层级上运行，并把输出留作证据。返回的内容是一个断言：仍由完成标准决定。

它启动的 `claude` 不会把自己当成你会话的一部分。在 Claude Code 会话里运行时，包括桌面应用的会话，harness 会扣下 Claude Code 和应用给那个会话设的变量：会话 ID、收件箱令牌、账号、由谁托管。会话的思考强度（`CLAUDE_CODE_EFFORT_LEVEL`）也扣下，否则它会盖过运行器命令里的 `--effort`。[Claude Code 文档](https://code.claude.com/docs/en/env-vars)里归你设的变量照样传，会话里是什么值就传什么值，例如 `CLAUDE_CONFIG_DIR`、`ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN` 和 `CLAUDE_CODE_USE_BEDROCK`；其中少数几个，例如 `API_TIMEOUT_MS`，值可能是应用设的。`harness drive`、`harness session distill` 和通道用的是同一份名单；在 Orca 终端里跑的通道，从那个终端的环境开始。在云端会话里只扣下思考强度：那里的 `claude` 要靠其余的变量给提交签名，也要靠它们才有自己的会话 ID。

你自己的服务地址和令牌请写在 `~/.claude/settings.json` 的 `env` 里；设了 `CLAUDE_CONFIG_DIR` 的，写在那个目录的 `settings.json` 里。每个 `claude` 都会自己读这个文件，派出去的也一样，所以写在那里的思考强度对它们也生效。会话没有交给命令的东西，harness 看不到：`CLAUDE_CODE_OAUTH_TOKEN` 只留在 Claude Code 自己手里，shell 配置里的服务地址和令牌会被应用覆盖。

`harness drive` 是面向没有停止 hook 的 Agent 工具以及无人值守运行的外层循环：它在手头任务上启动 Agent，Agent 停止时检查完成标准，把未完成项发回去，直到任务完成、阻塞，或迭代与时间预算耗尽——然后标记任务 `stalled` 并通知人。

### 通道：同时在后台做几个任务

一个会话可以继续和你对话，其他任务在后台推进：

```sh
harness task new "Export as CSV" --no-focus --check "exports :: make test-export"
harness lane start T-export T-retry     # a worktree, a branch and a headless agent for each
harness lane list                       # how each stands
harness lane wait                       # returns when one has something to tell; run it in the background
harness lane stop T-retry               # ends the worker, keeps its work
harness lane resume T-retry             # goes on from the handoff
harness lane limit 1                    # fewer at once from now on
```

- **互相隔离。** 每条通道有自己的工作树和分支（在检出旁边的 `<仓库>-lanes/` 里）、自己的 Agent 会话和交接。通道从最近一次提交开始，这里没提交的改动不在其中。
- **数量有限。** 同时运行几条由任务的时间模式决定：没有截止时间为 2 条，超过一天为 4 条，其余为 3 条（[配置](configuration.zh-CN.md#engineertoml)里的 `[lanes] most` 可以固定这个数）。机器压力偏高时少一条，压力严重时不启动新的。其余按看板顺序排队，`harness lane list` 写明原因。`.harness/project.toml` 的 `[lanes] limit` 可以为单个项目调低。
- **一句话就能调整。** 你说「同时跑五个」或「一个一个来」，Agent 就用 `harness lane limit <n> --from M-n` 记录。它对这个仓库立即生效，直到你另有指示；`auto` 恢复原来的数。Agent 自己只能调低。
- **按记录汇报。** 在这个检出里下一次发消息或开始会话时，每条通道的结果说一次：完成、未完成、受阻、中断，或有问题待答。「完成」指任务已关闭，并且完成标准在最终代码上重新检查通过；后台自己说完成不算。
- **可以接着做。** 进程已经不在的通道显示为中断。`harness lane resume` 会在同一个工作树里从交接继续。上一次运行启动的进程还活着时会拒绝，避免两个 Agent 共用一个工作树。
- **由你或前台会话合并。** harness 不做合并，只指出被多条通道改过的文件。已完成通道的工作树会归还，分支保留；有未提交改动的工作树也保留。`harness lane drop` 按同样的规则放弃没做完的通道。git 忽略的文件会随工作树一起删除。
- **用你自己建的工作树。** `--worktree <path>` 在已有的工作树里工作，并且从不删除它。

**新通道优先用 LayerFS。** 默认模式 `auto` 从第一条新通道起就优先挂载与当前提交匹配、可读的本地基线。指定的工作树和已有通道优先。未绑定基线、绑定失效或基线不可用时，启动信息说明原因，通道使用 Git 工作树。复核已有任务时沿用原工作区，保留尚未提交的改动。开始分叉后若失败，该任务停止，重试前先核对提示中的归属记录。

用 `harness lane list` 查看每条通道创建时选用的后端。加 `--json` 时，`backend` 的值为 `layerfs`、`git` 或 `provided`。最后一项表示调用方指定了工作树。该字段不表示挂载当前仍然可用。

为当前提交准备经过审查、与本机工具链兼容的目录，只放 Git 忽略的 `node_modules` 或 `target`，不要包含凭据或整个仓库。将 LayerFS 2.0.1 或 2.0.2 加入 PATH，使用本机私有的 `dev` 存储，每份基线取新项目名。在仓库里执行以下命令。

```sh
layerfs project init dev/warm1 /absolute/path/to/reviewed-seed --json
# 将 COMMIT 替换为上一步输出的完整 LayerFS 提交号。
git config --local harness.layerfsBase "$(git rev-parse HEAD) dev/warm1 COMMIT"
```

`HARNESS_LANE_BACKEND=git` 关闭自动挂载，`HARNESS_LANE_BACKEND=layerfs` 要求新通道必须挂载，无法挂载就停止。Git 提交、工具链或 ABI 变化后重新准备并绑定。程序校验提交号，ABI 由准备者核对。

每个分叉的 `work` 下有独立、锁定的 Git 工作树。Claude Code 和 Codex 在其中运行，Orca 按完整路径打开终端，无法打开时改用后台进程。不改变其他应用自行创建的工作树。

后端中断可能丢失未提交写入，请及时提交。通道移除和 GC 会保留这些挂载。回收前核对挂载外的 `owner.json` 与工作区列表，确认没有进程或客户端继续使用，保存需要的忽略文件。在前台仓库用 Git 解锁并移除干净的关联工作树，再用 LayerFS 回收对应的挂载和分支。归属不明时禁止丢弃数据。磁盘预算需包含共享存储和保留的挂载。

普通 Git 通道的前台会话在 Orca 里运行时，由 Orca 建工作树并在终端里显示通道（[集成](integrations.zh-CN.md#orca-与-cc-switch--coexist)）。

**存活检测、确认退出后接管与告警。** 进程死掉或长时间不动的通道，要等下一次查看才显示为中断——你不在时没有任何告警。 [`experiments/rec-08/`](../experiments/rec-08/README.md) 给出反向的离线分类器与看门狗：只用真实信号——pid 存活、lane 记录的 standing 与更新时间、Claude Code 的 `result.is_error`、退出码与最近进展时刻——把一个执行实例判成正常完成、明确报错、进程死亡、长时间无进展或仍在运行。交付证明只来自通过的检查、已记录的交付或 lane 的 `done` standing，工具调用量不算证明。失联实例只告警一次；只有旧进程确认结束、退避已过、代次预算尚有余量，才把同一工作项交给下一代次，并带上上轮记录，任何时刻最多一个代次可写。退出未确认、进程仍存活、人工停止或预算耗尽都只升级、不抢占。纯 Rust 镜像在 `rust/src/liveness.rs`，由 `cargo test --test rec_08` 与 Python 模型对拍；没有改动任何产品命令。

因为任务、交接和完成标准都是普通文件——位于工程师主目录，以可移植任务包迁移——同一个任务可以在一台笔记本上由一个工具开始，在云端由另一个工具完成。

## 发生了什么，为什么

先把发生的事放到同一个时钟下排好序：

```sh
harness timeline --since 2027-01-10T09:00:00Z --until 2027-01-10T11:00:00Z \
  --import deploy=deploys.csv --zone deploy=+08:00 --import logs=app.log --match 'logs=ERROR|timeout'
```

它把提交、有记录的运行和事件，与你导出的文件合并。文件每行一个事件，文本、CSV、JSON 都行，时间用 ISO 8601。
每一行都写明来源。有三件事会直接说明，不会猜：

- **`no data`**：这段时间没人记录，不等于没有发生。
- **时间没写时区**：文件会被拒绝，直到用 `--zone <轨>=<偏移>` 写明。
- **`~`**：时钟分不出谁先谁后。已知的偏差用 `--skew logs=5s` 给出。

再写下可能的原因。先后顺序证明不了什么：

```sh
harness hypothesis add "retry=3 floods the bank" --predicts "errors only with retry=3"
harness hypothesis refute H1 --by "app.log:3, the first error is older than the deploy"
harness hypothesis confirm H2 --with E-… --without E-…
```

证实需要这个任务的两次运行：一次有这个原因，一次没有，而且结果不同。两次运行还要在记录上有区别：命令、提交，或
`harness prove --on <what>=<value>` 写明的内容。什么都没变，却一次通过、一次失败，说明检查不稳定；那是现象，不是原因。

之后，根因要引用已证实的假设（`H2`），或写明 `Unknown:`。`harness report lint` 检查报告，`cause` 项检查交接里的
`## Root cause`。harness 只核对引用的假设是否已证实；两次运行测的对不对，由评审判断。
→ [本仓库一次故障的回放](../examples/incident/README.zh-CN.md)

## 记忆与教训

**记忆**归工程师所有，每个 Markdown 文件存放一条事实，如个人偏好或[共享规则](#记录共享规则)的索引。其他贡献者清空记忆后也应当能从 Git 找到项目要求。

```sh
harness inbox triage M-9 --kind feedback --scope personal
harness memory add --type feedback --from M-9 "Use concise replies"
harness memory search deploy
```

最相关的记忆会出现在会话简报中。配置了 [OpenViking](integrations.zh-CN.md#openviking--bridge) 时，新事实也会发往那里；会话开始时简报还会问服务器一次（最多 500 毫秒、最多 `recall_limit` 条），把命中作为一条 `Recall:` 行放在本地 `Remember:` 行之后，本地行已经显示过的跳过。`recall_in_brief = false` 时不发请求。

**自动记下。** 默认开启。本人可在自己的终端运行 `harness memory auto off` 暂停。候选以明文保存在 `candidates.jsonl`，与加密提问档案分开。重复自动确认时仅写入本地。当一条消息被归类为个人反馈（有
`--note` 就记它，否则记消息本身），或者任务、项目的某个检查先失败后通过时，harness 写下一条**候选**。不调用任何模型。

```sh
harness memory candidates           # 记下了什么，在哪里见到的
harness memory confirm C-1          # 人类认可：变成记忆或教训（agent 要用 --from M-n 指明哪句话）
harness memory drop C-1             # 记错了：不会再提出
```

候选只是猜测。简报里把最新的两条标为未确认。它不会变成检查项，也不会传给别人。另一条消息或另一个任务里出现同样的事，
它就自动确认；30 天内没有再出现就不再显示。超过 300 字，或像密钥、个人信息的内容不保存。

**教训**是工程师自己的错误。第一次，教训是一条笔记。第二次（`harness lesson add --same L-1 …`）先问一句：犯错的人动手时看得到这条规则吗？

- **看不到**：缺的是信息，不是检查。把规则写到下一个人动手前会读到的地方：`AGENTS.md`，或者那类活开工时会读的文档。
- **看得到**：说明文字不管用，应该不再只是文字：

```sh
harness lesson promote L-1 --check "make docs-check" --text "API docs regenerated"
```

把它变成项目里以后每个任务都必须通过的完成标准项。这就是自我改进循环：文字拦不住的错误变成检查，而不是再提醒一遍。`harness retro` 读取日志并显示时间花在哪里——停止闸门最常抓住哪些项、任务多久停滞一次、豁免了什么。

### 把知道的传给别人

教训只属于学到它的工程师，直到人说可以传：

```sh
harness lesson share L-3 --to bob --run E-20261225-1a2b3c --from M-12   # or --to all
harness lesson shared                # who holds it, and whether the mistake came back there
harness lesson withdraw L-3          # take it back from everybody who got it
```

- **要带证据。** `--run` 写明一次通过的运行，证明这条规则有效。没通过的运行会被拒绝。
- **由人决定。** Agent 要写明人的那条消息。没有时什么都不会传，harness 会打印教训原文、传给谁和那次运行，方便请示。它不核对那条消息说的是不是这条教训。
- **在哪里学到，就在哪里有效。** 某个项目的教训只在那个项目里出现；用 `--everywhere` 记下的，在所有项目有效。
- **接收方看得到出处**，在会话简报和 `harness lesson list` 里都有。如果他们也犯了，用 `harness lesson add --same` 记一次，`harness lesson shared` 就会指出：文字没起作用，该做成检查。“没有再记到”不能证明是这条教训的功劳。
- **传的是知识，不是层级。** 一位工程师能接什么，仍然只看[他做成过什么](record.zh-CN.md#谁做过这样的事)。

**记忆**也这样传，同样由人决定：

```sh
harness memory share staging-reset --to bob --from M-12   # again, after you changed it: brings the copy up to date
harness memory shared                                     # who holds it, and whether it is still what you know
harness memory withdraw staging-reset
```

记忆是事实，所以附带的是来源，不是运行。事实会过期：你改了或忘掉了自己那份，`harness memory shared` 会指出来，再传一次就能更新对方那份。它不会覆盖接收方自己的记忆；接收方改写过的，从此归他自己。关于某个人的记忆（`--type user`）拒绝外传。传过去的副本不会发给 OpenViking。

**playbook** 是你做某类事的方法，写成一页。harness 自带一批，你自己的和它们放在一起：

```sh
harness playbook add money --file money.md --title "Moving money" --when "refunds, payouts"
harness playbook                                                     # the ones that ship, yours, and what others gave you
harness playbook share money --to bob --task T-20261224-refunds --from M-12
harness playbook shared                                              # who holds it, and how often it was opened there
harness playbook withdraw money
```

传的时候要附上一个用过它、已经关闭的任务。harness 不核对当时是不是真按这一页做的。没人读的方法什么也改变不了，所以 `harness playbook shared` 会数它在那边被打开过几次。接收方在 `harness playbook` 里按适用的事情找到它，会话简报不会列出。和记忆一样，再传一次就更新对方那份，也不会替换接收方自己的内容。一页最多 12,000 字符，不能和自带的重名。

三者都不会传给属于其他组织的工程师。属于团队的知识放进[组织仓库](data-organization.zh-CN.md)，检查跟着项目走。harness 不会检查文字里有没有隐私，同意之前请先读一遍。

#### 传到另一台机器

不同机器上的工程师共用一个 git 仓库，要私有，并且只做这一件事。在团队里，负责人用 `harness team exchange <repository>`
指定它，每位成员以自己的团队名加入。名单上还没有这个仓库时，每人加入一次：

```sh
harness exchange join git@example.com:team/knowledge.git --as ada --from M-12
harness memory share staging-reset --to @bob --from M-13    # @ is an engineer on another machine; @all is everybody there
harness exchange sync                                       # hand over and take in; bob's machine does the same
harness exchange list                                       # who is there, and when each last synced
harness exchange leave
```

- **上面说的跨机器都成立**，只是要两边各 `sync` 一次：更新、收回，以及 `harness lesson shared`、`memory shared`、`playbook shared` 的内容。看到的是对方上次同步时的情况。
- **不会自动运行。** 不同步，就什么也传不过去，也收不回来。
- **同一台机器上的同步轮流进行。** 第二个会说明自己在等第一个。传出或收回一条内容不用等它们。
- **传出去的就是同意时的那一份。** 之后你改了自己的，对方不会变，要再传一次。
- **它会离开这台机器。** 能读这个仓库的人都能读到；`withdraw` 之后，仓库的历史里仍然有。回到你这边的只有数字：教训又记了几次、关闭了几个任务、页面打开了几次。
- **能向这个仓库推送的人，就能把文字放到你的 Agent 面前。** 加入要由人决定；团队负责人把仓库写进名单时，即视为这项决定。收进来的都标明是别人的，不会替换你自己的内容。harness 不核对某个目录是谁推送的。
- **你移除或改写过的，保持原样**：同步不会把它放回来。

**skill**（Agent 工具里的 `~/.claude/skills/<name>` 等）也这样传，而且只能这样传：同一用户在一台机器上的工程师，本来就共用工具里的 skill。

```sh
harness skill share pdf --to @bob --task T-20261224-forms --from M-12   # then `harness exchange sync`
harness skill list                               # on bob's machine: what waits for a yes
harness skill show ada/pdf@1a2b3c4d5e6f7081      # every file of it
harness skill accept ada/pdf@1a2b3c4d5e6f7081 --from M-7
harness skill shared                             # who installed it; `harness skill withdraw pdf` takes it back
```

- **同步不会安装 skill。** skill 会起作用：工具会自己加载它，它可以带程序，还可以要求免询问使用工具。所以要由那边的人同意，而且只对他看过的那份内容有效。内容变了，要重新同意。
- **每次同意之前，harness 都会列出它有什么**：哪些文件，其中哪些是程序，`SKILL.md` 还设了什么，例如 `allowed-tools`。它不判断是否安全，请自己读一遍。
- **装到 harness 已接入的工具里**，重名时换个名字。在那边被改写过的就归那边，更新和收回都不会动它。收回时只删除 harness 写入的文件。
- **只传文本**，最多 50 个文件、200,000 字节，不能有链接。隐藏文件（`.env`）和 `__pycache__` 不传。用其他文件名存放的密钥发现不了。`harness skill shared` 不知道 skill 有没有被用到。
- 项目里的 skill 跟着仓库走，插件里的跟着插件走。

某个项目的教训或记忆，只在项目 id 相同的地方出现。目前的测试是在一台 Linux 机器上用两个主目录和一个本地仓库做的，还没有在真实的两台机器之间、或经过代码托管平台跑过。

## 你自己的几台机器

同一个人的两台机器可以保持同样的记忆和教训，中间不需要服务器。

```bash
harness peer pair
```

会显示一个一次性配对码。在另一台机器上，用你自己的终端运行：

```bash
harness peer join ABCD-EFGH-JKLM-NPQR
```

之后在两台机器上各运行 `harness peer serve`，运行期间保持一致；`harness peer sync` 只同步一次，对方要在监听。找不到对方时用
`--at <地址>` 指定。`harness peer list` 查看，`harness peer remove <编号>` 解除。

- **记忆和教训全部传过去，包括偏好。** 技能、候选、任务、证据和授权不传。只配对你自己的机器。
- **同一条记录以较新的改动为准**，删除也算改动——这里的「较新」指至少差一整秒。记忆只记到写入的那一秒，不记毫秒，
  所以同一条记录在同一秒内的两次改动是分不出先后的：两台机器都会留下正文哈希较大的那一条。它们彼此仍然一致，
  只是一致在哪一条是任意的，和谁写得更晚无关。被替换掉的文字保留在 `peers/replaced/`。记忆的时间按 harness 写入时算；
  删除和手工改过的文件，按第一次同步时看到它算，并且永远不会早于它所替换的那条改动——所以一台时钟比自己的记录还早的
  机器（跑快之后被校正，或者从快照恢复），不会用先写的内容盖掉后写的。声称写于未来的记录，按本机第一次看到它的时间算。
- **谁能做什么。** 配对、监听、解除由人类在自己的终端完成。agent 可以运行 `sync` 和 `list`，不能写存放密钥的 `peers/`。
- **链路。** 使用 Noise（`snow`），配对时固定双方密钥；配对码参与配对握手，只能用于一台机器，十分钟内有效，只容许几次输错。监听中的机器
  对局域网里的询问只回答随机编号和端口，不报名字。
- **限制。** 没有任何东西会替你启动 `serve`。一次同步最多 8 MiB。解除配对会停止之后的同步，但收不回对方已经拿到的。有些网络和防火墙会
  丢掉“谁在线”的询问，这时用 `--at`。目前在一台 Linux 机器上用两个主目录测试过，还没有在两台真机之间跑过。

## 租约与回收

Agent 会启动开发服务器、创建临时目录、构建工作树和容器——然后忘记它们。任务启动的任何东西都应登记：

```sh
harness lease add process 48213 --note "dev server on :8080"
harness lease add path /tmp/load-test-data --ttl 2h
harness gc --task T-20260301-load-test      # stop and remove what that task holds
harness gc                                  # everything expired or orphaned, plus evidence past retention
```

**归还任务自己的工作树。** 如果手工登记了未结束任务的根工作树，且未指定清理命令，结束任务前可运行 `harness lease release <id>`。
工作树干净且有远端跟踪分支或标签包含 HEAD 时，只解除租约，保留目录供任务最后检查，含子模块也一样。之后再单独退役该工作树。
额外工作树仍由 Git 正常删除，Git 拒绝删除时保留租约。删掉的工作树里如果有未结束的任务在检查，harness 会点名这个任务，并说明[它怎么继续](#任务)。

**hook 只登记能证明归属的东西。** 每条命令返回后，以及每个回合结束时，harness 会把会话留下的东西登记到手头任务名下，并在命令返回后告诉 Agent：

- 进程：环境里带有本会话的 `HARNESS_SESSION`，并且仍在 Agent 之下运行，或由它的 shell 留下。自行转为守护进程的（构建服务、`tmux`）可能还在为别人服务，`harness lease list` 把它列为未知（`unknown`），harness 不去动它；
- 容器：`docker run -d` 打印了 ID，并且这行命令里没有别的东西可能打印它；或者由 `docker compose up -d` 启动：compose 在命令运行目录的项目里列出了它，
  引擎也说明它是在这条命令运行期间、在那个目录创建的。项目里更早的容器不动。Podman 和远程引擎启动的，会说明没有登记；
- 工作树：`git worktree add` 在运行期间新建的。之前就在的不算这个会话的，不管它的命令怎么写。

所以会话的命令发现你自己建的工作树或容器已经在那里时，它们仍然是你的。在 Claude Code 里，命令等你批准时你做的也算你的，只有批准前的最后三秒除外；其他工具不说明等了多久，等待的时间会算进命令的运行期间。命令运行期间你或另一个会话做的，和命令自己做的看起来一样，会算成它的。有两种情况能看出不是它做的：git 说没有建成工作树（`fatal: …`），或者 Claude Code 说命令失败了。

**会话结束时归还。** hook 在后台启动 `harness gc --auto`，同时处理你登记的、已到期或任务已关闭的进程、容器和工作树。会话崩溃时它的 Agent 进程已经不在，之后任何会话的下一次 hook 都会补上。容器会连同写在里面的数据一起删除。工作树有未提交的改动、有不在任何分支上的提交、有写了原因的 git 锁、有会随工作树一起丢掉的子模块改动或历史，或有未关闭的任务或进程在里面工作时会保留，`harness lease list` 写明原因，一小时后再试。没有写原因的锁，以及树已经成形后仍留着的 `initializing` 锁，会先解开再按同样的规则检查。干净且含子模块的树随后会被删除：git 不加 `--force` 会拒绝，harness 只在上述检查通过后使用一次 `--force`，不会用它去解开写了原因的锁。删除问的是这棵工作树自己所属的仓库，所以租约里记下的根目录已经不在、或记成了父仓，也不能因此留住它。还没 `git add` 的新文件也算未提交的改动，哪怕你的 git 设置成不显示它们（`status.showUntrackedFiles = no`）。**仓库让 git 忽略的内容不会拦住工作树，会随它一起删除**：`.gitignore` 点名的 `target/`、`node_modules/` 或 `.env` 都随其余部分一起删除，归还时会说明有多少条这样的路径一并没了（`worktree removed (2.0 KB, with 1 path git ignores)`）。这是有意的决定，不是疏漏。若让被忽略的内容拦住工作树，任何构建过的检出都再也回收不到任何东西；而仅从被忽略路径的形态上，也分不出陈旧的构建目录和手写的 `.env`——所以 harness 听你自己的 `.gitignore`，不去猜，但会说明删掉了什么。想保留的被忽略内容，就提交它、把它挪出工作树，或者给这个工作树单独登记一条租约。在这之前手动运行 `harness gc --auto`，会列出还留着什么、为什么、何时再试。路径以及带 `--cleanup` 命令的租约仍要等 `harness gc`。想让某样东西在会话结束后继续存在，就自己登记：`harness lease add process <pid> --ttl 3d`。`[resources] auto_reclaim = false` 关闭自动归还。

把进程和会话联系起来的是环境变量，目前只有 Claude Code 会把它传给自己运行的命令。在其他工具里什么也找不到，仍要用 `harness lease add`。macOS 会隐藏系统自带程序的环境变量。以上都是在 Linux 上用替身代替 Agent 工具运行的，还没有在真实会话里跑过。

项目目录失联时，请参阅[任务归档说明](task-gc.zh-CN.md)。

**归还了多少。** `harness gc` 会给出总数：`Reclaimed 1.1 GB of disk, 2.8 GB of memory and 7.2 cores.`（归还了 1.1 GB 磁盘、2.8 GB 内存和 7.2 个核）。停止登记过的进程之前，harness 先测量它和它下面的所有进程，之后只统计确实已经结束的。只写测到的数字；前面有 `at least`（至少），表示还有一部分谁也测不到：容器、`other` 类租约占用的东西，或系统不肯透露情况的进程。`harness gc --dry-run` 用同样的方式给出将会归还多少，并点名会保留的东西。

- **内存**指只因为这些进程在运行才存在的部分：它们写过的内容，不论还在内存里、被压缩还是被换出。几个进程共享的页只算一次，系统可以重新读取的文件不算，所以它小于把 `ps` 的 `RSS` 逐个相加。在 macOS 上，它是「活动监视器」给每个进程显示的内存，减去其中重复计算的部分；在 Linux 上，它是 PSS（按比例分摊的常驻内存）去掉文件的部分。
- **核**指至少半秒内用掉的处理器时间：7.2 个核表示当时有 7.2 个处理器在满负荷工作。

**资源吃紧。** 磁盘用到 90%、五分钟负载达到每核 2，或内存用到 90% 时，下一次发消息或开始会话会提醒一次，并指出登记的东西占用最多的任务（见[配置](configuration.zh-CN.md#engineertoml)里的 `[resources]`）。文件缓存不算占用的内存。Linux 容器自己有内存上限（cgroup v2）、并且离上限更近时，以上限为准。

`leases` 项在任务仍持有你登记的东西时让任务保持打开，所以清理是完成的一部分，而不是人情。从哪个目录登记的都算，包括别的项目；
`harness gc --task <id>` 会把它们全部归还。登记给别的任务、或没有登记给任何任务的，一律不动；hook 在别的项目里发现的也不动，
它随自己的会话归还，除非加上 `--all`。不带 `--task` 的 `harness gc` 归还手头项目里到期的；加了 `--all`，或手头没有项目时，
所有项目的都归还。

**没有租约覆盖的东西。** `harness gc` 还会读自己所站检出的工作树清单，点名每一个在所有租约之外的工作树——它占了多少，有没有被锁以及锁的原因（带原因的锁显示为 `locked: <reason>`，无原因的裸锁显示为 `locked, with no reason recorded`），以及目录已经不在时说明 `git worktree prune` 能清掉那条记录。只点名，到此为止：harness 没有登记过的工作树，可能是另一个会话的检出，也可能就是你正待着的那个，锁也是别人的决定。要让它被 `gc` 归还，先解锁（`git worktree unlock <path>`），再用 `harness lease add worktree <path>` 登记租约。其它没有人登记的东西——进程、容器、临时目录——它仍然看不见，并且照直这么说。

租约属于任务、检出（`root`），以及用 `--env` 记录的环境。`dev` 里占 `:8080` 的开发服务器和 `staging` 里的
`:8080` 是两条租约，不是一条；浏览器 profile 目录的路径里带着任务与环境，因此 Cookie 不会在两者之间共享：

```sh
harness lease add other port:8080 --env dev --task T-1 --cleanup "kill 48213"
harness lease add path .harness/local/browser/T-1/dev --env dev --task T-1
```

仍有活跃消费者的租约永远不会被回收：活着的进程、未到期的租约和未关闭的任务都会保住它。崩溃的拥有者（进程已死）
立即到期，`harness gc` 会执行拥有者启动资源时登记在租约上的清理命令——对开发服务器就是终止它启动的进程组，
因此不会留下未认领的监听。清理命令在登记租约时手头项目的工作区里执行，当时没有项目的，就在当时的目录里执行，而不是在运行
`harness gc` 的地方。那个地方已经不在时，就在一个空目录里执行，输出会写明这一点，因为换一个检出，同样的名字指的是别的东西。
在那里执行失败的租约会留在列表里，`harness lease release <id>` 在你所在的目录执行它的命令。除了自己写的文件，harness 只回收登记在本工程师名下的东西。无论以什么身份运行，都不会向 1 号进程或正在运行这条命令的进程发信号。

**不能确定的时候。** 在 macOS 上，harness 靠 `ps` 得知登记的进程是否还在运行。在沙箱里（例如 Codex 运行命令的沙箱）启动不了 `ps`；机器非常忙时，它也可能来不及回答。
这时 `harness lease list` 和 `harness board` 会写 `cannot tell whether it runs`（不能确定它是否还在运行），租约保留；`harness gc` 照常归还其余的，也说明这一点，并以退出码 1 结束。
进程号已经没有进程在用的，就是不在了，不靠 `ps` 也能看出来。

**写到一半被终止的文件。** harness 先把内容写进临时文件，例如 `.leases.json.6720227d.61925.tmp`（八位随机数，后面是写入进程的进程号），写完再改成正式的名字。
hook 超过时限，Agent 工具会终止它。要求退出的信号（SIGTERM、SIGINT 和 SIGHUP）会等到改名完成；登记或归还租约时，还会等到 journal 记下这一条。
SIGKILL 不会等：临时文件留下，里面的改动没有生效。写入进程已经不在，并且一小时内没有人动过这个文件，`harness gc` 就会删除它。
它查找整个机器主目录，但不看其他工程师的主目录，也不看证据：证据到了自己的保留期才清理。`harness gc --auto` 和 `harness gc --task` 不动这些文件。
在 macOS 上看到的是：Claude Code 2.1.288 先发 SIGTERM，1.3 秒后发 SIGKILL；Codex 0.160.0 直接发 SIGKILL。

## 报告

报告是为读者写的。`harness report --for <audience>` 打印一个骨架，第一行是结论，形态贴合读者：

| 受众 | 读者 | 他们需要什么 |
|---|---|---|
| `programmer` | 评审或继续代码的人 | 微观视角：改了什么、在哪里、怎么证明的 |
| `architect` | 拥有系统形态的人 | 宏观视角：边界、依赖、权衡、债务 |
| `quality` | 对稳定性负责的人 | 双向兼容性、覆盖率、失败与回滚 |
| `lead` | 只有一分钟的管理者 | 结果，以及你需要的决定或支持 |
| `product-logic` | 产品经理 | 规则：情境 → 结果，以及你选择的默认值 |
| `product-design` | 设计师 | 用户遇到的流程 |
| `visual` | 评判外观的人 | 屏幕与状态，前后对比 |
| `business` | 业务负责人 | 用他们的单位表示的影响与结果 |

`harness report lint <file>` 检查草稿：结论在最先且简短，整体在预算内，读者绝不能错过的少数要点被标出——是少数，不是全部。安装了停止 hook 时，埋没结论的长最终消息会被发回。

在 `engineer.toml` 的 `[report]` 中设置 `audience`，可以指定平时的读者和篇幅。默认保留原有检查，并统计普通回答仅因格式被退回的情况。在同一节设置 `advisory_reply_style = true` 后，普通回答不因缺加粗、开头以冒号结尾或缺少读者栏目而单独重写。例如，负责人问一个事实时，不必补一句“无需决策”。篇幅限制、含糊结论、编号解释和事实核验仍然有效。

给某个任务指定读者（`harness task edit --for quality`），或在回答第一行写 `For: quality`，长回答仍按这位读者的报告要求检查。短答仍检查编号。用 `harness report --for lead,quality` 生成多份报告后，可一起检查数字和未完成项是否一致。

完成回合的日志中，`turn.reply` 记录进入回答检查的次数（`checks`）、只有普通回答格式问题的次数（`style_only`）、实际要求重写的次数（`blocks`）以及最终回答和重复段落的显示宽度（`final_width`、`repeated_width`）。缺失或 null 表示未测量。重复只统计至少 16 个字符的完整相同正文段落，多出的每份计一次。超过 64 KiB 跳过重复统计。新增指标不保存正文，也无法统计宿主显示了多少条中间消息。

普通暂停和完成通知只在同一渠道已接收同一状态和内容时去重，记作 `notify.duplicate`。失败可重试，事故、紧急任务和审批照常通知。渠道接收并不代表人已阅读。无法读取或锁定回执时，优先发送，可能重复。

## 日志

以上一切都会写入只追加的日志：任务开启与关闭、停止闸门拒绝、批准、长期授权、委派、hook 错误。它是 `harness retro` 读取的内容，也是你想知道你的工程师实际做了什么时读取的内容。
