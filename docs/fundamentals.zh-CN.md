# 工程基本功

[English](fundamentals.md)

好的团队测过才说能用，发布前知道怎么退回去，上线后会回来看，出事先止血再查原因。时间一紧或换了人，这些习惯就容易走样。harness 会逐项点名要求。执行 `harness init` 后就生效，不用配置。

## 什么时候要求什么

每个任务原有的[完成标准](concepts.zh-CN.md)不变：验收项、验证、提交、推送、交接。其余各项只在用得上时出现。

| 条目 | 何时要求 | 怎样算满足 |
|---|---|---|
| `scope` | `module`（P6）及以上 | 交接里的 `## Scope`：给谁用、怎样算有效、这次不做什么 |
| `reproduced` | 标题或[任务来源的那条消息](#修缺陷)说有东西坏了，且改动了代码 | 同一条命令先失败、后通过，或交接里的 `## Reproduction` |
| `measured` | 改动了代码，且标题承诺更快或更省，或交接里写了提升多少 | [改动前后各跑一次同一个基准](#性能结论)，或交接里的 `## Measurements` |
| `tested` | `module`（P6）及以上改动了代码；[分量重的改动](#分量重的改动)在任何层级都要求，基础设施除外 | 新增或修改了测试；改数据结构时，要有名字带 `integration`、`e2e`、`api` 或 `migrate` 的通过记录；或交接里的 `## Tests` |
| `reviewed` | `system`（P7）及以上；分量重的改动和 `[risk.high]` 里的路径，在任何层级都要求 | 另一个 agent 会话或人读过这次改动 |
| `debt` | 改动新增了 `TODO`、`FIXME`、`HACK`、`XXX` 或 `TEMPORARY(`，却没写明你的未完成任务或 issue | 标记里写明其中之一，或已删掉标记 |
| `repaid` | `harness task debt` 建的任务 | [有提交去掉了标记](#留到以后的事)，或交接里的 `## Repaid` |
| `rollback` | `module`（P6）及以上；改动涉及数据库迁移、Terraform、Helm 或 Kubernetes 文件，或者是[发布版本](#发布版本)时，任何层级都要求 | 交接里的 `## Rollback` |
| `rollout` | `system`（P7）及以上；[发布版本](#发布版本)时任何层级都要求 | 交接里的 `## Rollout`：版本、放量步骤、先后顺序、通知谁 |
| `decided` | `system`（P7）及以上；改数据结构或接口契约时，任何层级都要求 | 有答复的疑问、任务上写下的一条[判断](#判断力)，或交接里的 `## Decisions` |
| `observed` | `system`（P7）及以上；[发布版本](#发布版本)时任何层级都要求 | 用 `harness task watch` 留下的任务 |
| `agreed` | `cross_org`（P8）及以上 | 交接里的 `## Owner map` |
| `adoption` | `platform`（P9）及以上 | 交接里的 `## Adoption` |
| `worth` | `platform`（P9）及以上 | 交接里的 `## Worth`：带来什么、花多少、因此不做什么、什么情况下停 |
| `parts` | 任务[拆成了几块](#拆解) | 每个验收项都有人承接、有命令检查或已签收，且每一块都已完成 |
| `accepted` | 只对 [`field`](#选择角色) | 交接里的 `## Acceptance`：谁在何时、什么环境确认了哪个版本 |
| `versions` | 只对 [`device`](#选择角色) | 交接里的 `## Versions`：哪些版本一起试过、哪些没试 |
| `timeline` | 事故 | 交接里的 `## Timeline` |
| `cause` | 事故，或记了假设的任务，且交接里写了根因 | 交接里的 `## Root cause` 引用[已证实的假设](concepts.zh-CN.md#发生了什么为什么)，或写明 `Unknown:` |
| `aftermath` | 事故 | 交接里的 `## Temporary changes`，以及一个负责根因、有期限的关联任务 |

按层级要求的条目，在任务改动了文件之后才出现。只改 Markdown 之类的文档时，不要求 `scope`、`tested`、`reviewed`、`rollout`、`rollback`、`observed`、`adoption`、`accepted` 和 `versions`。高层级包含低层级的全部要求。没写层级的任务按 P5 算，除非改动的文件或事故触发，否则不要求这些。用 `harness task edit --layer system` 设置层级，用 `harness dod list` 查看任务要满足什么。

harness 只能看到这一节写了内容，判断不了方案是否可行。请在评审时读一遍，或者真的演练一次回滚，用 `harness prove` 记录。

### 层级是角度，不是大小

层级是一个人站在什么高度想这件事。它跟改了多少文件、多少行没有关系，也跟改了哪些文件没有关系：改一行可以是 P8 的工作，写几千行也可以只是 P5。所以 harness 从不根据改动推断层级。改动碰了什么，说明的是风险：[分量重的改动](#分量重的改动)和[发布版本](#发布版本)在任何层级都会问。

Agent 可以调高层级；要调低，必须写明人在哪条消息里同意：`harness task edit --layer task --from M-4`。

### 发布版本

改动里包的版本号变了，就算一次发布。无论哪个层级，都要有 `rollout`、`rollback` 和 `observed`：怎么发、怎么退、之后谁来看。harness 从这些文件读取版本号：`Cargo.toml`、`pyproject.toml`、`package.json`、`plugin.json`、`manifest.json`、`composer.json`、`pubspec.yaml`、`Chart.yaml`、`setup.cfg`、`gradle.properties`、`build.gradle` 和 `VERSION`。依赖的版本、`-SNAPSHOT` 或 `dev` 版本，以及测试和示例里的包都不算发布。只打 Git tag 的发布、写在 `pom.xml` 里的版本，识别不到。

## 选择角色

```sh
harness engineer as            # the seven, and what each changes
harness engineer as founder    # human: choose one; an agent adds --from M-n
```

也可以一开始就用 `harness setup --as founder` 选好。角色会改变三件事：某些条目从哪一层开始要求，`harness report` 没写 `--for` 时写给谁看，以及你最高负责到哪一层。

| 角色 | 适合 | 更早要求 | 不按层级要求 | 报告读者 |
|---|---|---|---|---|
| `founder` | 五人以内团队的创始工程师 | `observed` P6 | `reviewed`、`agreed`；`rollout` 到 P8 才要求 | business |
| `ic` | 大团队里的工程师 | | | lead |
| `owner` | 方向负责人 | `decided`、`observed` P6 | | lead |
| `lead` | 团队 leader | `decided` P6、`agreed` P7 | | business |
| `field` | 在客户现场交付的工程师 | `accepted` P6 | | business |
| `cio` | 对整个组织的技术负责的人 | `decided` P6、`worth` P7 | | business |
| `device` | 软件运行在设备上的研发 | `versions`、`rollout`、`observed` P6 | | quality |

改动本身触发的要求对所有人都一样：创始工程师改表结构，照样要另一个会话读过。没有哪个角色会去掉 `tested`。角色不是职级，也不用来排名。

## 拆解

```sh
harness task fork "Refund service" --carries D1 --due 2d --no-focus
harness task fork "Ledger export" --carries D2 --after refund-service --no-focus
harness task needs ledger-export -t refund-service    # or order existing forks
harness task plan
harness task plan --all
```

每一块写明自己承接整体的哪些验收项。它一开始没有层级，只按自己的改动来要求。`harness task plan` 显示各块、互相等待的最长一串、哪里有风险、等谁答复、哪些块在等谁，以及没人承接的验收项。还在等未完成兄弟块的分叉不会被队列或看板的下一个推荐，看板会写明它在等什么；会形成循环的依赖被拒绝。各块了结之前，整体不能关闭：分叉完成（`harness done`），或写明理由取消（`harness task cancel <分叉> --why "<理由>"`，理由写进父任务交接）；没有理由的取消不算了结。在兄弟工作树里接手的分叉绑定到那个检出并在那里检查。`harness task export <父任务> --with-forks` 可以把未完成的分叉带到另一台机器。没拆过的任务不受影响，也没有 `forks` 项。

有风险是指：已经延期、没有日期、比整体还晚、比它要等的那块还早，或时间过半却没有一个验收项有结论。`--all` 只列出你所有未关闭任务里的风险和待答复的问题，其余只报数量。harness 不估算工作量：最长一串按块数算，不按天数算。

## 从提出疑问到签收

不需要另外填写需求单。`harness task card` 用任务已有的记录拼出一页，最后列出还没人说清的内容。

### 由别人拍板的疑问

```sh
harness ask add "Do discounted orders refund pro rata?" --who "Li Si" --default "pro rata, rounded down"
harness ask answer Q-20260301-a1b2c3 "Yes, rounded down" --from M-4
```

答复之前，先按默认值往下做。如果任务关闭时仍没有答复，`harness done` 和报告会把它列为假设。有了答复后，报告会写明谁在什么时候、哪条消息里定了什么。

### 签收

`harness dod attest` 会检查给出的依据：

- 消息说这一项没测或不对，就不能当作同意，哪怕其余部分是肯定的。如果否定的是别的事，用 `--quote` 写出确认这一项的原话。
- P6 及以上，以及没写层级的任务（在这里按 P6 对待），引用通过的运行时也要带 `--quote`，写出命令或输出里的原文，例如测试名。不相关的通过记录里找不到这样的文字。写了 `--layer task`（P5）的任务不要求。
- 失败的运行什么都证明不了，不管它打印了什么：引用它会被拒绝，拒绝里说的是那次运行、它的命令和退出码，而不是引文。
  从那次运行的输出里摘的原话，会被指出就在那里；要修的是那次失败。失败运行与一条能说明这一项的通过运行并列引用时，仍照旧接受。
- 在任务记录建立之前开始的运行同样什么都证明不了，再绿也一样。写下这一项的时候，它的结果已经在手上，
  于是这一项可能是照着结果写的，而不是结果回答了这一项。拒绝里会点名那次运行并说出这个理由，
  因为读到它的人要为此在任务下重跑一遍命令。记录建立之后开始的运行照收，哪怕是同一条命令。
- 消息被归为 `change` 后，在它之前签收的条目全部重新打开。由命令判定的条目会重新执行。

这里比较的是文字。有人没看就写“可以”，仍会通过；引用了正确的测试名，但断言写错了，也会通过。

### 修缺陷

标题常常看不出是在修缺陷：「数量算错了，修一下」，任务名会变成「计数不区分大小写」。所以任务来源的那条消息也会读，它报告的缺陷会连同消息编号记在任务上。`harness task new` 当场就说明要做什么，那时缺陷还看得到。超过 600 个字符的消息不这样读。识别靠的是词，所以会漏掉一些；如果把愿望当成了缺陷，在 `## Reproduction` 里说明即可。

修之前用 `harness prove` 运行能暴露缺陷的命令，修好后再运行同一条命令。如果已经改完，用 `git stash` 暂时撤掉改动，再运行一次。错别字、文案和格式类的修正不要求。harness 分不清失败是由缺陷引起的，还是你中途改坏的。

### 性能结论

```sh
git stash                                                    # the tree the task began with
harness prove --label bench -- ./bench/orders.sh 40000
git stash pop
harness prove --label bench -- ./bench/orders.sh 40000       # the tree as it stands
```

两次都要通过，命令相同，机器同类。harness 核对这些，并列出两次运行的编号、用时和平台，但不评判数字好坏。输入规模请写进命令，波动范围由基准程序自己打印。在别处测得的数字（比如生产环境）写到 `## Measurements`：改动前、改动后、来源、输入规模和机器。只在对话里说变快了，harness 不会发现。

行为变化用「场景｜Before｜After」三列表，每行写同一操作前后的结果。回归测试写在 How you know。若还有实测，同一节先放行为表，再放指标表。只有指标表需要 Reproduce、Evidence 和 Limits。

| 场景 | Before | After |
| --- | --- | --- |
| 回答问题时引用历史已合并 PR | 被误判为本轮交付，Stop 拦截 | 正确识别为历史引用，正常放行 |

重要实测写在拉取请求正文的 `## Before / After` 下。用 `harness report --pr` 打印模板，用 `harness report lint --pr body.md` 检查填写后的正文。
数字放在表格里，一行一个指标，两列数字可以一眼对比：`Metric`、`Before`、`After`。单位直接写在数值后面（如 `120s` 和 `45s`），也可以在 `Metric` 后保留单独的 `Unit` 列。
读者需要的其余信息——怎么复测、凭什么可信、适用范围到哪——写在表格下方，分别是 `Reproduce`、`Evidence`、`Limits`，写多长都行。
保留模板中的英文字段名，内容可以用中文。写明共同单位、前后实测值、两次版本或来源、复测命令、输入规模、环境、重复次数和适用范围。
即使聊天或临时日志消失，读者仍应能找到数字并复测。没有可比基线时，在 `Before` 格里写 `unavailable — 原因`，只报告观察值，不宣称提升。
工具检查字段，表格和表格取代的旧清单都认。评审人核对数据和可比性。交接记录与发布说明均链接该拉取请求。

## 设计、评审和测试

### 分量重的改动

改了什么决定要多谨慎，与任务写的层级无关。以下路径分量更重：

| 改动对象 | 识别方式 |
|---|---|
| 数据结构 | 迁移目录、带版本号的 `.sql`、`schema.sql`、`schema.prisma` |
| 供他人调用的契约 | `.proto`、`.thrift`、`.avsc`、`.graphql`，以及名字带 `openapi` 或 `swagger` 的文件 |
| 生产运行环境 | Terraform、Helm、Kubernetes |
| 钱或权限 | 路径中有 `payment`、`billing`、`refund`、`auth`、`permission` 等单词的代码 |
| 项目自己的核心路径 | [`[core] path`](configuration.zh-CN.md) |

换个名字就识别不出来，请在 `[core]` 里声明。测试和文档不算。项目写进 `[risk.high]` 的路径，同样要由别人读过。

### 由别人评审

`harness dod check` 会给出这次改动的摘要。由另一个 agent 会话读 diff，或由人在对话里同意。做这项工作的会话不能给自己签字。

```sh
harness dod add "The refund is not locked against a second request" -t T-20260301-refund    # each finding is an item
harness dod attest reviewed -t T-20260301-refund --review 3f9c2a1b77de0412 --evidence "read the diff for races and rounding"
```

每条评审意见（包括 PR 上的评论）都变成一个验收项，因此必须解决、豁免，或写明理由后删除。harness 不会自己读取 GitHub 上的评论。评审后又改了代码，需要重新评审；只改测试不需要。

### 留到以后的事

```sh
harness task debt "Retry is a fixed sleep" --cost "slow under load" --in 30d
```

它会新建一个有期限的任务。把任务编号写进注释：`TODO(T-…)`。新增的标记要写明你的某个未完成任务，或一个 issue。原来就有的标记不追究。

```sh
harness task debt                                                # what is left here, when it is due, where it is
harness task debt "Drop the old column" --cost "two writes per order" --when "./scripts/old-readers-gone.sh"
harness task due 20d -t T-20260301-debt-retry --why "the release comes first"
```

- **到期。** 到了日期，它在看板上前移，简报里也会点名。加了 `--when`，那条命令一通过就算到期。命令随 `harness dod check` 和 `harness done` 运行，每小时最多一次；也可以用 `harness task debt --check` 立即运行。看看板不会运行任何东西。
- **延期。** 改到更晚要写 `--why`。第二次起由人决定：`--said M-…`。最初的日期和延期次数一直保留。
- **还清。** 有提交去掉了标记，且验收项已满足，任务才能关闭。标记移到了别的文件，或随文件一起删除，清单会写 `look again`，提醒再看一眼。git 说明不了去向时，在交接的 `## Repaid` 里写清楚。

## 上线之前

```sh
harness task rollout
```

它在发布前给出一页：这次发什么、哪些[分量重](#分量重的改动)、放量步骤、怎么退、上线后谁来看、哪些只是假设、还缺什么。它只读记录，不会执行发布。

## 上线之后

```sh
harness task watch "refund complaints stay under 5 a day" --in 7d
```

它留下一个一周后到期的任务，并关联到这次上线的任务。关闭原任务不会关掉它。

## 复盘

```sh
harness retro -t T-20260301-refund
harness task improve "Refunds are rehearsed on staging" --in 14d -t T-20260301-refund
```

`harness retro -t` 把一个任务汇成一页：计划和实际用时、等别人的时间、需求中途改了什么、哪些条目重新签收过、失败的运行、上线后的观察、之后的修复，以及带负责人和期限的改进项。不需要另外填写。

如果修缺陷的任务和之前的任务在 90 天内改过同一份代码，或用 `harness task relate` 关联过，就会连到一起。关闭修复任务时，`harness done` 会写出之前的任务。改过同一个文件只是线索，不等于原因。这个版本之前关闭的任务没有记录改动文件，只能靠关联连上。

`harness task improve` 留下一个有负责人、有期限的任务。过期后会出现在看板和复盘里。事故需要有一个这样的任务，或者另一个负责根因、有期限的任务。

## 只给你自己看的成果

```sh
harness growth                       # a draft from the last 180 days
harness growth --gaps --layer P7     # what the record does not show yet
harness growth --out ~/half-year.md
```

`harness growth` 把平时的记录整理成草稿，用于述职或晋升。每件事列出：要解决什么问题、谁做了什么决定、做成了什么、结果如何、之后有没有返修、学到什么。每一行末尾都写明出处：任务、疑问、运行记录或教训。没人记录的内容会列为未记录，缺结果就空着，不会替你补。日常小事只报数量。过期删除的证据日志会标出来，所以请提前设置 `[retention] evidence_days`。

`--gaps` 拿记录和某一层级对照，默认是你负责层级的上一层。它列出哪类经历有记录（附最近的任务），哪类没有。不打分，也没有百分比。没有记录，也可能是做了但没写下来。P10（`company`）能列出的很少：方向对不对，要过几年才看得出来。

- 只读你自己目录里你自己的任务。没有查看别人的选项，也不会发送到任何地方。但能读你文件的人，仍然能读到这些记录。
- `--out` 写出的文件只有你能读，并且拒绝写进 git 仓库。
- 记录分不清哪些是你做的、哪些是 Agent 或同事做的。请自己写明你的贡献，并检查有没有不能外传的人名和数字。

## 事故期间

```sh
harness incident "refunds fail for 40% of users" --fact "500s since 16:02" --done "error rate under 0.1%"
```

它会新建一个紧急任务，并请人宣布事故，人发送 `approve R-…` 即可。人宣布之前，什么都不会放开。宣布之后，事先准备好的步骤直接执行，每次执行后发通知。没有配置[通知渠道](configuration.zh-CN.md)时，只记在日志里。

任务来源的那条消息听起来像是现在就有人受影响（「整个办公室都打不开页面」）时，`harness task new` 会用一行指出来，并给出把这个任务变成事故的命令：`harness task edit --severity incident --severity-evidence "…"`。之后，这个任务就要有时间线，遗留的事也要有人负责。在读过消息的人确认之前，它不算事故；这样做也不等于宣布事故，准备好的步骤仍然要用 `harness incident`，并由人发话。

平时从它提过的请求里准备一个步骤：

```sh
harness auth grant --like R-20260301-a1b2c3 --incident     # human: this exact step, only while an incident is declared
harness auth grant shared-change --scope cluster:rollout-undo:prod/pay:deployment/refund --incident
```

- 一个准备好的步骤只对应一个目标上的一个动作。批准回滚 `refund`，不包括回滚 `ledger`、重启，或退到指定版本。
- 事故任务未关闭时有效，最长四小时，之后需要人重新宣布。
- Agent 可以新建事故，但不能宣布。任务自称事故，不会放开任何权限。
- 事故期间红线照样询问：销毁数据、密钥、权限、花钱。

`harness playbook incident` 用一页写明处理方法，包括无法退回时怎么办，例如固件已经装到设备上。

## 守得住的日期

```sh
harness estimate                     # your dates of the last 90 days
harness estimate --days 180
```

你的计划通常准不准？不准的时候，你是不是在到期前就说了？`harness estimate` 读取你定过日期、已经完成的任务，包括所有项目：估时是你个人的习惯，单个项目往往不够数。它给出实际用时是计划的几倍，用中位数和中间一半的范围表示，个别失控的任务不会左右结果。它会点名差得最远的任务，并附上记录里有的情况：等别人、暂停、需求变化、失败的运行。不足 5 个任务时，不给典型值。

- 计划指你给的第一个日期。之后改日期，不会让数字变好看。
- 实际指从给出日期到关闭任务的日历时间。harness 没有按任务记录工作时长，所以夜晚、等待和暂停都算在内。
- 以下任务不计入，单独报数：没有日期，或只是沿用来源任务日期的；工作过半才定日期的；整体已计入的拆分部分；事故、上线后观察、欠债和改进项；已取消的；时间对不上的。过了第一个日期仍未完成的任务也单独报数，少了它们，数字会偏好看。
- 对延期完成的任务，它会说明有几个是在到期前改的日期。只在对话里说过的延期没有记录，页面会照实写明。

第一次给任务定日期时（`harness task new --due`、`harness task fork --due`、`harness task due`），后面可能跟一行提示：

```text
Your last 9 plans took about 1.8 times as long (1.3 to 2.6): `harness estimate`
```

只有计划达到 8 个，并且至少四分之三超出五分之一以上，才会出现。它不改日期，也不拦任何操作。日期定得太宽松时，不会提示。

和 `harness growth` 一样，这一页只给你自己看：只读你自己目录里你自己的任务，不提别人的名字，不比较人，也不发送到任何地方。但能读你文件的人，仍然能读到。任务各不相同，数字只说明发生了什么，不说明为什么。记录分不清日期是你定的还是别人给的，也分不清哪些是你做的、哪些是 Agent 做的。`harness playbook estimating` 写明方法：给范围而不是一个数，把承诺和估计分开，以及怎样说明日期有风险。

## 判断力

```sh
harness judge                        # 开工前：值不值得做、最多花多少、谁来定
harness judge test                   # 途中的某一个岔口
harness judge option --layer P8      # 同一件事，换个高度看
```

工程师的判断力，大多不在某个重大决定上，而在日常工作的一个个岔口上：

| 岔口 | 要判断什么 |
|---|---|
| `worth` | 值不值得做，该站在哪个高度看？ |
| `budget` | 最多花多少时间、钱和别人的精力？ |
| `who` | 谁来定，谁必须知道？ |
| `option` | 走哪条路，这个选择靠什么成立？ |
| `test` | 哪里最可能错，用什么能看出来？ |
| `turn` | 继续、换条路，还是停？ |

在每个岔口，`harness judge` 只给一个问题，也就是最贴合这件事标题和目标的那个，并写明去哪里看、好的回答是什么样。它不下结论，不打分；没有回答，也不会拦着你往下走。

场景是按标题和目标里的词找的，常常对不上。所以页面还会列出这个岔口的其他场景，由读的人自己选：`harness judge option --scene contract`。

**层级改变的是问题，不是工作的大小。** 比如一个导入任务，这个月因为一行坏数据失败了两次。站在 P5 看，要问的是哪一行弄坏了它，去掉修复后哪个测试会失败。站在 P7 看，要问的是为什么一行坏数据能让一整晚的工作停下，下次谁能赶在客户之前发现。最后改的可能是同样的十行代码，但看的东西和之后要做的事不一样。页面用的是任务的层级（`harness task edit --layer`），harness 从不替你建议层级。

**已经知道的事实**列在问题下面，以 `Known:` 开头，最多三行，每行都带出处：当初提要求的原话、相近的工作怎么收场和花了多久、动到了谁的文件、谁还没有回复、已有的决定、经常被修的文件、连续失败的运行。没有就什么都不说。工作是否相近是按标题里的词判断的，所以会漏掉一些，偶尔也会不相干。整页最多等 git 半秒，来不及读到的就不写。

### 记下判断

```sh
harness judge take option "One queue for all customers" --why "the largest one sends 40 a minute"
harness judge take option "One queue per customer" --why "two contracts promise it" --from M-4
```

一条判断写的是怎么做，以及它依据的事实，存在任务旁边。Agent 写的是建议。用 `--from` 指出人自己的消息，或由人在自己的终端里写，就是人的判断；之后 Agent 再提什么，都以人的为准。记录不会被改动：人选了别的做法时，两条都留着，下次做相近的工作，`harness judge` 会写明当时建议什么、人选了什么、为什么。下一次的建议，就是从这个差别里学的。消息原文会一并引出，谁都能看出它是不是这个意思。

**人只要照常说话。** 「不对，每个客户一个队列」和其他消息一样归类。如果它被归为决定、变更或反馈，而这个任务上还有建议在等人答复，`harness inbox triage` 会点出那条建议，并给出记下答复的命令。这句话是不是在答复它，由 Agent 读了判断，harness 不猜。

**对建议的答复，不用命令就会留下。** Agent 要等你时，会写下它打算怎么做（`harness task block --recommend "…" --ask Q-…`），你答复后它关闭这条提问（`harness ask answer Q-… "…" --from M-4`）。两者会并排留着：下次做相近的工作，`harness task new` 和 `harness judge` 会列出当时建议什么，以及你的原话。Agent 没有指明是哪条消息时，列出的是它转述的答复，并注明是转述。只说「可以」的不列。harness 不判断你同意与否，读的人一看便知。只在聊天里说过的建议，没有记录。

**反复改的，不靠标题相近也会带出来。** 半年内，人在两个以上的任务里改过同一个岔口的判断，以后任何工作走到这个岔口，`harness judge` 都会说明，并附上最近一次。`harness growth` 按岔口把它们全列给你自己看；同一个岔口到了第三次，会问一句里面是不是有一条共同的规矩。规矩可以写成[教训](concepts.zh-CN.md#把知道的传给别人)，下次会话就在手边，也能传给别人。`harness retro -t` 列出单个任务里改过的判断。这两处也会列出对建议的答复。没有比率，同意的也不计数。

P6 及以上的任务，`harness task new` 会用一行提到 `harness judge`。更小的任务，只有在人改过相近工作的判断，或相近的工作被取消、返修过时，才有这一行。它不是完成定义里的条目，记了 `option` 也不算满足 `decided`。

### 会提醒的预算

```sh
harness judge take budget "Two days" --why "ten people use the export" --stop-at 2d
harness judge turn
```

`--stop-at` 是该重新想一想的时间点。过了这个点任务还没完，会话简报会用一行说一次，只说一次。这时 `harness judge turn` 会写明当初为什么给这个预算，以及之后发生了什么。继续做也可以，但要重新记一条并写明理由，旧的仍然看得到。预算如果是人定的，只有人的新说法才能改。

它和别的限制不同。任务的期限（`--due`）是别人指望的日子，也决定[时间模式](concepts.zh-CN.md#时钟)。[奖励指标](economics.zh-CN.md#已落地的评估)是从外面看一个任务花的时间和决策消息数。[轮次预算](economics.zh-CN.md#轮次预算预留结算对账a3-记账)限制 token，超了就拒绝下一次调用。这里的预算是你认为这个问题值多少，它什么都不拒绝。

### 最后一步：拿预期和结果对照

```sh
harness bet add "Keep the queue in Postgres" --over "Kafka" --expect "the lag stays under a second" --in 30d
harness bet list
harness bet settle B-1 --missed --saw "4 s at the month's end"
```

少数难以撤回的选择，光记下判断还不够：选得对不对，没有检查能判定。harness 能做的，是拿当初的选择和后来的结果对照。在知道结果之前，写下你选了什么、放弃了什么、预计会看到什么、哪天回来看。到了那天，会话简报用一行提醒你，再把结果放到预期旁边。决定不做，也是一种选择。

- 预期写下后不能改，第一次给出的结果为准。之后学到的，另写一条。
- 「成立」要到那天或之后才能说。Agent 必须指出一次在写下之后通过的运行，或人自己的消息；人可以在自己的终端里直接说。「没成立」和「说不清」，任何人随时都能说。
- 每条都写明是谁的判断：Agent 的，或人的，并附上当时那条消息（`--from M-4`）。

以前的判断会在用得上时回来：新写一条，或新建一个相近的任务时，会有一行写明当时预计什么、后来看到什么，没成立的优先。`harness growth` 和 `harness retro -t` 会列出对应时间或任务里的判断。

不强制任何人写。任务上写了一条，就满足 `decided`，因为选择和放弃的选项都在里面。P7 及以上的任务有决定却没有写时，`harness done` 会问一次：怎么知道这个选择是对的。一个月几条就够，留给难以撤回的事。

它看不出的：预期本身有没有意义，好结果是靠本事还是靠运气。页面只列成对的预期和结果以及数量，没有比率，也不打分。两个选择是否相近，是按共同的词判断的，所以会漏掉一些，偶尔也会不相干。这些记录在你自己的目录里，不会发送到任何地方。方法和各层级该问什么，见 `harness playbook judgement`。

## 日常维护

```sh
harness upkeep
```

列出今天没人提、但系统需要做的事。每一行都有依据、依据的来源，以及把它变成任务的命令。harness 不执行其中任何一项，也不替你建任务。没有到期的事时，只回一行。

| 到期的事 | 什么时候算到期 | 依据 |
|---|---|---|
| 依赖 | 受跟踪的锁文件，最近一次改动它的提交超过 90 天 | git |
| 时好时坏的检查 | 30 天内，同一条命令在同一个提交上、没有未提交改动时，既通过过也失败过 | harness 的运行记录：两次运行 |
| 项目声明的事 | 周期内没有通过该命令的运行、最近一次运行失败，或日期将到 | harness 的运行记录，或声明本身 |

只有人知道的事，在 `.harness/project.toml` 里声明一次：

```toml
[[upkeep]]
name = "restore rehearsal"
every = "90d"                            # 天或周
check = "scripts/restore-rehearsal.sh"   # 它通过的那次运行就是依据

[[upkeep]]
name = "certificate of shop.example.com"
until = "2027-03-01"
before = "30d"                           # 提前多久算到期，不写就是 30d
who = "the platform team"                # 可选：该找谁
```

演练只能由同一条命令在项目根目录的一次通过来了结：`harness upkeep` 会打印那行 `harness prove`。没有「标记为已完成」。如果事情由别的系统或别人来做，就让 `check` 去读他们的结果，例如最近一份演练报告的日期。证书也是这样：直接检查证书的 `check`（`openssl x509 -checkend`），好过一个要靠人维护的日期。

写错的一项会按名字报出来，其他项照常生效。新增一项不用问。修改或删除一项要先问人，因为那等于手工把责任勾掉；人同意之前，仍按已接受的那份算。

会话简报在每个检出里每天只看一次，最多给一行，而且只在有新到期的事时才给：30 天内提过的、已有未关闭任务的，都不再提。`harness playbook upkeep` 写明各层级对这些事分别该问什么。

它看不出的：

- 锁文件旧不等于有漏洞，最近改过也可能只更新了一点。harness 不联网查询：请运行你所用生态的审计工具。
- 浅克隆没有可靠的日期，所以会写「no data」。测试、示例和第三方代码目录里的锁文件不算，最多读前 20 个。
- 时好时坏的原因可能是测试、服务、网络，或被忽略的文件。被中断、没能启动的运行不计；有未提交改动的运行也不计，因为无法确认内容相同。
- 记录属于本机上的这位工程师：同事做过的演练看不到。早于 `[retention] evidence_days` 的运行可能已删除，保留时间要长于最长的 `every`。

## 接手一个系统

```sh
harness takeover                       # the whole repository
harness takeover rust/src --days 180   # one directory or file
```

适用于已经没人说得清的系统，也适用于刚加入的人。`harness takeover` 把 git、文件和你自己的记录里已有的内容放到一页上，不需要任何配置，不运行项目的任何命令，也不写入任何东西：

- 怎么运行和验证：声明过的闸门、检查和操作，以及每条命令上次通过的时间；
- 从哪里开始读：提到它的文档、入口文件，以及最近 365 天（`--days`）改得最多、修得最多的代码；
- 与它有关的决定、未完成的任务、欠账、事故、根因、记忆和教训；
- 可以问谁：先看你声明的负责人，没有就看 CODEOWNERS，再没有就从最近的提交里取最多五个名字，按字母排序，不计数量；
- **没有找到什么**，每条一个问题。这份清单才是接手真正要做的事。

最后一行可以把这些问题建成任务，执行与否由你决定。弄清楚的内容放进 harness 已有的地方：`harness memory add`、`harness template adr`、`harness playbook add`。方法见 `harness playbook takeover`：先跑起来，跟踪一个真实请求，改一处小的，再写下你不得不去弄清楚的内容。它也写明该问离开的人什么、什么时候不该重写，以及怎么带新人。

这一页不可能知道的：

- 入口靠文件名识别，修复靠提交的措辞识别，两者都不是证明。
- 记录只是你在这台电脑上的，不含别人的运行和任务。任务的文件或文字提到某个目录，才算与它有关。
- 久未改动的文件只计数。有多少东西依赖它、仓库外谁在用这个系统，harness 看不出来。
- 提交里的名字可能不对，可能是程序，也可能已经离开。
- 只读最近 5000 个提交和 300 个任务，每次最多等 git 15 秒。被截断的内容，或浅克隆里缺少的内容，都会写明。

## 读别人的改动

```sh
harness review refund-lock                    # 同事的分支，先 `git fetch`
harness review v1.4..v1.5                     # 任意两个提交、分支或标签
harness review -t T-20260301-refund           # 这里的任务：记录，以及怎么签
harness playbook review                       # 怎么读，怎么写意见
```

任务复核自动检查 Git 和 LayerFS 当前改动，每页只查找一次嵌套仓库。再次打开时重新读取工作区。索引有改动、存在未跟踪文件或无法确认基线时仍构造完整快照。LayerFS 状态中的改动清单完整时可少查一次，预览被截断时继续翻页。输入不可读时不能据此认可旧检查。验证、签字仍独立核对。

机器目录下的 `review-history` 按路径摘要保存有限的频繁改动统计，只在提交历史一致时复用。复核达到一秒时自动更新本机 `review-last-slow.json`。需要逐次诊断时，设置 `HARNESS_REVIEW_TIMING=1` 可在标准错误中看到相同计数。时长单位是微秒，Git 耗时包含子进程启动和等待，各段有重叠。记录不含命令参数和文件名。汇总的命令耗时分桶仍按原有授权上报，分段明细留在本机。

评审的人先要知道的事实，都在一页上。harness 从 git 和记录里读，不运行改动里的任何东西，也不检出。没有执行过 `harness init` 的仓库也能用。

- **动了什么。** 文件、其中[分量重的](#分量重的改动)，以及按 `[[owners.area]]` 或 `CODEOWNERS` 归谁。
- **测试和检查。** 代码改了而测试没改；测试少了或被跳过；验证命令跑的内容和原来不一样了。
- **改得频繁的文件。** 此前 90 天里，至少三个提交自称在修它（且占它提交的四分之一以上），或者改过十次、并且达到一般文件的三倍。
- **作者的说法。** 提交标题；任务还有它的范围。这些是说法，和事实分开列。
- **没看到的。** harness 读不到或无从知道的事。
- **问题。** 只问上面的事实引出的问题。只改 README 的改动没有问题。

和拉取请求一样，从改动离开主分支的地方开始比较。主分支取 `[project] base`，没有就取 `origin` 的默认分支，再没有就取 `main` 或 `master`。harness 不会去 fetch，看到的是你上次取回的内容。

这一页没有结论，没有分数，也不谈作者。它不签任何东西：[上面的规则](#由别人评审)照旧，做这件事的会话不能签。

**局限。** harness 只数测试和断言的个数，断言换成更弱的看不出来。路径和提交标题按模式匹配：叫 `utils.py` 的支付文件不会算作分量重，标题里没有常见字眼的修复不会被计入。可能含测试的文件超过 300 个时，不数测试。看分支时只算提交；看任务时，未提交的内容也算。拉取请求上的评论不会读取。

## 关闭某一项

在 `.harness/project.toml` 里写 `[dod] disable = ["observed"]`，可为整个项目关闭一项。这会放宽项目契约，所以要先问人。
