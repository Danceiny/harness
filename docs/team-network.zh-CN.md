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
