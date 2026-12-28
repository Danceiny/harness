# 异步追问

[English](followup-worker.md)

宿主自动触发的刷新先单独落盘。后台执行器合入收件箱时最多等锁 10 秒。未合入的请求会保留，已接入会话启动钩子的宿主会在下次启动会话时重试。需要离线期间恢复时请配置下文的系统调度。

每次请求关联原会话中的一条观测。使用不含正文的问题编号。同一宿主、会话和问题下，修订号按数据源顺序递增。同一修订号换用另一个来源会报错，重复提交相同请求则会返回原投递编号。

## 本地试用

构建完成后在仓库根目录运行以下命令。可选示例仅使用 Node.js 标准库，使用独立临时目录，不安装定时器，不联系聊天服务。

```sh
repo=$PWD
binary="$repo/target/debug/harness"
(
  scratch=$(mktemp -d)
  unset HARNESS_PROJECT HARNESS_SESSION
  export HARNESS_HOME="$scratch/home" HARNESS_ENGINEER=""
  mkdir "$scratch/project" && cd "$scratch/project" || exit 1
  "$binary" init --id demo --name Demo || exit 1
  d="$HARNESS_HOME/engineers/default/projects/demo/followup"
  mkdir -p "$d"
  cp "$repo/examples/followup-local.cjs" "$d/adapter"
  chmod 700 "$d/adapter"
  echo '[{"host":"local","session":"A","question":"q","revision":1,"source":"check","allow":true,"major":false,"text":"Two blockers remain."}]' > "$d/observations.json"
  echo '{"op":"worker.enqueue","host":"local","session":"A","question":"q","revision":1,"source":"check"}' | "$binary" followup request
  "$binary" followup tick
  "$d/adapter" --read B
  "$d/adapter" --read A
  echo '{"op":"worker.inbox","host":"local","session":"A","question":"q"}' | "$binary" followup request
)
```

有适配器时，入队操作会启动独立进程。若该进程仍在处理请求，请在其完成后重新执行读取命令。只有会话 A 应看到消息。30 秒后的下一轮处理会查询回执。示例仅记录本地终端输出，无法证明消息已送达第三方聊天窗口。观测内容按版本保留，读取前将 allow 改成 false 可阻止展示。

## 适配器协议

在当前工程师的私有目录 `projects/<project-id>/followup` 安装名为 `adapter` 的可信可执行文件。执行器直接启动该文件，工作目录为该私有目录，超时为 15 秒。请求无法指定程序。适配器从环境变量 `HARNESS_FOLLOWUP` 读取 JSON，向标准输出写一个 JSON 对象。输入包含 action、id、host、session、question、source、revision、major 和 changes。id 是幂等键。所有标识都按不可信数据处理，切勿作为命令执行。来源和接收方均须与经核实的身份绑定。

| 动作 | 预期响应 |
|---|---|
| verify | 按 ID 保存有权读取的观测，返回 `{"status":"verified","major":false}`。重大事件将 major 设为 true。 |
| deliver | 再次检查权限，按 ID 向原会话投递。status 返回 accepted 或 shown。只有确定未提交时才能返回 offline。 |
| receipt | 按原 ID 查询回执，不重新发送。确认已显示时返回 shown，仅接收时返回 accepted，确定未提交时返回 absent。 |

撤权后返回 `{"status":"denied"}`。无法确认权限时禁止发送。投递状态未知时，等待适配器核对回执。队列已接收不能证明用户已看到消息。

私有发件箱保留引用和投递状态。待发的普通观测按来源修订号合并，changes 表示包含的观测数量。重大事件保留独立投递编号。领取有效期为 60 秒，网络请求在锁外执行。适配器重启后仍须按 ID 去重。

宿主在展示前也要合并已接收但尚未显示的普通更新。重新核对权限后，同一宿主、会话和问题仅展示最新修订，并累加各条待显示消息代表的观测数量。被合并的消息返回 `merged`，实际显示的消息才返回 `shown`。延迟到达的旧版本不得覆盖已经显示的新版本。重大事件独立显示。示例假定每个会话同时只有一个终端读取。运行 `node --test examples/followup-local.test.cjs` 可验证这一行为。

## 恢复

在项目目录向 `harness followup request` 传入 `{"op":"worker.schedule"}`。返回内容包括 label、launchd plist、systemd 用户服务和定时器。系统加载 plist 或启用对应定时器后才可在登录后自动恢复。生成配置不会修改系统。确保项目与二进制路径稳定，调度器环境能找到适配器依赖。未部署调度器时，每次运行 `harness followup tick` 最多处理 64 个到期动作。缺少适配器时工作保留待办。各宿主的实际调度和聊天送达情况需单独验证。
