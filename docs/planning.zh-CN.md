# 换会话仍用同一份计划

[English](planning.md)

当一项决定会改变接手者的动作时，值得写正式计划。改错字通常直接给结果。改重试规则时，写清退出条件，再用“等待重试时收到回执”检验方案。用户只要求规划时，执行另行决定。

初始化项目后默认提示按需规划。要关掉提示，在 `.harness/project.toml` 中设置以下选项。

```toml
[planning]
enabled = false
```

即使未开启提示，显式保存也会为该任务登记计划。**登记后，关闭该任务必须通过独立复核。** 保存前先检查适配器配置。关闭提示不会解除既有计划的复核要求。复核未通过时，工具调用前的钩子可以拦下能识别的实施动作，保留计划命令和部分只读检查。此保护依赖宿主上报相应事件。

分拣决定或变更时，用 `--note` 记录脱敏摘要。缺少摘要时暂停复核。个人备注与撤回的纠正不会进入复核材料。

## 读取、修改与接手

两端使用同一工程师主目录、同一检出和完整任务编号。在 Codex 或 Claude Code 中用原生预览打开 Markdown，或在终端查看正文。相近条件用表格比较，无法渲染的图用文字表达等价判断。原生面板绑定和跨宿主实际体验需另行实测。

```sh
harness plan show --task "$task" --json
harness plan save --task "$task" --base new --stdin --reason "重试时机会改变下一步动作" < draft.md
harness plan show --task "$task"
```

首次读取不会建文件。把 `markdown` 字段放入临时编辑区，保留任务目录里的只读原件 `PLAN.md`。末尾的验收区随任务状态更新，不改变方案版本。提交的 UTF-8 Markdown 正文须非空，最多 64 KiB，不含自动验收区和 NUL 字符。

使用开始编辑时读到的 `rev` 和 `requirements`。已登记的计划发生实质变更后，保存会重开已签认的验收项。按下文配置适配器后，记录与正文逐字节一致的真实起草记录，包括末尾换行。将返回的证据编号赋给 `author`。配置和命令里的示例路径及模型名需一并替换。

```sh
harness prove --task "$task" -- /opt/plan-adapter author "$task" writer-v1
harness plan save --task "$task" --base "$rev" --requirements "$requirements" --author-evidence "$author" --stdin < draft.md
harness plan show --task "$task" --json
```

用**新版**的 `rev` 发起复核。只有显式复核命令会调用复核模型。已有匹配的裁决时沿用原结论。

```sh
harness plan review --task "$task" --rev "$rev"
harness plan check --task "$task" --json
```

| 结果 | 接手动作 |
|---|---|
| `absent` 或 `reviewed` | 检查均返回 0。预期有计划时须确认是 `reviewed`。实际验收和授权仍需单独核对。 |
| `draft`、`revise`、`stale`、`invalid` | 检查返回 2。查看 `next`、复核意见和未验收项。更新受影响的决定、图和测试，提供当前起草证据并重新复核。导入任务包时不会沿用原机器的起草及复核回执。 |
| 保存冲突 | 返回 2，另存修改提案。与最新正文比较，合并后重新提交。只有文件和索引不一致时，才在比对 `.PLAN.previous`、现有文件和提案后使用 `--recover`。 |
| 读取或适配器出错 | 保留草稿，核对错误和运行记录。复核调用退出码为 75 或超时 120 秒时重试一次。 |

### 格式与迁移

`PLAN.md` 和任务里的 `plan` 索引都带格式版本。本程序读取 **v1**，每次保存也写 v1。harness 0.2.18–0.2.20 写的计划进度尾注没有版本标记、索引也没有 `format` 字段；它们按同样的版式当作 v0 读取，照常查看和修复，并在下一次保存时升级为 v1。升级时 `.PLAN.previous` 会保留被替换的正文供对照。

尾注版本标记或索引 `format` 不认识（例如更新版 harness 写的 v2）时，程序**点名拒绝**，不覆盖任何文件；本程序不读的格式绝不去猜。尾注被写断（写入中断）属于原有的 `conflict` 情形：保留现场字节，用 `--recover` 修复。

正式计划出现前就已存在的任务无需迁移：它们照常加载，没有 `plan` 索引也没有 `plan_cases`，显示 `absent`，只有在显式 `plan save` 时才登记。经过 `harness task export`/`task import` 也一样：0.2.18–0.2.20 的任务包按 v0 导入并改写为 v1。格式尚未分版之前保存的复核回执**不会沿用**：带这种回执的计划显示 `invalid`，须重新复核；没有当前格式标记的旧 `revise` 也不按当前结论处理。适配器协议、请求和回执字段不变。

## 纠正、接手与跨宿主回放

两个宿主各自用新会话面对同一工程师主目录和同一检出。一个宿主登记计划、保存修订、记录人的决定或写下 checkpoint，另一宿主无需任何私下转交即可看到：

- 一个宿主登记计划后，另一宿主的工具调用前钩子会拦下可识别的实施动作，直到 `plan check` 显示 `reviewed`；两个方向行为一致。
- 归类为 `change` 或 `decision` 的人类纠正确认进入需求指纹。在补上脱敏 `--note` 之前复核会被拒绝；按已变化的需求指纹保存后，另一宿主看到 `stale`、其钩子继续拦截，直到按新决定更新计划并重新复核。
- `.PLAN.previous` 保留被替换的正文；写断的 `.PLAN`、缺失的复核证据记录或缺失的起草证据对两个宿主都拒绝，只能按文档命令修复，不会被静默放行。

## 留出集评估与 rollout

[experiments/plan-quality](../experiments/plan-quality/README.zh-CN.md) 的配对评测器在留出集试验缺少真人读者、缺少有效的 Grok Build 真实参照，或证据索引未声明 `provenance: "live"` 时报「证据不足」（`insufficient`），绝不判通过。12 道公开题只用于校准。**不依据 fixture 做 rollout**；rollout 需要两个宿主都通过真实的留出集试验。

## 看读者是否真的读懂了

遇到关键例外，先按需求写出相邻场景和预期结果。保存时随稿提交。

```sh
harness plan save --base "$rev" --requirements "$requirements" --stdin --author-evidence "$author" --case 'yes=只剩一项时，能沿用当前任务的等待记录吗？' --case 'no=两项可以共用这条记录吗？' < draft.md
```

不传题目就沿用原题。要替换，提供当前需求指纹和整组 1 至 16 道题。只改预期答案也会触发重新复核。只用脱敏材料，另留正式盲评题。

首轮只给计划、作者的问题和按序排列的 `questions`，隐藏预期答案。适配器除了 `answer` 还须按顺序返回 `answers`。每项包含判断 `decision`（`yes`、`no` 或 `unclear`）和至少四个字符的原文 `quote`。漏答、答错、含糊或找不到引文，第二轮即使投通过票也不能放行。用 `review.model_verdict`、`review.answers` 和 `review.findings` 核对分歧。程序只能确认引文存在，语义仍需独立判断，执行效果另做验收。

## 可信适配器协议

在仓库外安装可信的可执行文件。在 [engineer.toml](configuration.zh-CN.md#engineertoml) 中指定两个不同的实际模型编号。每个运行器只填一个可执行文件绝对路径，不带其他参数，文件不能允许用户组或其他用户写入。下列名称仅作示例。适配器由使用方提供，发送资料或产生费用前需核对权限。

```toml
[tiers.plan-author]
agent = "adapter"
model = "writer-v1"

[tiers.plan-review]
agent = "adapter"
model = "judge-v1"

[runners.adapter]
command = ["/opt/plan-adapter"]
```

适配器负责核实提供方记录与会话隔离。成功时全部输出只能是一个不超过 64 KiB 的 JSON 对象，含实际模型 `model`、会话 `session` 和提供方运行编号 `run`。三个阶段的会话与运行编号均须互不相同。

| 可执行文件后的参数 | 请求与额外返回字段 |
|---|---|
| `author TASK MODEL` | 按任务找到实际起草输出，返回原始正文字节的 `markdown_sha256` 和一道检验关键决定的具体问题 `question`。 |
| `read TASK MODEL SHA256` | 核对私有工作目录内 `request.json` 的摘要。仅根据所给草稿回答问题，返回 `answer`。 |
| `check TASK MODEL SHA256` | 第二份请求补充需求和首次回答。返回非空的 `checked` 数组，每项含 `scenario` 和 `basis`。裁决 `verdict` 为 `pass` 时 `findings` 为空数组，为 `revise` 时逐项给出 `location`、`counterexample`、`expected`、`severity`、`recheck`。 |

第二份请求可能包含任务目标、验收标准和决定摘要。复核前先移除敏感材料。两次复核都须返回 `fresh: true`、`read_only: true` 和 `request_sha256`。每次新开会话，禁用工具和原对话。本地检查针对当前方案和需求回放封存记录。实际调用与隔离情况由适配器证明。

参见[本地适配器示例](../examples/plan-adapter/README.zh-CN.md)和[配对评测方法](../experiments/plan-quality/README.zh-CN.md)。
