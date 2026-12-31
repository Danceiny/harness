# 集成全景

[English](integrations-landscape.md)

harness **借用**什么、**桥接**什么、与什么**共存**、又**拒绝重复造**什么。[集成](integrations.zh-CN.md)中的级别仍然决定验证到什么程度；本页决定**每个平面归谁所有**，避免两个系统都以为自己是完成权威。

## 平面（MECE）

| 平面 | 拥有 | 不拥有 | harness 角色 |
|---|---|---|---|
| **内核** | 完成标准、授权、证据、停止方言、日志、教训→检查 | Agent 主体、长目标调度器、向量数据库、RSI 搜索 | 保留 |
| **Agent 运行时** | 工具调用、会话记录、原生权限交互 | 任务完成真相 | 接 hook / 约定 |
| **长时运行控制** | 目标、todo、租约、跨会话配额 | 单回合诚实性 | 桥接（LoopX） |
| **记忆 / 上下文** | 持久召回、资源、技能索引 | 门禁、租约、完成标准 | 桥接（OpenViking；Mem0 试验性） |
| **Hook 适配器** | 归一化各厂商 hook 方言 | 策略语义 | 借用（不重建） |
| **RSI 外循环** | 针对套件提出 harness/手册/工具候选 | 自动采用到生产 | 适配器：仅证据 |
| **同类工程师 harness** | 竞品式完成标准/证据/停止产品 | — | 共存 / 对照；绝不双闸门 |

召回的记忆永不会续租约。LoopX 的 todo 永不会跳过 `harness dod check`。RSI 候选没有 owner 决策（或现有 `correct`/`evolve` keep 路径）就永不会变成检查。

## 借用，不重建

第五波让**内核**变薄。这意味着删掉*重新实现成熟工具职责的封装*，而不是删掉与那个工具的关系。

| 想要 | 借用 | 不在内核里长 |
|---|---|---|
| 多 Agent hook 安装 | [agent-hooks](https://github.com/builtby-win/agent-hooks)、[agentseam](https://github.com/open-coder-ai/agentseam)、[agenthooks](https://github.com/speakeasy-api/agenthooks)、[hitch](https://github.com/sagebynature/hitch) | 每个新 CLI 都加一套厂商事件表 |
| 长目标 | [LoopX](https://github.com/loopx-project/loopx) CLI + 验证命令 | 第二套看板 / 租约协议 |
| 上下文数据库 | [OpenViking](https://github.com/volcengine/OpenViking)；可选 [Mem0](https://github.com/mem0ai/mem0) | 手写 HTTPS 栈；第二事实来源 |
| Harness 演化搜索 | [Gear](https://github.com/rsi-gear/gear)、[Sage](https://github.com/ZHangZHengEric/Sage)、[RRSI](https://github.com/google-research/rrsi)、[RSIComposer](https://github.com/FreedomIntelligence/RSIComposer) | 把 GEPA/OPRO/… 写进 `src/` |

首选 hook 路径：harness 保持一种方言（stdout 输出 `context` / exit 2 拒绝）；当 agent-hooks 或 agentseam 在 PATH 上时，外部适配器把 Gemini CLI、OpenCode、Copilot 与 Antigravity 翻译成这种方言。这些工具保持 `experimental`：此处没有记录现场闸门。Grok Build 与 CodeBuddy 按公开契约写入 hook，也保持 `experimental`。只有 skill 和约定的工具保持 `contract`。

**适配器选择（工作决定）：** PATH 上有 [agent-hooks](https://github.com/builtby-win/agent-hooks) 时优先用它（用一个 `hooks.json` 覆盖 Gemini CLI、OpenCode、Copilot，且 exit-2 方言匹配）；否则回退到 [agentseam](https://github.com/open-coder-ai/agentseam)。`harness integrate gemini|opencode|copilot` 调用 `adapter_wire::wire`：写入指向 `harness hook auto` 的本地 hook 条目，然后运行适配器自己的安装器。不要把任何一个 vendor 进内核。

## Agent 运行时（节选）

| 工具 | 目标级别 | 备注 |
|---|---|---|
| Claude Code | `enforced` | 参考实现 |
| ZCode | `documented` | 按已记录契约安装 hook；每回合拒绝停止 ≤3 次。此处没有重跑真实 ZCode 会话。卸载会还原 `hooks.enabled` |
| Codex CLI | `enforced` | 无原生 ask |
| Gemini CLI | `experimental` | 通过借用的适配器扩展 |
| OpenCode | `experimental` | 进程内插件；不是设置合并 |
| GitHub Copilot (CLI/IDE hooks) | `experimental` | 通过借用的适配器扩展 |
| Cursor | 此处忽略 | 产品选择；不在本全景的安装集合里 |
| Qoder / MiniMax / AGENTS.md | `contract` | 需要强制时配外层 runner |
| dsh | `contract` | 运行时：`AGENTS.md`、skills 根、无头 JSON、官方 Claude/Codex hook 桥。此处未证明真实闸门——见[集成](integrations.zh-CN.md#dsh--contract) |
| Grok Build / CodeBuddy | `experimental` | 按公开契约写入 hook；没有现场闸门。见[集成](integrations.zh-CN.md) |
| Antigravity CLI | `experimental` | 原生 hooks.json 未接线；agent-hooks 在 PATH 上时走借用适配器。见[集成](integrations.zh-CN.md) |
| Kimi Code / Hermes / OpenClaw / Pi / Oh My Pi / WorkBuddy | `contract` | 出现在 `integrate --list`；在记录到真实闸门之前只用 skill 和 `AGENTS.md` |
| Claude Desktop | `coexist` | 与 Claude Code 不同；CC Switch 管理它的 provider |

## 桥

### LoopX

- **保留：** bind / push / 完成标准作为 `--validation-command`；默认放行；单向租约归属。
- **升级：** 版本矩阵（见 `loopx::SUPPORTED`）；可选只读状态拉取。
- **外置：** workspace crate `harness-bridge` 拥有版本矩阵、CLI 调用，以及 todo add/list 的 argv 和响应解析器（`loopx_protocol`）。绑定文件、任务链接和日志留在 `src/bridge/loopx.rs`（工程师状态）。**契约**（todo ↔ 任务 id、验证命令、绑定文件）仍然有文档和测试。
- **不做：** 第二块可写看板，或把 LoopX 从生态表中删掉。

### OpenViking

- 文件仍然是记忆的事实来源；服务器是尽力而为的召回/捕获。
- HTTPS 是一等公民（通过 PATH 上的 `curl`）；普通 `http://` 保留 std 客户端用于测试。
- HTTP 传输 + 信封解码在 `harness-bridge`；召回/捕获编排留在 `src/bridge/openviking.rs`。
- 只有在真实服务器或厂商 mock 被实际跑过之后，级别才升到「桥已验证」。
- 可选的实时探测（不属于默认 `make verify`）：

  ```sh
  docker run -d --name openviking -p 1933:1933 \
    -v "$HOME/.openviking:/app/.openviking" \
    ghcr.io/volcengine/openviking:latest
  export OPENVIKING_URL=http://127.0.0.1:1933
  export OPENVIKING_API_KEY=…   # root_api_key from ov.conf
  sh rust/tests/openviking_live.sh
  ```

- [LoopX ↔ OpenViking 归属](https://loopx-project.github.io/loopx/docs/architecture/rfcs/agent-im-openviking-collaboration-v0/)适用：召回只是建议性的。

### LayerFS（工作区身份）

[LayerFS](https://github.com/Ephemeral-AI-Lab/layerfs) 拥有文件、分支和 Workspace。harness 读取某个 Workspace 里是哪个分支和 Commit，并在那里运行项目门禁；并行通道还可从已绑定的基线分叉并在本机挂载。LayerFS 提交和发布仍由用户操作。见[集成](integrations.zh-CN.md#layerfs--工作区身份)。

### Mem0（试验性第二后端）

- 同样的默认放行规则；完成标准永远不依赖它。
- 配置键 `[memory] backend = "mem0"` 已保留；在有契约测试之前不做生产声明。
- 两者都在且为 `auto` 时优先 OpenViking（有文档规定的顺序）。

## RSI 适配器

见 [RSI 适配器](rsi-adapter.zh-CN.md)。外部优化器只能提交**候选 + 坏/好证据**。采用仍然走 harness 的 keep/revert 和人类 owner 决策。

## 同层同行（共存 / 对照）

这些产品同样在卖完成标准、证据或停止闸门。它们**不是**桥的客户。

| 同行 | 重叠 | harness 立场 |
|---|---|---|
| [agent-evidence](https://github.com/RobinALG87/agent-evidence) | 断言落地、证明 | 可选的证据消费者；不要装两个停止权威 |
| [Citadel](https://github.com/SethGammon/Citadel) | 证据、交接、恢复 | 一台机器一个内核 |
| [Fusengine/harness](https://github.com/fusengine/harness) | PreToolUse / APEX 闸门 | 对照；只选一条闸门链 |
| [ericmacdougall/agent-harness](https://github.com/ericmacdougall/agent-harness) | WAL、评审回执 | 对照 |
| [fluxpoint](https://github.com/Flux-Point-Studios/fluxpoint-plugins) | Stop-hook 完成标准 | 对照 |

**反模式：** 没有记录主权威时，在同一个 Agent 设置里同时接 harness 停止 hook 和同行的拒绝停止闸门。`harness doctor` 以后应该警告；在那之前，本页就是规则。

## 加入本全景

1. 点名平面。
2. 说明是借用 / 桥接 / 共存 / 忽略。
3. 写明你今天能证明的集成级别。
4. 链接验证（测试、替身或真实版本）。
