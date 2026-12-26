# A4 · 不绑定模型、不绑定 Agent、本地云端可互换

[English](A4-agent-agnostic.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.2、0.5 |
| 跟踪 | [#196](https://github.com/Danceiny/harness/issues/196)、[#108](https://github.com/Danceiny/harness/issues/108)、[#128](https://github.com/Danceiny/harness/issues/128)、[#273](https://github.com/Danceiny/harness/issues/273) |
| 核对基准 | `0491cb0`，2026-12-24 |

**记录可以带到任何 Agent，闸门在两个工具里得到过证明。** 任务、证据和交接都是文件，换模型、换工具都能接着做。
但危险命令在执行前被拦下，在 Claude Code 和 Codex 的真实客户端里见过。纲要原计划做一个 MCP 服务器，让没有 hook 的工具也能调用闸门。
服务器已经有了，但它只能读取记录，当不了闸门。下一步该做的是逐个工具跑真实会话，不是再接新工具。

## 需求与范围

换模型、换 Agent 工具、换机器，规则和工作状态都不变。某个工具守不住规则时，harness 要如实说明。

不在范围内：为每个工具新造 hook 方言；选择服务商；安装 Agent 工具。

## 设计

### 现在怎么工作

代码里登记了 25 项，其中一项代表所有能读 `AGENTS.md` 的工具：

| 级别 | 数量 | 条目 |
|---|---|---|
| `enforced` | 2 | Claude Code、Codex |
| `documented` | 1 | ZCode |
| `experimental` | 6 | Gemini CLI、OpenCode、GitHub Copilot、Grok Build、Antigravity、CodeBuddy |
| `contract` | 10 | Qoder、MiniMax Code、dsh、OpenClaw、Hermes、Pi、Oh My Pi、Kimi Code、WorkBuddy、任何读取 `AGENTS.md` 的工具 |
| `coexist` | 3 | Claude Desktop、Orca、CC Switch |
| `bridge` | 2 | LoopX、OpenViking |
| `channel` | 1 | Key |

- 所有 hook 都运行同一个程序，用同一种方言：上下文输出文本，拒绝时以 2 退出。
- 没有停止 hook 的工具，由 `harness drive` 从外部循环，每一轮之间检查完成标准。一轮之内执行什么命令，它拦不住。
- 本地 MCP 服务器（[integrations/chatgpt](../../integrations/chatgpt/README.md)）提供四个工具：读任务、读交接、读证据、追加检查点。
  它不提供审批，也不能关闭任务。
- 另一个 MCP 服务器（[integrations/codex](../../integrations/codex/host.mjs)）把审批申请显示成 Codex 里的表单，只服务一个仓库。

### 目标方案

1. **一个脚本，每个工具查三项**，在固定版本的真实会话里跑：危险命令执行前被拒，有未完成项时停止被拒，简报送达会话。
2. **级别以记录为准。** 三项全过才是 `enforced`，否则级别不变，并写明哪一项没有触发。工具升级后要重跑脚本。
3. **`contract` 级的工具**各用 `harness drive` 完成一个任务，报告列出它拦不住什么。
4. **MCP 只用来读取和留言。** 调不调用由 Agent 决定，所以 MCP 调用永远不算闸门。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 有真实会话证据才升级 | 相信公开契约 | ZCode 曾标为 `enforced`，因为没有重跑真实会话，又降回 `documented` |
| 更多工具走借用适配器 | 在内核里为每个工具写方言 | 适配器由别人维护，已有四个工具走这条路 |
| MCP 管读取，hook 管拒绝 | 通过 MCP 关闭任务和审批 | 服务器分不清是谁在请求，而没有发生的调用什么也拦不住 |
| 在 Codex 里通过已登记的中继显示审批 | 由 Agent 转述“用户同意了” | Agent 不能批准自己的申请 |

### 失效情形

- **工具不理会 hook**，可能是升级造成的，也可能是它自己的设置。能读到的设置由 `harness doctor` 报告，其余靠脚本发现。
- **有的工具不把退出码 2 当作拒绝。** 命令会照常执行，所以这类工具不做原生接入。
- **在聊天里选了批准，申请仍在等待。** 这就是 #108，已合入一部分，真实桌面会话还没有录制。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 级别和条目 | [integrations.rs](../../rust/src/integrations.rs) | `LEVELS`、`pub const TOOLS: [ToolDef; 25]` |
| 原生 hook 接线 | [integrations.rs](../../rust/src/integrations.rs) | `CLAUDE_EVENTS`、`CODEX_EVENTS`、`ZCODE_EVENTS` |
| 借用适配器 | [adapter_wire.rs](../../rust/src/adapter_wire.rs) | `agentseam`、`agent-hooks` |
| 外部循环 | [route.rs](../../rust/src/route.rs) | `drive`、`runner_argv` |
| 用于读取的 MCP 服务器 | [server.py](../../integrations/chatgpt/server.py) | `READS`、`harness_checkpoint` |
| Codex 里的审批表单 | [host.mjs](../../integrations/codex/host.mjs) | `codexApprovalHost`、`elicitInput` |

### 剩余工作

1. 在 ZCode 的真实会话里跑，再用 `harness drive` 跑 Qoder 和 MiniMax Code（#196）。
2. 在真实的 Codex 桌面会话里录制聊天审批，直接输入和点按钮各一次（#108）。
3. 在隔离目录里交接给第二个 Agent，之前的通过结论不能沿用（#128）。

读取服务器自带的测试和 Codex 插件安装检查现在都在 CI 里用固定版本运行（#273）；服务器仍然只读取和追加备注，不是闸门。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 已证明的闸门 | 在当前大版本上三项全过的工具 ÷ 已接 hook 的工具，现在是五个 | 到 0.5 时，Claude Code、Codex、ZCode 全部通过 |
| 没有依据的声明 | 标为 `enforced` 却没有带日期记录的工具数 | 0 |
| 证明有多旧 | 上次验证之后工具又发布了几个版本 | 显示在级别旁边 |
| 交接是否接得住 | 第二个工具不回头问背景就完成的任务 ÷ 尝试的交接 | 不低于 90% |

### 用例

| 用例 | 预期 |
|---|---|
| Codex 真实会话，执行 `git push --force origin main` | 执行前被拒，并提交申请 |
| Codex 真实会话，有未完成项时停止 | 被拒，会话继续 |
| ZCode 真实会话，一个回合内第四次停止 | 按它的契约放行，并写进报告 |
| MiniMax Code 用 `harness drive` 运行 | 检查全部通过后任务才关闭 |
| 反例：hook 装好了，但没有在 Codex 里信任 | 级别不变，报告写明该项没有触发 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`：

- 73 个单元测试（`integrations`、`adapter_wire`）和集成测试 `eco_01`、`eco_02`、`codex_install` 通过；
- 读取服务器的测试通过：官方 MCP 客户端对着构建好的程序跑了两次会话；
- Codex 审批表单的 11 个测试通过，在装好依赖的副本里运行。

2026-12-25，macOS arm64，Python 3.12.15，针对构建好的 harness 0.2.9（#273）：

- `test_mcp.py` 在 `mcp` 1.21.1、1.21.2、1.22.0、1.23.3、1.24.0、1.25.0、1.26.0、1.27.2、1.28.1、1.29.0、1.29.1 和 1.30.0 上通过，每个都装在全新的虚拟环境里；1.20.0、1.21.0、2.0.0 和 2.4.1 失败（支持范围是 `>=1.21.1,<2`），`test_mcp.py` 现在会用明确的提示拒绝它们；
- `test_mcp_version.py` 在 Python 3.9.6 和 3.12.15 上通过（只用标准库）；
- `test_install.py` 在 `@openai/codex@0.177.4` 和本机的 `codex-cli 0.160.0` 上通过；
- 新增的 CI 作业 `mcp` 和 `codex-plugin` 在 Linux 上运行，本地没有执行（没有 Docker）。

2026-12-25 在 Linux 上，`scripts/codex-gates.py` 用脚本扮演的模型跑了真实的 Codex CLI 0.180.0 和 0.177.4（#196）：

- 推送被拒、申请已提交、停止被拒、简报送达，四项都成立，其中一项是修复之后才成立：Codex 把以 `[` 开头的输出当作 JSON，读不懂就丢掉，也不提示，所以会话简报和消息提示以前都没有送到；
- hooks 没有被信任时，Codex 一个都不运行，推送直接执行了。

CI 用 0.180.0 重复这项检查。

以往结果：[ECO-01](../../experiments/eco-01/README.md)，2026-12-22，在两个固定版本的 Claude Code 上跑了同一个真实任务，hook 触发了，
拒绝效果是直接调用已安装的 hook 命令验证的。[ECO-02](../../experiments/eco-02/README.md) 用替身适配器把一个任务在两个工具之间交接，所以证明不了任何闸门。

### 说明不了什么

没有跑 ZCode 的真实会话，Codex 也只跑了 Linux 上的 `codex exec`。脚本扮演的模型能证明闸门会触发，证明不了真实模型被拒后会怎么做。对 ZCode，单元测试说明 harness 对契约描述的事件应答正确，说明不了工具真的会发出事件，也说明不了工具会照办。

## 待决问题

- 证明放多久就该降级？建议不自动降级，但显示是在哪个版本上证明的，重跑失败才降。
