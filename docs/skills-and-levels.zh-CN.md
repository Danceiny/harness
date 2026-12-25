# 技能与分层

[English](skills-and-levels.md)

任何 harness（通用内核 + 组织对象）都有三个**正交**的轴：

| 轴 | 文档 |
|------|-----|
| **分区**（字节放在哪里） | [数据组织](data-organization.zh-CN.md) |
| **种类（Kind）**（craft / stack / domain / site） | 见下文 |
| **层级（Layer）**（工作中的 P5–P10 责任归属） | 见下文 + [组织分层](org-layers.zh-CN.md) |

元 harness [管理并创造](meta-harness.zh-CN.md)组织侧的内容，而且**按分层管理**——不是平铺的 pack 堆。

## 技能种类（MECE）

| 种类 | 一句话边界 |
|------|------------------------|
| **craft** | 与语言和业务无关的方法与判断 |
| **stack** | 某种语言、运行时或框架的坑 |
| **domain** | 某个问题域的不变式 |
| **site** | *这个*仓库如何运行验证、运维和门禁 |

**Domain 范围**（仅限组织 pack）：**shared**（行业通用域）对比 **custom**（定制域，`extends` shared）。

试金石：去掉组织专有名词——还能约束行业内其他公司吗？→ shared。需要你的 schema 或合作伙伴？→ custom。两者兼有 → 拆成两个产物。

CLI / `evolve` 里的 `general` 是 **craft 种类**的别名，不是「组织范围」。

## 主体内容放在哪里

| 种类 | Danceiny/harness `data/` | 组织 pack git | Site |
|------|--------------------------|--------------|------|
| craft | ✓ | `craft/` 下的扩展 | — |
| stack | 只有在通过 harness PR 提升后 | `stacks/<id>/` | — |
| domain | — | `domains/shared|custom/` | 引用 |
| site | — | — | `.harness/` |

## 层级阶梯（P5–P10 / 1-2–4-1）

能够**负责**修复的最低层级（记录在 `task.layer` 上；接受规范名、`P5`–`P10` 或 `1-2`–`4-1`）：

| 层级 | 编码 | 负责 |
|-------|-------|------|
| `task` | `P5` / `1-2` | 单个任务的改动 |
| `module` | `P6` / `2-1` | 模块 / 包 |
| `system` | `P7` / `2-2` | 一个服务或有边界的系统 |
| `cross_org` | `P8` / `3-1` | 多个团队 |
| `platform` | `P9` / `3-2` | 组织组合、领域、pack manifest（P9 / 3-2） |
| `company` | `P10` / `4-1` | 公司或行业今后数年的技术方向 |

**问题定位：** 在 `task.layer` 修复；根因在更高层 → **升级**——不能用低层级补丁把工单关掉。高层级（`system` 及以上）执行时配合 `harness playbook leadership` 以及可选的 `[gates] interrogate_layers` 对抗性审查。组织 pack **提升（promote）** 和新领域 id → 走 **platform** 门禁。

完整的组织 pack 树、绑定方式和各层治理见：[组织分层](org-layers.zh-CN.md)。
