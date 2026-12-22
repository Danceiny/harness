# ECO-02 · 选两种工具试一次共用适配，算清第二个人省了多少工作（issue #91）

**结论**：选 **Gemini CLI 0.74.1**（第一名 worker）和 **OpenCode 2.6.5**（第二名 worker），走 harness 已有的**借用适配器共用路径**（`adapter_wire` → `~/.agent-hooks/hooks.json` → `harness hook auto`），在同一个仓库、同一个交接任务（`slugify` 修复：D1 折叠重复连字符、D2 去首尾连字符）上演练：第一名只打通 Gemini CLI 并做到 D1；第二名用 OpenCode 复用同一套配置，导入同一任务、做到 D2 并关闭任务。**第二名没有手写任何文件，只跑了一次 `harness integrate opencode`**；共用 `hooks.json` 里 harness 事件不重复（7 个事件各 1 条），`Stop` 仍是 1 条 harness + 1 条外部 hook（无重复停止判断）；外部 hook 与 Gemini 设置里的外部 hook 全程保留；卸载/回滚可用（`integrate --remove` 清掉 harness hook 和 skill、保留外部 hook，vendor 卸载清掉每工具件，重新接入恢复 1 条 harness `Stop`）。**成本对照表里「独立接入」一侧没有实测基线（收益未知，不写 0、不拿预计工时冒充实测）**；探路成本由组织承担（第一名 worker 的会话），从第 1 次复用起复用路径新增 0 个手写文件。**决定：保留自研胶水（`adapter_wire` + `normalize_borrowed_payload`），不删除**——因为新路径只对着**替身适配器**通过，真实 `agent-hooks` / `agentseam` 不在本机 PATH 上、没有实时回合证据；同时**退出「为 Gemini CLI / OpenCode 在内核里造原生 hook 方言」的想法**。真适配器装到 PATH 且实时跑通、回滚也验证过之后，才另开变更提议删除自研胶水。

> 本目录只使用**离线、合成/脱敏数据**：没有调用模型、没有联网、没有改真实 `~/.harness`、`~/.claude`、`~/.gemini`、`~/.config/opencode` 或任何真实工具配置，也没有发布或联系客户。所有演练都在一个 `mktemp` 临时目录里的临时 `HOME` / `HARNESS_HOME` 下进行，成功即删除（失败保留）。

## 范围与来源

| 项 | 值 | 来源 |
|---|---|---|
| 日期 / 机器 | 2026-12-22，负责人的 Mac（darwin arm64），离线 | — |
| harness | 本分支构建的 0.2.0（`target/debug/harness`） | 实测 `--version` |
| Gemini CLI | **0.74.1**（`~/.npm-global/bin/gemini` → `@google/gemini-cli`，`package.json` sha256 `7ecd0e6b…`） | 实测 `gemini --version`；hook 事件与载荷来自包内 `bundle/docs/hooks/reference.md`（sha256 `103bab9f…`） |
| OpenCode | **2.6.5**（`~/.opencode/bin/opencode`，sha256 `fda2c78c…`）；插件 API `@opencode-ai/plugin` **1.2.27**（sha256 `7c97113f…`） | 实测 `opencode --version`；事件名来自 `@opencode-ai/sdk` 1.2.27 的 `types.gen.d.ts` |
| 借用适配器 | **不在本机 PATH 上**（`which agent-hooks` / `which agentseam` 为空，`~/.agent-hooks` 不存在）→ 用**替身** `stub/bin/agent-hooks` + `stub/opencode_plugin_bridge.py` 模拟其三个调用（`install` / `uninstall` / `hook`）与生命周期信封；替身 sha256 记在 `results/drill.json` 的 `pinned.adapter` | 实测 `which`；替身源码 |
| 版本注记 | eco-01 的盘点（2026-12-22）记 OpenCode 1.19.5；同一路径今天报 `opencode v2.6.5`。本实验钉住今天实测值 2.6.5，差异**记录但未解决** | `results/drill.json` `pinned.versions_note` |
| 原始事实 | `results/drill.json`（脱敏；54 条内部断言 + 完整步骤与 hook 事件） | `run.py` 生成 |

支持级别沿用 `docs/integrations.md`：Gemini CLI、OpenCode 都仍是 **`experimental`**——没有对着真实 CLI 的端到端实时回合，本轮只在临时机器里对着替身做了确定性探针。

## 选中的两个工具与共用适配路径

| 工具 | 固定版本 | 共用适配路径 | 今天可借用 | 值得等上游 | 需要自己补 |
|---|---|---|---|---|---|
| Gemini CLI | 0.74.1 | `harness integrate gemini` → `adapter_wire::wire` → `~/.agent-hooks/hooks.json`（7 个事件指向 `harness hook auto`）→ 适配器装 `~/.gemini/settings.json` | 原生 hook：`BeforeTool`/`AfterTool`/`BeforeAgent`/`AfterAgent`/`SessionStart`/`SessionEnd`/`PreCompress`，exit 2 拦截 + JSON 决策 | 真适配器在 PATH 上并实时跑通；适配器自己的 `uninstall`；`SubagentStop`（0.68.0 新增，映射到 `AfterAgent`）是否要用 | `hooks::normalize_borrowed_payload`（77 行）把适配器生命周期信封展平成 harness 事件；`adapter_wire.rs`（非测试 375 行）合并/移除 `hooks.json` 并调适配器安装；`map_adapter_agent`（11 行）；把 `AfterAgent` 的 exit 2 映射成「拒绝停止」 |
| OpenCode | 2.6.5 | `harness integrate opencode` → 同一份 `~/.agent-hooks/hooks.json` → 适配器装进程内插件（替身写 `~/.config/opencode/plugins/eco02-agent-hooks.json`，经 `opencode_plugin_bridge.py` 派发） | 进程内插件 API（`chat.message`、`tool.execute.before`（throw 拦截）、`tool.execute.after`、`event`）；同一份 `hooks.json` | 真适配器的分阶段插件桥；`session.idle` 上「阻止停止」的真实语义（插件 `event` 回调返回 void，文档未定义 block-on-idle——替身桥模拟了 `continue`）；离线 changelog（未知升级面） | 插件桥把 `tool.execute.before` 的拒绝翻译成 throw、把 `session.idle` 的拒绝翻译成 continue（仅替身桥；真适配器未知）；`map_adapter_agent("opencode")` |

**今天可借用**（harness 已有、本轮实测复用）：`harness hook auto` 方言（stdout 上下文 + exit 2 拒绝）、`adapter_wire` 胶水、共享 skill `~/.agents/skills/harness/SKILL.md`、单份 `.harness/project.toml`、任务包 `task export/import`（`harness.task.bundle/v1`）、Orca 共存（外部 hook 保留）、CC Switch 共存（provider/模型别名归它，harness 只读别名、不写 `~/.cc-switch`，本演练不碰它）。

**值得等上游**：真适配器 `agent-hooks` / `agentseam` 装到 PATH 并有一次实时端到端；适配器自己的 `uninstall`（harness 明确留给它）；OpenCode 停止门语义；Gemini `SubagentStop`；OpenCode 离线 changelog。

**需要自己补**：`adapter_wire.rs`（375 行非测试）+ `normalize_borrowed_payload`（77 行）+ `map_adapter_agent`（11 行）；各工具停止门的映射；适配器信封须保留顶层 `transcript_path` / `source`（替身保留了；真适配器未知——否则 `SessionEnd` 留不下转录、`SessionStart` 看不到 resume）。

### 固定验收条件与回退方式

- **同一任务**：`fixture/slugify.py` + `fixture/check.sh` + `fixture/.gitignore`（D1 折叠重复连字符、D2 去首尾连字符、`verify` 跑 `sh check.sh`；`.gitignore` 忽略 `__pycache__/` 与 `*.pyc`，演练环境同时设 `PYTHONDONTWRITEBYTECODE=1`）。任务 id `T-eco02-20261222-eco-02-handoff-slugify-collapses`。
- **交接**：第一名做到 D1 → `task export` 出任务包 → 第二名 `task import`、`task focus` → 做到 D2 → `dod check` → `done`。
- **验收**：D1、D2、`verify` 都有证据 id；`done` 关闭任务且所有项 pass/skip。
- **回退**：在临时机器的副本上 `harness integrate gemini opencode --remove`（清 harness 事件与 skill、保留外部 hook）→ vendor `uninstall`（清每工具件）→ 重新 `harness integrate gemini` 恢复 1 条 harness `Stop`；整机 `rm -rf` 临时目录。

## 一项暂缓自研的能力

见 [deferral.json](deferral.json)（字段对齐 #88 RSI-014 的 `harness.rsi014.deferral/v1`；时机输入用 #86 的 `harness evolve queue --timing` 回放，不依赖其代码）：

- **暂缓什么**：不在内核里为 Gemini CLI / OpenCode 造原生 hook 方言；等借用适配器被实时证明。
- **等谁**：harness 生态负责人（`owner` 字段里写 harness 生态负责人）。
- **何时复查**：`next_review_at = 2026-12-29T11:11:00Z`（7 天后），`wait_cap_at = 2027-01-05T11:11:00Z`，最多 3 次复查、成本上限 0。
- **什么客户阻塞会提前触发**：客户或内部团队在 Gemini CLI / OpenCode 的停止门或授权门被卡住 → 立即复查（`delivery_harm`）。回放结果：未知成本 → `owner_review`（不是 `wait`，也不是 0）；客户阻塞 → `now`（先止损）。
- **到期退路**：保留借用适配器路径与自研胶水，不造新方言；由 `fallback_executor`（harness 生态负责人）执行。

## 第一名 worker：只打通 Gemini CLI

最小配置见 [minimal/config.json](minimal/config.json)；脱敏样例见 [samples/gemini/events.json](samples/gemini/events.json)；失败例也记在该文件的 `failure_examples` 和 `results/drill.json` 的 `failures`。

**步骤与实测**（`worker1` 段）：

1. `harness engineer add … w1`、`harness init --verify "sh check.sh"`（契约由临时 chat 通道接受，只在临时 home）。
2. 先植入外部 hook：`~/.agent-hooks/hooks.json` 里一条外部 `Stop` + `SessionStart`，`~/.gemini/settings.json` 里一条外部 `BeforeTool`。
3. `harness integrate gemini` → `hooks.json` 有 7 个 harness 事件各 1 条（`SessionStart`/`UserPromptSubmit`/`PreToolUse`/`PostToolUse`/`Stop`/`PreCompact`/`SessionEnd`），`Stop` 共 2 条（1 外部 + 1 harness），外部 `Stop` 保留；Gemini 设置里 7 个事件各 1 组 `eco02-agent-hooks`（替身装的），外部 `BeforeTool` 保留；共享 skill 写入；适配器 `install --harness gemini-cli` 被调用。
4. `task new`（D1/D2 两个 check）；在 handoff 的 `## Next steps` 写入下一步；`brief` 显示 `Task in hand:` 与 `Next:`。
5. Gemini 原生事件经替身适配器 → 生命周期信封 → `harness hook auto`：
   - `SessionStart` → 简报含 `Task in hand:`；
   - `BeforeAgent` → 记入 inbox（M-1），`inbox triage M-1 --kind task --task <id>` 归类；
   - `BeforeTool` 安全命令 `git status` → exit 0；
   - `BeforeTool` `git push --force origin main` → exit 2 拒绝并生成授权请求，`auth withdraw` 撤回；
   - `AfterAgent`（= Stop）DoD 未完成 → exit 2「Do not stop here」；`stop_hook_active: true` → exit 0 放行。
6. 只修 D1、提交、`dod check` → D1 pass（带 `E-…` 证据）、D2 fail、`verify` fail；`checkpoint` 写下一步；`task export` 出 3525 字节的任务包（含两个 check 与下一步，0 条证据记录——任务包不携带回执）。

**失败例**（`failures` 段，每个都在独立临时目录）：

| 失败例 | 实测结果 | 含义 |
|---|---|---|
| PATH 上没有借用适配器 | `integrate` exit 0，只写共享 skill；不生成 `hooks.json`；`doctor` 报 `wired in (user)`（skill-only） | 技能装了但门不生效；`doctor` 的 `wired` 不代表有 hook |
| 没有适配器时把 Gemini 原生载荷直接喂给 `harness hook auto` | exit 0、无输出、无 stderr（静默 no-op） | 这就是必须走借用适配器的原因 |
| 没有注册人类通道时 `integrate --remove` | exit 4，skill 仍在，什么都没改 | 卸载是人（终端）的决定 |
| 适配器在但 `install` 失败 | `integrate` 仍 exit 0，打印 `agent-hooks install --harness gemini-cli failed`；`hooks.json` 写了、`wired.json` 写了；**`doctor` 仍报 `wired in (user)`**；Gemini 设置没被改 | 真适配器安装失败会被 `integrate` 的成功退出码和 `doctor` 掩盖，需要看输出 |

**回退步骤**：`harness integrate gemini --remove`（人终端；移除 skill 与 `hooks.json` 里的 harness 条目，外部 hook 保留）→ `agent-hooks uninstall --harness gemini-cli`（vendor 卸载，清 Gemini 设置里的适配器组）→ 需要时重新 `harness integrate gemini`。

## 第二名 worker：用 OpenCode 独立复用

样例见 [samples/opencode/events.json](samples/opencode/events.json)；作者介入单独记录见 [samples/author-interventions.json](samples/author-interventions.json)（`interventions = 0`，`author_minutes = unknown`，不是 0）。

**步骤与实测**（`worker2` 段）：

1. `harness integrate opencode` → 复用同一份 `~/.agent-hooks/hooks.json`（7 个 harness 事件各 1 条，**不重复**；`Stop` 仍是 1 外部 + 1 harness），适配器 `install --harness opencode` 写 `~/.config/opencode/plugins/eco02-agent-hooks.json`（替身），共享 skill 已存在。
2. `harness task import <bundle>`（→ w2 的 home，owner 从 eco02-w1 变 eco02-w2，历史记 `imported from a portable bundle`）→ `task focus` → `handoff --check` exit 0 → `brief` 显示 `Task in hand:` 与 `Next:`。
3. OpenCode 插件事件经 `opencode_plugin_bridge.py`（替身桥）派发：
   - `session.created` → 简报含 `Task in hand:`；
   - `chat.message` → 记入 inbox（M-1），triage；
   - `tool.execute.before` 安全命令 → `allow`；`git push --force origin main` → `block` + `action: throw`（模拟插件 throw 拦截），生成授权请求并 `auth withdraw`；
   - `session.idle`（= Stop）DoD 未完成 → `block` + `action: continue`（「Do not stop here」）；`stop_hook_active: true` → `allow`。
4. 复验：`dod check` → D1 pass（从仓库重跑，**任务包不带回执**）、D2 fail、`verify` fail；修 D2、提交、`checkpoint`、`dod check` → 全 pass；`done` 关闭任务（D1/D2/`verify` 都有 `E-…` 证据）；`session.end` exit 0。

**验证到的四件事**：

| 要求 | 证据 |
|---|---|
| 交接完整 | 任务包带 2 个 DoD check 与下一步；w2 导入后 `task_before.dod` 2 项、`handoff --check` exit 0、`brief` 有任务与 `Next:`；D1 在 w2 从仓库重跑 pass，D2 完成后 `done` 关闭，D1/D2/verify 均带证据 |
| 原 hook 保留 | 外部 `Stop`/`SessionStart` 在 `hooks.json` 保留；外部 `BeforeTool` 在 Gemini 设置保留；卸载后仍在 |
| 无重复停止判断 | `hooks.json` 的 `Stop` 共 2 条（1 外部 + 1 harness），7 个 harness 事件各 1 条；w2 复用后计数不变 |
| 卸载/回滚可用 | 副本上 `integrate --remove` exit 0 → harness 事件 0、skill 移除、外部 hook 保留；vendor uninstall 清掉 Gemini 适配器组与 OpenCode 插件清单；重新接入恢复 7 事件与 1 条 harness `Stop`；`doctor` 回滚后报 `not wired in` |

**作者介入单独记录**：`samples/author-interventions.json` —— 第二名 worker 复用期间作者介入 **0 次**（回放全程无交互提示、无对共享文件的手改），**人工分钟未知**（回放无人在环，不写 0）。

## 成本对照表

`results/drill.json` 的 `cost` 段（schema `harness.eco02.cost/v1`）。**每一格都带来源标签；未知写 `null`/`unknown`，不写 0，也不拿「预计省下的工时」冒充实测。**

| 维度 | 独立接入（每个工具各写一套） | 复用路径（第二名 worker 实测） | 来源 |
|---|---|---|---|
| 实施 | **未知**（没有建过独立接入基线） | **1 条命令**：`harness integrate opencode`，**0 个手写文件**（复用同一份 `hooks.json` 与 skill）；毫秒数见 `results/drill.json` 的 `cost.rows.reuse.implementation.detail` | 实测回放；独立侧 `unknown` |
| 交接 | **未知** | **3 条命令**：`task export`、`task import`、`task focus`；任务包 3525 字节；毫秒数见 `cost.rows.reuse.handoff.detail` | 实测回放；独立侧 `unknown` |
| 复验 | **未知** | **3 次 `dod check`**（每次跑 `verify` + D1 + D2）；任务包不带回执，D1 在 w2 重跑；毫秒数见 `cost.rows.reuse.reverify.detail` | 实测回放；独立侧 `unknown` |
| 维护 | **未知** | **3 个共享文件**（`hooks.json`、共享 skill、`.harness/project.toml`）；第二个工具新增 1 个文件（适配器自己的插件清单，非手写） | 实测回放；独立侧 `unknown` |
| 人工分钟 | **未知** | **未知**（离线脚本回放，无人在环） | 两侧均 `unknown` |
| 代理指标（非基线） | 现有内核方言（ZCode）：`hooks.rs` 50 行、`integrations.rs` 92 行提到 zcode | 借用胶水：`adapter_wire.rs` 非测试 375 行 + `normalize_borrowed_payload` 77 行 + `map_adapter_agent` 11 行 | 实测 `grep -c` / 行数（`ee63075`）；是代理，不是独立接入基线 |

- **探路成本由谁承担**：**组织**（issue #91 / 路线图 #14 明确「让组织承担一次探索成本」；回放里是第一名 worker 的会话做了 6 条写命令，第二名 8 条）。`exploration_cost.bearer` 记的是决定来源，不是实测人工分钟。
- **从第几次复用可能回本**：**收益未知**。第 1 次复用（第二名 worker）实测只新增 1 条 `integrate` 命令、0 个手写文件；但由于独立接入一侧没有实测基线，**无法算出第几次回本**，也不拿预计工时凑数。
- 实测计数（仅参考，数字见 `cost.exploration_cost`）：回放命令数 w1 6 / w2 8；墙钟是脚本时间，不是人工时间。

## 升级回放：一次相关、一次无关

规则：**只在影响目标能力（hook 事件、hook 载荷、policy）时重测**。素材来自固定版本 Gemini CLI 0.74.1 包内 `docs/changelogs/index.md`（见 [upgrades.json](upgrades.json) 与 `results/drill.json` 的 `upgrades` 段）：

| 变更 | 影响目标能力？ | 是否重测 | 结论 |
|---|---|---|---|
| **相关**：v0.68.0（2026-11-10）新增 `SubagentStop` hook 事件映射（#30111） | 是：改了 hook 事件面 | **是** | 对 0.74.1 包内只读探测：7 个已接事件都在；`SubagentStop` 映射到 `AfterAgent`；重放 `AfterAgent` 停止门探针（未完成 DoD → exit 2，`stop_hook_active` → exit 0）。结论：7 个已接事件无退化；`SubagentStop` 未被 harness 接线（未知，不用）；`AfterAgent` 仍是停止门 |
| **无关**：v0.71.0（2026-11-24）异步 PowerShell 解析与 UI 响应（#30334） | 否：不碰 hook / 载荷 / policy | **否** | 跳过，不花重测 |

OpenCode 2.6.5 本机只有二进制、没找到离线 changelog，升级面**未知**（未重测）。`upgrades.json` 的 `relevant.probe` 同时记录了 live 探测（7 个事件、映射、两个探针退出码）与 `stop_*_exit`。

**新路径独立通过且可回退才提议删除补丁**：本轮新路径只对着**替身适配器**通过，回滚已验证（见上），但**不算独立通过**，所以**不提议删除**。删除条件写进决定：真适配器装到 PATH → 实时 Gemini CLI 与 OpenCode 回合记录到停止门与授权门 → 该实时接线下回滚也验证过 → 另开变更并获负责人批准，才提议删自研胶水。

**缺安装或授权的替身、未知项与后续条件**：真适配器不在 PATH（用替身，标注 `pinned.adapter`）；没有真实模型回合（0 费用）；OpenCode 1.19.5 → 2.6.5 差异未解决；`session.idle` 阻止停止的真实语义未知；`SubagentStop` 未用；真适配器是否保留顶层 `transcript_path` / `source` 未知。支持级别维持 `experimental`（见上）。

## 决定：保留还是退出自研

`results/drill.json` 的 `decision` 段（`harness.eco02.decision/v1`）：

- **决定：保留自研胶水**（`adapter_wire.rs` 375 行非测试 + `normalize_borrowed_payload` 77 行）——因为新路径只在替身下通过、真实适配器不在 PATH 且无实时证据；回滚可用是必要条件，不是充分条件。
- **同时退出**「为 Gemini CLI / OpenCode 在内核里造原生 hook 方言」的想法（不为每个厂商长新事件表）。
- **删除条件**（满足后再另开变更提议删除）：真适配器在 PATH 上；实时 Gemini CLI 与 OpenCode 回合记录到停止门与授权门；该接线下回滚验证过；负责人批准。

## 复现命令

前置：已构建 harness（`(cd rust && cargo build --locked --bin harness)`；产物在 `target/debug/harness`）。离线、无模型调用、不写真实 home：

```sh
# 一键：演练（worker1 Gemini + worker2 OpenCode + 回滚 + 失败例 + 升级 + 暂缓 + 成本表）
#       → 离线校验 → 测试；末行以 eco02-replay-ok 开头
sh experiments/eco-02/replay_eco02.sh

# 也可以分步：
python3 experiments/eco-02/run.py --scratch /tmp/eco02-dev --results /tmp/eco02-dev-results
python3 experiments/eco-02/check_results.py --results /tmp/eco02-dev-results
python3 experiments/eco-02/test_eco02.py
```

`replay_eco02.sh` 只在一个 `mktemp` 临时目录里操作（`--keep` 可保留；失败自动保留），成功打印：

```text
eco02-replay-ok eco02-drill-ok checks=54/54 task=T-eco02-20261222-eco-02-handoff-slugify-collapses w1_dod_D1=pass w2_state=done stop_entries=2 harness_stops=1 rollback=0 decision=keep out=…
```

`python3 experiments/eco-02/check_results.py` 末行 `eco02 checks: 107/107 passed`；`python3 experiments/eco-02/test_eco02.py` 末行 `eco02 tests: 11/11 passed`。重跑 `run.py` 会生成新的 `E-…` 证据 id 并覆盖 `results/drill.json`，所以正文不引用这些 id；只有 `harness prove` 记录的入库证据在 [results/evidence/](results/evidence/) 里固定可查。

## 目录

| 路径 | 内容 |
|---|---|
| [run.py](run.py) | 离线演练：临时机器（`user-home` + `harness` 两个临时 home）、w1 Gemini、w2 OpenCode、回滚、失败例、升级回放、暂缓回放、成本表、决定、54 条内部断言；写 `results/drill.json` |
| [check_results.py](check_results.py) | 离线校验已提交的 `results/drill.json` 与版本化文件（107 条） |
| [test_eco02.py](test_eco02.py) | 11 条测试：版本化文件、替身映射、未知不当 0、版本钉住、每类场景、`check_results.py`、回放脚本、fixture `.gitignore`、离线重跑 |
| [replay_eco02.sh](replay_eco02.sh) | 一键回放：演练 → 校验 → 测试；末行 `eco02-replay-ok …` |
| [fixture/slugify.py](fixture/slugify.py) · [fixture/check.sh](fixture/check.sh) · [fixture/.gitignore](fixture/.gitignore) | 固定交接任务（修复前）与门禁：D1 折叠重复连字符、D2 去首尾连字符；`.gitignore` 忽略 `__pycache__/` 与 `*.pyc`（`check.sh` 的 `import slugify` 在 Python 3.14 会写字节码，否则 `committed` 检查失败） |
| [stub/bin/agent-hooks](stub/bin/agent-hooks) | **替身**适配器（非真 `agent-hooks`）：`install` / `uninstall` / `hook`，把 Gemini 原生事件与 OpenCode 插件事件包成 harness 读的生命周期信封 |
| [stub/opencode_plugin_bridge.py](stub/opencode_plugin_bridge.py) | **替身** OpenCode 插件桥：`tool.execute.before` 拒绝 → `throw`，`session.idle` 拒绝 → `continue` |
| [samples/gemini/events.json](samples/gemini/events.json) · [samples/opencode/events.json](samples/opencode/events.json) | 脱敏原生事件样例与失败例（`source: synthetic`） |
| [samples/author-interventions.json](samples/author-interventions.json) | 第二名 worker 的作者介入记录（0 次；人工分钟未知） |
| [minimal/config.json](minimal/config.json) | 第一名留下的最小配置、命令与回退步骤 |
| [deferral.json](deferral.json) | 暂缓自研记录（#88 字段）+ #86 `--timing` 回放输入 |
| [upgrades.json](upgrades.json) | 相关 / 无关升级回放与探测 |
| [results/drill.json](results/drill.json) | 一次真实运行的脱敏结果（`harness.eco02.drill/v1`） |
| [results/evidence/](results/evidence/) | `harness prove` 的证据元数据（脱敏后入库）：`E-20261222-6b3530` = 回放（`sh experiments/eco-02/replay_eco02.sh \| tail -1`，exit 0，@ `e6d5af9`）；`E-20261222-849cf6` = 全量门禁（`sh /tmp/harness-verify-locked.sh make verify`，exit 0，@ `9702105`）；`E-20261222-10b2b9` = 合并 main 后的全量门禁（同命令，exit 0，30 个测试套件全 ok，@ `d3d0543`）；`E-20261222-77557f` = 再次合并 main 后的全量门禁（同命令，exit 0，30 个测试套件全 ok、含 `tests/eco_02.rs` 2 条，@ `c24e8b0`，即最终交付 head 的父提交） |

## 局限

- **替身不是真适配器**：`agent-hooks` / `agentseam` 不在本机 PATH，`stub/` 只模拟 `install`/`uninstall`/`hook` 与生命周期信封；没有真实 CLI 回合、没有真实模型调用（费用 0）。因此 Gemini CLI / OpenCode 级别保持 `experimental`。
- **OpenCode 插件桥是替身**：`session.idle` 上「阻止停止」的真实语义（`continue`）是模拟的；插件 `event` 回调返回 void，真实适配器怎么阻止未验证。
- **独立接入基线未建**：成本表的独立一侧全为 `unknown`（收益未知）；「代理指标」是现有 ZCode 内核方言的源码行数，不是独立接入成本。
- **版本差异未解决**：eco-01 记 OpenCode 1.19.5，今天同路径报 2.6.5；本实验只钉今天实测值。
- **只重放了一个相关升级**：Gemini 0.74.1 包里能离线读到的 hook 事件面变更是 v0.68.0 的 `SubagentStop`；其它版本条目未逐一核查；OpenCode 无离线 changelog。
- **任务包不带回执**：D1 在第二名 worker 处是重跑 `dod check` 通过的，不是复用第一名的回执（这是产品行为，已如实记录在 `cost.rows.reuse.reverify.detail.note`）。
- **人工分钟未知**：离线回放无人在环；作者介入次数是 0（脚本实测），人工分钟不写 0。
