# 工程师接入指南

[English](engineering-start.md) · [回到首页](../README.zh-CN.md)

这份指南给负责接入的工程师或 Agent。先确认任务涉及的系统、工作区和负责人，在授权范围内完成配置。
一个任务可以横跨多个仓库。项目配置只约束对应的工作范围。

## 快速上手

安装脚本会配置检测到的 Agent 工具。如需限定接入范围，请先看下方的安装选项。

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

<details>
<summary>安装选项、源码构建、更新、卸载与 Claude Code 插件</summary>

安装脚本下载并校验适合本机的发行版，把命令链接到 `~/.local/bin/harness`，创建工程师目录，自动接入检测到的 Agent 工具，最后运行 `harness doctor`。支持 Apple Silicon 和 Intel Mac，以及 x86_64 和 arm64 Linux。

如需限制会修改配置的工具，可在安装时指定名单：

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh -s -- \
  --name "Ada" --role "后端工程师" --agents claude,codex
```

有 Rust 工具链（1.85 或更高）的话，也可以从源码构建——从一份检出里（克隆下来的，或你仓库里的 submodule），
或者还是用那条一行命令：

```sh
git clone https://github.com/Danceiny/harness.git && ./harness/install.sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh -s -- --source
```

要更新，再跑一次安装脚本。要卸载，在你自己的终端里跑 `~/.local/share/harness/install.sh --uninstall`：
agent 工具会还原——harness 动过的文件，期间没被别的改动碰过的，逐字节还原——命令和二进制文件删掉；
工程师目录留着。`install.sh --help` 列出全部选项。

Claude Code 也可以把它装成插件，插件自带 hook 和 skill。插件不带二进制文件：先跑安装脚本，
带上 `--no-integrate`，免得 Claude Code 被接入两次。

```text
/plugin install harness --marketplace Danceiny/harness
```

</details>

## 跨团队协作

在任务工作区启动。已有项目可沿用自己的配置，需要指定项目检查时再使用 `harness init`。下面的示例记录一个跨团队决定，尚未向外发送消息。

```sh
harness task new "迁移接口并保持旧客户端可用" --layer cross_org --due 3d \
  --dod "客户端负责人确认兼容范围"
harness ask add --who "客户端负责人" "哪些旧版本还需要支持？"
harness brief
```

`harness ask add` 只创建草稿。确认接收人和权限后再发送。工作区内的仓库按任务基线分别列出状态。核对每个结果的来源和提交，特别是多个仓库使用相同命令时。跨系统行为需要单独约定验收条件。

## 架构

### 今天能跑起来的部分

| 协作边界 | 谁负责什么 | 进一步了解 |
| --- | --- | --- |
| Agent 与 CLI | hook 提供上下文，并能在支持的工具中执行检查。工具没有停止钩子时，可用 `harness drive` 驱动循环。 | [集成级别](integrations.zh-CN.md) |
| 项目与工程师 | 仓库定义验证方式，工程师的策略决定权限。项目无法给自己增加权限。 | [授权](authorization.zh-CN.md) |
| 任务与证据 | 命令留下退出码、输出和提交。人工判断要有依据，豁免要说明原因。 | [完成标准](concepts.zh-CN.md) |
| 当前会话与下一次会话 | `harness checkpoint` 记录决定和下一步，`harness brief` 列出未完成项和待答复的请求。 | [配置](configuration.zh-CN.md) |

仓库中可以保存 `.harness/project.toml`。默认情况下，任务、交接记录、证据和授权保存在 `~/.harness/engineers/<name>/` 下。可用 `HARNESS_HOME` 指定机器主目录。只克隆代码不会带走这些记录。详见[实现架构](architecture.zh-CN.md)和[存储路径源码](../rust/src/paths.rs)。

<details>
<summary>更多日常操作</summary>

- `harness board` 按优先级列出任务。用 `harness checkpoint -m "等待客户端负责人确认兼容范围"` 交接。
- `harness prove -- <command>` 为额外的检查保留证据。用 `harness lease add` 登记临时资源，用 `harness gc` 回收。
- `harness delegate --role coder "<instruction>"` 将范围明确的子任务交给指定角色。接手者仍要核实返回的结果。
- 查看[授权策略](authorization.zh-CN.md)，了解重复批准如何变为可撤销的长期授权。发布、付款等有后果的操作需要格外留意。

</details>

## 支持的工具

| 工具 | 级别 | 装了什么 |
|---|---|---|
| Claude Code | enforced | hook（简报、消息入档、授权闸门、停止闸门、压缩、会话记录）、skill、约定；也可作为插件安装 |
| Codex CLI | documented | 通过 `hooks.json` 装同一套 hook、skill、约定 |
| ZCode | documented | 七个 hook 事件中的五个、skill、约定。本页没有重跑真实 ZCode 会话。先前的卸载把 `hooks.enabled` 留在 true |
| Qoder · MiniMax Code · 任何读 `AGENTS.md` 的工具 | contract | skill 和约定；由 `harness drive` 驱动循环 |
| Gemini CLI · OpenCode · GitHub Copilot · Grok Build · Antigravity CLI · CodeBuddy CLI | experimental | 出现在 `harness integrate --list`；详见[能力矩阵](ecosystem-capability-matrix.zh-CN.md)。没有现场闸门记录的，不升到 enforced |
| CC Switch 其余工具（Kimi Code、Hermes 等） | contract | 出现在 `harness integrate --list`；详见 [能力矩阵](ecosystem-capability-matrix.zh-CN.md)。没有现场闸门记录的，不升到 enforced |
| dsh | contract | `AGENTS.md` 与共享 skills 根；上游已有 Claude/Codex hook 桥，本仓库尚未接线；由 `harness drive` 驱动循环 |
| LoopX | bridge | 任务变成一条 todo，其完成校验就是该任务的完成标准 |
| OpenViking | bridge | 简报和搜索里的语义召回；事实和已关闭任务作为会话写入 |
| Orca · CC Switch | coexist | 不需要安装；它们的 hook 和文件原样不动 |
| Key | channel | 授权请求和卡住的任务送到你的聊天里 |

级别是明说的，不靠暗示：*enforced* 表示端到端实际跑过；*documented* 表示按该工具公开的约定实现；
*contract* 表示只有说明，没有任何强制。验证了什么、怎么验证的，写在 [docs/integrations.md](integrations.zh-CN.md)。
`harness integrate --list` 显示你机器上的情况。
