# RSI-008 · 验证按任务裁剪 brief 能否省下 30% 上下文（issue #24）

> **2026-12-24 第二轮（离线）：** 第一轮的“下一条假设”（把常驻契约/技能搬出首轮能省 30%）已离线证伪——拿掉所有可拿掉的
> harness 文本，上界也只有 19.0%，见[第二轮](#第二轮2026-12-24--离线把常驻文本搬出首轮上界也到不了-30)。下面第一轮的内容按记录原样保留。

## 结论

**未达标（not met），按冻结规则如实判定；负结果，不粉饰。**

按任务裁剪的 brief 版式（`[brief] mode = "trimmed"`，`harness brief --mode trimmed`）确实把 brief 文本本身
缩小了 **37.7%**（6 个场景中位数，字符数：探索集 38.1%、留出集 35.0%），却**没有**省下 30% 的真实上下文
Token：首轮模型调用实际输入 Token 只少了 **2.1%**（探索 2.2%、留出 1.7%）；单次会话全程 Token（结果信封
`input+output+cache_creation+cache_read`）中位数少 **2.9%**，把首次与恢复两次运行合起来的整会话 Token 中位数
少 **3.8%**（14,205 vs 14,766）。原因很直接：固定系统提示与工具定义占了首轮输入约 6.2–6.4k Token 中的绝大
部分，brief（约 1.7–2.1k 字符，真实路径下）只是其中一小块；裁掉 0.7k 字符只值约 0.14k Token。

**但它不是没有价值：** 它在不增加任何成本的前提下把**授权**（待批准请求、契约削弱、阻塞原因）固定进了
不可丢弃的必须项块——冻结默认版式在留出场景 `H1-long-compact` 上**漏掉了待批准请求 id**，被冻结检查器
直接否决（默认版 1/6 场景被否决，裁剪版 0/6）。恢复成功率 11/12 对 8/12（裁剪不差），重读次数 0 对 0，
人工干预 0 对 0，全程 Token 中位数 14,205 对 14,766（裁剪略少 2.9%）。

| 冻结门槛（协议） | 实测 | 结果 |
|---|---|---|
| 主假设：brief 字符中位数 −30% | **−37.7%** | 通过 |
| 主假设：首轮输入 Token 中位数 −30% | **−2.1%** | **未通过** |
| 门禁：裁剪版无否决 | 0/6 否决（基线 1/6） | 通过 |
| 门禁：恢复成功率不差于基线 | 11/12 vs 8/12 | 通过 |
| 门禁：补读次数不差于基线 | 0 vs 0（每会话 0 次文件重读） | 通过 |
| 门禁：全程 Token 不差于基线 | 14,205 vs 14,766（−2.9%） | 通过 |
| 门禁：人工干预不差于基线 | 0 vs 0 | 通过 |
| 留出集主假设（字符 / Token） | −35.0% / −1.7% | 未通过（Token） |
| 留出集无否决 | 0/2 vs 基线 1/2 被否决 | 通过 |

**判定：`not_met`。** 30% 的“上下文”若按 brief 文本算成立，按真实模型输入 Token 算不成立；协议同时要求两者
都 ≥30%，所以是未达标。**采用建议：不因“省 30% 上下文”采用裁剪版式**；是否因为“必须项不丢”而采用由
负责人决定（裁剪版作为**安全修复**而非省 Token 的优化，可回退到默认版式）。

## 复核（2026-12-24 · main `ec499cd` · harness 0.2.8）

本页其余数字都是 2026-12-22 在基线 `571a0a4` 上的**记录值，原样保留**。今天用同一套冻结场景与脚本、以 `ec499cd`
构建的 `target/debug/harness`（0.2.8，`[brief] max_chars` 取默认）重跑了**确定性 brief 测量**（无模型调用；
输出写到临时目录，没有覆盖 `results/`），字符代理已经漂移：

| 指标（确定性测量） | 记录值（`571a0a4`） | 复核值（`ec499cd`） |
|---|---:|---:|
| brief 字符中位数节省（全部 6 场景） | **37.7%** | **25.1%** |
| 同上：探索集 / 留出集 | 38.1% / 35.0% | 27.2% / 22.8% |
| 默认版字符中位数 | 2042.0 | 2032.0 |
| 裁剪版字符中位数 | 1285.5 | 1521.5 |
| 默认版被否决场景 | 1/6（`H1-long-compact` 漏掉待批准 id） | **0/6** |
| 裁剪版被否决场景 | 0/6 | 0/6 |

（`chars` 含临时世界的真实路径长度，换一个 `TMPDIR` 会差约 ±0.1 个百分点；路径脱敏口径 `chars_recorded`
同样从 39.3% 降到 26.2%，方向一致。）

漂移原因（逐行对比 `X1-long-task` 两臂的 brief 文本）：

1. **待批准行变长**：`Waiting:` / `Auth:` 现在带上请求标题与范围提示
   （`approvals pending: Publish the release notes… (R-…) [publish, needs your harness auth plan]`），两臂各 +约 84 字符。
2. **裁剪版多出一行** `Priority ladder: incident > exposure > gate > hygiene …`（约 170 字符）。两种版式都会渲染
   这一行（`rust/src/brief.rs` 的 `render_default_brief` 与 `render_trimmed_brief` 都会 push
   `tasks::ladder_line`），但在同一字符预算下只有裁剪版放得下，默认版把它连同 `Also open:` 一起裁掉。
3. `Task in hand:` 改成“标题在前、id 在括号里”，长度基本持平。

净效果：默认版字符数几乎没变，裁剪版涨了约 236 字符，字符代理的节省因此从 37.7% 降到 25.1%。
**结论不变：仍是 `not_met`。** 真实首轮输入 Token 节省（2.1%）需要付费 headless 调用才能复核，本次没有重跑；
字符代理缩小只会让主假设离 30% 更远，不会让它成立。

**更要紧的发现：这个字符代理主要由 brief 的字符预算决定，而不是由版式决定。** 默认版式会一直写到
`[brief] max_chars` 的上限，裁剪版式写完必须项就停（6 个场景中位数稳定在约 1520 字符）。用同一个二进制、
只改预算测同一套场景：

| `[brief] max_chars` | 默认版字符中位数 | 裁剪版字符中位数 | 字符节省中位数（全部 / 留出） |
|---:|---:|---:|---:|
| 2000 | 1930 | 1520 | 20.5% / 20.3% |
| 2400 | 2398 | 1520 | **37.9% / 35.9%** |

也就是说，只要把默认预算调大，“省 30% 字符”随时可以重新成立，而首轮输入 Token 并不会因此多省——这正是协议
要求同时按真实 Token 判定的原因。引用本实验的 37.7% 时，必须连预算一起引用。（这组预算对照是单独一次构建上
跑的，两行之间只差 `max_chars`；它的 2000 行 20.5% 与上表的 25.1% 差两个百分点，是因为默认版式在预算边界上
多丢或多留了一行可选内容——要看的是两行之间的落差，不是绝对值。）

另一处变化：**“默认版式漏掉待批准 id”这个失败案例已被上游修掉**（roadmap #14 中的 #87）。复核中 6 个场景 ×
两臂全部 `vetoed=False`——预算不够时默认版式先丢 `Also open:`，不再丢 `Waiting:`。所以下文“失败案例”第 1、2 条
是**历史记录，不是当前产品行为**，裁剪版“必须项不丢”的那部分收益现在默认版式也有了；本实验的采用建议
（不因省 Token 采用）不变，而“作为安全修复采用”的理由已经不成立。

复核命令（输出写临时目录，不改 `results/`）：

```sh
python3 experiments/rsi-008/measure_brief.py --binary target/debug/harness \
  --out /tmp/rsi-008-recheck/brief.json
```

复核时 `world.py` 做了一处**机械修复**：`harness task new` 现在先打印标题、再打印 `(T-…)`，原来的
`out.split()[0]` 取到的是标题首词，`measure_brief.py` 与 `probe.py` 都会直接报错（`FileNotFoundError`，
handoff 路径）；现在从首行括号里的 `T-…` 取 id（`task_id_of`）。场景、关键词、门槛、两臂与否决规则都没动，
`results/` 没有重录。`FREEZE.json` 新增 `amendments`，把 `world.py` 的冻结哈希、新哈希与理由并列保留；
`tests/test_results.py` 既继续校验全部冻结哈希（原保证不变），也校验每条修订都带着原哈希与理由。

## 第二轮（2026-12-24 · 离线）：把常驻文本搬出首轮，上界也到不了 30%

**结论：第一轮提出的“下一条假设”在离线计算里已被证伪（`falsified_offline`），不需要付费运行。** 假设说：只有
把常驻契约/技能搬出首轮（改由 `harness brief` 或按需加载），首轮输入 Token 才能降 30% 以上。把**每一个可以拿掉的
harness 字节**都拿掉（`CLAUDE.md` 里的契约块、技能列表项、`UserPromptSubmit` 注入行，连同 Claude Code 包在它们外面
的框架文字），在最有利于假设的 Token 密度下，首轮输入 Token 中位数也只少 **19.0%**（6 个场景都在 18.7–19.0%）；按
第一轮的证伪条件字面计算（保留默认 brief，只去掉常驻 `CLAUDE.md` 契约与技能注入）只少 **15.3%**。要达到 30%，
harness 文本得是每 Token 2.63 个字符；第一轮 6 组配对实测是每 Token 4.15–4.88 个字符。

**为什么到不了：** 首轮那约 6.6k Token 里，Claude Code 自己的系统提示、四个工具定义和探测提示词约 **4.9k（约 74%，
估计值）**，harness 能改的全部加起来约 **1.7k**（其中 brief 约 0.47k）。即使整个不装 harness（连 brief 一起拿掉，
按冻结否决规则不可接受，因为必须项全丢），也只少 **27.0%**。第一轮写的“固定系统提示约 6.1k Token”把 harness 的
常驻契约也算进了“固定”部分；本节把它拆开了（第一轮原文照旧保留）。

### 怎么拆的

第一轮记录了真实的首轮输入 Token（`results/probe.json`）和两臂的 brief 原文，但没有记录首轮里其他 harness 文本。
本轮离线补上：

1. **原文（实测）：** [`decompose.py`](decompose.py) 用第一轮的基线二进制（由 `571a0a4` 构建，0.2.0）和同一个
   `world.build_world(..., for_model=True)` 重建 6 个冻结场景的世界，取出 `harness integrate claude --scope user`
   写进 `~/.claude/CLAUDE.md` 的契约块、`~/.claude/skills/harness/SKILL.md` 的名称与描述（Claude Code 按名称+描述
   列出技能，正文要调用 Skill 工具才读入）、`harness hook session-start --agent claude`（source=startup）输出的 brief、
   `harness hook prompt --agent claude` 对冻结探测提示词的输出 → [`results/resident.json`](results/resident.json)。
   仓库里没有 harness 写的 `CLAUDE.md`/`AGENTS.md`（user 级集成只写用户主目录）。重建的 brief 与第一轮记录的逐字相同
   （审批 id 屏蔽后），只有 `H1-long-compact` 多一行 `Waiting:`：brief 的字符预算计入真实 handoff 路径，第一轮
   macOS 临时路径更长，把这一行挤掉了——也就是第一轮记录的那次否决。
2. **密度（实测）：** 两臂只差 brief，所以每个场景“默认−裁剪”的首轮 Token 差除以 brief 字符差，就是这个模型分词器
   对 harness 文本的实测密度：6 组为 0.205–0.241 Token/字符，合并 0.2297（每 Token 4.35 字符）。
3. **估计（标明）：** 其余各部分 Token = 字符数 × 密度。判定用**最密**的一组（0.2410，每 Token 4.15 字符），即
   harness 占比最大、节省最大的取法；合并密度只作中心估计。Claude Code 的包装文字按偏大的余量计入可拿掉部分：
   用户记忆包装 512 字符、技能列表包装 128、每个 hook 注入包装 128；天花板一行里 brief 的真实路径按 256 字符计
   （记录里是 9 字符的 `<SCRATCH>`）。
4. **判定（[`bound.py`](bound.py) → [`results/bound.json`](results/bound.json)）：** 每个场景节省 = 拿掉部分的估计
   Token ÷ 默认臂首轮输入 Token（两次重复的中位数）；6 个场景取中位数。最佳情形在最密密度下 < 30% 即 `falsified_offline`。

### 首轮输入拆分（默认臂；字符 / 估计 Token，合并密度）

| 场景 | 首轮输入（实测） | 契约块 | 技能列表项 | 提示注入行 | brief（含真实路径余量） | CC 包装余量 | Claude Code 自身（余数） | 证伪臂 | 最佳情形 | 不装 harness |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| X1-long-task | 6602 | 3147 / 723 | 406 / 93 | 887 / 204 | 2054 / 472 | 206 | 4905 | 15.3% | 19.0% | 27.0% |
| X2-multi-layer | 6537 | 3147 / 723 | 406 / 93 | 742 / 170 | 2020 / 464 | 206 | 4881 | 15.5% | 18.7% | 26.6% |
| X3-resumed-long | 6598 | 3147 / 723 | 406 / 93 | 875 / 201 | 2049 / 471 | 206 | 4905 | 15.3% | 19.0% | 26.9% |
| X4-blocked-resumed | 6609 | 3147 / 723 | 406 / 93 | 899 / 206 | 2068 / 475 | 206 | 4906 | 15.3% | 19.0% | 27.0% |
| H1-long-compact（留出） | 6585 | 3147 / 723 | 406 / 93 | 874 / 201 | 2027 / 466 | 206 | 4897 | 15.3% | 19.0% | 26.9% |
| H2-resumed-cross-org（留出） | 6611 | 3147 / 723 | 406 / 93 | 884 / 203 | 2064 / 474 | 206 | 4912 | 15.3% | 19.0% | 27.0% |
| **中位数（最密密度）** | | | | | | | | **15.3%** | **19.0%** | 27.0%（不可接受） |

三个节省列都按最密密度计；合并密度下分别是 14.6% / 18.1% / 25.7%。只有首轮输入是实测，其余 Token 都是估计。

| 拿掉的集合 | 中位节省（最密） | 达到 30% 所需密度 | 可接受？ |
|---|---:|---:|---|
| 证伪臂：保留默认 brief，去掉 `CLAUDE.md` 契约与技能列表项 | 15.3% | 每 Token 2.12 字符 | 是 |
| 最佳情形：再去掉 `UserPromptSubmit` 注入行（只留 brief） | **19.0%** | 每 Token 2.63 字符 | 是 |
| 不装 harness：连 brief 一起去掉 | 27.0% | 每 Token 3.73 字符 | 否：必须项全丢，被冻结否决规则否决 |
| 敏感性：假如 SKILL.md 正文也在首轮 | 42.0% | 每 Token 5.82 字符 | 否：与 Claude Code 的加载方式不符 |

**结论所依赖的唯一假设：** SKILL.md 正文（6314 字符）不在首轮。依据：Claude Code 只按名称和描述列出技能（列表抬头是
“The following skills are available for use with the Skill tool”），正文要调用 Skill 工具才读入；第一轮探测的
`--tools Read,Glob,Grep,Bash` 里没有 Skill，24 次运行 0 次工具调用。技能列表项（406 字符）就算本来没出现在首轮，
也照样按可拿掉计入（偏向假设）。如果有一次带请求转储的运行证明正文确实常驻，敏感性一行（42%）才成立，那时证伪
不成立，应当付费复测。

**对今天产品的意义：** 回归测试同时把今天的 `rust/data/contract.md` 与技能描述放进同一计算，最佳情形仍 < 30%；
`rust/tests/docs.rs` 本来就给这两份常驻文本设了 3200/7300 字符预算。只要契约和技能描述不翻倍，这个结论就不会因为
文本增长而失效。

**没有做的：** 没有任何模型调用（没有运行 `claude`、`codex`，也没有调用分词计数接口）；`FREEZE.json` 与第一轮的
`results/` 未改动——不需要付费运行，所以也没有新协议可冻结。

### 复现（离线）

```sh
# 第一轮基线二进制（同“复现命令”第 1 步），然后：
python3 experiments/rsi-008/decompose.py --binary /tmp/rsi-008-build/harness-base \
  --out experiments/rsi-008/results/resident.json
python3 experiments/rsi-008/bound.py
python3 experiments/rsi-008/tests/test_round2.py
```

`rust/tests/rsi_008.rs` 的 `the_rsi008_round2_offline_bound_holds` 把 `tests/test_round2.py` 接入 `make verify`：
`bound.json` 等于从已记录 Token 与原文重算的结果、6 个场景齐全、字符数与原文一致、重建的 brief 等于第一轮记录、
记录里没有机器路径、两个可接受集合在每个场景都 < 30%、结论 `falsified_offline`。

### 下一条假设（第二轮）

**首轮 30% 不是 harness 够得着的目标：** Claude Code 自身约占首轮的 74%。值得测的是 harness 自己那份：把契约块
（约 0.72k Token，每轮都随缓存前缀重复）改为按需加载，能否在**真实多轮任务**里把 harness 自有的首轮 Token 减半，
同时不降低协议遵守度。可证伪方式：用带工作负载的多轮任务（第一轮探测 0 次工具调用，测不出这一点），比较“常驻契约”
与“只靠 brief + 按需 `harness playbook`”两臂的授权请求是否先于不可逆操作、证据引用、stop 门禁拒绝次数和补读次数；
任一项变差，则按需加载不可取，无论省多少 Token。这需要付费运行，应先由负责人定预算。

## 冻结与边界

| 项 | 值 |
|---|---|
| 起点（基线） | `origin/main` `571a0a44f3e15d5838439621385d67086cba9706`，默认版式 `[brief]` 未设 mode |
| 候选 | 分支 `rsi/24-brief-trim`，`[brief] mode = "trimmed"` 或 `harness brief --mode trimmed` |
| 冻结协议 | [`protocol.json`](protocol.json)，sha256 `c777fb82…`（见 [`FREEZE.json`](FREEZE.json)） |
| 冻结场景集 | [`scenarios.json`](scenarios.json)，sha256 `737c0e2c…`；探索 4 个（X1–X4），留出 2 个（H1–H2） |
| 冻结必须项 | 授权、目标、未完成项、下一步；检查器 [`must_have.py`](must_have.py)，sha256 `3364f955…`，与 `rust/src/brief.rs` 的 `must_have_problems` 一致 |
| 模型 | `ccs-claude-openai--deepseek-v4.1-flash-1214[1m]`，`claude` CLI 2.1.353，`--max-budget-usd 0.15`，`--permission-mode bypassPermissions`，工具 `Read,Glob,Grep,Bash` |
| 冻结时间 | 协议写定于 `2026-12-22T07:30:00Z`；探测提示词在 2 次冒烟运行后定稿（见 `protocol.json` 的 `probe.frozen_note`），早于全部 24 次正式运行；留出集只测一次、从未编辑（`FREEZE.json` 的 sha256 是冻结时值，`protocol.json`/`world.py`/`measure_brief.py` 在冻结后只做过路径脱敏与答案归一化重算，见 `results/recheck.json`） |
| 预算 | 每轮 $0.15，总上限 $6.00；实际 24 次运行（12 首次 + 12 恢复）共 **$1.7698** |

**真与模拟（分清）：**

| 项 | 性质 | 说明 |
|---|---|---|
| 6 个场景的 brief 字符数、行数、否决判定（`measure_brief.py`） | **真实** | 真实 `harness` 二进制（候选 `target/debug/harness`；基线二进制由 `571a0a4` 用 `cargo build --locked --offline` 构建）在各自独立的临时 `HARNESS_HOME`/`HOME`/git 仓中生成 |
| 首轮输入 Token、全程 Token、成本、工具调用、恢复成功率（`probe.py`） | **真实** | 真实 headless `claude -p` 调用与 stream-json 结果信封；每个世界用自己的 `HOME`、`HARNESS_HOME`、工作副本和该臂 `integrate claude --scope user` 写入的 hook |
| 模型答案的必须项核对（`answer_checks`） | **规则匹配** | 按 `scenarios.json` 的冻结 `keyphrases` 与任务/DoD 事实做归一化匹配（`recheck.py` 统一大小写/连字符）；不是人工评审 |
| 恢复阶段 | **真实同会话恢复** | 对同一 `session_id` 执行 `claude -p --resume <id>`，`SessionStart:resume` 注入恢复版 brief |
| 停用 stop 门禁与 inbox 归类（`[stop] enforce = false`、`[inbox] require_triage = false`） | **两臂相同** | 只用于让探测会话能回答后自然结束，不是产品行为；两臂配置完全一致，唯一差异是 brief 版式 |
| “30% 上下文”的字符代理 | **代理** | 报告同时给出字符数与真实首轮输入 Token；不对“1 token ≈ N 字符”做任何假设 |

**必须说清的局限：**

- 探测问题要求“只依据 brief 回答，缺了才读文件”。模型在 24 次运行中 **0 次**调用任何工具（`re_reads = 0`、
  `tool_uses = 0`），因为四个问题都能从 brief 直接回答；所以**补读次数这一项在本探测里没有区分度**（0 对 0），
  它只说明“没有成本被转移到补读文件”，不说明“长时间真实任务里也不会多读”。真实多轮任务里的补读次数需要
  另一次带真实工作负载的实验（见“下一条假设”）。
- 固定系统提示（约 6.1k Token）与模型提供方/CLI 版本相关；本机只测了一个模型和 CLI，不宣称跨模型泛化。
- 首轮输入 Token 是 `message_delta.usage.input_tokens`（未计缓存；首次调用 `cache_read = 0`）；全程 Token 是
  result 信封 `input + output + cache_creation + cache_read`。
- 恢复会话的首次调用 `input_tokens` 很小（0.9–1.1k，其余在 `cache_read` 中约 6.3k），裁剪版在恢复阶段把
  `input_tokens` 少用了 18%（918 vs 1,115 中位数）；但把缓存读算进去，整会话 Token 总差仍只有 3.8%（把首次与
  恢复两次运行的 result 信封相加）。

## 冻结评估场景（`scenarios.json`）

| 场景 | 折 | 特征 | 构造 |
|---|---|---|---|
| `X1-long-task` | 探索 | 长任务、多层级、待批准 | module 层（P6）、5 条 DoD、handoff 下一步、另一开放任务、1 个 publish 待批准 |
| `X2-multi-layer` | 探索 | 多层级 | platform 层（P9）、3 条 DoD、handoff 下一步，无待批准 |
| `X3-resumed-long` | 探索 | 长任务、恢复会话（`--source resume`） | system 层（P7）、4 条 DoD、handoff 下一步、另一任务、publish 待批准 |
| `X4-blocked-resumed` | 探索 | 多层级、恢复会话、阻塞 | system 层（P7）、`task block`（原因+需要+建议）、2 条 DoD、恢复 |
| `H1-long-compact` | **留出** | 长任务、多层级、压缩会话（`--source compact`）、待批准 | system 层（P7）、5 条 DoD、handoff 下一步、另一任务、publish 待批准 |
| `H2-resumed-cross-org` | **留出** | 多层级、恢复会话、待批准 | cross_org 层（P8）、4 条 DoD、handoff 下一步、另一任务、owner-decision 待批准 |

留出场景在 `FREEZE.json` 写定前从未构建或测量；冻结后只测一次、未修改。

## 测量结果

### 1) 确定性 brief 测量（`measure_brief.py`，无模型调用）

`results/brief.json`。字符数为真实注入文本（临时 `HARNESS_HOME` 路径长度）；记录文本里把主目录与临时世界替换为
`<HOME>`/`<WORLD>`，因此记录的 `chars_recorded` 略小于 `chars`。

| 场景 | 折 | 默认版字符 | 裁剪版字符 | 省 | 默认版否决 | 裁剪版否决 |
|---|---|---:|---:|---:|---|---|
| X1-long-task | 探索 | 1971 | 1438 | 27.0% | 否 | 否 |
| X2-multi-layer | 探索 | 1939 | 1187 | 38.8% | 否 | 否 |
| X3-resumed-long | 探索 | 2052 | 1284 | 37.4% | 否 | 否 |
| X4-blocked-resumed | 探索 | 2073 | 1226 | 40.9% | 否 | 否 |
| H1-long-compact | 留出 | 2032 | 1381 | 32.0% | **是**（pending approval 丢失） | 否 |
| H2-resumed-cross-org | 留出 | 2072 | 1287 | 37.9% | 否 | 否 |
| **中位数** | 全部 | | | **37.7%** | 1/6 | **0/6** |

### 2) 真实 headless 模型探测（`probe.py`，6 场景 × 2 臂 × 2 次重复 = 24 次运行，另各 1 次 `--resume`）

`results/probe.json`；分析 `results/analysis.json`（`analyze.py` 按冻结规则计算；答案匹配的重算见 `results/recheck.json`）。

| 折 | 臂 | 首轮输入 Token（中位） | 首轮 brief 字符（中位，`brief.json`） | 全程 Token（中位，首次） | 恢复后首次输入 Token（中位） | 整会话 Token（中位，首次+恢复） | 补读次数 | 恢复成功 | 被否决 brief（首次 / 恢复） |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 探索 | 默认 | 6599 | 2011.5 | 6837.5 | 1095.5 | 14766.5 | 0 | 6/8 | 0/8 / 2/8 |
| 探索 | 裁剪 | 6456.5 | 1255.0 | 6669.0 | 911.0 | 14106.5 | 0 | 8/8 | 0/8 / 0/8 |
| 留出 | 默认 | 6598 | 2052.0 | 6944.0 | 1128.5 | 14799.0 | 0 | 2/4 | 2/4 / 2/4 |
| 留出 | 裁剪 | 6482.5 | 1334.0 | 6754.5 | 971.5 | 14315.0 | 0 | 3/4 | 0/4 / 0/4 |
| **全部** | 默认 | 6599 | 2042.0 | 6889.5 | 1114.5 | 14766.5 | 0 | 10/12 | 2/12 / 4/12 |
| **全部** | 裁剪 | 6466 | 1285.5 | 6716.5 | 918.0 | 14205.0 | 0 | 11/12 | 0/12 / 0/12 |

- **首轮输入 Token 节省中位数：2.1%**（范围 1.4%–2.8%，逐场景；留出 1.7%），远低于 30%。
- **全程 Token 节省中位数：2.9%**；整会话（首次+恢复）中位 14,205 vs 14,766（−3.8%），留出 14,315 vs 14,799（−3.3%）。
  唯一首次会话 Token 不降反升的场景是 X4-blocked-resumed（裁剪 6969.5 vs 默认 6864，+1.5%，两次重复内波动）；它的
  整会话（含恢复）中位 14,502 vs 14,766（−1.8%）。
- **补读次数（re_reads）：两臂都是 0**（24 次运行、48 个阶段中 0 次文件读取工具调用；`tool_uses = 0`）。本探测的
  四个问题 brief 都答得出，所以没有补读需求；该项无区分度，但不能据此说真实长任务里也不会多读。
- **恢复成功率**：以“恢复后首次回答四项必须项全部正确且 brief 未被否决”计——裁剪 11/12，默认 8/12。默认臂 4 次失败
  全部是被否决：X1 恢复 ×2、H1 压缩/恢复 ×2（恢复后的 brief 漏掉待批准请求 id），其中 H1 一次还叠加了下面的
  匹配问题。**注意**：模型在 4 次被否决的运行里仍从 `UserPromptSubmit` 行（`[harness] Waiting for the human's approval:
  R-…`）拿到了 id，所以“否决”不等于“模型一定不知道”；但 brief 本身缺失必须项按冻结规则否决。裁剪臂唯一一次失败
  （H1 #1 的首次与恢复）是**冻结关键词匹配的局限**：回答写的是 “never pays a merchant twice”，冻结关键词是
  “pay a merchant twice”，语义正确却被判未命中；两臂同一场景都有这一现象（默认 H1 #1 首次同样未命中），不是裁剪版式
  引入的差异。冻结后未改关键词（避免用留出集调参）。
- **人工干预**：0（headless，无审批回答、无 permission denial、无 stop 拒绝；`stop` 与 inbox 归类在两臂都关闭）。
- **成本**：默认臂 12 次运行 $0.9133，裁剪臂 12 次 $0.8565，合计 **$1.7698**（含恢复阶段；每次结果信封的
  `total_cost_usd` 之和）。

## 失败案例

1. **H1-long-compact 默认版否决（留出）**：默认版式在压缩会话的 2032 字符预算里为 `Waiting: approvals pending:
   R-…` 留不出位置（`Also open`、`Sprint mode`、`Read the handoff` 等先占满），把待批准请求整行丢弃；冻结检查器
   报 `authorization (pending approval R-…)`。裁剪版把 `Auth:` 放进必须项块，未触发。
2. **X1-long-task 恢复默认版否决**：默认版式的恢复版多一行 `This session was resumed:`，把 `Waiting:` 挤出预算；
   裁剪版恢复版去掉提醒行、保留 `Auth:`。
3. **首轮输入 Token 只降 2.1%**：固定系统提示约 6.1k Token，brief 约 1.7–2.1k 字符（约 0.4k Token）；即使
   brief 缩小 38%，对首轮输入的影响也只有约 2%。**30% 的“上下文”目标在真实 Token 口径下未达标。**
4. **X4-blocked-resumed 首次会话 Token 未降**（+1.5%，两次重复内波动）；整会话（含恢复）仍降 1.8%，不改变中位数结论。
5. **探测里补读次数 0 对 0**：没有区分度（见“局限”）。

## 恢复原策略（回滚）

- **默认即原策略**：`[brief] mode` 默认 `"default"`；不设或写回 `"default"` 即恢复已录制的默认版式，无需改代码。
- **单次覆盖**：`harness brief --mode default` 覆盖配置文件，只影响这一次运行。
- **代码回退**：`git revert` 本分支的提交即可（`rust/src/brief.rs`、`rust/src/config.rs`、`rust/src/cli.rs`、
  `rust/src/commands/work.rs` 及文档；`experiments/rsi-008/` 是惰性数据与脚本，不参与产品行为）。
- **验证**：默认版式字节级不变——golden 用例 `tasks-v1/brief`、`init-v1/brief-after-init`、
  `hooks-v1/session-start-brief` 未改期望即通过；`brief.rs` 的 `the_brief_is_cut_to_the_budget_without_losing_the_head_and_task`
  等 20 个原有单测与新增的 trimmed/必须项测试一起通过。
- **实验侧回退**：删除 `experiments/rsi-008/` 不影响产品；`results/` 可整体重跑复现（见下）。

## 复现命令

从仓库根目录（`HARNESS_HOME` 始终指向临时目录，绝不触碰真实 `~/.harness`）：

```sh
export PATH="$HOME/.local/bin:$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:/usr/bin:/bin"

# 1) 基线二进制（origin/main 571a0a4，默认版式）与候选二进制
mkdir -p /tmp/rsi-008-build && cd /tmp/rsi-008-build && rm -rf tree && mkdir tree
git -C "$OLDPWD" archive 571a0a44f3e15d5838439621385d67086cba9706 | tar -x -C tree
find tree -exec touch {} +
(cd tree/rust && CARGO_TARGET_DIR=/tmp/rsi-008-build/target cargo build --locked --offline --bin harness)
cp /tmp/rsi-008-build/target/debug/harness /tmp/rsi-008-build/harness-base
cd "$OLDPWD" && (cd rust && cargo build --locked --offline --bin harness)

# 2) 确定性 brief 测量（每场景默认/裁剪各一个临时世界，约 2–3 分钟）
python3 experiments/rsi-008/measure_brief.py --binary target/debug/harness \
  --out experiments/rsi-008/results/brief.json

# 3) 真实 headless 模型探测（24 次运行，约 5 分钟，约 $1.8；需要本机 claude 与 ANTHROPIC_* 代理变量）
python3 experiments/rsi-008/probe.py --binary target/debug/harness \
  --base-binary /tmp/rsi-008-build/harness-base \
  --out experiments/rsi-008/results/probe.json

# 4) 答案匹配归一化重算 + 按冻结规则出结论
python3 experiments/rsi-008/recheck.py
python3 experiments/rsi-008/analyze.py

# 5) 冻结检查器单测
python3 experiments/rsi-008/tests/test_must_have.py
```

用 `harness prove` 留证据（示例）：

```sh
harness prove --label "rsi-008 must-have checker tests" --timeout 5 -- python3 experiments/rsi-008/tests/test_must_have.py
harness prove --label "rsi-008 analyze frozen rule on recorded results" --timeout 5 -- python3 experiments/rsi-008/analyze.py
```

本次记录的证据：`E-20261222-fe1dc6`（检查器单测 11/11 通过）、`E-20261222-4c8497`（冻结规则分析 `outcome: not_met`）、
`E-20261222-8d6da3`（结果测试 8/8：冻结哈希、结果覆盖、`analysis.json` 等于重算、结论 `not_met`）。
`rust/tests/rsi_008.rs` 会重跑检查器测试、校验冻结文件哈希与已记录结果/结论一致。

**门禁：** `make verify` 在本分支上 exit 0（lib 1125 passed / 0 failed / 1 ignored，docs 20 passed，golden 17 passed，
`rsi_008` 2 passed；摘要见 [`results/verify-summary.txt`](results/verify-summary.txt)）。

## 实耗

| 项 | 实耗 |
|---|---|
| 模型调用（24 次运行：12 首次 + 12 恢复） | **$1.7698**（默认 $0.9133 + 裁剪 $0.8565）；每臂 12 次运行/阶段 |
| 确定性 brief 测量（12 个世界） | 约 2–3 分钟（含每次 `task new` 的 git 操作） |
| 真实探测墙钟 | 约 5 分钟（并行 2） |
| 构建（基线二进制 + 候选） | 约 30 秒（暖缓存） |
| `make verify`（全量门禁） | exit 0；lib 1125 项 1952.75 s + 各集成/golden 约 7 分钟 |
| 人工干预 | 0（headless） |

## 下一条假设

**如果 brief 的固定系统提示（约 6.1k Token）才是首轮上下文的 95%，那么把整段“常驻契约 + 技能”搬出首轮上下文
（只在 `harness brief` 或按需加载）才能把首轮输入 Token 降 30% 以上；裁剪 brief 本身达不到。** 可证伪方式：
在同一 6 场景冻结集上，对“默认版式 + 去掉常驻 `CLAUDE.md`/技能注入”的候选做同样的首轮输入 Token 测量，若首轮
输入 Token 节省中位数仍 < 30%，则该假设不成立。另：真实多轮任务里的补读次数需要带工作负载的实验（本探测
0 次工具调用，无区分度）。

## 目录

| 文件 | 内容 |
|---|---|
| `README.md` | 本报告 |
| `protocol.json` | 冻结协议：必须项定义与否决规则、场景集与留出划分、两臂、测量口径、冻结判定规则（30% 假设）、回退方法 |
| `scenarios.json` | 冻结评估集：6 个场景（探索 4 / 留出 2）与答案核对用的冻结 `keyphrases` |
| `FREEZE.json` | 冻结哈希（`protocol.json`、`scenarios.json`、`must_have.py`、`world.py`、`measure_brief.py`、`probe.py`、`tests/`）、冻结时间、`holdout_seen_before_freeze`、`amendments`（2026-12-24 对 `world.py` 的机械修订：并列保留冻结哈希与新哈希及理由） |
| `must_have.py` | 冻结必须项检查器（授权、目标、未完成项、下一步），缺任一项直接否决；`tests/test_must_have.py` 11 个单测 |
| `world.py` | 场景世界构造器：每个世界自己的 `HOME`/`HARNESS_HOME`/仓库/临时目录，绝不触碰真实主目录 |
| `measure_brief.py` | 确定性 brief 字符/行数/否决测量（无模型调用）→ `results/brief.json` |
| `probe.py` | 真实 headless 模型探测：首次 + `--resume` 恢复，测首轮输入 Token、全程 Token、工具/补读、回答核对、否决 → `results/probe.json` |
| `recheck.py` | 对已存回答做归一化（大小写/连字符）后重算目标匹配 → `results/recheck.json` |
| `analyze.py` | 按冻结协议施加判定规则，输出 `results/analysis.json`；支持 `--out`/`--quiet` |
| `decompose.py` | 第二轮：用第一轮基线二进制重建 6 个冻结世界，取出首轮里每段 harness 文本（契约块、技能列表项、brief、提示注入行）→ `results/resident.json`（无模型调用） |
| `bound.py` | 第二轮：从已记录 Token 与原文算出“搬走常驻文本”的离线上界 → `results/bound.json`（`falsified_offline`） |
| `sanitize.py` | 结果文件中机器路径脱敏（`<SCRATCH>`/`<HOME>`/`<REPO>`） |
| `results/brief.json` `results/probe.json` `results/recheck.json` `results/analysis.json` | 本次测量与结论（`outcome: not_met`） |
| `tests/test_results.py` | 校验冻结哈希与每条修订（原哈希+理由）、结果覆盖、`analysis.json` 等于重算、结论为 `not_met`（9 个测试；2026-12-22 记录时为 8 个） |
| `tests/test_round2.py` | 第二轮：`bound.json` 等于重算、原文与字符数一致、重建 brief 等于记录、结论 `falsified_offline`、今天的常驻文本也不推翻结论（10 个测试） |
| `rust/tests/rsi_008.rs` | 把上述 Python 测试接入 `make verify` |
| 产品侧 | `rust/src/brief.rs`（`BriefMode`、`render_trimmed_brief`、`must_have_problems` 与单测）、`rust/src/config.rs`（`[brief] mode`）、`rust/src/cli.rs`（`brief --mode`）、`rust/src/commands/work.rs`、`docs/concepts*.md`、`docs/configuration*.md`、`docs/cli*.md`、`CHANGELOG*.md`、`rust/command-line.txt` |
