# A5 · 每个任务一份交接，并保持最新

[English](A5-task-handoff.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.1；放下任务时的检查在 0.2.11，缺下一步时的拒绝尚未发布，接手仍未测量 |
| 跟踪 | [#128](https://github.com/Danceiny/harness/issues/128)、[#199](https://github.com/Danceiny/harness/issues/199)、[#267](https://github.com/Danceiny/harness/issues/267) |
| 核对基准 | `0491cb0`，2026-12-24；放下任务时的检查于 2026-12-25 加入；`--next` 于 2026-12-26 加入；缺下一步时的拒绝于 2026-12-28 加入 |

**每个任务在磁盘上都有一份交接，其中的事实总是最新，但 Agent 自己写的那部分没有人查。** 顶部区块由 harness 按任务记录重写。
现在写检查点会同时记下当时内容的摘要；放下工作时——`harness done`、`harness task pause`、`harness task block`——只要内容在那条记录
之后变过，就会被拒绝。暂停或阻塞的任务（要交给别人接手的）在交接没写下一步时也会被拒绝；写记录的那条命令可以一起写下一步
（`harness checkpoint --next "<line>"`）。另一个 Agent 要多久才能接手，仍然没有测过。

## 需求与范围

另一个 Agent 换了工具或模型，看不到原来的对话，也要能把任务接着做下去。它需要知道目标、哪些没完成、做过哪些决定及理由、下一步是什么。
[基准案例](../case-hotel-benefits.zh-CN.md)里接手交接做了十九次，有一次粘贴了 48,000 个字符（第 2 行和第 10 行）。

不在范围内：任务记录在机器之间迁移（A6）；引用的写法（A7）。

## 设计

### 现在怎么工作

- 登记[正式计划](../planning.zh-CN.md)后，接手时先读取当前版本并核对复核结果。过程日志留在交接文件里。
- `HANDOFF.md` 和任务记录放在一起，位于工程师主目录。每次保存任务，都会重写两个标记之间的区块（`render_meta`）：状态、截止时间、
  仓库、目标、阻塞原因、验收项和判定。区块以下的文字逐字节保留。
- 下面是四个小节和一份带日期的日志。`harness checkpoint -m` 往日志里加一行。
- 完成标准里的 `handoff` 项运行 `check`：文件存在、引用可移植、创建后写过东西。
- 会话简报给出文件路径和“Next steps”下的第一行。恢复或压缩过的会话会被告知：以交接为准，不要相信自己的记忆。
  压缩前，会提醒 Claude Code 保留任务编号和交接路径。

**当时的缺口。** 在临时仓库里写一次检查点，然后修改文件并提交，`harness handoff --check` 仍然回答“current and portable”。
现在拒绝通过的是放下任务的那几个命令，不是这个检查本身，见下面的「已有部分」。

### 目标方案

1. 写检查点时，同时保存当时文件内容的摘要。只存摘要，不存文件名。**已建**（`handoff::content_digest`，摘要写在记录旁边的
   `handoff-content.json`）。
2. 执行 `harness done`、导出任务包，以及任务暂停或阻塞时，只有内容此后没有变化，或只是把原内容提交了，这一项才通过。**已建**
   ——`done`、`task pause`、`task block` 会拒绝；导出只警告，任务包照样写出。
3. 没完成的任务必须写明下一步，至少一行，占位文字不算。**已建**——`handoff::next_step_text` 读不到下一步时，`task pause` 和
   `task block` 会拒绝（`handoff::missing_next_step`），并说明怎么写：`harness checkpoint --next "<line>"` 把它放在「## Next steps」
   最前面、原有内容之上，并追加日志行，于是一条命令就满足放下任务要求的两半。`harness done` 不要求下一步：做完的任务没有下一步。
4. 平时停止时，记录过期只提示，不拦截，因为 Agent 还在干活。**已建**——Stop 钩子用 `Note:` 说一句，完成标准里的 `handoff` 项
   保持原样，所以干活途中的 `harness verify` 不会被拦住。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 比内容，不比时间 | 超过一小时的记录就算过期 | 一小时没改动，什么都不会过期；五分钟里改了代码，就可能过期 |
| 只在放下工作时严格检查 | 每次修改后都要求写记录 | 每改一次写一行只会产生噪声，而噪声正是下一个读者会跳过的东西 |
| 一个文件分两部分 | 另建一份结构化的决定记录 | 接手的 Agent 只需读一页，结构化的事实在任务记录里已经有了 |

### 失效情形

- **空洞的记录。** 写一句“已更新”就能通过摘要检查。记录有没有用，只有接手测试看得出来。
- **写完记录后又做了小修改。** 执行 `done` 时要再写一次检查点，这个代价必须统计。
- **Git 之外的文件变了。** 摘要看不到，记录会被当作最新。
- **两个会话同时写。** 有锁，两行日志都会保留，现在就是这样。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 托管区块、日志、检查 | [handoff.rs](../../rust/src/handoff.rs) | `render_meta`、`refresh`、`checkpoint`、`check`、`untouched` |
| 内容摘要与放下任务时的检查 | [handoff.rs](../../rust/src/handoff.rs) | `content_digest`、`recorded_content`、`next_step_text`、`put_down_problems` |
| 写入下一步 | [handoff.rs](../../rust/src/handoff.rs)、[work.rs](../../rust/src/commands/work.rs) | `put_next_step`、`checkpoint_with_next`、`cmd_checkpoint` 里的 `--next` |
| 在哪里拒绝 | [work.rs](../../rust/src/commands/work.rs) | `cmd_done`、`cmd_task_pause`、`cmd_task_block` 里的 `handoff_put_down_refusal` |
| 在哪里只是提示 | [bundle.rs](../../rust/src/bundle.rs)、[hooks.rs](../../rust/src/hooks.rs) | `prepare_export` 的警告、Stop 钩子的 `Note:` |
| 验收项 | [tasks.rs](../../rust/src/tasks.rs) | `The handoff is current and portable` |
| 下一个会话看到什么 | [brief.rs](../../rust/src/brief.rs) | `next_step`、`trust the handoff` |
| 压缩后必须留下什么 | [hooks.rs](../../rust/src/hooks.rs) | `pre_compact` |
| 指向交接的工单 | [route.rs](../../rust/src/route.rs) | `work_order` |
| 给他人的背景说明模板 | [context-brief.md](../../rust/data/templates/context-brief.md) | `# Context brief` |

### 剩余工作

1. 由第二个执行端在隔离的地方接手，不继承旧的通过结论：[#128](https://github.com/Danceiny/harness/issues/128)，已列入计划，未启动。
2. 接手时间至少测五次，报告中位数和最差值：[#199](https://github.com/Danceiny/harness/issues/199)。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 接手时间 | 从新会话启动，到它正确说出目标、未完成项和下一步 | 至少 5 次的中位数不超过 3 分钟 |
| 放下时已过期 | 内容比最后一次记录新的任务 ÷ 被放下的任务 | 实现后为 0 |
| 追问 | 每次接手时，交接本该回答却去问人的问题数 | 0 |
| 多余的记录 | 只为通过检查而写的检查点 ÷ 全部检查点 | 不超过 20% |

### 用例

| 用例 | 预期 |
|---|---|
| 新任务，什么都没记录 | 该项不通过；已建 |
| 写一次检查点，之后改代码，再执行 `harness done` | 不通过，说明记录对应的是旧内容；已建 |
| 写一次检查点，之后只把同样的内容提交 | 通过；已建 |
| 任务阻塞，“Next steps”下仍是占位文字 | 拒绝，并指明 `harness checkpoint --next`；已建 |
| 在全新的交接上执行 `harness checkpoint --next "<line>"` | 这一行出现在「Next steps」最前面，日志行照旧追加，简报显示 `Next: <line>`；已建 |
| 在手写的清单上再执行一次 `--next` | 新的一行排在最前，清单一行不丢；已建 |
| 有人删掉了托管区块 | 在标题下重新出现；已建 |
| 第二个 Agent 在全新的副本里打开任务 | 不用问人，就能说出目标、未完成项和下一步 |

### 已经跑过什么

2026-12-24 在 Linux 上，基于 `0491cb0`：`handoff::` 选中的 25 个测试和 `golden_tasks_v1` 通过。上面的缺口是用真实二进制看到的。
在同一套临时环境里，另一个工程师的主目录把任务导入到另一个路径下的克隆，交接检查在那里也通过了。

2026-12-25 在 Linux 上，带着放下任务时的检查：`handoff::` 选中的 38 个测试通过，另有三个命令级测试盯住三个放下命令——
`test_done_is_refused_while_the_handoff_describes_earlier_code`、`test_pausing_is_refused_while_the_handoff_describes_earlier_code`、
`test_blocking_is_refused_while_the_handoff_describes_earlier_code`。三个都先在 `01eeaf0` 上跑过，全部失败：拿着写在两次提交之前
代码上的记录，`harness done`、`task pause`、`task block` 照样通过。第四个
`test_pausing_without_the_humans_word_still_says_so_first` 盯住顺序：暂停进行中的任务是人的决定，这个检查绝不抢在那个拒绝前面。

目标第 3 条的下一步拒绝写过，又拿掉了。带着它时，`make verify` 是 1676 个单元测试全过、82 个部分里红了 14 个：`golden_tasks_v1`
的七个录制用例（所有 `pause` 和 `block` 用例）、`golden_hooks_v1` 的八个（Stop 钩子那句提示），以及 `lanes`、`att_01`、`att_02`、
`org03`、`rsi012`。每一个都是同一件事：夹具在「## Next steps」下没有写行就暂停或阻塞任务——而所有夹具都这样，因为没有命令会写它。

2026-12-26 在 Linux 上，带着 `--next`：在与 `0c32b29` 合并后的那棵树上，`make verify` 全绿——**1743 个单元测试全过、
88 个部分全过、0 个失败**，其中包括 `golden` 和 `docs` 两个部分。算数的是合并后的那棵树：两个各自通过的分支，并没有测过把它们合在
一起的那棵树；main 一路在动，于是对着 main 重新过了五次门禁（`6d28817`、`c220a55`、`b067fcf`、`9ae4353`、`0c32b29`），后三次是在
下面那个 `heading_at` 修复之后——它影响的函数不止 `--next` 自己，还有另外四个。选项本身随
[#401](https://github.com/Danceiny/harness/pull/401) 合入，取的是 `c220a55` 那次的数字，带着下面这个修复要去掉的那个 bug；标题修复随
[#402](https://github.com/Danceiny/harness/pull/402) 合入；#402 经评审又发现了什么，写在再下一段。八个单元测试盯住这个选项
（`handoff::tests::next_writes_the_first_line_of_the_section_and_logs_as_before`、
`next_goes_above_what_somebody_already_wrote_there`、`next_is_one_line_however_it_was_typed`、
`next_brings_back_a_deleted_section`、`next_keeps_the_line_endings_of_a_file_saved_with_crlf`、
`a_checkpoint_without_next_leaves_the_section_alone`、
`commands::work::tests::test_checkpoint_next_writes_the_first_line_of_the_next_steps_section`、
`test_checkpoint_next_without_a_line_is_refused`），另有两个录制用例盯住二进制打印和写出的内容
（`tasks-v1/checkpoint-next`、`tasks-v1/checkpoint-next-empty`，各自快照了 `HANDOFF.md`）。用真实二进制在临时主目录里跑过：
`harness brief` 把写下的那一行显示为 `Next:`，`harness handoff --check` 通过，`harness done` 能关闭一个用 `--next` 写过记录的任务。

**拿真实任务一用，发现了什么。** 随后把这个选项用在本仓一个目标里正好写着「## Next steps」的任务上——它把那一步写进了托管区块里的
`**Goal** — …`，真正的小节还留着占位文字，原因是标题是按子串定位的，而区块会引用任务原文。简报照样报出了那一步，报的是同一个错误的
地方，于是掩盖了「真正该写的地方什么都没写」。现在 `handoff::heading_at` 只认 `META_END` 以下、独占一行的那个标题，`next_step_text`
和另外三个定位小节的写入方（`insert_before_log`、`insert_after_heading_block`、`replace_section_placeholder`）都走同一个函数，
写入方和读取方不可能再对「哪个标题」各执一词。回归测试
`handoff::tests::next_is_not_fooled_by_the_managed_block_naming_the_section` 盯住这一点，并且先在未修复的写入方上跑过，确实是红的。

**那个修复经评审又发现了什么。** 把匹配改严，在测试没有覆盖到的一处变成了死板：标题行末尾带空白就不再匹配，于是人明明写了下一步，
读取方却答没有下一步，而 `put_next_step` 落到兜底分支，在人的小节旁边另起了一个「## Next steps」。两种情况都用真实二进制复现过
——修复前 `harness brief` 一行 `Next:` 都不打印，文件里有两个标题；修复后那一步看得见、只有一个标题，而且末尾那个空白原样保留。
现在的规则是：去掉行末空白后等于标题，就算这个标题；兜底写回小节时也会留下文件在日志前保留的那个空行。
`a_heading_with_a_trailing_blank_is_still_that_heading` 和 `the_invented_section_keeps_the_blank_line_before_the_log`
盯住这两点，并且在改之前的匹配上都是红的。`replace_section_placeholder` 里同样的
`start + heading.len()` 算术曾会吃掉行末空白，因为它是从 `text[..body_start]` 重建的；现在它会跨过标题行自己带的那些空白，
和 `put_next_step` 一样，由 `filling_a_section_keeps_the_heading_line_as_it_was_written` 盯住。它为什么一直没被发现，
修好之后反而值得留着：它唯一的调用方是 `seed_inquiry_context`，后者先调 `refresh_at`，而 `refresh_at` **只在文件不存在时**
才按模板写——文件在就保留，只替换其中的元信息块。所以空白能从一份已经躺在磁盘上、而且 id 恰好被新子任务重复的 `HANDOFF.md`
走到它面前。就是这一个 `if`，也解释了当初「这些标题是 harness 自己写的，不会带空白」这个放着不管的理由为什么是错的：
文件里早就存在的标题，不是 harness 刚写的那一个。`insert_after_heading_block`
共用这段算术，却没有这个毛病：它原样拷贝 `text[..end]`，`end` 落在下一个 `\n## ` 上，行末空白就在它保留的前缀里面。

**而且现在每一个读取方找标题的方式都一样了**，目标第 3 条正要站在这上面：小节摘录、日志行、责任人表格都走 `heading_at`，
`harness checkpoint` 判断一份交接**有没有**日志标题，也按同一条规则，而不再看这几个字有没有出现在文件里的某处。那个摘录读取方
正是好几条完成定义用来判断「小节写了没有」的依据。在 `a458d42` 上数过：**五个模块里共九处判定**——`debt.rs:150`、
`fundamentals.rs:556`、`lifecycle.rs:143`、`requirements.rs:157`，以及 `growth.rs` 里五条 `Experience`；还有第六条——`growth.rs:250` 那条跨组织的——走的是 `owner_map_names`，
也是这次改到的读取方之一。九处里有两处还在
一串标题上循环（`lifecycle` 过 rollout 和 rollback，`fundamentals` 过九个有名字的小节），所以它们回答的问题比行数多。
另有五处只是把文字显示出来（`takeover.rs` 两处、`tasks.rs:2343`、`review.rs:514`，还有 `growth.rs:96`）。于是一个目标或验收条件里自己写着某个小节名字的任务，可以靠托管区块对它自己的引用，
满足它自己提出的那一条——目标里写着 ``write `## Scope` in the handoff``，就被当成写了一个根本没人写过的 Scope 小节，
而且读取方会把区块自己的文字当成那个小节的正文报出来。
`a_section_a_task_only_names_does_not_count_as_written`、`an_excerpt_comes_from_the_section_not_from_a_mention_in_the_managed_block`、
`the_log_is_read_from_its_own_heading_not_from_a_mention_of_it`、
`the_owner_map_is_read_from_its_own_heading_not_from_a_mention_of_it` 和
`a_checkpoint_writes_a_log_heading_the_block_only_mentions` 盯住这些，而且每一个都先在改之前的读取方上跑红过。2026-12-26 在 Linux 上，
这些读取方的改动与 `924e395` 合并后的那棵树全绿——**1749 个单元测试全过、88 个部分全过、0 个失败**，比上面那次多六个测试，
部分数一样是 88。**它没有测到什么**：没有黄金语料的用例记录它，因为这个区别只在一个「自己的话里写着某个小节名字」的任务上才
显现，而语料里没有这样的任务；而且门禁只在 Linux 上跑。
**这次门禁没有测到什么**：目标第 3 条的拒绝不在这棵树里——下面那个 82 个部分里红 14 个的数字，仍然是打开它要付的唯一一次测量，
而且取自 2026-12-25，不是这棵树。

2026-12-28 在 Linux 上，打开目标第 3 条的拒绝之后：`make verify` 全部 Rust 测试通过。打开它时红了七个部分，每个都是同一件事——
夹具没写下一步就暂停或阻塞：`golden_tasks_v1` 和 `golden_hooks_v1` 的七个录制用例，以及 `att_01`、`att_02`、`judge`、`scn_06`、
`time_limits`、`lanes` 和 `rsi_reverify`（RSI-011 的一个保留检查）。现在它们都先用 `harness checkpoint --next` 写下一步再暂停或阻塞，
没有删掉任何断言。新增录制用例 `tasks-v1/block-without-a-next-step` 盯住这个拒绝（退出码 2，任务保持进行中），暂停和阻塞的命令级测试
也在写下一步之前先断言了这个拒绝。

之前有两个相关实验。[RSI-008](../../experiments/rsi-008/README.md)（2026-12-22）恢复无界面会话，四项必须知道的内容全部答对，
且简报本身没有漏项，才算通过：默认简报 12 次通过 8 次，裁剪版 12 次通过 11 次。[ECO-02](../../experiments/eco-02/README.md) 里，
用脚本回放了一次交接：一个执行者通过任务包，做完了另一个执行者开了头的任务。

### 说明不了什么

RSI-008 恢复的是同一个会话，只用了一个模型和合成任务，测的是能否记起，不是陌生人接手。接手时间没有测过。内容摘要检查看的是
git 眼里的工作树：git 之外变了的文件，它看不见。

## 待决问题

- 导出时发现记录过期，该拒绝还是警告？**已定：警告**，因为有时正是了解情况的 Agent 已经不在了，人才要导出任务。
- 没有人算过摘要的记录——这个字段出现之前的旧记录，或者工作区根本不是仓库——不算过期：没有可比的东西，而没有可比的东西不等于变过。
  这是保守的读法，也意味着只要从不运行 `harness checkpoint`，这个检查就绕得过去。完成标准里的 `handoff` 项仍然要求创建后写过东西，
  所以任务不可能一条记录都没有就关闭；但一条没有摘要的记录本身该不该拒绝，还没有定。
- 下一步该怎么写，目标第 3 条才能变成拒绝？**已定并已建**：`harness checkpoint` 的 `--next` 写入「## Next steps」的第一行，
  同时照旧追加日志行，一个命令同时满足放下检查的两半。需求没有定的两个细节，按本仓一贯的立场——人写的东西要留着——定为：标题下
  已经有行时**不**覆盖，新的一行放在它上面，因为这个小节是有序的，第一行就是下一步；模板自己那行斜体则去掉，因为它是模板的，不是
  写的人的。`--next ""` 是拒绝而不是忽略：写一行空的，正好绕开一个本来就是为了逼人写出它才存在的检查。
- 不带 `-m`，单写一个下一步够不够？没有定，也用不上：按需求的建议，`--next` 是写记录那条命令上的一个选项，所以日志行总归会写。
