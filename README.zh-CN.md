# harness

**一个把活干完的工程师 —— 任何仓库，任何 coding agent。**

[English](README.md) · [文档](docs/README.md) · [经济学](docs/economics.md) · [更新记录](CHANGELOG.md)

Coding agent 能力很强，但不可靠的地方总是那几样：干到一半就停（“接下来我会……”）；嘴上说完成而不是拿证据证明；
要么事事请示，要么什么都不问；换个会话就断片；一小时的修复和一周的项目用同一种干法。

harness 是补上这些缺口的那一层，不挑 agent。装到一台机器上，这台机器就有了一位有名有姓的工程师：
每个任务它一直负责到**机器可判定的完成标准（Definition of Done）**通过为止；每次验证都**留证据**；
**只在不可撤销的事情上问你**；**看着钟**干活；并留下一份任何 agent、任何模型、任何机器都能接手的**交接文档**。

- 一个很小的命令行 `harness`。Python 3.9+，只用标准库。没有常驻进程，没有服务，不需要账号。
- 状态全是普通文件：你可以读、改、提交、搬走。
- 与模型无关、与 agent 工具无关。工具有 hook 就用 hook，没有就由 harness 在外面驱动循环。

## 它改变了什么

| 没有它 | 有 harness |
|---|---|
| “完成了”只是一句话 | 完成是 `harness done`：每条验收项都在这个提交上通过，并带证据编号 |
| agent 停下来等人推一把 | 任务还有未完成项时，stop hook 拒绝结束这一轮 |
| 要么不停弹授权，要么完全不管 | 能撤销的直接做；不可撤销的按场景问你，同一件事连续批准三次后自动放行 |
| 重启或上下文压缩后全忘了 | 每个任务一份交接文档，随代码提交，引用全部用工作区相对路径 |
| 旗舰模型包办一切 | 旗舰模型负责想；便宜的快模型按工单做有边界的活 |
| 你说过的话被刷走了 | 每条消息都入档并必须归类：新任务、需求变更、决定、反馈 |
| 一小时和一周用同一种干法 | 时间模式决定并行度、验证深度、等授权等多久 |
| 测试记录消失，临时数据越堆越多 | 每次验证至少保留 90 天；任务启动的东西要登记、要归还 |

## 安装

```sh
curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh
```

或者从一份检出里安装（克隆下来的，或你仓库里的 submodule）：

```sh
git clone https://github.com/Danceiny/harness.git && ./harness/install.sh --name "Ada" --role "后端工程师"
```

安装脚本把代码放到 `~/.local/share/harness`，把命令链接到 `~/.local/bin/harness`，创建这台机器上的工程师，
接入它找到的 agent 工具，最后跑一遍 `harness doctor`。`install.sh --uninstall`（或
`~/.local/share/harness/install.sh --uninstall`）把 harness 从 agent 工具里撤出来——动过的文件都还原，期间没被别的改动碰过的，
逐字节还原——并删掉它装的 `harness` 命令；工程师目录和代码留着。只需要 `git` 和 Python 3.9 以上。

下载的压缩包也能装：解压后运行里面的 `install.sh`。这样装的那份没有 git 历史可拉，要更新就解压一份新的再运行它的
`install.sh`（或者跑上面那条一行安装命令，它会换成一份克隆）。

Claude Code 也可以把它装成插件，插件自带 hook 和 skill（`harness` 命令仍需在 `PATH` 上，所以先用
`--no-integrate` 跑一次安装脚本）：

```text
/plugin install harness --marketplace Danceiny/harness
```

## 一分钟上手

```sh
cd 你的仓库
harness init                      # 自动找到你的验证命令（make verify、npm test、cargo test……）
git add .harness && git commit -m "adopt harness"
```

然后在这个仓库里启动你的 coding agent，把活交给它。接下来发生的事由 harness 保证：

```text
你       给支付客户端加重试。3 小时内要。
agent   harness task new "Add retry to the payment client" --due 3h \
            --dod "Idempotency reviewed" --check "Retry tests pass :: make test-retry"
        ……干活……
agent   （想停下来）
harness Do not stop here. Task T-…-add-retry is not done — due in 2h10m [sprint].
        - D2 Retry tests pass — exit 1 — `make test-retry` … FAILED test_backoff
agent   ……修好、提交、推送……
agent   harness done --summary "Payment client retries three times, idempotently"
harness DONE T-…-add-retry @4c7c19e374a1 — Payment client retries three times, idempotently
          evidence: E-20260301-9d8892
```

如果 agent 要做不可撤销的事，会被拦下来，然后问你：

```text
agent   git push --force origin main
harness Not run: this cannot be undone — force-pushing a protected branch rewrites history other people build on.
        Request R-20260301-a1b2c3 (scenario data-loss, scope protected-branch:main) is waiting for the human.
你       approve R-20260301-a1b2c3
```

## 组成部分

**完成标准（Definition of Done）。** 每个任务都带通用项（写明验收、消息已归类、交接文档是新的、验证通过、
已提交、已推送、没有遗留进程和临时文件），再加任务自己的验收项——创建任务时定义，范围变了就改。
每一项由命令、带证据的声明、或写明理由的豁免来判定，绝不靠“我觉得好了”。
通过的命令在代码没变时不会重跑，所以随时检查的成本很低。→ [docs/concepts.md](docs/concepts.md)

**授权。** 只问一个问题：*这一步能撤销吗？* 能，就做。不能，它就属于某个场景——
`money`（动真钱）、`external-message`（消息发给真人）、`data-loss`（删数据或改写历史）、`exposure`（暴露数据或凭据）、
`publish`（发布后收不回）、`owner-decision`（该由负责人拍板）——需要你点头。你在对话里或终端里回答，agent 不能替你回答，
它自己造一个终端也不行。同一个项目里同一件事——同一条命令；对消息来说是同一个收件人——连续批准三次，
就成为可撤回的长期授权；“同一件事”放多宽，每条规则由你定。场景、阈值、识别规则都在一个文件里调整。
→ [docs/authorization.md](docs/authorization.md)

**时钟。** 每个任务有截止时间，剩余时间决定模式——blitz（≤1 小时）、sprint（≤4 小时）、standard（≤24 小时）、
deep（更长）——模式告诉 agent 并行开多少、验证做多深、等授权等多久后改走可撤销的路。
你发的每条消息都附带当前时间，所以 agent 始终知道过去了多久。

**交接文档。** `harness checkpoint -m "…"` 把状态、决定、下一步写进任务的交接文档。
它在 `.harness/tasks/<id>/` 里随代码提交，所以换会话、换模型、换 agent 工具、换机器都不需要重新交代。

**模型分层。** 角色对应层级，层级对应任意 agent CLI 和模型，全部在配置里。
`harness delegate --role coder "<指令>"` 把一件有边界的活以工单形式交给快模型，返回内容留作证据——
那是待核实的说法，不是证明。`harness drive` 把无头运行的 agent 按在任务上直到完成，用于没有 stop hook 的工具。

**前台。** 你只在一个会话里说话，背后是许多任务。你的每条消息都入档并归类——新活变成任务，
改主意就改任务定义，反馈变成记忆——`harness board` 按优先级（紧急 × 重要）列出所有未完成的任务。
任务只有你发话才能放下：agent 不能靠暂停或取消从任务里脱身。

**证据与环境。** `harness verify` 和 `harness prove -- <命令>` 记录命令、退出码、完整输出和提交。
`harness x <操作>` 以同样方式运行你们组织的运维操作，并受授权约束。
`harness lease add` 登记任务启动的东西，`harness gc` 负责停掉和清理。

**记忆。** 事实、反馈、指引跨会话保留（`harness memory add`）。犯的错记成教训；
第二次再犯，它就变成每个任务都必须通过的检查（`harness lesson promote`）。

**方法论。** 十五份一页纸的手册——优先级、业务架构与技术架构、调用链、时间线与根因、测试、编码、长期主义等——
用 `harness playbook` 按需加载。→ [docs/methodology.md](docs/methodology.md)

全部命令和常用做法见 [docs/cli.md](docs/cli.md)；可直接拷贝的配置见 [examples/](examples/README.md)。

## 支持的工具

| 工具 | 级别 | 装了什么 |
|---|---|---|
| Claude Code | enforced | hook（简报、消息入档、授权闸门、停止闸门、压缩、会话记录）、skill、约定；也可作为插件安装 |
| Codex CLI | documented | 通过 `hooks.json` 装同一套 hook、skill、约定 |
| ZCode · Qoder · MiniMax Code · dsh · 任何读 `AGENTS.md` 的工具 | contract | skill 和约定；由 `harness drive` 驱动循环 |
| LoopX | bridge | 任务变成一条 todo，其完成校验就是该任务的完成标准 |
| OpenViking | bridge | 简报和搜索里的语义召回；事实和已关闭任务作为会话写入 |
| Orca · CC Switch | coexist | 不需要安装；它们的 hook 和文件原样不动 |
| Key | channel | 授权请求和卡住的任务送到你的聊天里 |

级别是明说的，不靠暗示：*enforced* 表示端到端实际跑过；*documented* 表示按该工具公开的约定实现；
*contract* 表示只有说明，没有任何强制。验证了什么、怎么验证的，写在 [docs/integrations.md](docs/integrations.md)。
`harness integrate --list` 显示你机器上的情况。

## 一个目录就是一位工程师

工程师就是一个目录（默认 `~/.harness`）：身份、策略、长期授权、记忆、教训、证据。
在两台服务器上各装一次，就是两位工程师，各有自己的角色和记忆。

一个系统用户一位工程师，什么都不用设。同一个系统用户下的第二位工程师，要有自己的 `HARNESS_HOME`，
并且设在启动它的 agent 工具的那个环境里：hook 里不写是哪位工程师，agent 工具的环境里 `HARNESS_HOME` 是谁就算谁，
没设就算 `~/.harness` 那位。

```sh
HARNESS_HOME=~/.harness-sre harness setup --name "Grace" --role "SRE" --focus "linux,observability"
HARNESS_HOME=~/.harness-sre claude      # 这是 Grace 的会话；不带它启动，就算 ~/.harness 那位的
```

仓库的约定在 `.harness/project.toml` 里——这里“验证通过”指什么、额外的完成标准、运维操作、项目自己的识别规则。
项目可以让工程师更严格，但永远不能给自己授权；把约定改松的改动要等你点头才生效。→ [docs/configuration.md](docs/configuration.md)

## 设计原则

1. **文件，不是服务。** 一切可读、可比对、可搬走。没有东西需要一直开着。
2. **默认放行，关键处强制。** hook 永远不会把 agent 搞坏；没跑过 `harness init` 的仓库完全感觉不到 harness。
   强制只发生在两个要紧的时刻：停下来的时候，和不可撤销的调用之前。
3. **人的权限 agent 够不着。** 批准、长期授权、策略文件、已接受的项目约定，对 agent 会话从设计上就是拒绝的。
4. **验证要适度。** 干活时跑最窄的检查，完整门禁只跑一次；代码没变就复用结果。
5. **验证了什么就说什么。** 集成级别、豁免、跳过项都摆在明面上。
6. **常驻文本要短。** 每个会话都加载的内容有预算并有测试守着；其余按需加载。

为什么这样设计见 [docs/architecture.md](docs/architecture.md)；它依据的需求清单、以及每一条落在哪里，
见 [docs/design-brief.md](docs/design-brief.md)。（文档正文为英文。）

## 状态

0.1 —— 内核已完成，有 900 多项测试，在 macOS 的 Python 3.9、3.11、3.12 上全部通过；每次推送，CI 还会在 Linux 的
Python 3.9 到 3.15 上全量跑一遍，并完整地安装、卸载一次。各集成的级别见上表；不支持 Windows。
威胁模型见 [SECURITY.md](SECURITY.md)：harness 约束的是过于积极的 agent，不是防恶意 agent 的沙箱。

## 参与和许可

欢迎提 issue 和 pull request，见 [CONTRIBUTING.md](CONTRIBUTING.md)。harness 用 harness 开发：门禁是 `make verify`。
许可证：[MIT](LICENSE)。
