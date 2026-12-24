# ECO-01 生态能力矩阵（实测，2026-12-22）

[English](capability-matrix.md)

**当前级别（2026-12-23）**：这份 2026-12-22 的实测单元格保持当天记录不变，包括把 ZCode 标为 `enforced`。当前代码与文档把 ZCode 称为 `documented`，因为没有重跑真实 ZCode 会话，且先前卸载把 `hooks.enabled` 留在 true。`harness doctor` 现在在能读到 Claude Code 的 `disableAllHooks` 设置时报告它。当前代码与文档把 Grok Build、Antigravity 和 CodeBuddy 称为 `experimental`；这三行仍是 2026-12-22 的实测记录。当前代码按公开契约把 Grok Build 与 CodeBuddy 接成 `experimental`。Antigravity 的原生 `hooks.json` 未接线；当 agent-hooks 在 PATH 上时使用借用适配器，级别仍是 `experimental`。OpenCode 与 GitHub Copilot 为 `experimental`。它们的 Stop 并不是简单接上。当前代码安装共享 skill，并且只在 agent-hooks 或 agentseam 位于 PATH 上时使用借用适配器。这 19 个工具的支持并不相同。没有把任何工具升到 `enforced`。

**Current state (2026-12-23):** the 2026-12-22 measured cells stay as that day's record, including ZCode marked `enforced`. Current code and docs call ZCode `documented`, because no live ZCode session was re-run and earlier removal left `hooks.enabled` true. `harness doctor` now reports Claude Code `disableAllHooks` when it can read that setting. Current code and docs call Grok Build, Antigravity, and CodeBuddy `experimental`; those ECO-01 rows remain the 2026-12-22 measurement. Current code wires Grok Build and CodeBuddy as `experimental` from their published contracts. Antigravity's native `hooks.json` is unwired; the borrowed adapter is used when agent-hooks is on PATH, and Antigravity stays `experimental`. OpenCode and GitHub Copilot are `experimental`. Their Stop is not simply wired. Current code installs the shared skill, and uses the borrowed adapter only when agent-hooks or agentseam is on PATH. These nineteen tools are not equally supported. No tool was raised to `enforced`.

**main 上的当前状态（2026-12-24，main ec499cd，harness 0.2.8）**：演练里有两个 hook 探针现在给出不同结果，两处都是有意的改动。2026-12-22 的单元格与 `results/2.1.35{2,3}/summary.json` 保持当天实测不变。(1) Stop 闸门不再因为 `stop_hook_active` 已置位就放行：它照样拒绝，exit 2（演练记录 exit 0）。自 6c6c91c 起一个回合里的每次停止都同样评判，只有停止上限才会把回合交还给人（`[stop] max_blocks_without_progress`、`max_blocks_same_gaps`、`max_blocks_per_turn`）。(2) 交互态 `git push --force origin main` 不再返回 `permissionDecision: ask`（演练记录 `ask`）。自 94c1b5b 起强制推送受保护分支是红线（数据丢失），红线从不走工具自带的权限提示。自 3b5a994 起红线在 agent 提交 `harness auth plan` 之前一律拒绝（exit 2），之后才问人。不是红线的动作在有人在场时仍走原生提示。复测用的是 `run.py` 自己的探针代码跑当前二进制，没有运行 Claude Code 二进制：headless 强制推送 exit 2，外部 hook 保留，`--remove` 逐字节恢复 `settings.json`。同一二进制上 `roundtrip.py` 的临时副本还显示 ZCode 的 `--remove` 现在会恢复 `hooks.enabled`（03d6400）：24/24 个工具逐字节恢复。`results/roundtrip.json` 保留 2026-12-22 那次运行。

**Current state on main (2026-12-24, main ec499cd, harness 0.2.8):** two hook probes of the drill now give a different answer, both on purpose. The 2026-12-22 cells and `results/2.1.35{2,3}/summary.json` keep what was measured that day. (1) The Stop gate no longer lets a stop through because `stop_hook_active` is set: it refuses again, exit 2 (drill: exit 0). Since 6c6c91c every stop of a turn is judged alike, and only the stop limits hand the turn back to the human (`[stop] max_blocks_without_progress`, `max_blocks_same_gaps`, `max_blocks_per_turn`). (2) An interactive `git push --force origin main` no longer gets `permissionDecision: ask` (drill: `ask`). Since 94c1b5b force-pushing a protected branch is a red line (data loss), and a red line never uses the tool's own permission prompt. Since 3b5a994 a red line is refused (exit 2) until the agent files `harness auth plan`; only then is the human asked. An action that is not a red line still gets the native prompt when a person is present. Re-measured with `run.py`'s own probe code on the current binary, without running a Claude Code binary: headless force-push exit 2, foreign hooks kept, `--remove` restores `settings.json` byte for byte. A scratch run of `roundtrip.py` on the same binary also shows that ZCode `--remove` now restores `hooks.enabled` (03d6400): 24/24 tools are restored byte for byte. `results/roundtrip.json` keeps the 2026-12-22 run.

Issue [#11](https://github.com/Danceiny/harness/issues/11) 要求 harness 覆盖 [CC Switch](https://github.com/farion1231/cc-switch) 管理的每一种 Agent 工具；issue
[#27](https://github.com/Danceiny/harness/issues/27) 要求先给出这张矩阵并实测一次上游升级。本页是
[文档级矩阵](../../docs/ecosystem-capability-matrix.zh-CN.md)（2026-12-20 由 PR #40 调查）的**实测**版本：
每个单元格都标明 **measured（实测）**（本仓库在下面写的版本上实际跑过）、**documented（有文档）**（工具自己的文档如此说，harness 未端到端验证）或 **unknown（未知）**（这里没有可定论的信息来源）。
级别沿用 [integrations.zh-CN.md](../../docs/integrations.zh-CN.md) 的定义；不会因为 CC Switch 能切换某工具的 provider 就把它称为 `enforced`。

- 调查日期：2026-12-22。机器：负责人的 Mac（darwin arm64），只读盘点。
- CC Switch **4.0.59**（`/Applications/CC Switch.app`，bundle id `com.ccswitch.desktop`）。
  19 个工具清单的来源：[ccswitch.io getting started](https://ccswitch.io/en/docs?section=getting-started)
  和 CC Switch README（`farion1231/cc-switch` main @ `bada572955`，“One App, Nineteen Tools”）。
- 实测的 harness 二进制：本分支构建的 harness 0.2.0（`target/debug/harness`）。
- 原始事实：[`results/inventory.json`](results/inventory.json)（存在性、版本、hook 归属、CC Switch 数据库计数）、
  [`results/roundtrip.json`](results/roundtrip.json)（每个工具在临时 home 中的接入/卸载往返）、
  [`results/2.1.352/summary.json`](results/2.1.352/summary.json) 与 [`results/2.1.353/summary.json`](results/2.1.353/summary.json)（升级演练）。

## 如何读一个单元格

| 标记 | 含义 |
|---|---|
| **measured** | 本仓库在 2026-12-22 于具名版本上实际跑过并记录了结果 |
| **documented** | 工具自己的文档或公开契约如此说；harness 未端到端验证 |
| **unknown** | 这里没人有能定论的信息来源 |

列说明：**发现**（`harness integrate --list` / `harness doctor` 在本机找到该工具）、
**调用**（harness 可放进 `[runners.*]` 或直接调用的无头命令）、**停止**（DoD 未通过时 hook 或外层循环拒绝结束）、
**证据**（运行可用 `harness prove` / `harness verify` 留存）、**卸载**（`harness integrate --remove` 收回 harness 放置的东西）。

## 共存工具：各司其职

| 工具 | 负责 | harness 不做 |
|---|---|---|
| CC Switch 4.0.59 | 某个模型别名背后是哪个 provider 和模型；`127.0.0.1:15721` 上的本地路由/故障转移；自己的 `~/.cc-switch` 数据库 | 写 CC Switch 文件或切换 provider（实测：harness 仅以只读方式读取数据库做本次盘点） |
| Orca 1.4.316 | 面板、工作树、自己的状态 hook 与插件；working/waiting/done 只是 UI 状态 | 把 Orca 状态当作完成标准；移除或改写 Orca 的 hook（实测：Claude 设置里 16 条 Orca 命令、Codex `hooks.json` 里 9 条、Grok hook 文件里 10 条，`harness integrate claude` 全部原样保留） |
| Claude Desktop 19.39161.7 | 桌面聊天应用及其 3P 配置 | 复用 Claude Code hook 或写它的文件 |
| harness | 任务记录、DoD、授权、证据、停止门、日志 | provider 路由、聊天界面、把转录当真相 |

## 矩阵（19 个 CC Switch 工具 + 共存工具）

下表实测行来自：用临时 `HARNESS_HOME` 运行 `harness integrate --list` 与 `harness doctor`；存在性/版本探测（`inventory.py`）；临时接入→卸载往返（`roundtrip.py`）；以及双版本 Claude Code 演练（`run.py`）。

| 工具 | CC Switch 模式 | harness 级别 | 发现 | 调用 | 停止 | 证据 | 卸载 |
|---|---|---|---|---|---|---|---|
| Claude Code | Switch | `enforced` | **实测**：`claude` 2.1.353（`~/.local/bin/claude`）；`~/.local/share/claude/versions/` 下有 2.1.351/2.1.352/2.1.353；brew 2.1.288；`integrate --list` 列出 | **实测**：headless `claude -p --output-format stream-json --include-hook-events` 在 2.1.352 与 2.1.353 上跑同一真实任务；hook 生效；模型编辑并 `harness dod check` 通过 | **实测**：Stop hook 在 DoD 未完成时拒绝（exit 2），`stop_hook_active` 时放行（exit 0）；实时会话在 brief 里看到在办任务；两次运行 0 次 stop 拦截；1 个 harness Stop 与外部 Stop 并存 | **实测**：`harness dod check` 记录 `E-20261222-c11364`（2.1.352）与 `E-20261222-66d056`（2.1.353）；`SessionEnd` 保留转录（142,295 B / 161,804 B） | **实测**：临时 `harness integrate claude --remove` 逐字节恢复 `settings.json`，删除 `CLAUDE.md` 与 `skills/harness`；非人进程被拒（exit 4） |
| Claude Desktop | Switch | `coexist` | **实测**：`Claude.app` 19.39161.7（`com.anthropic.claudefordesktop`） | **未知**：无 harness runner，未驱动 | **未知**：未检查或实测桌面 hook | **未知** | **实测**：没有可安装项；接入/卸载均为空操作（往返 exit 0） |
| Codex | Switch | `documented` | **实测**：`codex-cli` 0.177.4（`~/.local/bin/codex`）；brew 0.160.0；`~/.codex/hooks.json` 有 6 条 harness + 9 条 Orca 命令；`integrate --list` 列出 | **有文档**：`codex exec` 无头可用；WORKER-01 模式在 2026-12-21 实跑过；本轮未重跑 | **有文档**：6 个 hook 写入 `~/.codex/hooks.json`（含 1 个 Stop），与 9 个 Orca hook 并存；本轮未重跑实时 E2E；Codex `/hooks` 信任需人工确认 | **有文档**：同一内核证据路径（`harness prove`） | **实测**：临时往返保留外部 hook，逐字节恢复 `hooks.json` 与 `AGENTS.md` |
| Gemini CLI | Switch | `experimental` | **实测**：`gemini` 不在 PATH，`~/.gemini` 不存在（本机未安装）；`integrate --list` 列出 | **有文档**：存在 print 模式；未装借用适配器 | **有文档**：Gemini hook 存在；无适配器时 harness 只写共享 skill | 实时回合**未知** | **实测**：临时接入写入 `~/.agents/skills/harness/SKILL.md`；卸载恢复 |
| Grok Build | Switch | `experimental` | **实测**：`grok` 1.0.116（`d45bc0d81417`，`~/.grok/bin/grok`；下载目录有 1.0.112 与 1.0.116）；`~/.grok/hooks/orca-status.json` 有 10 条 Orca hook、0 条 harness hook | **仅实测 --help**：`grok --help` 列出 `grok -p`（`--single`、`--output-format`）；未跑实时回合 | **有文档**：Grok hook 事件存在（Orca 文件使用 SessionStart/Stop/PreToolUse/…）；harness 未接入 | 实时 Grok 回合**未知** | **实测**：临时接入只写 skill；卸载恢复 |
| OpenCode | Coexist | `experimental` | **实测**：`opencode` 1.19.5（`~/.opencode/bin/opencode`）；`~/.config/opencode/plugins/` 有 Orca 插件（`orca-opencode-status.js`、`orca-opencode-status-tui`）；PATH 上无借用适配器 | **仅实测 --help**：`opencode run` 存在（`opencode run --help`）；未驱动 | **有文档**：进程内插件；harness 未接入 | 实时回合**未知** | **实测**：临时接入写入 `~/.agents/skills/harness/SKILL.md`；卸载恢复 |
| OpenClaw | Coexist | `contract` | **实测**：本机未安装（`openclaw` 不在 PATH，`~/.openclaw` 不存在） | **有文档**：`openclaw agent`；未驱动 | **有文档**：HOOK.md 处理器；未接入 | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| Hermes | Coexist | `contract` | **实测**：`~/.hermes` 存在；`hermes` 不在 PATH，但 `~/.hermes/hermes-agent/hermes` 打印 `Hermes Agent v0.21.3 (2026.9.14) · upstream 6159bf4d`；`--help` 因 `ModuleNotFoundError: No module named 'dotenv'` 退出 | **实测**：本机安装的 Hermes 无法启动 CLI（缺 `dotenv` Python 模块）；无无头运行 | **有文档**：Hermes 有自己的 hook 方言；未接入 | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| Pi | Coexist | `contract` | **实测**：`pi` 不在 PATH；`~/.pi/agent` 存在，带 Orca 扩展（`orca-agent-status.ts`、`orca-prefill.ts`、`orca-titlebar-spinner.ts`）与 skills | **有文档**：Pi CLI；本机未安装 | **有文档**：TypeScript 扩展；不是 harness hook | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| MiniMax Code | Coexist | `contract` | **实测**：`MiniMax Code.app` 3.1.28（`com.minimax.agent`）；`~/.minimax` 存在；`minimax` 不在 PATH | **未知**：桌面应用，未探测 CLI | **未知**：此界面无 harness hook | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| Kimi Code | Coexist | `contract` | **实测**：`kimi` 不在 PATH；`~/.kimi-code` 不存在；`~/.kimi/agentgw` 存在（`auth`、`headless`、`web`）；`Kimi.app` 3.2.33 存在 | **有文档**：记录有 `kimi -p`；未驱动 | **有文档**：Kimi 自有配置中的 hook；未接入 | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| DeepSeek Harness (dsh) | Coexist | `contract` | **实测**：`dsh` 不在 PATH；`~/.dsh` 存在，含 `profiles/headless`；`@deepseek-ai/dsh` 模块是指向已删除 pnpm 临时目录的坏符号链接（0.1.5-rc.1 路径）——本机 CLI 无法启动 | 本轮**未知**：二进制缺失；2026-12-20 早先探测（dsh 0.3.0-rc.4）实时回合停在配额 | **有文档**：官方 Claude/Codex 桥；未接入；2026-12-20 桥启动失败 | **早先实测**（2026-12-20 探测证据） | **实测**：临时仓库写入并移除项目 `AGENTS.md` 块，外部 `AGENTS.md` 内容保留 |
| Antigravity | Switch | `experimental` | **实测**：`agy` 不在 PATH；`~/.gemini/antigravity-cli` 不存在；无应用 | **有文档**：`agy -p`；本机未安装 | **有文档**：`hooks.json`；未接入 | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| Oh My Pi | Coexist | `contract` | **实测**：`omp` 不在 PATH；`~/.omp` 不存在 | **有文档**：`.omp` 布局；未安装 | **有文档**：`hooks/pre` 与 `hooks/post`；未接入 | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| GitHub Copilot CLI | Hybrid | `experimental` | **实测**：`copilot` 不在 PATH；`~/.copilot` 不存在 | **有文档**：Copilot CLI；本机未安装 | **有文档**：有 hook 文档；未接入 | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| WorkBuddy | Coexist | `contract` | **实测**：`WorkBuddy.app` 5.13.2（`com.tencent.workbuddy.mac`）；`~/.workbuddy` 存在；PATH 上无 CLI | **未知**：桌面应用，未探测 CLI | **未知** | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| CodeBuddy CLI | Coexist | `experimental` | **实测**：`~/.codebuddy` 存在；`~/.codebuddy/bin/buddycn` 是指向缺失的 `CodeBuddy CN.app` 的坏符号链接；`codebuddy` 不在 PATH | 本轮**未知**：二进制缺失 | **有文档**：CodeBuddy hooks beta；未接入 | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| ZCode | Coexist | `enforced` | **实测**：`ZCode.app` 4.2.1（`dev.zcode.app`）；`zcode` 不在 PATH；`~/.zcode/cli/config.json` 已有 5 条 harness hook（`enabled=true`，来自早先的 `harness integrate zcode`）；`integrate --list` 列出 | **有文档**：`-p` 存在；本轮未驱动 | **有文档**：接入 5 个事件（简报、提示、tool 前/后、停止；每回合 Stop 最多拒绝 3 次）；本轮未重跑实时 ZCode | **有文档**：同一内核路径 | **实测**：临时接入在外部 Stop 旁写入 5 个 hook 并设 `hooks.enabled=true`；卸载移除 harness hook、保留外部 Stop——但 `hooks.enabled` 仍为 `true`（不是逐字节恢复，见限制） |
| Qoder CLI | Coexist | `contract` | **实测**：`Qoder.app` 0.6.9（`com.qoder.app`）；`~/.qoder` 存在；`qoder` 不在 PATH；`~/.qoder/entry/qoder --version` 以 127 退出 “Qoder CLI is not installed” | **有文档**：`-p`；未驱动 | **未知**：无 harness 停止门 | **未知** | **实测**：临时 skill 安装/卸载恢复 |
| Orca（不在 CC Switch 19 内） | — | `coexist` | **实测**：`Orca.app` 1.4.316；`~/.orca/agent-hooks/` 有 `claude-hook.sh`、`codex-hook.sh`、`grok-hook.sh`、`claude-statusline.sh` | **实测**：当前会话运行在 Orca 下（`ORCA_APP_VERSION` 1.4.316，pane 环境变量已设）；不是 harness runner | **实测**：Orca hook 装在 Claude（16）、Codex（9）、Grok（10）且 harness 原样保留；Orca 不以 DoD 为闸——无双重停止门 | **实测**：harness 会话记录里没有 Orca 的停止决定；证据只来自 harness | **实测**：`harness integrate --remove` 不动 Orca hook（往返：外部 hook 保留） |
| CC Switch（不在 CC Switch 19 内） | — | `coexist` | **实测**：应用 4.0.59；`~/.cc-switch/cc-switch.db` 有 `claude` 7、`claude-desktop` 6、`codex` 6、`zcode` 4、`gemini` 2、`copilot` 1 条 provider 行；代理监听 `127.0.0.1:15721` | **实测**：演练的模型调用经本地代理到达模型；harness 按别名路由（Claude 设置里 `opus`/`sonnet`/`haiku` → `ccs-claude-openai--claude-fable-5.2[1m]`） | **未知 / 不归 harness**：CC Switch 无停止门，也不碰 harness hook | **未知**：用量统计属于 CC Switch | **实测**：无需安装（往返空操作）；harness 从不写 `~/.cc-switch` |

## 自 2026-12-20 文档矩阵以来的变化

1. **实测、实时**：Claude Code 2.1.352 与 2.1.353 通过已安装 hook 跑同一真实任务；两个版本都保留外部 Stop hook、注入简报、拒绝未完成 DoD、记录证据并关闭 DoD（`experiments/eco-01/results/`）。文档矩阵此前只有离线回放，且没有完成的模型回合。
2. **实测上游行为变化（2.1.352 → 2.1.353）**：Claude Code 2.1.353 的更新日志写明用户设置里的 `disableAllHooks` 现在优先于项目 `.claude/settings.json`（以及 `settings.local.json`），而 2.1.352 允许项目里的 `disableAllHooks: false` 覆盖它。对本地 401 替身端点零模型花费复现：`user: true + project: false` 在 2.1.352 触发两个 SessionStart hook，在 2.1.353 一个也不触发；仅 `user: true` 时两版都不触发。对 harness 的影响：用户若在 `~/.claude/settings.json` 设 `disableAllHooks: true`，从 2.1.353 起会静默 harness 的 Claude hook。**2026-12-22 的发现**：当时 `harness doctor` 尚未检查该键（本次未添加，见 README）。当前以页首「当前级别」为准。
3. **实测卸载不对称**：每个临时往返都逐字节恢复外部文件，唯独 ZCode 在卸载后 `hooks.enabled` 仍为 `true`（接入时的已记录副作用，但未恢复）。没有引入双重停止门：Claude 设置里 2 个 Stop 条目，一个外部（放行）一个 harness。
4. **存在性刷新**：CC Switch 4.0.59（原 4.0.58）、Orca 1.4.316、Claude Code 2.1.353、codex-cli 0.177.4、grok 1.0.116、opencode 1.19.5、ZCode 4.2.1、Claude.app 19.39161.7、MiniMax Code 3.1.28、WorkBuddy 5.13.2、Qoder.app 0.6.9、Hermes v0.21.3。Hermes CLI 在本机启动失败（缺 `dotenv`）；CodeBuddy 的 `buddycn` shim 与 dsh 模块是坏符号链接。
5. **CC Switch 数据库证据**：六种 app type 都有 provider 行；本地代理在 `127.0.0.1:15721` 运行并承载了本次演练的模型调用。
