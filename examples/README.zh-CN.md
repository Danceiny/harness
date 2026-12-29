# 示例

[English](README.md)

这里的文件可以复制后修改。测试套件会加载本目录中的每个 TOML 文件，确保配置一直有效。

示例中的模型名称仅作占位，不代表推荐。`your-fast-model` 代表你所配置的智能体工具对快速模型的称呼，`opus` 和 `haiku` 是 Claude Code 自带的别名。请填入工具能识别的名称，用 `harness doctor` 查看每一档实际对应的模型。

| 文件 | 演示内容 |
|---|---|
| [`followup-local.cjs`](followup-local.cjs) | 在本地送达后续更新 |
| [`followup-local.test.cjs`](followup-local.test.cjs) | 更新送达的回归测试 |
| [`followup-host-opencode.py`](followup-host-opencode.py) | OpenCode 送达适配器 |
| [`plan-adapter`](plan-adapter) | 用不同的本地模型起草和复核同一份任务计划 |
| [`architecture`](architecture) | 两条架构规则，分别约束分层和哪些模块可以写某张表。每条规则各有一个违规示例和一个合规示例 |
| [`testbed-config-centre`](testbed-config-centre) | 用 POSIX sh 按测试环境提供方协议对接配置中心。沿用[桥接指南](../docs/bridge-guide.zh-CN.md)的模板，配有模拟配置中心，达到 L3 |
| [`testbed-infra`](testbed-infra) | 只读的基础设施快照和匿名化的能力计数。离线 L1 检查见[桥接指南](../docs/bridge-guide.zh-CN.md) |
| [`incident`](incident) | 回放本仓库的一次真实故障，包括记录、时间线、一个被推翻的假设和一个得到证实的假设 |
| [`project-monorepo.toml`](project-monorepo.toml) | 前后端同仓的项目契约。把分层测试写成只在对应路径下生效的完成条件，通过 `harness x` 执行操作，并设置项目触发规则 |
| [`engineer-backend.toml`](engineer-backend.toml) | 后端工程师用旗舰模型做设计和评审，用快速模型执行 |
| [`engineer-sre.toml`](engineer-sre.toml) | 第二位工程师的角色不同、授权更严格、证据保留更久。两位工程师各用一个主目录 |
| [`policy-strict.toml`](policy-strict.toml) | 授权策略示例，包括花钱永不自动批准、禁止发布、带触发规则的自定义场景和一项豁免 |
| [`policy-reinforcement.patch`](policy-reinforcement.patch) | 给现有 `policy.toml` 打补丁，增加部署脚本触发规则和匹配公开发帖的 `tweets` 规则 |
| [`notify-desktop.sh`](notify-desktop.sh) | 在 macOS 或 Linux 上发送桌面通知 |
| [`notify-webhook.sh`](notify-webhook.sh) | 将事件发送到聊天应用的 webhook |
| [`economics-round-sample.json`](economics-round-sample.json) | 供 `harness economics reconcile --offline` 使用的一轮原始用量事件，覆盖 50/10/40 三组会话，包含一次重试、一个重复事件 ID、服务商实际计费、估算费用和一次未知用量 |
| [`rsi-round.json`](rsi-round.json) | RSI 源码候选方案的轮次描述文件（`harness.rsi.round/v1`），列出候选方案不得修改的评分器、权限和预算路径 |
| [`rsi-compare-plan.json`](rsi-compare-plan.json) | `harness rsi compare` 的比较计划（`harness.rsi.compare.plan/v1`），包括一个固定测试任务、一对用于 A/A 对照的基线二进制文件、一个候选二进制文件、模型、预算和超时设置 |

## 用法

```sh
# 项目契约
cp examples/project-monorepo.toml <your-repo>/.harness/project.toml    # 复制后编辑，用 `harness doctor` 检查

# 在同一个系统用户下配置第二位工程师。启动其智能体工具的环境也要设置 HARNESS_HOME
export HARNESS_HOME=~/.harness-sre
harness setup --name "Grace" --role "SRE"
cp examples/engineer-sre.toml "$HARNESS_HOME/engineer.toml"            # 复制后修改 id 和 name
claude                                                                 # 当前 shell 已设置 HARNESS_HOME，启动 Grace 的会话

# 在 engineer.toml 中设置通知渠道
#   [notify]
#   command = "/path/to/harness/examples/notify-desktop.sh"
```
