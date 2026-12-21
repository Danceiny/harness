# harness

**给我一个想法。我帮你把它做出来，找到客户，卖出去，再一起把它做得更好。**

[English](README.md) · [快速上手](#快速上手) · [架构](#架构) · [支持的工具](#支持的工具) · [文档](docs/README.md) · [路线图](https://github.com/Danceiny/harness/issues/14)

**你究竟能放心地把多少工作交出去？** 你可以买更多 Token，让更多 Agent 通宵工作。第二天早上，留给你验收的时间却没有变多。

今天的 `harness` 是配合编程 Agent 使用的命令行工具。你可以为任务写下验收条件，查看每项检查在哪个提交上运行、结果如何，并把尚待决定的事留给下一位接手者。一个二进制文件就能在 macOS 或 Linux 上运行，记录保存在你掌握的普通文件里。

我们希望**让一个想法成长为一家能持续改进自己的企业**。从研发做起，是因为我们可以拿出具体的失败用例、遗漏的需求和人工纠正记录，检验团队下次能否做得更好。

## 下午六点，按谁的时间算？

假设你经营一家酒店预订公司。昨晚，Agent 改好了退款逻辑，测试全部通过，客服也拿到了操作说明。你只问了一句。

> “下午六点前可免费取消。”这个六点，按哪儿的时间算？

代码和测试都用服务器时间。客人收到的确认单上写的却是酒店当地时间。再请一个 Agent 来读同一份代码，它也可能得出相同的结论。

拿东京一家酒店试两笔取消就能看出问题。当地时间 17:59 和 18:01，分别是 UTC 08:59 和 09:01。如果服务器按 UTC 18:00 截止，两笔都会免费放行。把确认单上的承诺写成测试，第二笔就会报错。

那 **18:00 整**呢？如果条款没写清，负责人需要看到原文、受影响的订单和两种处理方式的后果。这个决定值得花时间，昨晚的聊天记录却未必值得从头读一遍。

**花 Token，省下人的注意力。** 一份好的交接记录能说清哪些事已经核实、证据在哪里、还剩哪个问题需要你拍板。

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

在你信任的 Git 仓库里执行以下命令。已初始化的仓库可跳过 `harness init`。验证前先检查 `.harness/project.toml` 里的验证命令。以酒店取消政策为例，创建一项任务。

```sh
harness init
harness task new "按酒店当地时间显示免费取消期限" --due 3h \
  --dod "政策负责人确认截止时刻是否包含六点整"
harness brief
```

让编程 Agent 实现改动，把上面两个边界用例加入项目测试。接着查看结果。

```sh
harness verify
harness dod check --no-run
```

**项目测试通过了，任务仍可能没有完成。** 看看输出里的验证证据编号，再找单独列出的验收项 `D1`。只要还有未完成项，第二条命令就返回退出码 2。交接记录等其他检查也可能需要处理。

把实际编号代入 `harness evidence show <id>` 查看那次运行。负责人作出决定后，记下结论和依据。`harness done` 会在关闭任务前检查所有完成条件。如何附上证据、更新交接记录或说明豁免原因，见[命令手册](docs/cli.md)。

## 架构

### 今天能跑起来的部分

| 协作边界 | 谁负责什么 | 进一步了解 |
| --- | --- | --- |
| Agent 与 CLI | hook 提供上下文，并能在支持的工具中执行检查。工具没有停止钩子时，可用 `harness drive` 驱动循环。 | [集成级别](docs/integrations.md) |
| 项目与工程师 | 仓库定义验证方式，工程师的策略决定权限。项目无法给自己增加权限。 | [授权](docs/authorization.md) |
| 任务与证据 | 命令留下退出码、输出和提交。人工判断要有依据，豁免要说明原因。 | [完成标准](docs/concepts.md) |
| 当前会话与下一次会话 | `harness checkpoint` 记录决定和下一步，`harness brief` 列出未完成项和待答复的请求。 | [配置](docs/configuration.md) |

仓库中可以保存 `.harness/project.toml`。默认情况下，任务、交接记录、证据和授权保存在 `~/.harness/engineers/<name>/` 下。可用 `HARNESS_HOME` 指定机器主目录。只克隆代码不会带走这些记录。详见[实现架构](docs/architecture.md)和[存储路径源码](rust/src/paths.rs)。

<details>
<summary>更多日常操作</summary>

- `harness board` 按优先级列出任务。用 `harness checkpoint -m "已补两个边界用例，等待六点整的政策决定"` 交接。
- `harness prove -- <command>` 为额外的检查保留证据。用 `harness lease add` 登记临时资源，用 `harness gc` 回收。
- `harness delegate --role coder "<instruction>"` 将范围明确的子任务交给指定角色。接手者仍要核实返回的结果。
- 查看[授权策略](docs/authorization.md)，了解重复批准如何变为可撤销的长期授权。发布、付款等有后果的操作需要格外留意。

</details>

### 我们想建成怎样的组织

创始人确定目标、预算和权限边界。**Seller** 找出值得解决的问题，带回客户实际使用的证据。**Builder** 把这些发现变成可以验收的改动。**RSI（递归自我改进）** 研究双方的工作方法，检验下一轮能否做得更好。

```mermaid
flowchart TD
    F["Founder · 目标与预算"] --> S["Seller · 寻找客户与销售"]
    F --> B["Builder · 研发与验证"]
    S -->|客户问题| B
    B -->|可用的演示| S
    S -->|使用与付费| R["RSI · 验证改进方法"]
    B -->|失败与纠正| R
    R -.->|测试新定位| S
    R -.->|回放新检查| B
```

[组织设计](docs/org.md)决定谁负责、谁授权、接手者能继承什么。[生态接入](docs/integrations-landscape.md)让执行工具可以替换。上游升级解决了问题，我们就该拿自己的任务复验，能删掉的重复实现就删掉。这套组织设计暂称 **org**，命令行仍叫 `harness`。

## 客户可能只需要一个链接

假设我们准备向酒店推销自动退款功能。前台打开三个后台，花十分钟才找到客人下单时收到的条款。找到以后，做决定只用了十秒。

第一版产品也许只需要在退款按钮旁边，放一个通往原始确认单的链接。

这就是为什么 **Seller 要在研发立项之前参与决策**。从发现问题到客户续费，每一步都有可能改变下一步的工作。

| Seller 的职责 | 能改变决策的证据 |
| --- | --- |
| 客户研究 | 看前台处理一笔争议，再问经理，查资料花掉的时间由谁买单。 |
| 市场教育 | 给酒店一套办法，分开计算查资料和做决定的时间。即使不用我们的产品，读者也能自己算这笔账。 |
| 定位 | “更快找到原始条款”可以当场计时。“减少退款纠纷”需要持续跟踪。 |
| 讲故事 | 用同一笔订单演示改动前后的差异，让读者从更新日志就能找到复现方法。 |
| 触达 | 选定一类客户，通过两个渠道演示，保留当时的说法、版本和来源。 |
| 转化 | 把首次处理真实订单、再次使用、付费试点和续约分开记录。 |

我们先拿自己做实验。有人在 GitHub 看懂了演示，却装不上 CLI，就该改安装流程。有人装完、做完第一项任务却再没回来，就该重新了解他的需求。只改首页标题，很难分清这两种情况。

[第一项试用指标](https://github.com/Danceiny/harness/issues/37)想回答，开始试用的人里，有多少在七天内完成了第一项真实工作？[下一轮实验](https://github.com/Danceiny/harness/issues/38)要看这些证据有没有真正改变研发排期。这些指标仍在设计中，CLI 不会自动替我们收集这些试用数据。

## 谁来检查验收规则？

花掉一年的 Token，换了模型，公司还能留下什么？对那家酒店来说，可能是两个边界用例、一条关于六点整的决定，以及适用的政策版本。隔壁酒店完全可以有不同的答案。

1. **留下漏检和误报。** 保存一笔处理错的订单，再留一笔本来就该放行的订单。
2. **一次只改一处。** 用 `harness evolve replay` 在历史证据上回放候选检查。[RSI 适配器](docs/rsi-adapter.md)也能接收外部研究工具提出的改动。
3. **独立复验。** 留一批提案者没见过的案例，检查新规则能否发现错误，又不会让正常订单频繁转人工。[独立复验](https://github.com/Danceiny/harness/issues/21)列在研发路线图中。
4. **保留、修改或撤销。** 政策更新后，昨天的正确检查可能会失效。留下当初的理由和回退办法。

Seller 也需要这样的研究。记下哪个承诺打动了哪一类客户，再换一批人验证。如果一句话带来了更多点击，完成首次真实任务的人却变少了，就值得重新审视这句承诺。

**每小时人类注意力能换来多少经得起复查的交付？** 我们只比较难度相近的工作。 阅读、纠正和事后返工都要算。也要同时跟踪漏检、误报、必要审批和总成本。打扰少了，也可能只是系统漏看了问题。

[首轮研究预算](https://github.com/Danceiny/harness/issues/14)把一半 Token 投给改进自己的工作方法。下一组人能否用更少的监督复现好结果，决定了这笔投入值不值。参阅[成本模型](docs/economics.md)和[第一次回放实验](https://github.com/Danceiny/harness/issues/15)。

## 支持的工具

| 工具 | 级别 | 装了什么 |
|---|---|---|
| Claude Code | enforced | hook（简报、消息入档、授权闸门、停止闸门、压缩、会话记录）、skill、约定；也可作为插件安装 |
| Codex CLI | documented | 通过 `hooks.json` 装同一套 hook、skill、约定 |
| ZCode · Qoder · MiniMax Code · 任何读 `AGENTS.md` 的工具 | contract | skill 和约定；由 `harness drive` 驱动循环 |
| CC Switch 其余工具（Grok Build、Kimi Code、Hermes 等） | contract 或 experimental | 出现在 `harness integrate --list`；详见 [能力矩阵](docs/ecosystem-capability-matrix.md)。没有现场闸门记录的，不升到 enforced |
| dsh | contract | `AGENTS.md` 与共享 skills 根；上游已有 Claude/Codex hook 桥，本仓库尚未接线；由 `harness drive` 驱动循环 |
| LoopX | bridge | 任务变成一条 todo，其完成校验就是该任务的完成标准 |
| OpenViking | bridge | 简报和搜索里的语义召回；事实和已关闭任务作为会话写入 |
| Orca · CC Switch | coexist | 不需要安装；它们的 hook 和文件原样不动 |
| Key | channel | 授权请求和卡住的任务送到你的聊天里 |

级别是明说的，不靠暗示：*enforced* 表示端到端实际跑过；*documented* 表示按该工具公开的约定实现；
*contract* 表示只有说明，没有任何强制。验证了什么、怎么验证的，写在 [docs/integrations.md](docs/integrations.md)。
`harness integrate --list` 显示你机器上的情况。

## 参与实验

**上一次 Agent 说“做完了”，你却忍不住再查一遍时，你回头找的是什么？**
欢迎[分享一个隐去敏感信息的例子](https://github.com/Danceiny/harness/discussions)，或[提交 Issue](https://github.com/Danceiny/harness/issues)。

[示例](examples/README.md) · [贡献指南](CONTRIBUTING.md) · [更新记录](CHANGELOG.md) · [安全说明](SECURITY.md) · [MIT 许可](LICENSE)

提交改动前请运行 `make verify`。CLI 能约束过于冒进的 Agent，但无法提供隔离恶意代码的沙箱。
