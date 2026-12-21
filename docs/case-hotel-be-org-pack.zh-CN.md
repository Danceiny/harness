# 案例：HotelByte 作为组织 pack

[English](case-hotel-be-org-pack.md)

[技能与分层](skills-and-levels.zh-CN.md)如何附着到 HotelByte 单体仓库家族，而不把酒店业务不变式塞进 harness 内核。

**Pack git：** 组织知识存放在**独立仓库**（`hotelbyte-agent-packs` 或等价物），由 `.harness/project.toml` 固定版本——见[数据组织](data-organization.zh-CN.md)。

**任务归档：** 热任务留在工程师主目录；**已关闭**的任务发布到**企业知识库**（飞书文档或公司等价物）用于搜索和提炼——而不仅仅是留在 `HARNESS_HOME` 下的磁盘里。

## 领域与 stack

Domain pack 分为 **shared**（行业通用域）和 **custom**（HotelByte 定制域）。新教训默认属于 custom；只有经过去名词化 + 第二个见证 + 证伪，才提升为 shared（见[技能与分层](skills-and-levels.zh-CN.md)）。

| Pack id | 种类 / 范围 | 共用方 | 备注 |
|---------|--------------|-----------|-------|
| `payments` | domain **shared** | 任何支付产品 | 冻结/解冻、整数金额——不含 HotelByte 专有名词 |
| `hotelbyte-payments` | domain **custom**，`extends=payments` | `hotel-be` 交易/支付 | 钱包表配对、损失控制策略 |
| `hotel-distribution` | 起步 **custom**；后续剥离 shared | `hotel-be`、`hotel-fe`、适配器 | 第一波：保持 custom；在 B 波提取 shared 映射规则 |
| `go` | stack | `hotel-be` 与 Go 子模块 | Mutex、context、mockey——不是 site |
| `typescript` | stack | `hotel-fe` | 穷尽联合类型、门户契约 |

Site 留在各仓库自己的 `.harness/` 里（`make verify`、`make dod-check`、FE 的 pnpm 门禁）。

## 阶梯（P5–P9）

HotelByte 使用 `org.ladder.id = "alibaba-p-series"`，其中 **platform → P9**。完整的席位、缺陷分层证据与带教规则在 hotel-be 分支 `claude/harness-org-structure-8947eb` 上（`docs/agent-guidance/team/org.md`、`bug-layers.md`）。该草案止步于 P8；harness **把正式顶端提升到 P9**：

- **P8**——协调跨仓库 / 跨 Agent 交付（发布列车、认领顺序）。
- **P9**——新产品模式的技术形态、发明/退役 domain pack、组织级验证成本曲线；不可撤销操作仍由人类负责人掌握。

按缺陷密度首批配置的 P6 席位：`build/`+脚本、`user/`、`search/`+`content/`、`trade/`、`payment/`。

## 技能放置示例

| hotel-be 里现有的产物 | 种类 |
|----------------------------|------|
| harness 手册 / `tdd` / `code-review` 方法 | craft |
| Go vet / mutex 教训；如果工具面足够广则为 mockey gcflags 习惯 | stack=`go` |
| `supplier-*`、钱包值守、CheckAvail 空结果禁令 | domain |
| `go_slot.py`、门户 playwright 配方、DDL 审批路径 | site |

## 样例运行（2026-12-20）

一个一次性工程师主目录和一个临时 site 代替了某个 HotelByte 仓库。hotel-be 自己的 `.harness/project.toml` 保持原样：仍有 `make verify` / `make dod-check`，仍然没有 `[packs]` 固定点，也没有 `[tools]`。

实际运行内容：

- 一个本地 pack git，包含本页的五个 id（`payments`、`hotelbyte-payments`、`hotel-distribution`、`go`、`typescript`）和一个 `manifest.toml`。
- 临时 site 固定了该 pack 的 `rev`，并加载了 `hotelbyte-payments`、`hotel-distribution` 和 `go`。`harness brief` 点名了这些 pack。
- Site 的完成标准使用 `make verify` 和 `make dod-check`。一个任务用 `harness done` 关闭。
- 关闭时通过 `[archive] command` 把冷记录发布到一个文件落点，而不是飞到飞书。`lark-cli` 在 PATH 上；本次运行没有写真实知识库文档。
- 三个 hotel-be 操作被联邦为 `harness x`：`deploy-uat`、`deploy-prod-gated`、`uat-window`。每次调用都以 3 退出并等待人类。没有任何部署真的执行。`harness prove -- make -n deploy-prod-gated` 记录了真实的 Makefile 目标存在（`E-20261220-d523ff`）。

Pack 检出仍然是手动的。`doctor` 在固定点无法解析时还不会失败。

## 本案例**不**做什么

- 一步合并整个组织结构分支。
- 一次性重命名所有 `.shared/skills`。
- 硬性阻止低级别派遣（先辅导）。
