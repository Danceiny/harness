# 可选的本地计划适配器

[English](README.md)

此示例使用 Python 3.9 以上版本的标准库，遵循 [Chat Completions 响应格式](https://developers.openai.com/api/reference/resources/chat)。需要两个实际不同的本地模型，支持 JSON 对象输出，服务须返回真实模型编号和唯一的调用编号。每次请求独立，不带工具和历史对话。请确认服务不会转发请求、把两个编号映射到同一模型或保留敏感输入。适配器无法审计服务端，也无法阻止文件所有者改写记录。

## 私有安装

在支持 `env -S` 的 Unix 系统中，从示例目录执行安装。选择仓库以外的新目录，替换模型编号和端口。请求只发到 `127.0.0.1` 指定端口的 `/v1/chat/completions`，不使用代理、重定向、接口密钥或备用服务。

```sh
umask 077
dir="$HOME/.local/plan-adapter"
mkdir -p -m 700 "$dir"
install -m 700 adapter.py "$dir/adapter"
printf '%s\n' '{"writer-v1":8001,"judge-v1":8002}' > "$dir/servers.json"
```

按[计划配置](../../docs/planning.zh-CN.md)填写安装后可执行文件的**完整绝对路径**。目录权限为 0700，服务配置权限为 0600。

## 起草和复核

将 `task` 设为完整任务编号。准备脱敏后的 `brief.txt`，最多 64 KiB。先确认模型调用权限，再在任务检出目录下分步执行，出错即停。

```sh
draft="$dir/$(printf %s "$task" | shasum -a 256 | cut -d' ' -f1).md"
"$dir/adapter" draft "$task" writer-v1 < brief.txt
harness prove --task "$task" -- "$dir/adapter" author "$task" writer-v1
```

将返回的证据编号赋给 `author`。修订时把 `new` 换为读取时的版本，并补上对应的 `--requirements` 值。

```sh
harness plan save --task "$task" --base new --stdin --author-evidence "$author" < "$draft"
harness plan show --task "$task" --json
```

涉及例外时，保存时带上[盲读题](../../docs/planning.zh-CN.md#看读者是否真的读懂了)。首轮只发送题目。程序单独核对逐题判断和引文，保留第二轮投票。

将保存后的版本赋给 `rev`。在发送给复核模型前，核对任务目标、验收标准和决定摘要，移除敏感内容。

```sh
harness plan review --task "$task" --rev "$rev"
harness plan check --task "$task" --json
```

每个任务只保留最近一次成功起草的响应。私有文件放在适配器旁，按任务编号的 SHA-256 命名。起草证据使用服务返回的调用编号标识会话和运行，按 Markdown 原始字节计算摘要。改稿后重新起草。按本地保留规则清理临时副本和起草记录。

服务不可用、实际模型不符或输出格式错误时不能通过。连接失败或超时返回 75，供复核命令按规则重试。在示例目录运行 `python3 -B -m unittest -q test_adapter.py` 验证离线模拟响应。该结果不能证明真实模型的表现。
