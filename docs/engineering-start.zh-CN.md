# 工程师接入指南

[English](engineering-start.md) · [回到首页](../README.zh-CN.md)

这份指南给负责接入的工程师或 Agent。先确认任务涉及的系统、工作区和负责人，在授权范围内完成配置。
一个任务可以横跨多个仓库。项目配置只约束对应的工作范围。

## 快速上手

macOS 和 Linux 上只需一个静态二进制文件。无需账号或数据库，常驻服务须另行启用。也可从 [Orca 侧栏](../orca/README.zh-CN.md)安装，切换 Agent 时沿用同一位工程师的任务和证据。

安装前，先告知负责人会接入哪些工具、修改哪些配置。安装脚本默认接入检测到的 Agent 工具。如需限定范围，请先看下方的安装选项。

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

<details>
<summary>安装选项、源码构建与 Claude Code 插件</summary>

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

Claude Code 也可以把它装成插件，插件自带 hook 和 skill。插件不带二进制文件：先跑安装脚本，
带上 `--no-integrate`，免得 Claude Code 被接入两次。

```text
/plugin install harness --marketplace Danceiny/harness
```

</details>

安装时会统计各工具保留的历史会话。经本人同意后，Agent 可用 `harness session import` 导入，供[查找和续接](sessions.zh-CN.md)。

## 接入项目并核对交接

如果只是想看演示，在本仓库根目录运行 `sh orca/handoff.sh --try`，即可在临时目录重放付款案例。缺少 CLI 时会临时下载并校验演示版，无需模型或账号。

首次接入时，Agent 先检查现有配置。在负责人同意后，核对自动识别的验证命令和 `.harness/project.toml`，再提交配置。

```sh
cd 你的仓库
harness init                      # 自动识别验证命令（make verify、npm test、cargo test……）
git add .harness && git commit -m "adopt harness"
```

重启 Agent 应用，开两个会话试一次交接。

1. 告诉它「找一个缺少测试的边界条件。用 Harness 建任务，先给我任务编号和验收标准，暂时别改代码。」
2. 用同一工程师身份在同一工作目录另开会话，不贴聊天记录，直接问「我上次留下了什么任务？怎样才算做完？」
3. 让 Agent 用 `harness brief` 核对编号和验收标准。没有任务时，先查第一次会话的工具记录里有没有建任务，再运行 `harness doctor`。

## 付款案例回放

同一笔订单，重试测试通过还不够。还要单独核对幂等性。第一次扣款成功但响应超时，再发一次请求，账上究竟有几笔？

以下为示例对话，假定仓库已接入、停止钩子已启用。Agent 应将 `make test-retry` 换成项目实际的验证命令。

```text
你      给支付客户端加重试。3 小时内要。
        同一笔订单不能扣两次。
agent   harness task new "Add retry to the payment client" --due 3h \
            --dod "The same order is not charged twice" \
            --check "Retry tests pass :: make test-retry"
        ……干活……
agent   （试图停下来）
harness Do not stop here. Task T-…-add-retry is not done — due in 2h10m [sprint].
        - D2 Retry tests pass — exit 1 — `make test-retry` … FAILED test_backoff
agent   ……修复、提交、推送……
agent   harness done --summary "Payment client retries three times; one order, one charge"
harness DONE T-…-add-retry @4c7c19e374a1 — Payment client retries three times; one order, one charge
          evidence: E-20260301-9d8892
```

Agent 如何核对记录

| 审查问题 | Agent 运行的命令 |
|---|---|
| 还有什么未完成，或谁在等我拍板？ | `harness brief` |
| 哪些验收条件还没过？ | `harness dod check` |
| 具体跑了什么命令，对应哪个提交？ | `harness evidence show E-20260301-9d8892`（换成实际输出的编号） |

另一个例子展示了授权边界。强推受保护分支会改写他人依赖的历史。命令被拦下后，Agent 说明影响和回退方案，只有人能决定是否批准。

```text
agent   git push --force origin main
harness Not run: this cannot be undone — force-pushing a protected branch rewrites history other people build on.
        Request R-20260301-a1b2c3 (scenario data-loss, scope protected-branch:main) is on a red line.
agent   harness auth plan R-20260301-a1b2c3 --impact "two commits leave main" --rollback "push 4f1c2aa back"
你      approve R-20260301-a1b2c3 main
```

查看[命令手册](cli.zh-CN.md)和[授权规则](authorization.zh-CN.md)。

## 更新与卸载

发行版在后台[自动升级](updates.zh-CN.md)，校验下载文件并展示更新摘要。用 `harness self rollback` 可退回上一版。0.2.7 及更早的版本需重新运行安装脚本。

**卸载需要本人操作。** 先用 `harness uninstall --dry-run` 核对路径。**默认执行 `harness uninstall` 会删除当前机器目录下所有工程师的数据**，包括任务、授权、证据和记忆。重装请用 `harness uninstall --keep-data`。旧入口 `~/.local/share/harness/install.sh --uninstall` 仍保留数据。

两种模式都会移除已安装的命令、归属明确的服务和用户级集成。原地构建产物和已登记项目默认保留。添加 `--projects` 才清理项目中的托管配置，请检查 Git 变更。普通脚本可以用 `--yes` 跳过确认，Agent 仍不能自行卸载。

彻底卸载会先检查资源租约。遇到活跃资源、不安全的路径或未提交的工作，请先处理提示的问题。出错时命令返回非零状态，修复后可以重跑。无关文件会保留。

## 跨团队协作

在同一台机器上，Claude Code 和 Codex 共享[记忆与教训](concepts.zh-CN.md#记忆与教训)。[配对自己的设备](concepts.zh-CN.md#你自己的几台机器)后，可运行 `harness peer serve` 在局域网内同步。与同事协作时，通过[团队网络](team-network.zh-CN.md)收发消息，也可以[跨项目协查](project-relations.zh-CN.md)，请下游团队核对指定版本和环境。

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

同机可用 `harness engineer add` 增加工程师。每位工程师的身份、策略、授权、记忆和教训分别保存。项目可以收紧约束，放宽约束须经本人批准。详见[配置](configuration.zh-CN.md)。

<details>
<summary>更多日常操作</summary>

- `harness board` 按优先级列出任务。用 `harness checkpoint -m "等待客户端负责人确认兼容范围"` 交接。
- `harness prove -- <command>` 为额外的检查保留证据。用 `harness lease add` 登记临时资源，用 `harness gc` 回收。
- `harness delegate --role coder "<instruction>"` 将范围明确的子任务交给指定角色。接手者仍要核实返回的结果。
- 查看[授权策略](authorization.zh-CN.md)，了解重复批准如何变为可撤销的长期授权。发布和付款每次都需要批准。

</details>

## 支持的工具

| 工具 | 级别 | 装了什么 |
|---|---|---|
| Claude Code | enforced | hook（简报、消息入档、授权闸门、停止闸门、压缩、会话记录）、skill、约定；也支持插件安装。能读到 `disableAllHooks: true` 时，`harness doctor` 报告该键 |
| Codex CLI | enforced | 通过 `hooks.json` 安装同一套 hook、skill、约定 |
| ZCode | documented | 七个 hook 事件中的五个（简报、提示、授权闸门、进展、停止；每回合最多拒绝停止三次）、skill、约定。此处没有重跑真实 ZCode 会话。卸载会还原 `hooks.enabled` |
| Qoder · MiniMax Code · 任何读 `AGENTS.md` 的工具 | contract | skill 和约定；由 `harness drive` 从外部维持循环 |
| Gemini CLI · OpenCode · GitHub Copilot · Grok Build · Antigravity CLI · CodeBuddy CLI | experimental | 见 `harness integrate --list`。Gemini、OpenCode、Copilot 与 Antigravity 在借用适配器位于 PATH 时走该路径。Grok Build 与 CodeBuddy 按公开契约写入 hook。这六个都没有在此记录现场闸门，因此都不是 enforced |
| CC Switch 其余工具（Kimi Code、Hermes 等） | contract | 见 `harness integrate --list` 与[能力矩阵](ecosystem-capability-matrix.zh-CN.md)；没有现场闸门实测的不升到 enforced |
| dsh | contract | `AGENTS.md` 与共享 skills 根；上游已有 hook 桥但本仓尚未接线；由 `harness drive` 维持循环 |
| LoopX | bridge | 任务映射为 todo，完成校验绑定该任务的完成标准 |
| OpenViking | bridge | 简报（每次会话开始一次、本地记忆之后、≤500 毫秒）和搜索中的语义召回；往返式真实检查；事实与已关闭任务写回会话。已有替身验证；尚未跑真实服务器 |
| Orca · CC Switch | coexist | 自动接入保留原有 hook 和文件。可单独安装 [Orca 侧栏插件](../orca/README.md)。 |
| Key | channel | 授权请求和卡住的任务直达聊天窗口 |

集成级别如实标明：**enforced** 表示端到端实测通过，**documented** 表示按工具公开的 hook 规范实现，**contract** 表示只有文本约定、没有机械强制。详细验证记录见 [docs/integrations.zh-CN.md](integrations.zh-CN.md)，或运行 `harness integrate --list`。

## 设计约束

- **数据保存在文件里。** 一切可读、可 diff、可用 `git` 或 `rsync` 搬走。
- **默认放行，关键处强制。** 没跑过 `harness init` 的仓库感觉不到 harness；强制只发生在两个要紧时刻——不可撤销的调用之前，和尝试停下来的时候。
- **人的权限 Agent 够不着。** 批准、长期授权、策略编辑、放宽仓库契约，从设计上拒绝在 Agent 进程树内执行。
- **验证要适度。** 迭代时跑窄检查，完整门禁跑一次，代码未变直接复用结果。
- **限制常驻文本的长度。** 每个会话默认加载的内容受字数预算和测试守卫；方法论放在按需加载的手册里，并用 `harness retro --hygiene` 定期排查形式主义门禁与维护税膨胀，防止 harness 自身异化为大公司病。
- **公开验证边界，独立寻找反例。** 集成级别、豁免、跳过项都明确打印，不藏着；结论段拦截含糊打太极，高阶任务（`P7`–`P10` / `2-2`–`4-1`）可强制要求独立反例审查（`harness interrogate`）。

实现与取舍理由：[docs/architecture.zh-CN.md](architecture.zh-CN.md) ·
[docs/principles.zh-CN.md](principles.zh-CN.md) · [docs/design-brief.zh-CN.md](design-brief.zh-CN.md) ·
[examples/](../examples/README.md)。

## 状态与许可

**0.2** —— 工程内核已有 900+ 项测试：单元测试、通过真实二进制回放的录制会话语料、以及将文档里的每条命令、参数和链接与二进制实际命令行对齐的文档测试。每次推送，CI 会在 Linux 上跑完整测试和真实安装脚本（发行版下载、源码构建、卸载）；支持 macOS 和 Linux。不支持 Windows。

威胁模型见 [SECURITY.zh-CN.md](../SECURITY.zh-CN.md)（[English](../SECURITY.md)）：`harness` 约束的是过于积极的 Agent，不是防恶意 Agent 的沙箱。欢迎贡献（[CONTRIBUTING.zh-CN.md](../CONTRIBUTING.zh-CN.md) · [English](../CONTRIBUTING.md)），门禁是 `make verify`。

重要实测用 `harness report --pr` 生成 [Before / After](fundamentals.zh-CN.md#性能结论) 区块——一行一个指标的表格——填入拉取请求正文，并在交接和发布说明中链接该拉取请求。
[更新记录](../CHANGELOG.zh-CN.md)（[English](../CHANGELOG.md)） · 许可证：[MIT](../LICENSE)。

[文档目录](README.zh-CN.md) · [English index](README.md)
