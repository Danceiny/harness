# 团队网络

[English](team-network.md)

`harness team` 把小团队的各台机器连起来。能直连时成员之间直接通信。一台小服务器帮他们找到彼此，必要时中继，
并替离线的成员暂存加密后的消息。设计见[团队网络规划](team-network-plan.zh-CN.md)。

## 配置

可复制[入队提示词](../skills/harness-team/SKILL.md)给成员的 agent。本人在终端运行 `bash scripts/team-join.sh`，粘贴私发的邀请码或完整加入命令，核对团队 ID、用户名和服务器地址后确认。已有配置时只查看状态。

负责人可将 `skills/harness-team` 复制到 agent 的技能目录，请它准备服务器和名单。
在本人终端打开生成的启动器即可继续。每份邀请仅供一人使用，24 小时内有效，请分别私发。
可选的 UFW 操作需单独确认，会向全部 IPv4 地址开放团队 TCP 端口。
入队脚本不会把邀请码写进 shell 历史，但 CLI 仍会通过进程参数接收它。

每条配置命令都由人在自己的终端里运行。

在服务器上，写上它的公网地址：

```sh
harness team server team.example.com --owner ada
```

这会下载 EasyTier 2.7.2 并校验 SHA-256，把服务器作为服务启动，并打印一个一次性认领码。在防火墙里开放 TCP 和
UDP 的 11010 端口，或你指定的端口。以 root 运行时注册为系统服务，重启后自动恢复；否则注册为用户服务。

在负责人的机器上，之后在每位成员的机器上：

```sh
harness team join <invitation>
```

加入时只确认一次，随后安装 EasyTier（不需要管理员权限），生成本机密钥，并在登录时启动监听进程。负责人用
`harness team invite bob` 邀请，用 `harness team remove bob` 移除。`harness team status` 显示每位成员是直连还是
经过中继。不带邀请码的 `harness team join` 修复已有配置。`harness team leave` 删除配置创建的内容。

监听进程就是 `harness peer serve`。加入团队后它只开放团队端口；`harness peer serve --own` 同时为你自己的几台
机器监听。`harness team listen off` 停掉监听进程，之后用 `harness team sync` 收发。配置时加 `--foreground`
则不注册服务。

负责人用 `harness team exchange <repository>` 指定团队共用的 git 仓库。地址写进签名名单。成员在加入团队、收到名单，
或用不带邀请码的 `harness team join` 修复配置时，以自己的团队名加入该仓库。团队刚替成员加入时，会打开推送通知后的
自动同步。已经加入另一个仓库的成员留在原处，直到他们离开。git 权限失败时团队网络保持可用，并说明 git 拒绝了什么。
`harness team leave` 会在本机因团队而加入该仓库时一并离开。

## 协作

| 要做的事 | 命令 |
|---|---|
| 向成员请示 | `harness ask send <id> --to @bob` |
| 回复 | `harness ask reply <id> "<answer>"` |
| 撤回请示 | `harness ask withdraw <id> --why "<why>"` |
| 查看请示到了哪里 | `harness ask board` |
| 分享自己的进展 | `harness team publish on` |
| 查看团队进展 | `harness team progress` |
| 发公告 | `harness team announce "Release freeze" --text "Until Friday" --for 2d` |
| 查看或撤回公告 | `harness team announcements`、`harness team retract <id>` |
| 指定团队共用的 git 仓库 | `harness team exchange git@example.com:team/knowledge.git` |
| 成员推送后自动同步交换仓库 | `harness team follow on` |
| 发消息 | `harness team say @bob "lunch?"`、`harness team say channel "hello"` |
| 读消息 | `harness team messages @bob`、`harness team messages channel` |
| 允许 Agent 读消息 | `harness team allow channel` |

Agent 发公告或消息时，要等待 `external-message` 授权。

## 请同事处理阻塞，在原任务上继续

两端应使用同一团队、同一组织的独立成员身份，各自初始化同一个 Git 项目的工作目录，配置好本机的 coder 和授权钩子，保持团队监听运行。Desktop 可以关闭。只用 `harness team sync` 可以收发消息，自动执行需要监听服务。普通请示仍进邮箱。已有的项目协作权限不会开启接手。

1. Bob 本人在目标项目运行 `harness team assist grant --member ada`。授权绑定 Ada 的成员身份、项目和 Bob 的工作目录。`harness team assist status` 显示生效范围、处理编号、等待原因及证据。`harness team assist revoke --member ada` 撤销授权。
2. Ada 本人在原任务的工作目录运行 `harness team wake on --check 'make verify' --daily-limit 5`。把示例命令换成能复现原阻塞并验证项目的本机命令，例如先重试依赖读取，再执行项目检查。检查命令会在临时工作树运行，须适用于该目录。唤醒开关和每日额度与 Desktop 共用，检查命令仅属于本机这个工作目录。
3. Ada 用 `harness ask add "请恢复依赖读取权限" --who bob` 记录问题。用 `harness ask send <id> --to @bob --assist` 发出后，记录交接和下一步，再用 `harness task block --ask <id> --reason "依赖读取失败" --need "读取权限" --recommend "恢复读取权限" --tried "重新获取依赖" --why-human "只有管理员可更改权限"` 绑定同一条请示。提前到达的已解决答复等绑定后再处理。
4. Bob 的监听服务对匹配的请示启动本机 coder，每天最多五次，等待批准后的再次执行也计入。需要公开关联仓库时，执行前须由授权钩子识别明确的 `OWNER/REPO`，说明影响和撤回限制，再由人核对目标、单次批准。批准只对这次协助的具体操作有效。用 `harness auth show <request>` 查看关联请示。Agent 发请示和回复都受 `external-message` 约束。结果未知、操作被拒或执行中断时，先核对证据和实际结果，不能自动重做或宣称已解决。
5. Bob 的 Agent 核实结果后申请发送已解决答复。手动处理时，可用 `harness ask reply <id> "权限已恢复" --resolved`，有代码修复则加 `--commit <完整提交号>`。使用 Bob 邮箱中的请示编号。普通文字答复只报告进度，仍可在同一请示上答复已解决。
6. Ada 用 `harness team wake status` 查看验证和续办证据。可用 `harness team wake pause --task <id>` 和 `harness team wake resume --task <id>` 暂停、恢复某项任务。`harness team wake off` 关闭自动唤醒。关闭或撤权后，已开始的操作仍需核对，邮箱和原任务保留。

请示和答复分别从发出时起算，14 天内可自动执行。重连和排队不延长时限。名单过期时先刷新，撤回、发件人身份变化或超时均不会触发新工作。请示正文不能指定执行目录或检查命令。自动化依赖本机执行器遵守授权钩子，并提供操作结果回执。请勿向不可信执行器开放权限。

有修复提交时，Ada 的监听服务从本机配置的 `origin` 获取默认分支，确认修复在该分支上。已含修复或仅修复权限时，仍运行检查。否则先在隔离工作树快进或合并分叉历史。冲突、检查失败、工作区有改动或分支变化时保留原分支和阻塞状态。通过后在本地应用已验证的提交，交给原任务的执行器做并验证下一步可逆工作。查看 `verification` 和 `evidence` 两项记录。不会自动推送。

### 通过 CLI 分享一次经验

双方经本人批准加入同一私有交换仓库，分别执行 `harness exchange join <repo> --as bob` 和 `harness exchange join <repo> --as ada`。Bob 用 `harness lesson add "在干净的工作树里复查依赖"` 记录教训，取得相关检查的运行证据和本人的分享批准后，执行 `harness lesson share <lesson> --to @ada --run <evidence> --from <message>`，再执行 `harness exchange sync`。Ada 随后同步，用 `harness brief` 核对内容和来源。Ada 也可用 `harness team follow on` 跟随同步通知。协助请示不会自动共享知识。

## 移交任务

`harness task transfer <id> --to @bob` 发出移交提议，并在本机冻结该任务。接收方用
`harness team accept <transfer> --root <checkout>` 或 `harness team refuse <transfer>` 答复。发送方用
`harness team cancel <transfer>` 收回；任务包发出后需要加 `--force`，这时可能出现两份副本。
`harness team transfers` 列出移交记录。

## 共享追问依据

在服务器上，`harness team server <address> --followup <project>` 为该项目运行 `harness followup serve`。运维者的
`team-policy.json` 用团队里的名字列出成员。成员用 `harness team followup` 接入项目，它会写入 `team-client.json`。
见[团队追问](followup-team.zh-CN.md)。

## 其他服务

默认只开放团队端口。`harness team offer web --port 3000 --to @bob,@cy` 把本机服务开放给这些成员。成员用
`harness team use @ada/web` 转发一个本机端口来访问。流量经过团队连接，每次连接都按名单核对。
`harness team unoffer <name>` 关闭它。
