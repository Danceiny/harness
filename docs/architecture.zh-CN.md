# 架构

[English](architecture.md)

harness 是一个命令行程序和一组普通文件。没有常驻服务、没有数据库，也没有自己的网络服务。本页解释各部分如何衔接，以及为什么这样构建。

跨工作区的并发限制与临时目录归属见[主机资源管理](host-resources.zh-CN.md)。

## 整体形态

```text
            the human                         agent tools
   chat · terminal · notify channel     Claude Code · Codex · any CLI
                 │                               │
                 │ approve / deny                │ hooks (or `harness drive`)
                 ▼                               ▼
        ┌──────────────────────────────────────────────────┐
        │                  harness (CLI)                   │
        │  brief · tasks · DoD · auth · evidence · clock   │
        │  inbox · handoff · route · memory · leases       │
        └───────────────┬──────────────────────┬───────────┘
                        │                      │
          the engineer home            the repository
            ~/.harness/                  .harness/
   identity · policy · grants         project.toml
   memory · lessons · evidence        local/ (ignored)
   tasks · handoffs · journal
   inbox · leases
        (this machine)
```

两类状态被刻意分开：

- **工程师主目录**是*谁在工作*：身份、权限、记忆、证据、任务及其交接。它留在本机，永不提交。不同的主目录就是不同的工程师。
- **仓库**保存*正在做什么*：项目契约（`.harness/project.toml`），随代码提交。任务记录只保存在工程师主目录；`harness task export` / `harness task import` 在工作转移到另一台机器或另一位工程师时以可移植任务包迁移单个任务。

其他所有东西（会话状态、缓存、备份）都在 `.harness/local/` 下并被忽略。

## 一个回合，端到端

```text
session starts ─► hook session-start ─► brief: who you are · the time · task · clock · open items · memory
human speaks   ─► hook prompt        ─► message logged (M-n) · time and task line · chat approvals recorded
agent acts     ─► hook pre-tool      ─► can it be undone?  yes: silent
                                                           no:  scenario → grant? → request → human
               ─► hook post-tool     ─► progress noted
agent stops    ─► hook stop          ─► Definition of Done · untriaged messages · claims · leftovers · no task
                                          all pass: the turn ends
                                          open:     refused, with the list ─► agent continues
                                          no progress, repeatedly: task → stalled, human notified
```

如果 Agent 工具没有 hook，`harness drive` 会从外部运行同样的循环：在任务上启动 Agent，退出时检查完成标准，把未完成项发回去让它继续。

## 模块

| 模块 | 职责 |
|---|---|
| `cli`, `commands` | 参数解析；每个命令一个函数；退出码 |
| `paths`, `config` | 东西放在哪；三个 TOML 文件及其默认值 |
| `tasks` | 任务记录、状态、优先级、完成标准及其评估 |
| `clock` | 时间模式、等待预算、在场状态 |
| `auth` | 策略、请求、连续批准、长期授权、谁在答复、自我保护 |
| `shell`, `tripwires` | 按 shell 实际执行的方式读取命令行；模式无法表达的检测器 |
| `contract` | 工程师已接受的项目契约，以及什么算放松它 |
| `lineage` | 进程祖先关系：这个 shell 是 Agent 工具的吗？ |
| `evidence` | 记录下来的运行及其保留期 |
| `handoff` | 交接文档及其可移植性检查 |
| `inbox` | 人的消息及其归类 |
| `brief` | 会话简报与每条消息上的时间行 |
| `hooks` | `harness hook` 背后的事件处理器 |
| `route` | 模型分层、工单、`delegate`、`drive` |
| `memory` | 记忆文件、教训及其提升 |
| `leases` | 任务启动了什么，以及如何归还 |
| `integrations`, `bootstrap`, `doctor` | 接入 Agent 工具；setup 与 init；健康检查 |
| `bridge::{loopx,openviking}`, `notify` | 桥（第五波抽离的模块边界；见[全景](integrations-landscape.zh-CN.md)） |
| `adapter_wire` | 借用的 hook 适配器（agent-hooks / agentseam → `harness hook`） |
| `rsi` | RSI 候选验证 + 采用（v0 目标；v1 源码绑定、PR 草稿、回滚演示；永不写 main） |
| `rsi_seeds`, `rsi_compare`, `rsi_reverify` | 来自历史的回放种子（盲包、base 失败/修复通过的验证）；两个 harness 二进制在隔离主目录里跑同一任务，逐项 diff 与 A/A 噪声（待复验，从不采用）；在验证方一侧的冻结 holdout 折上做独立复验，带筛查、重复配对测量与轮换 |
| `report`, `retro`, `journal` | 报告形态与 lint；复盘；只追加日志 |
| `evolve`, `economics`, `rsi` | 内层 keep 循环；Score / ΔScore 适应度；外层 RSI 候选接缝（[元 harness](meta-harness.zh-CN.md)） |
| `util`, `data` | 时间、文本、git 与文件辅助；编译进二进制的文件——策略、约定、skill、手册、模板 |

## 决策

下面的每个决定都是在真实备选之间做出的选择。理由被记录下来，以便被质疑。

### 文件，而非服务

**决定。** 所有状态都是文件：人编辑的用 TOML，harness 写入的用 JSON 和 JSON Lines，双方都读的用 Markdown。

**为什么。** 工程师的状态必须可检查、可 diff、可用 `rsync` 搬到另一台机器，并且在 harness 本身坏掉时仍然在那里。常驻服务多了一个可能挂掉的东西；数据库多了一个可能损坏且不透明的东西。并发写入通过文件锁和原子替换处理。

**代价。** harness 本身没有推送通知（通知渠道是你选择的命令），跨机器视图的新鲜度只到上一次 `git push`。

### 一个二进制，没有解释器

**决定。** harness 是一个 Rust 二进制，为 macOS 和 Linux（arm64 与 x86_64）构建，由 `install.sh` 下载并校验和。它在运行的机器上不需要任何东西。它依赖的 crate 很少且普通（serde、regex、clap、toml、chrono）；每个都是明确的选择，并在添加它的拉取请求里说明。

**为什么。** 「一条命令安装，多年可用」经不起依赖树的折腾，也经不起一个必须存在的解释器。它还让 hook 启动很快：每个工具调用都会触发 hook，编译后的二进制约 4 ms 启动，而 Python 内核要 77–132 ms。

**代价。** 每个平台都要单独构建发布（`.github/workflows/release.yml`），其他平台需要带 Rust 工具链从源码构建。

**保留了什么。** 二进制取代的 Python 实现原样保留在 `legacy/` 下，作为二进制对照的基准——hook 的耗时、命令的输出。没有东西构建、测试或安装它；两者不一致时以二进制为准（`rust/PORTING.md`）。

### 两个状态根

**决定。** 权限与记忆跟着工程师走；任务与交接跟着仓库走。

**为什么。** 如果权限放在仓库里，任何贡献者——或任何有写权限的 Agent——都能给自己授权。如果任务放在工程师主目录，另一台机器就无法继续。这个拆分同时保证了「两套安装就是两位工程师」和「任何机器都能接手」。

### 可逆性是唯一的授权问题

**决定。** 可撤销的操作从不询问；不可撤销的操作按场景和范围分组，连续批准会变成长期授权。

**为什么。** 权限系统只会在两个方向失效：人们不再读提示，或者 Agent 无法工作。只对不可撤销的事提问，让每个问题都值得读；把连续批准提升为授权，则消除了已经变成仪式的提问。

**连续批准提升什么**才是困难之处。范围太宽——「任何邮件」「任何发布」——三次谨慎批准就成了没人写过的空白支票；太窄则永远不会提升。所以默认是最窄但仍会重复的东西：同目录下的同一条命令，或者对消息来说，同一个收件人。更宽的范围必须由人明确写出来，作为授权或规则上的 `standing`。

**代价。** 绊线读取的是写出来的东西。它们抓住机械性场景和出于好意的 Agent；运行时拼出来的命令或藏在脚本里的命令看不到，它们也不是沙箱。见 [SECURITY.zh-CN.md](../SECURITY.zh-CN.md)。

### Agent 不能批准

**决定。** `approve`、`deny`、`grant`、`revoke` 以及编辑策略，需要终端或已注册的人类渠道——而且当 shell 继承自 Agent 工具时，在终端也会被拒绝。pre-tool hook 拒绝调用它们的 Agent 命令、把它们交给会在别处运行的程序的操作，以及对权限文件的写入。

**为什么。** 一个被批准方能操作的批准系统等于没有。仅有终端证明不了什么：Agent 也能造一个。Agent 难以改变的是它的祖先关系，所以每个会话的第一个 hook 记录 Agent 工具的进程，而人类的命令会在自己的祖先里查找它。

**代价。** 它们使用同一个操作系统用户，所以这是闸门而不是边界；一个集成终端继承自运行 hook 的进程的 IDE，会被当作 Agent。

### 契约由工程师记住

**决定。** 仓库的 `project.toml` 所要求的内容，每个检出接受一次并记录在工程师主目录。之后要求更少的改动会成为向人的提问；要求更多的改动立即生效。

**为什么。** 定义「完成」的文件就在 Agent 编辑的仓库里。如果没有仓库之外的记忆，通过门禁最便宜的方式就是改写它。

**代价。** 第一次看到的契约会被信任。采用不是你写的仓库前先审阅它。

### 手头任务属于一个检出

**决定。** 焦点按检出存储——`tasks/focus-<checkout>`，以检出 git 目录的摘要为键（主检出 `.git` 和每个链接工作树 `.git/worktrees/<name>` 不同）——hook、简报和命令都从它们运行的检出解析手头任务。任务、证据、记忆和工程师主目录由所有检出共享；只有焦点是按检出的。旧的单一 `tasks/focus` 在检出没有自己的记录时仍会被读取，但只对它所属任务的那个检出生效。

**为什么。** 多个会话在一个仓库的并行工作树里工作时会互相干扰：在工作树 A 聚焦的任务，会让工作树 B 的停止闸门把 Agent 约束在 A 的任务上；B 的停止闸门不会提供自己队列里的工作，因为 A 的任务「在手」；而 B 里的 `harness verify` 会把证据记到 A 的任务上。共享一个工程师主目录让身份、记忆和看板成为同一个地方；手头任务恰恰是唯一不能共享的东西。

**代价。** 关闭、暂停或移交任务会清除每个检出的焦点中指向它的记录；在一个检出里执行 `task focus` 只会暂停那个检出的手头任务。Issue #9 的第 4–6 步（按检出的契约/授权、按位置的闸门槽位、共享写入安全）仍是后续工作。

### 完成标准状态属于检出，并在锁下合并

**决定。** 判定缓存（`dod-cache.json`）、最近判定（`dod-last.json`）和检测到的门禁（`gates.json`）按检出存放在工程师主目录 `projects/<project id>/checkouts/<checkout>/` 下，键与焦点相同（git 目录摘要）。每次写入都是带锁的读取-修改-写回（`util::update_json`，咨询式 `flock`）：缓存把本轮回执合并进磁盘上的内容并保留最新 200 条，检测到的门禁在锁下插入，最近判定在锁下替换。读取保持无锁，因为文件以原子替换方式更新。`projects/<project id>/` 下旧的跨项目文件只作为一次性种子，给旧 `dod-last.json` 点名的任务所属检出（无法归属时为主检出）；其他检出永不信任它们，它们也永不被删除。

**为什么。** 同一仓库的兄弟工作树共享项目 id 和位置，所以跨项目缓存会让工作树 A 的通过在工作树 B 的代码树内容相同时被计入；两个会话同时结束会各自替换整个文件并丢失对方的回执；从某个工作树文件检测出的门禁会被提供给另一个工作树。

**代价。** 旧主目录的状态只会播种到一个检出；其他检出从空开始，并跑一次自己的门禁。旧文件留在磁盘上，等它们的检出写出自己的状态后即被忽略。

### 放下任务必须有人发话

**决定。** 暂停、取消或从手头任务切换走，需要人的终端或写下此话的那条消息；系统会向人展示被视作其授权的那段文字。

**为什么。** 停止闸门把 Agent 约束在任务上。任何不需要任何人发话就能放下任务的方式，都会成为绕过闸门的礼貌途径。

### 在停止时强制，而不是每一步

**决定。** 完成标准在 Agent 试图结束回合时强制执行，而不是每次编辑后。

**为什么。** 每次编辑后检查是方法所警告的过度验证，也会打断思考。停止是唯一适合问「这真的完成了吗？」的时刻——也是 Agent 最常答错的时刻。

**代价。** 一个不做任何进展的 Agent 可以无限重新触发停止 hook；因此有停滞规则，以通知而非死循环结束。

### 默认放行

**决定。** 崩溃、收到畸形输入或遇到未知事件的 hook 以 0 退出并记日志——两个闸门除外。评估动作时崩溃会回退到内置绊线，并拒绝触发绊线的操作；停止闸门崩溃会拒绝停止，直到停滞上限再把任务交给人。

**为什么。** harness 运行在别人的工具里。因为 harness 有 bug 就弄坏 Agent，代价高于 bug 本身。错误会写入日志，`harness doctor` 会显示它。但损坏的状态文件不能成为关闭闸门的开关——尤其不能是 Agent 通过破坏文件就能触达的那种。

**代价。** harness 损坏期间，触发内置绊线的操作完全无法被批准；人必须先修复。

### 验证结果按代码树缓存

**决定。** 工作树内容（harness 自己的文件之外）未变时复用已通过的检查。失败从不缓存。

**为什么。** 这让 `harness dod check` 足够便宜，可以频繁运行，从而消除跳过它的动机——也消除相反的失败：每次小改动后都重跑三十分钟的门禁。

### 一种可移植的 hook 方言

**决定。** 上下文输出到 stdout，拒绝是退出码 2 加 stderr；除了 Claude Code 原生的 "ask" 外，没有工具专属内容。

**为什么。** 每个带 hook 的 Agent 工具都支持这些。一套实现、一套测试；新工具只需要一张事件名映射表，而不是新逻辑。

### 常驻加载的文本要小

**决定。** 每个会话携带的约定是受测试字符预算约束的十二条规则；方法放在按需加载的手册里。

**为什么。** 一直存在的指令会和任务争夺注意力，而且越长，每一行越不被遵守。这个权衡是[harness 经济学](economics.zh-CN.md)中的维护税那一半；会话税、人类注意力成本和协作成本在同一页上。

### 如实的集成级别

**决定。** 每个集成都标注验证了什么，`doctor` 会打印这个标签。

**为什么。** 当十二个工具里有九个只是一份说明文件时，「支持十二个工具」一文不值。明说这一点，人们才能把 `contract` 级别的工具和 `harness drive` 搭配起来，并知道强制到底发生在哪里。

这些部分形成的组织对象——负责人、席位、制度、site——见 [组织](org.zh-CN.md)。

## harness 刻意不是什么

- **不是 Agent，也不是模型路由器。** 它通过各自的 CLI 启动 Agent，并按层级名路由。
- **不是沙箱。** 用 Agent 工具自身的沙箱和最小权限凭据来做隔离。
- **不是跟踪器。** 任务属于仓库本地；在任务目标里把它们链接到你的 issue 跟踪器。
- **不是 CI 系统。** 它记录本机跑了什么；合并不合并仍由你的 CI 决定。
