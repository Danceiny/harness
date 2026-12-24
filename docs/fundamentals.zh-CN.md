# 工程基本功

[English](fundamentals.md)

好的团队测过才说能用，发布前知道怎么退回去，上线后会回来看，出事先止血再查原因。时间一紧或换了人，这些习惯就容易走样。harness 会逐项点名要求。执行 `harness init` 后就生效，不用配置。

## 什么时候要求什么

每个任务原有的[完成标准](concepts.zh-CN.md)不变：验收项、验证、提交、推送、交接。其余各项只在用得上时出现。

| 条目 | 何时要求 | 怎样算满足 |
|---|---|---|
| `rollback` | `module`（P6）及以上；改动涉及数据库迁移、Terraform、Helm 或 Kubernetes 文件时，任何层级都要求 | 交接里的 `## Rollback` |
| `decided` | `system`（P7）及以上 | 交接里的 `## Decisions` |
| `observed` | `system`（P7）及以上 | 用 `harness task watch` 留下的任务 |
| `agreed` | `cross_org`（P8）及以上 | 交接里的 `## Owner map` |
| `adoption` | `platform`（P9） | 交接里的 `## Adoption` |
| `timeline` | 事故 | 交接里的 `## Timeline` |
| `aftermath` | 事故 | 交接里的 `## Temporary changes`，以及一个负责根因的关联任务 |

按层级要求的条目，在任务改动了文件之后才出现。只改 Markdown 之类的文档时，不要求 `rollback`、`observed` 和 `adoption`。高层级包含低层级的全部要求。没写层级的任务按 P5 算，除非改动的文件或事故触发，否则不要求这些。用 `harness task edit --layer system` 设置层级，用 `harness dod list` 查看任务要满足什么。

harness 只能看到这一节写了内容，判断不了方案是否可行。请在评审时读一遍，或者真的演练一次回滚，用 `harness prove` 记录。

## 上线之后

```sh
harness task watch "refund complaints stay under 5 a day" --in 7d
```

它留下一个一周后到期的任务，并关联到这次上线的任务。关闭原任务不会关掉它。

## 事故期间

```sh
harness incident "refunds fail for 40% of users" --fact "500s since 16:02" --done "error rate under 0.1%"
```

它会新建一个紧急任务，并请人宣布事故，人发送 `approve R-…` 即可。人宣布之前，什么都不会放开。宣布之后，事先准备好的步骤直接执行，每次执行后发通知。没有配置[通知渠道](configuration.zh-CN.md)时，只记在日志里。

平时从它提过的请求里准备一个步骤：

```sh
harness auth grant --like R-20260301-a1b2c3 --incident     # human: this exact step, only while an incident is declared
harness auth grant shared-change --scope cluster:rollout-undo:prod/pay:deployment/refund --incident
```

- 一个准备好的步骤只对应一个目标上的一个动作。批准回滚 `refund`，不包括回滚 `ledger`、重启，或退到指定版本。
- 事故任务未关闭时有效，最长四小时，之后需要人重新宣布。
- Agent 可以新建事故，但不能宣布。任务自称事故，不会放开任何权限。
- 事故期间红线照样询问：销毁数据、密钥、权限、花钱。

`harness playbook incident` 用一页写明处理方法，包括无法退回时怎么办，例如固件已经装到设备上。

## 关闭某一项

在 `.harness/project.toml` 里写 `[dod] disable = ["observed"]`，可为整个项目关闭一项。这会放宽项目契约，所以要先问人。
