# 组织 harness——分层

[English](org-layers.md)

**非通用 harness** 不是一堆平铺的技能。元 harness 通过 **MECE 分层**来**管理和创造**它——与[技能种类](skills-and-levels.zh-CN.md)同样的纪律，再加上**在组织 pack 树中的位置**和**谁可以改动哪一层**。

## 三个轴（正交）

| 轴 | 问题 | 取值 |
|------|----------|--------|
| **种类（Kind）** | 这个错了会坏什么？ | craft · stack · domain · site |
| **Domain 范围**（仅 domain） | 行业通用还是组织产品形态？ | `shared` · `custom`（+ `extends`） |
| **层级（Layer）**（工作 / 责任归属） | 能**负责**修复的最低层级是什么？ | `task` … `company`（P5–P10） |

种类和范围体现在 **pack 路径**和 `manifest.toml` 里。**层级**体现在**任务**、简报、EKB front matter 上，并且**门禁谁可以改动**组织级产物。

## 层级阶梯（组织席位）

正式顶端是 **`company`（P10）**：公司今后数年的技术方向。**`platform`（P9）** 负责组合：新领域 id、`custom`→`shared` 提升、组织级门禁。把标签映射到你的 `project.toml` `[org.ladder]`（0.5）；默认名称：

| 层级 | 编码（示例） | 在这个级别负责修复 | 典型组织产物 |
|-------|----------------|----------------|----------------------|
| task | P5（`1-2`） | 一个任务 / 一项改动 | 任务完成标准、交接 |
| module | P6（`2-1`） | 一个模块 / 包 | Site `AGENTS.md` 引用 |
| system | P7（`2-2`） | 一个服务或有边界的系统 | Domain **custom** 绑定；`harness playbook leadership` |
| cross_org | P8（`3-1`） | 多个团队 / 系统 | 组织 pack 中的 Domain **shared**；跨 owner 对齐 |
| platform | P9（`3-2`） | 组织组合、新领域 | Manifest id、提升、`[packs].rev` 策略 |
| company | P10（`4-1`） | 公司或行业的技术方向 | 没有专属产物；要求与 P9 相同 |

**升维：** `task.layer` = 能承担修复的最低层级。根因在更高层 → **升级**；不能用低层级补丁关掉工单却留下平台债务。

**已落地（0.2，P7 基础）：** 任务会记录自己的层级（`harness task new|edit --layer <name|P5–P10|1-2–4-1>`，归一化为 `task|module|system|cross_org|platform|company`）；空层级不会写入记录，因此已有任务读起来和以前一样。该层级会显示在 `harness task show`、会话简报和交接的托管区块中。项目可以通过在 `.harness/project.toml` 中设置 `[gates] interrogate_layers = ["system", "cross_org", "platform"]`（或 `["2-2", "3-1", "3-2"]`；写了 P9 就包括 P10）对高层级席位强制高标准：停止前必须有带证据的 `harness interrogate` 报告（[运营原则与领导力](principles.zh-CN.md)）。

**已落地（证据原文，#433）：** 引用通过的运行记录做签收时，从 `module`（P6）起要带 `--quote`——写出命令或输出里能说明这一项的原文——没写层级的任务也要。没写层级不等于选了要求最低的那一档，所以最常见的建任务方式不再意味着最少的证据；只有写了 `task`（P5）的任务不要求。层级功能出现之前记录的任务没有 `layer`，同样要写。层级的其他读取处——简报、归档、按层要求的基本功——仍把空层级当作 `task`。

**已落地（escalation gate）：** `harness task escalate --layer <above> --why "<the root cause>"` 记录任务的根因位于其层级之上。任务随后增加一项 `escalation` 完成标准：在任务被提升到该层级（`harness task edit --layer <that layer>`）或带有升级信息的请示发送给该层 owner（`harness ask send`）之前，该项失败——停止闸门也拒绝关闭任务。没有升级记录的任务不会被要求任何东西；`[dod] disable = ["escalation"]` 可关闭该项。

**已落地（owner map，M4）：** 项目在 `.harness/project.toml` 的 `[[owners.area]]` 中声明各团队目录（`owner`、`path` glob）。触及两个及以上 owner 的改动会在任务完成标准中增加一项 `owners`：交接记录必须带有 `## Owner map` 小节，逐行写出触及的 owner，否则任务无法关闭。没有声明区域的项目不会被要求；`[dod] disable = ["owners"]` 可关闭该项（[配置](configuration.zh-CN.md#projecttoml)）。

## 同一台机器上的多位工程师（P7 协作）

一台机器可承载多位工程师（`harness engineer add <name>`）；每位都有独立主目录。为 P7 层落地的协作面全部基于文件：跨主目录的读取一律只读，唯一跨主目录的写入是显式移交，并会移动记录。

| 机制 | 命令 | 跨越什么 |
|---|---|---|
| 团队看板 | `harness board --team` | 本机每位工程师及其未关闭任务，只读；永不写别人的主目录 |
| 移交 | `harness task transfer <id> --to <engineer>` | 一个未关闭任务的记录（任务、交接、请示）移到接收方主目录；owner 改变，迁移记入历史 |
| 导出 / 导入（跨机器） | `harness task export <id> --out <file>`、`harness task import <file> [--to <engineer>] [--root PATH]` | 可移植任务包（schema `harness.task.bundle/v1`）：任务记录、交接、请示以及任务引用的证据记录（每个文件绑定 SHA-256；原始日志只在 `--with-logs` 时携带，其摘要与大小总是携带）；导出先列出将带走的内容，发现常见敏感内容时拒绝；接收方把 `root` 重指向本地检出，并拒绝用不同内容覆盖已存在的任务 id 或证据 |
| 同伴请示 | `harness ask send <id> --channel engineer --to <engineer>` | 草稿请示投递到另一位工程师的邮箱（`<home>/inbox/peer.jsonl`）；接收方在 `harness brief` 里看到并用 `harness ask reply <id> "<what was done>"` 回复，回复会写回提问方邮箱 |
| 按 ID 查看证据 | `harness evidence show <E-id>` | 证据 ID 绑定 SHA；本工程师没有时 `show` 会读取本机同伴的记录，说明属于谁，且不写任何文件 |
| 层级记分板 | `harness economics score --layer <P5–P10>` | 本机所有工程师在该责任层上的全部任务，只读，以整层为单位持有四项奖励指标（[经济学](economics.zh-CN.md#已落地的评估)） |
| Worker 记录 | `harness worker show --worker <engineer>` | 同伴的 worker 记录（owner、org、执行记录、交付物、从对方的轮次账本读取的预算余额），只读——两份 worker 记录组织不同时拒绝（exit 4）（[worker 记录](worker-record.zh-CN.md)） |

刻意**不**跨越的：另一位工程师的权限（`policy.toml`、`auth.json`、`engineer.toml`）、除移交之外的任务，以及他们的记忆——与[授权](authorization.zh-CN.md#agent-不能做什么)相同的规则。

**同一台机器上的多个组织（ORG-02）。** worker 记录（`harness.worker/v1`，工程师主目录里的 `worker.json`）标明席位所属的组织。两个主目录都声明了组织且名字不同时，团队看板按名字和组织列出另一组织的工程师并显示 `another organization — not shown`，不读取其任何任务；对那位工程师的 `harness worker show --worker`、`harness worker check --worker`、`harness evidence show <id>` 和 `harness task transfer` 均以 exit 4 拒绝（`cross-organization access refused`），发给他们的同伴请示（`harness ask send --channel engineer`）和对其同伴邮件的回复（`harness ask reply`）也一样；他们的同伴邮件不列出，`harness brief` 也不显示，只说扣下了几条。没有 worker 记录的主目录没有组织，读取方式与以前一样。切换执行 worker 的 Agent 工具（`harness worker use <tool> --version <v>`）会追加一次带版本的执行，永不触碰 `engineer.toml` 或 `policy.toml`，因此权限不会随工具扩大。

元 harness 在简报里弱执行（0.5+），在 **keep / promote** 门禁里强执行（组合级移动需要 P9 + 人工）。

## 组织 pack 树（物理层）

一个组织远程；**目录就是层**，不是多个独立仓库：

```text
<org-pack>/
  manifest.toml                 # index: id, kind, scope, path, extends
  craft/                          # org craft extensions (kind=craft)
  stacks/<stack-id>/              # kind=stack
  domains/
    shared/<domain-id>/           # kind=domain, scope=shared  — org-wide industry rules
    custom/<line-id>/             # kind=domain, scope=custom, extends=[…]
      bindings/                   # MECE: 5–9 files, product/partner shape
  ops/                            # optional: H1 catalogue snippets for org scope (0.5)
```

**MECE 规则：**

- 每个 pack 条目恰好有一个 **kind** 和一个 **path**。
- **custom** 必须 `extends` 它收紧的 shared id——绝不悄悄削弱 shared。
- **bindings/** 放名词（表、合作伙伴、SKU）；shared/custom **pack** 放不变式**句子**。
- **site** 从不复制 pack 正文——只有 `.harness/` + 引用。

## 项目绑定的层

产品**固定组织语料的一个切片**——不是把所有单体仓库塞进一个 id 列表：

```toml
# .harness/project.toml
[packs]
remote = "git@example.com:org/acme-packs.git"
rev = "2026.12.18"

[domains]
ids = ["payments", "acme-payments-checkout"]   # subset for this repo

[stacks]
ids = ["go"]

[org]
# ladder = "…"        # 0.5: display + gate profiles
```

多个产品仓库可以共享同一个 `rev`，但绑定**不同的 domain id 子集**。`harness packs show` 解析固定版本副本里的一个 id；简报加载该检出声明的并集（每个 custom domain 连同它 `extends` 的 shared domain）。

## 元 harness × 分层

| 元动作 | 分层纪律 |
|-------------|------------------|
| **创造**（`harness packs new`） | 脚手架声明 **kind**、**scope**、**path**；作者只在该层填充，再用 `harness packs check` 检查 |
| **管理**（`harness packs sync`） | 按固定版本整仓检出，只读；简报按项目 id 过滤 |
| **保留**（`evolve keep`） | `--kind` / `--domain` 路由到 **craft** / **stack** / **domain** 路径；site → `.harness` |
| **提升（Promote）** | 组织 pack 内 `custom`→`shared` → **P9** + 证据；可选上游到 harness 仓（仅通用 craft） |
| **Rev** | 提升组织标签 → 项目更新 `rev` → 同步——**平台**可见的发布 |

## 治理（谁改哪一层）

| 改动 | 典型 owner 层 |
|--------|---------------------|
| Site 工具 / 验证配方 | module（项目 PR） |
| 新的 custom 绑定文件 | system（domain owner） |
| 组织内新的 shared domain 规则 | cross_org |
| 新的 `[[pack]]` id、组织级 rev 策略 | platform |
| 通用手册 | harness 维护者（在组织对象之外） |

## 检查清单（组织初始化）

1. Manifest 列出 **5–9** 个顶层 domain id（MECE）；区分 shared 和 custom。
2. 每个产品的 `project.toml` 绑定它需要的 **≤9** 个 domain id。
3. 升级时任务带上 `layer`；EKB 发布复制 layer + kinds。
4. `evolve keep` 在没有 P9 形态的 owner 请示时拒绝组合级编辑（0.5）。

## 相关

- [元 harness](meta-harness.zh-CN.md)——管理和创造组织 harness
- [技能与分层](skills-and-levels.zh-CN.md)——kind 试金石
- [数据组织](data-organization.zh-CN.md)——两个家（harness 仓 + 组织 pack）
