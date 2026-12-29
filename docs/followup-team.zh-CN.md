# 共享追问依据

[English](followup-team.md)

不部署团队服务也能使用个人追问。启用可选的团队服务后，成员可以按需查询获准共享的摘要。客户端仅提交来源引用，个人对话、工具输出和私有事实库保留在本机。

## 服务端信任边界

为服务配置独立账户、私有项目工作区和工程师主目录。每次请求都从固定的工作区执行一次 `harness followup serve`。由经过身份验证的传输层（例如服务端控制的 SSH 强制命令）在干净的环境中按认证身份设置 `HARNESS_TEAM_PRINCIPAL`。禁止客户端指定服务端环境、可执行文件、项目路径或任意命令，也不要授予客户端访问服务账户文件或交互式终端的权限。服务命令本身无法核实远端调用者的身份。

两端都使用当前工程师私有目录中的 `projects/<project-id>/followup/`。默认工程师的私有目录位于 `$HARNESS_HOME/engineers/default/`。服务端保存策略和审核记录，客户端仅保存自己的传输配置。

## 授权来源

在服务端将已核实的快照保存为 `team-policy.json`。以下示例特意使用已过期的时间。部署时先核实成员资格、来源权限、来源版本及每条摘要和证据引用的共享范围，再用 Unix 秒设置较短的有效期。敏感内容不得写入快照。权限或事实发生变化时，可信来源适配器或管理员必须原子替换这个文件。服务对每个请求重新读取快照。更新或过期前，服务无法感知上游权限变化。

```json
{
  "project": "p",
  "expires_at": 1,
  "members": ["alice", "bob", "carol"],
  "reviewers": ["bob"],
  "sources": {
    "build": {
      "revision": "ci-17",
      "summary": "Tests passed for this revision.",
      "observed_at": 1700000000,
      "evidence": "ci-17",
      "readers": "project",
      "promotion": "verified_low_risk"
    },
    "incident": {
      "revision": "report-2",
      "summary": "Service recovered.",
      "observed_at": 1700000001,
      "evidence": "report-2",
      "readers": ["alice", "bob"],
      "promotion": "review"
    }
  }
}
```

单独列出的读者也必须属于项目。汇总多个来源时，只有同时拥有所有来源访问权的人才能查看摘要。每次新观测都要分配新版本。更改摘要、证据或读者范围后，原审核结果自动失效。撤权能阻止后续读取，无法追回已经交付的副本。延迟补投时应按接收者身份重新鉴权，队列只保留来源引用。

## 接入客户端

在客户端私有目录中创建权限为 0600 的 `team-client.json`。

```json
{"project":"p","transport":"/opt/team/bin/followup-transport"}
```

使用可信本地程序的绝对路径。该程序不接收参数，从标准输入读取一个 JSON 请求并转发给固定的服务。成功时向标准输出写入一个 JSON 对象并正常退出，失败时以非零状态退出。使用非交互式传输。客户端请求最多 8 KiB，响应最多 1 MiB，进程启动后读取最多等待两秒，提交和审核最多等待十秒。

在项目目录内依次运行以下示例。

```sh
echo '{"op":"team.client","request":{"op":"team.submit","project":"p","source":"build","revision":"ci-17"}}' | harness followup request
echo '{"op":"team.client","request":{"op":"team.get","project":"p","source":"build","revision":"ci-17"}}' | harness followup request
echo '{"op":"team.client","request":{"op":"team.list","project":"p"}}' | harness followup request
```

对于已核实的低风险引用，首次提交就会发布服务端的摘要。其他符合条件的引用需要独立审核。以上述配置为例，Alice 提交 `incident` 的 `report-2` 版本，Bob 列出候选项，核对待审摘要和证据，然后用该项的 `candidate` 值替换下方的 `REVIEWED_KEY`。

```sh
echo '{"op":"team.client","request":{"op":"team.review","project":"p","source":"incident","revision":"report-2","candidate":"REVIEWED_KEY","approve":true}}' | harness followup request
```

将 `approve` 设为 `false` 可拒绝共享。审核者不能批准自己提交的内容。回执丢失后，重复相同审核请求将返回之前记录的决定。旧候选项不能用于批准更改后的内容，重复提交已拒绝的引用也不会改变审核结果。

服务离线时，客户端返回错误，不会显示旧的团队响应。恢复连接后可重试相同请求。每次操作都会重新检查项目、来源版本及权限。如不确定操作是否成功，可列出当前记录进行核对。当前实现未自动同步上游身份，也不在客户端持久保存共享摘要的副本。

## 本地验证

构建命令行程序后，在仓库根目录运行 `python3 tests/followup-team.py`。可设置 `HARNESS_BIN` 测试其他构建。测试为三个客户端和一个本地服务进程分别创建临时主目录，验证审核、重放、撤权、过期和重连。远程传输与真实来源鉴权仍需独立验证。
