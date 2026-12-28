# M15 · Comment Sicko：复述代码的注释变成类型或 lint

[English](M15-comment-sicko.md)

| | |
|---|---|
| 状态 | **部分** |
| 版本 | 0.4 |
| 跟踪 | [#190](https://github.com/Danceiny/harness/issues/190)、[#263](https://github.com/Danceiny/harness/issues/263) |
| 核对基准 | `528a38f5` 加上 #263 的改动，2026-12-28 |

**扫描现在把整条注释和下面的整条语句比较，跳过字符串、块标量和 Markdown 标题，并在标注样本上公布准确率和召回率。**
在 55 条标注注释上，它标出的都是真复述（准确率 100%），19 条复述里找到 7 条（召回率 37%）。`harness comments apply`
拒绝写这些注释的会话（退出码 4），由另一个会话或人执行，并记录每条删掉的注释原文。每条结果记为 `deleted`、`kept`（附理由）
或 `replaced`（换成在坏样例上失败、在好样例上通过的检查）。召回率仍低于 60% 的目标，标注样本也小，且由规则的作者标注。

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

### 失效情形

- **删掉了写明原因的注释。** 这是最糟的情况。拿不准就保留、整条判断、记录删掉的内容，可以减轻损失。
- **作者加上特定的词来过关。** 现在写成 Note: increment the counter 会保留，因为 `note:` 算原因从句。
- **注释用的是其他语言。** 动词表只认英文。注释里提到代码命名时，重合度对任何语言都有效，其余一律保留。
- **为了一个地方专门加一条 lint。** 它必须在旧代码上失败、在新代码上通过。只有一处用得上的 lint，由评审指出。
- **缺少会话 id。** 报不出 id 的会话无法和作者区分，会被拒绝；人仍然可以执行删除。

## 实现

### 已有部分

| 部分 | 文件 | 符号 |
|---|---|---|
| 扫描与规则 | [comments.rs](../../rust/src/comments.rs) | `scan`、`scan_added`、`inside_text`、`suspect_reason`、`statement_below`、`gives_reason` |
| 删除整行 | [comments.rs](../../rust/src/comments.rs) | `apply_line_deletions` |
| 评审门与记录 | [comments.rs](../../rust/src/comments.rs) | `reviewer`、`apply_and_record`、`record_deleted`、`keep`、`replace`、`records` |
| 证明替代用的 lint 有效 | [comments.rs](../../rust/src/comments.rs) | `prove_check` |
| 准确率与召回率 | [comments.rs](../../rust/src/comments.rs) | `score`、`load_labelled` |
| 命令 | [poteto.rs](../../rust/src/commands/poteto.rs) | `cmd_comments_scan`、`cmd_comments_apply`、`cmd_comments_keep`、`cmd_comments_replace`、`cmd_comments_report`、`cmd_comments_score` |
| 标注样本 | [labelled.json](../../rust/tests/fixtures/comments/labelled.json) | 55 条注释：19 条复述，36 条保留 |
| 方法 | [comments.md](../../rust/data/playbooks/comments.md) | `Do not self-acquit`、`Prove the replacement` |

### 剩余工作

1. 在更大的、由两位没写规则的读者标注的样本上把召回率提到 60% 以上。
2. 给项目的可选 `comments.clean` 检查项，仍然默认关闭。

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

### 已经跑过什么

2026-12-28，在 macOS（darwin 27.4）上，对 `528a38f5` 加上 #263 的改动。

- 上面的用例是 `comments` 里的测试；`rust/tests/comments.rs` 通过二进制跑检查，`rust/tests/poteto_smoke.rs` 在
  `make verify` 里跑 `rust/tests/poteto_smoke.sh`。
- **标注样本。** `harness comments score rust/tests/fixtures/comments/labelled.json`：
  准确率 1.000（标出 7 条，全是复述），召回率 0.368（19 条中 7 条），tp 7、fp 0、fn 12、tn 36，共 55 条。
  漏掉的 12 条大多是不以英文动词表开头的条件和标签（"If not a unicode escape sequence…"、"Maximum width for this line"、
  "Nope, this line is full"），另有一条中文注释。
- **更早的测量（历史未变）。** 2026-12-25 在 Linux 上，3,175 个没看过的文件标出 102 条；一位读者（Agent）认为其中约 12 条应保留，
  即本次修改之前准确率约 88%。那次阅读不是这次的标注样本。

### 说明不了什么

标注样本是一位读者的标注，而且规则也是这位读者写的：不是两位读者。55 条里有 33 条来自一个库的文件，22 条手写用例重复的是本文档自己的用例。
召回率只在这份小样本上测过一次，低于目标。公开发布的库，和 Agent 平时写的代码不一样。

## 待决问题

- 要不要以准确率为代价，让扫描器认识更多表示条件的动词或开头（"if …"、"maximum …"）？建议：等第二位读者标注更大的样本后再做。
