# 参与贡献

[English](CONTRIBUTING.md)

感谢你的帮助。harness 刻意保持小巧；一项改动的门槛是：它让工程师更可靠，同时不让 harness 更难被信任。

## 开始准备

```sh
git clone https://github.com/Danceiny/harness.git && cd harness
make verify                       # 二进制自身的测试：单元测试、黄金语料、文档
./install.sh --in-place           # 把本检出的构建链接为 `harness`（或：在 rust/ 里 cargo build --release）
```

需要 Rust 工具链（1.85 或更高）、`git` 和 `ps`，别无其他。想在不碰真实配置的情况下，用你自己的 Agent 工具试一项改动，给它一个一次性主目录：

```sh
export HARNESS_HOME="$(mktemp -d)" && ./install.sh --in-place --no-integrate
```

## 代码库规则

1. **一个二进制，少量依赖。** 没有运行时依赖，二进制旁边不需要装任何东西。只有自己写会更糟时才新增 crate，并在拉取请求里说明理由。它必须能在多年后仍然可用。
2. **Rust 1.85 或更高。** `rust/Cargo.toml` 里的 `rust-version` 是下限；任何东西都不能要求比它更新的编译器。
3. **每个行为都有测试。** Rust 测试会自建临时主目录（`testutil::Home`）；安装脚本的测试会为它准备独立的主目录、`HARNESS_HOME` 和 bin 目录（`tests/installer.sh`）。任何测试都不许碰真实的 `~/.harness`、真实 Agent 工具配置或网络。
4. **失败的测试是在告诉你产品的问题。** 修产品，不要削弱测试。如果产品是有意改动，而录制会话不同，就把二进制打印的内容作为新录制（`HARNESS_GOLDEN_ACCEPT=<case id>`），并在提交前读完差异。
5. **hook 默认放行，并且保持快速。** 每个工具调用都会触发 hook，而且它运行在别人的工具里。
6. **绝不要替换 harness 没有写过的文件。** 合并、标记、备份，并在卸载时精确还原。
7. **说清楚验证了什么。** 集成要标明级别；文档要写明怎么检验的。没人跑过的事情不要写「支持 X」。
8. **常驻加载的文本有预算。** 约定和 skill 都受大小测试约束；方法论放进手册。
9. **没有经过证明的需求，不新增实体。** 新文件、新键、新命令或新状态都必须回答：它解决哪个真实问题，现有机制为什么做不到？

## 文档受测试约束

`cargo test --test docs` 会检查文档里写的每条 `harness …` 命令是否存在于二进制命令行（`rust/command-line.txt`，由语法通过 `cargo test --lib write_the_file -- --ignored` 生成）且选项匹配，文档之间的链接能否解析，以及随附文本里有没有机器相关的路径。如果你重命名了命令，测试会告诉你它出现在哪里。

[设计纲要](docs/design-brief.zh-CN.md)的每条需求在 `docs/requirements/` 下都有一份双语文档。改动影响到某条需求时，在同一个拉取请求里更新它在纲要中的行、计数和文档。测试保证三者一致，要求没有建成的行都有 issue，并检查文档点名的代码是否存在。

## 代码格式

Rust crate 采用 **rustfmt 的默认格式**，这个决定写在 `rust/rustfmt.toml` 里。目前树里大部分文件还不符合：
`cargo fmt --all --check` 会改写 249 个文件里的 206 个，共 41,095 行。`scripts/fmt-debt.txt` 列出了这些文件，
而 `make verify` 的 `fmt` part（单独跑是 `make fmt-check`，约 6 秒）只在**不在这份清单上**的文件格式不合规时变红——
也就是新加的文件，或者本来干净、后来漂移回去的文件。

- **不要运行 `cargo fmt --all`。** 那就是整树改写。它会同时和所有打开的分支冲突，而且没有东西可以解——
  重新格式化不改变行为，也不会让任何测试变红。
- 只格式化你改过的文件，一个一个来：`rustfmt rust/src/foo.rs`。
- 如果某个文件因此达标了，就把它那一行从 `scripts/fmt-debt.txt` 里删掉。这份清单只许变短；
  part 会告诉你哪些文件已经可以移出去了。
- 剩下的债要还，是一次需要协调的整树改动，不是别的 pull request 的副产品。

## 做一项改动

- 任何会改变用户所依赖行为的改动，先开 issue。
- 每个拉取请求只做一项改动，并在描述里说明原因：原来哪里不对、现在是什么、你怎么知道。
- 重要实测放在拉取请求正文的 `## Before / After` 下，按[实测留档](docs/fundamentals.zh-CN.md#性能结论)填写，交接和发布说明中都链接该拉取请求。用 `harness report --pr` 打印模板，用 `harness report lint --pr body.md` 检查正文。
- **门禁要跑在没有别人会碰的检出里。** `make verify` 构建并测试它启动时所在的工作树，所以在它运行期间
  在同一个检出里切分支、合并或解冲突，会让它报告的是你之后做的事。2026-12-29，一次在会话一直使用的
  工作副本里对 `main` 启动的门禁，报红在
  `changelog::nothing_was_added_to_the_newest_release_after_it_was_dated`；同一棵树重跑该检查是绿的。
  那个检查会读 git 历史（`git show <dated>:<file>`），本就不是树的纯函数，被换掉的状态就足以让它翻面。
  用它自己的 worktree：`git worktree add --detach <dir> origin/main`，`HARNESS_HOME` 用临时目录。
- `make verify` 必须通过。CI 在 Linux 上对每个提交都跑；macOS 上一次只跑一个：main 上只有最新的那个提交
  在等 macOS 机器，所以合并频繁的日子里，main 可能几个小时都没有一个完成的 macOS 结果。**这个滞后是接受的**——
  Apple Silicon 机器稀少，2026-12-28 实测：main 上最近 100 次完成的 CI run 里，46 次 `cancelled`、29 次失败、25 次通过。由此有两条：`cancelled` 的
  macOS 检查既不是通过也不是红，它的意思是**没有人看过**；以及**合并一个 PR 之前要读它自己已完成的检查**，
  因为你在 Linux 上跑的门禁看不见只有 macOS 才有的缺陷——2026-12-28 有一处路径比较（macOS 会用两种路径
  到达同一个目录）就是在它的 macOS 检查判红完成 369 秒之后被合进去的。
- 每个 PR 各有一个排队位，而所有 main 提交共用一个。所以 PR 上那个 macOS 答案来得更早，
  是合并前该读的那一个。但它不是唯一能拿到的那一个：2026-12-28 实测，main 最近十五个提交里，
  七个有已完成的绿 macOS 检查，四个 `cancelled`，一个失败，一个没有 run，两个还在跑。
- 上面那句替换掉了一句错的，而它错的方式比那个数字更值钱。原话是「main 最近十个提交一个都没有
  跑完」——那是在其中好几个 run 还在飞的时候读出来的。**此刻已完成多少，不等于最终会完成多少。**
  说清你量的是哪一个；在把一个数字写成系统的属性而不是它某一刻的状态之前，回头再读一次。
- 也正因如此，不要为了「更新」而去推 PR 的 head 分支。把 `main` 推进 head 会造一个新提交，
  GitHub 随即开一轮新的、并把你正在等的那一轮取消掉：你要的那个答案就算来了，也落在一个
  你已经不再合的 head 上。合并本来什么都不用推——它读的是 PR 自己的 head——所以只有在
  GitHub 报出它解不开的冲突时才推。这一条是第二次才学会的：macOS 检查读到已完成且绿，
  然后把 `main` 并进分支，然后在 `mergeable_state: unstable`（GitHub 在说还有检查没完成）时合了。
- main 上要读**作业**，不要读 run。被挤掉的 macOS 作业会让整个 run 的结论变成 `cancelled`，哪怕五个
  Linux 作业全绿：2026-12-28 有四个 main 提交就是这样——run 读作 `cancelled`，Linux 五项全部 success。
  **main 上 run 的结论不携带任何信息，作业才携带。**
- **`actor`、`merged_by` 这类账号字段，记的是凭据，不是人。** 云会话用仓库所有者的凭据调 GitHub API，
  GitHub 就把它记成所有者，所以这些字段**在结构上分不出「人类点了按钮」和「agent 调了接口」**。
  不要把它当成某个人做过决定的证据，也不要凭 `merged_by` 写下「所有者合的」。要查就查是什么动作造成的：
  你自己那次调用的返回值、时间戳、它产生的提交。2026-12-28 一天之内栽了两次，两个会话相隔几小时——
  后一个读到一个 PR 的 `merged_by: Danceiny`，而它是前一个在一秒之前用 API 合的，却被记成了所有者本人的动作。
  相关 webhook 把 `actor` 标为不可信，正是同一个道理。
- 在 `CHANGELOG.md` 和 `CHANGELOG.zh-CN.md` 的 `[Unreleased]` 下各加一行。
- 小修复沿用当前版本。每次补丁号加一，该产品自上次改版号以来须至少积累 **10 个独立功能或缺陷修复**。
  CLI 和桌面版分别计数。同一项跨多次提交及其测试、文档、翻译只算一次，由评审者核对是否独立。
  在英文更新记录对应条目的首行末尾标注稳定的唯一标识，例如 `<!-- desktop fix sync-closed-tasks -->`
  或 `<!-- cli feature task-search -->`。移动条目时保留标识。改版号并提交后运行 `python3 scripts/check-patch.py HEAD`。
- 发版提交把两个文件里 `[Unreleased]` 的条目移到该版本带日期的小节，并更新文末的比较链接。
- 发版提交和打标签之间还会有工作合进来：手工发版是等每个构建都到齐了，再给 main 的某个提交打标签。
  这些条目属于要打标签的那个版本，因为标签里就有它们。把它们并进带日期的小节，日期按打标签的时刻定，
  而不是按发版提交写下的时刻。打标签的人要核对更新说明与实际发布内容是否一致。
- 你的分支还开着时 `main` 上发了版，合并会让两个文件都冲突：以 main 的 `[Unreleased]` 列表为准，把自己那一行重新加回最前面。
  保留冲突双方会把已发布的条目又抄回 `[Unreleased]`，变成重复一遍。还要看一眼自己那一行落在哪里：合并可能把它放进带日期的小节里，
  读起来就成了那个版本发布过的东西。还要确认它根本还在不在：把某一侧整份取过来的解法会丢掉另一侧的条目，
  而且不留别的痕迹——没有重复，没有放错小节，两个语言的文件同时丢掉同一行时，它们彼此也还是对得上的。
- 同一个陷阱也等在任何被合并冲突到的表格里。`docs/cli.md` 每条命令一行，`docs/design-brief.md` 每条需求一行，
  旁边还有一张计数表在汇总它们：两侧都留会把两个分支都改过的那一行复制成两行，计数随后就和它所计的行对不上。
  表格要逐行解：留下与合并基线不同的那一侧——那才是真正改过它的一侧——并让计数跟着行走，而不是跟着某个分支留下的
  那份副本。也要当心反向的错：一条命令合法地出现在不止一张表里，所以重复出现本身并不等于重复条目。
  `every_requirement_of_the_brief_has_a_page_that_agrees_with_it`（`rust/tests/docs.rs`）守着简报这一侧，
  而且会把计数和行一起打印出来，那是看清自己做了什么的最快方式。
- 有四道检查守着这件事：`no_changelog_entry_is_listed_twice`（`rust/tests/docs.rs`）只看文件本身，抓同一小节里重复的条目，
  以及已发布却又抄回 `[Unreleased]` 的条目；`nothing_was_added_to_the_newest_release_after_it_was_dated`
  （`rust/tests/changelog.rs`）读发版提交当时写下的那一节，抓被合并进最新带日期小节的行；
  `nothing_a_merge_joined_is_lost_from_the_changelog`（`rust/tests/changelog.rs`）读合并两侧 `[Unreleased]` 下
  各有什么，抓被这次合并丢掉的行。后两道需要仓库历史，在浅克隆里会直接报错而不是给个答案。
  它们读的都是当前工作区所依据的那些提交——`HEAD`，以及合并尚在解决时的 `MERGE_HEAD`——所以在上面说的那个时刻，
  合并还没提交，你就能拿到答案。
- 丢条目这道检查靠行首的**加粗标题**认一个条目，而且只在该标题在合并基线的文件里还不存在时才报：两侧原本都有、
  合并之后没有了的条目，是有人写下的一次删改，不是解冲突弄丢的。所以它分不出你是有意丢掉一条新条目还是误丢，
  解冲突时顺手改写标题，在它看来同样是丢了一条。如果那正是你要的，就先把带着这一行的合并提交掉，
  再把删除或改写放进它上面单独的一次提交里，让读的人能看见这是一个决定。

## 添加集成

见 [docs/integrations.zh-CN.md](docs/integrations.zh-CN.md#添加工具)。从你能证明的级别开始。

## 添加手册

一页纸，写成操作指引，front matter 里带 `name`、`title` 和 `load_when`，并至少点名一条能把它落地的 harness 命令。见 [docs/methodology.zh-CN.md](docs/methodology.zh-CN.md#编写自己的手册)。

## 行为准则

保持友善、具体，以善意理解他人。见 [CODE_OF_CONDUCT.zh-CN.md](CODE_OF_CONDUCT.zh-CN.md)。
