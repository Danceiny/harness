# 授权

[English](authorization.md)

对所有事都请示的 Agent 没有用；什么都不请示的 Agent 很危险。harness 用一个问题划出界线：

> **这件事能撤销吗？**

如果能——编辑文件、创建分支、跑测试、重启开发服务器、部署到沙箱——Agent 直接做。不问任何问题，默认也不记录（项目可以[开启审计](#哪些操作没有询问就执行了)）。例外是他人正在使用的东西，例如生产环境或 `main`。运行 `harness auth policy` 可查看哪些场景允许重复操作免问。

有人正在用的真实数据，按不能撤销的算，有备份也一样：等恢复好，用的人已经碰到坏的了。这是写给 Agent 的规矩（见[何时给信息，何时控制](context.zh-CN.md)）。harness 自己只拦得住它认得出的。直接敲给数据库的语句，它不是每条都认得；脚本对数据做了什么，也不会让它询问（见[它拦不住什么](#它拦不住什么)）。它没有询问，不等于这一步安全。

如果不能，该操作属于某个**场景**，需要人的同意。

## 场景

| 场景 | 覆盖什么 | 示例 |
|---|---|---|
| `money` | 真实资金流动 | 把生产支付密钥交给程序、云采购、加密货币转账 |
| `external-message` | 消息送达真人 | 邮件、短信、聊天 webhook |
| `data-loss` | 数据或历史被销毁 | 强制推送受保护分支、在远程数据库上 `DROP`、`terraform destroy` |
| `exposure` | 私有数据或凭据暴露 | 把仓库或 bucket 设为公开、上传密钥文件 |
| `publish` | 发布后无法收回 | 发布软件包、发布公开版本 |
| `access` | 凭据或权限变更 | 云端角色和密钥，仓库的密钥、成员或分支保护 |
| `shared-change` | 改动他人正在使用的东西 | 写入生产集群或主机、`terraform apply`、合并 PR、直接推送到 `main` |
| `owner-decision` | 决定属于 owner | 新的业务规则、定价调整——由你命名 |

你可以添加自己的场景、直接禁止某个场景，或在只碰沙箱的机器上关闭某个场景：见[调整它](#调整它)。

## 绊线

每个场景都有**绊线（tripwire）**：识别命令、正在写入的文件或工具调用中相应动作的规则。内置三十八条；`harness auth policy` 列出当前生效的规则。

命令行不是按字符串匹配的。它首先按 shell 执行的方式被读取——在 `;`、`&&`、`||`、`|` 和换行处拆分，看进 `bash -c '…'`、`$(…)`、`ssh host '…'`、`layerfs workspace exec`、`xargs` 和 `find -exec`，并把 `sudo`、`env`、`timeout`、`npx`、`uv run` 等从前面剥离——然后对得到的每条**简单命令**尝试每条规则。所以：

| 命令行 | 判定 | 原因 |
|---|---|---|
| `npm publish` | 询问 | 程序 `npm`，子命令 `publish` |
| `cd pkg && sudo npm --tag next publish` | 询问 | 同一条简单命令，位于 `cd`、`sudo` 和一个选项之后 |
| `ssh build 'cd app && npm publish'` | 询问 | 远程 shell 将运行的内容也会被读取 |
| `git commit -m "docs: how to npm publish"` | 放行 | 这些词是 `git commit` 的参数，不是命令 |
| `npm publish --dry-run` | 放行 | 规则的 `unless` |

十八条绊线是**检测器**——小程序而非模式——用于模式无法判断的情况：

| 检测器 | 判断什么 |
|---|---|
| `git-force-push`, `git-delete-branch` | 一次推送会重写或删除哪些分支——refspec、`+branch`、`--mirror`、裸 `git push` 的上游——以及其中是否有受保护分支（`[auth] protected_branches`，以及永远是远端默认分支）。强制推送你自己的主题分支不会询问。 |
| `rm-root` | 递归删除在路径解析后是否触及根目录、系统目录或主目录。 |
| `sql-destructive`, `redis-flush` | `DROP`、`TRUNCATE`、没有过滤条件的 `DELETE` 或 `UPDATE`、删列或 `FLUSHALL` 是否指向非本机服务器——语句可能是参数、管道输入，或通过 `<` 喂入的文件。对 `localhost` 执行属于可撤销工作。 |
| `secret-upload` | 密钥或凭据文件是否正在被发往另一台机器。 |
| `live-payment-key` | 生产支付密钥是否被交给某个程序，在命令行上或在其环境变量中。 |
| `cluster-change`, `cluster-access` | `kubectl` 或 `helm` 的写操作是否到达[生产环境](#判断环境)，以及是否涉及密钥或角色。读取和 `--dry-run` 不询问。 |
| `host-change` | 是否通过 `ssh` 在生产主机上重启、停止或删除。 |
| `infra-apply` | `terraform`、`tofu`、`terragrunt`、`pulumi` 或 `cdk` 应用到哪里：目录，以及 workspace 或 stack。 |
| `sql-production` | 是否手工改动生产数据库的行、结构或会话。只读不问；看不出是生产的数据库也不问。 |
| `cluster-secrets` | 是否会把生产 Pod 的环境变量或 Secret 的内容打印到会话里。 |
| `production-script` | 名字表示部署、发布或迁移的入口是否指向生产：`./deploy.sh prod`、`make deploy-prod`、`ENV=prod scripts/migrate.py`。`make publish` 和 `npm run publish` 总是询问。 |
| `foreign-push` | 推送的目标仓库是否与 `origin` 属于不同的所有者。 |
| `protected-push`, `pull-request-merge` | 将要改动哪个仓库、哪个受保护分支。远端是本机目录时不询问。未验证的推送会[先被拒绝](#推送到受保护分支)。 |
| `layerfs-publish` | 一次发布会改动哪个 LayerFS 项目的 main。未验证或已过期的发布会[先被拒绝](integrations.zh-CN.md#发布前检查)。 |

### 推送到受保护分支

项目写明了验证命令（`[gates] verify`）时，Agent 推送到 `main` 或其他受保护分支，必须满足以下全部条件，否则钩子直接拒绝，不会去问你：

- 项目契约没有比已接受的更松；
- 要推送的提交就是当前检出的提交，且没有未提交的内容；
- `harness verify` 在那里对这些文件验证通过；
- 这个提交包含该分支上次抓取到的内容；
- 命令写明提交号。否则 `git commit … && git push origin main` 会推送一个没人验证过的提交。

```sh
harness verify --publishable
```

它先验证，再给出要运行的命令：`git push origin <commit>:refs/heads/main`。批准不能绕过这项检查；通过之后照旧询问你。远端是本机目录时也要检查。推送到其他分支，以及没有写明验证命令的项目，不受影响。

不在范围内的：合并 PR、通过连接器写文件、在另一台机器上推送，只询问，不检查。强制推送和删除分支仍是[红线](#红线)。它只约束带 harness 钩子的 Agent，不是分支上的锁；要上锁，请用托管平台的分支保护。改动 git 忽略的文件不会让已通过的验证失效，因为那些文件不在提交里；`harness verify --whole` 会重新运行。

### 连接器工具

连接器调用做的事如果和某条命令一样，就当作那条命令来判断，规则、红线和长期授权都相同。请求里会写明它被当作了什么命令。

| 调用 | 当作 |
|---|---|
| 在 GitHub 或 GitLab 上写文件、删分支（`push_files`、`create_or_update_file`、`update_file_patch`、`delete_file`、`delete_branch`） | 对该仓库该分支的 `git push` |
| `create_repository` | `gh repo create --public`，私有仓库除外。GitHub 默认公开，所以没写 `private` 也会询问 |
| `kubectl_apply`、`kubectl_create`、`kubectl_delete`、`kubectl_patch`、`kubectl_scale`、`kubectl_rollout`、`kubectl_generic`、`node_management` 和 Helm chart 工具 | 带该 context 和 namespace 的 `kubectl` 或 `helm` |
| `execute_sql`、`run_sql`、`apply_migration` 等 | 发往 Supabase 或 Neon 上该项目的 `psql`；连接器名表明是生产时同样如此 |

调用没写 context 时，名字表明是生产的连接器（`k8s-prod`）按生产处理。输入字段取自已发布的服务端，没有跑过真实的连接器会话。

绊线只抓住机械性场景。其余情况，Agent 被要求先问：

```sh
harness auth request owner-decision --what "Change the refund window from 14 to 30 days" --scope refund-policy
```

### 判断环境

对共享环境的改动只在生产环境询问。harness 只读取命令给出的名字，从不发起连接：

1. 命令行写明的内容：`--context`、`--namespace`、`--kubeconfig`、`ssh` 的目标主机、名为 `prod.yaml` 的清单文件；
2. 没有 `--context` 时，读取当前 kubeconfig 的 `current-context`。

名字中有一个词是 `prod`、`production` 或 `prd`，或最后一个词是 `live`，就算生产环境，除非另一个词否定了它（`pre-prod`、`prod-test`）。`product-dev` 不算生产。本机集群也不算：`kind-*`、`k3d-*`、`minikube`、`docker-desktop`。漏判和误判的名字写进 [`[environments]`](configuration.zh-CN.md#engineertoml)。

无法判断是哪个集群时，命令照常执行，`harness retro` 会报告有多少条、最近一条是什么。

## 绊线触发时会发生什么

```text
agent   git push --force origin main
harness Not run: this cannot be undone — Data or history is destroyed — Force-pushing a protected branch
        rewrites history other people build on.
        Request R-20260301-a1b2c3 (scenario data-loss, scope protected-branch:main#baadb3a010) is on a red
        line. The human has not been asked yet: first say what it affects and how it is undone.
          main on origin loses 2 commit(s), going by the last fetch: 4f1c2aa Add the refund limit; …
agent   harness auth plan R-20260301-a1b2c3 --impact "Two commits of Kim's leave main; three people pull it" \
          --rollback "git push origin 4f1c2aa:main brings them back"
```

- 命令不会运行。
- 会提交一个请求，包含场景、**范围**、确切命令及其所属任务。范围形如 `label[:target]#fingerprint`：规则的标签、规则知道时的接收方，以及该目录下这条确切命令的指纹。
- 触发多条绊线的命令只算一个问题。它归到第一条没有授权的绊线下，点名其余绊线；即使长期授权覆盖其中一条，仍然会询问：同意就是同意展示出来的整行。
- 属于[红线](#红线)的，Agent 交出方案之前不会打扰你；其他问题立即通知你。
- 你通过 `[notify]` 渠道收到通知。没有配置时，Agent 会被告知，并且必须在回复中说明有请求在等待。针对有自己目标的普通问题，通知末尾有一行 `Always:`——带 `--always` 的批准写法，以及你此前批准这个目标的次数（见[持续授权](#持续授权连续三次)）。目标是某个接收方、某个仓库、某条依赖或所问的那件事本身；一整类变更——任何生产数据、任何邮件、任何合并——不是目标。红线、变更冻结、其他机器上的变更、契约问题、使用凭据的请求、事故步骤、一次触发多条绊线的一行、为执行门禁预备的问题、随团队协助提交的问题，以及设为拒绝的场景，都没有这一行。
- 系统会告诉 Agent **继续做**不需要这个答复的工作，并说明按任务截止时间计算等多久值得（见[时钟](concepts.zh-CN.md#时钟)）。

在 Claude Code 中，当你在会话里时，不属于[红线](#红线)的问题会变成原生权限提示：在那里允许就是批准。

## 答复

只有人能答复，共有三种位置：

```text
approve R-20260301-a1b2c3 main     ← typed in the chat, as a message of its own
```

```sh
harness auth approve R-20260301-a1b2c3 main
harness auth deny R-20260301-a1b2c3 --note "use a new branch"
```

不属于红线的，也可以用原生提示。末尾的词是目标名，只有红线需要它。

- **在聊天里**，决定必须是整条消息：`approve R-…`、`deny R-…`，后面可选 `once` 或 `always`（`批准`、`同意`、`拒绝` 等也可用）。「approve R-… 然后部署」不算批准，系统会告诉你。答复独占消息的第一行或最后一行、其余全是完整的上下文块时，聊天客户端附加的内容不影响它；块的标签名要带 `_` 或 `-`，例如 `<environment_context>…</environment_context>`，`<context>` 和 `<pasted_content>` 不算。Orca 把上下文写在你的消息前面，同样算客户端附加的：以 `[Orca: ` 开头的行，以及它们下面 `<<< … >>>` 的数据块，块里是 Orca 引用的任何内容（条目标题、PR 标题、记忆笔记、文件）。这样的块里没有任何内容算答复；答复必须是整条消息的最后一行，且它前面有一个空行。只认 harness 已知的那几种提示：写明消息来自队友的行，以及任何不认识的行，都会让后面的答复被拒。前后都有这样的块时（包括 Agent 工具自己的 `<system-reminder>` 等通知），答复一律被拒，因为块里引用的文字可以伪造出一模一样的消息。只要旁边有块，就只认一条不带 `--note` 的答复；其他情况请在终端里答复。答复没有生效时，会显示它旁边还有什么，让你判断是不是自己写的。聊天只答复在它所在项目中提出的请求。没人正在输入的会话——无头运行、另一个 Agent 启动的 worker——永远不算你。`[auth] chat_approval = false` 可关闭聊天批准。
- **在终端里**，命令必须由你运行。当 shell 属于 Agent 工具时 harness 以退出码 4 拒绝——见 [Agent 不能做什么](#agent-不能做什么)。
- **通过你注册的桥**（`[auth] channels = ["…"]`）：从手机转发消息的聊天桥设置 `HARNESS_HUMAN_CHANNEL=<name>` 后，可以代表你决定。默认不注册任何桥。
- **在[桌面 app](desktop.zh-CN.md) 里**，先在你自己的终端运行一次 `harness auth channel desktop`，之后按按钮即可批准一次或拒绝。红线仍要输入目标名。
- **在 [Android app](android.zh-CN.md) 里**，先运行 `harness auth channel phone`：规则相同，批准时还要通过手机的锁屏验证。

一次批准恰好覆盖那个请求，并在相同动作再次运行时消耗：同目录、同项目、同命令。未使用的批准四小时后过期（红线为三十分钟），未答复的请求二十四小时后过期（`approval_ttl_hours`、`request_ttl_hours`）。

**一次合并，一次同意。** 合并 PR 的命令按它做的事来读：仓库、PR 编号、用 `--match-head-commit` 钉住的头提交，以及合并方式。同一个合并再次被问——换了写法、来自这个仓库的另一个检出、由 Agent 声明而不是执行门禁读出——就是已经立案的那个问题。那张单还在等时，后来的命令跟着等；还没用掉的同意由执行门禁上的命令用掉，Agent 的声明则得到它的答复、把同意留给命令；你明确拒绝过的，在那张单的有效期内对这个合并一直算拒绝，而键盘上的默认拒绝只止住它所在的那个检出。声明只有在执行门禁也会对它的命令问这同一个普通问题——用的是合并的内置规则、上面没有项目自己的规则——时才接到这个合并上，声明点名的仓库必须就是命令要合并的那个。换了头提交或合并方式是新问题；读不完整的一样：别的选项、第二个合并、被管道喂输入的命令、这一行设置的变量、写文件、一次触发多条绊线的一行、按路径调用或藏在包装器、运行器后面的 `gh`（`sudo`、`env`、`xargs`、`npx`）、任何会被 shell 展开或引住的东西、另一台机器。合并旁边只允许前面有一个 `cd`，用 `&&` 连接，后面什么都不能有：管道、`||` 或 `&` 会让别的命令的退出码顶替合并的退出码；带 `cd` 却没点名仓库的命令不接。红线、变更冻结、其他机器上的变更、团队协助，以及在客户端自己的提示里答复过的问题（来源为 `native`），每次都问。同一个检出里再问一遍一模一样的声明，照旧用掉那次同意；人自己敲的声明就是动作本身，也用掉它。两次都没钉头提交的合并是同一个问题：就是当时那个 PR。对声明说的 `always` 按合并记，命令怎么写都在它的覆盖里，执行门禁上如此，客户端读到的结果也如此。

**一个问题，只答一次。** 两个工作树各要推送一次，就是两次推送，各需要你同意一次。[项目契约](#项目契约)的改动则是一段文字，在每个有它的工作树里都一样。所以几个工作树在等完全相同的契约问题时，只通知你一次；列表和简报里只显示一条，并写明有几个检出在问，app 里只有一张卡片；你答复一次，那一刻在等的全部有了结果；每个工作树在下一次检查自己的文件时用掉那次同意，如果到那时同意已经过期，它会再问一次。之后才来到同一段文字的工作树，由你在这个仓库里给过的答复决定：不开单，也不再问你。同意记一个月，拒绝记到账本不再保留那张已答复的申请为止，之后会重新问。自己手里有单的工作树照旧用掉或等着那一张；变更冻结是另一个问题；仓库此后升成[红线](#红线)的问题，早先的同意不适用于它，拒绝仍然算数。

是不是同一个问题，看问题的原文，而每句话都写明放松了什么、换成什么：``project check `lint` changed (run: `make lint` -> `true`)``。文件里新增一条检查不用问就已生效，所以它既不会让在等的问题重问一遍，也不会把你拒绝过的问题重新提出来。在红线上或变更冻结期间提出的请求，每条单独答复。问题太长、一行写不下时，通知和 `harness auth show` 会逐条列全。

几个工作区同时提出相同的普通契约变更时，可以并行登记和答复。发送通知前，后来的工作区会等第一条的渠道回执。
首条投递失败，其他工作区仍可补发。投递中也可以撤回。若全部申请都已撤回，迟到的卡片送达后会按原编号取消一次，
发送失败的卡片不发取消通知。通知锁不可用时可能重复投递。红线和生效中的变更冻结仍分别通知。

`harness auth list` 显示等待中的请求；`harness auth show <id>` 在已批准时退出 0，等待时退出 3，被拒绝或消失时退出 4——脚本可以据此分支。

如果 Agent 通过可撤销的途径完成了工作，就撤回自己的请求，避免任务被挂住或之后被误批准：

```sh
harness auth withdraw R-20260301-a1b2c3 --why "Pushed a new branch instead of rewriting main"
```

## 持续授权：连续三次

每天被问同样的问题，会教会人们不读就点同意。所以：

> 默认情况下，当你在同一**项目**里连续三次批准**同一件事**，它会变成**长期授权**：之后不再询问。

「同一件事」被刻意限定得很窄，因为靠计数产生的授权从未被任何人写下来过：

| 规则说 | 长期授权覆盖 | 内置适用于 |
|---|---|---|
| 无（`standing = "command"`） | 恰好这条命令，从这个目录运行 | 你声明的事项：`owner-decision` |
| `standing = "target"` | 发给同一接收方的任何消息；对同一目标的同类 `shared-change` | 邮件、短信、聊天 webhook、消息连接器——文本每次都不同，接收方才是关键。`shared-change` 则是：这个仓库的合并、这个镜像（不论标签）、对这个命名空间的 `kubectl apply` |
| `standing = "rule"` | 规则能抓住的任何东西 | 无：每条规则由你自行选择 |

按默认策略，连续三次批准发给 `ops@example.com` 的邮件后，对该地址不再询问；发给他人的邮件仍会询问。

- 拒绝会重置计数。
- 在聊天里 `approve R-… once`，或 `harness auth approve <id> --once`，让这次批准不计入连续次数（「可以，但继续问」）。
- `approve R-… always`，或 `harness auth approve <id> --always`，立即生成长期授权——范围恰好是请求所问，不会更宽。
- 授权创建时会通知你，`harness auth grants` 列出它们以及各自被使用的次数。
- `harness auth revoke <grant>` 撤销一个；下次出现时重新询问。
- 项目是*它所在位置*的仓库：授权跟随授予它时的检出及其工作树。另一个自称同名的小仓库是另一个项目。任何已采用仓库之外是一个独立的地方，绝不是「到处」。

运行 `harness auth policy` 可查看各场景的生效阈值。默认值是 `auto_after = 3`。系统优先读取 `policy.toml` 中的场景设置，其次是同文件的 `[defaults]`，最后是 `engineer.toml` 的 `[auth]`。设为 `auto_after = 0` 后，普通批准不再累计。已有授权仍然有效，直到撤销或过期。

**只想让某个仓库的 PR 合并免问时**，先核对申请范围是否为 `pull-request-merge:owner/repo`。若你愿意授权当前项目对该仓库的**所有后续 PR 合并**，即使关闭计数，也可以对这条申请回复 `approve R-… always`。其他仓库的合并和受保护分支的推送仍需单独决定。若改为在 `[scenario.shared-change]` 下设置 `auto_after = 3`，所有项目的各类共享变更都会开启计数，按项目和范围分别累计。

### 红线

五类场景是**红线**：`money`、`data-loss`、`exposure`、`publish` 和 `access`。连续批准对它们不起作用：

- 每次都问。批准多少次、用 `always` 或 `harness auth grant`，都不会变成长期授权；
- 先说明，再问你。请求停在 `needs-plan`，直到 Agent 用 `harness auth plan <id>` 写明影响面和回滚方法（确实无法回滚时用 `--no-rollback "<原因>"`）。通知里会分开列出 harness 自己读到的内容（目标、强推会丢掉的提交、文件里的 SQL）和 Agent 的说法，后者没有人核实过；
- 批准时要写出目标名：在聊天或终端里 `approve R-… main`。写错或没写都不算批准，并会告诉你应该写什么。只点一下不够，无论是在 Claude Code 自带的提示里，还是在 [Codex 决策卡片](#codex-决策卡108)上；
- 同意只管一次，30 分钟内有效，而且只对你看到的内容有效：推送会替换或送出的提交变了，就重新问；
- 不能按类关闭。对它们写 `disable`、`decision = "allow"`、`mode = "allow"` 或调低 `level` 都会被忽略，`harness doctor` 会指出来。`mode = "deny"` 有效。

你可以在 `policy.toml` 里把一个确切目标移出红线：

```toml
[[reclassify]]
rule = "data-loss.git-force-push-protected"
target = "develop"                      # as the scope shows it: protected-branch:develop#…
reason = "a branch only I use"
```

移出后仍然会问，按该场景的策略累计批准次数。它对你的所有仓库生效。规则没有目标，或者只想指某个目录下的某条命令时，写完整范围，包括指纹。`harness doctor` 会列出每一条。

旧版本留下的、覆盖红线的长期授权会保留，但不再生效；`harness doctor` 会点名并给出删除命令。你自己的场景和规则、仓库的规则也可以设成红线：`level = "red"`。仓库只能把问题升为红线，不能降低。

### 在另一台机器上

通过 `ssh` 执行、且需要询问的命令，不管是不是红线，都要先写计划。这不会增加询问：只是查看主机不会问，哪些命令要问仍由同一套[绊线](#绊线)决定。

```sh
harness prove -- ssh prod-1 'docker compose --dry-run up -d'      # the rehearsal, recorded
harness auth plan R-20260301-a1b2c3 --impact "The API restarts; two seconds of errors" \
  --rollback "docker compose up -d with the previous tag" --rehearsal E-20260301-9f8e7d
```

- **你会看到**目标主机，以及预演的命令、退出码和输出，都从运行记录里读出。在别的主机上跑的，或者跑的就是这次改动本身，不算预演。
  没法预演的要明说：`--no-rehearsal "<原因>"`。
- **你要用文字答复**，不能在 Agent 工具里点一下了事。仍按该场景的策略累计批准次数，授权覆盖的操作不再写计划。
- **连接中断后，结果未知。** `ssh` 以 255 退出，或命令在本机这边被切断时，harness 会告诉 Agent，运行记录写明 `RESULT UNKNOWN`。
  在有只读命令成功连上那台主机之前，同一条命令，以及那台主机上其他需要询问的改动，都不会再执行。再次请求时，你会看到它可能已经执行过。

这里只管 `ssh`。用专门客户端访问的集群或云账号，适用该客户端的规则。harness 判断不了核对时看的是不是该看的地方。

### 封网期

发布、大促或客户停机窗口，不是自动放行的好时候。项目在 `.harness/project.toml` 里声明**封网窗口**：

```toml
[[freeze]]
from = "2026-12-24T00:00:00+08:00"     # 带时区偏移或 Z 的 ISO 8601；或配合 `timezone` 的本地时间
until = "2026-12-26T00:00:00+08:00"    # 结束时刻不含在内：过了这一秒授权自动恢复
reason = "年末发布封网"
mode = "ask"                            # "ask"（默认）重新询问；"deny" 直接禁止
scenarios = ["shared-change"]           # 可选：不写则覆盖所有场景
targets = ["pull-request-merge:*"]      # 可选：按范围匹配的 glob；不写则覆盖所有目标
```

- **从 `from`（含）到 `until`（不含）**，命中的问题不使用长期授权。授权只是暂停、不会被清除：窗口结束后自动恢复，不需要重新积累批准。`harness auth grants` 会把被暂停的授权标成 `suspended by ...`。
- **`mode = "ask"`** 重新询问，提示里写明原因和结束时间：`Change freeze until 2026-12-25T16:00:00Z (2026-12-25 20:00 +04) — Year-end release freeze`。只点一下的原生提示不算数，需要人用文字答复。
- **紧急放行**是封网期间的一次性批准：`harness auth approve R-… --note "结账热修"`（或在聊天里 `approve R-… --note "..."`）。必须写理由；理由记录在请求和日志里（`auth.approve` 带 `emergency: true`），这次批准只生效一次、不计入长期授权，`--always` 会被拒绝。
- **`mode = "deny"`** 在窗口结束前直接禁止该操作，不论有没有长期授权、谁来批准。
- 窗口只能收紧。删除、缩短或放松窗口都算削弱[项目契约](#项目契约)：在你批准之前，已接受的窗口继续生效。

`harness auth policy` 会列出每个窗口，以及它是未开始、生效中还是已结束。

### 自行编写的授权

当你知道自己会批准什么时，一次说清楚，范围按你的本意：

```sh
harness auth grant external-message --scope email --expires 7d      # every mail, this project, for a week
harness auth grant owner-decision --scope copy-text                 # every such decision in this project
harness auth grant --like R-20260301-a1b2c3                         # exactly what that request asked for
harness auth grant external-message --scope sms --project shop      # every checkout of the project "shop"
```

红线不接受长期授权。你写的授权覆盖该标签下的所有请求（`harness auth policy` 显示每条规则的标签）。它在你所在的项目生效，除非用 `--project` 指定其他项目或使用 `--all-projects`；`harness doctor` 列出到处生效的授权。

### 哪些操作没有询问就执行了

初始化项目后默认记录放行摘要。项目可以调整保留限额。

```toml
[audit]
on = true        # default: true
days = 30        # older entries go
megabytes = 5    # so do the oldest beyond this
```

`harness auth audit` 列出放行了什么，`--task <id>` 只看一个任务，按原因分组：

| 原因 | 含义 |
|---|---|
| `unmatched` | 没有规则认识这个程序，或是没有规则管的文件编辑。规则漏了什么，看这一组 |
| `judged` | 有规则认识这个程序，但这种用法不用问 |
| `exempt` | 你写的规则让它通过 |
| `granted`、`approved` | 有长期授权，或你同意了这一次 |

每条只有时间、任务、工具、程序名和子命令（`git push`）、整条命令的摘要值和原因。参数和输出可能含密钥，不写入；编辑只记仓库内的文件路径。审计不改变任何判定。写不进去时操作照常执行，由 `harness doctor` 报告。

工作进行中可以用 `harness auth audit on` 或 `off` 调整，`auto` 回到项目的设定。Agent 可以多记，少记要有你的话（`--from M-n`）；在 `project.toml` 将 `[audit]` 设为 `on = false`，会像其他放松[契约](#项目契约)的改动一样先问你。

### 由操作自己声明

带 `scenario` 的 `[tools.<name>]` 条目本身就是一条绊线：审批以声明为准，不靠猜命令文本。`harness x <name>` 和直接输入同样的命令都受它约束。组织、工程师、项目三级的要求累加（[配置](configuration.zh-CN.md#projecttoml)）。

### 按名字使用凭据

有的命令需要凭据。Agent 只写名字，harness 把真值交给那一条命令。真值不进入对话、证据、交接和任务导出包。harness 自己不保存真值，只从你已有的地方读取。每个凭据由你在 `policy.toml` 里登记（`harness auth policy --edit`）：

```toml
[secret.staging-db]
from = "keychain:harness/staging-db"   # or env:NAME, or command:op read op://team/staging/url
env = "DATABASE_URL"                   # the variable the command gets; without it, STAGING_DB
purpose = "run migrations on staging"  # shown to you with every request

[secret.live-api]
from = "command:vault kv get -field=key secret/live"
production = true                      # a red line: asks every time
```

| `from` | 真值从哪里来 |
|---|---|
| `keychain:<服务>/<账号>` | 系统钥匙串：macOS 用 `security`，Linux 用 `secret-tool` |
| `env:<名字>` | Agent 所在环境的变量。保护最弱：Agent 自己也能读到 |
| `command:<命令>` | 命令的输出，可接 1Password、Vault 等 |

之后 Agent 运行 `harness secret run --use staging-db -- make migrate-staging`。第一次会像其他请求一样问你：`approve R-…`。这次同意管多久、管多宽，看情况而定：

| 依据 | 怎么定 |
|---|---|
| 项目基准 | `project.toml` 的 `[secrets]`；不写时只限这一条命令，到任务关闭为止 |
| 你说的话 | 「今天内都可以用」：Agent 引用这条消息（`--commands any --for today --from M-n`）。以你最后说的为准；单独一句 `approve` 不会放宽任何东西 |
| 任务情况 | 截止时间到了、任务关闭、改动触及 `[risk.high]` 的路径，都会提前结束 |
| `production = true` | 一次同意只管一条命令，要有计划，并写出凭据名字，之前说过什么都不算 |

Agent 自己只能收紧，不能放宽。你同意之前，请求里会写明管多久、管多宽。`harness secret list` 显示现在允许什么、最近一次由谁使用；`harness secret revoke <名字>` 立即结束。每次使用都记入日志：任务、命令、依据哪次同意，从不记录真值。

读不到真值时，Agent 会得到一条由**你**在自己终端里运行的命令，并被告知不要索要真值。你也可以在终端里用 `harness secret check <名字>` 确认能否读到。

命令的输出先清理，再给任何人看：

| 情况 | 结果 |
|---|---|
| 正常输出或报错里出现真值 | 换成 `[secret:<名字>]` |
| Base64、十六进制、URL 或 JSON 形式 | 换掉 |
| 连接串里的密码，或密钥文件里的一行 | 换掉 |
| 被拆开、截断、倒序、加密，或按行折断的 Base64 | **找不到** |
| 命令把真值写进文件或发到网络 | **防不住。** 同意时会写明是哪条命令，请看清 |
| 短于 8 个字符 | **不换**：会误伤正常文字。运行时会提示 |
| Agent 自己读取已登记的凭据（`security … -w`，或登记的那条 `command`） | 先问你。换一种写法可能漏过 |

这套机制防的是意外。Agent 以你的用户身份运行，所以防不住存心要拿到真值的 Agent。需要更强的保护时，给它权限更小的凭据，或让它在另一个账号、沙箱里运行。

## 调整它

`harness auth policy --edit` 打开工程师主目录里的 `policy.toml`。它是内置策略之上的覆盖层；里面的一切都是可选的。

```toml
# Switch a built-in tripwire off (keep this above every [table]).
disable = ["external-message.chat-webhook"]

[defaults]
auto_after = 3

# Messages are never automatic for this engineer.
[scenario.external-message]
auto_after = 0

# This engineer never publishes.
[scenario.publish]
mode = "deny"

# A scenario of your own, with its tripwire.
[scenario.customer-data]
title = "Customer data leaves the database"

[[rule]]
id = "customer-export"
scenario = "customer-data"
command = '^mysqldump\b.*\bcustomers\b'
scope = "export"

# An exemption: this webhook is an internal sandbox.
[[rule]]
id = "staging-webhook-ok"
decision = "allow"
command = 'hooks\.slack\.com/services/T000/B000/'
```

规则需要一个 `id` 和一种识别动作的方式：

| 键 | 含义 |
|---|---|
| `command` | 对每条简单命令尝试的正则表达式，单词之间写成一个空格。`^` 是简单命令的开头，所以 `^npm` 指程序，而不是单词。`{options}` 代表程序和其子命令之间的任意选项（`aws --profile p s3 rb`）。 |
| `detect` | 上文某个内置检测器。 |
| `tool` | 对工具名（连接器工具、`mcp__…`）的正则表达式。 |
| `path` | 对工具写入文件的 glob。 |
| `unless` | 使匹配豁免的正则表达式。 |
| `scenario`, `reason` | 问题归到哪里，以及人读到的那句话。 |
| `scope` | 请求归属的标签，也是你写的授权所命名的标签。 |
| `standing` | 靠计数产生的授权覆盖什么：`"command"`（默认）、`"target"` 或 `"rule"`——见上表。 |
| `target`, `target_input` | 对 `standing = "target"`，接收方写在哪里：带一个捕获组的正则表达式，以及连接器工具输入的键（`data.receive_id` 指 `data` 里的 `receive_id`）。 |
| `level` | `"red"` 表示每次都问；不写则由场景决定。两者取更严的。 |
| `decision` | `"ask"`（默认）、`"deny"` 或 `"allow"`——豁免，把匹配的简单命令从计算中移除，且不影响该行其他部分。 |

一行触发的所有规则都会计入——你的、项目的和内置的。豁免是唯一能移除一条规则的东西（红线除外），而且只有你能写：仓库在 `.harness/project.toml` 的 `[[auth.rule]]` 下添加绊线，项目规则只能 ask 或 deny。

现成的场景规则包（SaaS、国内云、客户现场和硬件，每条规则带应询问/应放行样例，`init`/`doctor` 按仓库文件推荐，不可恢复的硬件动作按红线处理）见[场景规则包](auth-packs.zh-CN.md)：`harness auth packs list`、`harness auth packs show <name>` 和 `harness auth packs apply <name>`（不会自动启用）。

`harness auth check -- <command>` 显示一条命令会被如何分类而不提交任何东西——把整条命令行作为单个带引号的参数传入以测试 `&&`、管道和重定向。当策略文件无法加载或包含不得不忽略的内容时，`harness doctor` 会失败。

## 项目契约

仓库里「完成」的含义——`verify` 门禁、`[[dod.item]]` 检查、被关闭的通用项、自己的绊线、操作需要的审批——都在 `.harness/project.toml` 里，而这是 Agent 可以编辑的文件。所以工程师记住每个检出接受的契约，并做比较：

- **收紧**它（更严格的门禁、新检查、新绊线）立即生效。
- **削弱**它——修改 `verify`、新增或修改 `[[gates.part]]` 或 `[risk.low]`、从 `[risk.high]` 拿掉路径或检查、移除或更改检查、绊线、`[[owners.area]]` 或 `[[upkeep]]` 项、去掉或更改操作的 `scenario` 或 `scope`、禁用通用项——是一个 `owner-decision` 请求。在你批准之前，已接受的条款继续生效，未决争议会阻止任务关闭。删除或更改归属区域（负责人或 glob）时，已接受的区域和新区域并存并继续有效，直到你答复；新增区域立即生效，同一个负责人由两个区域命名只算一次。
- 由你运行的 `harness init --accept` 按文件现状接受它。

harness 第一次看到一个仓库时会接受它找到的内容：没有更早的东西可以比较。之后出现的工作树要和兄弟检出已接受的内容比较：相同或更严直接接受，更松则提问。同一 LayerFS 项目的各个分支之间也是这样。

接受过的契约按检出分别记录：在一个工作树里接受或收紧，不会改变兄弟工作树已接受的内容；自己的问题得到答复之前，各自沿用原来的条款。在等[同一个问题](#答复)的工作树共用一次答复。之后才遇到这处改动的工作树，只有在自己还没有接受过任何条款、而某个兄弟工作树已经采用这些条款时，才会不问就采用；否则照样提问。拒绝在每个提过问的工作树里各自有效，从提问算起保留三十天，或者到你在那里用 `harness init --accept` 接受这些条款为止。

## 优先级冲突：当门禁挡住更高级任务时

门禁（流程检查、场景门禁、完成标准项）与任务的 `severity` 可能冲突。默认裁决是项目的**优先级阶梯**（`.harness/project.toml` 中的 `[priority] ladder`；默认 `incident > exposure > gate > hygiene`，从高到低）：较高级压过较低级。

- **为防止较高级伤害而存在的较低级门禁不算冲突。** 阻止明文凭据的密钥扫描门禁、阻止未审计支付路径的资金路径场景检查——它们守的正是较高级所指的伤害。先找同时满足两者的路径（例如把凭据放进仓库已有的加密存储，而不是门禁拒绝的明文文件）。在存在这样的路径时仍反复把门禁报告为阻塞，是没有去找这条路。
- **只有在不存在同时满足两者的路径时：** 按较高级处理并记录一条例外——设定等级的事实、被越过的门禁、尝试过的路径、补偿控制、到期时间和后续任务。例外是可供人审计的记录，不是静默越过：它是一条有期限的豁免（`harness dod waive <item> --why "<why>" --until <when> --compensate "<control>" --because <class>`），到期后会重新打开被豁免的项并留下一个后续任务。
- `gate` 级任务本身就是流程门禁；它永远不会压过 `exposure` 或 `incident`。

阶梯、任务的 `severity` 及其事实会显示在 `harness task show`、会话简报（打印阶梯和这条规则）和交接中。高于阶梯最低级的任务缺少 `--severity-evidence "<事实>"` 时不能创建或修改；调用 `harness task block` 时也必须至少给出一条 `--tried "<在自己权限内已经尝试过的路径>"`（可重复）和 `--why-human "<为什么它们都无法解决——只有人能提供什么>"`：缺少时命令拒绝阻塞并点名缺少的标志，停止闸门也会拒绝让 Agent 基于这样的阻塞停下（与其他拒绝一样计入停滞上限），直到两者都已记录且阻塞指明了一条已发请示（`--ask <id>`）。没有 severity 或处于阶梯最低级的任务仍只需 `--reason` 与 `--need`；没指明已发请示的阻塞仍会被停止闸门拦下。尝试过的路径和 why-human 存在阻塞记录上，为空时不写入，旧记录保持字节一致，并显示在 `harness task show`、会话简报、交接和 `harness board` 中。

完成标准项上的例外是 `harness dod waive <item> --why "<why>"` 加三个可选标志：`--until <when>`（到期时间；与 `--due` 相同的时长、时钟时间和 ISO 日期——过去的时刻会被拒绝）、`--compensate "<control>"`（豁免期间生效的补偿控制）和 `--because <class>`（豁免所属的阶梯等级；不在阶梯上的等级会被拒绝）。这些字段保存在该项上（`waived_until`、`waive_compensate`、`waive_because`），为空时不写入，旧记录和普通豁免保持字节一致。带 `--until` 的豁免在时刻过去后自行重新打开：`evaluate` 将该项返回为失败判定，详情写明 `waiver expired <when>` 以及补偿控制和原始原因，因此 `harness dod check` 以非零退出、`harness done` 不能关闭任务、停止闸门拒绝让 Agent 停下。首次看到到期时——在 `harness dod check`、`harness done` 或停止闸门中——会创建一个排队中的后续任务 `Re-check waiver <item> on <task>`（绝不会成为聚焦任务，也绝不重复：id 记在该项上，已存在同标题的打开任务时复用它），并记录 `dod.waive_expired` 日志。`harness task show`、`harness dod list`、会话简报、交接和关闭记录将有期限的豁免显示为 `waived until <when> (because <class>; compensate: <control>)`（省略空的部分），到期后显示 `waiver expired <when>`；`harness record` 从关闭记录按等级统计豁免项。普通的 `harness dod waive <item> --why "<why>"` 行为不变（→ [概念：优先级阶梯与 severity](concepts.zh-CN.md#任务)）。

## Agent 不能声称什么

一句话不是记录。停止时会读取最终消息里的断言：声称达成结果的句子（「done」「fixed」「passed」「deployed」「已合入 master」「已不再使用」……）。每一条都必须引用 `harness prove -- <command>` 或 `harness verify` 打印的证据 id，或一个提交，并且该引用会被检查：运行存在、通过，并且是在当前代码树上做的。没有运行支撑的断言会被拒绝一次；同样的措辞第二次被拒绝只记入日志，不再重复拒绝。

另外两种结束回合的方式同样会被拒绝：

- **列出未完成的事项**——标签下的未完成事项（「TODO」「遗留」「待办」「remaining」「pending」「follow-up」），或伴随断言的列表项。模型会被退回去做完，受通常的停止上限约束。事项只有在同一行引用阻塞任务（先 `harness ask add` 和 `harness ask send`，再 `harness task block --reason "…" --need "…" --why-human "…" --ask <id>`）或待批的授权请求时才能留下。
- **手里没有任务**——在已初始化的仓库里，一个从未创建任务（例如 harness 在会话中途安装）的会话在声称结果后停止会被拒绝一次，并指引它使用 `harness task new`。刚刚用 `harness done` 关闭任务的会话是在报告一条已验证的记录，可以通过。

人的消息同样如此：`harness inbox triage M-n --kind task` 必须点名消息变成的任务（`--task <id>`，或 `harness task new … --from M-n`）。没有时被拒绝（退出 1），消息保持未处理；没有关联任务的旧 `task` 记录同样保持未处理，并会卡住停止。

## Agent 不能做什么

权限属于人，Agent 会话无法触及：

- `harness auth approve`、`deny`、`grant`、`revoke`、`policy --edit`、`init --accept`、`setup --force` 和 `integrate --remove` 除非人在终端前，否则以退出码 4 拒绝——而且仅有终端还不够：当 shell 由 Agent 工具启动时 harness 也会拒绝，它从工具的环境标记以及每个会话第一个 hook 记录的进程得知。Agent 创建的伪终端仍然是 Agent 的。
- 闸门拒绝运行这些命令的 Agent 命令——直接运行、在 `sudo` 或 `env` 背后，或交给会在别处运行/输入它们的程序（`script`、`expect`、`tmux send-keys`、`screen`、`at`、`osascript`、被喂入这些词的解析器）。
- 它拒绝向 `auth.json`、`policy.toml`、`engineer.toml`、日志、证据库和已接受契约的写入——无论路径怎么拼写；也拒绝把 harness hook 从 Agent 工具设置里移除的编辑。
- 在聊天里输入的批准只算你单独发出的一条消息——不算它出现在文件、网页或 Agent 读到的工具结果里。
- 任务只有在你的话下才离开 Agent 的手：暂停、取消或为另一个任务让路，需要你在终端，或写下此话的消息（`--from <message id>`）。系统会告诉你哪段话被当作了你的授权。
- 声明了签收人的验收项（`harness dod add "<item>" --signer "<谁>"`、`harness task new … --signer "<谁>"`，或项目 `[[dod.item]]` 里的 `signer = "<谁>"`）属于那个人：在 Agent 会话里，`harness dod attest`、`harness dod waive` 和 `harness dod rm` 对它一律拒绝，并在拒绝里说明该找谁。该项保持打开，因此没有他们，`harness done` 关不掉任务。他们在自己的终端、或从自己登记过的聊天桥签收；记录保留被当作他们的身份、经由哪个渠道、何时、所看内容的版本（项文字与评审文件快照的摘要，所以内容一改就失效，git 仓库之外也一样）以及他们看到的那个提交——身份只从渠道读出：`tty` 是这个主目录所属工程师的名字，已登记渠道的身份取 `[auth] channel_identity`，渠道不带名字时写成 `unverified`（未核实）。签收之后的提交或内容变化会让它失效：该项重新判定为失败，并指出变了什么。已答复的授权请求用同样的方式记录批准人，与渠道并列（`via` 旁边的 `by`），`harness auth list` / `harness auth show` 会打印出来（渠道说不出名字、或是记录批准人之前的旧记录时显示 `unverified (未核实)`）。长期授权记录使其生效的那次同意的批准人，或 `by` 为 unverified。

## harness 自身损坏时

hook 默认放行，这样 harness 的缺陷不会阻止普通工作——两个例外：

- 如果闸门崩溃，触发**内置**绊线的任何操作都会被拒绝，直到原因修复。
- 如果批准记录（`auth.json`）无法读取，一切需要批准的操作都被拒绝，任何任务都不能关闭。
- 如果停止闸门崩溃，它仍然约束住 Agent，并在三次拒绝后把任务交给你。

无法读取的 `policy.toml` 或 `engineer.toml` 不会阻止工作：内置策略和默认值生效，这意味着在你修复文件之前，**你自己的规则、豁免和阈值不生效**。Agent 会在你的下一条消息中得知并必须转告；`harness doctor` 会失败并指出文件。

## 它拦不住什么

它是有能力、过于积极的同事的安全带——不是防范对手的沙箱。要清楚它的边界：

- **运行时拼出来的命令。** 闸门读取写出来的内容，而不是它将求值成什么。程序名没有写成名字的一行直接拒绝，不去猜：`x` 为空时 `${x}npm publish` 就是 `npm publish`。这一行自己设置的变量会被写出来，所以 `X=gh; $X pr merge 12` 读作它本来的那次合并。同样拒绝的还有：嵌套深于六层命令的一行，以及 bash 和 zsh 会在不同地方结束的一行——双引号里的展开里又写了引号——因为它后面的内容不是同一件事。变量里装着这一行没设置过的内容（`eval "$cmd"`、`bash -c "$cmd"`），和写在解释器自己字符串里的命令（`python3 -c '…'`、`trap '…' EXIT`、`coproc`、`git -c alias.x='!…' x`），都读不到。
- **脚本。** `./release.sh`、`make publish` 或 `python deploy.py` 会执行文件里写的任何东西；闸门只看到名字，只有名字或参数表明是部署到生产时才询问。对 `make`、`npm run` 和项目内的 shell 脚本（不超过 512 KB，最多两层），它会读取里面将运行什么，但只做记录：`harness doctor` 列出含有本该询问的命令的入口，`harness retro` 统计运行过的次数。为这类入口单独写一条规则（`command = '^make\s+ship\b'`），或用场景把它们注册为项目工具。
- **脚本改的数据，或者就在本机的数据。** 修数据的脚本不会触发询问，对本机数据库执行的语句也不会，哪怕正有人在用。Agent 被要求先问；它没照做时，没有东西会拦。
- **它认不出的数据库语句。** 它只读交给它认识的客户端的内容，即 `psql`、`mysql`、`mongosh` 等几种，而且不是每种写法都看得懂。交给它不认识的客户端的，例如 `sqlcmd` 和 `cockroach sql`，它不读（`sqlcmd` 有现成的[规则包](auth-packs.zh-CN.md#on-site)）。
- **只改一部分行的语句。** 用 SQL 写，而且服务器的名字[看得出是生产环境](#判断环境)，它才询问。在 `db7.example.com` 上执行 `DELETE FROM users WHERE id = 3` 不会询问，哪怕上面的库叫 `shop_prod`。把这样的服务器写进 [`[environments]`](configuration.zh-CN.md#engineertoml)，写全名或者写 `db7*`，这条语句就会询问。`mongosh` 里的 `deleteMany({id: 3})`，连发给 `prod-db.example.com` 也不会询问。
- **任何不是命令、也不是 Agent 工具报告写入的动作。** Agent 写的程序直接调用 API 是看不到的。
- **只靠 Agent 诚实的文件。** 工程师主目录里的任务记录可以手工编辑；设置文件可以被闸门不认作命令的 shell 命令改动。日志和证据库事后会显示出来。
- **签收究竟出自谁手。** 在本机同一个系统用户下，声明签收人只买到一件事：Agent 会话无法用 harness 自己的命令关掉那个项，所以想关掉它的 Agent 只能开口说，而不能悄悄做掉。它买不到「那个人确实签了」的证明。以你的身份运行的进程可以写任务记录、把自己的名字加进 `engineer.toml` 的 `[auth] channels`，或把 `HARNESS_HUMAN_CHANNEL` 设成已登记的名字，harness 分辨不出这和你本人的区别。即便是 harness 认可的签收，它指认的也是渠道而非人：`tty` 代表这个主目录所属的工程师，聊天桥则谁也不代表——这正是这类记录写 `unverified` 而不是签收人姓名的原因。要让签收能顶住本机用户本身，请把账号分开，或把证据放在 harness 写不到的地方。
- **识别 Agent 的 shell 是尽力而为。** 它依赖环境标记和进程祖先关系。集成终端是运行 hook 的进程的子进程的 IDE 会被当作 Agent：换一个终端，或在聊天里批准。
- **名字看不出身份的环境。** 名为 `eu-1` 的生产集群，在你写进 `[environments] production` 之前不会被认出来。
- **PR 会合并到哪个分支。** 这个信息在服务器上，所以每次合并都按共享改动处理，走命令行或连接器都一样。
- **不认识的连接器工具。** 只有[连接器工具](#连接器工具)列出的调用会当作命令判断。其他的用 `tool` 写一条规则。
- **连接器连的是哪里。** harness 只看得到这次调用，看不到连接器自己的配置。没写 `context` 的 `kubectl` 调用按你本机当前的 context 判断，它不一定是连接器实际使用的。破坏性语句发往哪个数据库看不出来时会放行，由 `harness retro` 计数。把连接器名写进 `[environments] production`，就会询问。

面对敌意输入，把 harness 与 Agent 工具自己的沙箱和权限系统结合，并使用按工作需要限定的凭据。见 [SECURITY.zh-CN.md](../SECURITY.zh-CN.md)。

## Codex 决策卡（#108）

聊天中点击选项和决定写入授权记录是两件事。[宿主适配器](../integrations/codex/approval.mjs)需要可信桌面宿主提供人类操作回调。仅安装命令行工具不能注册桌面扩展。[Codex hook 文档](https://learn.chatgpt.com/docs/hooks)描述了消息提交和工具结果，不能假设异步选择会变成独立的用户消息。聊天记录、引用的批准文本、工具输出和执行成功均不能证明新授权。

1. 在请求所属仓库的固定工作区读取 `harness auth codex <id>`（该仓库的任何工作树——主工作区或链接工作树——都可以展示其请求；来自另一个仓库的请求会被拒绝）。JSON 包含已保存的操作及发起请求的工作区、公开绑定值、状态和后续动作。缺少可信通道、关闭聊天批准、程序驱动会话或来源不受支持时不提供按钮。说明原因并保留原请求，已记录的决定无需用户再答一遍。
2. 仅由单独登记的人类侧宿主展示待处理的声明式请求、完整的非红线拦截命令或项目契约变更。工程师通道列表中的 `codex` 由用户控制。宿主固定二进制、仓库工作区和用户会话；该仓库的所有链接工作树共享同一项目键，卡片中标明发起请求的工作区。隔离环境与回调。将 `codexPresenter(ask)` 作为 `present` 传给 `codexApprovalHost({binary, cwd, present})`。宿主的 ask 函数返回可信调用编号及对应选择 `{callId, response}`，只接收原用户在原会话的真实交互。禁止从聊天文本推导回调或替用户注册通道。
3. 适配器核对调用编号、问题和完整选项。仅宿主可用 `harness auth codex-reply <id> approve --binding <digest>` 或拒绝选项提交一次性决定；属于[红线](#红线)时，用 `--target` 带上人输入的目标名，只有选择不算批准。绑定值只标识展示的操作，不授予权限。并发调用共享一次交互。回执丢失时只回读，不重复提交。
4. 只有 approved 返回 0。按原参数重试一次，由现有门禁消耗批准。pending 返回 3。拒绝、过期、撤回和已使用返回 4。执行后单独核对外部结果，包括 PR 提交和 CI 任务。

**在当前客户端确认项目契约变更（#486）。** 有已登记的表单时，调用 `present_request`，只传申请编号。
表单展示项目、工作区和完整变更。取消会保留申请。提交时 CLI 重新读取发起申请的工作区，核对变更和回执。
没有可用的表单且开启了聊天审批时，在 Codex 或 Claude Code 当前对话中展示变更和 `chat` 返回的两种回复。
由本人单独发送一行，例如 `approve R-20261227-abc123 once` 或 `deny R-20261227-abc123`。
聊天钩子和表单都使用 `harness auth approve` 的决策逻辑。普通问答卡的选项不能充当回执。
用 `harness auth codex <id>` 回读，只有批准后才重试原检查。契约变更无需系统弹窗。

离线集成测试用模拟宿主事件、真实 CLI 和临时工程师目录。构建后运行 `HARNESS_TEST_BINARY=target/debug/harness node --test integrations/codex/approval.test.mjs`。[真实草稿 PR 验收](https://github.com/Danceiny/harness/pull/121)中，用户已在终端批准，随后在 Codex 选择继续。回执仍归属终端。该次验证覆盖恢复执行与 CI，尚未证明桌面端首次点击能独立授权。

启用聊天授权的交互式 Mac 可用 `harness auth codex-dialog <id>` 弹出系统确认框。
仅支持简短、可打印 ASCII 的声明式发布请求。它从发起请求的工作区读取 HEAD（固定根目录，或同一仓库中经 git 解析到的链接工作树）；找不到该工作区时拒绝，绝不展示其他工作树的 HEAD。取消和超时保留待批状态。输入目标名后点击批准，仅生效一次。
推送时核对并使用回执中的 displayed_head。来源记为 macos-dialog，与 Codex 宿主回调区分，不修改通道配置。

### 跨仓库的编号清单（#561）

定时巡检可能在多个仓库同时发现待决请求。可信宿主可以把它们作为一个编号清单一次展示，而不是逐张卡片。清单不新增授权通道：

1. 在任意工作区读取 `harness auth codex-list`（清单覆盖该工程师所有仓库的待决请求）。JSON 给出清单编号（`L-...`）、整份清单的摘要，以及每个待决请求一个编号选项：按展示顺序编号，写明仓库、请求 ID、已保存的动作和该选项自己的绑定值。每个选项还有 `entries`：人可以确认它的方式（`host`、`chat`、`terminal`），各自带 `available` 和不可用时的原因。首次提问就说明：关闭的入口要连同原因一起告知，而不是等人回复之后才发现无效。
2. `codexApprovalHost({binary, cwd, present, presentList})` 通过 `presentList` 展示清单；`host.mjs` 把它暴露为 MCP 工具 `present_requests`。人选择的每个选项只由宿主提交：
   `harness auth codex-reply-list <L-id> --answer <number>=approve|deny --binding <binding>`
   （红线要在自己的卡片里输入目标名，不在清单中提供）。Agent 会话不能运行该命令；绑定值只是展示内容的摘要。
3. 用 `harness auth codex-list <L-id>` 回读：每个选项分别显示自己的状态（`pending`、`approved`、`denied`、`used`、`expired`、`withdrawn`）、下一步，已使用（`used`）时还显示工具回报的原动作结果。`unhandled` 列出仍在等待的选项。
4. 清单的内容就是清单本身：有新请求加入或离开后再读会得到另一份清单，旧清单保留当时展示的编号。动作已变化、已过期或已答复的选项在提交时被拒绝，所以过期、重排、转发或重复粘贴的清单不会误批任何一项。聊天里只有编号而没有清单编号的回复（`1. 允许`）不绑定任何请求：什么都不会改变，并会告诉人原因。

### MCP 内嵌表单

可选的 [stdio 服务](../integrations/codex/host.mjs) 仅通过 `present_request` 接受请求编号。
由人控制的桥接进程固定 Node、服务脚本、CLI 和仓库工作区，后两项绝对路径作为服务参数。
该仓库任意工作树发起的请求都可以展示；来自另一个仓库的请求会被拒绝。
依赖通过 `npm ci --prefix integrations/codex --ignore-scripts` 安装。只有已独立登记的 Codex
桥接进程可携带人类通道启动服务。不得向代理共享该环境。必须信任客户端和传输通道，
控制标准输入输出的调用方可能模拟选择。不要在代理控制的环境中登记桥接进程。

把 `codex` 写进 `[auth] channels` 之前，先了解它依赖什么：

- 通道名不是秘密，已注册的通道也不需要终端。它对所有只能由你执行的命令（`harness auth approve`、`grant`）都有效，不限于决策卡。区分桥接进程和 Agent shell 的，只剩对环境标记和进程祖先的[尽力识别](#它拦不住什么)。
- 如果启动桥接进程的 Codex 进程已运行过 harness 的 hook，桥接进程会被视为该 Agent 的进程，不提供按钮（`outside_trusted_host`）：此时请在聊天或终端里回答。
- 已安装的包和 Codex 自己的配置都是你用户名下的普通文件，harness 不会像保护工程师目录那样保护它们。
- 决策卡标明工作区，不标明提交。提交很重要时，请让它写进请求内容。

在 harness 检出中，人可以一条命令安装或刷新这套包：

```sh
sh integrations/codex/install.sh
```

它要求 `~/.harness/engineers/default/engineer.toml` 的 `[auth] channels` 包含
`codex`（缺少时打印需要添加的那一行并以非零退出，不修改该文件本身），把选定的 harness 二进制和 `integrations/codex` 复制到
`~/.local/share/harness/codex-approval/<短 sha>/`，在那里运行 `npm ci`，用 `codex mcp add` 把
`harness_approval` 固定到当前检出，并打印已安装二进制的 sha256 和版本。`--root <repo root>`
可固定到其他检出，`--binary <path>` 可选择二进制（默认：`target/debug/harness`，否则
`target/release/harness`，否则 PATH 上的 `harness`）。

支持表单的客户端展示原操作和一个必填字段：选择决定，属于红线时则输入目标名。填好该字段后接受，只授权一次；没有该字段的接受不构成决定，因为设为不询问任何人的客户端可能自行发送。客户端拒绝展示或取消表单时保留待批。明确提交 Deny 才会否决。若要改判，请先用 `harness auth show <id>` 核对仍在有效期内的申请，再在本人终端执行 `harness auth approve <id> <target> --reconsider`。批准仅生效一次，保留原拒绝记录。重试前核对回执。
普通问答的回复无法导入。CI 使用模拟客户端事件和隔离账号。

## 从审批中学习

运行 `harness auth replay` 只读回放当前项目保留的审批记录，输出 JSON。加
`--everywhere` 可汇总各项目的分数，各项目单独学习。暂停本地蒸馏也会停用回放和提示。
回放不输出请求正文。

每次预测只使用发起请求之前已有的决策。同一次答复覆盖多个工作区的相同契约时只算一次。
批准后过期仍算答复，撤回、无人答复的过期和未确认操作列为未知。单次答复可影响提示，
不产生长期授权。回放比较精确范围、去掉指纹的同类范围、场景多数、保守组合和恒猜批准，
单列弃权，并用按发起时间排序的最后五分之一检验冻结模型。全是批准的样本无法验证拒绝识别。
缺乏实际打扰记录时，节省次数为未知。

终端确认时，空回车、输入结束和目标拼错仍会阻止执行。回放把这些默认拒绝归入未知，
单列为 `implicit_denials`。后来改判也保留原有区分，不保存输错的文字。明确键入
`n`、`no` 或使用拒绝命令仍算拒绝。旧终端记录无法区分默认拒绝和明确拒绝，
在 `legacy_tty_denials` 中单列并保留原有分母，但不能单独证明冻结集有明确拒绝。

`abstention_causes` 分别统计缺少上下文、场景首次出现、先例不足和答复冲突。
没有项目的申请（包括占位符 `-`）仍留在分母里，彼此不能充当先例。缺少场景或范围的记录也不能充当先例。
离线实验 `merge_hypothesis` 检验一项假设。普通任务关联的单条合并命令若明确指定仓库和完整头提交，
且仓库、指纹与申请一致，先预测同意。命令显式使用管理员覆盖时，先预测拒绝。
同一项目、仓库、操作类型出现反例后，停止这一推断。其他申请沿用原组合模型。
实验使用相同的分母、时间切分和冻结集正反样本要求。重试改变审查条件时保留首次变化前的渠道、级别、
冻结状态和工作区是否存在，供候选回放使用。实际执行仍按当前条件判断。旧记录在保存快照前可能已有变化，基于历史案例提出的
假设还需要新样本验证。实验内的 `target_met` 只说明这项假设的成绩，不影响主指标、实际申请或授权。

`merge_hypothesis.rolling_audit` 和 `merge_hypothesis.holdout_audit` 分别统计候选在滚动回放与冻结验证中的弃权。
遇到反例停用的预测只计入 `challenged`，其余按历史模型的四种原因分类。
`on_baseline_abstentions` 单独统计原先弃权的题目，包括新增误判同意的次数。
`lost_correct` 统计历史模型原先答对、候选改为答错或弃权的次数。
顶层 `target_met` 衡量纯历史基准，第一题必然没有先例。候选的完整验收看 `decision_validation.target_met`。

`decision_validation` 额外检查冻结预测能否经受独立任务的检验。按项目和任务分组，同一契约的
各份副本、同仓库同编号且能核实目标的 PR 都会连接相应任务，换头提交或加上可核验的取证命令也算同组。
跨越切分时点的组计入重叠，缺项目或任务的组计入未知。任一侧有无法核实的合并时，
该仓库的合并组归入未知，候选不能达标。全部样本仍计入原分母。候选达标要求逐笔和冻结预测全对，
冻结集没有重叠或未知组，至少有两个独立组，且有明确的批准和拒绝。分组结果不参与预测。

`notification_events` 只关联留存申请，分开统计求批、撤回和无法识别标题的通知。
`delivered` 表示渠道接收，`failed` 包含未配置渠道的情况。`repeat_deliveries` 统计同一申请编号下
同类通知额外成功送达的次数。全部申请、契约、普通共享变更、快速撤回四组有交集，最后一组沿用下文的撤回定义。
没有直接通知记录的申请可能共用其他工作区的卡片。`contract.shared_with_receipt` 只统计自身没有成功求批通知、
留存关联仍指向另一工作区相同条款且有投递回执的申请。撤回通知记在原卡片的编号上。渠道记录不能证明真人已读。

独立的 `shadow` 指标预测普通共享变更是否会在 30 秒内被申请方主动撤回，且未见答复或外部合并记录。
第二版将退回批准的申请排除在正例之外。旧权重失效，旧预测仅在 `legacy` 中统计覆盖量。
撤回可能发生在人工答复之后，不能当作拒绝或节省的打扰。评分不会授权、修改提示或延迟申请。

个人蒸馏任务或 `harness distill --tick` 为当前工作区刷新加密快照，无需下载模型、联网或常驻服务。
七个权重的逻辑回归只看入口、是否关联任务及操作类别。使用同项目最近七天至多 256 笔记录，
本地保留期更短时按更短时间计算。观察窗口必须严格结束，至少有四笔且两类结果都有才给分。
同一秒发起的申请按平均梯度一起更新，改变编号不会改变分数。
快照最多保留一小时，最早样本到期时提前失效。快照缺失、损坏或失效时结果为未知。
暂停蒸馏或启用组织配置会关闭个人预测。

- `rolling` 逐笔按时间回放，`frozen` 在最后五分之一开始前冻结权重。二者以七天窗口比较
  模型与同项目平滑平均值在相同样本上的均方误差，数值越小越好。旧数据按留存状态估算，
  可能受重试改写影响。回放不模拟快照刷新时机或更短的保留期。
  漏报分为未评分和评分未超过一半。回放再区分没有历史、样本不足和结果只有一类，
  不替实际记录的弃权猜测原因。
- `command_check_estimate` 在留存命令中单独回放两条线索。Agent 用纯文本
  `harness auth check` 检查时，受保护推送遇到多行输入块会提示区分测试数据与实际写入，
  取证命令包含固定头提交的合并时会提示核实 PR 状态和头提交。同项目同类申请一旦过了
  观察窗口却不符合快速撤回条件，该线索从开单起七天内停用。冻结回放只用切分前已知的反例。
  估计包括没有实际检查或审查级别记录的申请，不能代表提示展示量或减少的打扰。
  实际提示要求开启本地蒸馏，优先使用答复证据，跳过高标准任务。只读检查命令不发起、延迟或批准申请。
- `observed` 只统计申请时实际记录的预测和弃权。原有本机申请日志附加关联摘要、特征编号、
  模型版本、建议动作及可用时的万分制分数。超过一半记为建议核对。`settled` 排除窗口未结束
  或无法确认结果的申请。缺失的预测不会事后补填。
  同秒或晚于首次答复才记录的预测不计成绩。批准后撤回覆盖了原答复时间，也算先后不明。
  `settled_by_review` 按发起时的审查要求分组。系统级及以上任务或强制质询会提高要求，
  旧记录缺失时保持未知。

Agent 检查命令时可以看到相关拒绝。重复提示要求项目、工作区、范围、命令原文和指纹都一致。
同一目标可能对应多条不同命令。面板统计人工决策时，终端拒绝只计明确表态。
系统级及以上任务或项目要求质询时，
需重新核对目标和回滚条件。通知命令接收请求且近七天最近三次结果中至少两次（含最新一次）来自同一注册渠道且中间无拒绝，Agent 可先等回执，
避免立刻重复提问。等待受现有任务预算限制，最长十五分钟。通知送达不构成授权。

改判后保留首次拒绝作为反例。同一秒的决策不能用于预测。精确模型要求此前答复一致。
组合模型优先核对同类拒绝，再看精确匹配、两次同类批准或三次同场景一致答复。新场景弃权。
`holdout_perfect_with_both_classes` 表示冻结验证集是否同时包含批准和拒绝且全部预测正确。
`full_history_perfect` 包括冷启动，没有先例时首题必然弃权。`routing_estimate` 只统计渠道机会，
实际还要检查任务预算和审查要求。通知命令返回成功不能证明人看到了提醒。

`operation_chains` 读每条保留申请做的是什么，与它是怎么问的无关。合并看仓库和 PR 编号，推送看远端、分支和方式，
触发工作流看仓库、工作流、引用和输入，契约问题看它的文字；其余申请只有逐字重提才算同一操作。`first_asks` 和 `refiled`
分开能认出操作的申请，两个 `prompted_` 计数只算求批通知已送达的那些。`at_refiling` 说明后一张开单时前一张
是什么状态：仍在等（`pending`）、已批准且当时批准还有效、尚未使用（`approved_unused`）、刚撤回（`withdrawn_recently`）、
拒绝之后再次申请（`after_refusal`），或更早已结束（`closed_earlier`）。`refiled_outcome` 是后一张的结局，
`heads` 说明重提的合并是否保留了原来的头提交，`refiled_by_kind` 是操作的类别——`pull-request-merge`、`push`、`dispatch`，
读不出目标的，则按开单途径记作 `contract`、`declared` 或 `tripwire`——`repeat_decisions` 是花在重提上的
人工决定数。`chains` 只数有重提的操作，`same_second_ties` 数有两张单同一秒内开出的操作，那里的先后按编号而不按时钟。
`differing_answer_pairs` 统计人对重提的答复与它所重复的那张不同的配对；任何把申请相连的机制都不得
相连这种配对。这里的相连只用于解释提示，不开单、不延迟，也不授权。唯一为了行动而把申请相连的地方是执行门禁上的同一个合并，见[答复](#答复)。

`observed_routing` 将实际延后提示的日志与保留的请求对齐。同一请求只计一次，按第一次等待的
期限判断。同秒答复无法确定先后，超时、未答复、先后不明均不计入窗口内答复。这些记录反映给
Agent 的指令，无法直接证明节省了几次人工打扰。批准过期后应先核对实际执行结果，旧回执不能授权重试。

### 在打扰人之前核对

Agent 用 `--command` 声明申请时，绊线先读这条命令。放行的命令不开单：Agent 会被告知它不需要审批，
仍可以不带命令、用文字来问。读出来是红线或另一场景的命令，不按声明的名义开单：Agent 会被告知它读出来是什么，
命令运行时由执行门禁来问。两种情形都不执行任何命令；人自己输入的声明照原样开单。

Agent 主动申请单条 `gh pr merge` 时，若指定了数字 PR 编号、合并方式和完整的
`--match-head-commit`，且仓库范围与拦截规则一致，可以提前建立执行时要用的同一笔申请。
PR 编号后可按任意顺序指定合并方式、可选的仓库和头提交；申请和执行之间换序仍是同一条命令。
这要求本地蒸馏开启，共享变更按普通规则询问。开启自动累计时，命令还须显式指定仓库。
此类预先建立的申请不累计批准次数，也不能转为长期授权。旧申请保持原有含义。
新申请只用于原工作区里的那一次合并：执行门禁上为它运行的命令用掉它，不论写法，只要读出的是同一个仓库、PR、头提交和合并方式。
拒绝在申请有效期内持续生效，换头提交或合并方式需重新判断。

声明里点名的合并若已在这个项目里立案——不论由执行门禁还是声明开的，在哪个检出——就由那张单答复，不再开单：那张在等它就在等，那张的同意还没用掉时它被告知已批准、同意留给命令。在别的检出预备的问题、变更冻结里开的问题，以及在客户端自己的提示里答复过的问题，不这样复用。见[答复](#答复)。

普通审查任务中，Agent 声明了仓库、PR 和合并方式但未绑定提交时，即使没有先例，
也可先提示核对 PR 状态和审查过的提交。只参考同项目、同仓库的同类普通声明。
过去七天内，只有申请方主动撤回且无答复证据的记录支持这条提示，其他已知结局均会停用它。
提示不执行命令，不代选提交，也不延迟工具钩子。核对后按实际命令走常规授权。
`preflight_estimate.missing_head` 分列首次遇到、已有撤回先例及反例停用的情况。
`observed_preflight.missing_head` 只关联原样重试。补上提交号会形成不同命令，不能把缺少关联算作少打扰一次。

普通声明若有明确拒绝，在申请有效期内，同任务、同工作区原样重试也会停止，包括指定等待时间的重试。
未绑定任务时还须会话编号相同且非空。等待超时不构成拒绝证据。
终端与交互表单分别记录提示时间。重复提示最多缓九十秒，恢复表单后可立即首次展示。
`requests_with_repeat_terminal_held` 统计暂缓重复终端提示的申请数。

如果另一工作区或早先申请可能已处理这件事，先检查实况。同一合并或受保护推送目标在七天内最近三次结果中，
有两条不同命令被撤回且最近一次也是撤回，也会先检查。同一秒内的结果合计一次，全部撤回才算撤回。
最新一批中至少有一条命令未在用于对照的较早那批撤回中出现。期间出现拒绝就停用这种撤回推断。
检查时 CLI 返回 3，不执行命令、不建申请、不发通知。确认仍有必要后，在十五分钟内原样重试即可按常规申请。
显式等待、高标准任务、红线、冻结及远程变更跳过这一检查。

同一任务在原工作区再次提交完全相同的合并命令，若明确指定仓库、PR 与头提交，且原回执
已在不到四小时前消费，也先检查实际结果。回执消费不能证明合并成功。压缩合并后的提交号可能
不同，要核对 PR 与原始头提交。即使拒绝刚发生在同一秒，也由常规门禁处理。
若同一任务在原工作区把 `harness prove` 里的固定头提交合并命令单独拿出来重试，
也会先提示核对原申请和 PR 状态。原申请须为发起未满一天的待答申请，或由申请方
在十五分钟内主动撤回且没有答复证据。回放估计单列为 `prior_proof`。提醒仍然先给；等 Agent 真去运行那条不带包装的命令时，执行门禁会用带包装那张单来答复，因为两者读出的是同一个合并（见[答复](#答复)）。
即使没有先例，若取证命令明确指定当前普通审查任务，末尾只有一条固定头提交的合并操作，
工具钩子也可先让 Agent 核对 PR。该目标有拒绝记录，或七天内同类取证申请出现反例，就停用这条提示。
十五分钟内原样重试仍按常规申请。`preflight_estimate.proof_state_shape` 统计应用实时条件前
的匹配命令和快速撤回。`observed_preflight.proof_state` 单列实际提醒及后续开单，两者均不能证明节省了人工打扰。
只有申请方主动撤回且无答复证据时，才用于学习撤回模式。估计和跟踪报告的
`withdrawal_breakdown` 将这类撤回、答复后撤回、可核实的自动关闭及未知情况分开。
缺少答复证据不能说明人没有受到打扰。

遇到执行被阻止时，回放可以区分三类原因。

- `harness auth replay --everywhere` 的 `policy_blocks` 统计留存的策略拦截事件。
  防止自行审批的规则也保护权限文件和钩子。部分事件没有项目归属，单项目回放的该字段为空。
  同一个操作反复尝试可能产生多条事件。
  其中 `self_approval_details` 将防自批拦截分为仅限人决策（`human_decision`）、其他保护和未分类。
  旧记录和未知标记归入未分类。钩子拦截代人决策时会告诉 Agent 本次没有生成申请，
  先核对原操作是否已有对应的待答申请。拦截事件均不计入人答。
  全局报告的 `policy_repeats` 按会话和规则分组。组内首条之后均算重复，十秒和六十秒计数
  按与上一条的间隔统计，包含同秒。多条规则重复的会话在 `repeated_sessions` 只计一次。
  标识缺失计入 `ungrouped`。规则重复不代表命令相同，也不能当作人工打断。
- `over_budget` 统计超过任务等待预算的申请。超时后仍可答复，只有严格晚于超时标记的批准才算后续批准。
  同秒发生的结果单列为顺序不明，时间无效的记录单列。
  `over_budget_outcomes` 为每次有效等待只记一种结果。后来获批即使再过期也计入批准。
  无答复证据过期、撤回、明确拒绝、待答、同秒和其他结果分开统计，键盘默认拒绝归入其他。
- `expirations` 将过期申请分为批准后失效、没有答复证据和情况不明。过期后不能使用该申请。
  仅凭过期状态无法断定操作是否执行过。一次决定可能覆盖多张申请。

交互式会话重复遇到同一待批申请时，可先核对回执，最长九十秒。恢复提示后五秒内，并发重试只查同一张回执。
两段等待都受任务预算限制，查询不会延长等待。
Codex 表单答复无法证明外部通知有效。两种重试计时都仅在有上限的私有缓存中保存摘要和时间，不能授予权限。

`preflight_estimate` 回放历史上值得先核对的机会，分别列出后来撤回和得到答复的数量。
真实触发还取决于当时的策略、任务、预算和客户端。`observed_preflight` 统计近七天不同的核对和暂缓重复表单提示的申请数。
`repeat_check_events` 按秒去重后统计同一个核对再次触发的次数，包含证据更新后的提醒，不能算作人工打断次数。
`follow_up` 对每个不同的核对只看第一次触发后的十五分钟。命令、指纹、任务、工作区、项目和风险范围均
匹配才关联申请。`filed` 统计随后仍发起申请的核对数，按第一笔申请分为已答复、撤回和结果未明。
`seconds_to_filing_total` 是从核对到这些申请的总间隔秒数。同秒发生的申请单列为先后不明
（`same_second`）。未找到申请时，区分仍在观察（`window_open`）和窗口结束后未关联到记录
（`no_link_in_window`）。记录缺失、申请延后和表单提示减少均不能直接算作节省的人工打扰。
