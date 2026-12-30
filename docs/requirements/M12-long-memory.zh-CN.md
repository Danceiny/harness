# M12 · 长期记忆

[English](M12-long-memory.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 未排期 |
| 跟踪 | [#260](https://github.com/Danceiny/harness/issues/260) |
| 核对基准 | `0491cb0`，2026-12-24；简报自身的召回于 `d77bcd5`，2026-12-28 再次核对；OpenViking 召回与真实探测按 #260 于 2026-12-30 再次核对 |

**写下来的东西能留住，会话开始时也会自动出现在简报里；2026-12-28 起，显示哪几条由手头任务决定。2026-12-30 起，简报还会在 500 毫秒内问一次 OpenViking，把命中的几条放在本地记忆之后；真实探测也改成写入一条带标记的事实再搜到它，而不再只问服务器是否健康。**
事实存成文件，每次最多显示四条；手头任务提到的词命中了哪条，那条就排在最前，本地 `Remember:` 行已经写着的命中不重复显示。
召回已经接上，但目前只在替身服务器和一份合成标注样本上跑过：没有真实的 OpenViking 服务器，所以它的召回是否比按词匹配更好、又挤掉了什么，仍然没有测过。

## 需求与范围

在一次会话里得知的偏好、纠正、项目事实或线索，下一次会话还在，换模型、换 Agent 工具也一样。新会话能看到与手头任务有关的那几条。

不在范围内：所有贡献者都要遵守的规则，那些应写进仓库
（[ORG-X0](../design-brief.zh-CN.md#org-x0-收到要求时优先落实项目规范)）；能运行的东西，那些应放进工具（[M14](M14-learned-toolchain.zh-CN.md)）。

## 设计

### 现在怎么工作

- `harness memory add` 在工程师目录下为每条事实写一个私有 Markdown 文件，带类型（`user`、`feedback`、`project`、`reference`）和范围（某个项目或全部）。
- 会话开始的简报最多显示四条，合计 480 个字符，每条截到 150 个字符。手头任务的标题和目标里的词命中了哪条，
  那条就排在最前，命中的词越多越靠前；其余仍按原来的顺序，先按类型排，反馈最先，再按项目和日期。
  三个字母及以下的词，以及几乎每个任务都会出现的词（`make`、`work`、`should` 等）一律不算。
  没有手头任务时，顺序与原来完全相同。
- `harness memory search` 按查询词出现次数排序。配置了 OpenViking 时，会加上服务器返回的结果。新事实也会发过去，任务关闭时留一份案例记录。
- 配置了 OpenViking 时，会话简报（默认模式与精简模式一样）会用任务的标题、目标和项目 id 问它一次，最多等 500 毫秒，
  在本地 `Remember:` 行之后加一条 `Recall:` 行，最多 `recall_limit` 条。本地行已经写着的命中不重复显示；
  失败、超时或 `recall_in_brief = false` 时简报保持原样，也不发请求。桌面预览不问。
- `harness doctor`（以及 `harness integrate openviking`）用一次往返检查服务器：提交一个会话，里面是唯一标记
  `harness-probe-…`，再搜它，只有标记被搜回来才算通过。服务器 `/health` 回答正常但存不下数据时，检查失败。
- 属于团队的规则，在写进仓库之前不能存成记忆。这一部分是闸门。
- 教训单独存放。同一教训再次出现，会标出来，提示升级为检查。
- Mem0 只是预留名称，选它会报错。

### 目标方案

1. *2026-12-30 已完成。* 会话简报用任务的标题和目标去问 OpenViking，在本地记忆之后最多再加 `recall_limit` 条。
2. *2026-12-30 已完成。* 本地文件已经显示过的内容不重复。
3. *2026-12-30 已完成。* 请求最多等 500 毫秒。超时或失败就不加，简报和现在一样。
4. *2026-12-30 已完成。* 真实服务器探测要写入一条事实、搜索并找到它。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 以文件为准 | 只存 OpenViking | 文件跟着工程师走，不需要服务器 |
| 接上已有的召回函数 | 删掉它并改正文档 | 代码和测试都有了。如果按下面的指标看不出收益，再删 |
| 先按任务用词匹配，再退回类型和日期 | 用模型排序 | 简报在 hook 里生成：这只多扫一遍记忆文件，不走网络。2026-12-24 记下的那一步成本低的办法，2026-12-28 已经做了 |

### 失效情形

- **服务器慢或停机。** 写入时已验证：事实留在文件里，并提示没有发送成功。简报也一样：挂起的替身服务器下，
  简报仍在 500 毫秒上限内出现，带本地记忆，没有 `Recall:` 行。
- **旧记忆已经过时。** 没有过期机制。日期存在文件里，但简报不显示。
- **没人写下来。** 没有记录的东西，harness 看不到。一条事实值不值得留，由 Agent 判断。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 事实、搜索、简报里的几行 | [memory.rs](../../rust/src/memory.rs) | `remember`、`search`、`for_brief`、`BRIEF_ORDER` |
| 按手头任务挑选 | [memory.rs](../../rust/src/memory.rs) | `words_worth_matching`、`about_score`、`SAYS_NOTHING` |
| 教训 | [memory.rs](../../rust/src/memory.rs) | `learn`、`promote`、`for_brief_lessons` |
| 拒绝把团队规则存成记忆 | [memory.rs](../../rust/src/commands/memory.rs) | `cmd_memory_add`、`rule_intake::candidate` |
| 核验规则已在 Git 中 | [project_rules.rs](../../rust/src/project_rules.rs) | `verify` |
| 在简报中的位置、简报怎么说明任务讲的是什么，以及 `Recall:` 行 | [brief.rs](../../rust/src/brief.rs) | `for_brief`、`for_brief_lessons`、`about`、`recall_line` |
| OpenViking 桥接：召回、捕获与往返探测 | [openviking.rs](../../rust/src/bridge/openviking.rs) | `find`、`remember`、`capture_task`、`recall_for_brief`、`recall_hits_for_brief`、`round_trip` |
| 集成检查与 `harness doctor` 里的往返探测 | [integrations.rs](../../rust/src/integrations.rs) | `facts`、`round_trip` |
| 预留的 Mem0 后端 | [mem0.rs](../../rust/src/mem0.rs) | `requested` |

### 剩余工作

1. ~~会话简报调用召回函数。~~ *2026-12-30 已完成。* 两种简报模式每次都只问替身服务器一次
   （`the_brief_asks_openviking_once_per_mode_and_shows_its_hit`）；`recall_in_brief = false` 和 `recall_limit = 0`
   不发请求；服务器挂起时简报与本地行仍在；本地 `Remember:` 已有的命中不重复。
2. ~~把真实服务器探测改成写入再取回。~~ *2026-12-30 已完成。* `round_trip` 提交带标记的事实、搜索并确认标记回来了；
   对「应答但不存数据」的替身，检查报告 `round trip: no — the server is up but the fact did not come back`，
   而 `healthy` 仍说正常。
3. 测量显示出来的是不是需要的那几条。下面的替身测量只说明接线，不说明真实服务器的召回质量。按词匹配与服务器召回
   在标注任务（真实 OpenViking 服务器）上的表现、以及挤掉了什么，仍然没有测过。完成标准：下面前两项指标在真实
   服务器上有数字。

一条事实值不值得留，无论如何都由 Agent 判断，所以剩下这一项测量与这一行的其他缺口都不足以把这一行提到「已建成」。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 需要的记忆有没有显示 | 简报里出现了已标注记忆的任务 ÷ 有标注记忆的任务 | 不低于 80% |
| 显示了却没用 | 评审认为与任务无关的行 ÷ 全部显示的行 | 不超过 50% |
| 会话开始增加的耗时 | 有召回时的 p95 减去没有召回时的 p95 | 不超过 500 毫秒 |

### 用例

| 用例 | 预期 |
|---|---|
| OpenViking 可用，且存有与任务有关的事实 | 简报多一行 |
| 服务器一直不响应 | 到时限后简报照常出现，带本地记忆 |
| `recall_in_brief = false` | 不向外发请求 |
| OpenViking 应答但不存数据 | 往返检查失败；只有 `healthy` 会说正常 |
| 五条反馈，加一条写有任务名的线索 | 显示这条线索 |
| 反例：把“团队规定：每次都要更新导出示例”存成记忆 | 拒绝，并说明原因 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`：60 个单元测试（`memory`、`openviking`、`project_rules`、`rule_intake`、`mem0`）、
`project_rules` 集成测试，以及 golden 语料的 `memory` 部分全部通过。

另外在临时目录里用构建好的程序连接替身服务器。新增事实时发送了过去，搜索时向服务器查询并打印了结果。
启动会话和运行 `harness brief` 都没有发出请求，简报里也没有服务器的结果。停掉服务器后，简报仍然显示本地文件里的记忆。

2026-12-28 在 Linux 上（4 核）基于 `d77bcd5`。上面那条用例是先写成一个失败的测试，直接打在会话简报上，两种简报模式都测：
前面摆上五条反馈时，写有任务名的线索不在简报里。现在通过了。把任务从简报的两处调用——默认模式和精简模式——
任意一处拿掉，它又会失败，所以这个测试守的是接线，不只是排序。
`make verify` 在改动之前是绿的：1971 个单元测试全过，113 个部分。

2026-12-30 在 macOS（arm64）上，基于 #260 分支，连接 crate 内置替身 OpenViking 服务器（回环地址；本机 Docker 守护进程未运行，
没有真实服务器）：

- `openviking` 单元测试 19 个全过，含 `round_trip_writes_a_marked_fact_searches_it_and_takes_it_back`、
  `round_trip_fails_when_the_server_answers_but_stores_nothing`（替身 `/health` 正常、会话也接受，但搜不回标记；
  `round_trip` 搜 3 次后失败）、`round_trip_gives_up_within_its_budget_against_a_hanging_server`，以及既有的
  `healthy`/宕机/关闭用例。
- `brief` 单元测试 51 个全过，含召回用例：默认与精简两种模式每次会话开始各发一次 `/api/v1/search/find`，命中出现在
  `Recall:` 行；`recall_in_brief = false` 与 `recall_limit = 0` 零请求；服务器挂起（配置 `timeout_seconds = 30`）
  时简报与本地 `Remember:` 行仍在、没有 `Recall:`；本地已有的命中不重复；没有手头任务时仍按项目 id 查询；
  `compact_preview` 不发请求；`https://` 召回经 `curl` 且带 `--max-time`。
- `integrations` 单元测试 4 个全过：存储型替身得 `round trip: ok`；健康但不存数据的服务器得
  `round trip: no — the server is up but the fact did not come back`；停机得 `round trip: no — the server did not answer`；
  以及未配置那行。
- 测量（`experiments/m12-brief-recall/measure.py`，3 条合成标注任务、替身服务器、临时 home、这台繁忙的 macOS 机器、
  一次 `harness brief` 进程的墙钟）：任务需要的记忆在简报中的比例，有召回 3/3、无召回 2/3（缺的那条只存在服务器上），
  两种简报模式相同；`local_facts_repeated_in_recall` 2 条本地事实重复 0 条；p95 无召回/有召回：默认模式
  618.2 / 523.2 毫秒（增加 −95.0 毫秒），精简模式 48.2 / 44.9 毫秒（增加 −3.3 毫秒）——差值在进程启动与负载噪声内，
  不能说明召回更快；服务器挂起时简报 p95 为 995.1 毫秒（默认）和 545.8 毫秒（精简），任务行仍在且没有 `Recall:` 行。
- **这不是保留或删除该功能的决定。** 合成样本只验证接线，不验证有用性。没有运行真实 OpenViking 服务器（召回质量未知），
  也没有经评审的工程师标注任务，所以 80% 需要的记忆、≤50% 无用行两项指标都没有真实服务器数字。建议：只要耗时
  ≤500 毫秒且没有内容时不出现 `Recall:` 行就先保留；在有真实服务器、经评审标注的一周之后再决定去留。现在删除会
  去掉一个有测试、成本有上界且开关（`recall_in_brief = false`）已可用的集成。

### 说明不了什么

没有用过真实的 OpenViking 服务器，召回质量未知。需要的记忆多久会漏掉一次，2026-12-28 改动前后都没有测过：
测试证明的是「任务提到的那条会显示」，不是「工程师当时需要的那条会显示」。2026-12-30 的测量用的是三条合成任务和
按标题词返回预期事实的替身：它说明 `Recall:` 行与去重生效，不说明真实向量索引能找到正确事实。计时是一台繁忙机器
包含进程启动的墙钟，所以负的 p95 差值是噪声。往返探测也只在替身上跑过，没有真实 OpenViking 服务器。用词匹配挤掉了什么，同样没有测量；
那张「不算数的词」的清单是判断，不是测量。匹配按 `search` 的算法做包含判断，所以长词会包含短词：`page` 命中 `pagination`。
Agent 工具自己私下保存的记忆，harness 看不到。记忆仍然要由 Agent 写下来，也仍然只有工程师主动传递
（`harness memory share`）才会到另一台机器：它没有后台同步，这与 [A6](A6-workspace-sync.zh-CN.md) 对任务记录所做的决定相同。

## 待决问题

- 记忆要不要写明何时失效？建议先不加，等真的看到过期记忆造成错误再说。
