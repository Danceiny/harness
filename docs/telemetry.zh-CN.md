# 可选汇总统计

[English](telemetry.md)

个人新装和升级默认关闭。首次使用支持交互的设置或概览命令时，按回车拒绝。脚本和可识别的 Agent 会话不弹出询问。[企业受管策略](telemetry-policy.zh-CN.md)可以要求仅向内部服务上报。使用公司设备处理个人项目时，先确认生效范围。

- 用 `harness telemetry status` 查看当前策略和接收端。地址存在不代表发送成功。
- 用 `harness telemetry local` 开启纯本地统计，`harness telemetry preview` 查看计数和待发批次。
- 用 `harness telemetry enable` 在人工终端选择可用接收端。当前版本没有官方接收地址。企业端需要 HTTPS 和系统自带的 curl。
- 用 `harness telemetry disable` 终止自愿上报，保留本地统计。清空待发数据时，已发送的请求可能仍在途中。再次授权从新的统计窗口开始。
- 用 `harness telemetry off` 关闭自愿统计并清除本地计数，或用 `harness telemetry purge` 重置损坏的统计文件。两者都保留当前范围的关闭偏好。

## 统计口径

按命令族记录完成次数、退出状态和耗时区间。成功退出不能证明业务完成。[金字塔追问](telemetry-followup.zh-CN.md)另有专用计数。帮助、无效输入、统计设置和未完成进程不计入通用样本。[字段表](../telemetry/registry.json)限定分类。禁止发送命令参数、对话、文件名和持久身份标识。

本地数据按策略隔离，存放在机器主目录的 telemetry 子目录。UTC 跨日后由后续活动触发抽样和发送。轮换时清理超过七天的待发数据。批次使用随机值去重。细分统计只选宿主、平台或版本系列中的一项。客户端在窗口结束后再次运行时判断首次使用后第 1 至 7 天、第 1 至 30 天内是否再次使用。未回报的样本无法判断。报告数不能代表独立人数。锁竞争、离线和抽样可能影响覆盖率。

## 隐私与运维

网络接收方可能接触 IP，聚合本身不能保证匿名。合并的贡献无法单独定位删除。每日汇总保存 90 天，月度汇总保存 24 个月。恢复副本和基础设施日志须单独审查。官方服务计划采用 Cloudflare 全球边缘和 D1 自动选址。费用、访问控制、跨境条件和隐私审查通过前保持关闭。[运维说明](../telemetry/README.md)列出配额、月报审核和恢复要求。

## 流式查询

启动时检查授权。更改设置后需重启流才能恢复查询计数。查询只将固定计数放入队列，无需等待磁盘写入。后台每批最多合并 128 次查询，最多等待 25 毫秒，写入前重新检查策略和授权，正常关闭输入时写完余下数据。预览可能短暂滞后。队列满（512 条）、锁竞争或进程被强制终止时可能少计。授权变更会使旧队列失效。

## 组织遥测

在公司 GitHub 项目目录中，从自己的终端运行 `harness telemetry enable`，输入 `team` 通过 GitHub CLI 检查成员资格，核对显示的接收地址，输入 `send` 加入。首次交互式概览也会提供选择。回车拒绝。无需设备管理员或 Cloudflare 客户端。当前 GitHub CLI 账号需要是组织的有效成员，并能读取私有配置。

在同一组织项目中运行 `harness telemetry status` 查看组织、接收端及上次确认送达时间。`harness telemetry disable` 丢弃待发送队列并切换到本地统计。`harness telemetry off` 同时清空本组织计数。更改后请重启运行中的流。授权持续至退出，首个 30 天和滚动 30 天只用于汇报。每日汇总保留 90 天，月度汇总保留 24 个月。

客户端仅识别单一、标准的 github.com origin。远端所属账号只是线索。多远端或不支持的目录结构不会激活组织上报。其他组织需要另行授权。受管策略优先。每次上传前重新检查成员资格和私有仓库访问权，接收地址变化须重新确认。GitHub 能看到配置请求，统计载荷不含 GitHub 身份。

管理员建立专用私有仓库 harness-organization 并给成员只读权限。用 harness-telemetry 标签发布私有附件 telemetry.json。org 填小写组织名，endpoint 填以 /v1/aggregates 结尾的 HTTPS 地址，ingest_key 填 64 位十六进制只写密钥，initial_rate 填 10000，aggregate_only 填 true。禁止放入管理密钥。成员可复制只写密钥，成员变化后应轮换。上报记录不能证明发送者身份。详见[接收端配置](../telemetry/README.md)。

加入前可在自己的终端运行 `harness telemetry check`，核验 GitHub 权限和接收地址，不上报统计。用 `harness telemetry organizations` 离线查看已保存的组织设置。即使已删除项目目录，仍可在任意位置运行 `harness telemetry disconnect`，停止本机所有自愿团队上报并清空待发队列。保留本地计数，不改变强制设备策略。

已授权的组织可用 `harness telemetry send-now` 立即发送符合条件的汇总。 优先处理已有待发批次。仅在核心指标全量采集时提前结算当天计数，保留本地累计值，遵守重试间隔。
