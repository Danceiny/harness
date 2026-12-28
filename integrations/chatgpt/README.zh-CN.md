# ChatGPT 桌面版的 Harness 插件

[English](README.md)

切换智能体时，无需复制对话记录。先问“当前任务还有哪些地方缺少证据？”，再说“留下交接记录，写明下一步要检查什么。”在另一个会话里问“我们之前做了什么决定？”

## 选择一个可信的本地仓库

需要 macOS 或 Linux，PATH 中能找到 Python 3.9 或更高版本，并且默认位置已安装完整版 [Harness CLI](https://github.com/Danceiny/harness/releases/tag/v0.2.6)。插件不会下载或运行安装程序。
进入要共享的仓库根目录，按需初始化 Harness，然后选定该仓库。

```sh
harness init
mkdir -p "$HOME/.config/harness-mcp"
pwd -P > "$HOME/.config/harness-mcp/project"
harness brief
```

如果没有进行中的任务，请先用 CLI 创建任务，再打开插件。选定项目后，重启客户端。删除上述 project 文件即可停用访问。
使用其他 MCP 客户端时，请通过 stdio 通信，以 `-I` 参数和 server.py 的绝对路径启动 Python。

## 数据和权限

服务器以你的操作系统用户身份在本机运行。工具可以读取当前任务、验收条件、近期证据摘要和交接记录，也可以向当前任务追加检查点。
调用工具的 AI 客户端会收到工具返回的结果，其中可能包含项目私密内容。请只选择你有权共享的项目。
适配器不提供网络服务，也不收集遥测数据。它不开放 shell 命令执行、任意路径访问、审批或结束任务的能力。
请通过 CLI 切换任务或管理授权。每个操作系统用户只能选定一个本地仓库。

测试套件使用 MCP SDK，支持的版本范围为 >=1.21.1,<2（CI 固定为 1.30.0）。已验证的版本、限制和手动检查步骤见[测试指南](TESTING.zh-CN.md)。
