# 追问送达与响应耗时

[English](followup-hosts.md)

用户在原会话中看到有用的回答，才算收到追问结果。即使原回合已经结束，后台核实的结果也应主动送达该会话，用户无需再次发问。
**合成对照测试只能检查验收工具本身，实际宿主的送达情况和性能基线仍需实测。**

## 各宿主待验证的能力

下表依据[集成指南](integrations.zh-CN.md)和[能力矩阵](ecosystem-capability-matrix.zh-CN.md)列出各宿主已有的集成方式。
每行都需要提供宿主观测记录，才能证明原会话可见、离线恢复和端到端耗时。分别测试全新安装和升级，以及本地模式和团队模式。每个产品、版本和配置组合各用一份记录。

| 宿主 | 现有基础和待验证项 |
|---|---|
| Codex CLI | 有提问和停止钩子及模型用量记录。观察回合结束后的终端输出。 |
| Codex 桌面端 | 单独验证桌面端会话标识和消息显示。CLI 结果不能替代桌面端验证。 |
| Claude Code | 分别走钩子和插件两条路径，检查有无重复显示。 |
| Claude Desktop | 目前只有配置集成，需先建立会话适配。 |
| Orca | 窗格可能在会话结束后继续存在。切换窗格后同时核对窗格和 Agent 会话。 |
| Key / HappyClaw | 可通过聊天 JID 路由消息。现有队列接收记录无法证明真实聊天中已显示。 |
| ZCode | 有 JSON 钩子文档。验证实际会话和回合结束后的显示。 |
| DeepSeek Harness（dsh） | 交互客户端与无界面事件分开测试。 |
| Qoder CLI | 有约定和规则，需确认显示回调。 |
| MiniMax Code | 只有技能，需确认桌面端投递路径。 |
| Gemini CLI | 验证实际安装的钩子适配器和可见输出。 |
| OpenCode | 验证进程内插件桥接和用户看到的会话。 |
| GitHub Copilot CLI | 检查外部钩子适配器是否可用，以及回合结束后的投递。 |
| Antigravity CLI | 验证其 JSON 格式和实际消息路由。 |
| Grok Build | 提问钩子的标准输出可能被丢弃，需独立的投递路径。 |
| CodeBuddy CLI | 在实际客户端检查钩子信任状态和显示。 |
| OpenClaw | 目前靠约定，需验证绑定到指定会话的消息和回执。 |
| Hermes | 目前靠约定，需检查钩子的实际注册和消息显示。 |
| Pi | 目前靠约定，需验证扩展是否可用及原会话内的显示。 |
| Oh My Pi | 单独验证已安装的扩展，不能直接采用 Pi 的结果。 |
| Kimi Code | 打印模式的运行记录无法验证交互界面。 |
| WorkBuddy | 需建立桌面端适配并取得显示回执。 |

CC Switch 管理模型提供方，LoopX 和 OpenViking 分别提供任务和记忆。它们都无法单独证实聊天界面已显示消息。通知命令成功退出只能证明渠道已接收。后台执行器的 `shown` 状态需要独立的宿主观测记录佐证。

## 运行离线检查

使用隔离的宿主账号和两个临时会话 A、B。由宿主观察器按统一的单调时间轴记录事件，使用整数毫秒。重启后台执行器时保持时间轴连续。保留能在本地定位实际显示消息和证据的引用，去除敏感信息。这个可选的 Python 3 检查工具只依赖标准库，仅读取指定文件，不操作客户端，也不验证观察器身份。

```sh
python3 tests/followup-host-test.py
python3 tests/followup-host.py /path/to/observations.jsonl
```

[对照测试](../tests/followup-host-test.py)包含完整的**合成样本**和反例。退出码 2 表示记录无效或不完整。退出码 1 表示使用合成记录、测量失败或未达到目标。退出码 0 表示所提供的观测数据通过了本次检查。对外宣称真实验收通过前，需复核引用。即使退出码为 0，缺少离线记录时也会标记为 `unverified`。

## 观测记录格式

每行一个 JSON 对象。第一行包含非空字符串 `host`、`build`、`model`、`machine`、`workload`、`source`（observer 或 fixture）、`install`（fresh 或 upgrade）和 `mode`（local 或 team）。对比两个不同版本时在 build 字段注明两者。每对样本保持工具、权限、机器、问题和模型一致。

后续事件都包含 `event`、`ms` 和 `ref`（本地观测引用）。除 switch 和 restart 外，均记录 A 的 `session` 和 `question`。ask_second 和 explain 共用另一个问题标识，其余事件使用原问题标识。

| 事件顺序 | 观察器记录的内容 |
|---|---|
| submit | 用户在 A 提问当前状态。等切换会话后再让刷新返回结果。 |
| snapshot | 首条有效答复。按显示顺序在 `items` 记录三个不同的阻塞项 ID，记录 `pending: true`、采集时间 `observed_at` 和第二项证据 `second_evidence`。 |
| ended | 宿主结束原回合。 |
| ask_second | 追问第二项为什么阻塞。`parent` 指向原问题。 |
| explain | 显示原第二项的 `item` 和 `evidence` 标识。 |
| switch | 切换到 B，记录 B 的 `session`，继续观察两个会话。 |
| stored | 保存更正结果。从此事件到 audit，除 restart 外都使用同一个非空 `version`。 |
| accepted | 渠道确认接收。可与显示时间相同。 |
| displayed | A 中显示更正消息。记录 `message` 标识、已解决的 `resolved` 事项和剩余数量 `remaining` 2。 |
| restart | 重启后台执行器。 |
| replay | 重放该更新，无需用户再次发问。 |
| audit | 将 A 中所有更正消息 ID 记为 `messages`，B 中的记为 `other_messages`，将 `other_session` 设为 B。应当只有 A 中出现一条。 |

单独验证离线补投时，追加带有 `scenario: "offline"` 的事件，使用相同的 `session` 和 `question`，并记录 `ms` 和 `ref`。按以下顺序采集。

1. `offline` 时 `remaining` 为 3。接下来 `changed` 时剩余 2 项，记录 `item` 和 `evidence`。
2. `incident` 时用同名字段记录事故 ID。接下来 `changed` 时剩余 0 项，再用该事故 ID 记录 `recovered`。
3. `reopen` 后无需发问。应看到一条 `summary`，包含 `remaining` 0、`changes` 2、`observed_at` 和 `message` 标识。另有一条 `alert`，包含事故 ID、`recovered: true` 和独立的 `message` 标识。
4. 追问第一次变化，记录 `history` 返回的原事项及其证据。在 `audit` 的 `messages` 中按显示顺序列出两条更新的 ID。

## 配对比较耗时和成本

每次尝试追加一条 `event: "sample"`。用 `kind` 和唯一的重复试验编号 `case` 配对 `arm` 为 `off`、`on` 的样本。交替切换两组的执行顺序。每次都记录 `ref`、`submit_ms`、`tokens`（含刷新在内的输入输出总量）、`repeat_queries`、`stale_uses` 和布尔值 `hit`。失败也要记录，`outcome` 取 `miss`、`refresh_failed`、`denied`、`timeout` 或 `unconfirmed`。
成功样本含 `outcome: "ok"`、`session`、`visible_session`、`message`、`useful: true`，并在第一条实质答复可见时记录 `visible_ms`。单纯的进度提示不计入。动态响应还需记录核实结果实际显示的 `verified_visible_ms`。

| kind | 测试内容 | 初始目标 |
|---|---|---|
| initial | 比较相同任务开关缓存时的首答 | P95 增幅不超过 10% |
| L1 | 同一会话内展开原因 | P95 ≤ 2 秒 |
| L2 | 同一任务切换会话 | P95 ≤ 3 秒 |
| L3 | 同一项目切换任务 | P95 ≤ 5 秒 |
| dynamic | 询问现状，再观察更正消息 | 首条有效响应 P95 ≤ 3 秒 |

只对两侧均成功的样本配对计算 P95。将耗时从小到大排序，取样本数乘以 0.95 后向上取整所对应的名次。首答增幅按开缓存与关缓存的两个 P95 之比减一计算。报告样本数并单列失败。仅一对样本只能检验格式。少于 20 对时，P95 就是最大值。成本总量、命中率和误用过期信息的比例均按各组全部尝试计算。缺少配对则本轮无效。无法取得的宿主数据明确标注未测。详见[性能测量指南](fundamentals.zh-CN.md#性能结论)。
