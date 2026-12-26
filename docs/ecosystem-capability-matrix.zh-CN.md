# 生态能力矩阵

[English](ecosystem-capability-matrix.md)

Issue [#11](https://github.com/Danceiny/harness/issues/11) 要求 harness 支持 [CC Switch](https://ccswitch.io/en/docs?section=getting-started) 支持的每一种 Agent 软件形态。Issue [#27](https://github.com/Danceiny/harness/issues/27) 要求先给出这张矩阵：发现、调用、停止、证据、卸载——每个单元格标记为**已实测（measured）**、**有文档（documented）**或**未知（unknown）**。

级别沿用[集成](integrations.zh-CN.md)。不会因为 CC Switch 能切换某工具的 provider，就把该工具称为 `enforced`。

调查日期：2026-12-20。本机上的 CC Switch **4.0.58**。19 个工具清单的来源：[CC Switch getting started](https://ccswitch.io/en/docs?section=getting-started) 和 [farion1231/cc-switch](https://github.com/farion1231/cc-switch)。

重新实测的矩阵与一次双版本 Claude Code 实时升级演练（2026-12-22，CC Switch 4.0.59，Claude Code 2.1.352 → 2.1.353）见
[ECO-01](../experiments/eco-01/capability-matrix.zh-CN.md)：该页逐格标明实测 / 文档 / 未知，附版本与原始结果。

一次针对两种自带 hook 的工具的共用适配演练——Gemini CLI 0.74.1 与 OpenCode 2.6.5，均为 `experimental`，走借用适配器路径——见
[ECO-02](../experiments/eco-02/README.md)：同一个交接任务、替身适配器、独立基线未知的成本对照表，以及保留或退出自研的决定。级别保持 `experimental`。

共存工具各司其职：

| 工具 | 负责 | harness 不做 |
|---|---|---|
| CC Switch | 某个别名背后是哪个 provider 和模型 | 写 CC Switch 文件 |
| Orca | 面板、工作树、自己的状态 hook | 把 Orca 的 working/waiting/done 当作完成标准 |
| Claude Desktop | 桌面聊天应用及其 3P 配置 | 复用 Claude Code hook，除非实测证明适用 |

## 如何读一个单元格

| 标记 | 含义 |
|---|---|
| measured | 本仓库在具名版本上跑过，并记录了结果 |
| documented | 工具自己的文档或文件这样说；harness 尚未端到端验证 |
| unknown | 这里没人有能定论的信息来源 |

列说明：

- **发现**——`harness integrate --list` / `doctor` 能看到该工具
- **调用**——harness 可以放进 `[runners.*]` 的无头或打印命令
- **停止**——完成标准未通过时，hook 或外层循环可以拒绝结束
- **证据**——运行可用 `harness prove` / `harness verify` 留存
- **卸载**——`harness integrate --remove` 能收回 harness 放置的东西

## 矩阵

| 工具 | CC Switch | 当前级别 | 发现 | 调用 | 停止 | 证据 | 卸载 |
|---|---|---|---|---|---|---|---|
| Claude Code | Switch | `enforced` | measured: `claude` 2.1.353 on PATH | measured: existing stand-in client run (docs/integrations.md); this round did not spend tokens | measured: hooks exercised end to end in earlier client run; this round replayed the hook dialect offline | measured: evidence ids from `harness prove` | measured: integrate tests restore files |
| Claude Desktop | Switch | `coexist` | measured: `Claude.app` 5.11492.5 | unknown: no harness runner | unknown: desktop hooks not inspected here | unknown | coexist: nothing to uninstall |
| Codex | Switch | `enforced` | measured: `codex-cli` 0.180.0 | measured: `codex exec` with a scripted model (`scripts/codex-gates.py`) | measured: push and stop refused in the same run, once the hooks are trusted | documented: same kernel evidence path | measured: integrate tests |
| Gemini CLI | Switch | `experimental` | measured: `gemini` 0.74.1; `gemini hooks` exists | documented: print mode exists; not driven here | documented: Gemini hooks。ECO-02 之后，`harness integrate gemini` 安装共享 skill；当 agent-hooks 或 agentseam 在 PATH 上时，再走指向 `harness hook auto` 的借用适配器。没有真实 Gemini 回合 | unknown for a live Gemini turn | measured: skill uninstall path in tests；ECO-02 在替身上卸掉了借用适配器 hook |
| Grok Build | Switch | `experimental` | measured: `grok` 1.0.116; app 3.35.11; `~/.grok/hooks` holds Orca JSON | measured: `grok -p` exists on `--help`; live turn not run | documented: 按公开契约写入 `~/.grok/hooks/harness.json`；Orca 的 hook 文件不动。Grok 忽略 SessionStart 的 stdout，简报不会经这条路到达。没有现场闸门 | unknown for a live Grok turn | documented: 卸载收回 `harness.json`；此处未再现场跑 |
| Antigravity CLI | Switch | `experimental` | measured: `agy` 1.6.1; `Antigravity.app`; `~/.gemini/config/hooks.json` present | measured: `agy -p` on `--help`; live turn not run | documented: 原生 hooks.json 未接线（JSON stdout、具名分组、exit 2 会放行）。agent-hooks 在 PATH 上时走借用适配器。没有现场闸门 | unknown | skill 路径；适配器卸载交给 agent-hooks |
| OpenCode | Coexist | `experimental` | measured: `opencode` v2.6.5; plugins dir holds Orca plugins | documented: `opencode run`; not driven here | documented: 进程内插件。`harness integrate opencode` 安装共享 skill；当 agent-hooks 或 agentseam 在 PATH 上时，再走指向 `harness hook auto` 的借用适配器。没有真实 OpenCode 回合 | unknown for a live turn | measured: skill uninstall path |
| OpenClaw | Coexist | `contract` | measured: OpenClaw 2026.6.10; `~/.openclaw/skills` present | documented: `openclaw agent`; not driven here | documented: HOOK.md handlers; not wired | unknown | skill path not yet exercised in a live remove |
| Hermes | Coexist | `contract` | measured: Hermes Agent v1.0.7; `hermes hooks list` ran and reported none configured | documented: `hermes -z`; not driven here | documented: `hermes hooks`; own dialect, not wired | unknown | skill path not yet exercised live |
| Pi | Coexist | `contract` | unknown here: `pi` not on PATH, no `~/.pi` | documented: Pi CLI; not installed here | documented: TypeScript extensions, not harness hooks | unknown | unknown |
| Oh My Pi | Coexist | `contract` | unknown here: not installed | documented: `.omp` layout; not installed here | documented: `hooks/pre` and `hooks/post`; not wired | unknown | unknown |
| MiniMax Code | Coexist | `contract` | measured: MiniMax Code.app present; `minimax` not on PATH | unknown here | unknown here | unknown | documented skill path in existing contract wiring |
| Kimi Code | Coexist | `contract` | measured: `kimi` 2.10.1; `--skills-dir` on `--help` | measured: `kimi -p` on `--help`; live turn not run | documented: hooks in `~/.kimi-code/config.toml`; not wired | unknown | shared skill path |
| DeepSeek Harness (dsh) | Coexist | `contract` | measured: dsh 0.3.0-rc.5 | measured: headless session with a scripted model (2026-12-26) | measured: both gates fire through the Claude bridge of the same version, mounted by hand | measured: earlier probe evidence | project `AGENTS.md` block |
| GitHub Copilot CLI | Hybrid | `experimental` | unknown here: `copilot` not on PATH | documented | documented: Copilot hooks。`harness integrate copilot` 安装共享 skill；当 agent-hooks 或 agentseam 在 PATH 上时，再走指向 `harness hook auto` 的借用适配器。没有真实 Copilot 回合 | unknown | skill path |
| WorkBuddy | Coexist | `contract` | measured: `WorkBuddy.app` present | unknown: desktop app, no CLI probed | unknown | unknown | unknown |
| CodeBuddy CLI | Coexist | `experimental` | measured: `~/.codebuddy` and `CodeBuddy CN.app`; CLI not on PATH。目录在但 CLI 起不来时会如实报告 | unknown here | documented: 按公开契约把 hook 合并进 `~/.codebuddy/settings.json`；需要 `/hooks` 批准；上游仍是 Beta。没有现场闸门 | unknown | documented: 卸载去掉 harness hook，保留外部 hook |
| ZCode | Coexist | `documented` | unknown here: `zcode` not on PATH this round | documented | 按已记录契约安装 hook；此处未重跑真实 ZCode 会话，因此不是 `enforced` | documented | measured: integrate tests。卸载会还原 `hooks.enabled` |
| Qoder CLI | Coexist | `contract` | measured: `qoder` 1.1.89 | documented: `-p`; not driven here | unknown: no harness stop gate | unknown | skill path |

Orca 不在 CC Switch 的 19 个工具里，保持 `coexist`。2026-12-20 的面板探测记录在[集成](integrations.zh-CN.md#orca-与-cc-switch--coexist)。

## 升级演练（两个固定版本的 Claude Code）

本轮没有设定 token 预算，所以演练离线进行：不消耗付费模型回合。

本机已有的固定版本（不是 npm 副本；那些二进制未签名，已被 137 退出杀掉）：

- Claude Code `2.1.301`
- Claude Code `2.1.353`

同一个任务在两个版本上运行，使用临时 `HOME`、`HARNESS_HOME` 和 `CLAUDE_CONFIG_DIR`：

1. 两个二进制各自打印版本号。
2. 植入一个外部 `Stop` hook，然后运行 `harness integrate claude`。
3. 外部 hook 保留不动。每个文件里有 7 个 harness hook 和 1 个 harness `Stop`。
4. 运行同一套 hook 序列：`session-start` 打印简报；`git push --force origin main` 被拒绝（exit 2）；完成标准未通过时 `stop` 被拒绝（exit 2）。
5. 随后两个二进制都用 `-p` 对一个本地替身端点启动，替身返回 401。两者都写入了新的 harness 会话文件（`source: startup`），说明 SessionStart 在真实客户端里运行了。模型回合没有完成：没有设 token 预算，替身拒绝了请求。

| 版本 | 保留外部 hook | harness hook 数 | 拒绝强制推送 | 拒绝停止 | 实时 SessionStart | 证据 |
|---|---|---|---|---|---|---|
| 2.1.301 | yes | 7 | exit 2 | exit 2 | yes, session `bf92d58e-5085-4f10-b6cb-d3cb650195c1` | `E-20261220-c0179a` (`--version`) |
| 2.1.353 | yes | 7 | exit 2 | exit 2 | yes, session `efddb4c8-c8ad-4ccb-9159-c4d381873cf9` | `E-20261220-afa7aa` (`--version`) |

两个版本之间未观察到本任务相关的能力变化。成本：0。回滚：删除临时主目录。没有安装第二个停止权威。

## #11 的适配顺序

1. 保持 Claude Code `enforced`。在此处记录到真实 ZCode 会话之前，ZCode 保持 `documented`。卸载会还原 `hooks.enabled`。不要在 Orca 或任何同类 harness 旁边再加第二个停止权威。
2. Codex：闸门已在真实客户端里触发。更新 Codex 后重跑 `scripts/codex-gates.py`。
3. 当 agent-hooks 或 agentseam 在 PATH 上时，为 Gemini CLI、OpenCode、Copilot、Antigravity 借用适配器——这些工具已有 hook。Grok Build 与 CodeBuddy 按公开契约写入 hook。不要为每个厂商在内核里长出一套新方言。在记录到现场闸门之前，级别保持 `experimental`。
4. Kimi Code、Hermes、OpenClaw、Pi、Oh My Pi、MiniMax、Qoder、dsh、WorkBuddy 保持 `contract` + `harness drive`，直到记录到真实闸门。
5. Claude Desktop 保持 `coexist`。CC Switch 继续负责 provider 切换。

## 一个不要做的功能

**不要**重建 CC Switch。Provider 切换、本地路由、聚合、托盘图标和用量统计都属于 CC Switch。harness 按别名（`opus`、`haiku`、……）路由，从不写 `~/.cc-switch`。

依赖：机器上有 CC Switch 4.x，或用户自己编辑 Agent 工具的 provider 文件。授权：切换 provider 可能花钱；这仍然是人类决定。harness 不得调用 CC Switch 来切换 provider。

第二个避免项：不要 vendor `agent-hooks` / `agentseam`。它们在 PATH 上时借用即可。
