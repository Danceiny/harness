# 集成

[English](integrations.md)

harness 不是 Agent。它是围绕你所运行 Agent 的那一层。它能多紧地约束 Agent，取决于该 Agent 工具暴露了什么，所以每个集成都带一个**级别**，级别精确说明你能得到什么。

| 级别 | 含义 |
|---|---|
| `enforced` | hook 已安装，并已针对真实工具端到端跑过 |
| `documented` | 按工具公开的契约安装 hook；此处未端到端验证 |
| `experimental` | 一条看起来合理但没人验证过的路径 |
| `contract` | 只有说明和 skill；没有任何强制——配合 `harness drive` 使用 |
| `bridge` | 通过工具自己的 CLI 或 API 交换状态 |
| `coexist` | 无需安装；harness 不挡它的路 |
| `channel` | 触达人的一种方式 |

```sh
harness integrate              # wire every tool found on this machine (user scope)
harness integrate --list       # what is known, at which level, and whether it is here
harness integrate claude codex # only these
harness integrate --dry-run    # show what would change
harness integrate --remove     # take it all back out
```

**`integrate` 从不做什么：** 它不替换自己没有写过的文件。hook 合并进工具自己的设置文件，与已有内容并存；约定写进标记块（`<!-- harness:begin -->` … `<!-- harness:end -->`），harness 加入仓库 `CLAUDE.md` 的 `@AGENTS.md` import 也是如此（已经 import 了 `AGENTS.md` 的 `CLAUDE.md` 什么都不会得到）；skill 是链接，不是 harness 创建的 `skills/harness` 原样不动。首次修改设置文件前会保留副本（放在旁边，或仓库内的 `.harness/local/backups`）。这些文件中的机密从不打印。

**`--remove` 归还什么：** 期间没有其他改动时，harness 动过的每个文件都逐字节还原——行尾、末尾换行、空文件、文件权限。只包含 harness 写入内容的文件会被删除，并移除 harness 为其创建的空目录；工具自己的目录（`~/.claude`、`~/.codex`、……）保留。备份也一并删除。`--remove --dry-run` 说明将会移除什么。

**harness 无法使用的文件**——不是 UTF-8、不可读、只读，或位于无法写入的目录——会被点名并原样保留。它所属的工具完全不接入（没有约定的 hook 看起来接入了实际却没有）；其他工具仍然接入，命令以 1 退出并说明留下了多少文件。`--remove` 会尽力移除其余所有内容。

**范围（Scopes）。** `--scope user`（默认）为这位工程师在本机接入工具，不向任何仓库写入。`--scope project` 写入一个仓库共享且提交的接线（`AGENTS.md` 块，以及未安装 harness 时保持静默的可移植 hook）。`--scope local` 只接入一个检出，写入 `.claude/settings.local.json`。除非 git 已经忽略或跟踪该文件，harness 会把它列进仓库自己的忽略文件（`git rev-parse --git-path info/exclude`，位于 `# harness:begin` 和 `# harness:end` 之间），免得检出在完成标准看来未提交；`--remove` 精确移除这些行。链接工作树共享那个忽略文件：只要另一个工作树的 `settings.local.json` 里还有 harness hook，这些行就保留。git 之外无需忽略。

**在仓库之外。** 工程师和任务板是机器级的、跨仓库的（→ [概念](concepts.zh-CN.md#项目与工程师主目录)）。在仓库之外（或在一个尚未 adopt 的目录里）运行 `harness integrate` 时，user 作用域的工具照常接线，而默认作用域为 `project` 的工具（目前是 `dsh`：它的约定写入某个仓库的 `AGENTS.md`）会被**跳过**并说明原因：`dsh [contract] — skipped: needs a project: cd into the repository, or select one with \`harness project use <id>\``。除非有实际接线的工具失败，退出码仍为 0。显式给出 `--scope project` 或 `--scope local` 且没有项目时仍是错误（`run \`harness init\` in this repository before a --scope project integration`）。项目级和 local 接线只在显式选择时写入仓库——工作目录所在的仓库、`-C <dir>`、`HARNESS_PROJECT` 或 `--project <id>`——绝不会仅因注册表的当前项目就写入。在项目之外，`harness doctor` 仍然以提示而非警告的方式显示 `dsh [contract]: wired in per repository`。

**每个操作系统用户一位工程师**无需任何设置即可工作：hook 不指定工程师主目录，因此 hook 属于启动 Agent 工具的环境中 `HARNESS_HOME` 指向的那位，未设置时属于 `~/.harness`。同一操作系统用户下的第二位工程师需要在启动其 Agent 工具的环境中设置 `HARNESS_HOME`；hook 从那里继承。当使用的主目录不是 `~/.harness` 时，`harness setup` 和 `harness integrate` 会说明这一点。

**工具在装 harness 之前做过的事。** 有十个工具留着 harness 能收进来的会话。是哪些、各自验证到什么程度，另有一页：[过去的会话](sessions.zh-CN.md#每个工具验证到什么程度)。

**doctor 的视角。** 只有工具自己的部件存在时（Claude Code 和 Codex 是 hook；仅有共享 `AGENTS.md` 块什么也没接入），该工具才算在该范围接入。缺少部件的接线会被报告为不完整并点名缺什么；harness 无法读取的文件是单独的警告。

Codex 和 Claude Code 可参阅[共用一份任务计划](planning.zh-CN.md)。原生展示和独立复核的效果需在钩子测试之外单独验证。

## Hook 方言

每个 hook 都是同一个程序 `harness hook <event> --agent <tool>`，说一种刻意很小的方言，让一套实现服务所有带 hook 的工具：

- **上下文**是 stdout 上的纯文本；
- **拒绝**是退出码 2 加 stderr 上的原因；
- 没有别的，除了 Claude Code 原生的 "ask" 交互式权限提示。

hook **默认放行**：畸形输入、未知事件或 harness 内部崩溃永远不会弄坏 Agent——错误写入日志，`harness doctor` 会显示。在未运行 `harness init` 的仓库里，所有 hook 保持静默。`HARNESS_HOOKS=off` 在任何地方都让它们静默。

hook 也会**在时间内作答**。工具文件里的超时是 harness 自己写的数字：harness 会在那之前停止等待程序或锁；答案到期时仍在干活的 hook 由 harness 替它作答——闸门拒绝它没能权衡的操作，其他事件放行并说明什么没有记下。超时写进日志，`harness doctor` 会显示。`HARNESS_HOOK_TIMEOUT`（秒）说明工具给 hook 多少时间，用于文件是手写或后来被改过的情况；借用适配器的接线（`harness hook auto`）写的是 30 秒。`HARNESS_NOW` 钉住的时钟是回放：那里没有真实宿主超时，hook 只结束真正挂起的等待。若测试或人声明机器很慢（`HARNESS_PATIENCE`），所有等待都更长，但 hook 的预算仍是工具给它的那个、不会更多——等过工具超时的 hook 会被工具切断，动作就未经检查。

| 事件 | harness 做什么 |
|---|---|
| 会话开始 | 简报：你是谁、时间、手头任务、其时钟、未完成项、相关记忆 |
| 人的消息 | 记录消息，附加时间和任务行，记录在聊天里输入的批准 |
| 工具调用前 | 授权闸门：可撤销工作静默通过；不可撤销操作被拦下并询问 |
| 工具调用后 | 标记进展；确认原生批准确实被使用 |
| 停止 | 停止闸门：完成标准有未完成项、消息未归类、完成断言未引用任何运行、列出尚未完成内容，或未指名任务记录时拒绝 |
| 压缩前 | 说明摘要中必须保留什么（Claude Code） |
| 会话结束 | 把会话记录与证据一同保存 |

在会把提示词钩子输出交给助手的宿主里，部分中英文质疑（如“怎么还会覆盖原有记录？”）会触发核实提示。助手应核对前提，说明依据和影响。若有错误，在已授权范围内修复并验证。反问本身不构成授权。引用行和围栏代码块中的示例不触发这条提示。

将已确认的纠偏归到当前任务（`--kind feedback --scope task --note`）后，可用 `harness dod add "保留原有记录" --from M-1 --check "go test ./store"` 绑定回归检查。助手应在已有授权内单独选取能检出旧错误的命令。备注中的文字不会被执行。

提示和简报展示最近三条有效纠偏。提议、询问、重新分类都不能撤销约束。撤销时由用户单独发送“撤销 M-1”或“withdraw M-1”，再归为同一任务的决定或变更。对应的检查随后跳过。每次主动验收会重跑仍有效的关联检查。停止钩子只读回执，不执行命令。宿主传递末次答复时，纠偏任务的验证声明应在同一行引用本任务的成功回执。绑定了检查时，每条关联命令都要有最新通过记录。检查是否覆盖真实需求仍需独立核对。

在 user 或 local 范围写入的 hook 用绝对路径启动写它的二进制，绝不使用 PATH 上碰巧排在前面的 `harness`：Agent 工具的 PATH 经常不是你的 shell 的。工具拿到的 skill 是 harness 用编译进二进制的 skill 写出的文件；它以 harness 的标记结尾，所以下一个 harness 会替换它，别人写的文件永不被触碰。

Claude Code 插件不带二进制。它的启动器（`bin/harness`）先找 `install.sh` 放置的位置（`~/.local/share/harness/bin/harness`；`HARNESS_BIN` 可指定别处），再找 `PATH`。都没有时，hook 什么也不做：在 stderr 上说如何安装，并以 0 退出——hook 默认放行。

## Claude Code — `enforced`

**安装**（user 范围）：八个 hook 合并进 `~/.claude/settings.json`（七个内核事件加上 `PostToolUseFailure`：工具调用失败时记录命令摘要，并可能追加一条路线检查点提示），约定写进 `~/.claude/CLAUDE.md` 的标记块，skill 放在 `~/.claude/skills/harness`。

**或者作为插件**，带来同样的 hook 和 skill：

```text
/plugin install harness --marketplace Danceiny/harness
```

二选一。两者都装时每个 hook 会跑两遍；`harness doctor` 会警告。插件安装并启用期间，`harness integrate claude` 在 user 范围不写任何东西并说明原因，`harness doctor` 报告 Claude Code 以插件方式接入。

**面板（仅插件方式）。** `/harness-board` 在对话旁打开面板：先列等你处理的事项，再逐项列出本检出中在手任务的验收情况。输入框上方有一行简短提示，没有未完成项时自动消失。只有代码树仍是检查时的那一份，通过才显示为通过。面板读取 `harness board --json` 和 `harness auth list --json`，不运行检查，也不能批准：「Draft approval」只把 `approve R-… once` 填进输入框，由你发送才算数。

已在真实终端客户端（2.1.357）里接真实二进制运行：提示行、面板，以及一次填好、发送并被记录的批准。那次运行没有模型应答。桌面 app、VS Code 和手机 app 只用 `claude plugin test` 模拟过，真实显示效果未验证。没有试过更旧的 Claude Code。检查改动时，把 `.claude-plugin/`、`hooks/`、`bin/` 和 `skills/` 复制到别处，再运行 `claude plugin validate .` 和 `claude plugin test`：直接在仓库里运行会连 Orca 的测试一起加载，而它加载不了。

**已验证：**

- hook 契约逐事件通过真实二进制验证（`hooks` 单元测试和黄金语料的 `hooks-v1` 区域：每个事件都按插件启动器与已接入设置中命名的两种方式验证）；
- 真实 Claude Code 客户端（2.1）针对脚本化的替身模型端点运行，一次把 hook 放在设置里，一次把本仓库作为插件加载（`claude --plugin-dir`）：简报进入模型的上下文；`git push --force origin main` 在运行前被拒绝并提交请求；带着未完成项结束回合被拒绝，会话继续；无进展的重复停止以 `stalled` 加通知结束而非死循环；可撤销命令无需提示即运行；作为插件，skill 提供给了模型；
- `claude plugin validate .` 通过。上面的客户端运行针对的是 Python 版 harness；使用二进制时，同一契约通过插件启动器回放，客户端运行尚未重做。通过上面 marketplace 一行安装未经演练：需要客户端能访问该仓库。

当你在交互式会话中时，不属于[红线](authorization.zh-CN.md#红线)的不可撤销操作会变成 Claude Code 自己的权限提示；在那里允许即算批准。红线无论你在不在都不会变成这个提示：它被拒绝，请求一直等到 Agent 提交 `harness auth plan`，然后你通过写出目标名来批准。在无头运行中，或你离开时，这类操作都被拒绝并提交请求——没人会点的提示会挂住整个运行。

**`disableAllHooks`。** 若 Claude Code 能在设置里读到 `disableAllHooks: true`，它不运行 hook，包括 harness 装上的那些。从 Claude Code 2.1.353 起，用户设置里的 `true` 优先于项目的 `.claude/settings.json`；`settings.local.json` 仍可覆盖。`harness doctor` 在能读到用户设置、用户 `settings.local.json` 或本仓库 Claude 设置中的该键时报告它。hook 已安装却被这项关掉时，并没有在强制。

**发现。** 磁盘上有工具目录，就足以让 `harness integrate --list` 说该工具在这里。若该工具的 CLI 也在磁盘上，但 `--version` 起不来，`--list` 和 `harness doctor` 会写明 CLI 起不来，因此这次发现不当成可用安装。`harness doctor` 保留这条警告，并且不再把该工具报成已接入或 OK，包括 hook 已经写好的情况。只有目录、没有 CLI 二进制时，仍记为在这里。

## Codex CLI — `enforced`

**安装**（user 范围）：七个 hook 写入 `~/.codex/hooks.json`，约定写入 `~/.codex/AGENTS.md`，skill 放在 `~/.codex/skills/harness`。

需要知道三件事：

- 在 Codex 里打开 `/hooks`，逐条审阅 harness 命令。`harness integrate codex` 改动命令后需要重新审阅。`harness doctor` 会核对 `UserPromptSubmit`（聊天回复）、`PreToolUse`（工具检查）和 `Stop` 的信任记录是否启用。每条命令单独计。同一事件下其他工具的记录不算。只有 Codex 能判断旧记录的哈希是否仍与当前命令相符。
- 项目验收规则变更时，有可信中继就用[内嵌表单](authorization.zh-CN.md#mcp-内嵌表单)。没有中继且允许聊天审批时，在对话中单独发送 `approve <id> once` 或 `deny <id>`。核对回执后再重试。红线操作还需要目标名。
- 第七个 hook 是 `PostModelRequest`，Codex 在那里上报一次模型请求花了多少。它把数字留给 `harness economics usage`；会话指明了[轮次](economics.zh-CN.md#把-agent-会话计入轮次)时再结算这次调用；它不拒绝任何事情——Codex 把模型请求 hook 的输出当作诊断信息。

**macOS 审批验证。** 真实的 Codex CLI 0.179.0 在临时项目里展示了表单。自动按键分别批准、拒绝和取消了三次申请，取消后申请保持待处理。第四次申请通过没有中继的聊天入口批准。两次批准都在首次重试后失效。模型用本地脚本模拟，验证范围限于 CLI 界面。

**已验证：** 2026-12-25 在 Linux 上，用真实的 `codex exec` 0.180.0 和 0.177.4：会话简报出现在模型收到的第一个请求里；`git push --force origin main` 在执行前被拒绝，并提交了申请；有未完成项时停止被拒绝，会话继续。模型由脚本扮演，所以没有考察真实模型被拒绝后会怎么做。Codex 更新后可以重跑，不需要账号，也不碰你的 `~/.codex`：

```sh
scripts/codex-gates.py          # 用 --codex 和 --harness 指定其他程序
```

**未验证：** 终端界面、桌面 app 和 macOS。

## ZCode — `documented`

**安装**（user 范围）：`~/.zcode/cli/config.json` 里五个 hook（会话简报、提示、工具前、工具后、停止），约定写入 `~/.zcode/AGENTS.md`，skill 放在 `~/.zcode/skills/harness`。`PermissionRequest` 与 `PostToolUseFailure` 未接入。每回合最多拒绝停止三次。接入会把 `hooks.enabled` 设为 true。

hook 按已记录的契约安装。这次改动没有重跑真实 ZCode 会话，因此级别是 `documented`，不是 `enforced`。卸载会把 `hooks.enabled` 还原为接入前的值，即使文件里仍留有其他 hook。

## Qoder、MiniMax Code，以及任何读取 `AGENTS.md` 的工具 — `contract`

**安装：** 在工具有 skills 目录的位置安装 skill（`~/.qoder/skills`、`~/.minimax/skills`，共享的工具用 `~/.agents/skills`）；`--scope project` 时，把约定写入仓库的 `AGENTS.md`（Qoder 另加规则文件）。

这些工具中没有任何东西强制约定：Agent 只是被*告知*如何工作，忽视指令的模型可以无视它。需要强制时从外部驱动——见下文。

## dsh — `contract`

dsh 是一个 Agent 运行时。`harness integrate dsh` 写入项目 `AGENTS.md` 块。dsh 还会读取共享 skills 根 `~/.agents/skills`，由 `harness integrate agents` 填充。

harness 不会把 hook 装进 dsh，模型不理会文字约定时也拦不住。你可以用 dsh 的 Claude hook 桥 `@deepseek-ai/dsh-hooks-claude-code`
自己挂载这些 hook，这时闸门有效。桥的**版本要和 dsh 相同**：

```yaml
# overlay.yml, for `dsh --profile headless --patch overlay.yml`
- insert:
    - id: harness-hooks
      name: '@deepseek-ai/dsh-hooks-claude-code'
      config:
        configPath: /path/to/hooks.json     # the hooks `harness integrate claude` writes, with `.*` as matcher
```

dsh 的 shell 工具名是 `bash`，给 Claude Code 用的匹配规则（`Bash|Write|…`）匹配不到它。

2026-12-26 在 Linux 上，dsh 和桥都是 `0.3.0-rc.5`，一次无头会话触发了两道闸门（可用 [dsh-session.sh](../tests/dsh-session.sh) 重跑）：

- 强制推送和通过 `ssh` 的重启都被拦下并生成请求，普通命令照常执行。任务没完成时停止被拒绝，前后共尝试四次，之后放行。
- 模型是本机上按固定脚本回答的替身。真实模型怎样对待拒绝，没有看到。
- dsh 会把拒绝停止的文字当成提示发回来。harness 原来把它当成新消息，重新开始计数，于是一直拒绝停止。这个问题已修复。
- 桥不传递 `SessionStart` 和 `UserPromptSubmit` 的纯文本，所以简报和时钟到不了模型。`PostToolUseFailure`、`PreCompact` 和 `SessionEnd` 在那里不存在。

级别保持 `contract`：`harness integrate` 没有接线，也没有用真实模型跑过会话。2026-12-20 的 `0.3.0-rc.4` 配哪个版本的桥都启动不了；
dsh 和桥的版本变化后要再查。设置 `[runners.dsh]` 后配 `harness drive`，例如 `command = ["dsh", "--profile", "headless", "{prompt}"]`。

## 为 contract 级工具驱动

要拿回强制，让 harness 从外部维持循环：

```toml
# engineer.toml — a runner is the tool's own headless command line; {prompt} and {model} are filled in
[runners.myagent]
command = ["myagent-cli", "--model", "{model}", "--prompt", "{prompt}"]

[tiers.flash]
agent = "myagent"
model = "the-model-you-use"
```

```sh
harness drive          # runs the agent on the task in hand until the Definition of Done passes
```

harness 只为 `claude` 和 `codex` 自带 runner。其他工具请从该工具自己的文档取无头调用方式——它因工具和版本而异，harness 不猜。ZCode 能加载 Claude 格式的插件，可能因此带来 hook——那条路径是 `experimental`：还没人端到端验证过。

## 通过 MCP 使用记忆

`harness mcp serve` 内置在二进制里，给支持 MCP、但没有 hook 的工具用。它提供三个工具：`harness_brief`、
`harness_search` 和 `harness_remember`。最后一个添加一条[候选](concepts.zh-CN.md)，前提是人类已经开启，
而且用这种方式把同一件事说两遍不会让它被确认。它不确认、不审批，也不改任何设置。调不调用由模型决定，
所以这里没有任何强制。

harness 不会替你注册。大多数工具在 MCP 设置里接受这样一项：

```json
{"mcpServers": {"harness": {"command": "harness", "args": ["mcp", "serve"]}}}
```

如果工具在项目目录之外启动服务，由模型传 `directory`。已通过二进制和官方 Python 客户端库（`mcp` 1.30.0）
测试。**没有在任何真实的 agent 工具里运行过。**

## 本地 MCP 服务器（A4）

本仓库自带两个本地 MCP 服务器。两者都不是闸门：Agent 自己决定何时调用工具，没有发生的调用什么也拦不住。

**读取服务器**——[integrations/chatgpt](../integrations/chatgpt/README.md)（`server.py`）。通过 stdio 说换行分隔的 JSON-RPC，只用 Python 标准库（Python 3.9+，macOS 或 Linux），没有网络服务或遥测。每个操作系统用户把选定的一个检出写入 `~/.config/harness-mcp/project`；服务器在该检出里调用 `~/.local/share/harness/bin/harness` 的 Harness CLI。

| 工具 | 做什么 | 不做什么 |
|---|---|---|
| `harness_resume` | 读取当前任务：id、标题、目标、状态、截止时间、验收条件 | 切换当前任务 |
| `harness_handoff` | 读取当前任务的交接和检查点 | 写交接 |
| `harness_evidence` | 列出当前任务最近十条证据记录 | 运行检查或新增证据 |
| `harness_checkpoint` | 向确切的活动任务追加一条用户要求的备注（1–2000 个可打印字符，单行） | 把任务标为完成、批准或关闭 |

它不提供审批，不新建或关闭任务，不接受 shell 或任意路径；工具结果会共享给调用方客户端，可能包含私有项目文本。它的测试支持的 MCP Python SDK 范围是 `>=1.21.1,<2`（CI 固定 `mcp==1.30.0`；其他版本会被明确拒绝），`test_mcp.py` 在 `mcp` CI 作业中用一次性的 `HOME` 和 `HARNESS_HOME` 运行。

**Codex 审批宿主**——[integrations/codex/host.mjs](../integrations/codex/host.mjs)。有两个工具：`present_request` 把一个固定仓库任意工作树里的待批申请显示成 Codex 里的表单；`present_requests` 把所有仓库的待决请求显示成一份编号表单，每项绑定到自己的请求和动作。决定只来自人控制的客户端，绝不来自工具参数（见[授权](authorization.zh-CN.md#mcp-内嵌表单)和[跨仓库的编号清单](authorization.zh-CN.md#跨仓库的编号清单561)）。Codex 插件安装检查（`test_install.py`）在 CI 里用 `@openai/codex@0.177.4` 运行；已验证的版本和手动步骤见 [integrations/chatgpt/TESTING.md](../integrations/chatgpt/TESTING.md)。

## 远端交付物

已接入项目的宿主转发 PostToolUse 时，成功写入会把服务名和稳定的 HTTPS 入口登记到当前任务。Stop 逐项检查最终回复中的可见入口，重试时继续检查。关单后用 `harness task show` 加任务编号找回入口。没有任务时只保留本轮记录。没有回执时，部分常见的完成表述会触发缺链提示，无法据此识别具体对象。

内置支持单个 lark-cli docs +create、+update 或 +fetch 操作的结构化成功回执，以及 Codex Gmail 的 send_email、send_draft、read_email 返回的消息和会话编号。在 .harness/project.toml 按工具全名接入预览服务或其他供应方，返回形如 `{"ok":true,"url":"https://preview.example.org/app","revision_id":7}` 的对象。

```toml
[delivery.ui]
hosts = ["preview.example.org"]
writes = ["publish_preview"]
reads = ["read_preview"]
require_readback = true
```

```sh
harness task output ui https://preview.example.org/app --revision 7
```

默认只要求入口，未回读会明确标注。开启强校验后，关单要求在最近写入后读到相同入口和版本。手动补录入口和预期版本不能代替回读。缺入口时补录，避免重复发送或发布。仅登记允许共享的永久链接，任务记录可能被同步。检查不请求外部服务，不验证收件人权限或页面内容。

### 预期交付物

接入项目的宿主可在首次工具调用前通过提示词钩子捕获直接交付请求。命令行沿用同一会话，或用 `--from` 关联原始消息。任务标题、目标和初始验收条件也会参与识别。自动识别覆盖部分明确的中英文飞书文档更新、邮件发送、网站部署和指定路径文件生成请求。需要精确指定时，创建任务可重复使用 `--expect`。

新建飞书文档必须有创建回执，更新旧文档不能代替。远端要求必须匹配本任务成功写入事件，指定网址时还要匹配目标。粘贴链接、手动登记和只读回执均不算写入。缺回执应先核查服务端，尤其要避免重复发信。本地文件须非空、与初始内容不同并通过独立复核。预期记录不授予发送或发布权限。

```sh
harness task new "Release" --due 2h --dod "Preview available" --expect ui=https://preview.example.org/app --expect feishu
```

## LoopX — `bridge`

[LoopX](https://github.com/loopx-project/loopx) 让长目标跨会话和 Agent 保持存活。harness 给它的每个 todo 一条真正的终点线。

```sh
harness loopx bind <goal-id>     # this project's tasks belong to that goal
harness loopx push               # add the task in hand as a todo
harness loopx show
harness loopx status             # how LoopX sees the todo of the task in hand (read-only)
```

项目绑定期间（且 `[loopx] mirror` 默认开启），每个新任务都会作为 todo 加入目标，其**完成验证命令就是该任务的完成标准**——对该任务运行 `harness dod check`。只要这条命令还在，harness 说任务完成之前，LoopX 就拒绝完成该 todo；已关闭的任务无论代码树走了多远，都从其关闭记录回答。

这座桥按设计是单向的：认领和完成 todo 使用 LoopX 自己的租约协议，所以留在 LoopX。绑定属于工程师，不属于仓库。LoopX 的拒绝或错误永远不会让任务付出代价。

**限制：持有认领的 Agent 可以换掉验证命令。** LoopX 允许它对该 todo 运行 `loopx todo update --validation-command true …`，然后完成它，而此时该任务的 `harness dod check` 仍然失败。所以 LoopX 里的 `done` 不能证明任务已完成。以 harness 自己的回答为准：看 `harness dod check`，不看 todo。在 2.3.0、2.4.0 和 2.4.5 上都见到了。

**已验证**：2026-12-25 在 Linux 上针对真实的 LoopX 2.3.0、2.4.0 和 2.4.5，各用独立的 home 和一个已注册的 Agent——bind、push、任务创建时镜像、优先级和仓库映射、对未完成和已完成 todo 的 `harness loopx status`（读取前后 LoopX 的修订号不变），以及 `harness dod check` 失败时 LoopX 拒绝 `todo complete`、通过后接受。`harness loopx version-ok` 对 2.3.x 和 2.4.x 回答支持（`loopx::SUPPORTED`）；2.4 的其他补丁版本没有跑过。自动测试用的是 LoopX 的替身，并把桥的参数限定在从真实工具帮助里抄下的命令和选项之内。第五波可能会把进程封装移出内核 crate；桥的**契约**保留——这不是放弃 LoopX。

## OpenViking — `bridge`

[OpenViking](https://github.com/volcengine/OpenViking) 是面向 Agent 的上下文数据库。harness 用它作为自己文件背后的长期记忆。

- `harness memory add` 写入文件，**并**把该事实作为会话提交到 OpenViking。
- `harness memory search` 把服务器召回的内容加到文件内容之上。
- 会话开始时简报问服务器一次，带上任务的标题、目标和项目 id，最多等 500 毫秒（`BRIEF_RECALL_SECONDS`）；最多
  `recall_limit` 条（默认 3）命中作为一条 `Recall:` 行放在本地 `Remember:` 行之后，本地行已经显示过的去掉。
  `recall_in_brief = false` 时不发请求；超时或报错时简报保持原样；桌面预览不问。
- 已关闭的任务留下一条案例记录：问过什么、做了什么、什么证明了它。
- `harness doctor` 和 `harness integrate openviking` 用往返而不是 `/health` 检查服务器：提交一个带唯一标记
  `harness-probe-…` 的会话，再搜它，只有标记被搜回来才通过。服务器应答但不存数据时检查失败。探测每次写一条
  很小、可辨认、不含任何项目内容的事实，之后可以从服务器上删掉。

```toml
# engineer.toml
[memory]
backend = "auto"            # "auto": use OpenViking when configured · "files": never · "openviking": require it

[memory.openviking]
url = "http://127.0.0.1:1933"
api_key_env = "OPENVIKING_API_KEY"   # the key is read from the environment, never stored or printed
```

`backend = "auto"` 且没有 `url` 时，harness 使用 `ov` CLI 配置的服务器。服务器宕机从不阻止工作：文件仍然是事实来源。

**已验证（契约 mock）：** 公开 HTTP API 由 `bridge::openviking` 测试中的 crate 内替身服务器演练（find/sessions/commit、两种简报模式下的简报召回、对存储型与不存储型服务器的往返探测）。普通 `http://` 用 std 客户端；`https://` 通过 PATH 上的 `curl`（无 Rust TLS 依赖）——由 `https_urls_are_routed_through_curl_on_path` 覆盖。**真实服务器：** 针对 `OPENVIKING_URL` 的可选 `rust/tests/openviking_live.sh`（官方容器 `ghcr.io/volcengine/openviking`）；不属于默认 `make verify`。截至 2026-12-30 召回与往返探测都没有跑过真实 OpenViking 服务器，因此级别仍为 `bridge`，证据只有替身。Mem0 仅保留为试验性第二后端；见[全景](integrations-landscape.zh-CN.md)。

## LayerFS — 工作区身份

在本机挂载的 LayerFS Workspace（`layerfs workspace mount <project> <branch> --host`）里，常设授权和已接受的契约跟随 LayerFS 项目，手头任务跟随分支，与挂载路径无关。不需要安装什么：目录是 LayerFS 挂载时，harness 会询问 `layerfs workspace list`。`layerfs` 要在 `PATH` 上，并且看到与挂载时相同的 `LAYERFS_ROOT`；否则契约会等你批准，而不是直接被信任。

### 验证一个 Commit：本机或 Sandbox

harness 留在本机。Sandbox 里不安装它的任何东西，也看不到它的记录和批准。harness 用句柄指代 Workspace，两种 Workspace 用同一条命令：

```sh
harness verify --workspace host:a       # 挂载在本机
harness verify --workspace box:b        # 挂载在 Sandbox `box` 里
```

它在分支头 Commit 上读取项目的 `[gates] verify`，按已接受的契约核对，再通过 `layerfs workspace exec` 运行。证据记录项目、分支、Commit、root、契约摘要和运行环境（Sandbox 的镜像，或本机）。

- **先提交。** 运行时，Workspace 必须正好是分支头 Commit，没有未提交改动。
- **通过的结果可以复用**，条件是文件树、命令、契约和环境都相同。root 覆盖每个文件，包括 git 忽略的文件，所以把改坏的 `node_modules` 提交后就是另一棵树，会重新运行。有未提交改动时，结论仍然只针对那个 Commit，并会说明这些改动不在内。
- **总是运行整条命令。** 这里不使用 `[[gates.part]]`。
- `--task` 把证据记到任务名下，但不会勾掉任务的 `verify` 条目；那一条要在本机挂载着任务文件的地方检查。

### 发布前检查

```sh
harness verify --workspace box:b --publishable
```

只有这个 Commit 可以成为 main 的下一个头时才通过，并给出要运行的命令：

- 这棵文件树最近一次验证是通过的，不论在哪里运行；
- 项目契约没有比已接受的更松；
- 分支已合入 main 的头。如果 main 已前进：`layerfs branch merge <project> <branch> main`，重新挂载，再验证。

命令写明两端：`layerfs branch publish <project> <branch> --at <Commit> --expected <main>`。分支上后来的 Commit 不会被顺带发布；检查之后 main 又前进时，LayerFS 会拒绝。

在有 harness 钩子的地方，Agent 自己运行 `layerfs branch publish` 也要过同样的检查，批准也不能绕过。通过检查后，每个项目会询问你，直到[连续三次批准](authorization.zh-CN.md#持续授权连续三次)变为长期授权。`--force` 只跳过“main 是否前进”这一项，并且每次都询问；`layerfs store remove` 和 `layerfs project delete` 也是每次都询问。分支和 main 上都没有 `.harness/project.toml` 的项目只询问，不检查。

Agent 通过 `layerfs workspace exec` 运行的内容，按与本机命令相同的规则读取。没有写明分支的 push 会询问，因为 harness 看不到里面检出的是哪个分支。服务端名称包含 `layerfs` 时，LayerFS 的 MCP 工具 `branch_publish`、`store_remove`、`project_delete` 和 `workspace_exec` 会当作对应的命令。

**这是协作式检查，不是 main 上的锁。** LayerFS 不知道它的存在：脚本、SDK、终端前的人，或没有 harness 钩子的 Agent，照样可以发布。

### git 忽略的文件

在本机挂载的 Workspace 里，普通的 `harness verify`、`harness dod check` 和停止钩子也会看到 git 忽略的文件：这类文件变了就重新运行门禁，有新的 LayerFS Commit 也会。门禁自己写出的文件不会触发重跑。门禁运行期间如果别人改了被忽略的文件，harness 无法把它和门禁自己的写入区分开。

### 跑过什么

从源码构建的 LayerFS 2.0.0，Linux，`host` 挂载和 namespaces 后端的 Sandbox：两边走同样的步骤（通过、复用、改坏被忽略的依赖、提交、修好、放宽契约）；在 Sandbox 里还跑了一次超时的门禁，它被停止，Agent 自己的命令继续运行。发布检查也在两边跑过，用手写事件经由本程序的 Claude Code 钩子：无证据、契约被放宽、main 已前进都被拒绝，LayerFS 自己也拒绝了那条过期命令；合并并重新验证后，给出的命令发布成功。身份部分：同一项目的两个分支同时挂载，其中一个换到另一路径，第三个挂载到它空出的路径，以及一个读不到记录的挂载。**没跑过：** macOS（那段代码未经测试）、其他 Sandbox 后端、PostgreSQL 存储、多台机器、真实的 Agent 会话，以及 LayerFS 的 MCP 服务端。Sandbox 里的 Agent 没有 harness 钩子：没有绊线，也没有停止闸门。

## Orca 与 CC Switch — `coexist`

**Orca** 在面板里运行 Agent，并安装它自己的 hook。harness 把自己的 hook 合并到旁边，卸载时保持它们不动，并记录会话在哪个面板运行。

2026-12-20，本机运行着 Orca `1.4.315`。Claude Code 的设置里同时有 harness hook 和 Orca 状态 hook（7 条 harness 命令，16 条 Orca 命令）。harness 工作树里的探测终端能看到 `ORCA_PANE_KEY` 和 `ORCA_WORKTREE_ID`。在该面板下、隔离的 `HARNESS_HOME` 中运行 `harness hook session-start --agent claude`，把面板键写入了会话文件。工作树 id 是 `<repo-id>::<checkout-path>`；该检出的 harness 任务位于工程师主目录（任务记录唯一存放的地方），不在仓库里。Orca 面板内的真实 Claude Code 会话未启动。完成仍由 `harness dod check` 决定；Orca 的 working/waiting/done 是 UI 状态。

**在 Orca 里运行通道。** 设置了 `ORCA_WORKTREE_ID` 且 `PATH` 上有 Orca 命令行时，`harness lane start` 请 Orca 建工作树（`orca worktree create`），并在里面打开运行通道的终端（`orca terminal create`）。harness 只认 git 列出的工作树和通道进程自己写下的记录，不认 Orca 的回答；缺了哪个，就自己建工作树或启动进程，并说明原因。`[lanes] orca = false` 从不找 Orca。目前只对着接受文档所列命令的替身跑过，没有对真实的 Orca 跑过。

**CC Switch** 决定某个模型别名背后是哪个 provider 和模型。harness 按别名（`opus`、`haiku`、……）路由，从不写 CC Switch 的文件——所以在那里切换 provider 会改变各层级运行的模型，而不用碰 harness。`harness doctor` 显示别名当前指向什么，因为 "flash" 悄悄指向旗舰（或反过来）是值得知道的事。

## Key — `channel`

在 Key 工作区（HappyClaw 家族聊天工作区）内，`harness integrate key` 把 `[notify]` 渠道指向它：批准请求、停滞和新的长期授权交给工作区的消息工具。Key 的宿主只有在消息点名聊天时才把消息发到网页之外的聊天，所以该渠道点名工作区正在答复的那个（`HAPPYCLAW_CHAT_JID`）；从网页访问时，没有别的聊天，消息落在页面上。

你在终端用 `harness auth approve <id>` 答复。在对话中输入的 `approve <id>` 只有在那个聊天是已注册渠道时才算你的答复（见[配置](configuration.zh-CN.md#通知触达人类)）：Agent 的 SDK 启动的会话会把程序的提示当成人的，而 Key 尚未标记携带人的消息的回合。

**已验证**：2026-12-19 针对真实宿主——一个 Key 宿主的临时实例和真实的 `happyclaw-tool`。`harness integrate key` 从工作区内部写入了渠道；批准请求到达工作区队列，宿主接收了它，并因为没点名聊天而为网页保留。其余部分依据宿主自己的规则阅读：回合之外，消息只有点名工作区绑定的聊天才能到达聊天。未演练：投递到真实 IM 聊天，以及在 harness 下由 Agent 运行的回合。

工作区之外，`[notify] command` 可接任何程序——见[配置](configuration.zh-CN.md#通知触达人类)。

## Gemini CLI、OpenCode、GitHub Copilot、Antigravity CLI — `experimental`

列出来是为了让 `harness integrate --list` 说真话：每个都有公开的 hook 或插件面，但 harness **不**为它们自带新的内核方言。`harness integrate gemini|opencode|copilot|antigravity` 仍会安装共享 skill，且当 **agent-hooks** 或 **agentseam** 在 PATH 上时还会运行 `adapter_wire::wire`（本地 hook → `harness hook auto`，然后运行该适配器的安装器）。Antigravity 只通过 agent-hooks 安装：它的原生 `hooks.json` 需要 JSON stdout 方言、具名分组和 camelCase 载荷，且 exit 2 会被当成执行失败并放行。不会让 agentseam 安装 Antigravity。来自 agent-hooks 的 hook 载荷在 `hooks::normalize_borrowed_payload` 中归一化。级别保持 `experimental`，直到此处记录到针对真实 CLI 的端到端运行。OpenCode 的进程内插件由 agent-hooks 的分阶段插件桥覆盖——不是设置合并。

一次针对 Gemini CLI 0.74.1 与 OpenCode 2.6.5 的共用适配演练（同一个交接任务；借用适配器不在本机 PATH 上，用标注的替身代替）见
[ECO-02](../experiments/eco-02/README.md)。级别保持 `experimental`：没有跑真实 CLI 回合。

## Grok Build 与 CodeBuddy CLI — `experimental`

**Grok Build。** user 范围写入 `~/.grok/hooks/harness.json`，并安装 `~/.grok/skills` 下的 skill。project 范围写入 `.grok/hooks/harness.json`。`~/.grok/hooks` 里的其他文件（包括 Orca 的）保持不动。公开契约接受用 exit 2 拒绝工具和拦住停止。载荷使用 camelCase；harness 把这些键抄到 hook 读取器已有的名字上，并把 Grok 的工具名映射到闸门读取的名字（`run_terminal_command` → `Bash`，`search_replace` → `Edit`）。不可撤销操作会被拒绝并提交请求；Grok 自己的权限提示不算批准。SessionStart 的 stdout 被忽略，放行的 UserPromptSubmit 也会丢掉 stdout，因此会话简报不会经这些 hook 到达。项目 hook 需要目录信任。每回合最多拒绝停止八次。此处没有跑真实 Grok 会话。

**CodeBuddy CLI。** user 范围把 hook 合并进 `~/.codebuddy/settings.json` 并安装 skill。project 范围写入 `.codebuddy/settings.json`。公开契约接近 Claude：exit 2 会拦截，SessionStart 的 stdout 作为上下文。接入后要在 CodeBuddy 的 `/hooks` 面板批准这些条目。上游 hook 仍是 Beta。此处没有跑真实 CodeBuddy 会话。

两者都保持 `experimental`。都没有升到 `documented` 或 `enforced`。

## CC Switch 的其他 Agent 工具

CC Switch 目前管理 19 个工具。`harness integrate --list` 点名每一个。此前列表中缺失的工具在记录到真实闸门之前是 `contract` 或 `experimental`；没有一个仅凭文档就升到 `enforced`。Claude Desktop 是 `coexist`。包括发现、调用、停止、证据和卸载的 measured / documented / unknown 在内的能力矩阵见[生态能力矩阵](ecosystem-capability-matrix.zh-CN.md)。

## 全景、同行、RSI、借用清单

谁拥有哪个平面（内核 vs LoopX vs OpenViking vs RSI vs 同行 harness），以及第五波所说的「变薄封装而不抛弃 LoopX」是什么意思：

- [集成全景](integrations-landscape.zh-CN.md)
- [生态能力矩阵](ecosystem-capability-matrix.zh-CN.md)
- [RSI 适配器草案](rsi-adapter.zh-CN.md)

## 添加工具

一个集成是 `integrations::TOOLS` 中的一个条目（`rust/src/integrations.rs`）：如何检测工具、它读哪些文件，以及哪些动作（hooks 文件、约定块、skill 链接）在哪个范围适用。如果工具拥有能注入文本并拒绝操作的 hook，它无需新的 hook 代码就能达到 `documented`——优先借用适配器而不是新方言。如实说明级别，并在本页写明你验证了什么、怎么验证的。
