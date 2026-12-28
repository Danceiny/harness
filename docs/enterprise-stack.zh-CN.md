# 企业研发栈

[English](enterprise-stack.md)

元 harness 必须**接入完整的内部研发栈**，而不只是 git 和 Agent。内核保持**轻薄**：做决定、做记录，或者**桥接**到真正干活的工具（[设计纲要](design-brief.zh-CN.md)中的原则）。厂商专属 CLI 放在**声明的运维操作**和**组织 pack** 里，而不是 Rust 核心。

本页是「要接什么」和「harness 怎么接」的 MECE 地图。

## 集成模式（每个桥一条）

| 步骤 | 规则 |
|------|------|
| 1. **声明** | 名称、范围、授权 `scenario`、超时——TOML 或组织 pack manifest |
| 2. **调用** | `harness x <op>` · `[notify] command` · `[archive] command` · `harness hook` · MCP 读取服务器 |
| 3. **记录** | `prove` / `verify` / 日志；任务上带证据 id |
| 4. **授权** | 不可撤销操作匹配 `[[auth.rule]]` 或绊线——声明优于猜测命令行 |
| 5. **演化** | 可重复的修复 → 通过 `evolve keep` 进入 site 工具或组织 pack |

任何桥都不会自动授予权限或跳过证据。

## 栈地图（MECE）

| # | 平面 | 典型系统 | harness 面 |
|---|--------|-------------------|-----------------|
| 1 | **Agent 与 IDE** | Claude Code、Codex、Cursor、ZCode、自定义 CLI | `harness integrate`、hook、`drive` / `delegate`（[集成](integrations.zh-CN.md)） |
| 2 | **人与 IM** | 聊天、终端、飞书/Lark、邮件 | `inbox`、`[notify]`、`auth` approve/deny、`channel` |
| 3 | **源码与评审** | Git 托管、MR/PR、代码评审机器人 | `sync`、`done`（commit/head）、完成标准 `pushed`；通过 `tools` 调运维（如 `open-mr`） |
| 4 | **CI/CD 与发布** | 流水线、制品、部署、功能开关 | `[gates] verify`、`prove`、项目 `[[dod.item]]`；生成的 `.harness/tools`（M14） |
| 5 | **工作与规划** | issue、史诗、OKR、项目看板 | `task`、`board`、`loopx` 桥；未来通过声明运维同步 issue |
| 6 | **知识** | Wiki/文档、搜索、组织 pack | `[archive]` → EKB；一个组织 pack git + `harness packs sync`；**harness 同仓** `data/` 里的通用手册 |
| 7 | **运行时与数据** | 数据库、队列、k8s、机密、生产 SSH | `harness x` + 每个操作带 **scenario**；domain pack **引用**数据，从不镜像 |
| 8 | **观测与事故** | 日志、指标、链路、告警 | 用 `prove`/`x` 做查询；RCA 手册 + 证据 id；不静默写生产 |
| 9 | **组织平台 CLI** | 公司级研发/运维入口 | **H1 目录**——联邦进以下三个范围 |

领域 **7–8** 始终在授权之后；元 harness 不内嵌凭据。

## H1 — 一个门面：三个范围

所有栈接触点都应可通过 `harness`（直接或经 `harness x`）作为**命名操作**访问，并带授权场景：

| 范围 | 配置位置 | 示例 |
|-------|-------------|----------|
| **工程师** | `engineer.toml` | 个人通知、召回后端、部署密钥策略 |
| **组织** | 项目固定的组织 pack（`[packs]`）里的 `tools.toml`，或 `engineer.toml` 的 `[org] tools` 指明的文件 | 共享流水线触发器、文档发布、内部镜像仓库 |
| **项目** | `project.toml` `[tools.*]` | `make verify`、部署到预发、API 冒烟 |

**联邦：** 现有的公司级 CLI 登记为这个文件里的条目：名称、命令、scenario、预演、回滚。harness 暴露为 `harness x <name>`——外部二进制仍然执行；harness 加上**记录、授权和完成标准联动**。

```toml
# project.toml — pattern today
[tools.deploy-staging]
run = "./scripts/deploy-staging.sh"
about = "Deploy this branch to staging"
scenario = "shared-change"
```

组织 pack 的 `manifest.toml` 可以按领域列出**推荐工具 id**；项目实现或继承它们。

## 贯穿全栈的元 harness

组织**自迭代**使用同一套桥：

```text
CI fail / stall / human correction / incident RCA
        → evidence ids in engineer home
        → evolve list → replay/settle → keep → org pack or site tool
        → optional EKB + doc bridge for narrative
        → bump pack rev / MR with verify
```

RSI 宿主可以提交候选；采用仍然走 `rsi adopt` + economics（[rsi-adapter](rsi-adapter.zh-CN.md)）。

## MCP 与配套工具（A4）

没有 hook 的工具通过 **MCP** 或子进程 CLI 配套工具（仪表盘、项目看板）调用 harness。同一套门禁：简报、授权、完成标准——不是第二个停止闸门（[集成](integrations.zh-CN.md)）。

目前有两个本地 MCP 服务器，自 0.2 起都在 `main` 上：

- **读取服务器**（[integrations/chatgpt](../integrations/chatgpt/README.md)，`server.py`）：提供四个工具——`harness_resume`（当前任务与验收条件）、`harness_handoff`（交接与检查点）、`harness_evidence`（最近十条证据记录）和 `harness_checkpoint`（向确切的活动任务追加一条用户要求的备注，绝不把任务标为完成）。它不提供审批，不新建任务也不切换焦点，不能关闭任务，不接受 shell 或任意路径。每个操作系统用户选定一个检出（`~/.config/harness-mcp/project`）。只走本地 stdio，无网络、无遥测，只用 Python 3.9+ 标准库；它调用默认位置（`~/.local/share/harness/bin/harness`）的 Harness CLI。
- **Codex 审批宿主**（[integrations/codex/host.mjs](../integrations/codex/host.mjs)）：在 Codex 里把一条待批的审批申请显示成表单，只服务一个仓库；它自己不能批准（见[授权](authorization.zh-CN.md#mcp-内嵌表单)）。

两个服务器都不是闸门：Agent 自己决定何时调用工具，所以 MCP 调用永远不算拒绝。读取服务器的测试使用 MCP Python SDK，支持范围 `>=1.21.1,<2`（CI 在 `integrations/chatgpt/requirements-test.txt` 固定 `mcp==1.30.0`；其他版本会被明确拒绝）。Codex 插件安装检查在 CI 里用 `@openai/codex@0.177.4` 运行。已验证的版本、限制和手动步骤见 [integrations/chatgpt/TESTING.md](../integrations/chatgpt/TESTING.md)。

## 接入检查清单（组织）

| 步骤 | 动作 |
|------|--------|
| 1 | `harness setup` + 接入 Agent 工具 |
| 2 | 固定组织 pack `[packs]`；`harness packs sync` |
| 3 | 注册项目 `[gates] verify` 和 stack 专属 `[[dod.item]]` |
| 4 | 把组织运维目录（H1）导入工程师/组织配置 |
| 5 | 把 `[notify]` 和 `[archive]` 接到 IM 和 EKB |
| 6 | 声明带场景的生产/数据操作；在组织 pack 里添加领域绑定 |
| 7 | `harness doctor`——集成、pin、PATH 上的 runner |

## 0.2 对比 0.5

| 领域 | 0.2 | 0.5 |
|------|-----|-----|
| Agent | integrate + hook + MCP 读取服务器 | 逐个工具实测闸门 |
| 运维 | 每个项目 `[tools]` | 组织目录（已建成）；随 pack 分发 |
| 知识 | 模板、内嵌手册 | `harness packs sync`（已建成）、归档适配器 |
| 规划 | 任务、loopx | issue/goal 同步运维（声明的） |
| 元 | evolve、economics、RSI | 组织 rev 发布、pack 目标 |

## 相关

- [元 harness](meta-harness.zh-CN.md)——组织演化控制平面
- [数据组织](data-organization.zh-CN.md)——分区
- [授权](authorization.zh-CN.md)——场景与授权
- [配置](configuration.zh-CN.md)——工程师 / 项目 TOML
