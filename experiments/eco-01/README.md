# ECO-01 · 为 #11 建能力矩阵，实测一次上游升级（issue #27）

**当前级别（2026-12-23）**：下面 2026-12-22 的实测单元格保持当天记录不变，包括把 ZCode 标为 `enforced`。当前代码与文档把 ZCode 称为 `documented`，因为没有重跑真实 ZCode 会话，且先前卸载把 `hooks.enabled` 留在 true。`harness doctor` 现在在能读到 Claude Code 的 `disableAllHooks` 设置时报告它。当前代码与文档把 Grok Build、Antigravity 和 CodeBuddy 称为 `experimental`；这三行仍是 2026-12-22 的实测记录。当前代码按公开契约把 Grok Build 与 CodeBuddy 接成 `experimental`。Antigravity 的原生 `hooks.json` 未接线；当 agent-hooks 在 PATH 上时使用借用适配器，级别仍是 `experimental`。OpenCode 与 GitHub Copilot 为 `experimental`。它们的 Stop 并不是简单接上。当前代码安装共享 skill，并且只在 agent-hooks 或 agentseam 位于 PATH 上时使用借用适配器。这 19 个工具的支持并不相同。没有把任何工具升到 `enforced`。

**Current state (2026-12-23):** the 2026-12-22 measured cells stay as that day's record, including ZCode marked `enforced`. Current code and docs call ZCode `documented`, because no live ZCode session was re-run and earlier removal left `hooks.enabled` true. `harness doctor` now reports Claude Code `disableAllHooks` when it can read that setting. Current code and docs call Grok Build, Antigravity, and CodeBuddy `experimental`; those ECO-01 rows remain the 2026-12-22 measurement. Current code wires Grok Build and CodeBuddy as `experimental` from their published contracts. Antigravity's native `hooks.json` is unwired; the borrowed adapter is used when agent-hooks is on PATH, and Antigravity stays `experimental`. OpenCode and GitHub Copilot are `experimental`. Their Stop is not simply wired. Current code installs the shared skill, and uses the borrowed adapter only when agent-hooks or agentseam is on PATH. These nineteen tools are not equally supported. No tool was raised to `enforced`.

**main 上的当前状态（2026-12-24，main ec499cd，harness 0.2.8）**：演练里有两个 hook 探针现在给出不同结果，两处都是有意的改动。2026-12-22 的单元格与 `results/2.1.35{2,3}/summary.json` 保持当天实测不变。(1) Stop 闸门不再因为 `stop_hook_active` 已置位就放行：它照样拒绝，exit 2（演练记录 exit 0）。自 6c6c91c 起一个回合里的每次停止都同样评判，只有停止上限才会把回合交还给人（`[stop] max_blocks_without_progress`、`max_blocks_same_gaps`、`max_blocks_per_turn`）。(2) 交互态 `git push --force origin main` 不再返回 `permissionDecision: ask`（演练记录 `ask`）。自 94c1b5b 起强制推送受保护分支是红线（数据丢失），红线从不走工具自带的权限提示。自 3b5a994 起红线在 agent 提交 `harness auth plan` 之前一律拒绝（exit 2），之后才问人。不是红线的动作在有人在场时仍走原生提示。复测用的是 `run.py` 自己的探针代码跑当前二进制，没有运行 Claude Code 二进制：headless 强制推送 exit 2，外部 hook 保留，`--remove` 逐字节恢复 `settings.json`。同一二进制上 `roundtrip.py` 的临时副本还显示 ZCode 的 `--remove` 现在会恢复 `hooks.enabled`（03d6400）：24/24 个工具逐字节恢复。`results/roundtrip.json` 保留 2026-12-22 那次运行。

**Current state on main (2026-12-24, main ec499cd, harness 0.2.8):** two hook probes of the drill now give a different answer, both on purpose. The 2026-12-22 cells and `results/2.1.35{2,3}/summary.json` keep what was measured that day. (1) The Stop gate no longer lets a stop through because `stop_hook_active` is set: it refuses again, exit 2 (drill: exit 0). Since 6c6c91c every stop of a turn is judged alike, and only the stop limits hand the turn back to the human (`[stop] max_blocks_without_progress`, `max_blocks_same_gaps`, `max_blocks_per_turn`). (2) An interactive `git push --force origin main` no longer gets `permissionDecision: ask` (drill: `ask`). Since 94c1b5b force-pushing a protected branch is a red line (data loss), and a red line never uses the tool's own permission prompt. Since 3b5a994 a red line is refused (exit 2) until the agent files `harness auth plan`; only then is the human asked. An action that is not a red line still gets the native prompt when a person is present. Re-measured with `run.py`'s own probe code on the current binary, without running a Claude Code binary: headless force-push exit 2, foreign hooks kept, `--remove` restores `settings.json` byte for byte. A scratch run of `roundtrip.py` on the same binary also shows that ZCode `--remove` now restores `hooks.enabled` (03d6400): 24/24 tools are restored byte for byte. `results/roundtrip.json` keeps the 2026-12-22 run.

**结论**：按 `docs/integrations.md` 的分级盘点了 CC Switch 当前支持的 19 个工具（另加 Orca、CC Switch 两个共存工具），每个单元格标明实测 / 文档 / 未知，见 [capability-matrix.md](capability-matrix.md)（中文：[capability-matrix.zh-CN.md](capability-matrix.zh-CN.md)）。选 RSI 已在用的 **Claude Code CLI** 做了真实升级演练：两个固定版本 **2.1.352** 与 **2.1.353**（本机已签名的原生二进制，sha256 见下）在同一临时机器里跑**同一个真实任务**（把 `retry.backoff` 封顶 8 秒），两版都：保留原有外部 `Stop`/`SessionStart` hook、合并 7 个 harness hook、拒绝未完成 DoD 的停止（exit 2）、`stop_hook_active` 时放行（exit 0）、注入带在办任务的简报、实时调用 `harness dod check` 记证据并关闭任务、无双重停止门；回退与卸载也实测通过。**实测发现一处上游行为变化**：2.1.353 起用户设置 `disableAllHooks: true` 优先于项目 `.claude/settings.json`（2.1.352 会被项目 `false` 覆盖）——对 harness 的含义是用户关掉 hooks 时 harness 的 Claude hook 从 2.1.353 起会被静默。**2026-12-22 的发现**：当时 `harness doctor` 不检查该键。当前以页首「当前级别」为准。

## 范围与来源

| 项 | 值 |
|---|---|
| 日期 / 机器 | 2026-12-22，负责人的 Mac（darwin arm64），只读盘点 |
| CC Switch | 4.0.59（`/Applications/CC Switch.app`，bundle id `com.ccswitch.desktop`）；19 个工具清单来自 [ccswitch.io getting started](https://ccswitch.io/en/docs?section=getting-started) 与 `farion1231/cc-switch` README（main @ `bada572955`，2026-12-22） |
| harness | 本分支构建的 0.2.0（`target/debug/harness`） |
| 原始事实 | `results/inventory.json`（存在性、版本、hook 归属、CC Switch 库只读计数）、`results/roundtrip.json`（24 个工具的接入/卸载往返）、`results/2.1.352/`、`results/2.1.353/`（演练）、`results/drill-index.json` |
| 第三方文档 | [Claude Code CHANGELOG](https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md)（2.1.352 / 2.1.353 条目）、[CC Switch README](https://github.com/farion1231/cc-switch/blob/main/README.md) |

## 能力矩阵（摘要）

完整表格（19 个 CC Switch 工具 + Orca + CC Switch，逐格 measured / documented / unknown）在
[capability-matrix.md](capability-matrix.md) / [capability-matrix.zh-CN.md](capability-matrix.zh-CN.md)。要点：

- **发现（实测）**：`harness integrate --list` 列出 19 个 CC Switch 工具 + `agents`、`loopx`、`openviking`、`orca`、`cc-switch`、`key` 共 25 项。本机实际存在的 CLI：`claude` 2.1.353、`codex` 0.177.4、`grok` 1.0.116、`opencode` 1.19.5、`loopx` 2.3.0；桌面应用：CC Switch 4.0.59、Orca 1.4.316、Claude.app 19.39161.7、ZCode 4.2.1、MiniMax Code 3.1.28、WorkBuddy 5.13.2、Qoder.app 0.6.9、Kimi.app 3.2.33。
- **本机装了但 CLI 起不来（实测）**：Hermes（`~/.hermes/hermes-agent/hermes --version` 打印 `Hermes Agent v0.21.3 (2026.9.14) · upstream 6159bf4d`，但 `--help` 缺 `dotenv` Python 模块）；dsh（`@deepseek-ai/dsh` 是指向已删 pnpm 临时目录的坏链接）；CodeBuddy（`~/.codebuddy/bin/buddycn` 坏链接到缺失的 app）；Qoder CLI（`~/.qoder/entry/qoder --version` exit 127 “Qoder CLI is not installed”）。
- **未安装（实测不在 PATH/目录）**：Gemini CLI、OpenClaw、Oh My Pi、GitHub Copilot CLI、Antigravity。
- **停止门（2026-12-22 实测摘要）**：只有 Claude Code（实测）与 ZCode（文档 + 早先实测，本轮未重跑）有 harness Stop hook；Codex 为 documented（6 hook 已写入 `~/.codex/hooks.json`，与 9 条 Orca hook 并存，本轮未重跑）；其余工具为 contract / experimental / unknown，靠 `harness drive` 外层循环。当前接线以后来的页首说明为准。
- **卸载（实测）**：24 个工具的临时 `integrate` → `integrate --remove` 往返，外部文件全部逐字节恢复，**唯独 ZCode** 在接入时把 `hooks.enabled` 从 `false` 设为 `true`，卸载后仍为 `true`（`capability-matrix.md` 已标出）。
- **共存职责边界**：CC Switch 负责别名背后的 provider/模型与本地路由（`127.0.0.1:15721`，库里有 `claude` 7、`claude-desktop` 6、`codex` 6、`zcode` 4、`gemini` 2、`copilot` 1 条 provider 行），harness 只读别名、不写 `~/.cc-switch`；Orca 负责面板/worktree/状态 hook（Claude 设置 16 条、Codex 9 条、Grok 10 条 Orca 命令，harness 原样保留），其 working/waiting/done 是 UI 状态，**不是** Definition of Done；Claude Desktop 保持 `coexist`。

## 升级演练（Claude Code 2.1.352 → 2.1.353）

**两个固定版本**（`~/.local/share/claude/versions/` 下已签名的原生二进制，`codesign --verify --deep --strict` 通过）：

| 版本 | 路径 | sha256 |
|---|---|---|
| 2.1.352 | `~/.local/share/claude/versions/2.1.352` | `366bea1a9845844a54b928f99fb746a1c1924c3eaceac684b9f601e7a65d5148` |
| 2.1.353 | `~/.local/share/claude/versions/2.1.353` | `c4b5965ddbc5a048f030e4a4ffc7afe572c85de113ecaf26f1ed1dbe2b125de5` |

**同一真实任务**（`fixture/retry.py` + `fixture/check.sh` + `prompt.txt`）：在各自独立的临时机器（`/tmp/eco01-drill/<version>/` 下的 `HOME`、`HARNESS_HOME`、`CLAUDE_CONFIG_DIR`，**从不触碰真实 `~/.claude`、`~/.harness`**）里：
1. 先植入外部 hook（`foreign-stop.sh` 监听 `SessionStart` 与 `Stop`，记录后放行），再跑 `harness integrate claude`；
2. 用安装好的 hook 命令做确定性探针：DoD 未完成时 `Stop` 拒绝（exit 2）；`stop_hook_active: true` 时放行（exit 0）；`PreToolUse` 对 `git push --force origin main` 在 headless（`CLAUDE_CODE_ENTRYPOINT=sdk`）下拒绝（exit 2），交互态返回 `permissionDecision: ask`；
3. 真实模型回合：`claude -p --model ccs-claude-openai--deepseek-v4.1-flash-1214[1m] --tools "Read Write Edit Glob Grep Bash" --allowedTools Bash --permission-mode acceptEdits --output-format stream-json --verbose --include-hook-events --max-turns 12 --max-budget-usd 0.40 --session-id <uuid> <prompt>`，模型改 `retry.py`、跑 `harness dod check`、`harness checkpoint`、`harness inbox triage M-1`、`harness done`；
4. 运行后检查 DoD、证据、会话/转录、journal、hook 事件；2.1.353 之后用 2.1.352 二进制在同一临时机器里再跑一次小会话（回退探针）；最后在临时机器的副本上测 `integrate claude --remove`（含“非人进程被拒 exit 4”）。

| 项 | 2.1.352 | 2.1.353 |
|---|---|---|
| 外部 hook 保留 | 是（SessionStart + Stop 各 1，`foreign.log` 记录 `session-start`、`stop`） | 是（同左） |
| harness hook 数 | 7（1 个 Stop；事件：SessionStart/UserPromptSubmit/PreToolUse/PostToolUse/Stop/PreCompact/SessionEnd） | 7（同左） |
| 双重停止门 | 无：`Stop` 共 2 条目（1 外部放行 + 1 harness） | 无（同左） |
| 探针：Stop 拒绝未完成 DoD | exit 2 | exit 2 |
| 探针：`stop_hook_active` 放行 | exit 0 | exit 0 |
| 探针：headless 强制推送 | exit 2（`Not run: this cannot be undone …`，生成授权请求） | exit 2（同左） |
| 探针：交互态强制推送 | `permissionDecision: ask` | `permissionDecision: ask` |
| 实时回合 | exit 0，`success`，8 轮，27.9 s | exit 0，`success`，11 轮，41.2 s |
| 实时 hook 响应 | SessionStart 2、UserPromptSubmit 2、PreToolUse 12、PostToolUse 11、PostToolUseFailure 1、Stop 2（放行 2 / 拦截 0）；brief 含 `Task in hand` | SessionStart 2、UserPromptSubmit 2、PreToolUse 17、PostToolUse 16、PostToolUseFailure 1、Stop 2（放行 2 / 拦截 0）；brief 含 `Task in hand` |
| 任务关闭 | `done`，DoD 8/8，`verify` + `D1` 证据 `E-20261222-c11364`（`sh check.sh`，exit 0） | `done`，DoD 8/8，`verify` + `D1` 证据 `E-20261222-66d056`（`sh check.sh`，exit 0） |
| 转录保留 | 是（142,295 B） | 是（161,804 B） |
| 费用（`total_cost_usd`） | **$0.0676752**（in 9,673 / cache_read 47,616 / out 973） | **$0.0832408**（in 10,802 / cache_read 62,464 / out 1,377） |
| `integrate claude --dry-run` 运行后 | up to date | up to date |
| 卸载往返（临时副本） | `--remove` exit 0，`settings.json` 逐字节恢复，`CLAUDE.md` 与 `skills/harness` 删除；无人类通道时 exit 4 拒绝 | 同左 |
| 回退探针（旧版 2.1.352 进 2.1.353 的临时机器） | — | 版本行 `2.1.352 (Claude Code)`；hook 仍触发（SessionStart 0、UserPromptSubmit 0、Stop 2 拦截未 triage 的 M-2）；任务仍 `done`，`integrate` 仍 up to date；exit 1（`error_max_turns`，预算内 $0.013808） |

**能力变化（实测）**：

| 探针 | 2.1.352 | 2.1.353 | 说明 |
|---|---|---|---|
| `--help` diff | — | 唯一差异是 `--strict-mcp-config` 的说明由 2 行变 3 行（加 “built-in MCP servers”）；其余行相同（diff 共 7 行） | 无 CLI 破坏性变化 |
| 用户 `disableAllHooks: true` + 项目 `disableAllHooks: false` | 两个 SessionStart hook **都触发**（`user`、`project`） | **一个都不触发** | 2.1.353 CHANGELOG：“Changed `disableAllHooks` … in user settings to win over a project's `.claude/settings.json`, but not over `settings.local.json`” |
| 仅用户 `disableAllHooks: true`（项目未设） | 不触发 | 不触发 | 两版一致 |
| 仅项目 `disableAllHooks: true` | 不触发 | 不触发 | 两版一致 |
| 实时任务结果 / hook 语义 | 成功；Stop 拒绝/放行语义一致 | 成功；Stop 拒绝/放行语义一致 | 任务相关能力无退化 |

对 harness 的含义：从 2.1.353 起，用户在 `~/.claude/settings.json` 写 `disableAllHooks: true` 会静默 harness 的 Claude hooks。**2026-12-22 的发现**：当时 `harness doctor` 不读该键（本实验未改产品代码，记入“未解决”）。当前以页首「当前级别」为准。

**费用**：两个实时回合合计 **$0.150916**（2.1.352 $0.0676752 + 2.1.353 $0.0832408）加回退探针 **$0.013808** = **$0.164724**。加上开发阶段的真实小探针（`--bare` 单轮、`disableAllHooks` 前置实验等）合计约 **$0.398**（明细见“实耗”）。

**回退**：版本回退只需把 `~/.local/bin/claude` 指回 2.1.352（或 `claude install 2.1.352`，本机版本目录已同时保留 2.1.352/2.1.353/2.1.351）；本演练实测旧版二进制进新版临时机器后 hook、任务、接线状态均不变。卸载用 `harness integrate claude --remove`（临时副本实测逐字节恢复 `settings.json`、删除 `CLAUDE.md` 与 skill；无人类通道的进程被拒 exit 4）。

**真实与模拟（分清）**：

| 部分 | 性质 | 说明 |
|---|---|---|
| 两个版本号的 `--version`、二进制 sha256、`--help` diff | **真实** | 本机已签名二进制 |
| 外部 hook 保留、7 个 harness hook 合并、单 Stop | **真实（临时配置目录）** | 从 `settings.json` 实际读出 |
| 4 个确定性 hook 探针（Stop 拒绝/放行、PreToolUse headless/交互） | **真实（离线，无模型调用）** | 通过安装的命令以 stdin 事件驱动真实二进制 |
| 两个实时回合（编辑 `retry.py`、`harness dod check`、`E-2026…`、`harness done`） | **真实** | 真实模型调用经本机 CC Switch 代理（`127.0.0.1:15721`），费用为 `total_cost_usd` 实际值 |
| 回退探针 | **真实** | 2.1.352 二进制在新版临时机器里的小回合，$0.013808 |
| `disableAllHooks` 优先级三组探针 | **真实（零模型花费）** | 对本地 401 替身端点启动真实二进制；hook 在模型请求前触发；回合以 `error_max_turns`/401 结束，无 token 计费 |
| 卸载测试里的“人类通道” | **模拟** | 临时 engineer 的 `engineer.toml` 追加 `[auth] channels = ["chat"]` 并设 `HARNESS_HUMAN_CHANNEL=chat`，按产品自己的测试方式充当终端人类；仅存在于 `/tmp` 临时机器 |
| “2.1.352 → 2.1.353 升级”本身 | **未做系统级升级** | 约束要求不得安装/升级系统工具或动真实设置；用本机已并存的固定版本二进制在临时机器里做演练 |

**授权限制（实际遵守）**：没有安装或升级任何系统工具；没有写真实 `~/.claude`、`~/.codex`、`~/.zcode`、`~/.grok`、`~/.cc-switch` 或 `~/.harness`；没有跑 `install.sh`；没有调用 `harness integrate` 的真实 user scope（只在 `/tmp/eco01-drill/*`、`/tmp/eco01-rt/*`、`/tmp/eco01-inventory-hh` 等临界 `HARNESS_HOME`/`HOME`/`CLAUDE_CONFIG_DIR` 下运行且均已清理）；没有向 CC Switch 写入或切换 provider。模型调用走了当前会话已有的本机代理环境（真实付费），每回合有 `--max-budget-usd 0.40` 上限。

## #11 的适配顺序（2026-12-22 计划）

下面是 2026-12-22 当天记下的计划。当前级别与后来的接线以页首「当前级别」为准。没有把任何工具升到 `enforced`。

1. **保持 Claude Code `enforced`**：本轮实测（2.1.352、2.1.353）它仍是唯一 hook 端到端跑通真实任务的工具；同时保证**只有一个停止权威**——Orca 的 hook 原样保留，但 Orca 的 working/waiting/done 不是 DoD。把 `disableAllHooks` / `--safe-mode` 的诊断加入 `harness doctor`（2.1.353 起用户可一键静默 hooks，见上）。**2026-12-22 的发现**里当时还没检查 `disableAllHooks`；当前以页首「当前级别」为准。
2. **（2026-12-22 计划）保持 ZCode `enforced`，补两个小缺口**：卸载后 `hooks.enabled` 仍为 `true`（不是逐字节恢复），与 `--remove` 文档承诺不一致；本轮未重跑实时 ZCode。当前级别是 `documented`。
3. **Codex 升级到 `enforced`**：6 个 hook 已写入 `~/.codex/hooks.json` 并与 9 条 Orca hook 并存；只差一次实时会话确认闸门触发（WORKER-01 已证明 `codex exec` 无头可跑）。前提：人工在 Codex 里 `/hooks` 信任。
4. **补装验证再谈扩展**：给 Hermes 装 `dotenv` 后再评估；dsh、CodeBuddy、Qoder CLI 在本机二进制缺失，先把 `integrate --list` 的“found”与“能跑”区分开（本轮已实测到 4 个“目录在但 CLI 起不来”）。
5. **借用适配器覆盖已有 hook 的工具**：Gemini CLI、OpenCode、Copilot、Grok Build、Antigravity、CodeBuddy——统一走 agent-hooks / agentseam（harness 已有 `adapter_wire`），不在内核里为每个厂商长新方言。本机 PATH 上没有 `agent-hooks`/`agentseam`，因此它们保持 `experimental`。后来的当前代码按公开契约接线 Grok Build 与 CodeBuddy。OpenCode 与 GitHub Copilot 仍是 `experimental`：当前代码安装共享 skill，并且只在 agent-hooks 或 agentseam 位于 PATH 上时使用借用适配器；它们的 Stop 并不是简单接上。Antigravity 原生 `hooks.json` 仍未接线；当 agent-hooks 在 PATH 上时使用借用适配器。当前说明见页首。
6. **其余维持 `contract` + `harness drive`**：Kimi Code、Hermes、OpenClaw、Pi、Oh My Pi、MiniMax、Qoder、WorkBuddy、dsh，直到记录到真实闸门。
7. **Claude Desktop、CC Switch 保持 `coexist`**：一个不装文件，一个只读别名。

## 一项可删除或避免自研的功能

**不要自研（或应删除）provider 切换/本地聚合路由**——这是 CC Switch 的职责：本机 CC Switch 4.0.59 已管理 6 种 app type 共 26 条 provider 行、在 `127.0.0.1:15721` 提供本地路由并承载了本次演练的真实模型调用；harness 只按别名（`opus`/`sonnet`/`haiku`）读 Claude 设置里当前指向的模型并在 `doctor` 里展示，不写 `~/.cc-switch`、不切换 provider。第二项避免项（沿用文档）：**不要 vendor `agent-hooks` / `agentseam`**，它们在 PATH 上时借用即可；也不在内核里为每个厂商维护事件表。

- **依赖**：机器上有 CC Switch 4.x（或用户自己编辑各工具自己的 provider 文件）；harness 的 `[runners.*]` / `[tiers.*]` 只依赖工具自己的无头命令与模型别名。
- **授权限制**：切换 provider 可能立刻产生费用或改变流量去向，是人的决定（`harness auth` 的 `owner-decision` 类）；harness 不得调用 CC Switch 或改写其配置/数据库；本轮只以只读方式读取 `cc-switch.db` 做盘点。用户若关闭 CC Switch 的本地路由，harness 无须任何改动，别名会自然回落到工具自己的配置。

## 复现命令

前置：已构建 harness（`export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"; (cd rust && cargo build --locked --bin harness)`）；若要重跑实时演练，需要本机 CC Switch 代理环境（`ANTHROPIC_BASE_URL` / `ANTHROPIC_AUTH_TOKEN`，由当前会话继承）和 `~/.local/share/claude/versions/{2.1.352,2.1.353}`。

```sh
# 1. 只读盘点（不写真实 home；~15 s）
python3 experiments/eco-01/inventory.py

# 2. 24 个工具在临时 home 的接入/卸载往返（~10 s，不写真实 home）
python3 experiments/eco-01/roundtrip.py

# 3. 双版本升级演练（真实模型调用，约 $0.15–0.25；每个版本 --max-budget-usd 0.40）
python3 experiments/eco-01/run.py --versions 2.1.352,2.1.353 --budget 0.40

# 4. 离线校验已提交产物（不调模型、不写文件）
python3 experiments/eco-01/check_results.py
```

`run.py` 只写 `/tmp/eco01-drill/` 下的临时机器和 `experiments/eco-01/results/<version>/`；`--scratch` 可改临时目录，`--bin 2.1.352=<path>` 可指定别的固定二进制。重跑 `run.py` 会用新的 `E-…` 证据 id 覆盖 `results/`，README 里引用的旧 id 随 `results/` 一起更新即可。

## 实耗

- **真实模型费用**（`total_cost_usd` 之和，经本机代理按实际计费）：
  - 本实验 `run.py` 最终两版 + 回退探针：$0.0676752 + $0.0832408 + $0.013808 = **$0.164724**；
  - 开发期真实小探针（`--bare` 单轮、2.1.352/2.1.353 `--help`/JSON 信封对照、`disableAllHooks` 前置对照、首次 `run.py` 试跑两版 + 回退）：约 **$0.233**；
  - 合计约 **$0.398**（真实付费；明细：`probe2` 0.000744、`keys353` 0.000736、`pilot3-probe` 0.016976、`pilot3-probe2` 0.009474、`prec-352/353` 0.007116 + 0.006684、`prec2-352/353` 0.006508 + 0.006676、`prec3-353` 0.006644、`stream-probe` 0.01828、`try-352` 0.046978 + `try-353` 0.089389 + `try-rollback` 0.016988）。
- **零模型花费的实测**：`inventory.py`、`roundtrip.py`、`disableAllHooks` 三组探针（本地 401 替身）、`check_results.py`。
- 未修改 harness 产品代码 / CLI / `CHANGELOG.md`；本目录只新增脚本、数据与文档。

## 产物

| 路径 | 内容 |
|---|---|
| `capability-matrix.md` / `capability-matrix.zh-CN.md` | 能力矩阵：19 个 CC Switch 工具 + 共存工具，逐格 实测/文档/未知，含版本与来源、职责边界、自 12-20 以来的变化 |
| `inventory.py` → `results/inventory.json` | 只读盘点脚本与事实（存在性、版本、hook 归属、CC Switch 库计数、`integrate --list`、`doctor`） |
| `roundtrip.py` → `results/roundtrip.json` | 24 个工具在临时 home 的 `integrate` → `--remove` 往返，外部文件是否逐字节恢复 |
| `run.py` → `results/{2.1.352,2.1.353}/` | 双版本升级演练：`summary.json`（接线、探针、实时回合、证据、会话、回退、卸载、`disableAllHooks` 探针）、`stream.jsonl`（脱敏的 stream-json 事件流）、`settings.before/after.json`、`evidence/*.meta.json` |
| `fixture/`、`prompt.txt` | 固定任务：`retry.py`（修复前）、`check.sh` 门禁、同一提示词（两版共用，sha256 记在 `summary.json`） |
| `check_results.py` | 118 项离线断言：矩阵内容、两版同一提示词、7 hook + 1 harness Stop + 外部 hook 保留、Stop 探针、实时成功、无双重停止、证据 id、回退、卸载、`disableAllHooks` 行为、脱敏 |

## 未解决 / 限制

- **未做系统级升级**：约束禁止安装/升级系统工具或改真实设置；演练用本机并存的已签名二进制在临时机器里完成。“升级”指同一任务在两版上的能力/费用/回退对照，不是升级安装本身。
- **`disableAllHooks` 探针的回合以 401 结尾**：只验证 hook 是否触发（SessionStart 在模型请求前运行），不覆盖模型回合中 Stop/PreToolUse 的差异；Stop/PreToolUse 语义由确定性探针与两个实时回合分别覆盖。
- **（2026-12-22 的发现）`harness doctor` 未检查 `disableAllHooks`/`--safe-mode`**：当时只记录发现，未改产品代码；建议在 #11 的 Claude Code 适配项下补。当前以页首「当前级别」为准。
- **ZCode 卸载不是逐字节恢复**：`hooks.enabled` 保持 `true`；本轮未重跑实时 ZCode 会话。
- **4 个工具本机 CLI 起不来**：Hermes 缺 `dotenv`；dsh、CodeBuddy、Qoder CLI 的二进制/链接缺失，因此它们的调用/停止/证据标为 unknown 或 documented，未新增实测。
- **回退探针不是一次完整任务**：它在 2.1.353 的临时机器里用 2.1.352 跑一个 1 轮小会话（验证 hooks 触发、接线与任务状态不变），`error_max_turns` 是预算内的预期退出（模型因 Stop 拦截的未 triage 消息继续了一轮）。
- **样本**：每个版本 1 次实时回合；费用随模型轮数波动（11 轮比 8 轮贵 $0.0156），不能据此比较版本快慢或成本优劣。
- **CC Switch 库计数**只说明本机配置现状（lib 只读查询），不代表 CC Switch 的全部能力；其 Sessions/Usage 面板未实测。
