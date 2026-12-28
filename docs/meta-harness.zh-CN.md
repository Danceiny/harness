# 元 harness — 管理和创造组织 harness

[English](meta-harness.md)

## 论点

**通用 harness**（Danceiny/harness：内核 + `rust/data`，与内核同仓）就是**元 harness**。它的职责是**管理**并**创造**每个组织的**非通用 harness**——工程师实际对照运行的组织专属层（组织 pack git、pin、加载的技能、演化、连接企业栈的桥）。

| | 元（通用） | 对象（非通用 / 组织） |
|---|-------------|-------------------------|
| **是什么** | 一个二进制 + 通用手册/模板/经济学/evolve/RSI | 每个组织的 **pack 远程**、`project.toml` pin、工程师主目录、site 工具 |
| **元做什么** | **管理**生命周期 + **创造**新的组织语料 | 在 hook、完成标准、授权下执行任务 |
| **字节放在哪** | 只放在 harness 仓库 `data/` | 组织 pack git（+ 产品仓库里的 site） |

元 harness **不**把组织正文吸收进源码树。它把组织 harness 作为一等对象**操作**——**按层**（kind、domain scope、pack 树、P5–P10 责任归属），而不是平铺的语料。见[组织分层](org-layers.zh-CN.md)。

分区见[数据组织](data-organization.zh-CN.md)；研发桥见[企业研发栈](enterprise-stack.zh-CN.md)。

---

## 什么算「非通用 harness」

一个组织的**对象 harness** 是以下组合：

- **组织 pack git**——分层树：`craft/`、`stacks/`、`domains/shared|custom/`、`bindings/`（[组织分层](org-layers.zh-CN.md)）
- **Pin**——每个产品里的 `[packs] remote` + `rev`、`domains` / `stacks` id
- **运行时**——带 `HARNESS_HOME`、任务、证据、日志的工程师
- **Site**——每个仓库的 `.harness` 门禁与生成的工具
- **可选**——EKB 归档、H1 运维目录条目、已接入的 Agent

元 harness 是**唯一**受支持的方式，用来**搭建**、**更新**和**迭代**这一整套，而不用 fork 内核。

---

## 管理（Manage）

元 harness 在整个生命周期里**管理**组织 harness：

| 领域 | 机制 |
|------|-----------|
| **物化** | `harness packs sync` → `$HARNESS_HOME/packs/org/<project>/<rev>/`，只读；离线时用已有副本并说明 |
| **事实来源** | `manifest.toml`——id、kind、scope、path；`harness packs list` / `harness packs show`；`harness packs check` 校验 |
| **发布** | 给组织远程打标签 → 提升 `project.toml` `[packs].rev` → 工程师侧同步 |
| **证明与保留** | `evolve list` → `replay` \| `settle` → `keep` \| `revert` → 组织 pack 或 site |
| **适应度** | `economics score`、keep 时的 ΔScore / `rsi adopt --baseline` |
| **外层搜索** | `rsi check` / `rsi adopt`——没有 `auto_adopt` |
| **冷 → 热** | 关闭时 EKB → 提炼 → `evolve keep` 进组织 pack |
| **栈** | `integrate`、`doctor`、`[notify]` / `[archive]`、`harness x` + H1 运维 |
| **门禁** | 授权场景、层级升级（组合/提升走 P9） |

管理的意思是：pin 可见、manifest 合法、检出已同步、变更带证据、不可撤销步骤有人工门禁——而不是悄悄修改组织远程或授权。

```text
signals → evolve / RSI → prove → keep → org pack | site
                              → tag + rev bump → `harness packs sync`
```

---

## 创造（Create）

元 harness 只在内核里用**通用**脚手架**创造**新的组织 harness 语料：

| 步骤 | 命令 / 产物 |
|------|---------------------|
| 1. 定型 | `harness template pack-repo` \| `pack-domain` \| `pack-stack` |
| 2. 填写 | `harness packs new <name>` 从随附模板写出最小 pack（声明 **kind**、**scope** 和 **layer** 路径）并检查；`harness template pack-*` 仍可用于手工起步 |
| 3. 发布 | 组织 pack 远程；带 MECE id 的 `manifest.toml`（每层尽量 5–9 个） |
| 4. 绑定 | `project.toml`——`[packs].rev` + 本仓库的 `domains` / `stacks` **子集** |
| 5. 运行 | 工程师运行 `harness packs sync`；简报在 `[brief] max_chars` 预算内、在通用数据之上加载声明的组织 id |

**创造**从不把组织内容对准 Danceiny/harness。**通用**方法改动留在 harness 同仓 PR；**组织**内容永远诞生在组织 pack 远程。

组织接入：[企业研发栈——检查清单](enterprise-stack.zh-CN.md#接入检查清单组织)。

---

## 保持路由（元写入 → 对象）

| 目标 | 落到哪里 |
|--------|----------|
| 通用 craft（`general`） | harness `playbooks/`——仅维护者 PR |
| 组织 craft / stack / domain | 通过 `evolve keep --kind …` 落到组织 pack 路径 |
| Site 工具 / 检查 | `.harness/tools`、`[[dod.item]]` |
| RSI `pack:*`（0.5） | owner 决策 → 组织 pack 工作树 |

---

## 0.2 对比 0.5

| 能力 | 0.2 | 0.5 |
|------------|-----|-----|
| 管理：evolve、economics、RSI | ✓ 部分 | + 组织 pack keep 路径 |
| 管理：pack sync、manifest | ✓（`harness packs sync`、`check`） | ✓ |
| 创造：pack 模板 | ✓ 在 `data/templates` | ✓ |
| 创造：pack create + creator | ✓（`harness packs new`） | ✓ |
| 管理：EKB → keep | — | 归档适配器 |

---

## 相关

- [组织分层](org-layers.zh-CN.md)——kind × scope × layer × pack 树 × 治理
- [数据组织](data-organization.zh-CN.md)——两个家：harness 仓 + 组织 pack
- [企业研发栈](enterprise-stack.zh-CN.md)
- [RSI 适配器](rsi-adapter.zh-CN.md)
- [经济学](economics.zh-CN.md)
- [技能与分层](skills-and-levels.zh-CN.md)
- [集成](integrations.zh-CN.md)
