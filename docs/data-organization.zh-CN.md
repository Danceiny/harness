# 数据组织

[English](data-organization.md)

**通用 harness** 如何划分数据。技能**种类（kind）**（craft / stack / domain / site）是第二个轴——见[技能与分层](skills-and-levels.zh-CN.md)。

**核心规则——分区 3 只有两个家（没有第三个 pack 仓库）：**

| 家 | 内容 |
|------|------|
| **Danceiny/harness** | 跨组织通用：`rust/data/` → 随二进制编译（手册、约定、策略、skill、**模板**）。**不存在兄弟「通用 packs」git**——不要为同一件事另拆一个远程仓库。 |
| **组织 pack git**（每个组织一个远程） | 组织非通用：craft / stack / domain 主体。**不**放进 harness 或产品仓库；harness **管理** pin、sync、manifest、create、evolve。 |

「不进 harness 仓」 = **仅指组织 pack 正文**。通用内容跟内核**同一个仓**发行。

数据库 / 队列 / 合作伙伴在 harness 之外。

通用内核就是**元 harness**：它**管理**并**创造**每个组织的**非通用 harness**（组织 pack + pin + 演化），而不把组织正文放进 Danceiny/harness——见[元 harness](meta-harness.zh-CN.md)。

## 四个分区（MECE）

| # | 分区 | 问题 | harness 角色 |
|---|-----------|----------|--------------|
| 1 | **运行时** | 谁在工作；什么是热数据？ | 读写工程师主目录 |
| 2 | **契约** | 这个检出必须遵守什么？ | 读写 `.harness/`（**仅 site**） |
| 3 | **通用知识** | 哪些可复用技能适用？ | **harness 仓库**（通用）+ **一个组织 pack 远程**（组织） |
| 4 | **归档出口** | 任务关闭时什么离开？ | 可选的 EKB 适配器 |

```text
  Partition 3 — two homes only
  ┌─────────────────────────┐     ┌──────────────────────────┐
  │ Danceiny/harness (通用)  │     │ org pack git @ rev (组织) │
  │ embed + templates       │     │ harness packs sync → …    │
  └───────────┬─────────────┘     └────────────┬─────────────┘
              └──────── brief: harness data ────┴─ org ids ──► site
```

## 通用 — Danceiny/harness（与内核同仓，无兄弟 pack 仓）

```text
rust/data/
  policy.default.toml
  contract.md
  skill/SKILL.md
  playbooks/*.md
  templates/*.md          # task docs + pack-repo | pack-domain | pack-stack
```

跨组织 craft 改动 = 向 **Danceiny/harness** 提 PR。这里没有组织名或产品事实。

**0.2：** `rust/src/data.rs` 内嵌这棵树，一次安装无需额外克隆。

## 组织 — 组织 pack git（可管理，不进 harness）

组织技能正文放在**专用远程仓库**。harness 是控制平面：

| 关注点 | 机制 |
|---------|-----------|
| **固定（Pin）** | `project.toml` 的 `[packs] remote` + `rev` |
| **物化（Materialize）** | `~/.harness/packs/org/<project-id>/<rev>/`（检出缓存） |
| **同步（Sync）** | `harness packs sync` —— 按 `[packs] remote` 与 `[packs] rev` 取到 `~/.harness/packs/org/<project-id>/<rev>/`，只读、不含 `.git`；离线或远程不可达时用已有副本并说明；同步失败不影响任务继续 |
| **索引（Index）** | 组织远程里的 `manifest.toml` |
| **查看（Inspect）** | `harness packs list` 与 `harness packs show <name>`；pack 根目录的 `manifest.toml` 列出每个 pack 的 id、kind、scope 和 path |
| **创建（Create）** | `harness packs new <name>` —— 从随附的 domain / stack 模板生成最小 pack，并用 `harness packs check` 检查；仓库模板（`harness template pack-repo`）仍可用于手工起步 |
| **演化（Evolve）** | `evolve keep --kind …` → **组织 pack** 工作树（不是 harness 仓库） |
| **健康（Health）** | `harness packs check [<dir>]` 与 `harness doctor`——固定版本的副本已同步、manifest 合法、声明的 id 能解析 |

### 组织 pack 命令

| 命令 | 做什么 |
|---|---|
| `harness packs sync` | 按 `[packs] remote` 与 `[packs] rev` 把组织 pack 取到工程师主目录（`packs/org/<project-id>/<rev>/`），去掉 `.git`，把整棵树设为只读。`--offline` 用已有副本并说明；`--rev` / `--remote` 可一次性取另一个版本。pack 根目录的 `tools.toml` 是组织的操作（[H1](requirements/H1-operations-catalogue.zh-CN.md)）：同步固定版本后，它给契约加的要求生效，删掉的要求等人决定。 |
| `harness packs list` | 列出固定版本副本里的每个 pack（id、kind、scope、path、extends），并标出本项目声明的 id。 |
| `harness packs show <name>` | 一个 pack 的正文与 bindings；不带名字时显示 manifest。 |
| `harness packs check <dir>` | 检查 `manifest.toml` 与每个正文：编号唯一、类型、范围和路径与内容一致、front matter 一致、bindings 形态、没有孤儿目录、**不携带授权表或授权文件**（只允许 `[org]`、`[[pack]]` 和五个正文键）。 |
| `harness packs new <name>` | 从随附模板创建最小 pack（或向已有组织 pack 追加一个），并用同一套检查验证结果。 |

简报只加载项目在 `[domains].ids` 和 `[stacks].ids` 里声明的 pack（custom domain 还会带上它
`extends` 的 shared domain），作为可选的 `Org pack <id> [kind]: ...` 行放在 `[brief] max_chars`
预算内。未同步的固定版本或无效的 manifest 不加载任何内容，只加一行说明；组织 pack 永远不能放宽
授权——它不声明规则、工具或授权，固定版本副本缺失或无效时 `harness doctor` 报失败。

产品仓库只声明 id——永远不要把 pack 树 vendor 进 `docs/`：

```toml
# .harness/project.toml
[packs]
remote = "git@example.com:org/acme-packs.git"
rev = "2026.12.18"

[domains]
ids = ["acme-payments"]

[stacks]
ids = ["go"]
```

组织 pack 布局（分层——细节见[组织分层](org-layers.zh-CN.md)）：

```text
acme-packs/
  manifest.toml
  craft/
  stacks/go/
  domains/shared/<id>/
  domains/custom/<line>/bindings/
```

## 1. 运行时 — 工程师主目录

`HARNESS_HOME`：任务（0.2）、证据、授权、记忆、收件箱，以及 `packs/org/…` 下的**组织 pack 检出**。每个检出只有一个手头任务：焦点保存在 `tasks/focus-<checkout>`（对该检出 git 目录的短摘要：主检出 `.git` 和每个链接工作树 `.git/worktrees/<name>` 各不相同），旧版单一 `tasks/focus` 只作为它自己检出的回退读取。完成标准状态同样按检出：`projects/<project>/checkouts/<checkout>/` 保存 `dod-cache.json`（已通过的检查，在锁下合并，使并发会话保留彼此的回执）、`dod-last.json` 和 `gates.json`（检测到的验证命令）。`projects/<project>/` 下的旧共享文件只被读取一次，作为其 `dod-last.json` 点名的任务所属检出（或主检出）的种子，永不被删除，也不被兄弟检出信任。任务、证据和记忆属于工程师，跨检出共享。

任务**只**保存在工程师主目录——没有仓库内镜像，任务记录永不提交。把任务迁移到另一台机器或另一位工程师是显式的可移植任务包（2026-12-21 负责人决定，第 3 项）：`harness task export <id> [--out FILE]` 写一个 JSON 文件（schema `harness.task.bundle/v1`），包含任务记录、`HANDOFF.md`、`asks.json` 以及任务引用的证据记录（每个文件带 SHA-256 摘要与字节数；原始 `output.log` 只在 `--with-logs` 时携带，其 SHA-256 与大小总是携带）；写入前先列出将带走的文件，发现常见敏感内容时拒绝导出；`harness task import <bundle> [--to <engineer>] [--root PATH]` 校验它，把证据写入接收工程师的 `evidence/<project>/<day>/<id>/`，任务放进其 `tasks/<id>/`，并把 `root`（及每个基线的 `place` 摘要）重指向本地检出。任务包**不**携带租约、授权、焦点指针、其他任务、记忆、收件箱、日志、证据产物，或工程师的身份与策略。

## 2. 契约 — 产品仓库

Site 门禁、工具、完成标准——没有组织 pack **正文**，只有 **pin** 和 id 列表。

## 归档出口（分区 4）

配置后在关闭时写入 EKB。持久组织教训 → `evolve keep` → 组织 pack git。

## 种类 × 正文放哪里

| 种类 | Danceiny/harness（`data/`） | 组织 pack git | Site |
|------|----------------------------|--------------|------|
| craft | ✓ 手册 | 组织扩展 | — |
| stack | 只有通过 harness PR 加在这里时 | ✓ 常见情况 | — |
| domain | — | ✓ `domains/shared` + `custom` | 仅引用 |
| site | — | — | `.harness/` |

跨组织的 stack/domain 只有在维护者通过 PR 提升通用部分时才进 harness **同仓**——永远不要为「通用」建第二个 pack 远程。行业内形状的规则留在组织 pack 的 `domains/shared/`，直到这样的提升发生。

## 术语

| 术语 | 含义 |
|------|---------|
| **组织 pack** | 一个组织远程——**不**在 Danceiny/harness 里 |
| **可管理** | Pin、sync、manifest、缓存、creator——harness CLI |
| **通用** | 与 harness 内核**同仓**（`rust/data`），不是兄弟 packs git |
| **evolve 里的 `general`** | craft **种类**别名 |

## 已锁定

| # | 决策 |
|---|----------|
| 1 | 跨组织通用 = **只有** Danceiny/harness（`rust/data`）；**没有**单独的通用 pack 仓库。 |
| 2 | 组织通用 = 每个组织**一个组织 pack git**；由 harness 管理；永不复制进 harness 源码或产品树。 |
| 3 | 产品仓库只固定组织 `rev` + id。 |
| 4 | 四个分区；运行时热，归档冷。 |

## 相关

- [元 harness](meta-harness.zh-CN.md)——通用内核下的组织级自迭代
- [企业研发栈](enterprise-stack.zh-CN.md)——连接 IM、CI、规划、数据、组织 CLI
- [配置](configuration.zh-CN.md)——项目上的 `[packs]`
- [工程方法](methodology.zh-CN.md)
- [架构](architecture.zh-CN.md)
