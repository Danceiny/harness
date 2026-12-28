# M15 · Comment Sicko：复述代码的注释变成类型或 lint

[English](M15-comment-sicko.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.4 |
| 跟踪 | [#190](https://github.com/Danceiny/harness/issues/190)、[#263](https://github.com/Danceiny/harness/issues/263) |
| 核对基准 | `a4904bed` 加上 #14 的改动，2026-12-28 |

**扫描现在把整条注释和下面的整条语句比较，跳过字符串、块标量和 Markdown 标题，为每条注释说出做判断的那条规则，
并同时在标注样本和本仓库自己的代码上度量。** 在 55 条标注注释上，它标出的都是真复述（准确率 100%），19 条复述里
找到 7 条（召回率 37%）。在本仓库 1,115 个源文件上，它现在给出 1 条命中，而且这条是真复述：在下面两条规则之前它给出
3 条，其中 2 条是一整段语句上方的小标题。评审用 `harness comments keep` 答复过的命中不会再次上报，于是误报被标注一次，
而不是被绕开。`harness comments apply` 拒绝写这些注释的会话（退出码 4），由另一个会话或人执行，并记录每条删掉的注释原文。
每条结果记为 `deleted`、`kept`（附理由）或 `replaced`（换成在坏样例上失败、在好样例上通过的检查）。召回率仍低于 60%
的目标，标注样本也小，且由规则的作者标注。

## 需求与范围

把下一行代码再说一遍的注释是噪音，而且会过时。解释原因的注释要留下。如果注释写的是代码自己就能表达的规则，
就把规则放进命名、类型、断言或 lint，然后再删掉注释。

不在范围内：公开接口的文档注释；该写却没写的注释；改动之前就有的代码。

## 设计

### 现在怎么工作

- `harness comments scan` 读取一个文件，逐条打印可疑注释和行号。加上 `--changed`，就只看手头任务在各文件里新增的注释。
  有可疑注释时以错误码退出，项目可以把它放进 `[[dod.item]]`。默认不启用，草稿见 `harness bootstrap --linters`。
- 注释**整条判断**：相邻的注释行算一条（续行不管缩进都并入，空注释行或空行不把它拆开），并和**下面的整条语句**比较
  （括号未闭合或上一行以续行符结尾时继续往下读）。以 `VERBS` 里的动词之一开头、且其余的词都能在下面的代码里找到，才算可疑。
  注释里任何位置写了原因——`because`、`why`、`since`、`so that`、`unless`、`until`、`must not`、`see #`、链接、数字、单位——
  整条都保留。单独一个 TODO、FIXME 或 XXX 也算可疑。
- **每条注释都由一条有名字的规则判定**，并且会把规则说出来：`gives a reason, a rule or a link`、
  `a question, not a telling`、`a gerund`、`a noun phrase`、`opens with no verb any statement can be told with`、
  `the statement below does not say "<词>"`、`names no thing of the statement below, only part of one`，或
  `restates the statement below`。`harness comments score <samples.json> --misses` 会为每条判错的标注注释
  打印做判断的那条规则——于是「要不要放宽某条规则」是一个数字，而不是拍脑袋。
- **字符串里装的是语句携带的数据，不是语句说的话。** 比较之前先把字符串字面量里的词从语句中去掉。
  `# build flags` 写在 `self.key(repo, base_args + ("--build-flag", "NODE_ENV=production"))` 上方时，
  只在那个字符串里对上：这次调用并不构建任何东西，这条注释是下面那组断言的小标题。
- **没有限定词的注释必须叫出语句里一个完整的名字，而不是它的一半。** 注释里没有 `the`、`a`、`this`、`its` 之类的词时，
  它并没有特指什么，所以只有当它说全了语句某个名字的每一部分，才算在指挥这条语句：`counter = 1` 里的 `counter`
  被整个叫到了，而「refusals」只是 `approval_refusal` 的一半，所以 `// export refusals` 写在
  `let approval_refusal = &report["approval_refusal"];` 上方时，是下面几行的小标题。这两种形态都是本仓库上的真实命中，
  而且都判错了。
- **评审已经答复过的命中不再上报。** `harness comments scan` 会略去该文件中记为 `kept`（附理由）或 `replaced`
  （附已证明的检查）的命中，键是注释原文的摘要，所以周围的行移动了，答复仍然跟着这条注释。被略去的条数仍然打印出来，
  `--all` 可以把它们再显示出来：是藏起来，不是丢掉。每次运行都报同一条误报的检查，迟早会被关掉；而记录一条保留要付出
  理由和署名，往源码里加一个口令词则什么都不用付。
- 不读的内容：字符串和 here-document、Python/Java/Swift/C# 三引号、Rust 原始字符串、Go 和 JS 的反引号、
  YAML 块标量（`|`、`>`）和多行引号、Ruby 的 `<<~` here-document 与 `=begin` 块、Lua 长字符串、PHP heredoc、
  没有注释的文件类型、文档注释、`//export` 一类给工具看的指令，以及 Go 声明上方的注释。Markdown 文件（以及注释写法未知的文件）整份跳过。
- `harness comments apply` 删除文件里的可疑注释，每条整条删除。它**拒绝写这些注释的会话**（退出码 4），需要另一个
  Agent 会话或人来执行；删掉的行连同原文和摘要记进项目的注释台账（工程师主目录下的 `comments.jsonl`），并记下执行者和任务。
- `harness comments keep <file> <line> --because "<理由>"` 记录一条保留的可疑注释和理由。
  `harness comments replace <file> <line> --check "<带 {path} 的命令>" --bad <坏样例> --good <好样例>` 先在坏样例和好样例上
  运行替代检查，只有在坏样例上失败、在好样例上通过才记为 `replaced`。`harness comments report` 列出每条结果。
- `harness comments score <samples.json>` 在标注样本上打印准确率和召回率。样本在
  `rust/tests/fixtures/comments/labelled.json`：33 条来自 Python 3.12 标准库（`textwrap`、`json`、`shutil`）的注释块，
  22 条来自本需求文档和 #263 的手写用例，每条标 `restatement: true|false`。

### 目标方案

1. **判断得更准。** 看下面的整条语句或整段代码，而不只是一行：判断错的，大多是概括好几行的注释。
2. **测出召回率**，用标注样本。
3. **删除等同于评审。** 由另一个会话或人执行，沿用 [M9](M9-readable-code.zh-CN.md) 独立评审的签字规则，并记录删掉的内容。
4. **说明事实去了哪里。** 每条可疑注释的结果是 `deleted`、`kept`（附理由）或 `replaced`（换成命名、类型、断言或 lint）。
   用来替代注释的 lint，要先用一坏一好两次运行证明有效。
5. **可选检查项。** 项目可以为改动的行加上 `comments.clean`，默认关闭。

### 决定与备选

| 决定 | 备选 | 理由 |
|---|---|---|
| 比较与下面整条语句的用词重合度 | 让模型逐条判断 | 速度快、说得清原因、不用调用模型。需要模型判断的部分由评审来做 |
| 拿不准就保留 | 拿不准就删除 | 丢掉一条原因，比多留一行噪音代价更大 |
| 只看改动的行 | 清理整个仓库 | 历史注释不是眼下的工作，混进 diff 还会掩盖真正的改动 |
| 由评审提出类型或 lint | 自动生成 | 哪个事实值得用类型表达需要判断，程序能核对的是证明过程 |
| 拒绝作者的会话，退出码 4 | 只警告 | 警告会被忽略；同一条规则已经用在放松的检查和签收上 |
| 替代用的 lint 先在样例上证明 | 相信评审的话 | 什么都没读到的检查处处通过；坏样例是唯一能证明它读了的证据 |
| 每条注释由一条有名字的规则判定，并说出规则 | 只给一个「可疑与否」的结论 | 有名字的规则才有测试能写清的边界；漏掉的复述也才能说出该改哪条规则 |
| 字符串里的词不算语句里的词 | 按原样比较整行 | 字符串是语句携带的数据。本仓库三条命中里有两条只在字符串里对上 |
| 没有限定词时，要么叫出完整的名字，要么不算 | 只要有词重合就算 | 只对上 `approval_refusal` 一半的注释什么都没叫到；否则一整段上方的小标题会被读成指挥 |
| 评审的保留会隐藏该命中，`--all` 可再看见 | 每次运行都报 | 每次都喊狼来了的检查会被关掉。保留要付出台账里的理由和署名，源码里的口令词什么都不用付 |
| 用计数回答待决问题，而不是直接放宽 | 把动词加进去试试 | 12 条漏掉的复述，每一条同样被词重合挡住，所以加动词换不来召回率，只会放大误报面 |

### 失效情形

- **删掉了写明原因的注释。** 这是最糟的情况。拿不准就保留、整条判断、记录删掉的内容，可以减轻损失。
- **作者加上特定的词来过关。** 现在写成 Note: increment the counter 会保留，因为 `note:` 算原因从句。
  正因如此，误报要在台账里答复，而不是在源码里答复：`harness comments keep` 要一条理由，并记下是谁给的，
  而往注释里加一个词什么都没记下。
- **注释用的是其他语言。** 动词表只认英文。注释里提到代码命名时，重合度对任何语言都有效，其余一律保留。
- **为了一个地方专门加一条 lint。** 它必须在旧代码上失败、在新代码上通过。只有一处用得上的 lint，由评审指出。
- **缺少会话 id。** 报不出 id 的会话无法和作者区分，会被拒绝；人仍然可以执行删除。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 扫描与规则 | [comments.rs](../../rust/src/comments.rs) | `scan`、`judgements`、`judge`、`Judgement`、`scan_added`、`inside_text`、`statement_below`、`gives_reason` |
| 字符串里的词与语句的完整名字 | [comments.rs](../../rust/src/comments.rs) | `outside_strings`、`names`、`DETERMINERS`、`spelling` |
| 评审的答复隐藏命中 | [comments.rs](../../rust/src/comments.rs) | `unsettled` |
| 漏掉的复述由哪条规则判定 | [comments.rs](../../rust/src/comments.rs) | `misses`、`by_gate`、`overlap_misses`、`stopped_by_overlap` |
| 删除整行 | [comments.rs](../../rust/src/comments.rs) | `apply_line_deletions` |
| 评审门与记录 | [comments.rs](../../rust/src/comments.rs) | `reviewer`、`apply_and_record`、`record_deleted`、`keep`、`replace`、`records` |
| 证明替代用的 lint 有效 | [comments.rs](../../rust/src/comments.rs) | `prove_check` |
| 准确率与召回率 | [comments.rs](../../rust/src/comments.rs) | `score`、`load_labelled` |
| 命令 | [poteto.rs](../../rust/src/commands/poteto.rs) | `cmd_comments_scan`、`cmd_comments_apply`、`cmd_comments_keep`、`cmd_comments_replace`、`cmd_comments_report`、`cmd_comments_score` |
| 标注样本 | [labelled.json](../../rust/tests/fixtures/comments/labelled.json) | 55 条注释：19 条复述，36 条保留 |
| 方法 | [comments.md](../../rust/data/playbooks/comments.md) | `Do not self-acquit`、`Prove the replacement` |

### 剩余工作

1. 在更大的、由两位没写规则的读者标注的样本上把召回率提到 60% 以上。词重合够不到这个目标（见待决问题）：
   比较方式本身必须改。
2. 给项目的可选 `comments.clean` 检查项，仍然默认关闭。
3. 由规则作者之外的读者复核本仓库上的命中，以及这里被去掉的那两条。

## 评测

### 指标

| 指标 | 怎么算 | 目标（建议值） |
|---|---|---|
| 准确率 | 两位读者都认为是复述的可疑注释 ÷ 全部可疑注释 | 不低于 90%，达到后才提供检查项 |
| 误删的原因 | 读者希望恢复的已删注释 ÷ 全部已删注释 | 不超过 1% |
| 召回率 | 已标出的复述注释 ÷ 全部已标注的复述注释 | 不低于 60% |
| 事实的去向 | 换成命名、类型、断言或 lint 的条数 ÷ 全部含有事实的可疑注释 | 只公布 |

### 用例

| 用例 | 预期 |
|---|---|
| `counter += 1;` 上面写着 `// Increment the counter` | 标出 |
| `# Set after 14:00 because the supplier resets at noon` | 保留 |
| 两行注释，以 Set the offset 开头，第二行写原因 | 整条保留 |
| 字符串里以 `#` 开头、接着是 Update 的一行 | 不算注释 |
| Markdown 文件里的 `# Create a project` | 跳过 |
| 作者所在的会话执行删除 | 拒绝，退出码 4 |
| 另一个会话执行删除 | 删除，并记录删掉的原文 |
| 替代用的 lint 在坏样例上通过 | 不算替换，拒绝记录 |
| 替代用的 lint 在坏样例上失败、在好样例上通过 | 记为 replaced |
| `# build flags` 写在只在 `"--build-flag"` 里对上的调用上方 | 跳过：字符串不是语句说的话 |
| `// export refusals` 写在 `let approval_refusal = 1;` 上方 | 跳过：它只叫到一个名字的一半 |
| `// export refusals` 写在 `let refusals = 1;` 上方 | 标出：它叫全了一个名字 |
| 已记为保留的命中再次扫描 | 不上报；打印条数，`--all` 可再显示 |

### 已经跑过什么

2026-12-28，在 Linux（4 核容器）上，对 `a4904bed` 加上 #14 的改动。

- 上面的用例是 `comments` 里的测试；`rust/tests/comments.rs` 通过二进制跑检查，`rust/tests/poteto_smoke.rs` 在
  `make verify` 里跑 `rust/tests/poteto_smoke.sh`。
- **标注样本。** `harness comments score rust/tests/fixtures/comments/labelled.json`：
  准确率 1.000（标出 7 条，全是复述），召回率 0.368（19 条中 7 条），tp 7、fp 0、fn 12、tn 36，共 55 条——
  和这里新增的两条规则之前完全一样，因为这两条规则只会减少命中，不会增加命中。
  漏掉的 12 条大多是不以英文动词表开头的条件和标签（"If not a unicode escape sequence…"、"Maximum width for this line"、
  "Nope, this line is full"），另有一条中文注释。
- **本仓库自己的代码**，扫描器能读的 1,115 个受版本控制的文件（所有它认识注释写法的文件；它整份跳过的 Markdown、JSON
  和二进制文件不计），一个文件一次：**改动前 3 条命中，改动后 1 条，而这 1 条是真复述。** 去掉的两条是：
  `# build flags` 写在一次调用上方，唯一对上的词在 `"--build-flag"` 里；以及 `// export refusals` 写在
  `let approval_refusal = &report["approval_refusal"];` 上方——两条都是一整段断言上方的小标题。留下的那条是
  `// Drop the open items.` 写在真的把它们丢掉的语句上方。在本仓库真实代码上的准确率是 1/1，之前是 1/3；
  真实代码上的召回率没有测，因为没有人标注过它的注释。
- **为什么不放宽动词表。** `harness comments score rust/tests/fixtures/comments/labelled.json --misses`
  会说出每条漏掉的复述由哪条规则留下，然后单独再问一次词重合，并且把注释的开头那个词当作动词表已经认识的词——
  这正是放宽动词表会做的事。**12 条漏掉的复述里，12 条同样被词重合挡住**："Maximum width for this line" 缺 `line`，
  "Nope, this line is full" 缺 `line`，"Let the base class default method raise the TypeError" 缺 `base`。
  其中 8 条先被动词那条规则拦下，但这 8 条没有一条能过得了它后面那条规则。所以在这份样本上，放宽动词表换不来召回率，
  只会放大误报面。
- **更早的测量（历史未变）。** 2026-12-25 在 Linux 上，3,175 个没看过的文件标出 102 条；一位读者（Agent）认为其中约 12 条应保留，
  即本次修改之前准确率约 88%。那次阅读不是这次的标注样本。

### 说明不了什么

标注样本是一位读者的标注，而且规则也是这位读者写的：不是两位读者。55 条里有 33 条来自一个库的文件，22 条手写用例重复的是本文档自己的用例。
召回率只在这份小样本上测过一次，低于目标。公开发布的库，和 Agent 平时写的代码不一样。

## 待决问题

- 要不要以准确率为代价，让扫描器认识更多表示条件的动词或开头（"if …"、"maximum …"）？**已回答：不要。**
  用 `harness comments score … --misses` 数过：12 条漏掉的复述全都同样被词重合挡住，所以压住召回率的不是动词表。
  压住召回率的是比较方式本身：一条和语句没有任何共同词的复述（`else: break` 上方的 "Nope, this line is full"），
  无论动词表多大，词重合都够不到。
- 那么什么能提高召回率，又值不值它带来的误报？只剩下不靠词重合的比较——语句定义的名字对上注释怎么称呼它们，
  或者让模型逐条判断——两者都比现在这条规则贵。建议：先测出上限，标注更大样本里有多少条复述和下面的语句
  至少共享一个词。在那之前，召回率仍低于目标，检查项也仍然默认关闭。
